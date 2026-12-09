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
//!   If the running copy never answers, a message says so and this one exits: never two processes on one data folder.
//!   Modelled on Whip's `crates/core/src/single.rs` (same author, MIT), with a lock file instead of a pid check.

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

/// Takes the folder's lock, or None if another process holds it.
pub fn try_lock(dir: &Path) -> Option<Guard> {
    std::fs::create_dir_all(dir).ok()?;
    let mut o = std::fs::OpenOptions::new();
    o.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.share_mode(0); // nobody else may open it while we live
    }
    let file = o.open(dir.join(LOCK)).ok()?;
    #[cfg(not(windows))]
    {
        // Elsewhere the share mode does not exist: an exclusive advisory lock does the same.
        file.try_lock().ok()?;
    }
    // A previous copy's port is dead: forget it before anyone reads it.
    let _ = std::fs::remove_file(dir.join(INFO));
    Some(Guard { _file: file })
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
        if let Some(g) = try_lock(dir) {
            return Start::First(g);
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

/// The first copy: listens and writes `instance.json`. `on_show` runs for each valid request.
pub fn listen(dir: &Path, on_show: impl Fn() + Send + 'static) -> std::io::Result<()> {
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
            if BufReader::new(&stream).take_line(&mut line) && line.trim() == ASK {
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
        let g = try_lock(&d).expect("first");
        assert!(try_lock(&d).is_none(), "a second holder on the same folder");
        // Another folder is another instance.
        let other = tmp("other");
        assert!(try_lock(&other).is_some());
        drop(g);
        assert!(try_lock(&d).is_some(), "released when the holder goes");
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
        let g = try_lock(&d).unwrap();
        // A port nobody listens on (bound then closed) and no answer: busy, after waiting.
        let dead = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        std::fs::write(d.join(INFO), serde_json::json!({ "pid": 4, "port": dead }).to_string()).unwrap();
        let t0 = Instant::now();
        assert!(matches!(start(&d, Duration::from_millis(600)), Start::Busy));
        assert!(t0.elapsed() >= Duration::from_millis(500));
        // Taking the lock forgets the previous copy's port.
        drop(g);
        let _g2 = try_lock(&d).unwrap();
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
        writeln!(s, "{}", "x".repeat(10_000)).unwrap();
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        writeln!(s, "orchestra-hide").unwrap();
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(shown.load(Ordering::SeqCst), 0);
        std::fs::remove_dir_all(&d).ok();
    }
}
