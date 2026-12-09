//! One Orchestra per data folder. Opening Orchestra again (from the Start menu, a shortcut, the installer's "Run") brings the
//! running copy to the front, also when it is hidden in the tray, instead of starting a second one on the same `state.json`
//! (which would relaunch every pane and overwrite the other's state). A separate instance (`instance.rs`) has its own data
//! folder, so it runs beside it.
//!
//! - The lock is `instance.lock` in the data folder, opened with no sharing for as long as the process lives. The operating
//!   system closes it when the process ends or crashes, so it is never stale, and it follows the real folder whatever path,
//!   junction, drive mapping or Windows session reaches it.
//! - The running copy listens on `127.0.0.1` (a random port) and writes its pid and port to `instance.json` next to the lock.
//!   A second launch that cannot take the lock connects there, says `orchestra-show`, waits for `orchestra-ok` and exits. The
//!   worst any local program can do with that port is bring Orchestra's window to the front.
//! - A copy that is still shutting down (an update relaunch) is waited for: the new one keeps trying the lock for a while.
//!   If the running copy never answers, a message says so and this one exits: never two processes on one data folder
//!   (unless the lock file cannot be opened at all, an unwritable folder: then Orchestra starts without the check).
//!   The same pattern as Whip's single-instance check, with a lock file instead of a pid check.

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

const LOCK: &str = "instance.lock";
const INFO: &str = "instance.json";
const ASK: &str = "orchestra-show";
const OK: &str = "orchestra-ok";

/// Holds the lock while alive. Kept by main() until the process exits.
pub struct Guard {
    _file: File,
}

/// What taking the folder's lock gave.
pub enum Lock {
    Taken(Guard),
    /// Another process holds it.
    Held,
    /// The lock file cannot be opened at all (a folder that cannot be written): no single-instance check is possible.
    Unavailable,
}

/// Takes the folder's lock. Only a sharing violation means "another Orchestra has it".
pub fn try_lock(dir: &Path) -> Lock {
    if std::fs::create_dir_all(dir).is_err() {
        return Lock::Unavailable;
    }
    let mut o = std::fs::OpenOptions::new();
    o.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.share_mode(0); // nobody else may open it while we live
    }
    let file = match o.open(dir.join(LOCK)) {
        Ok(f) => f,
        // ERROR_SHARING_VIOLATION (32) / ERROR_LOCK_VIOLATION (33): it is open in another process.
        Err(e) if cfg!(windows) && matches!(e.raw_os_error(), Some(32) | Some(33)) => return Lock::Held,
        Err(_) => return Lock::Unavailable,
    };
    #[cfg(not(windows))]
    {
        // Elsewhere the share mode does not exist: an exclusive advisory lock does the same.
        if file.try_lock().is_err() {
            return Lock::Held;
        }
    }
    // A previous copy's port is dead: forget it before anyone reads it.
    let _ = std::fs::remove_file(dir.join(INFO));
    Lock::Taken(Guard { _file: file })
}

/// Set when this copy starts to exit (Quit, an update restart): it stops answering `orchestra-show`, so a launch made now
/// waits for the lock instead of "showing" a window that is about to disappear.
static EXITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_exiting() {
    EXITING.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// Asks the copy that holds the lock to show its window. True if it answered.
pub fn ask_to_show(dir: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(dir.join(INFO)) else { return false };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return false };
    let (Some(pid), Some(port)) = (v["pid"].as_u64(), v["port"].as_u64()) else { return false };
    let (Ok(pid), Ok(port)) = (u32::try_from(pid), u16::try_from(port)) else { return false };
    if pid == std::process::id() || port == 0 {
        return false;
    }
    allow_foreground(pid);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(800)) else { return false };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    if writeln!(s, "{ASK}").is_err() {
        return false;
    }
    let mut line = String::new();
    BufReader::new(s).take_line(&mut line) && line.trim() == OK
}

trait TakeLine {
    fn take_line(self, line: &mut String) -> bool;
}
impl<R: std::io::Read> TakeLine for BufReader<R> {
    /// One short line at most (a stranger on the port cannot make us read forever).
    fn take_line(self, line: &mut String) -> bool {
        use std::io::Read;
        let mut limited = BufReader::new(self.take(64));
        limited.read_line(line).is_ok()
    }
}

/// The window may come to the front: Windows only lets the process the user just started do that, so it lends the right.
fn allow_foreground(pid: u32) {
    #[cfg(windows)]
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid);
    }
    #[cfg(not(windows))]
    let _ = pid;
}

/// What a launch should do.
pub enum Start {
    /// First on this folder: run, keeping the guard.
    First(Guard),
    /// The lock cannot be taken or tested (unwritable folder): run without the check.
    Unchecked,
    /// The running copy was asked to show itself: exit.
    Shown,
    /// Another copy holds the folder and does not answer: tell the user and exit.
    Busy,
}

/// Takes the lock, or asks the holder to show itself; retries for `wait` (a copy that is shutting down, or starting up and
/// not listening yet).
pub fn start(dir: &Path, wait: Duration) -> Start {
    let t0 = Instant::now();
    loop {
        match try_lock(dir) {
            Lock::Taken(g) => return Start::First(g),
            Lock::Unavailable => return Start::Unchecked,
            Lock::Held => {}
        }
        if ask_to_show(dir) {
            return Start::Shown;
        }
        if t0.elapsed() >= wait {
            return Start::Busy;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// The first copy: listens and writes `instance.json`. `on_show` runs for each valid request, until this copy is exiting.
pub fn listen(dir: &Path, on_show: impl Fn() + Send + 'static) -> std::io::Result<()> {
    listen_with(dir, &EXITING, on_show)
}

fn listen_with(dir: &Path, exiting: &'static std::sync::atomic::AtomicBool, on_show: impl Fn() + Send + 'static) -> std::io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let text = serde_json::json!({ "pid": std::process::id(), "port": port }).to_string();
    let tmp = dir.join(format!("{INFO}.tmp"));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, dir.join(INFO))?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut line = String::new();
            if BufReader::new(&stream).take_line(&mut line) && line.trim() == ASK && !exiting.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = writeln!(&stream, "{OK}");
                on_show();
            }
        }
    });
    Ok(())
}

