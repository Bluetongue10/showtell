//! Capture through an ffmpeg subprocess. On Linux ffmpeg grabs X11 and
//! PulseAudio itself (TEMPORARY until PipeWire capture, PLAN.md M5). On macOS
//! the `showtell-sck` helper feeds ScreenCaptureKit video, system audio and the
//! microphone to ffmpeg through FIFOs. Both write the same segment files.

use crate::mics::{self, Mic, PulseSource};
use crate::process::spawn_tied;
use crate::sources::{self, DiscoveredSources, ResolvedTarget, SourceSelection};
use showtell_core::{Overlay, Source, SourceKind};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    #[default]
    X11,
    ScreenCaptureKit,
}

impl Backend {
    pub fn label(self) -> &'static str {
        match self {
            Backend::X11 => "ffmpeg x11grab + pulse (temporary)",
            Backend::ScreenCaptureKit => "screencapturekit + ffmpeg",
        }
    }

    /// ScreenCaptureKit leaves every showtell window out of the video.
    pub fn overlay(self) -> Overlay {
        match self {
            Backend::X11 => Overlay::Burned,
            Backend::ScreenCaptureKit => Overlay::Excluded,
        }
    }
}

fn default_source_kind() -> SourceKind {
    SourceKind::Display
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureConfig {
    #[serde(default)]
    pub backend: Backend,
    /// The X display (e.g. `:0`), or the macOS display ID.
    pub display: String,
    #[serde(default)]
    pub display_name: Option<String>,
    /// What kind of source is captured (`display` or `window`).
    #[serde(default = "default_source_kind")]
    pub source_kind: SourceKind,
    /// Platform ID of the captured display or window.
    #[serde(default)]
    pub source_id: Option<String>,
    /// Owning app name when `source_kind` is `window`.
    #[serde(default)]
    pub source_app: Option<String>,
    /// Window title when `source_kind` is `window`.
    #[serde(default)]
    pub source_title: Option<String>,
    /// Logical coordinates `[x, y, width, height]` (macOS points, Linux X11 pixels).
    #[serde(default)]
    pub source_bounds: Option<[i32; 4]>,
    /// Video size in pixels.
    pub width: u32,
    pub height: u32,
    /// Source size in physical pixels before scaling, when it differs from the video.
    #[serde(default)]
    pub source_px: Option<[u32; 2]>,
    pub fps: u32,
    /// The mic's PulseAudio source on Linux. On macOS the device's unique ID, or empty for the system default.
    pub mic: String,
    pub mic_label: String,
    /// `SHOWTELL_FAKE_MIC`: a file paced in real time into a FIFO that capture
    /// reads with arrival-time stamps, as it reads a pulse source. Needs no
    /// PulseAudio module, which this test desktop refuses to load.
    #[serde(default)]
    pub fake_mic: Option<PathBuf>,
    /// PulseAudio monitor source for system audio, e.g. `speakers.monitor`.
    pub system: Option<String>,
}

fn fake_mic_from_env() -> Result<Option<PathBuf>> {
    match std::env::var_os("SHOWTELL_FAKE_MIC") {
        Some(p) => Ok(Some(std::fs::canonicalize(&p).with_context(|| format!("SHOWTELL_FAKE_MIC {:?}", p))?)),
        None => Ok(None),
    }
}

fn fake_mic_label(p: &Path) -> String {
    format!("file:{}", p.file_name().unwrap_or_default().to_string_lossy())
}

impl CaptureConfig {
    pub fn source_size(&self) -> (u32, u32) {
        self.source_px.map(|[w, h]| (w, h)).unwrap_or((self.width, self.height))
    }

    pub fn source_name(&self) -> String {
        self.display_name.clone().unwrap_or_else(|| self.display.clone())
    }

    /// Logical `[x, y, width, height]` of the source for positioning the draw
    /// surface (macOS points, Linux X11 pixels).
    pub fn logical_bounds(&self) -> [i32; 4] {
        if let Some(b) = self.source_bounds {
            return b;
        }
        let (w, h) = self.source_size();
        [0, 0, w as i32, h as i32]
    }

    pub fn manifest_source(&self) -> Source {
        let (width_px, height_px) = self.source_size();
        // Rounded, because a window's pixel width is rounded from its width in points.
        let scale = self.source_px.zip(self.source_bounds).filter(|(_, b)| b[2] > 0).map(|([pw, _], b)| (f64::from(pw) / f64::from(b[2]) * 100.0).round() / 100.0);
        Source {
            kind: self.source_kind,
            name: self.source_name(),
            width_px,
            height_px,
            scale,
            id: self.source_id.clone().or_else(|| Some(self.display.clone())),
            app: self.source_app.clone(),
            title: self.source_title.clone(),
        }
    }

    /// Resolve `selection` against the sources `probe` found and build a `CaptureConfig`.
    /// When `strict` is false, a missing saved monitor or window falls back to the main
    /// display and returns a human-readable fallback notice.
    pub fn from_probe(
        probe: &Probe,
        selection: &SourceSelection,
        system_audio: bool,
        resolution: Resolution,
        strict: bool,
    ) -> Result<(Self, Option<String>)> {
        #[cfg(target_os = "macos")]
        anyhow::ensure!(probe.info.screen, "{}", sck::SCREEN_PERMISSION);
        let (target, fallback) = if strict {
            (sources::resolve_strict(&probe.sources, selection)?, None)
        } else {
            let env_display = std::env::var("SHOWTELL_DISPLAY").ok();
            let res = sources::resolve_source(&probe.sources, selection, env_display.as_deref())?;
            (res.target, res.fallback_reason)
        };
        let fake_mic = fake_mic_from_env()?;
        #[cfg(target_os = "macos")]
        {
            let mic_label = match &fake_mic {
                Some(p) => fake_mic_label(p),
                None if probe.info.mic_name.is_empty() => "default microphone".into(),
                None => probe.info.mic_name.clone(),
            };
            let cfg = Self::build_for_target(
                Backend::ScreenCaptureKit,
                target.id().to_string(),
                &target,
                resolution,
                String::new(),
                mic_label,
                fake_mic,
                system_audio.then(|| "ScreenCaptureKit system audio".into()),
            );
            Ok((cfg, fallback))
        }
        #[cfg(not(target_os = "macos"))]
        {
            let (mic, mic_label) = match &fake_mic {
                Some(p) => (String::new(), fake_mic_label(p)),
                None => {
                    let src = pactl_default("Default Source").unwrap_or_else(|| "default".into());
                    (src.clone(), src)
                }
            };
            let system = system_audio.then(|| format!("{}.monitor", pactl_default("Default Sink").unwrap_or_else(|| "@DEFAULT_SINK@".into())));
            let cfg = Self::build_for_target(Backend::X11, probe.x_display.clone(), &target, resolution, mic, mic_label, fake_mic, system);
            Ok((cfg, fallback))
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn build_for_target(
        backend: Backend,
        display: String,
        target: &ResolvedTarget,
        resolution: Resolution,
        mic: String,
        mic_label: String,
        fake_mic: Option<PathBuf>,
        system: Option<String>,
    ) -> Self {
        let (pw, ph) = target.pixel_size();
        let (width, height) = resolution.video_size(pw, ph);
        CaptureConfig {
            backend,
            display,
            display_name: Some(target.name()),
            source_kind: target.kind(),
            source_id: Some(target.id().to_string()),
            source_app: target.app().map(str::to_string),
            source_title: target.title().map(str::to_string),
            source_bounds: Some(target.logical_bounds()),
            width,
            height,
            source_px: Some([pw, ph]),
            fps: 30,
            mic,
            mic_label,
            fake_mic,
            system,
        }
    }

    /// Record the `saved` microphone in place of the system default while it is one of `connected`. When it is
    /// not, the default records, and this gives the sentence that says so.
    pub fn choose_mic(&mut self, saved: Option<&Mic>, connected: &[Mic]) -> Option<String> {
        if self.fake_mic.is_some() {
            return None;
        }
        let default = Mic { id: self.mic.clone(), name: self.mic_label.clone() };
        let (mic, fallback) = mics::resolve(saved, connected, default);
        (self.mic, self.mic_label) = (mic.id, mic.name);
        fallback
    }
}

/// One look at the machine: the sources on screen, the microphones and, on macOS, the
/// permission and microphone report the helper gave in the same run.
pub struct Probe {
    pub sources: DiscoveredSources,
    pub mics: Vec<Mic>,
    #[cfg(target_os = "macos")]
    pub info: sck::Info,
    #[cfg(not(target_os = "macos"))]
    pub x_display: String,
}

impl Probe {
    pub fn take() -> Result<Self> {
        #[cfg(target_os = "macos")]
        {
            let info = sck::info()?;
            Ok(Probe { sources: sources::sources_from_sck_info(&info, Some(std::process::id())), mics: info.mics.clone(), info })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let x_display = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into());
            Ok(Probe { sources: sources::discover_x11(&x_display, Some(std::process::id())), mics: mics::pulse_mics(), x_display })
        }
    }
}

/// The recording size the user picks. A preset caps the long edge, so every
/// aspect ratio and portrait displays keep their shape. Never upscales.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Resolution {
    #[serde(rename = "native")]
    Native,
    /// The default: frames match what agents read unscaled, at about half the
    /// pixels of a Retina display.
    #[default]
    #[serde(rename = "1080p")]
    P1080,
    #[serde(rename = "720p")]
    P720,
}

impl Resolution {
    pub const ALL: [Resolution; 3] = [Resolution::Native, Resolution::P1080, Resolution::P720];

    pub fn id(self) -> &'static str {
        match self {
            Resolution::Native => "native",
            Resolution::P1080 => "1080p",
            Resolution::P720 => "720p",
        }
    }

    pub fn long_edge(self) -> Option<u32> {
        match self {
            Resolution::Native => None,
            Resolution::P1080 => Some(1920),
            Resolution::P720 => Some(1280),
        }
    }

    /// The video size for a display of `pw`×`ph` pixels.
    pub fn video_size(self, pw: u32, ph: u32) -> (u32, u32) {
        video_size(pw, ph, self.long_edge().unwrap_or(u32::MAX))
    }
}

