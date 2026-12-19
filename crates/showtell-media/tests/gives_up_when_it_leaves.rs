//! A process that leaves while it makes a bundle takes the ffmpeg and the unfinished folder along.
//! In a file of its own, because nothing can be made in the process afterwards.

use showtell_media::{importer, making};
use std::path::Path;
use std::time::{Duration, Instant};

#[test]
fn giving_up_an_import_ends_its_ffmpeg_and_removes_its_folder() {
    let dir = std::env::temp_dir().join(format!("showtell-gives-up-{}", std::process::id()));
    let library = dir.join("library");
    std::fs::create_dir_all(&library).unwrap();
    let (video, srt) = (dir.join("call.mp4"), dir.join("call.srt"));
    let size = "testsrc2=size=1920x1080:rate=30:duration=60";
    showtell_media::ffmpeg::run(&["-f", "lavfi", "-i", size, "-c:v", "libx264", "-preset", "ultrafast", &video.to_string_lossy()]).unwrap();
    std::fs::write(&srt, "1\n00:00:00,500 --> 00:00:01,500\nHello\n").unwrap();
    let import = std::thread::spawn({
        let (video, srt, library) = (video.clone(), srt.clone(), library.clone());
        move || importer::import_media(&video, &srt, &library, None, Default::default())
    });
    let folders = |library: &Path| std::fs::read_dir(library).unwrap().flatten().map(|e| e.path()).collect::<Vec<_>>();
    let began = Instant::now();
    while !folders(&library).iter().any(|d| std::fs::metadata(d.join("source.mp4")).is_ok_and(|m| m.len() > 0)) {
        assert!(began.elapsed() < Duration::from_secs(30), "the import encodes");
        std::thread::sleep(Duration::from_millis(20));
    }
    let asked = Instant::now();
    making::give_up();
    assert!(asked.elapsed() < Duration::from_secs(2), "{:?}", asked.elapsed());
    assert_eq!(folders(&library), Vec::<std::path::PathBuf>::new());
    assert!(import.join().unwrap().is_err(), "ffmpeg was ended");
    assert!(importer::import_media(&video, &srt, &library, None, Default::default()).is_err(), "nothing starts after that");
    assert_eq!(folders(&library), Vec::<std::path::PathBuf>::new());
    std::fs::remove_dir_all(&dir).unwrap();
}
