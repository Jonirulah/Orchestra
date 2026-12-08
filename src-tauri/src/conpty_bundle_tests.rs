//! Tests of the bundled ConPTY. The ones that open a real PTY each run in THEIR OWN PROCESS (this same
//! test binary is relaunched): portable-pty picks the ConPTY only once per process.

use super::imp::{extract, preload, sha256_hex, DLL_SHA256, HOST_SHA256};
use super::*;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use std::ffi::c_void;
use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Role of the relaunched process: "bundled", "system" or "child" (the program running INSIDE the PTY).
const ROLE_VAR: &str = "ORCHESTRA_CONPTY_INNER";

// ---------- pure ----------

#[test]
fn the_decision_depends_on_the_build_and_the_variable() {
    // No variable: Windows 10 uses the bundled one, Windows 11 the system one.
    assert_eq!(decide(19045, None), Choice::Bundled);
    assert_eq!(decide(19041, None), Choice::Bundled);
    assert_eq!(decide(17763, None), Choice::Bundled);
    assert_eq!(decide(21999, None), Choice::Bundled);
    assert_eq!(decide(22000, None), Choice::System);
    assert_eq!(decide(26200, None), Choice::System);
    // Unknown build: nothing is touched.
    assert_eq!(decide(0, None), Choice::System);
    // The variable rules both ways, ignoring case and spaces.
    assert_eq!(decide(26200, Some("bundled")), Choice::Bundled);
    assert_eq!(decide(26200, Some(" Bundled ")), Choice::Bundled);
    assert_eq!(decide(19045, Some("system")), Choice::System);
    assert_eq!(decide(19045, Some("SYSTEM")), Choice::System);
    // Unknown or empty value = as if it were not set.
    assert_eq!(decide(19045, Some("")), Choice::Bundled);
    assert_eq!(decide(26200, Some("yes")), Choice::System);
}

#[test]
fn the_real_build_is_read() {
    let b = windows_build();
    assert!(b >= 17763, "build read: {b}");
}

#[test]
fn the_embedded_binaries_match_the_readme() {
    let dll = include_bytes!("../vendor/conpty/conpty.dll");
    let host = include_bytes!("../vendor/conpty/OpenConsole.exe");
    assert_eq!(sha256_hex(dll), DLL_SHA256);
    assert_eq!(sha256_hex(host), HOST_SHA256);
    let readme = include_str!("../vendor/conpty/README.md");
    assert!(readme.contains(DLL_SHA256) && readme.contains(HOST_SHA256) && readme.contains(PACKAGE_VERSION), "vendor README out of date");
}

