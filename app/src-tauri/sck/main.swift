// showtell-sck: the macOS capture source for showtell.
//
//   showtell-sck info [--exclude-pid PID]     JSON with permissions, microphones, displays and windows
//   showtell-sck request [--exclude-pid PID]  ask for Screen Recording and Microphone access, then print info
//   showtell-sck capture (--display ID | --window ID) --width W --height H --fps N --start-us T0
//                        --video FIFO [--mic FIFO [--mic-device ID]] [--system FIFO] [--exclude-pid PID]
//   showtell-sck still (--display ID | --window ID) --width W --height H [--exclude-pid PID]
//   showtell-sck watch [--exclude-pid PID] [--window ID]
//
// capture writes raw NV12 frames at a constant rate starting at wall time T0, and
// 48 kHz mono s16le audio placed by sample position from T0. ffmpeg reads each FIFO
// with -itsoffset T0, so every track lands on the same wall clock as the rest of
// showtell. Closing stdin stops the capture; the tracks are padded to that moment.
// It prints "ready" once it records. A microphone it cannot record is silence, and
// then the line is "ready no-mic: " and why.
//
// still prints one image for the setup screen's live preview: the line "showtell-still W H"
// and then W*H BGRA pixels, shrunk to W x H by ScreenCaptureKit. It exits with status 4 when
// Screen Recording is off. Nothing keeps running afterwards.
//
// watch prints one JSON line when the app in front or its window title changes, one for each
// mouse press with the window under it, and with --window that window's area when it moves.
// It watches mouse presses only and never reads the keyboard. Closing stdin stops it.

import AVFoundation
import AppKit
import CoreGraphics
import CoreMedia
import Foundation
import ScreenCaptureKit

setvbuf(stdout, nil, _IOLBF, 0)
signal(SIGPIPE, SIG_IGN)

func log(_ msg: String) {
    FileHandle.standardError.write(("showtell-sck: " + msg + "\n").data(using: .utf8)!)
}

func fail(_ msg: String, code: Int32 = 1) -> Never {
    log(msg)
    exit(code)
}

func printJSON(_ obj: Any) {
    let data = try! JSONSerialization.data(withJSONObject: obj, options: [.sortedKeys])
    FileHandle.standardOutput.write(data)
    FileHandle.standardOutput.write("\n".data(using: .utf8)!)
}

func wallNow() -> Double { Date().timeIntervalSince1970 }

/// Exit status of `still` when Screen Recording is off. showtell shows it as how to turn it on.
let exitPermission: Int32 = 4
let screenPermissionOff = "Screen Recording permission is off for showtell. Turn it on in System Settings > Privacy & Security > Screen Recording, then restart showtell."

func micStatus() -> String {
    switch AVCaptureDevice.authorizationStatus(for: .audio) {
    case .authorized: return "granted"
    case .denied: return "denied"
    case .restricted: return "restricted"
    case .notDetermined: return "not_determined"
    @unknown default: return "unknown"
    }
}

struct DisplayGeom {
    let x: Double
    let y: Double
    let width: Double
    let height: Double
    let scale: Double
    let main: Bool
}

func displayGeoms() -> ([[String: Any]], [DisplayGeom]) {
    var count: UInt32 = 0
    CGGetActiveDisplayList(0, nil, &count)
    var ids = [CGDirectDisplayID](repeating: 0, count: Int(count))
    CGGetActiveDisplayList(count, &ids, &count)
    var names: [CGDirectDisplayID: String] = [:]
    for screen in NSScreen.screens {
        if let n = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber {
            names[CGDirectDisplayID(n.uint32Value)] = screen.localizedName
        }
    }
    var dicts: [[String: Any]] = []
    var geoms: [DisplayGeom] = []
    for id in ids {
        let b = CGDisplayBounds(id)
        let mode = CGDisplayCopyDisplayMode(id)
        let pw = mode?.pixelWidth ?? Int(b.width)
        let ph = mode?.pixelHeight ?? Int(b.height)
        let isMain = CGDisplayIsMain(id) != 0
        dicts.append([
            "id": Int(id), "main": isMain, "name": names[id] ?? "Display \(id)",
            "x": Int(b.origin.x), "y": Int(b.origin.y), "width": Int(b.width), "height": Int(b.height),
            "pixel_width": pw, "pixel_height": ph,
        ])
        let scale = b.width > 0 ? Double(pw) / Double(b.width) : 1.0
        geoms.append(DisplayGeom(x: b.origin.x, y: b.origin.y, width: b.width, height: b.height, scale: scale, main: isMain))
    }
    return (dicts, geoms)
}

