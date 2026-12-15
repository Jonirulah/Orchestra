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
//! - A lock that cannot be taken or tested at all (the folder cannot be created or written, `instance.lock` is a folder, a file
//!   system without locks) is retried for a few seconds (an antivirus or sync tool holding it briefly) and then REFUSES the
//!   start with the folder and the reason: Orchestra never runs on a data folder it cannot hold alone (two writers would
//!   overwrite each other's `state.json`). It used to start without the check.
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
    /// The lock cannot be taken or tested (the folder cannot be created, `instance.lock` cannot be opened, no file locks):
    /// the reason, for the message. Never "already running", and never a start without the check.
    Unavailable(String),
}

/// Opens `path` with no sharing (Windows) for `write` or read only.
fn open_exclusive(path: &Path, write: bool) -> std::io::Result<File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    if write {
        o.write(true).create(true).truncate(false);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.share_mode(0); // nobody else may open it while we live
    }
    o.open(path)
}

/// ERROR_SHARING_VIOLATION (32) / ERROR_LOCK_VIOLATION (33): the file is open in another process.
fn is_sharing_violation(e: &std::io::Error) -> bool {
    cfg!(windows) && matches!(e.raw_os_error(), Some(32) | Some(33))
}

/// Takes the folder's lock. Only a sharing violation means "another Orchestra has it".
pub fn try_lock(dir: &Path) -> Lock {
    if let Err(e) = std::fs::create_dir_all(dir) {
        return Lock::Unavailable(format!("the folder cannot be created: {e}"));
    }
    let path = dir.join(LOCK);
    let file = match open_exclusive(&path, true) {
        Ok(f) => f,
        Err(e) if is_sharing_violation(&e) => return Lock::Held,
        // A read-only `instance.lock` (attribute, or a folder that only lets us read it): opened for reading, with no
        // sharing all the same, it holds the folder just as well. A folder in its place fails here too.
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && path.is_file() => match open_exclusive(&path, false) {
            Ok(f) => f,
            Err(e2) if is_sharing_violation(&e2) => return Lock::Held,
            Err(_) => return Lock::Unavailable(format!("{LOCK} cannot be opened: {e}")),
        },
        Err(e) if path.is_dir() => return Lock::Unavailable(format!("{LOCK} is a folder, not a file ({e})")),
        Err(e) => return Lock::Unavailable(format!("{LOCK} cannot be opened: {e}")),
    };
    #[cfg(not(windows))]
    {
        // Elsewhere the share mode does not exist: an exclusive advisory lock does the same. Only "someone holds it" is
        // Held; a file system without locks (some network mounts) cannot be tested.
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Lock::Held,
            Err(std::fs::TryLockError::Error(e)) => return Lock::Unavailable(format!("{LOCK} cannot be locked: {e}")),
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

/// The lock this copy holds and its folder, from `hold` until `release`.
static HELD: std::sync::Mutex<Option<(Guard, std::path::PathBuf)>> = std::sync::Mutex::new(None);

/// Keeps the lock taken by `start` until `release` (or until the process ends: Windows closes it then too).
pub fn hold(g: Guard, dir: std::path::PathBuf) {
    *HELD.lock().unwrap_or_else(|p| p.into_inner()) = Some((g, dir));
}

/// The last step of the shutdown (lifecycle.rs): this copy stops answering for good, its `instance.json` goes (a launch made
/// now does not knock on a closing port) and the lock is closed, so the next copy (an update relaunch) takes the folder at
/// once. Only after the state is sealed (no more writes) and every service and terminal is stopped. Idempotent.
pub fn release() {
    release_with(&EXITING);
}

fn release_with(exiting: &std::sync::atomic::AtomicBool) {
    exiting.store(true, std::sync::atomic::Ordering::SeqCst);
    if let Some((g, dir)) = HELD.lock().unwrap_or_else(|p| p.into_inner()).take() {
        let _ = std::fs::remove_file(dir.join(INFO));
        drop(g);
    }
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
    /// The lock cannot be taken or tested, even after retrying: do not start (the reason, for the message).
    Refused(String),
    /// The running copy was asked to show itself: exit.
    Shown,
    /// Another process holds the folder's lock and no Orchestra answers: tell the user and exit.
    Busy,
}

/// How long a launch waits for a copy that is closing (an update relaunch) or starting.
pub const WAIT_HELD: Duration = Duration::from_secs(10);
/// How long a lock that cannot be opened at all is retried (an antivirus or sync tool holding it for a moment).
pub const WAIT_UNAVAILABLE: Duration = Duration::from_secs(3);

/// Takes the lock, or asks the holder to show itself; retries for `wait` while another process holds it (a copy that is
/// shutting down, or starting up and not listening yet) and for `unavailable_wait` while it cannot be opened at all.
pub fn start(dir: &Path, wait: Duration, unavailable_wait: Duration) -> Start {
    let t0 = Instant::now();
    let mut held_seen = false;
    loop {
        let unavailable = match try_lock(dir) {
            Lock::Taken(g) => return Start::First(g),
            Lock::Held => {
                held_seen = true;
                None
            }
            Lock::Unavailable(why) => Some(why),
        };
        // Only a held lock means a copy that may answer. When it can't be opened at all, `instance.json` was never cleared by
        // a holder, so its port may be stale (and reused by another instance): it is not asked.
        if unavailable.is_none() && ask_to_show(dir) {
            return Start::Shown;
        }
        let limit = if held_seen { wait.max(unavailable_wait) } else { unavailable_wait };
        if t0.elapsed() >= limit {
            return match unavailable {
                Some(why) => Start::Refused(why),
                None => Start::Busy,
            };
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

/// A native Retry / Cancel box (before any window exists), in front of other windows (a start at sign-in must not hide it).
/// True = Retry. Elsewhere: printed, and never retried.
pub fn ask_retry(text: &str) -> bool {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDRETRY, MB_ICONWARNING, MB_RETRYCANCEL, MB_SETFOREGROUND, MB_TOPMOST};
        let style = MB_RETRYCANCEL | MB_ICONWARNING | MB_SETFOREGROUND | MB_TOPMOST;
        unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Orchestra"), style) == IDRETRY }
    }
    #[cfg(not(windows))]
    {
        eprintln!("{text}");
        false
    }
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

    /// The shutdown's last step (lifecycle.rs): `instance.json` goes, the lock is closed (the next copy takes it at once), and
    /// this copy no longer answers. A second release does nothing.
    #[test]
    fn release_drops_the_lock_and_its_port_file() {
        let d = tmp("release");
        let Lock::Taken(g) = try_lock(&d) else { panic!("first") };
        std::fs::write(d.join(INFO), "{}").unwrap();
        hold(g, d.clone());
        assert!(matches!(try_lock(&d), Lock::Held), "held while this copy runs");
        // Its own flag: the process-wide EXITING is read by the other tests' `listen`.
        static FLAG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        release_with(&FLAG);
        assert!(!d.join(INFO).exists());
        assert!(FLAG.load(std::sync::atomic::Ordering::SeqCst));
        let Lock::Taken(g2) = try_lock(&d) else { panic!("the next copy could not take the folder") };
        release_with(&FLAG); // nothing held any more: no effect
        drop(g2);
        let _ = std::fs::remove_dir_all(&d);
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
        // A folder that cannot be created (under a file): no check possible, never "already running", and never a start.
        let file = d.join("a-file");
        std::fs::write(&file, "x").unwrap();
        assert!(matches!(try_lock(&file.join("sub")), Lock::Unavailable(_)));
        assert!(matches!(start(&file.join("sub"), Duration::from_secs(5), Duration::ZERO), Start::Refused(_)));
        std::fs::remove_dir_all(&d).ok();
        std::fs::remove_dir_all(&other).ok();
    }

    #[test]
    fn a_folder_in_place_of_the_lock_refuses_the_start_after_retrying() {
        let d = tmp("lockdir");
        std::fs::create_dir_all(d.join(LOCK)).unwrap();
        let Lock::Unavailable(why) = try_lock(&d) else { panic!("a folder named instance.lock must not be taken or held") };
        assert!(why.contains(LOCK), "{why}");
        // Retried for the unavailable wait (an antivirus holding it a moment), then refused: never started unprotected.
        let t0 = Instant::now();
        assert!(matches!(start(&d, Duration::from_secs(10), Duration::from_millis(600)), Start::Refused(_)));
        let took = t0.elapsed();
        assert!(took >= Duration::from_millis(500), "refused without retrying ({took:?})");
        assert!(took < Duration::from_secs(5), "an unavailable lock must not wait as long as a held one ({took:?})");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn an_unavailable_lock_never_trusts_a_port_left_in_instance_json() {
        // Nobody could clear instance.json (the lock was never taken): whoever answers on that port now is not proof of a
        // copy on this folder (another instance may reuse the port). Refused, not "shown".
        let d = tmp("stale");
        std::fs::create_dir_all(d.join(LOCK)).unwrap();
        listen_with(&d, &NEVER_EXITING, || {}).unwrap();
        let text = std::fs::read_to_string(d.join(INFO)).unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        v["pid"] = serde_json::json!(4);
        std::fs::write(d.join(INFO), v.to_string()).unwrap();
        assert!(ask_to_show(&d), "the listener does answer");
        assert!(matches!(start(&d, Duration::ZERO, Duration::ZERO), Start::Refused(_)));
        std::fs::remove_dir_all(&d).ok();
    }
    static NEVER_EXITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    #[test]
    fn a_lock_that_comes_back_during_the_retry_is_taken() {
        let d = tmp("comeback");
        std::fs::create_dir_all(d.join(LOCK)).unwrap();
        let d2 = d.clone();
        let fixer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            std::fs::remove_dir(d2.join(LOCK)).unwrap();
        });
        assert!(matches!(start(&d, Duration::from_secs(10), Duration::from_secs(5)), Start::First(_)));
        fixer.join().unwrap();
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_read_only_lock_file_still_holds_the_folder_alone() {
        let d = tmp("readonly");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(LOCK), "").unwrap();
        let mut perm = std::fs::metadata(d.join(LOCK)).unwrap().permissions();
        perm.set_readonly(true);
        std::fs::set_permissions(d.join(LOCK), perm.clone()).unwrap();
        let Lock::Taken(g) = try_lock(&d) else { panic!("a read-only instance.lock must still be taken") };
        assert!(matches!(try_lock(&d), Lock::Held), "and still be exclusive");
        drop(g);
        #[allow(clippy::permissions_set_readonly_false)]
        perm.set_readonly(false);
        std::fs::set_permissions(d.join(LOCK), perm).unwrap();
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_second_launch_shows_the_first_and_exits() {
        let d = tmp("show");
        let _g = match start(&d, Duration::ZERO, Duration::ZERO) {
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
        assert!(matches!(start(&d, Duration::ZERO, Duration::ZERO), Start::Shown));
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
        assert!(matches!(start(&d, Duration::from_millis(600), Duration::ZERO), Start::Busy));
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
        assert!(matches!(start(&d, Duration::from_secs(5), Duration::ZERO), Start::First(_)));
        releaser.join().unwrap();
        std::fs::remove_dir_all(&d).ok();
    }
}