#[test]
fn extract_is_idempotent_and_repairs_a_broken_file() {
    let base = std::env::temp_dir().join(format!("orchestra-conpty-extract-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let dir = extract(&base).unwrap();
    assert!(dir.starts_with(base.join("conpty")), "folder: {dir:?}");
    assert!(dir.file_name().unwrap().to_string_lossy().starts_with(PACKAGE_VERSION));
    let dll = dir.join("conpty.dll");
    let host = dir.join("OpenConsole.exe");
    assert_eq!(sha256_hex(&std::fs::read(&dll).unwrap()), DLL_SHA256);
    assert_eq!(sha256_hex(&std::fs::read(&host).unwrap()), HOST_SHA256);
    // Second time: it does not rewrite (same modification date).
    let before = std::fs::metadata(&host).unwrap().modified().unwrap();
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(extract(&base).unwrap(), dir);
    assert_eq!(std::fs::metadata(&host).unwrap().modified().unwrap(), before, "rewrote a file that was fine");
    // Tampered or half-written file: rewritten before loading it.
    std::fs::write(&dll, b"i am not a dll").unwrap();
    std::fs::write(&host, &std::fs::read(&host).unwrap()[..1000]).unwrap();
    extract(&base).unwrap();
    assert_eq!(sha256_hex(&std::fs::read(&dll).unwrap()), DLL_SHA256);
    assert_eq!(sha256_hex(&std::fs::read(&host).unwrap()), HOST_SHA256);
    // No temp files left.
    let sobras: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(sobras.len(), 2, "sobras: {sobras:?}");
    // Without OpenConsole.exe next to it, it is not preloaded (conpty.dll would silently go to the system conhost).
    std::fs::remove_file(&host).unwrap();
    assert!(preload(&dir).is_err());
    // Impossible folder: an error, not a panic.
    let file = base.join("i-am-a-file");
    std::fs::write(&file, b"x").unwrap();
    assert!(extract(&file).is_err());
    let _ = std::fs::remove_dir_all(&base);
}

// ---------- helpers for the tests with a real PTY ----------

/// A PTY opened with portable-pty, acting as the terminal: it answers the cursor query (ESC[6n).
struct Pty {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    rx: mpsc::Receiver<Vec<u8>>,
    buf: Vec<u8>,
    answered: usize,
    /// Whether it also answers DA1 (ESC[c), as xterm.js does.
    answer_da1: bool,
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from >= hay.len() {
        return None;
    }
    hay[from..].windows(needle.len()).position(|w| w == needle).map(|i| i + from)
}

impl Pty {
    fn open(cmd: CommandBuilder, cols: u16, rows: u16) -> Pty {
        let pair = native_pty_system().openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }).unwrap();
        let child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().unwrap();
        let writer = pair.master.take_writer().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut b = [0u8; 8192];
            while let Ok(n) = reader.read(&mut b) {
                if n == 0 || tx.send(b[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        Pty { master: pair.master, writer, child, rx, buf: vec![], answered: 0, answer_da1: false }
    }

    fn send(&mut self, bytes: &[u8]) {
        self.writer.write_all(bytes).unwrap();
        self.writer.flush().unwrap();
    }

    /// Reads until the pattern shows up (searching from `from`) or the timeout runs out. Answers queries along the way.
    fn wait_for(&mut self, pat: &[u8], from: usize, timeout: Duration) -> Option<usize> {
        let end = Instant::now() + timeout;
        loop {
            while let Some(i) = find(&self.buf, b"\x1b[6n", self.answered) {
                self.answered = i + 4;
                self.send(b"\x1b[1;1R");
            }
            if self.answer_da1 {
                if let Some(i) = find(&self.buf, b"\x1b[c", 0) {
                    self.answer_da1 = false;
                    let _ = i;
                    self.send(b"\x1b[?61;4c");
                }
            }
            if let Some(i) = find(&self.buf, pat, from) {
                return Some(i);
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            if let Ok(chunk) = self.rx.recv_timeout(left.min(Duration::from_millis(50))) {
                self.buf.extend(chunk);
            }
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.buf).into_owned()
    }
}

/// Console host processes that are children of this process: (name, path).
fn hosts() -> Vec<(String, PathBuf)> {
    use sysinfo::{ProcessesToUpdate, System};
    let me = sysinfo::Pid::from_u32(std::process::id());
    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::All, true);
    sys.processes()
        .values()
        .filter(|p| p.parent() == Some(me))
        .map(|p| (p.name().to_string_lossy().to_ascii_lowercase(), p.exe().map(PathBuf::from).unwrap_or_default()))
        .filter(|(n, _)| n == "openconsole.exe" || n == "conhost.exe")
        .collect()
}

/// Role of this process. None = not a relaunched process: the inner test does nothing.
fn role() -> Option<String> {
    std::env::var(ROLE_VAR).ok().filter(|v| !v.is_empty())
}

/// In the relaunched process: preloads the bundled ConPTY if the role asks for it. Returns true if bundled.
fn prepare(role: &str) -> bool {
    match role {
        "bundled" => {
            let dir = use_bundled(&test_dir()).expect("preload");
            assert!(loaded_dll().is_some_and(|p| p.starts_with(&dir)), "conpty.dll loaded: {:?}", loaded_dll());
            true
        }
        "system" => {
            assert_eq!(loaded_dll(), None, "there should be no conpty.dll loaded");
            false
        }
        other => panic!("unknown role: {other}"),
    }
}

/// Relaunches this binary to run ONE inner test in its own process. Returns (green, output).
fn run_inner(test: &str, role: &str) -> (bool, String) {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &format!("conpty_bundle::tests::{test}"), "--ignored", "--nocapture", "--test-threads=1"])
        .env(ROLE_VAR, role)
        .env_remove(ENV_VAR)
        .output()
        .unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    // "1 passed": if the name did not match, libtest would go green with 0 tests.
    let ok = out.status.success() && text.contains("1 passed");
    for l in text.lines().filter(|l| l.contains("RESULT")) {
        eprintln!("{l}");
    }
    (ok, text)
}

// ---------- host, echo and resize ----------

#[test]
fn with_the_bundled_one_the_host_is_the_extracted_openconsole() {
    let (ok, out) = run_inner("inner_host", "bundled");
    assert!(ok, "{out}");
}

#[test]
fn with_the_system_one_the_host_is_conhost() {
    let (ok, out) = run_inner("inner_host", "system");
    assert!(ok, "{out}");
}

#[test]
#[ignore = "inner: launched in its own process by the host tests"]
fn inner_host() {
    let Some(role) = role() else { return };
    let bundled = prepare(&role);
    let mut pty = Pty::open(CommandBuilder::new("cmd.exe"), 80, 24);
    assert!(pty.wait_for(b">", 0, Duration::from_secs(15)).is_some(), "no prompt: {:?}", pty.text());
    let hs = hosts();
    println!("RESULT host role={role} hosts={hs:?}");
    if bundled {
        let dir = std::fs::canonicalize(test_dir()).unwrap();
        assert!(
            hs.iter().any(|(n, p)| n == "openconsole.exe" && std::fs::canonicalize(p).is_ok_and(|p| p.starts_with(&dir))),
            "the extracted OpenConsole.exe is missing: {hs:?}"
        );
        assert!(!hs.iter().any(|(n, _)| n == "conhost.exe"), "there is a conhost.exe: {hs:?}");
    } else {
        assert!(hs.iter().any(|(n, _)| n == "conhost.exe"), "conhost.exe is missing: {hs:?}");
        assert!(!hs.iter().any(|(n, _)| n == "openconsole.exe"), "there is an OpenConsole.exe: {hs:?}");
    }
    // The child writes and its output is read.
    let from = pty.buf.len();
    pty.send(b"echo mark-%OS%\r");
    assert!(pty.wait_for(b"mark-Windows_NT", from, Duration::from_secs(10)).is_some(), "no echo: {:?}", pty.text());
    // Resize: the child sees the new size.
    pty.master.resize(PtySize { rows: 40, cols: 132, pixel_width: 0, pixel_height: 0 }).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let from = pty.buf.len();
    pty.send(b"mode con\r");
    assert!(pty.wait_for(b"132", from, Duration::from_secs(10)).is_some(), "mode con does not see 132 columns: {:?}", pty.text());
    pty.send(b"exit\r");
    let end = Instant::now() + Duration::from_secs(10);
    while pty.child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "cmd did not exit");
        std::thread::sleep(Duration::from_millis(50));
    }
}