func scaleForFrame(_ frame: CGRect, geoms: [DisplayGeom]) -> Double {
    let cx = frame.midX
    let cy = frame.midY
    if let hit = geoms.first(where: { cx >= $0.x && cx < $0.x + $0.width && cy >= $0.y && cy < $0.y + $0.height }) {
        return hit.scale
    }
    return geoms.first(where: { $0.main })?.scale ?? geoms.first?.scale ?? 1.0
}

let excludedBundles: Set<String> = [
    "dev.showtell.app",
    "com.apple.dock",
    "com.apple.WindowManager",
    "com.apple.controlcenter",
    "com.apple.notificationcenterui",
    "com.apple.SystemUIServer",
    "com.apple.Spotlight",
    "com.apple.loginwindow",
    "com.apple.screencaptureui",
]

func shareableWindows(geoms: [DisplayGeom], excludePid: Int32?) -> [[String: Any]] {
    guard CGPreflightScreenCaptureAccess() else { return [] }
    let myPid = ProcessInfo.processInfo.processIdentifier
    var result: [[String: Any]] = []
    let sem = DispatchSemaphore(value: 0)
    Task.detached {
        defer { sem.signal() }
        do {
            let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
            var out: [[String: Any]] = []
            for w in content.windows {
                guard w.isOnScreen, w.windowLayer == 0 else { continue }
                guard w.frame.width >= 120, w.frame.height >= 80 else { continue }
                guard let app = w.owningApplication else { continue }
                if app.processID == myPid { continue }
                if let ex = excludePid, app.processID == ex { continue }
                if excludedBundles.contains(app.bundleIdentifier) { continue }
                let appName = app.applicationName.trimmingCharacters(in: .whitespacesAndNewlines)
                let lowerApp = appName.lowercased()
                if lowerApp == "showtell" || lowerApp == "showtell-app" { continue }
                let title = (w.title ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                if title.isEmpty { continue }
                let scale = scaleForFrame(w.frame, geoms: geoms)
                let pw = max(Int((w.frame.width * scale).rounded()), 1)
                let ph = max(Int((w.frame.height * scale).rounded()), 1)
                out.append([
                    "id": Int(w.windowID),
                    "app": appName,
                    "title": title,
                    "pid": Int(app.processID),
                    "x": Int(w.frame.origin.x.rounded()),
                    "y": Int(w.frame.origin.y.rounded()),
                    "width": Int(w.frame.width.rounded()),
                    "height": Int(w.frame.height.rounded()),
                    "pixel_width": pw,
                    "pixel_height": ph,
                ])
            }
            result = out
        } catch {
            log("list windows: \(error.localizedDescription)")
        }
    }
    _ = sem.wait(timeout: .now() + 5.0)
    return result
}

/// Every microphone, by its device's unique ID.
func microphones() -> [[String: Any]] {
    let types: [AVCaptureDevice.DeviceType]
    if #available(macOS 14.0, *) {
        types = [.microphone, .external]
    } else {
        types = [.builtInMicrophone, .externalUnknown]
    }
    let found = AVCaptureDevice.DiscoverySession(deviceTypes: types, mediaType: .audio, position: .unspecified).devices
    return found.map { ["id": $0.uniqueID, "name": $0.localizedName] }
}

func info(excludePid: Int32? = nil) -> [String: Any] {
    let (displayList, geoms) = displayGeoms()
    return [
        "screen": CGPreflightScreenCaptureAccess(),
        "mic": micStatus(),
        "mic_name": AVCaptureDevice.default(for: .audio)?.localizedName ?? "",
        "mics": microphones(),
        "displays": displayList,
        "windows": shareableWindows(geoms: geoms, excludePid: excludePid),
    ]
}

func requestMic() -> Bool {
    if AVCaptureDevice.authorizationStatus(for: .audio) == .authorized { return true }
    let sem = DispatchSemaphore(value: 0)
    var ok = false
    AVCaptureDevice.requestAccess(for: .audio) { granted in
        ok = granted
        sem.signal()
    }
    sem.wait()
    return ok
}

/// Write all of `n` bytes, or return false once the reader has gone.
func writeAll(_ fd: Int32, _ ptr: UnsafeRawPointer, _ n: Int) -> Bool {
    var done = 0
    while done < n {
        let r = Darwin.write(fd, ptr + done, n - done)
        if r < 0 {
            if errno == EINTR { continue }
            return false
        }
        done += r
    }
    return true
}

func openFifo(_ path: String) -> Int32 {
    let fd = Darwin.open(path, O_WRONLY)
    if fd < 0 { fail("open \(path): \(String(cString: strerror(errno)))") }
    return fd
}

