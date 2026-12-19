//! A capture never outlives the process that started it. A process that is asked to leave stops its
//! capture first, and one that dies takes it along.

use std::ffi::c_int;
use std::io::{self, Read, Write};
use std::os::fd::IntoRawFd;
use std::os::unix::net::UnixStream;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc;

/// Start `cmd` so that Linux kills it when this process is gone, after a crash or SIGKILL too.
///
/// The signal comes when the *thread* that started the child ends, and recordings start on threads
/// that end right after, so one thread that lives as long as the process starts them all.
///
/// It is SIGKILL because a dying process hands the child from thread to thread, and each one sends
/// the signal again. ffmpeg would finish its file on SIGTERM, but it drops everything at the fourth.
#[cfg(target_os = "linux")]
pub fn spawn_tied(cmd: Command) -> io::Result<Child> {
    type Order = (Command, mpsc::SyncSender<io::Result<Child>>);
    static STARTER: std::sync::LazyLock<mpsc::Sender<Order>> = std::sync::LazyLock::new(|| {
        let (orders, rx) = mpsc::channel::<Order>();
        std::thread::spawn(move || {
            for (cmd, reply) in rx {
                let _ = reply.send(spawn_here(cmd));
            }
        });
        orders
    });
    let (reply, child) = mpsc::sync_channel(1);
    let _ = STARTER.send((cmd, reply));
    child.recv().unwrap_or_else(|_| Err(io::Error::other("the thread that starts captures is gone")))
}

#[cfg(target_os = "linux")]
fn spawn_here(mut cmd: Command) -> io::Result<Child> {
    use std::os::unix::process::CommandExt;
    let parent = std::process::id() as libc::pid_t;
    // SAFETY: the closure runs between fork and exec, and only makes calls that are allowed there.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong) == -1 {
                return Err(io::Error::last_os_error());
            }
            // When the parent died before that call, no signal comes.
            if libc::getppid() != parent {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            Ok(())
        });
    }
    cmd.spawn()
}

/// macOS has no such signal. There `showtell-sck` stops when its stdin closes, which the death of
/// this process does, and ffmpeg finishes when the helper closes the FIFOs.
#[cfg(not(target_os = "linux"))]
pub fn spawn_tied(mut cmd: Command) -> io::Result<Child> {
    cmd.spawn()
}

/// Write a line to stderr. `eprintln!` panics when the terminal is gone, and a process that leaves
/// because its terminal was closed must still get to the end.
pub fn say(line: &str) {
    let _ = writeln!(io::stderr(), "{line}");
}

/// End this process at once. `std::process::exit` takes the transcriber apart first, which crashes when
/// a thread is still transcribing.
pub fn end_now(code: c_int) -> ! {
    // SAFETY: this only ends the process.
    unsafe { libc::_exit(code) }
}

static QUIT_PIPE: AtomicI32 = AtomicI32::new(-1);

extern "C" fn pass_on(signal: c_int) {
    let byte = signal as u8;
    // SAFETY: write is allowed in a signal handler, and the pipe is never closed.
    unsafe { libc::write(QUIT_PIPE.load(Ordering::Relaxed), (&raw const byte).cast(), 1) };
}

/// SIGINT, SIGTERM and SIGHUP arrive here instead of ending the process. Once the receiver is
/// dropped they end it again. Call this once.
pub fn quit_requests() -> io::Result<mpsc::Receiver<c_int>> {
    let (mut signals, pipe) = UnixStream::pair()?;
    QUIT_PIPE.store(pipe.into_raw_fd(), Ordering::Relaxed);
    let handler = pass_on as extern "C" fn(c_int) as libc::sighandler_t;
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        // SAFETY: the handler only calls write.
        let before = unsafe { libc::signal(signal, handler) };
        if signal == libc::SIGHUP && before == libc::SIG_IGN {
            // `nohup` asked for this process to survive its terminal.
            unsafe { libc::signal(signal, libc::SIG_IGN) };
        }
    }
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut byte = [0];
        while signals.read_exact(&mut byte).is_ok() {
            let signal = byte[0] as c_int;
            if tx.send(signal).is_err() {
                // SAFETY: this puts back what a process does with the signal by default.
                unsafe {
                    libc::signal(signal, libc::SIG_DFL);
                    libc::raise(signal);
                }
            }
        }
    });
    Ok(rx)
}