impl std::fmt::Display for Resolution {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.id())
    }
}

impl std::str::FromStr for Resolution {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, String> {
        Resolution::ALL
            .into_iter()
            .find(|r| r.id().eq_ignore_ascii_case(s))
            .ok_or_else(|| format!("unknown resolution {s:?}; use native, 1080p or 720p"))
    }
}

/// Scale a display's pixel size down to `max_long` on the long edge, keeping
/// the aspect ratio and even dimensions for H.264.
pub fn video_size(pw: u32, ph: u32, max_long: u32) -> (u32, u32) {
    let scale = (max_long as f64 / pw.max(ph) as f64).min(1.0);
    let even = |v: u32| ((v as f64 * scale).round() as u32).max(2) & !1;
    (even(pw), even(ph))
}

/// The size of the recorded display in window coordinates: X11 pixels, macOS points.
pub fn screen_points() -> (u32, u32) {
    #[cfg(target_os = "macos")]
    {
        sck::info().ok().and_then(|i| i.chosen_display().map(|d| (d.width, d.height))).unwrap_or((1440, 900))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let d = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into());
        display_size(&d).unwrap_or((1920, 1080))
    }
}

/// The `showtell-sck` helper: ScreenCaptureKit and microphone access on macOS.
pub mod sck {
    use anyhow::{Context, Result};
    use serde::Deserialize;
    use std::path::PathBuf;
    use std::process::Command;