// ---------- if the bundled one does not start, the system one is used ----------

#[test]
fn if_openconsole_does_not_start_the_system_one_is_used() {
    let (ok, out) = run_inner("inner_fallback", "fallback");
    assert!(ok, "{out}");
}

#[test]
#[ignore = "inner: launched in its own process by the fallback test"]
fn inner_fallback() {
    if role().as_deref() != Some("fallback") {
        return;
    }
    // An OpenConsole.exe that cannot be executed (as if an antivirus blocked it): the preload notices,
    // unloads conpty.dll and leaves the reason in the log.
    let base = std::env::temp_dir().join(format!("orchestra-conpty-fallback-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let dir = extract(&base).unwrap();
    std::fs::write(dir.join("OpenConsole.exe"), b"this is not an executable").unwrap();
    let err = preload(&dir).unwrap_err();
    println!("RESULT fallback: preload rejected: {err}");
    assert_eq!(loaded_dll(), None, "conpty.dll still loaded after the startup probe failed");
    // Full init() with an impossible data folder (it is a file): it does not panic and loads nothing.
    let file = base.join("not-a-folder");
    std::fs::write(&file, b"x").unwrap();
    std::env::set_var(ENV_VAR, "bundled");
    init(&file);
    std::env::remove_var(ENV_VAR);
    assert_eq!(loaded_dll(), None);
    // And the PTY keeps working with the system one.
    let mut pty = Pty::open(CommandBuilder::new("cmd.exe"), 80, 24);
    assert!(pty.wait_for(b">", 0, Duration::from_secs(15)).is_some(), "no prompt: {:?}", pty.text());
    let hs = hosts();
    println!("RESULT fallback: hosts={hs:?}");
    assert!(hs.iter().any(|(n, _)| n == "conhost.exe") && !hs.iter().any(|(n, _)| n == "openconsole.exe"), "hosts: {hs:?}");
    let from = pty.buf.len();
    pty.send(b"echo mark-%OS%\r");
    assert!(pty.wait_for(b"mark-Windows_NT", from, Duration::from_secs(10)).is_some(), "no echo: {:?}", pty.text());
    let _ = pty.child.kill();
    drop(pty);
    let _ = std::fs::remove_dir_all(&base);
}

/// init() leaves a line in conpty.log with what was decided.
#[test]
fn init_in_system_mode_loads_nothing_and_logs_it() {
    let (ok, out) = run_inner("inner_init_system", "init");
    assert!(ok, "{out}");
}

#[test]
#[ignore = "inner: launched in its own process by the init test"]
fn inner_init_system() {
    if role().as_deref() != Some("init") {
        return;
    }
    let base = std::env::temp_dir().join(format!("orchestra-conpty-init-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::env::set_var(ENV_VAR, "system");
    init(&base);
    let log = std::fs::read_to_string(base.join("conpty.log")).unwrap();
    println!("RESULT init system: {}", log.trim());
    assert!(log.starts_with("conpty: system "), "{log}");
    assert_eq!(loaded_dll(), None);
    assert!(!base.join("conpty").exists(), "in system mode nothing is extracted");
    // And with bundled: it extracts into the data folder, loads and logs it.
    std::env::set_var(ENV_VAR, "bundled");
    let t0 = Instant::now();
    init(&base);
    let cold = t0.elapsed();
    let log = std::fs::read_to_string(base.join("conpty.log")).unwrap();
    println!("RESULT init bundled ({} ms cold): {}", cold.as_millis(), log.trim());
    assert!(log.starts_with("conpty: bundled ") && !log.contains("FAILED"), "{log}");
    // Warm (already extracted): only the SHA-256 checks. The load is already done in this process.
    let t1 = Instant::now();
    extract(&base).unwrap();
    println!("RESULT init: warm extract {} ms", t1.elapsed().as_millis());
    assert!(loaded_dll().is_some_and(|p| p.starts_with(base.join("conpty"))), "{:?}", loaded_dll());
    std::env::remove_var(ENV_VAR);
}

// ---------- mouse end to end ----------

const CLICK: &[u8] = b"\x1b[<0;10;5M\x1b[<0;10;5m";

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn the_mouse_reaches_the_child_with_the_bundled_one() {
    let (ok, out) = run_inner("inner_mouse", "bundled");
    assert!(ok, "{out}");
}

/// With the system ConPTY. It passes on Windows 11; on Windows 10 (conhost older than ConPTY mouse support) it is
/// exactly the bug of issue #1, so there the result is only reported.
#[test]
fn the_mouse_reaches_the_child_with_the_system_one() {
    let (ok, out) = run_inner("inner_mouse", "system");
    if windows_build() >= 22000 {
        assert!(ok, "{out}");
    } else {
        eprintln!("RESULT system mouse on build {}: {}", windows_build(), if ok { "arrives" } else { "does NOT arrive (issue #1 bug)" });
    }
}

#[test]
#[ignore = "inner: launched in its own process by the mouse tests"]
fn inner_mouse() {
    let Some(role) = role() else { return };
    prepare(&role);
    let mut cmd = CommandBuilder::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", "conpty_bundle::tests::child_mouse", "--ignored", "--nocapture", "--test-threads=1"]);
    cmd.env(ROLE_VAR, "child");
    let mut pty = Pty::open(cmd, 80, 24);
    assert!(pty.wait_for(b"READY", 0, Duration::from_secs(20)).is_some(), "the child did not start: {:?}", pty.text());
    // 1) The child's mouse request has to go out to the terminal: without it xterm.js sends no clicks.
    let asks_1000 = pty.wait_for(b"\x1b[?1000h", 0, Duration::from_secs(2)).is_some();
    let asks_1006 = pty.wait_for(b"\x1b[?1006h", 0, Duration::from_secs(2)).is_some();
    // 2) The click written on the master side has to reach the child unchanged.
    pty.send(CLICK);
    let arrives = pty.wait_for(format!("RX={}", hex(CLICK)).as_bytes(), 0, Duration::from_secs(10)).is_some();
    let rx = pty.text().lines().find(|l| l.contains("RX=")).unwrap_or("").trim().to_string();
    println!("RESULT mouse role={role} build={} mode_1000_out={asks_1000} mode_1006_out={asks_1006} click_arrives={arrives} {rx}", windows_build());
    assert!(asks_1000 && asks_1006, "the mouse request does not go out through the PTY: {:?}", pty.text());
    assert!(arrives, "the click did not reach the child: {:?}", pty.text());
}

#[link(name = "kernel32")]
extern "system" {
    fn GetConsoleMode(handle: *mut c_void, mode: *mut u32) -> i32;
    fn SetConsoleMode(handle: *mut c_void, mode: u32) -> i32;
}

/// The program that runs INSIDE the PTY: enables the mouse (1000 + SGR 1006), puts the input in raw mode with
/// ENABLE_VIRTUAL_TERMINAL_INPUT and echoes back in hex whatever arrives on its input.
#[test]
#[ignore = "inner: it is the child of the mouse test"]
fn child_mouse() {
    if role().as_deref() != Some("child") {
        return;
    }
    const ENABLE_PROCESSED_OUTPUT: u32 = 0x1;
    const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x4;
    const ENABLE_VIRTUAL_TERMINAL_INPUT: u32 = 0x200;
    let mut conin = std::fs::OpenOptions::new().read(true).write(true).open("CONIN$").unwrap();
    let mut conout = std::fs::OpenOptions::new().read(true).write(true).open("CONOUT$").unwrap();
    let mut out_mode = 0u32;
    // SAFETY: valid console handles while the Files live.
    unsafe {
        assert_ne!(SetConsoleMode(conin.as_raw_handle() as _, ENABLE_VIRTUAL_TERMINAL_INPUT), 0, "input mode");
        assert_ne!(GetConsoleMode(conout.as_raw_handle() as _, &mut out_mode), 0);
        assert_ne!(SetConsoleMode(conout.as_raw_handle() as _, out_mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING), 0, "output mode");
    }
    // For the in-app smoke test: leaves a trace in a file and waits longer for the click (which is real there).
    let log = std::env::var_os("ORCHESTRA_CONPTY_CHILD_LOG").map(PathBuf::from);
    let wait = std::env::var("ORCHESTRA_CONPTY_CHILD_WAIT").ok().and_then(|v| v.parse().ok()).unwrap_or(6u64);
    let note = |line: String| {
        if let Some(p) = &log {
            let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis();
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(p).unwrap();
            writeln!(f, "{ms} {line}").unwrap();
        }
    };
    conout.write_all(b"\x1b[?1000h\x1b[?1006hREADY\r\n").unwrap();
    note("READY".into());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut b = [0u8; 256];
        while let Ok(n) = conin.read(&mut b) {
            if n == 0 || tx.send(b[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut got = vec![];
    let end = Instant::now() + Duration::from_secs(wait);
    // Ends when the test's click arrives or, in the smoke test, the first press + release in SGR format.
    let done = |got: &[u8]| find(got, CLICK, 0).is_some() || (log.is_some() && find(got, b"\x1b[<", 0).is_some() && got.ends_with(b"m"));
    while Instant::now() < end && !done(&got) {
        if let Ok(chunk) = rx.recv_timeout(Duration::from_millis(100)) {
            got.extend(chunk);
        }
    }
    conout.write_all(format!("\x1b[?1000l\x1b[?1006lRX={}\r\n", hex(&got)).as_bytes()).unwrap();
    note(format!("RX={}", hex(&got)));
    std::thread::sleep(Duration::from_millis(300));
}

// ---------- the whole suite with the bundled one ----------

/// With ORCHESTRA_CONPTY=bundled in the cargo test environment, pty::spawn (and with it hostkey, vault, mcp…)
/// really uses the extracted OpenConsole. Without the variable it checks nothing.
#[test]
fn with_the_variable_the_whole_suite_uses_the_bundled_one() {
    if decide(22000, std::env::var(ENV_VAR).ok().as_deref()) != Choice::Bundled {
        return;
    }
    let spec = crate::pty::SpawnSpec { id: "conpty".into(), program: "cmd.exe".into(), args: vec![], cwd: None, env: Default::default(), cols: 80, rows: 24, remote_claude: None };
    let s = crate::pty::spawn(spec, Box::new(|_, _| {})).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let hs = hosts();
    let dir = std::fs::canonicalize(test_dir()).unwrap();
    s.kill();
    eprintln!("RESULT suite with the bundled one: hosts={hs:?}");
    assert!(hs.iter().any(|(n, p)| n == "openconsole.exe" && std::fs::canonicalize(p).is_ok_and(|p| p.starts_with(&dir))), "hosts: {hs:?}");
    assert!(!hs.iter().any(|(n, _)| n == "conhost.exe"), "some PTY of the suite used conhost: {hs:?}");
}

// ---------- measurement: time to the first prompt ----------

/// ## TOOL (one-off measurement): cargo test --bin orchestra measure_first_prompt -- --ignored --nocapture
#[test]
#[ignore = "measurement: time to the first prompt, system vs bundled"]
fn measure_first_prompt() {
    if role().is_some() {
        return;
    }
    for role in ["system", "bundled", "system", "bundled"] {
        let (ok, out) = run_inner("inner_prompt", role);
        assert!(ok, "{out}");
    }
}

#[test]
#[ignore = "inner: launched by measure_first_prompt"]
fn inner_prompt() {
    let Some(role) = role() else { return };
    prepare(&role);
    for (prog, args, pat) in [("cmd.exe", &[][..], &b">"[..]), ("powershell.exe", &["-NoLogo", "-NoProfile"][..], &b"PS "[..])] {
        for da1 in [false, true] {
            let mut ms = vec![];
            let mut first = String::new();
            for i in 0..5 {
                let t0 = Instant::now();
                let mut cmd = CommandBuilder::new(prog);
                cmd.args(args);
                let mut pty = Pty::open(cmd, 80, 24);
                pty.answer_da1 = da1;
                assert!(pty.wait_for(pat, 0, Duration::from_secs(30)).is_some(), "no prompt: {:?}", pty.text());
                ms.push(t0.elapsed().as_millis());
                if i == 0 {
                    first = pty.text().chars().take(160).collect();
                }
                let _ = pty.child.kill();
            }
            ms.sort();
            println!("RESULT prompt role={role} {prog} answers_da1={da1} ms={ms:?} median={} start={first:?}", ms[2]);
        }
    }
}