/// Host clock (mach time, which ScreenCaptureKit and AVCaptureSession stamp buffers
/// with) to wall-clock seconds. Measured once, so durations stay on the host clock.
let hostToWall: Double = wallNow() - CMClockGetTime(CMClockGetHostTimeClock()).seconds

func bufferWall(_ sb: CMSampleBuffer, frames: Int, rate: Double) -> Double {
    let pts = CMSampleBufferGetPresentationTimeStamp(sb)
    let now = wallNow()
    let arrivalStart = now - Double(frames) / rate
    guard pts.isValid else { return arrivalStart }
    let w = pts.seconds + hostToWall
    return abs(w - now) < 2 ? w : arrivalStart
}

/// Any linear PCM buffer to mono Int16 at its own rate.
func monoInt16(_ sb: CMSampleBuffer) -> (samples: [Int16], rate: Double)? {
    guard let fmt = CMSampleBufferGetFormatDescription(sb),
          let asbd = CMAudioFormatDescriptionGetStreamBasicDescription(fmt)?.pointee,
          asbd.mFormatID == kAudioFormatLinearPCM else { return nil }
    let frames = CMSampleBufferGetNumSamples(sb)
    if frames == 0 { return ([], asbd.mSampleRate) }
    let channels = Int(asbd.mChannelsPerFrame)
    let isFloat = asbd.mFormatFlags & kAudioFormatFlagIsFloat != 0
    let nonInterleaved = asbd.mFormatFlags & kAudioFormatFlagIsNonInterleaved != 0
    let bits = Int(asbd.mBitsPerChannel)
    guard (isFloat && bits == 32) || (!isFloat && bits == 16) else { return nil }

    let abl = AudioBufferList.allocate(maximumBuffers: max(channels, 1))
    defer { free(abl.unsafeMutablePointer) }
    var block: CMBlockBuffer?
    let st = CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(
        sb, bufferListSizeNeededOut: nil, bufferListOut: abl.unsafeMutablePointer,
        bufferListSize: AudioBufferList.sizeInBytes(maximumBuffers: max(channels, 1)),
        blockBufferAllocator: nil, blockBufferMemoryAllocator: nil,
        flags: kCMSampleBufferFlag_AudioBufferList_Assure16ByteAlignment, blockBufferOut: &block)
    guard st == noErr else { return nil }

    func sample(_ buf: AudioBuffer, _ i: Int) -> Float {
        if isFloat { return buf.mData!.assumingMemoryBound(to: Float.self)[i] }
        return Float(buf.mData!.assumingMemoryBound(to: Int16.self)[i]) / 32768
    }
    var out = [Int16](repeating: 0, count: frames)
    for f in 0..<frames {
        var sum: Float = 0
        for c in 0..<channels {
            sum += nonInterleaved ? sample(abl[c], f) : sample(abl[0], f * channels + c)
        }
        let v = max(-1, min(1, sum / Float(max(channels, 1))))
        out[f] = Int16(v * 32767)
    }
    return (out, asbd.mSampleRate)
}

/// One audio FIFO. Samples land at their position from T0; gaps become silence and
/// overlaps are dropped, so the track length always equals elapsed wall time.
final class AudioSink {
    static let rate = 48000.0
    let queue: DispatchQueue
    let t0: Double
    var fd: Int32 = -1
    var written: Int64 = 0
    var timer: DispatchSourceTimer?

    init(path: String, label: String, t0: Double) {
        self.t0 = t0
        queue = DispatchQueue(label: "showtell.\(label)")
        queue.async { self.fd = openFifo(path) }
        let t = DispatchSource.makeTimerSource(queue: queue)
        t.schedule(deadline: .now() + 0.1, repeating: 0.1)
        t.setEventHandler { [unowned self] in self.padTo(wallNow() - 0.3) }
        t.resume()
        timer = t
    }

    private func put(_ samples: ArraySlice<Int16>) {
        guard !samples.isEmpty else { return }
        let ok = samples.withUnsafeBytes { writeAll(fd, $0.baseAddress!, $0.count) }
        if !ok { fail("ffmpeg stopped reading audio", code: 3) }
        written += Int64(samples.count)
    }

    private func position(_ wall: Double) -> Int64 { Int64(((wall - t0) * AudioSink.rate).rounded()) }

    private func padTo(_ wall: Double) { padSamples(to: position(wall)) }

    private func padSamples(to due: Int64) {
        while written < due {
            put(ArraySlice(repeating: 0, count: Int(min(due - written, 4800))))
        }
    }