    pub const SCREEN_PERMISSION: &str = "Screen Recording permission is off for showtell. Turn it on in System Settings > Privacy & Security > Screen Recording, then restart showtell.";

    #[derive(Debug, Clone, Deserialize)]
    pub struct Display {
        pub id: u32,
        pub main: bool,
        pub name: String,
        #[serde(default)]
        pub x: i32,
        #[serde(default)]
        pub y: i32,
        pub width: u32,
        pub height: u32,
        pub pixel_width: u32,
        pub pixel_height: u32,
    }

    #[derive(Debug, Clone, Deserialize)]
    pub struct Window {
        pub id: u32,
        pub app: String,
        pub title: String,
        #[serde(default)]
        pub pid: Option<u32>,
        #[serde(default)]
        pub x: i32,
        #[serde(default)]
        pub y: i32,
        pub width: u32,
        pub height: u32,
        pub pixel_width: u32,
        pub pixel_height: u32,
    }

    #[derive(Debug, Clone, Deserialize)]
    pub struct Info {
        pub screen: bool,
        /// `granted`, `denied`, `restricted` or `not_determined`.
        pub mic: String,
        pub mic_name: String,
        /// Every microphone, by its device's unique ID.
        #[serde(default)]
        pub mics: Vec<crate::mics::Mic>,
        pub displays: Vec<Display>,
        #[serde(default)]
        pub windows: Vec<Window>,
    }

    impl Info {
        /// `SHOWTELL_DISPLAY` picks a display by ID; otherwise the main display.
        pub fn chosen_display(&self) -> Option<&Display> {
            let wanted = std::env::var("SHOWTELL_DISPLAY").ok().and_then(|v| v.parse::<u32>().ok());
            match wanted {
                Some(id) => self.displays.iter().find(|d| d.id == id),
                None => self.displays.iter().find(|d| d.main).or(self.displays.first()),
            }
        }
    }

    /// `SHOWTELL_SCK`, else next to the running binary (inside the .app or in
    /// target/release), else on PATH.
    pub fn helper() -> PathBuf {
        if let Some(p) = std::env::var_os("SHOWTELL_SCK") {
            return p.into();
        }
        std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|d| d.join("showtell-sck")))
            .filter(|p| p.exists())
            .unwrap_or_else(|| "showtell-sck".into())
    }

    fn run(cmd: &str) -> Result<Info> {
        let out = Command::new(helper())
            .args([cmd, "--exclude-pid", &std::process::id().to_string()])
            .output()
            .with_context(|| format!("run {}", helper().display()))?;
        anyhow::ensure!(out.status.success(), "showtell-sck {cmd}: {}", String::from_utf8_lossy(&out.stderr).trim());
        serde_json::from_slice(&out.stdout).context("parse showtell-sck output")
    }

    pub fn info() -> Result<Info> {
        run("info")
    }

    /// Show the system prompts for Screen Recording and the microphone.
    pub fn request() -> Result<Info> {
        run("request")
    }
}

pub fn wall_us() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_micros() as u64).unwrap_or(0)
}

pub fn display_size(display: &str) -> Option<(u32, u32)> {
    let out = Command::new("xdpyinfo").args(["-display", display]).output().ok()?;
    sources::parse_xdpyinfo_dimensions(&String::from_utf8_lossy(&out.stdout))
}

fn pactl_default(key: &str) -> Option<String> {
    let out = Command::new("pactl").arg("info").output().ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|l| l.strip_prefix(&format!("{key}: ")).map(|s| s.trim().to_string()))
}

/// The files one capture segment writes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SegmentFiles {
    pub video: PathBuf,
    pub live_mic: PathBuf,
    pub live_system: Option<PathBuf>,
    /// Wall-clock µs at pts 0 of `video`. X11 ffmpeg stamps wall time itself,
    /// so 0 there. The macOS FIFO tracks count from the helper's start time.
    #[serde(default)]
    pub pts_epoch_us: u64,
    /// Why the microphone could not be recorded. Its track is silence then, and the screen records on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mic_missing: Option<String>,
}

impl SegmentFiles {
    pub fn in_dir(dir: &Path, index: usize, system: bool) -> Self {
        SegmentFiles {
            video: dir.join(format!("seg-{index:03}.mkv")),
            live_mic: dir.join(format!("live-mic-{index:03}.raw")),
            live_system: system.then(|| dir.join(format!("live-system-{index:03}.raw"))),
            pts_epoch_us: 0,
            mic_missing: None,
        }
    }
}

/// Screen, mic and system audio as separate tracks on one wall clock.
pub trait Capture: Send {
    /// May set `files.pts_epoch_us`, and `files.mic_missing` when the mic cannot be recorded.
    fn start_segment(&mut self, files: &mut SegmentFiles) -> Result<()>;
    fn stop_segment(&mut self) -> Result<()>;
    /// Why the running segment ended by itself, if it did.
    fn ended(&mut self) -> Option<String>;
}

pub struct FfmpegCapture {
    pub cfg: CaptureConfig,
    child: Option<Child>,
    helper: Option<(Child, ChildStdin)>,
    fake_mic_player: Option<(Child, Instant)>,
    fake_mic_played_ms: u64,
    log: PathBuf,
}

/// The FIFOs `showtell-sck` writes and ffmpeg reads for one segment.
fn sck_fifo(f: &SegmentFiles, track: &str) -> PathBuf {
    f.video.with_extension(format!("{track}.fifo"))
}

impl FfmpegCapture {
    pub fn new(cfg: CaptureConfig, log: PathBuf) -> Self {
        FfmpegCapture { cfg, child: None, helper: None, fake_mic_player: None, fake_mic_played_ms: 0, log }
    }

