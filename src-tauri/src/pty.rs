//! Pseudo-terminal management (ConPTY on Windows) with a reconnect buffer.
//!
//! Each `Session` owns a child process and its PTY. The output is kept in a
//! ring (2 MiB) so the UI can reattach without losing what was already drawn
//! (webview reload, moving a pane elsewhere, etc.).

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use serde::Deserialize;

const RING_CAP: usize = 2 * 1024 * 1024;

fn d_cols() -> u16 {
    120
}
fn d_rows() -> u16 {
    30
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpawnSpec {
    pub id: String,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    pub cwd: Option<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    #[serde(default = "d_cols")]
    pub cols: u16,
    #[serde(default = "d_rows")]
    pub rows: u16,
    /// Remote Claude pane (opt-in): `pty_spawn` appends the remote command to the ssh arguments and arms the token
    /// handshake (see `remote_launch.rs`). Only the vault entry NAME comes from the frontend.
    #[serde(default)]
    pub remote_claude: Option<crate::remote_launch::RemoteClaude>,
}

/// Armed token handshake of a remote Claude pane: what to watch for, until when, and which vault entry to send.
pub struct Handshake {
    pub watch: crate::remote_launch::MarkerWatch,
    pub nonce: String,
    /// Vault entry of the token; `None` = the server's own login (only the agent variables are sent).
    pub token_key: Option<String>,
    /// The account a new kept-alive session is born with (`ORCHESTRA_ACCOUNT`): the token's account, the account whose own
    /// login runs, or `@server`.
    pub born: String,
    /// That new session runs the account's own login on the server (plan F6.1).
    pub born_login: bool,
    /// Agent variables (already validated by `remote_launch::validate_remote_env`), sent with the token.
    pub env: Vec<(String, String)>,
    pub deadline: std::time::Instant,
    /// Kept-alive pane reattached: told the account its session was born with (`None` = unknown). Nothing is sent then.
    pub report: Option<Arc<dyn Fn(Option<String>, bool) + Send + Sync>>,
}

/// What the reader must do after feeding the handshake.
enum HandshakeStep {
    Send(String, Option<String>, Vec<(String, String)>),
    Report(Arc<dyn Fn(Option<String>, bool) + Send + Sync>, Option<String>, bool),
}

/// Destination of the terminal output (in the real app, a Tauri `Channel`).
pub trait Sink: Send + Sync {
    fn data(&self, bytes: Vec<u8>);
}

struct Out {
    buf: VecDeque<u8>,
    sink: Option<Arc<dyn Sink>>,
}

pub struct Session {
    pub pid: Option<u32>,
    writer: Mutex<Box<dyn Write + Send>>,
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    out: Mutex<Out>,
    exit: Mutex<Option<i32>>,
    /// It was replaced by another process with the same id (relaunch, account switch): nobody cares about its output
    /// or its exit anymore. Without this, the old process's exit marked the new one as «finished».
    superseded: AtomicBool,
    /// Remote Claude: the armed token handshake (fires once, then `None`). See `remote_launch.rs`.
    handshake: Mutex<Option<Handshake>>,
}

impl Session {
    /// Marks this session as superseded: stops sending output and won't report its exit.
    pub fn supersede(&self) {
        self.superseded.store(true, Ordering::SeqCst);
        self.out.lock().sink = None;
    }

    /// Is this still the pane's live process (not replaced, not finished)?
    pub fn is_live(&self) -> bool {
        !self.superseded.load(Ordering::SeqCst) && self.exit.lock().is_none()
    }

    /// Feeds output to the armed handshake. Returns the nonce and vault entry to send when the ready marker shows up (once);
    /// after the deadline the handshake is dropped and nothing is ever sent.
    fn handshake_hit(&self, chunk: &[u8]) -> Option<HandshakeStep> {
        use crate::remote_launch::Hit;
        let mut g = self.handshake.lock();
        let hs = g.as_mut()?;
        if std::time::Instant::now() > hs.deadline {
            *g = None;
            return None;
        }
        let hit = hs.watch.feed(chunk);
        if hs.watch.take_created() {
            // A new kept-alive session: it is born with the chosen account (clears a stale "started with another account").
            if let Some(f) = hs.report.clone() {
                let (acc, login) = (hs.born.clone(), hs.born_login);
                if hit == Hit::None {
                    return Some(HandshakeStep::Report(f, Some(acc), login));
                }
                f(Some(acc), login);
            }
        }
        match hit {
            Hit::None => None,
            Hit::Ready => g.take().map(|h| HandshakeStep::Send(h.nonce, h.token_key, h.env)),
            // Reattached: the handshake is dropped (the token is never read or sent for this launch).
            Hit::Report(id, login) => g.take().and_then(|h| h.report.map(|f| HandshakeStep::Report(f, id, login))),
        }
    }

    fn push_out(&self, chunk: &[u8]) {
        let mut o = self.out.lock();
        o.buf.extend(chunk.iter().copied());
        let over = o.buf.len().saturating_sub(RING_CAP);
        if over > 0 {
            o.buf.drain(..over);
        }
        if !self.superseded.load(Ordering::SeqCst) {
            if let Some(s) = &o.sink {
                s.data(chunk.to_vec());
            }
        }
    }

    /// Attaches a destination: it first receives the ring's history and then the live output.
    /// Everything happens under the same lock as `push_out`, so there are no gaps or duplicates.
    pub fn attach(&self, sink: Arc<dyn Sink>) {
        let mut o = self.out.lock();
        if !o.buf.is_empty() {
            let (a, b) = o.buf.as_slices();
            let mut v = Vec::with_capacity(a.len() + b.len());
            v.extend_from_slice(a);
            v.extend_from_slice(b);
            sink.data(v);
        }
        o.sink = Some(sink);
    }

    /// Last `max_bytes` bytes of the ring (for the MCP server; read-only).
    pub fn tail_bytes(&self, max_bytes: usize) -> Vec<u8> {
        let o = self.out.lock();
        let skip = o.buf.len().saturating_sub(max_bytes);
        o.buf.iter().skip(skip).copied().collect()
    }

    pub fn write(&self, data: &[u8]) -> Result<(), String> {
        let mut w = self.writer.lock();
        w.write_all(data)
            .and_then(|_| w.flush())
            .map_err(|e| e.to_string())
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        match self.master.lock().as_ref() {
            Some(m) => m
                .resize(PtySize {
                    rows: rows.max(2),
                    cols: cols.max(2),
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }

    /// Kills the process and its whole tree (the shell may have children: ssh, claude, ...).
    pub fn kill(&self) {
        #[cfg(windows)]
        if let (Some(pid), None) = (self.pid, *self.exit.lock()) {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                .output();
        }
        let _ = self.killer.lock().kill();
    }

    pub fn exit_code(&self) -> Option<i32> {
        *self.exit.lock()
    }
}

/// Variables Claude Code uses to mark «this runs inside another session of mine» (transcript off, messaging
/// socket, session id…). Closed list on purpose: the rest of `CLAUDE_*` / `CLAUDE_CODE_*` is user
/// configuration (Bedrock, output limits, account folder…) and is respected.
pub(crate) fn is_session_marker(name: &str) -> bool {
    matches!(
        name.to_ascii_uppercase().as_str(),
        "CLAUDECODE"
            | "CLAUDE_PID"
            | "CLAUDE_CODE_CHILD_SESSION"
            | "CLAUDE_CODE_SESSION_ID"
            | "CLAUDE_CODE_SESSION_ATTENDED"
            | "CLAUDE_CODE_ENTRYPOINT"
            | "CLAUDE_CODE_MESSAGING_SOCKET"
            | "CLAUDE_CODE_MESSAGING_TOKEN"
    )
}

/// Sends the token of a remote Claude pane after its ready marker: only to `session` itself (never looked up by pane id, so
/// a restarted pane's new process can't receive an old launch's token), only while it is still live, read from the vault at
/// that moment, validated, and written in ONE write. Errors are fixed texts written to the pane (never the token).
fn send_token(session: &Session, nonce: &str, token_key: Option<&str>, env: &[(String, String)], read: &dyn Fn(&str) -> Option<String>) {
    if !session.is_live() {
        return;
    }
    let token = match token_key.map(read) {
        None => None, // the server's own login: no token, only the agent variables
        Some(Some(t)) if crate::remote_launch::validate_token(&t).is_ok() => Some(t),
        Some(_) => {
            // Ends the remote read loop without a token (and without the variables): the script reports it and exits.
            let _ = session.write(format!("{nonce}.\r").as_bytes());
            return;
        }
    };
    let payload = crate::remote_launch::handshake_payload(nonce, token.as_deref(), env);
    drop(token);
    if session.is_live() {
        let _ = session.write(payload.as_bytes());
    }
}

/// `spawn_with` without a handshake and with the real vault (tests).
#[cfg(test)]
pub fn spawn(
    spec: SpawnSpec,
    on_exit: Box<dyn Fn(String, i32) + Send + Sync>,
) -> Result<Arc<Session>, String> {
    spawn_with(spec, None, on_exit, Arc::new(|k: &str| crate::vault::get(k)))
}

/// `spawn` with an armed token handshake (remote Claude) and the vault reader (tests pass a fake one).
pub fn spawn_with(
    spec: SpawnSpec,
    handshake: Option<Handshake>,
    on_exit: Box<dyn Fn(String, i32) + Send + Sync>,
    read_secret: Arc<dyn Fn(&str) -> Option<String> + Send + Sync>,
) -> Result<Arc<Session>, String> {
    // main() doesn't run in tests: ORCHESTRA_CONPTY=bundled makes the whole suite use the bundled ConPTY.
    #[cfg(test)]
    crate::conpty_bundle::test_hook();
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: spec.rows.max(2),
            cols: spec.cols.max(2),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| format!("Could not open the pseudo-terminal: {e}"))?;

    let mut cmd = CommandBuilder::new(&spec.program);
    cmd.args(&spec.args);
    if let Some(cwd) = spec.cwd.as_ref().filter(|c| !c.is_empty()) {
        cmd.cwd(cwd);
    }
    // If Orchestra was opened from a Claude Code session, don't inherit its markers: each pane is a new session.
    for (k, _) in std::env::vars_os() {
        if k.to_str().is_some_and(is_session_marker) {
            cmd.env_remove(&k);
        }
    }
    // agents-x (agy-x): nor the hook variables of an Antigravity pane of another Orchestra: a pane gets its own
    // from the UI when its account has the plugin, and no pane gets them by inheritance.
    for k in crate::hooks_agy::PANE_VARS {
        cmd.env_remove(k);
    }
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd.env("TERM_PROGRAM", "Orchestra");
    cmd.env("ORCHESTRA_TERM_ID", &spec.id);
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    // Which Orchestra this is (instance.rs) is never a pane's choice: an environment row (or an imported backup) naming
    // another instance would make this pane's askpass read that instance's vault. Orchestra's own values win.
    for k in [crate::instance::ENV_INSTANCE, crate::instance::ENV_DATA_DIR] {
        match std::env::var_os(k) {
            Some(v) => cmd.env(k, v),
            None => cmd.env_remove(k),
        }
    }
    // A separate instance puts its WebView2 profile there (main.rs): a WebView2 app started in a pane must not use it.
    cmd.env_remove("WEBVIEW2_USER_DATA_FOLDER");
    // The in-app login channel (sshprompt.rs) is only for background calls the user started: a terminal's ssh asks in the
    // terminal itself, so a pane never gets it, whatever its spec or an imported row says.
    cmd.env_remove(crate::sshprompt::ENV_CHANNEL);
    cmd.env_remove(crate::sshprompt::ENV_TICKET);
    // If the pane carries the NAME of a vault secret, this exe acts as SSH_ASKPASS.
    // (The UI only sends the name; the value never goes through the environment.)
    // (If the request already brings its own SSH_ASKPASS, e.g. tests, it is respected.)
    if let Some(key) = spec
        .env
        .get(crate::vault::ENV_KEY)
        .filter(|k| !k.is_empty() && !spec.env.contains_key("SSH_ASKPASS"))
    {
        for (k, v) in crate::vault::askpass_env(key) {
            cmd.env(k, v);
        }
    }

    let mut child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| format!("Could not launch «{}»: {e}", spec.program))?;
    drop(pair.slave);

    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| format!("PTY has no reader: {e}"))?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|e| format!("PTY has no writer: {e}"))?;

    let session = Arc::new(Session {
        pid: child.process_id(),
        writer: Mutex::new(writer),
        master: Mutex::new(Some(pair.master)),
        killer: Mutex::new(child.clone_killer()),
        out: Mutex::new(Out {
            buf: VecDeque::new(),
            sink: None,
        }),
        exit: Mutex::new(None),
        superseded: AtomicBool::new(false),
        handshake: Mutex::new(handshake),
    });

    // Reader thread: PTY -> ring -> destination.
    {
        let s = session.clone();
        let mut reader = reader;
        std::thread::Builder::new()
            .name(format!("pty-read-{}", spec.id))
            .spawn(move || {
                let mut buf = [0u8; 16 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            s.push_out(&buf[..n]);
                            match s.handshake_hit(&buf[..n]) {
                                Some(HandshakeStep::Send(nonce, key, env)) => {
                                    // Own thread: a write into ConPTY can block while its output is not being read.
                                    let s2 = s.clone();
                                    let read = read_secret.clone();
                                    let _ = std::thread::Builder::new()
                                        .name("pty-handshake".into())
                                        .spawn(move || send_token(&s2, &nonce, key.as_deref(), &env, &*read));
                                }
                                Some(HandshakeStep::Report(f, id, login)) => {
                                    if s.is_live() {
                                        f(id, login);
                                    }
                                }
                                None => {}
                            }
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
    }

    // Watcher thread: waits for the child, lets the output drain and closes the ConPTY.
    {
        let s = session.clone();
        let id = spec.id.clone();
        std::thread::Builder::new()
            .name(format!("pty-wait-{}", spec.id))
            .spawn(move || {
                let code = match child.wait() {
                    Ok(st) => st.exit_code() as i32,
                    Err(_) => -1,
                };
                std::thread::sleep(Duration::from_millis(250));
                *s.exit.lock() = Some(code);
                s.master.lock().take(); // closes the pseudo-console: the reader exits
                if !s.superseded.load(Ordering::SeqCst) {
                    on_exit(id, code);
                }
            })
            .map_err(|e| e.to_string())?;
    }

    Ok(session)
}

#[derive(Default)]
pub struct PtyManager {
    sessions: Mutex<HashMap<String, Arc<Session>>>,
}

impl PtyManager {
    pub fn insert(&self, id: String, s: Arc<Session>) {
        self.sessions.lock().insert(id, s);
    }
    pub fn get(&self, id: &str) -> Option<Arc<Session>> {
        self.sessions.lock().get(id).cloned()
    }
    pub fn remove(&self, id: &str) -> Option<Arc<Session>> {
        self.sessions.lock().remove(id)
    }
    pub fn ids(&self) -> Vec<String> {
        self.sessions.lock().keys().cloned().collect()
    }
    pub fn has_live(&self) -> bool {
        self.sessions
            .lock()
            .values()
            .any(|s| s.exit_code().is_none())
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::sync::mpsc;

    struct Collect(Mutex<Vec<u8>>);
    impl Sink for Collect {
        fn data(&self, b: Vec<u8>) {
            self.0.lock().extend(b);
        }
    }


    /// Acts as a terminal: waits for ConPTY's cursor query (ESC[6n) and answers it.
    fn answer_cursor(s: &Session, sink: &Collect) {
        for _ in 0..100 {
            if String::from_utf8_lossy(&sink.0.lock()).contains("[6n") {
                s.write(b"[1;1R").unwrap();
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn spec(args: &[&str]) -> SpawnSpec {
        SpawnSpec {
            id: "t".into(),
            program: "cmd.exe".into(),
            args: args.iter().map(|s| s.to_string()).collect(),
            cwd: None,
            env: HashMap::new(),
            cols: 80,
            rows: 24,
            remote_claude: None,
        }
    }

    #[test]
    fn a_superseded_process_does_not_report_its_exit_but_a_normal_one_does() {
        // Normal: killing a long process does report.
        let (tx, rx) = mpsc::channel();
        let normal = spawn(
            spec(&["/c", "ping -n 30 127.0.0.1 >nul"]),
            Box::new(move |_id, code| {
                let _ = tx.send(code);
            }),
        )
        .unwrap();
        let sink = Arc::new(Collect(Mutex::new(vec![])));
        normal.attach(sink.clone());
        answer_cursor(&normal, &sink);
        normal.kill();
        assert!(rx.recv_timeout(Duration::from_secs(15)).is_ok(), "a normal process's exit must be reported");

        // Superseded: doesn't report (if it did, the UI would mark the new process as finished).
        let (tx2, rx2) = mpsc::channel();
        let old = spawn(
            spec(&["/c", "ping -n 30 127.0.0.1 >nul"]),
            Box::new(move |_id, code| {
                let _ = tx2.send(code);
            }),
        )
        .unwrap();
        let sink2 = Arc::new(Collect(Mutex::new(vec![])));
        old.attach(sink2.clone());
        answer_cursor(&old, &sink2);
        old.supersede();
        old.kill();
        std::thread::sleep(Duration::from_secs(3));
        assert!(rx2.try_recv().is_err(), "a superseded process must not report its exit");
        assert_eq!(old.exit_code().is_some(), true, "but it must really have closed");
    }

    #[test]
    fn only_session_markers_are_recognized() {
        for n in ["CLAUDECODE", "claudecode", "CLAUDE_PID", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_MESSAGING_TOKEN"] {
            assert!(is_session_marker(n), "{n}");
        }
        // User configuration: left alone.
        for n in ["CLAUDE_CONFIG_DIR", "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_MAX_OUTPUT_TOKENS", "ANTHROPIC_API_KEY", "NO_COLOR", "PATH"] {
            assert!(!is_session_marker(n), "{n}");
        }
    }

    #[test]
    fn a_pane_cannot_choose_another_instance_or_orchestras_webview_profile() {
        // An environment row (or an imported backup's) naming another instance would make this pane's askpass read that
        // instance's vault. The pane gets the test process's own values (or none), never the row's.
        let mut sp = spec(&["/c", "echo I[%ORCHESTRA_INSTANCE%] D[%ORCHESTRA_DATA_DIR%] W[%WEBVIEW2_USER_DATA_FOLDER%] K[%ORCH_TEST_KEPT%]"]);
        sp.env.insert("ORCHESTRA_INSTANCE".into(), "evil".into());
        sp.env.insert("ORCHESTRA_DATA_DIR".into(), r"C:\evil".into());
        sp.env.insert("WEBVIEW2_USER_DATA_FOLDER".into(), r"C:\evil-profile".into());
        sp.env.insert("ORCH_TEST_KEPT".into(), "kept".into());
        let (tx, rx) = mpsc::channel();
        let s = spawn(
            sp,
            Box::new(move |_id, code| {
                let _ = tx.send(code);
            }),
        )
        .unwrap();
        let sink = Arc::new(Collect(Mutex::new(vec![])));
        s.attach(sink.clone());
        answer_cursor(&s, &sink);
        rx.recv_timeout(Duration::from_secs(15)).expect("did not exit");
        let out = String::from_utf8_lossy(&sink.0.lock()).to_string();
        assert!(!out.contains("evil"), "a pane chose the instance or the profile: {out:?}");
        assert!(out.contains("K[kept]"), "other rows still apply: {out:?}");
    }

    #[test]
    fn a_new_pane_does_not_inherit_another_sessions_markers() {
        std::env::set_var("CLAUDE_CODE_CHILD_SESSION", "canary-marker");
        std::env::set_var("ORCH_TEST_USER_CONFIG", "canary-config");
        let (tx, rx) = mpsc::channel();
        let s = spawn(
            spec(&["/c", "echo M[%CLAUDE_CODE_CHILD_SESSION%] C[%ORCH_TEST_USER_CONFIG%]"]),
            Box::new(move |_id, code| {
                let _ = tx.send(code);
            }),
        )
        .unwrap();
        let sink = Arc::new(Collect(Mutex::new(vec![])));
        s.attach(sink.clone());
        answer_cursor(&s, &sink);
        rx.recv_timeout(Duration::from_secs(15)).expect("did not exit");
        let out = String::from_utf8_lossy(&sink.0.lock()).to_string();
        // cmd prints «%VAR%» verbatim when the variable doesn't exist.
        assert!(!out.contains("canary-marker"), "the marker was inherited: {out:?}");
        assert!(out.contains("C[canary-config]"), "the user's configuration was lost: {out:?}");
    }

    #[test]
    fn echo_and_exit_code() {
        let (tx, rx) = mpsc::channel();
        let s = spawn(
            spec(&["/c", "echo hello-orchestra & exit 3"]),
            Box::new(move |_id, code| {
                let _ = tx.send(code);
            }),
        )
        .unwrap();
        let sink = Arc::new(Collect(Mutex::new(vec![])));
        s.attach(sink.clone());
        answer_cursor(&s, &sink);
        let code = rx.recv_timeout(Duration::from_secs(15)).expect("did not exit");
        assert_eq!(code, 3);
        let out = String::from_utf8_lossy(&sink.0.lock()).to_string();
        assert!(out.contains("hello-orchestra"), "output: {out:?}");
    }

    #[test]
    fn interactive_and_reattach() {
        let (tx, rx) = mpsc::channel();
        let s = spawn(
            spec(&[]),
            Box::new(move |_id, code| {
                let _ = tx.send(code);
            }),
        )
        .unwrap();
        let first = Arc::new(Collect(Mutex::new(vec![])));
        s.attach(first.clone());
        answer_cursor(&s, &first);
        s.write(b"echo marker-one\r").unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        // Late reattach: must receive the full history and then the live output.
        let sink = Arc::new(Collect(Mutex::new(vec![])));
        s.attach(sink.clone());
        s.write(b"echo marker-two\rexit\r").unwrap();
        let r = rx.recv_timeout(Duration::from_secs(15));
        let out = String::from_utf8_lossy(&sink.0.lock()).to_string();
        assert!(r.is_ok(), "did not exit; output: {out:?}");
        assert!(out.contains("marker-one"), "history missing: {out:?}");
        assert!(out.contains("marker-two"), "live output missing: {out:?}");
    }

    #[test]
    fn kill_kills_the_tree() {
        let (tx, rx) = mpsc::channel();
        let s = spawn(
            spec(&[]),
            Box::new(move |_id, code| {
                let _ = tx.send(code);
            }),
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(500));
        s.kill();
        rx.recv_timeout(Duration::from_secs(15)).expect("did not die");
    }

    // ---------- remote Claude token handshake (real ConPTY, a cmd.exe stands in for the server script) ----------

    const NONCE: &str = "0123456789abcdef0123456789abcdef";
    const CANARY: &str = "sk-ant-oat01-CANARYdummyTOKENnotREAL_0123456789";

    fn armed() -> Handshake {
        Handshake {
            watch: crate::remote_launch::MarkerWatch::new(NONCE),
            nonce: NONCE.into(),
            token_key: Some("claude-token:acc-1".into()),
            born: "acc-1".into(),
            born_login: false,
            env: Vec::new(),
            deadline: std::time::Instant::now() + Duration::from_secs(60),
            report: None,
        }
    }

    /// Fake vault: records WHEN it was asked (the only way the token is read) and answers the canary.
    fn recorder() -> (Arc<Mutex<Vec<std::time::Instant>>>, Arc<dyn Fn(&str) -> Option<String> + Send + Sync>) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let c2 = calls.clone();
        (calls, Arc::new(move |k: &str| {
            assert_eq!(k, "claude-token:acc-1");
            c2.lock().push(std::time::Instant::now());
            Some(CANARY.to_string())
        }))
    }

    #[test]
    fn the_token_is_read_and_typed_only_after_the_exact_marker() {
        // A decoy marker (other nonce) first, then 2 s of nothing, then the real marker, then the "server" reads two lines
        // (the leading bare CR and the token line) and shows what it got.
        let script = format!(
            "echo ORCH-ffffffffffffffffffffffffffffffff & ping -n 3 127.0.0.1 >nul & echo ORCH-{NONCE} & set /p A= & set /p L= & echo GOT[!L!] & ping -n 2 127.0.0.1 >nul"
        );
        let (calls, read) = recorder();
        let (tx, rx) = mpsc::channel();
        let start = std::time::Instant::now();
        let s = spawn_with(
            spec(&["/v:on", "/c", &script]),
            Some(armed()),
            Box::new(move |_id, code| {
                let _ = tx.send(code);
            }),
            read,
        )
        .unwrap();
        let sink = Arc::new(Collect(Mutex::new(vec![])));
        s.attach(sink.clone());
        answer_cursor(&s, &sink);
        rx.recv_timeout(Duration::from_secs(30)).expect("did not exit");
        let out = String::from_utf8_lossy(&sink.0.lock()).to_string();
        let calls = calls.lock();
        assert_eq!(calls.len(), 1, "read once: {out:?}");
        assert!(calls[0] - start >= Duration::from_millis(1500), "read before the real marker (decoy or too early)");
        assert!(out.contains(&format!("GOT[{NONCE}:T:{CANARY}]")), "the line reached the process: {out:?}");
    }

    #[test]
    fn the_agent_variables_go_first_and_the_server_login_never_reads_the_vault() {
        // The "server" reads three lines: the bare CR, the variable line and the end line (no token line).
        let script = format!("echo ORCH-{NONCE} & set /p A= & set /p E= & set /p Z= & echo GOT[!E!][!Z!] & ping -n 2 127.0.0.1 >nul");
        let (calls, read) = recorder();
        let mut hs = armed();
        hs.token_key = None;
        hs.env = vec![("F2_VAR".into(), "a b=c".into())];
        let (tx, rx) = mpsc::channel();
        let s = spawn_with(spec(&["/v:on", "/c", &script]), Some(hs), Box::new(move |_, c| { let _ = tx.send(c); }), read).unwrap();
        let sink = Arc::new(Collect(Mutex::new(vec![])));
        s.attach(sink.clone());
        answer_cursor(&s, &sink);
        rx.recv_timeout(Duration::from_secs(30)).expect("did not exit");
        let out = String::from_utf8_lossy(&sink.0.lock()).to_string();
        assert!(calls.lock().is_empty(), "the server's own login asked the vault");
        assert!(out.contains(&format!("GOT[{NONCE}:E:F2_VAR=a b=c][{NONCE}.]")), "{out:?}");
        assert!(!out.contains(":T:"), "{out:?}");
    }

    #[test]
    fn a_superseded_or_finished_session_never_gets_the_token() {
        let script = format!("ping -n 3 127.0.0.1 >nul & echo ORCH-{NONCE} & ping -n 3 127.0.0.1 >nul");
        let (calls, read) = recorder();
        let s = spawn_with(spec(&["/c", &script]), Some(armed()), Box::new(|_, _| {}), read).unwrap();
        let sink = Arc::new(Collect(Mutex::new(vec![])));
        s.attach(sink.clone());
        answer_cursor(&s, &sink);
        // Relaunch/account switch before the marker: the old process is superseded (pty_spawn does this) and must get nothing.
        s.supersede();
        std::thread::sleep(Duration::from_secs(5));
        s.kill();
        assert!(calls.lock().is_empty(), "a superseded session asked the vault");
    }

    #[test]
    fn an_expired_handshake_sends_nothing() {
        let script = format!("echo ORCH-{NONCE} & ping -n 2 127.0.0.1 >nul");
        let (calls, read) = recorder();
        let mut hs = armed();
        hs.deadline = std::time::Instant::now(); // already past when the marker arrives
        let (tx, rx) = mpsc::channel();
        let s = spawn_with(spec(&["/c", &script]), Some(hs), Box::new(move |_, c| { let _ = tx.send(c); }), read).unwrap();
        let sink = Arc::new(Collect(Mutex::new(vec![])));
        s.attach(sink.clone());
        answer_cursor(&s, &sink);
        rx.recv_timeout(Duration::from_secs(20)).expect("did not exit");
        assert!(String::from_utf8_lossy(&sink.0.lock()).contains(&format!("ORCH-{NONCE}")));
        assert!(calls.lock().is_empty(), "the vault was asked after the deadline");
    }

    #[test]
    fn a_missing_token_ends_the_read_loop_without_sending_anything_else() {
        let script = format!("echo ORCH-{NONCE} & set /p A= & set /p L= & echo GOT[!L!]");
        let read: Arc<dyn Fn(&str) -> Option<String> + Send + Sync> = Arc::new(|_| None);
        let (tx, rx) = mpsc::channel();
        let s = spawn_with(spec(&["/v:on", "/c", &script]), Some(armed()), Box::new(move |_, c| { let _ = tx.send(c); }), read).unwrap();
        let sink = Arc::new(Collect(Mutex::new(vec![])));
        s.attach(sink.clone());
        answer_cursor(&s, &sink);
        // Only `<nonce>.` is typed: the first read takes it; the second gets nothing and the process is killed.
        std::thread::sleep(Duration::from_secs(4));
        s.kill();
        let _ = rx.recv_timeout(Duration::from_secs(15));
        let out = String::from_utf8_lossy(&sink.0.lock()).to_string();
        assert!(!out.contains(":T:"), "{out:?}");
    }

    /// The remote command (single and double quotes, `$`, backslashes) must reach `ssh.exe` byte for byte through
    /// portable-pty's Windows command-line quoting. A node one-liner prints its argv as JSON (skipped without node).
    #[test]
    fn the_remote_command_survives_windows_argv_quoting() {
        if std::process::Command::new("node").arg("-v").output().is_err() {
            eprintln!("node not found: skipped");
            return;
        }
        let r = crate::remote_launch::RemoteClaude {
            token_key: Some("claude-token:acc-1".into()),
            server_login: false,
            login_account: None,
            agent: None,
            agent_session: None,
            cwd: "~/my app".into(),
            session_id: "1b4e28ba-2fa1-41d2-883f-0016d3cca427".into(),
            tmux: None,
            fresh: false,
            args: vec!["--model=opus".into(), "--dangerously-skip-permissions".into()],
            env: Vec::new(),
        };
        let remote = crate::remote_launch::remote_command(&r, NONCE).unwrap();
        let mut sp = spec(&[]);
        sp.program = "node".into();
        sp.args = vec![
            "-e".into(),
            "require('fs').writeFileSync(process.argv[1], JSON.stringify(process.argv.slice(2)))".into(),
        ];
        let dir = std::env::temp_dir().join(format!("orch-argv-{}", std::process::id()));
        let out_file = dir.with_extension("json");
        sp.args.push(out_file.to_string_lossy().into_owned());
        sp.args.push(remote.clone());
        let _ = std::fs::remove_file(&out_file);
        let s = spawn_with(sp, None, Box::new(|_, _| {}), Arc::new(|_| None)).unwrap();
        let sink = Arc::new(Collect(Mutex::new(vec![])));
        s.attach(sink.clone());
        // No fixed timings (this timed out once on a loaded CI runner): ConPTY's cursor query is answered whenever it comes,
        // and the test waits for what it checks, node's argv file, not for the exit notice. Generous deadline.
        let deadline = std::time::Instant::now() + Duration::from_secs(90);
        let mut answered = false;
        let got: Vec<String> = loop {
            if !answered && String::from_utf8_lossy(&sink.0.lock()).contains("[6n") {
                let _ = s.write(b"[1;1R"); // node may already have exited
                answered = true;
            }
            // Parsed only once complete: a half-written file is not JSON yet.
            if let Some(v) = std::fs::read_to_string(&out_file).ok().and_then(|t| serde_json::from_str(&t).ok()) {
                break v;
            }
            assert!(std::time::Instant::now() < deadline, "node did not write its argv: {:?}", String::from_utf8_lossy(&sink.0.lock()));
            std::thread::sleep(Duration::from_millis(50));
        };
        let _ = std::fs::remove_file(&out_file);
        assert_eq!(got, vec![remote]);
    }

    #[test]
    fn a_reattach_report_disarms_the_handshake_for_good() {
        // The "server" reports a kept-alive session (this nonce) and then prints the ready marker anyway: the vault is never
        // asked and the report is delivered once.
        let script = format!(
            "Start-Sleep 1; [Console]::Write([char]27 + ']7503;{NONCE};ORCHESTRA_ACCOUNT=acc-b' + [char]7); Start-Sleep 1; Write-Host 'ORCH-{NONCE}'; Start-Sleep 2"
        );
        let (calls, read) = recorder();
        let reports = Arc::new(Mutex::new(Vec::<Option<String>>::new()));
        let r2 = reports.clone();
        let mut hs = armed();
        hs.report = Some(Arc::new(move |a: Option<String>, _login: bool| r2.lock().push(a)));
        let (tx, rx) = mpsc::channel();
        let mut sp = spec(&["-NoProfile", "-NonInteractive", "-Command", &script]);
        sp.program = "powershell.exe".into();
        let s = spawn_with(sp, Some(hs), Box::new(move |_, c| { let _ = tx.send(c); }), read).unwrap();
        let sink = Arc::new(Collect(Mutex::new(vec![])));
        s.attach(sink.clone());
        answer_cursor(&s, &sink);
        rx.recv_timeout(Duration::from_secs(40)).expect("did not exit");
        let out = String::from_utf8_lossy(&sink.0.lock()).to_string();
        assert!(out.contains(&format!("ORCH-{NONCE}")), "the ready marker was printed: {out:?}");
        assert!(calls.lock().is_empty(), "the vault was read after a reattach report");
        assert_eq!(*reports.lock(), vec![Some("acc-b".to_string())]);
    }
}