    func push(_ sb: CMSampleBuffer) {
        guard let (samples, rate) = monoInt16(sb) else { return }
        let resampled: [Int16]
        if rate == AudioSink.rate {
            resampled = samples
        } else {
            let n = Int(Double(samples.count) * AudioSink.rate / rate)
            resampled = (0..<n).map { samples[min(samples.count - 1, Int(Double($0) * rate / AudioSink.rate))] }
        }
        let start = bufferWall(sb, frames: samples.count, rate: rate)
        queue.async {
            let slack: Int64 = 2400
            var pos = self.position(start)
            var s = resampled[...]
            if pos < 0 {
                s = s.dropFirst(Int(-pos))
                pos = 0
            }
            if pos > self.written + slack {
                self.padSamples(to: pos)
            } else if pos < self.written - slack {
                s = s.dropFirst(Int(self.written - pos))
            }
            self.put(s)
        }
    }

    func finish(at stop: Double) {
        queue.sync {
            timer?.cancel()
            padTo(stop)
            close(fd)
        }
    }
}

/// The video FIFO: frame k is the newest captured image at T0 + k/fps.
final class VideoSink {
    let width: Int, height: Int, fps: Double, t0: Double
    let cond = NSCondition()
    var latest: Data?
    var stopAt: Double?
    let done = DispatchSemaphore(value: 0)

    init(path: String, width: Int, height: Int, fps: Int, t0: Double) {
        self.width = width
        self.height = height
        self.fps = Double(fps)
        self.t0 = t0
        Thread.detachNewThread { self.run(path) }
    }

    func offer(_ pb: CVPixelBuffer) {
        CVPixelBufferLockBaseAddress(pb, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(pb, .readOnly) }
        guard CVPixelBufferGetPlaneCount(pb) == 2,
              CVPixelBufferGetWidthOfPlane(pb, 0) == width,
              CVPixelBufferGetHeightOfPlane(pb, 0) == height else {
            log("skipped a frame of unexpected size \(CVPixelBufferGetWidth(pb))x\(CVPixelBufferGetHeight(pb))")
            return
        }
        var data = Data(count: width * height * 3 / 2)
        data.withUnsafeMutableBytes { dst in
            var o = 0
            for (plane, rows) in [(0, height), (1, height / 2)] {
                let base = CVPixelBufferGetBaseAddressOfPlane(pb, plane)!
                let stride = CVPixelBufferGetBytesPerRowOfPlane(pb, plane)
                for r in 0..<rows {
                    memcpy(dst.baseAddress! + o, base + r * stride, width)
                    o += width
                }
            }
        }
        cond.lock()
        latest = data
        cond.signal()
        cond.unlock()
    }

    func stop(at wall: Double) {
        cond.lock()
        stopAt = wall
        cond.signal()
        cond.unlock()
        done.wait()
    }

    private func run(_ path: String) {
        let fd = openFifo(path)
        var k: Int64 = 0
        while true {
            cond.lock()
            while latest == nil && stopAt == nil { cond.wait() }
            let frame = latest
            let end = stopAt
            cond.unlock()
            let now = wallNow()
            let horizon = end ?? now
            let due = Int64(((horizon - t0) * fps).rounded(.down))
            if let frame, k <= due {
                let ok = frame.withUnsafeBytes { writeAll(fd, $0.baseAddress!, $0.count) }
                if !ok { fail("ffmpeg stopped reading video", code: 3) }
                k += 1
                continue
            }
            if end != nil { break }
            let next = t0 + Double(k) / fps
            cond.lock()
            if stopAt == nil { _ = cond.wait(until: Date(timeIntervalSince1970: next)) }
            cond.unlock()
        }
        close(fd)
        done.signal()
    }
}

final class Capture: NSObject, SCStreamOutput, SCStreamDelegate, AVCaptureAudioDataOutputSampleBufferDelegate {
    var video: VideoSink?
    var system: AudioSink?
    var mic: AudioSink?