    fn args(&self, f: &SegmentFiles) -> Vec<String> {
        let c = &self.cfg;
        let mut a: Vec<String> = vec!["-hide_banner".into(), "-loglevel".into(), "warning".into(), "-y".into()];
        let s = |v: &str| v.to_string();
        let sck = c.backend == Backend::ScreenCaptureKit;
        // FIFO tracks count from pts 0 at the helper's start time, pts_epoch_us.
        // ffmpeg 9.1 applied -itsoffset to the rawvideo input but not to s16le.
        let sck_pcm = |fifo: PathBuf| {
            vec![s("-f"), s("s16le"), s("-sample_rate"), s("48000"), s("-ch_layout"), s("mono"), s("-i"), fifo.to_string_lossy().into_owned()]
        };
        // ffmpeg 9 accepts -thread_queue_size only on outputs, so the FIFO inputs go without it.
        let queue = |a: &mut Vec<String>| {
            if !sck {
                a.extend([s("-thread_queue_size"), s("1024")]);
            }
        };
        if sck {
            a.extend([
                s("-f"), s("rawvideo"), s("-pixel_format"), s("nv12"),
                s("-video_size"), format!("{}x{}", c.width, c.height), s("-framerate"), c.fps.to_string(),
                s("-i"), sck_fifo(f, "video").to_string_lossy().into_owned(),
            ]);
        } else {
            // A window is recorded as the screen area it covered when recording
            // started. x11grab's -window_id stops when the window shrinks or
            // closes, and on a compositing desktop it returns whatever covers
            // the window anyway.
            let (sw, sh) = c.source_size();
            let (ox, oy) = c.source_bounds.map(|[x, y, _, _]| (x.max(0), y.max(0))).unwrap_or((0, 0));
            a.extend([
                s("-thread_queue_size"), s("1024"), s("-f"), s("x11grab"), s("-framerate"), c.fps.to_string(),
                s("-video_size"), format!("{sw}x{sh}"), s("-draw_mouse"), s("1"),
                s("-i"), format!("{}+{ox},{oy}", c.display),
            ]);
        }
        let mic_input = match &c.fake_mic {
            // The fake mic player starts with the helper, so its samples count from the same pts 0.
            Some(_) if sck => sck_pcm(fake_mic_fifo(f)),
            Some(_) => vec![s("-f"), s("s16le"), s("-sample_rate"), s("48000"), s("-ch_layout"), s("mono"), s("-use_wallclock_as_timestamps"), s("1"),
                s("-i"), fake_mic_fifo(f).to_string_lossy().into_owned()],
            None if sck => sck_pcm(sck_fifo(f, "mic")),
            // Silence keeps the mic's place among the tracks, at the pace and on the clock of a pulse source.
            None if f.mic_missing.is_some() => {
                vec![s("-f"), s("lavfi"), s("-use_wallclock_as_timestamps"), s("1"), s("-i"), s("anullsrc=r=48000:cl=mono,arealtime")]
            }
            None => vec![s("-f"), s("pulse"), s("-use_wallclock_as_timestamps"), s("1"), s("-fragment_size"), s("1920"),
                s("-sample_rate"), s("48000"), s("-channels"), s("1"), s("-i"), c.mic.clone()],
        };
        queue(&mut a);
        a.extend(mic_input);
        if let Some(src) = &c.system {
            queue(&mut a);
            if sck {
                a.extend(sck_pcm(sck_fifo(f, "system")));
            } else {
                a.extend([
                    s("-f"), s("pulse"), s("-use_wallclock_as_timestamps"), s("1"),
                    s("-fragment_size"), s("1920"), s("-sample_rate"), s("48000"), s("-channels"), s("1"), s("-i"), src.clone(),
                ]);
            }
        }
        a.extend([s("-copyts"), s("-map"), s("0:v"), s("-map"), s("1:a")]);
        if c.system.is_some() {
            a.extend([s("-map"), s("2:a")]);
        }
        if !sck && c.source_size() != (c.width, c.height) {
            a.extend([s("-vf"), format!("scale={}:{}", c.width, c.height)]);
        }
        a.extend([s("-c:v"), s("libx264"), s("-preset"), s("ultrafast"), s("-tune"), s("zerolatency"), s("-crf"), s("23"), s("-pix_fmt"), s("yuv420p")]);
        if sck {
            a.extend([s("-colorspace"), s("bt709"), s("-color_primaries"), s("bt709"), s("-color_trc"), s("bt709"), s("-color_range"), s("tv")]);
        }
        // Written out every second, so a capture that is cut short loses no more than that.
        a.extend([s("-g"), s("60"), s("-c:a"), s("pcm_s16le"), s("-flush_packets"), s("1"), s("-cluster_time_limit"), s("1000"), f.video.to_string_lossy().into_owned()]);
        let raw = |input: &str, out: &Path| {
            vec![
                s("-map"), input.to_string(), s("-af"), s("asetpts=STARTPTS+N/SR/TB"), s("-ac"), s("1"), s("-ar"), s("16000"), s("-f"), s("s16le"),
                s("-flush_packets"), s("1"), out.to_string_lossy().into_owned(),
            ]
        };
        a.extend(raw("1:a", &f.live_mic));
        if let Some(p) = &f.live_system {
            a.extend(raw("2:a", p));
        }
        a
    }
}