/// A native message box (before any window exists): the running copy does not answer, or the instance name is wrong.
pub fn message(text: &str) {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK};
        unsafe {
            let _ = MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Orchestra"), MB_OK | MB_ICONWARNING);
        }
    }
    #[cfg(not(windows))]
    eprintln!("{text}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fn tmp(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("orch-single-{tag}-{}-{}", std::process::id(), Instant::now().elapsed().as_nanos()))
    }

    #[test]
    fn the_lock_is_exclusive_and_released_with_its_holder() {
        let d = tmp("lock");
        let Lock::Taken(g) = try_lock(&d) else { panic!("first") };
        assert!(matches!(try_lock(&d), Lock::Held), "a second holder on the same folder");
        // Another folder is another instance.
        let other = tmp("other");
        assert!(matches!(try_lock(&other), Lock::Taken(_)));
        drop(g);
        assert!(matches!(try_lock(&d), Lock::Taken(_)), "released when the holder goes");
        // A folder that cannot be created (under a file): no check possible, never "already running".
        let file = d.join("a-file");
        std::fs::write(&file, "x").unwrap();
        assert!(matches!(try_lock(&file.join("sub")), Lock::Unavailable));
        assert!(matches!(start(&file.join("sub"), Duration::from_secs(5)), Start::Unchecked));
        std::fs::remove_dir_all(&d).ok();
        std::fs::remove_dir_all(&other).ok();
    }

    #[test]
    fn a_second_launch_shows_the_first_and_exits() {
        let d = tmp("show");
        let _g = match start(&d, Duration::ZERO) {
            Start::First(g) => g,
            _ => panic!("first launch did not get the lock"),
        };
        let shown = Arc::new(AtomicUsize::new(0));
        let s2 = shown.clone();
        listen(&d, move || {
            s2.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        // instance.json names this very process: a launch never forwards to itself...
        assert!(!ask_to_show(&d));
        // ...so pretend it is another live process (only used to lend the foreground right).
        let text = std::fs::read_to_string(d.join(INFO)).unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        v["pid"] = serde_json::json!(4); // the System process: alive, and not us
        std::fs::write(d.join(INFO), v.to_string()).unwrap();
        assert!(matches!(start(&d, Duration::ZERO), Start::Shown));
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(shown.load(Ordering::SeqCst), 1);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_holder_that_does_not_answer_is_busy_after_the_wait_and_a_stale_file_is_dropped() {
        let d = tmp("busy");
        let Lock::Taken(g) = try_lock(&d) else { panic!("first") };
        // A port nobody listens on (bound then closed) and no answer: busy, after waiting.
        let dead = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        std::fs::write(d.join(INFO), serde_json::json!({ "pid": 4, "port": dead }).to_string()).unwrap();
        let t0 = Instant::now();
        assert!(matches!(start(&d, Duration::from_millis(600)), Start::Busy));
        assert!(t0.elapsed() >= Duration::from_millis(500));
        // Taking the lock forgets the previous copy's port.
        drop(g);
        let Lock::Taken(_g2) = try_lock(&d) else { panic!("retake") };
        assert!(!d.join(INFO).exists());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_stranger_on_the_port_gets_nothing_and_cannot_stall_it() {
        let d = tmp("stranger");
        std::fs::create_dir_all(&d).unwrap();
        let shown = Arc::new(AtomicUsize::new(0));
        let s2 = shown.clone();
        listen(&d, move || {
            s2.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        let port = serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(d.join(INFO)).unwrap()).unwrap()["port"]
            .as_u64()
            .unwrap() as u16;
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        // The copy stops reading an over-long line and hangs up with the rest unread, so this write may end in a reset
        // (10054) if the hang-up comes first: that is the copy doing its job, not a failure of the test.
        if let Err(e) = writeln!(s, "{}", "x".repeat(10_000)) {
            use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset};
            assert!(matches!(e.kind(), ConnectionReset | ConnectionAborted | BrokenPipe), "{e}");
        }
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        writeln!(s, "orchestra-hide").unwrap();
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(shown.load(Ordering::SeqCst), 0);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_copy_that_is_exiting_does_not_answer_so_the_new_launch_waits_for_the_lock() {
        static EXIT_FLAG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let d = tmp("exiting");
        let Lock::Taken(g) = try_lock(&d) else { panic!("first") };
        listen_with(&d, &EXIT_FLAG, || {}).unwrap();
        let text = std::fs::read_to_string(d.join(INFO)).unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        v["pid"] = serde_json::json!(4);
        std::fs::write(d.join(INFO), v.to_string()).unwrap();
        assert!(ask_to_show(&d), "answers while running");
        EXIT_FLAG.store(true, Ordering::SeqCst);
        assert!(!ask_to_show(&d), "an exiting copy must not claim the launch");
        // The old copy goes away during the wait: the new launch takes the lock.
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            drop(g);
        });
        assert!(matches!(start(&d, Duration::from_secs(5)), Start::First(_)));
        releaser.join().unwrap();
        std::fs::remove_dir_all(&d).ok();
    }
}