    func stream(_ stream: SCStream, didOutputSampleBuffer sb: CMSampleBuffer, of type: SCStreamOutputType) {
        guard sb.isValid else { return }
        switch type {
        case .screen:
            guard let attachments = CMSampleBufferGetSampleAttachmentsArray(sb, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
                  let raw = attachments.first?[.status] as? Int,
                  SCFrameStatus(rawValue: raw) == .complete,
                  let pb = CMSampleBufferGetImageBuffer(sb) else { return }
            video?.offer(pb)
        case .audio:
            system?.push(sb)
        default:
            break
        }
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        fail("ScreenCaptureKit stopped: \(error.localizedDescription)", code: 2)
    }

    func captureOutput(_ output: AVCaptureOutput, didOutput sb: CMSampleBuffer, from connection: AVCaptureConnection) {
        mic?.push(sb)
    }
}

/// A session that records the microphone `deviceID`, or the default one without it. Else why there is none.
func micSession(deviceID: String?, delegate: Capture) -> (AVCaptureSession?, String?) {
    if !requestMic() {
        return (nil, "microphone permission is off for showtell; turn it on in System Settings > Privacy & Security > Microphone")
    }
    let device: AVCaptureDevice?
    if let id = deviceID {
        device = AVCaptureDevice(uniqueID: id)
    } else {
        device = AVCaptureDevice.default(for: .audio)
    }
    guard let dev = device else {
        return (nil, deviceID == nil ? "no microphone was found" : "the chosen microphone is not connected")
    }
    let s = AVCaptureSession()
    do {
        s.addInput(try AVCaptureDeviceInput(device: dev))
    } catch {
        return (nil, "the microphone \(dev.localizedName) could not be opened (\(error.localizedDescription))")
    }
    let out = AVCaptureAudioDataOutput()
    out.audioSettings = [
        AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 48000, AVNumberOfChannelsKey: 1,
        AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false, AVLinearPCMIsBigEndianKey: false,
        AVLinearPCMIsNonInterleaved: false,
    ]
    out.setSampleBufferDelegate(delegate, queue: DispatchQueue(label: "showtell.mic.in"))
    s.addOutput(out)
    return (s, nil)
}

func arg(_ name: String, _ args: [String]) -> String? {
    guard let i = args.firstIndex(of: "--" + name), i + 1 < args.count else { return nil }
    return args[i + 1]
}

func capture(_ args: [String]) {
    func need(_ n: String) -> String {
        guard let v = arg(n, args) else { fail("missing --\(n)") }
        return v
    }
    let displayArg = arg("display", args)
    let windowArg = arg("window", args)
    let displayID = displayArg.flatMap { UInt32($0) }
    let windowID = windowArg.flatMap { UInt32($0) }
    if (displayArg == nil && windowArg == nil) || (displayArg != nil && windowArg != nil) {
        fail("pass exactly one of --display or --window")
    }
    if displayArg != nil && displayID == nil { fail("bad --display value") }
    if windowArg != nil && windowID == nil { fail("bad --window value") }
    guard let width = Int(need("width")), let height = Int(need("height")),
          let fps = Int(need("fps")), let startUs = Double(need("start-us")) else { fail("bad numeric argument") }
    let t0 = startUs / 1e6
    let excludePid = arg("exclude-pid", args).flatMap { Int32($0) }
    if !CGPreflightScreenCaptureAccess() {
        fail(screenPermissionOff)
    }

    let cap = Capture()
    var session: AVCaptureSession?
    var noMic: String?
    if let micPath = arg("mic", args) {
        // Without a session the sink pads the track with silence, and the screen records on.
        (session, noMic) = micSession(deviceID: arg("mic-device", args), delegate: cap)
        if let why = noMic { log("no mic audio: \(why)") }
        cap.mic = AudioSink(path: micPath, label: "mic", t0: t0)
    }
    cap.video = VideoSink(path: need("video"), width: width, height: height, fps: fps, t0: t0)
    let systemPath = arg("system", args)
    if let p = systemPath { cap.system = AudioSink(path: p, label: "system", t0: t0) }

    var stream: SCStream?
    let started = DispatchSemaphore(value: 0)
    Task.detached {
        do {
            let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: windowID == nil)
            let filter: SCContentFilter
            let targetDesc: String
            if let windowID = windowID {
                guard let win = content.windows.first(where: { $0.windowID == windowID }) else {
                    fail("window \(windowID) is not available")
                }
                filter = SCContentFilter(desktopIndependentWindow: win)
                targetDesc = "window \(windowID)"
            } else if let displayID = displayID {
                guard let display = content.displays.first(where: { $0.displayID == displayID }) else {
                    fail("display \(displayID) is not available")
                }
                let ours = content.applications.filter { $0.processID == excludePid }
                filter = SCContentFilter(display: display, excludingApplications: ours, exceptingWindows: [])
                targetDesc = "display \(displayID), excluding \(ours.count) app(s)"
            } else {
                fail("missing --display or --window")
            }
            let cfg = SCStreamConfiguration()
            cfg.width = width
            cfg.height = height
            cfg.scalesToFit = true
            cfg.minimumFrameInterval = CMTime(value: 1, timescale: CMTimeScale(fps))
            cfg.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
            cfg.showsCursor = true
            cfg.queueDepth = 6
            if windowID != nil {
                if #available(macOS 14.0, *) {
                    cfg.ignoreShadowsSingleWindow = true
                }
            }
            if systemPath != nil {
                cfg.capturesAudio = true
                cfg.sampleRate = 48000
                cfg.channelCount = 1
                cfg.excludesCurrentProcessAudio = true
            }
            let s = SCStream(filter: filter, configuration: cfg, delegate: cap)
            try s.addStreamOutput(cap, type: .screen, sampleHandlerQueue: DispatchQueue(label: "showtell.screen"))
            if systemPath != nil {
                try s.addStreamOutput(cap, type: .audio, sampleHandlerQueue: DispatchQueue(label: "showtell.system.in"))
            }
            try await s.startCapture()
            stream = s
            log("capturing \(targetDesc) at \(width)x\(height)")
        } catch {
            fail("start ScreenCaptureKit: \(error.localizedDescription)", code: 2)
        }
        started.signal()
    }
    started.wait()
    session?.startRunning()
    print(noMic.map { "ready no-mic: \($0)" } ?? "ready")

    _ = FileHandle.standardInput.readDataToEndOfFile()
    let stop = wallNow()
    session?.stopRunning()
    stream?.stopCapture { _ in }
    cap.video?.stop(at: stop)
    cap.mic?.finish(at: stop)
    cap.system?.finish(at: stop)
    exit(0)
}