impl Capture for FfmpegCapture {
    fn start_segment(&mut self, files: &mut SegmentFiles) -> Result<()> {
        if self.child.is_some() {
            bail!("a capture segment is already running");
        }
        let t0 = wall_us();
        if self.cfg.backend == Backend::ScreenCaptureKit {
            files.pts_epoch_us = t0;
        }
        // ffmpeg records nothing when one of its inputs cannot be opened, so a mic that is gone is replaced first.
        let pulse_mic = (self.cfg.backend == Backend::X11 && self.cfg.fake_mic.is_none()).then(|| mics::pulse_source(&self.cfg.mic, &self.cfg.mic_label));
        if let Some(PulseSource::Gone(why)) = &pulse_mic {
            files.mic_missing = Some(why.clone());
        }
        if let Some(file) = &self.cfg.fake_mic {
            let fifo = fake_mic_fifo(files);
            let _ = std::fs::remove_file(&fifo);
            let st = Command::new("mkfifo").arg(&fifo).status().context("mkfifo")?;
            anyhow::ensure!(st.success(), "mkfifo {}", fifo.display());
            let mut player = Command::new("ffmpeg");
            player
                .args(["-hide_banner", "-loglevel", "quiet", "-ss"])
                .arg(format!("{:.3}", self.fake_mic_played_ms as f64 / 1000.0))
                .arg("-i")
                .arg(file)
                .args(["-af", "apad,arealtime", "-f", "s16le", "-ar", "48000", "-ac", "1", "-y"])
                .arg(&fifo)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let player = spawn_tied(player).context("start the SHOWTELL_FAKE_MIC player")?;
            self.fake_mic_player = Some((player, Instant::now()));
        }
        let sck_tracks: Vec<(&str, PathBuf)> = match self.cfg.backend {
            Backend::X11 => vec![],
            Backend::ScreenCaptureKit => {
                let mut t = vec![("video", sck_fifo(files, "video"))];
                if self.cfg.fake_mic.is_none() {
                    t.push(("mic", sck_fifo(files, "mic")));
                }
                if self.cfg.system.is_some() {
                    t.push(("system", sck_fifo(files, "system")));
                }
                t
            }
        };
        for (_, fifo) in &sck_tracks {
            let _ = std::fs::remove_file(fifo);
            let st = Command::new("mkfifo").arg(fifo).status().context("mkfifo")?;
            anyhow::ensure!(st.success(), "mkfifo {}", fifo.display());
        }
        let log = std::fs::OpenOptions::new().create(true).append(true).open(&self.log)?;
        let logged = log.metadata()?.len();
        self.start_ffmpeg(files, &log)?;
        if pulse_mic == Some(PulseSource::Unknown) {
            if let Some(why) = self.mic_refused(logged) {
                files.mic_missing = Some(why);
                self.start_ffmpeg(files, &log)?;
            }
        }
        if !sck_tracks.is_empty() {
            match self.start_helper(&sck_tracks, t0, log) {
                Ok(no_mic) => files.mic_missing = no_mic,
                Err(e) => {
                    if let Some(mut c) = self.child.take() {
                        let _ = c.kill();
                        let _ = c.wait();
                    }
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    fn stop_segment(&mut self) -> Result<()> {
        let helper = self.stop_helper();
        let result = self.stop_ffmpeg().and(helper);
        if let Some((mut p, started)) = self.fake_mic_player.take() {
            let _ = p.kill();
            let _ = p.wait();
            self.fake_mic_played_ms += started.elapsed().as_millis() as u64;
        }
        result
    }

    fn ended(&mut self) -> Option<String> {
        let status = self.child.as_mut()?.try_wait().ok()??;
        // A signal comes from outside, and then the log has nothing on it.
        let log = std::fs::read_to_string(&self.log).unwrap_or_default();
        // ffmpeg 6 and later end with a line that does not name the input, after one that does.
        let says_what = |l: &&str| !l.trim().is_empty() && !l.starts_with("Error opening input files:");
        let last_words = log.lines().rev().find(says_what).filter(|_| status.code().is_some());
        Some(last_words.map_or_else(|| format!("ffmpeg ended with {status}"), |l| format!("ffmpeg ended with: {}", l.trim())))
    }
}

impl FfmpegCapture {
    fn start_ffmpeg(&mut self, files: &SegmentFiles, log: &std::fs::File) -> Result<()> {
        let mut ffmpeg = Command::new("ffmpeg");
        ffmpeg.args(self.args(files)).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(log.try_clone()?);
        self.child = Some(spawn_tied(ffmpeg).context("start ffmpeg")?);
        Ok(())
    }

    /// Without `pactl` to ask first, waits a second for ffmpeg to give up on a mic it cannot open, which it does
    /// at once. Gives why it did, from what it logged after `logged` bytes.
    fn mic_refused(&mut self, logged: u64) -> Option<String> {
        let until = Instant::now() + Duration::from_secs(1);
        while self.child.as_mut()?.try_wait().ok()?.is_none() {
            if Instant::now() > until {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let log = std::fs::read(&self.log).ok()?;
        let said = String::from_utf8_lossy(log.get(logged as usize..)?);
        let mic = &self.cfg.mic;
        // ffmpeg 7 names the input on a line of its own, and ffmpeg 6 before its error.
        let named = said.lines().any(|l| l.trim() == format!("Error opening input file {mic}.") || l.starts_with(&format!("{mic}: ")));
        if !named {
            return None;
        }
        self.child = None;
        let error = said.lines().find_map(|l| l.split_once("Error opening input: ").or_else(|| l.split_once(&format!("{mic}: ")))).map(|(_, e)| e.trim());
        Some(format!("the microphone \"{}\" could not be opened ({})", self.cfg.mic_label, error.unwrap_or("ffmpeg gave no reason")))
    }

    fn helper_args(&self, tracks: &[(&str, PathBuf)], t0: u64) -> Vec<String> {
        let c = &self.cfg;
        let mut args = vec!["capture".to_string()];
        if c.source_kind == SourceKind::Window {
            let wid = c.source_id.as_deref().unwrap_or(&c.display);
            args.extend(["--window".into(), wid.to_string()]);
        } else {
            let did = c.source_id.as_deref().unwrap_or(&c.display);
            args.extend(["--display".into(), did.to_string()]);
        }
        args.extend([
            "--width".into(),
            c.width.to_string(),
            "--height".into(),
            c.height.to_string(),
            "--fps".into(),
            c.fps.to_string(),
            "--start-us".into(),
            t0.to_string(),
            "--exclude-pid".into(),
            std::process::id().to_string(),
        ]);
        if !c.mic.is_empty() && c.fake_mic.is_none() {
            args.extend(["--mic-device".into(), c.mic.clone()]);
        }
        for (track, fifo) in tracks {
            args.push(format!("--{track}"));
            args.push(fifo.to_string_lossy().into_owned());
        }
        args
    }

    /// Gives why the helper records silence for the mic, which it says when it is ready.
    fn start_helper(&mut self, tracks: &[(&str, PathBuf)], t0: u64, log: std::fs::File) -> Result<Option<String>> {
        let mut cmd = Command::new(sck::helper());
        cmd.args(self.helper_args(tracks, t0));
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(log)
            .spawn()
            .with_context(|| format!("start {}", sck::helper().display()))?;
        let stdin = child.stdin.take().context("helper stdin")?;
        let stdout = child.stdout.take().context("helper stdout")?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(stdout).read_line(&mut line);
            let _ = tx.send(line);
        });
        // The first run may wait on the system's microphone prompt.
        let ready = rx.recv_timeout(Duration::from_secs(60)).unwrap_or_default();
        let no_mic = ready.trim().strip_prefix("ready no-mic: ").map(str::to_owned);
        if ready.trim() != "ready" && no_mic.is_none() {
            let _ = child.kill();
            let _ = child.wait();
            let log = std::fs::read_to_string(&self.log).unwrap_or_default();
            let why = log.lines().rev().find(|l| l.starts_with("showtell-sck:")).unwrap_or("showtell-sck did not start");
            bail!("{}", why.trim_start_matches("showtell-sck: "));
        }
        self.helper = Some((child, stdin));
        Ok(no_mic)
    }

    /// Closing stdin tells the helper to pad every track to now and exit, so
    /// ffmpeg sees end of file on each FIFO and finishes on its own.
    fn stop_helper(&mut self) -> Result<()> {
        let Some((mut child, stdin)) = self.helper.take() else { return Ok(()) };
        drop(stdin);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = child.try_wait()? {
                anyhow::ensure!(status.success(), "showtell-sck exited with {status}; see {}", self.log.display());
                return Ok(());
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                bail!("showtell-sck did not stop; see {}", self.log.display());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn stop_ffmpeg(&mut self) -> Result<()> {
        let Some(mut child) = self.child.take() else { return Ok(()) };
        if let Some(stdin) = child.stdin.as_mut() {
            let _ = stdin.write_all(b"q\n");
            let _ = stdin.flush();
        }
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            if let Some(status) = child.try_wait()? {
                if !status.success() && status.code() != Some(255) {
                    bail!("The capture did not stop cleanly: ffmpeg exited with {status}; see {}", self.log.display());
                }
                return Ok(());
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for FfmpegCapture {
    fn drop(&mut self) {
        let _ = self.stop_segment();
    }
}

fn fake_mic_fifo(files: &SegmentFiles) -> PathBuf {
    files.video.with_extension("fakemic.fifo")
}

/// Read the last `ms` of a growing 16 kHz s16le raw file.
pub fn tail_raw(path: &Path, ms: u64) -> Vec<f32> {
    audio_window(path, ms).map(|(_, samples)| samples).unwrap_or_default()
}

pub(crate) fn audio_window(path: &Path, ms: u64) -> Option<(u64, Vec<f32>)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len() & !1;
    let want = (ms * 32).min(len);
    f.seek(SeekFrom::Start(len - want)).ok()?;
    let mut buf = vec![0u8; want as usize];
    f.read_exact(&mut buf).ok()?;
    let samples = buf.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect();
    Some((len / 32, samples))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(backend: Backend, system: bool) -> CaptureConfig {
        CaptureConfig {
            backend,
            display: if backend == Backend::X11 { ":12".into() } else { "1".into() },
            display_name: None,
            source_kind: SourceKind::Display,
            source_id: None,
            source_app: None,
            source_title: None,
            source_bounds: None,
            width: 1920,
            height: 1200,
            source_px: None,
            fps: 30,
            mic: "default".into(),
            mic_label: "default".into(),
            fake_mic: None,
            system: system.then(|| "speakers.monitor".into()),
        }
    }

    #[test]
    fn retina_displays_scale_to_a_1920_long_edge() {
        assert_eq!(video_size(2880, 1800, 1920), (1920, 1200));
        assert_eq!(video_size(3024, 1964, 1920), (1920, 1246));
        assert_eq!(video_size(1920, 1080, 1920), (1920, 1080));
        assert_eq!(video_size(1366, 768, 1920), (1366, 768));
    }

    #[test]
    fn x11_ffmpeg_arguments_are_unchanged() {
        let f = SegmentFiles::in_dir(Path::new("/w"), 1, true);
        let got = FfmpegCapture::new(cfg(Backend::X11, true), "/w/log".into()).args(&f).join(" ");
        assert_eq!(
            got,
            "-hide_banner -loglevel warning -y -thread_queue_size 1024 -f x11grab -framerate 30 -video_size 1920x1200 -draw_mouse 1 -i :12+0,0 \
-thread_queue_size 1024 -f pulse -use_wallclock_as_timestamps 1 -fragment_size 1920 -sample_rate 48000 -channels 1 -i default \
-thread_queue_size 1024 -f pulse -use_wallclock_as_timestamps 1 -fragment_size 1920 -sample_rate 48000 -channels 1 -i speakers.monitor \
-copyts -map 0:v -map 1:a -map 2:a -c:v libx264 -preset ultrafast -tune zerolatency -crf 23 -pix_fmt yuv420p -g 60 -c:a pcm_s16le -flush_packets 1 -cluster_time_limit 1000 /w/seg-001.mkv \
-map 1:a -af asetpts=STARTPTS+N/SR/TB -ac 1 -ar 16000 -f s16le -flush_packets 1 /w/live-mic-001.raw \
-map 2:a -af asetpts=STARTPTS+N/SR/TB -ac 1 -ar 16000 -f s16le -flush_packets 1 /w/live-system-001.raw"
        );
    }

    #[test]
    fn screencapturekit_reads_three_fifos_from_pts_zero() {
        let f = SegmentFiles::in_dir(Path::new("/w"), 2, true);
        let a = FfmpegCapture::new(cfg(Backend::ScreenCaptureKit, true), "/w/log".into()).args(&f);
        let inputs: Vec<&str> = a.windows(2).filter(|w| w[0] == "-i").map(|w| w[1].as_str()).collect();
        assert_eq!(inputs, ["/w/seg-002.video.fifo", "/w/seg-002.mic.fifo", "/w/seg-002.system.fifo"]);
        assert!(!a.iter().any(|v| v == "-itsoffset" || v == "-use_wallclock_as_timestamps"), "tracks count from pts 0");
        assert!(a.windows(2).any(|w| w[0] == "-pixel_format" && w[1] == "nv12"));
        assert!(!a.iter().any(|v| v == "-thread_queue_size"), "ffmpeg 9 rejects -thread_queue_size on inputs");
        assert!(a.ends_with(&["/w/live-system-002.raw".to_string()]));
    }

    #[test]
    fn sessions_saved_before_backends_load_as_x11() {
        let old = r#"{"display":":12","width":1920,"height":1200,"fps":30,"mic":"m","mic_label":"m","system":null}"#;
        let c: CaptureConfig = serde_json::from_str(old).unwrap();
        assert_eq!(c.backend, Backend::X11);
        assert_eq!(c.backend.overlay(), Overlay::Burned);
        assert_eq!(c.source_size(), (1920, 1200));
    }

    #[test]
    fn resolution_presets_scale_and_keep_even_dimensions() {
        assert_eq!(Resolution::default(), Resolution::P1080);
        // 16:10 Retina display
        assert_eq!(Resolution::Native.video_size(2880, 1800), (2880, 1800));
        assert_eq!(Resolution::P1080.video_size(2880, 1800), (1920, 1200));
        assert_eq!(Resolution::P720.video_size(2880, 1800), (1280, 800));
        // 14" MacBook Pro Retina
        assert_eq!(Resolution::Native.video_size(3024, 1964), (3024, 1964));
        assert_eq!(Resolution::P1080.video_size(3024, 1964), (1920, 1246));
        assert_eq!(Resolution::P720.video_size(3024, 1964), (1280, 830));
        // 16:9 1080p display
        assert_eq!(Resolution::P1080.video_size(1920, 1080), (1920, 1080));
        assert_eq!(Resolution::P720.video_size(1920, 1080), (1280, 720));
        // Portrait display keeps its shape and caps the long edge
        assert_eq!(Resolution::P720.video_size(1080, 1920), (720, 1280));
        // Small display never upscales
        assert_eq!(Resolution::P720.video_size(1024, 768), (1024, 768));
        // Odd dimensions clamp to even for H.264
        for r in Resolution::ALL {
            let (w, h) = r.video_size(1365, 767);
            assert!(w >= 2 && w % 2 == 0 && h >= 2 && h % 2 == 0, "{r}: {w}x{h}");
        }
    }

    #[test]
    fn resolution_parses_and_formats() {
        for r in Resolution::ALL {
            assert_eq!(r.to_string().parse::<Resolution>().unwrap(), r);
        }
        assert_eq!("NATIVE".parse::<Resolution>().unwrap(), Resolution::Native);
        assert_eq!("720P".parse::<Resolution>().unwrap(), Resolution::P720);
        assert!("4k".parse::<Resolution>().is_err());
    }

    #[test]
    fn x11_scales_when_video_differs_from_source() {
        let mut c = cfg(Backend::X11, false);
        c.source_px = Some([1920, 1200]);
        c.width = 1280;
        c.height = 800;
        let f = SegmentFiles::in_dir(Path::new("/w"), 1, false);
        let a = FfmpegCapture::new(c, "/w/log".into()).args(&f);
        assert!(a.windows(2).any(|w| w[0] == "-video_size" && w[1] == "1920x1200"), "x11grab captures full source: {a:?}");
        assert!(a.windows(2).any(|w| w[0] == "-vf" && w[1] == "scale=1280:800"), "ffmpeg scales to target: {a:?}");
    }

    #[test]
    fn x11_monitor_offset_and_window_area_args_and_scaling() {
        use crate::sources::{DisplaySource, WindowSource};

        let mon = ResolvedTarget::Display(DisplaySource {
            id: "DP-1".into(),
            name: "DP-1".into(),
            main: false,
            x: 1920,
            y: 0,
            width: 2560,
            height: 1440,
            pixel_width: 2560,
            pixel_height: 1440,
        });
        let c = CaptureConfig::build_for_target(Backend::X11, ":1".into(), &mon, Resolution::P1080, "mic".into(), "mic".into(), None, None);
        assert_eq!((c.width, c.height), (1920, 1080));
        let f = SegmentFiles::in_dir(Path::new("/w"), 1, false);
        let a = FfmpegCapture::new(c.clone(), "/w/log".into()).args(&f);
        assert!(a.windows(2).any(|w| w[0] == "-i" && w[1] == ":1+1920,0"), "secondary monitor offset: {a:?}");
        assert!(a.windows(2).any(|w| w[0] == "-video_size" && w[1] == "2560x1440"));
        assert!(a.windows(2).any(|w| w[0] == "-vf" && w[1] == "scale=1920:1080"));
        let ms = c.manifest_source();
        assert_eq!(ms.kind, SourceKind::Display);
        assert_eq!(ms.id.as_deref(), Some("DP-1"));
        assert_eq!(ms.name, "DP-1");
        assert_eq!((ms.width_px, ms.height_px), (2560, 1440));
        assert!(ms.app.is_none() && ms.title.is_none());

        let win = ResolvedTarget::Window(WindowSource {
            id: "0x2a00003".into(),
            app: "Brave-browser".into(),
            title: "Checkout".into(),
            x: 66,
            y: 32,
            width: 1441,
            height: 901,
            pixel_width: 1441,
            pixel_height: 901,
            pid: Some(42),
        });
        let c = CaptureConfig::build_for_target(Backend::X11, ":1".into(), &win, Resolution::P720, "mic".into(), "mic".into(), None, None);
        assert_eq!((c.width, c.height), (1280, 800));
        assert_eq!(c.logical_bounds(), [66, 32, 1441, 901], "the draw surface sits on the recorded area");
        let a = FfmpegCapture::new(c.clone(), "/w/log".into()).args(&f);
        // The window's on-screen area is grabbed from the root, like a monitor.
        assert!(a.windows(2).any(|w| w[0] == "-i" && w[1] == ":1+66,32"), "window area offset: {a:?}");
        assert!(a.windows(2).any(|w| w[0] == "-video_size" && w[1] == "1441x901"), "window area size: {a:?}");
        assert!(!a.iter().any(|v| v == "-window_id"), "x11grab -window_id dies when the window shrinks: {a:?}");
        assert!(a.windows(2).any(|w| w[0] == "-vf" && w[1] == "scale=1280:800"));
        let ms = c.manifest_source();
        assert_eq!(ms.kind, SourceKind::Window);
        assert_eq!(ms.id.as_deref(), Some("0x2a00003"));
        assert_eq!(ms.name, "Brave-browser — Checkout");
        assert_eq!(ms.app.as_deref(), Some("Brave-browser"));
        assert_eq!(ms.title.as_deref(), Some("Checkout"));
        assert_eq!((ms.width_px, ms.height_px), (1441, 901));
    }

    #[test]
    fn a_saved_mic_records_while_it_is_connected_and_the_default_does_when_it_is_gone() {
        let f = SegmentFiles::in_dir(Path::new("/w"), 1, false);
        let mic_input = |c: &CaptureConfig| {
            let a = FfmpegCapture::new(c.clone(), "/w/log".into()).args(&f);
            a.windows(2).filter(|w| w[0] == "-i").nth(1).map(|w| w[1].clone()).unwrap()
        };
        let shure = Mic { id: "alsa_input.usb-Shure_MV7-00.mono-fallback".into(), name: "alsa_input.usb-Shure_MV7-00.mono-fallback".into() };
        let mut c = cfg(Backend::X11, false);
        assert_eq!(c.choose_mic(Some(&shure), &[shure.clone()]), None);
        assert_eq!((mic_input(&c), c.mic_label.as_str()), (shure.id.clone(), shure.name.as_str()));

        let mut c = cfg(Backend::X11, false);
        let said = c.choose_mic(Some(&shure), &[Mic { id: "mic".into(), name: "mic".into() }]);
        assert_eq!(mic_input(&c), "default", "the system default records in its place");
        assert_eq!(said.as_deref(), Some("The microphone \"alsa_input.usb-Shure_MV7-00.mono-fallback\" is not connected, so the system default records: default."));

        // macOS names the device to the helper, and the default by naming none.
        let tracks = vec![("video", PathBuf::from("/w/seg-001.video.fifo"))];
        let mut c = cfg(Backend::ScreenCaptureKit, false);
        (c.mic, c.mic_label) = (String::new(), "MacBook Pro Microphone".into());
        assert!(!FfmpegCapture::new(c.clone(), "/w/log".into()).helper_args(&tracks, 1).contains(&"--mic-device".to_string()));
        let yeti = Mic { id: "AppleUSBAudioEngine:Blue:Yeti:1".into(), name: "Yeti Stereo Microphone".into() };
        c.choose_mic(Some(&yeti), &[yeti.clone()]);
        let a = FfmpegCapture::new(c.clone(), "/w/log".into()).helper_args(&tracks, 1);
        assert!(a.windows(2).any(|w| w[0] == "--mic-device" && w[1] == yeti.id), "{a:?}");
        assert_eq!(c.mic_label, "Yeti Stereo Microphone");
    }

    #[test]
    fn sck_helper_args_switch_between_display_and_window() {
        use crate::sources::WindowSource;

        let tracks = vec![("video", PathBuf::from("/w/seg-001.video.fifo"))];
        let d_cfg = cfg(Backend::ScreenCaptureKit, false);
        let d_args = FfmpegCapture::new(d_cfg, "/w/log".into()).helper_args(&tracks, 12345);
        assert!(d_args.windows(2).any(|w| w[0] == "--display" && w[1] == "1"));
        assert!(!d_args.iter().any(|x| x == "--window"));

        let win = ResolvedTarget::Window(WindowSource {
            id: "4123".into(),
            app: "Safari".into(),
            title: "Docs".into(),
            x: 100,
            y: 80,
            width: 1200,
            height: 800,
            pixel_width: 2400,
            pixel_height: 1600,
            pid: Some(99),
        });
        let w_cfg = CaptureConfig::build_for_target(Backend::ScreenCaptureKit, "4123".into(), &win, Resolution::P1080, String::new(), "mic".into(), None, None);
        assert_eq!((w_cfg.width, w_cfg.height), (1920, 1280));
        let w_args = FfmpegCapture::new(w_cfg.clone(), "/w/log".into()).helper_args(&tracks, 12345);
        assert!(w_args.windows(2).any(|w| w[0] == "--window" && w[1] == "4123"), "{w_args:?}");
        assert!(!w_args.iter().any(|x| x == "--display"));
        let ms = w_cfg.manifest_source();
        assert_eq!(ms.kind, SourceKind::Window);
        assert_eq!(ms.id.as_deref(), Some("4123"));
        assert_eq!(ms.app.as_deref(), Some("Safari"));
        assert_eq!(ms.title.as_deref(), Some("Docs"));
    }
}