/// One image as tight BGRA rows.
struct StillImage {
    let width: Int
    let height: Int
    let bgra: Data
}

/// `image` drawn into BGRA rows, which is what showtell reads.
func stillImage(_ image: CGImage) -> StillImage? {
    let w = image.width
    let h = image.height
    guard w > 0, h > 0, let space = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
    var data = Data(count: w * h * 4)
    let drawn = data.withUnsafeMutableBytes { buf -> Bool in
        guard let ctx = CGContext(
            data: buf.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: space,
            bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue) else { return false }
        ctx.interpolationQuality = .high
        ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
        return true
    }
    return drawn ? StillImage(width: w, height: h, bgra: data) : nil
}

/// A BGRA frame from ScreenCaptureKit copied into tight rows.
func stillImage(_ pb: CVPixelBuffer) -> StillImage? {
    CVPixelBufferLockBaseAddress(pb, .readOnly)
    defer { CVPixelBufferUnlockBaseAddress(pb, .readOnly) }
    let w = CVPixelBufferGetWidth(pb)
    let h = CVPixelBufferGetHeight(pb)
    guard w > 0, h > 0, CVPixelBufferGetPixelFormatType(pb) == kCVPixelFormatType_32BGRA,
          let base = CVPixelBufferGetBaseAddress(pb) else { return nil }
    let stride = CVPixelBufferGetBytesPerRow(pb)
    var data = Data(count: w * h * 4)
    data.withUnsafeMutableBytes { dst in
        for r in 0..<h {
            memcpy(dst.baseAddress! + r * w * 4, base + r * stride, w * 4)
        }
    }
    return StillImage(width: w, height: h, bgra: data)
}

/// The first complete frame of a stream. macOS 13 has no ScreenCaptureKit screenshots, so it takes one frame.
final class FirstFrame: NSObject, SCStreamOutput, SCStreamDelegate {
    private let lock = NSLock()
    private var first: StillImage?

    var image: StillImage? {
        lock.lock()
        defer { lock.unlock() }
        return first
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sb: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, sb.isValid,
              let attachments = CMSampleBufferGetSampleAttachmentsArray(sb, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
              let raw = attachments.first?[.status] as? Int,
              SCFrameStatus(rawValue: raw) == .complete,
              let pb = CMSampleBufferGetImageBuffer(sb) else { return }
        lock.lock()
        defer { lock.unlock() }
        if first == nil { first = stillImage(pb) }
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        log("ScreenCaptureKit stopped: \(error.localizedDescription)")
    }
}

func firstFrame(filter: SCContentFilter, configuration: SCStreamConfiguration) async throws -> StillImage? {
    let one = FirstFrame()
    let s = SCStream(filter: filter, configuration: configuration, delegate: one)
    try s.addStreamOutput(one, type: .screen, sampleHandlerQueue: DispatchQueue(label: "showtell.still"))
    try await s.startCapture()
    var waited = 0
    while one.image == nil && waited < 250 {
        try await Task.sleep(nanoseconds: 20_000_000)
        waited += 1
    }
    s.stopCapture { _ in }
    return one.image
}

func still(_ args: [String]) {
    let displayID = arg("display", args).flatMap { UInt32($0) }
    let windowID = arg("window", args).flatMap { UInt32($0) }
    guard (displayID == nil) != (windowID == nil) else { fail("pass exactly one of --display or --window, with a numeric ID") }
    guard let width = arg("width", args).flatMap({ Int($0) }), let height = arg("height", args).flatMap({ Int($0) }),
          width > 0, height > 0, width <= 8192, height <= 8192 else { fail("bad --width or --height") }
    let excludePid = arg("exclude-pid", args).flatMap { Int32($0) }

    // showtell reads stills about once a second, so one that hangs must not pile up behind the next.
    DispatchQueue.global().asyncAfter(deadline: .now() + 6) {
        log("timed out waiting for ScreenCaptureKit")
        exit(6)
    }
    guard CGPreflightScreenCaptureAccess() else { fail(screenPermissionOff, code: exitPermission) }

    var result: StillImage?
    let done = DispatchSemaphore(value: 0)
    Task.detached {
        defer { done.signal() }
        do {
            let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: windowID == nil)
            let filter: SCContentFilter
            if let windowID = windowID {
                guard let win = content.windows.first(where: { $0.windowID == windowID }) else {
                    fail("window \(windowID) is not available", code: 5)
                }
                filter = SCContentFilter(desktopIndependentWindow: win)
            } else if let displayID = displayID {
                guard let display = content.displays.first(where: { $0.displayID == displayID }) else {
                    fail("display \(displayID) is not available", code: 5)
                }
                let ours = content.applications.filter { $0.processID == excludePid }
                filter = SCContentFilter(display: display, excludingApplications: ours, exceptingWindows: [])
            } else {
                fail("missing --display or --window")
            }
            let cfg = SCStreamConfiguration()
            cfg.width = width
            cfg.height = height
            cfg.scalesToFit = true
            cfg.pixelFormat = kCVPixelFormatType_32BGRA
            cfg.showsCursor = !args.contains("--no-cursor")
            if windowID != nil {
                if #available(macOS 14.0, *) {
                    cfg.ignoreShadowsSingleWindow = true
                }
            }
            if #available(macOS 14.0, *) {
                let image = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: cfg)
                result = stillImage(image)
            } else {
                result = try await firstFrame(filter: filter, configuration: cfg)
            }
        } catch {
            // -3801 is SCStreamError.userDeclined: access was refused although it looked granted.
            if (error as NSError).code == -3801 { fail(screenPermissionOff, code: exitPermission) }
            fail("capture a still: \(error.localizedDescription)", code: 2)
        }
    }
    done.wait()
    guard let image = result else { fail("ScreenCaptureKit gave no image", code: 2) }
    let header = "showtell-still \(image.width) \(image.height)\n".data(using: .utf8)!
    var wrote = header.withUnsafeBytes { writeAll(1, $0.baseAddress!, $0.count) }
    if wrote {
        wrote = image.bgra.withUnsafeBytes { writeAll(1, $0.baseAddress!, $0.count) }
    }
    exit(wrote ? 0 : 3)
}

/// State of `watch`. The event tap calls back into C, which cannot capture context, so this is global.
/// Window lookups, lastFocus, lastArea and every printed line belong to watchQueue.
let watchQueue = DispatchQueue(label: "showtell.watch")
var watchTap: CFMachPort?
var watchExcludePid: Int32?
var lastFocus: [String: String]?
var lastArea: [Int]?
let otherButtons: [Int64: String] = [2: "middle", 3: "back", 4: "forward"]

/// On-screen windows, front to back.
func windowsOnScreen() -> [[String: Any]] {
    CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
}

func windowText(_ w: [String: Any]?, _ key: CFString) -> String? {
    guard let s = w?[key as String] as? String, !s.isEmpty else { return nil }
    return s
}

func windowBounds(_ w: [String: Any]) -> CGRect? {
    guard let d = w[kCGWindowBounds as String] as? NSDictionary else { return nil }
    return CGRect(dictionaryRepresentation: d as CFDictionary)
}

/// "app" and "title", leaving out the unknown ones.
func appTitle(_ app: String?, _ title: String?) -> [String: String] {
    var d: [String: String] = [:]
    d["app"] = app
    d["title"] = title
    return d
}

/// Prints the app in front (unless it is showtell) and the area of the window, each when it changes.
func watchSample(_ front: NSRunningApplication?, windowID: UInt32?) {
    if let front, front.processIdentifier != watchExcludePid {
        let pid = front.processIdentifier
        let win = windowsOnScreen().first {
            ($0[kCGWindowOwnerPID as String] as? Int32) == pid && ($0[kCGWindowLayer as String] as? Int) == 0
        }
        let focus = appTitle(front.localizedName, windowText(win, kCGWindowName))
        if focus != lastFocus {
            lastFocus = focus
            printJSON(["focus": focus])
        }
    }
    if let id = windowID,
       let w = (CGWindowListCopyWindowInfo([.optionIncludingWindow], CGWindowID(id)) as? [[String: Any]])?.first,
       let b = windowBounds(w) {
        let area = [Int(b.origin.x.rounded()), Int(b.origin.y.rounded()), Int(b.width.rounded()), Int(b.height.rounded())]
        if area != lastArea {
            lastArea = area
            printJSON(["area": area])
        }
    }
}

/// Prints a mouse press with the frontmost window under it, unless that window is showtell's.
func watchClick(_ button: String, at p: CGPoint) {
    let win = windowsOnScreen().first { windowBounds($0)?.contains(p) ?? false }
    if let ex = watchExcludePid, (win?[kCGWindowOwnerPID as String] as? Int32) == ex { return }
    var click: [String: Any] = appTitle(windowText(win, kCGWindowOwnerName), windowText(win, kCGWindowName))
    click["button"] = button
    click["at"] = [Int(p.x.rounded()), Int(p.y.rounded())]
    printJSON(["click": click])
}

func watchEvent(_ proxy: CGEventTapProxy, _ type: CGEventType, _ event: CGEvent, _ info: UnsafeMutableRawPointer?) -> Unmanaged<CGEvent>? {
    let button: String?
    switch type {
    case .tapDisabledByTimeout, .tapDisabledByUserInput:
        if let tap = watchTap { CGEvent.tapEnable(tap: tap, enable: true) }
        button = nil
    case .leftMouseDown: button = "left"
    case .rightMouseDown: button = "right"
    case .otherMouseDown: button = otherButtons[event.getIntegerValueField(.mouseEventButtonNumber)]
    default: button = nil
    }
    if let button {
        let at = event.location
        watchQueue.async { watchClick(button, at: at) }
    }
    return Unmanaged.passUnretained(event)
}

func watch(_ args: [String]) {
    watchExcludePid = arg("exclude-pid", args).flatMap { Int32($0) }
    let windowArg = arg("window", args)
    let windowID = windowArg.flatMap { UInt32($0) }
    if windowArg != nil && windowID == nil { fail("bad --window value") }

    Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { _ in
        let front = NSWorkspace.shared.frontmostApplication
        watchQueue.async { watchSample(front, windowID: windowID) }
    }.fire()

    // Mouse presses only: showtell never reads the keyboard.
    let presses: [CGEventType] = [.leftMouseDown, .rightMouseDown, .otherMouseDown]
    let mask = presses.reduce(CGEventMask(0)) { $0 | (CGEventMask(1) << $1.rawValue) }
    if let tap = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .headInsertEventTap, options: .listenOnly,
                                   eventsOfInterest: mask, callback: watchEvent, userInfo: nil) {
        watchTap = tap
        CFRunLoopAddSource(CFRunLoopGetMain(), CFMachPortCreateRunLoopSource(kCFAllocatorDefault, tap, 0), .commonModes)
        CGEvent.tapEnable(tap: tap, enable: true)
    } else {
        watchQueue.async {
            printJSON(["no_clicks": "Clicks are not recorded, because macOS does not let showtell watch the mouse. Turn on showtell in System Settings > Privacy & Security > Input Monitoring, then restart showtell."])
        }
    }

    Thread.detachNewThread {
        _ = FileHandle.standardInput.readDataToEndOfFile()
        watchQueue.sync { exit(0) }
    }
    CFRunLoopRun()
}

let argv = Array(CommandLine.arguments.dropFirst())
let rest = Array(argv.dropFirst())
switch argv.first {
case "info":
    printJSON(info(excludePid: arg("exclude-pid", rest).flatMap { Int32($0) }))
case "request":
    _ = CGRequestScreenCaptureAccess()
    _ = requestMic()
    printJSON(info(excludePid: arg("exclude-pid", rest).flatMap { Int32($0) }))
case "capture":
    capture(rest)
case "still":
    still(rest)
case "watch":
    watch(rest)
default:
    fail("usage: showtell-sck info [--exclude-pid PID] | request [--exclude-pid PID] | capture (--display ID | --window ID) --width W --height H --fps N --start-us T0 --video FIFO [--mic FIFO [--mic-device ID]] [--system FIFO] [--exclude-pid PID] | still (--display ID | --window ID) --width W --height H [--exclude-pid PID] [--no-cursor] | watch [--exclude-pid PID] [--window ID]")
}
