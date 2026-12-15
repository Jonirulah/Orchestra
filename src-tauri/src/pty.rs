//! Pseudo-terminal management (ConPTY on Windows) with a reconnect buffer.
//!
//! Each `Session` owns a child process and its PTY. The output is kept in a
//! ring (2 MiB) so the UI can reattach without losing what was already drawn
//! (webview reload, moving a pane elsewhere, etc.).

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, OnceLock};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

const RING_CAP: usize = 2 * 1024 * 1024;

/// Minimum gap between two deliveries of one pane's output to the window. Every delivery is a Tauri `Channel` message, and
/// each one is a script evaluated through the window thread (payloads of 1 KiB or more also make a fetch round trip through
/// it). ConPTY hands `ssh` output over in reads of a few KB: five panes redrawing at full speed sent ~1800-2300 messages per
/// second, and typing in any pane waited behind them (echo p50 290-500 ms, measured; see docs/ARCHITECTURE.md). The first chunk
/// after a pause goes out at once, so a key's echo in a quiet pane does not wait; during a burst what arrives is merged and sent
/// at most every `OUTPUT_GAP`. Ported from Whip (crates/pty/src/host.rs).
const OUTPUT_GAP: Duration = Duration::from_millis(6);
/// Cap of one merged delivery (xterm parses one message in one go: a huge one would stall every pane's rendering).
const OUTPUT_MAX: usize = 256 * 1024;
/// After the process ends and the pseudo-console is closed: how long the exit notice waits for the last output to be delivered.
const DELIVER_MAX: Duration = Duration::from_secs(1);

/// How much longer the deliverer may wait for more output before sending the `held` bytes it has; `None` = send now.
/// Nothing sent yet, or the last send was `OUTPUT_GAP` ago or more: now (a key's echo after a pause never waits). Full: now.
fn wait_budget(last_send: Option<Instant>, now: Instant, held: usize) -> Option<Duration> {
    if held >= OUTPUT_MAX {
        return None;
    }
    let left = (last_send? + OUTPUT_GAP).checked_duration_since(now)?;
    (!left.is_zero()).then_some(left)
}

/// Deliverer loop: merges the reader's chunks (in order, nothing dropped) and hands each batch to `out`, with `OUTPUT_GAP`
/// between batches. Returns when the reader is gone and everything it sent was delivered.
fn deliver(rx: mpsc::Receiver<Vec<u8>>, mut out: impl FnMut(Vec<u8>)) {
    let mut last_send: Option<Instant> = None;
    while let Ok(first) = rx.recv() {
        let mut batch = first;
        loop {
            // What is already queued always joins (no wait).
            while batch.len() < OUTPUT_MAX {
                match rx.try_recv() {
                    Ok(more) => batch.extend_from_slice(&more),
                    Err(_) => break,
                }
            }
            let Some(wait) = wait_budget(last_send, Instant::now(), batch.len()) else { break };
            match rx.recv_timeout(wait) {
                Ok(more) => batch.extend_from_slice(&more),
                Err(_) => break, // the gap is over, or the reader is gone: send what there is
            }
        }
        out(batch);
        last_send = Some(Instant::now());
    }
}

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

/// One launch attempt of a pane (audit P-09), made by the window (`panelaunch.ts`): `page` is random per page load (a webview
/// reload is a new page), `seq` grows in the page. `pty_spawn` refuses a launch that is not newer than the pane's floor (its
/// newest launch, or a close or kill sent after it), so a launch that was still preparing when its pane was closed, put to sleep
/// or launched again can never start a process afterwards. The `pty-exit` event carries it, so the window can tell a replaced
/// process's exit from the current one's.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct LaunchId {
    pub page: String,
    pub seq: u64,
}

impl LaunchId {
    /// Is `self` the same launch as `other` or an older one? Between pages, the one Rust heard from last is the newer (see
    /// `Floors`): a launch of another page than `other`'s counts as older here, which is right for the only callers (a
    /// session's launch against the live page's floor).
    fn not_newer_than(&self, other: &LaunchId) -> bool {
        self.page != other.page || self.seq <= other.seq
    }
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

impl Drop for Handshake {
    /// The agent variables can carry secrets of their own: wiped as soon as the handshake goes (sent, revoked, expired).
    fn drop(&mut self) {
        for (_, v) in &mut self.env {
            v.zeroize();
        }
    }
}

/// What the deliverer must do after feeding the handshake.
enum HandshakeStep {
    Send(String, Option<String>, SecretEnv),
    Report(Arc<dyn Fn(Option<String>, bool) + Send + Sync>, Option<String>, bool),
}

/// The agent variables taken out of a fired handshake: wiped when dropped.
struct SecretEnv(Vec<(String, String)>);
impl Drop for SecretEnv {
    fn drop(&mut self) {
        for (_, v) in &mut self.0 {
            v.zeroize();
        }
    }
}

/// Destination of the terminal output (in the real app, a Tauri `Channel`).
pub trait Sink: Send + Sync {
    /// Hands `bytes` over. Returns whether they were delivered: `false` (the window's channel failed) revokes the pane's token
    /// handshake for good (audit P-11): nobody can see that pane, so its ready marker must never make Rust send the token.
    fn data(&self, bytes: Vec<u8>) -> bool;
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
    /// The handshake was revoked (output not delivered, replaced, closed or killed): a token send already on its way (reading
    /// the vault) stops before writing anything. Set once, never cleared.
    hs_revoked: AtomicBool,
    /// The window's launch that started this process (`pty_spawn`); `None` in tests and for callers without one.
    launch: OnceLock<LaunchId>,
    /// `kill` was called: the process is going (its exit is recorded a moment later).
    killing: AtomicBool,
}

impl Session {
    /// Marks this session as superseded: stops sending output, won't report its exit, and its token handshake is revoked.
    pub fn supersede(&self) {
        self.superseded.store(true, Ordering::SeqCst);
        self.out.lock().sink = None;
        self.revoke_handshake();
    }

    /// Is this still the pane's live process (not replaced, not finished)?
    pub fn is_live(&self) -> bool {
        !self.superseded.load(Ordering::SeqCst) && self.exit.lock().is_none()
    }

    /// Revokes the token handshake for good (audit P-11): the armed one is dropped at once (its agent variables wiped) and a
    /// send already past the ready marker stops at its next check (after the vault read, before the write).
    pub fn revoke_handshake(&self) {
        self.hs_revoked.store(true, Ordering::SeqCst);
        drop(self.handshake.lock().take());
    }

    /// May the token still be sent to this process: live and its handshake never revoked?
    fn may_send_token(&self) -> bool {
        self.is_live() && !self.hs_revoked.load(Ordering::SeqCst)
    }

    /// The window's launch that started this process (see [`LaunchId`]).
    pub fn launch(&self) -> Option<&LaunchId> {
        self.launch.get()
    }

    /// Records the launch that started this process (once; `pty_spawn` does it before the session is visible to anyone).
    pub fn set_launch(&self, launch: LaunchId) {
        let _ = self.launch.set(launch);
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
            Hit::Ready => g.take().map(|mut h| {
                let env = SecretEnv(std::mem::take(&mut h.env));
                HandshakeStep::Send(std::mem::take(&mut h.nonce), h.token_key.take(), env)
            }),
            // Reattached: the handshake is dropped (the token is never read or sent for this launch).
            Hit::Report(id, login) => g.take().and_then(|mut h| h.report.take().map(|f| HandshakeStep::Report(f, id, login))),
        }
    }

    /// Ring and destination move together under one lock (see `attach`). Only the deliverer thread calls it. Then the batch
    /// feeds the token handshake, but only once it was delivered (audit P-11): a batch the window never got (its channel
    /// failed) revokes the handshake instead, so a ready marker in it, or in anything after it, never sends the token. Without
    /// a destination attached the batch only goes to the ring, which is not a failure.
    fn push_out(&self, batch: Vec<u8>) -> Option<HandshakeStep> {
        // A copy only while a handshake is armed (the seconds of a remote login): the sink takes the batch itself.
        let watch = self.handshake.lock().is_some().then(|| batch.clone());
        let delivered = {
            let mut o = self.out.lock();
            o.buf.extend(batch.iter().copied());
            let over = o.buf.len().saturating_sub(RING_CAP);
            if over > 0 {
                o.buf.drain(..over);
            }
            match (&o.sink, self.superseded.load(Ordering::SeqCst)) {
                (Some(s), false) => {
                    let ok = s.data(batch);
                    if !ok {
                        o.sink = None; // the window reattaches if it can
                    }
                    ok
                }
                _ => true,
            }
        };
        if !delivered {
            self.revoke_handshake();
            return None;
        }
        watch.and_then(|w| self.handshake_hit(&w))
    }

    /// Attaches a destination: it first receives the ring's history and then the live output.
    /// Everything happens under the same lock as `push_out`, so there are no gaps or duplicates. A history the destination
    /// fails to take revokes the token handshake (as in `push_out`) and the destination is not kept.
    pub fn attach(&self, sink: Arc<dyn Sink>) {
        let mut o = self.out.lock();
        if !o.buf.is_empty() {
            let (a, b) = o.buf.as_slices();
            let mut v = Vec::with_capacity(a.len() + b.len());
            v.extend_from_slice(a);
            v.extend_from_slice(b);
            if !sink.data(v) {
                o.sink = None;
                drop(o);
                self.revoke_handshake();
                return;
            }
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

    /// Kills the process and its whole tree (the shell may have children: ssh, claude, ...). Its token handshake goes first.
    pub fn kill(&self) {
        self.killing.store(true, Ordering::SeqCst);
        self.revoke_handshake();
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
///
/// Revocation (audit P-11: output not delivered, replaced, closed, killed) is checked before the vault read, after it (a close
/// while Credential Manager answers) and right before the write; the token and the payload are wiped as soon as they are not
/// needed. No lock is held across the write: a ConPTY write can block until output is read, and the deliverer that reads it
/// may be the one revoking. So a revocation that lands during the write call itself cannot recall what the OS already took.
fn send_token(session: &Session, nonce: &str, token_key: Option<&str>, env: &[(String, String)], read: &dyn Fn(&str) -> Option<String>) {
    if !session.may_send_token() {
        return;
    }
    let token: Option<Zeroizing<String>> = match token_key.map(|k| read(k).map(Zeroizing::new)) {
        None => None, // the server's own login: no token, only the agent variables
        Some(Some(t)) if crate::remote_launch::validate_token(&t).is_ok() => Some(t),
        Some(_) => {
            // Ends the remote read loop without a token (and without the variables): the script reports it and exits.
            if session.may_send_token() {
                let _ = session.write(format!("{nonce}.\r").as_bytes());
            }
            return;
        }
    };
    if !session.may_send_token() {
        // Revoked while the vault was read: the token is wiped here, never written. A process still running gets the
        // tokenless end line instead, so its script reports "no token" and exits rather than waiting at its read.
        drop(token);
        if session.is_live() {
            let _ = session.write(format!("{nonce}.\r").as_bytes());
        }
        return;
    }
    let payload = crate::remote_launch::handshake_payload(nonce, token.as_deref().map(String::as_str), env);
    drop(token);
    if session.may_send_token() {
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
        hs_revoked: AtomicBool::new(false),
        launch: OnceLock::new(),
        killing: AtomicBool::new(false),
    });

    // A thread that cannot be created leaves a process nobody watches: it is killed and its pseudo-console closed.
    let failed = |e: std::io::Error| {
        session.kill();
        session.master.lock().take();
        format!("Could not start the terminal: {e}")
    };

    // Deliverer thread: merged reader chunks -> ring -> destination (see `OUTPUT_GAP`) -> token handshake (only what was
    // delivered, see `push_out`). Says `delivered` when it is done.
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let (delivered_tx, delivered) = mpsc::channel::<()>();
    {
        let s = session.clone();
        std::thread::Builder::new()
            .name(format!("pty-out-{}", spec.id))
            .spawn(move || {
                deliver(rx, |batch| match s.push_out(batch) {
                    Some(HandshakeStep::Send(nonce, key, env)) => {
                        // Own thread: a write into ConPTY can block while its output is not being read (by this thread).
                        let s2 = s.clone();
                        let read = read_secret.clone();
                        let _ = std::thread::Builder::new()
                            .name("pty-handshake".into())
                            .spawn(move || send_token(&s2, &nonce, key.as_deref(), &env.0, &*read));
                    }
                    Some(HandshakeStep::Report(f, id, login)) => {
                        if s.is_live() {
                            f(id, login);
                        }
                    }
                    None => {}
                });
                let _ = delivered_tx.send(());
            })
            .map_err(failed)?;
    }

    // Reader thread: PTY -> deliverer.
    {
        let mut reader = reader;
        std::thread::Builder::new()
            .name(format!("pty-read-{}", spec.id))
            .spawn(move || {
                let mut buf = [0u8; 16 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if tx.send(buf[..n].to_vec()).is_err() {
                                break;
                            }
                        }
                    }
                }
                // `tx` drops here: the deliverer sends what is left and finishes.
            })
            .map_err(failed)?;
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
                s.master.lock().take(); // closes the pseudo-console: the reader exits
                // The last output reaches the ring and the destination before the session reads as finished and before the
                // exit notice (bounded: a reader that never ends must not hold the exit).
                let _ = delivered.recv_timeout(DELIVER_MAX);
                *s.exit.lock() = Some(code);
                if !s.superseded.load(Ordering::SeqCst) {
                    on_exit(id, code);
                }
            })
            .map_err(failed)?;
    }

    Ok(session)
}

/// What a pane had when `pty_spawn` refused a launch without touching anything (serialized to the window as is).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Previous {
    None,
    Running { launch: Option<LaunchId> },
    Exited { code: i32 },
}

/// The launch is not newer than the pane's floor: a newer launch, a close or a kill of the pane reached Rust first.
#[derive(Debug, PartialEq)]
pub struct Obsolete;

#[derive(Default)]
struct Floors {
    /// The live page: the last one Rust heard from. A message of a page that was live before and was replaced (a webview
    /// reload) is refused for good: a dead page's late invoke can never spawn or move the new page's floors. When a new page
    /// shows up the old floors are dropped (the map never outgrows one page's panes).
    page: Option<String>,
    retired: std::collections::HashSet<String>,
    by_id: HashMap<String, LaunchId>,
}

#[derive(Default)]
pub struct PtyManager {
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    /// Per pane: the newest launch it was given, or the launch a close or kill was sent up to (audit P-09).
    floors: Mutex<Floors>,
    /// Orchestra is shutting down (`shutdown`): no session is admitted any more. Set under the floors lock, like `admit` reads it.
    closed: AtomicBool,
    /// `pty_spawn` calls under way (`spawning`): the shutdown waits for them, so a process refused by `admit` is killed before
    /// Orchestra exits (on the updater's path the shutdown does not run on the main thread, where `pty_spawn` runs).
    in_flight: std::sync::atomic::AtomicUsize,
}

/// One `pty_spawn` under way (see `PtyManager::in_flight`); dropped when it returns.
pub struct Spawning<'a>(&'a PtyManager);
impl Drop for Spawning<'_> {
    fn drop(&mut self) {
        self.0.in_flight.fetch_sub(1, Ordering::SeqCst);
    }
}

impl PtyManager {
    /// A message of `page`: refused if that page was replaced; a new page becomes the live one, and every session started by
    /// an older page gets its token handshake revoked (that page can no longer show it). Called with the floors lock held.
    fn enter(&self, f: &mut Floors, page: &str) -> Result<(), Obsolete> {
        if f.retired.contains(page) {
            return Err(Obsolete);
        }
        if f.page.as_deref() != Some(page) {
            if let Some(old) = f.page.replace(page.to_string()) {
                f.retired.insert(old);
            }
            f.by_id.clear();
            for s in self.sessions.lock().values() {
                if s.launch().is_none_or(|l| l.page != page) {
                    s.revoke_handshake();
                }
            }
        }
        Ok(())
    }

    /// Raises the pane's floor to `to` (never lowers it). Called with the floors lock held, after `enter`.
    fn raise(f: &mut Floors, id: &str, to: &LaunchId) {
        match f.by_id.get(id) {
            Some(cur) if to.not_newer_than(cur) => {}
            _ => {
                f.by_id.insert(id.to_string(), to.clone());
            }
        }
    }

    fn obsolete_in(f: &Floors, id: &str, launch: &LaunchId) -> bool {
        f.retired.contains(&launch.page)
            || (f.page.as_deref() == Some(launch.page.as_str()) && f.by_id.get(id).is_some_and(|floor| launch.not_newer_than(floor)))
    }

    /// Would `launch` be refused as obsolete now? (`None`: a caller without launch ids, never refused.)
    pub fn is_obsolete(&self, id: &str, launch: Option<&LaunchId>) -> bool {
        launch.is_some_and(|l| Self::obsolete_in(&self.floors.lock(), id, l))
    }

    /// Takes the pane for `launch`: refuses an obsolete one, otherwise raises the floor to it and removes the pane's current
    /// session (returned: the caller supersedes and kills it, outside the lock). One step under both locks, so a close or a
    /// newer launch can't slip in between the check and the removal.
    pub fn claim(&self, id: &str, launch: Option<&LaunchId>) -> Result<Option<Arc<Session>>, Obsolete> {
        let mut f = self.floors.lock();
        if let Some(l) = launch {
            if Self::obsolete_in(&f, id, l) {
                return Err(Obsolete);
            }
            self.enter(&mut f, &l.page)?;
            Self::raise(&mut f, id, l);
        }
        Ok(self.sessions.lock().remove(id))
    }

    /// Puts the new session in, unless a close, a kill or a newer launch of the pane came while it was being spawned (then it
    /// is handed back for the caller to kill: nobody would ever attach to it).
    pub fn admit(&self, id: &str, s: Arc<Session>) -> Result<(), Arc<Session>> {
        let f = self.floors.lock();
        if self.closed.load(Ordering::SeqCst) {
            return Err(s); // spawned while Orchestra was closing: the caller kills it
        }
        if let Some(l) = s.launch() {
            let ours = f.page.as_deref() == Some(l.page.as_str()) && f.by_id.get(id) == Some(l);
            if !ours {
                return Err(s);
            }
        }
        self.sessions.lock().insert(id.to_string(), s);
        Ok(())
    }

    /// Close (pane disposed): raises the floor to `upto` and removes the pane's session if it is not newer than `upto` (a
    /// session of a launch sent after the close is left alone). `upto` absent: removes whatever is there.
    pub fn close_upto(&self, id: &str, upto: Option<&LaunchId>) -> Option<Arc<Session>> {
        let mut f = self.floors.lock();
        if let Some(u) = upto {
            self.enter(&mut f, &u.page).ok()?; // a dead page closes nothing
            Self::raise(&mut f, id, u);
        }
        let mut sessions = self.sessions.lock();
        let older = sessions.get(id).is_some_and(|s| match (s.launch(), upto) {
            (Some(l), Some(u)) => l.not_newer_than(u),
            _ => true,
        });
        if older {
            sessions.remove(id)
        } else {
            None
        }
    }

    /// Kill (sleep, sign-out): like [`close_upto`](Self::close_upto) but the session stays (its exit is shown). `pty_kill`
    /// runs off the main thread, so a wake's spawn can get in before it: that newer process is not the one asked to die.
    pub fn kill_target(&self, id: &str, upto: Option<&LaunchId>) -> Option<Arc<Session>> {
        let mut f = self.floors.lock();
        if let Some(u) = upto {
            self.enter(&mut f, &u.page).ok()?; // a dead page kills nothing
            Self::raise(&mut f, id, u);
        }
        let s = self.sessions.lock().get(id).cloned()?;
        match (s.launch(), upto) {
            (Some(l), Some(u)) if !l.not_newer_than(u) => None,
            _ => Some(s),
        }
    }

    /// A page announces itself (`pty_hello`): it becomes the live page (see `enter`).
    pub fn hello(&self, page: &str) {
        let mut f = self.floors.lock();
        let _ = self.enter(&mut f, page);
    }

    /// What the pane has now (for a refused launch: nothing was touched). A process already being killed is not reported as
    /// running (its exit follows within a moment).
    pub fn previous(&self, id: &str) -> Previous {
        match self.get(id) {
            None => Previous::None,
            Some(s) => match s.exit_code() {
                Some(code) => Previous::Exited { code },
                None if s.is_live() && !s.killing.load(Ordering::SeqCst) => Previous::Running { launch: s.launch().cloned() },
                None => Previous::None,
            },
        }
    }

    pub fn get(&self, id: &str) -> Option<Arc<Session>> {
        self.sessions.lock().get(id).cloned()
    }
    pub fn ids(&self) -> Vec<String> {
        self.sessions.lock().keys().cloned().collect()
    }
    /// Exit (lifecycle.rs): admits nothing more, kills every terminal's tree (in parallel: `taskkill` takes a moment each) and
    /// waits at most `max` for their exits (the watcher closes each pseudo-console, so conhost goes too). Their exits are not
    /// reported (superseded): the window is going. Returns how many had not exited in time.
    pub fn shutdown(&self, max: Duration) -> usize {
        let t0 = std::time::Instant::now();
        let all: Vec<Arc<Session>> = {
            let _f = self.floors.lock();
            self.closed.store(true, Ordering::SeqCst);
            self.sessions.lock().drain().map(|(_, s)| s).collect()
        };
        for s in &all {
            s.supersede();
            if s.exit_code().is_none() {
                let s = s.clone();
                let _ = std::thread::Builder::new().name("pty-shutdown".into()).spawn(move || s.kill());
            }
        }
        loop {
            let left = all.iter().filter(|s| s.exit_code().is_none()).count() + self.in_flight.load(Ordering::SeqCst);
            if left == 0 || t0.elapsed() >= max {
                return left;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    /// Orchestra is shutting down: `pty_spawn` refuses before spawning anything.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Marks a `pty_spawn` as under way until the returned value is dropped.
    pub fn spawning(&self) -> Spawning<'_> {
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        Spawning(self)
    }

    pub fn has_live(&self) -> bool {
        self.sessions
            .lock()
            .values()
            .any(|s| s.exit_code().is_none())
    }
}

/// Launch floors (audit P-09), without processes: which launches `pty_spawn` refuses after a newer launch, a close or a kill.
#[cfg(test)]
mod floor_tests {
    use super::*;

    fn l(page: &str, seq: u64) -> LaunchId {
        LaunchId { page: page.into(), seq }
    }

    #[test]
    fn a_launch_not_newer_than_the_floor_is_obsolete() {
        let m = PtyManager::default();
        assert!(!m.is_obsolete("p", Some(&l("a", 5))), "nothing seen yet");
        assert!(m.claim("p", Some(&l("a", 5))).is_ok());
        assert!(m.is_obsolete("p", Some(&l("a", 5))), "the same launch twice (double spawn)");
        assert!(m.is_obsolete("p", Some(&l("a", 4))), "an older launch after a newer one");
        assert!(!m.is_obsolete("p", Some(&l("a", 6))));
        assert!(!m.is_obsolete("other", Some(&l("a", 1))), "floors are per pane");
        assert_eq!(m.claim("p", Some(&l("a", 3))).err(), Some(Obsolete));
        assert!(!m.is_obsolete("p", None), "a caller without launch ids is never refused");
    }

    #[test]
    fn a_close_or_a_kill_refuses_every_launch_sent_before_it() {
        let m = PtyManager::default();
        // Launch 7 still preparing in the window when the pane is closed (floor sent up to 7): it can never spawn.
        assert!(m.close_upto("p", Some(&l("a", 7))).is_none());
        assert!(m.is_obsolete("p", Some(&l("a", 7))));
        assert!(!m.is_obsolete("p", Some(&l("a", 8))), "the pane opened again gets newer launches");
        // A floor never goes down: a late kill up to an older launch doesn't reopen anything.
        assert!(m.kill_target("p", Some(&l("a", 2))).is_none());
        assert!(m.is_obsolete("p", Some(&l("a", 7))));
    }

    #[test]
    fn a_new_page_starts_over_and_drops_the_old_pages_floors() {
        let m = PtyManager::default();
        assert!(m.claim("p", Some(&l("old", 900))).is_ok());
        assert!(m.claim("q", Some(&l("old", 901))).is_ok());
        // After a webview reload the counter starts again: the new page's launches are newer than anything of the old one.
        assert!(!m.is_obsolete("p", Some(&l("new", 1))));
        assert!(m.claim("p", Some(&l("new", 1))).is_ok());
        assert_eq!(m.floors.lock().by_id.len(), 1, "the old page's floors were kept");
        assert!(m.is_obsolete("p", Some(&l("new", 1))));
        // A late invoke of the dead page: refused, and it doesn't move anything.
        assert!(m.is_obsolete("z", Some(&l("old", 5000))), "a replaced page could still spawn");
        assert_eq!(m.claim("z", Some(&l("old", 5000))).err(), Some(Obsolete));
        assert!(m.close_upto("p", Some(&l("old", 5000))).is_none());
        assert!(!m.is_obsolete("p", Some(&l("new", 2))), "a dead page's close raised the live page's floor");
        // A page that announces itself retires the previous one before it launches anything.
        m.hello("newer");
        assert!(m.is_obsolete("p", Some(&l("new", 99))), "the announced page did not retire the previous one");
    }
}

/// Output delivery (no PTY): the send-now-or-wait decision and the merging loop.
#[cfg(test)]
mod deliver_tests {
    use super::*;

    #[test]
    fn a_chunk_after_a_pause_or_the_first_one_goes_out_at_once() {
        let now = Instant::now();
        assert_eq!(wait_budget(None, now, 1), None, "the first output of a pane waited");
        assert_eq!(wait_budget(Some(now - OUTPUT_GAP), now, 1), None, "a key's echo after the gap waited");
        assert_eq!(wait_budget(Some(now - Duration::from_secs(5)), now, 1), None, "a key's echo after a pause waited");
    }

    #[test]
    fn during_a_burst_the_wait_ends_at_the_previous_send_plus_the_gap() {
        let now = Instant::now();
        let last = now - Duration::from_millis(2);
        // The deadline is fixed by the last send, not by the newest chunk: output every few ms forever still goes out.
        assert_eq!(wait_budget(Some(last), now, 10), Some(OUTPUT_GAP - Duration::from_millis(2)));
        assert_eq!(wait_budget(Some(now), now, 10), Some(OUTPUT_GAP));
        let later = now + Duration::from_millis(3);
        assert_eq!(wait_budget(Some(last), later, 10), Some(OUTPUT_GAP - Duration::from_millis(5)));
    }

    #[test]
    fn a_full_batch_goes_out_without_waiting_for_the_gap() {
        let now = Instant::now();
        assert_eq!(wait_budget(Some(now), now, OUTPUT_MAX), None);
        assert_eq!(wait_budget(Some(now), now, OUTPUT_MAX - 1), Some(OUTPUT_GAP));
    }

    /// Runs `deliver` over `chunks` already queued (the reader already gone): what each send carried.
    fn run_queued(chunks: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
        let (tx, rx) = mpsc::channel();
        for c in chunks {
            tx.send(c).unwrap();
        }
        drop(tx);
        let mut sent = Vec::new();
        deliver(rx, |b| sent.push(b));
        sent
    }

    #[test]
    fn a_burst_of_small_chunks_goes_out_in_one_send_in_order_and_whole() {
        let chunks: Vec<Vec<u8>> = (0..2000).map(|i| format!("chunk {i:04} with some padding like ConPTY\r\n").into_bytes()).collect();
        let expected = chunks.concat();
        let sent = run_queued(chunks);
        assert_eq!(sent.concat(), expected, "bytes lost, duplicated or reordered");
        assert_eq!(sent.len(), 1, "2000 queued chunks in {} sends", sent.len());
    }

    #[test]
    fn a_batch_never_grows_past_the_cap_by_more_than_one_chunk() {
        let chunk = vec![b'x'; 16 * 1024];
        let chunks: Vec<Vec<u8>> = (0..64u8).map(|i| { let mut c = chunk.clone(); c[0] = i; c }).collect(); // 1 MiB
        let expected = chunks.concat();
        let sent = run_queued(chunks);
        assert_eq!(sent.concat(), expected);
        assert!(sent.len() >= 4, "1 MiB in {} sends", sent.len());
        assert!(sent.iter().all(|b| b.len() <= OUTPUT_MAX + chunk.len()), "{:?}", sent.iter().map(Vec::len).collect::<Vec<_>>());
    }

    #[test]
    fn steady_output_is_merged_and_sends_keep_the_gap_and_nothing_is_lost_at_the_end() {
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let started = Instant::now();
        let producer = std::thread::spawn(move || {
            let mut all = Vec::new();
            // One chunk per millisecond, spun (a sleep could round up to the 15.6 ms Windows tick and space them out).
            for i in 0..300u32 {
                let c = format!("{i};").into_bytes();
                all.extend_from_slice(&c);
                tx.send(c).unwrap();
                let next = started + Duration::from_millis(u64::from(i) + 1);
                while Instant::now() < next {
                    std::hint::spin_loop();
                }
            }
            all // `tx` drops here: the deliverer must still send the tail
        });
        let mut sent: Vec<(Instant, Vec<u8>)> = Vec::new();
        deliver(rx, |b| sent.push((Instant::now(), b)));
        let all = producer.join().unwrap();
        let got: Vec<u8> = sent.iter().flat_map(|(_, b)| b.clone()).collect();
        assert_eq!(got, all, "bytes lost, duplicated or reordered");
        assert!(sent.len() < 300 / 2, "300 chunks in {} sends: not merged", sent.len());
        // Never starved: output that keeps coming still goes out (at least one send per 50 ms of streaming, loosely).
        let streamed = sent.last().unwrap().0 - started;
        assert!(sent.len() as u128 >= streamed.as_millis() / 50, "{} sends in {streamed:?}: held back while output kept coming", sent.len());
        // The last send may come early: the reader went away and what is left goes at once.
        for w in sent[..sent.len() - 1].windows(2) {
            assert!(w[1].0 - w[0].0 >= OUTPUT_GAP, "two sends {:?} apart", w[1].0 - w[0].0);
        }
    }

    #[test]
    fn keys_typed_after_a_pause_each_go_out_alone() {
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let (got_tx, got_rx) = mpsc::channel::<(Instant, Vec<u8>)>();
        let d = std::thread::spawn(move || deliver(rx, |b| { let _ = got_tx.send((Instant::now(), b)); }));
        for key in [b"a", b"b", b"c"] {
            std::thread::sleep(OUTPUT_GAP * 5);
            let t0 = Instant::now();
            tx.send(key.to_vec()).unwrap();
            let (at, b) = got_rx.recv_timeout(Duration::from_secs(2)).expect("the echo never went out");
            assert_eq!(b, key.to_vec(), "a key's echo was merged with something else");
            // Loose bound (a loaded runner): the exact rule is `a_chunk_after_a_pause_or_the_first_one_goes_out_at_once`.
            assert!(at - t0 < Duration::from_millis(500), "a key's echo waited {:?}", at - t0);
        }
        drop(tx);
        d.join().unwrap();
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::sync::mpsc;

    struct Collect(Mutex<Vec<u8>>);
    impl Sink for Collect {
        fn data(&self, b: Vec<u8>) -> bool {
            self.0.lock().extend(b);
            true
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

    fn launched(m: &PtyManager, seq: u64) -> Result<Arc<Session>, Obsolete> {
        let launch = LaunchId { page: "pg".into(), seq };
        // What `pty_spawn` does, minus Tauri: claim (floor up, old one out), spawn, admit.
        if let Some(old) = m.claim("t", Some(&launch))? {
            old.supersede();
            old.kill();
        }
        let s = spawn(spec(&["/c", "ping -n 30 127.0.0.1 >nul"]), Box::new(|_, _| {})).unwrap();
        s.set_launch(launch);
        m.admit("t", s.clone()).map_err(|late| {
            late.supersede();
            late.kill();
            Obsolete
        })?;
        Ok(s)
    }

    #[test]
    fn two_launches_of_one_pane_leave_one_process_and_a_stale_one_never_spawns() {
        let m = PtyManager::default();
        let first = launched(&m, 1).unwrap();
        let second = launched(&m, 2).unwrap();
        assert!(Arc::ptr_eq(&m.get("t").unwrap(), &second));
        // The older launch arriving late (it was still preparing): refused, the newer process untouched.
        assert!(launched(&m, 1).is_err(), "an obsolete launch spawned");
        assert!(Arc::ptr_eq(&m.get("t").unwrap(), &second));
        // A launch claimed and spawned while a close came in: the close wins, the late session is killed, not kept.
        let launch3 = LaunchId { page: "pg".into(), seq: 3 };
        let _ = m.claim("t", Some(&launch3)).unwrap();
        let late = spawn(spec(&["/c", "ping -n 30 127.0.0.1 >nul"]), Box::new(|_, _| {})).unwrap();
        late.set_launch(launch3.clone());
        let _ = m.close_upto("t", Some(&LaunchId { page: "pg".into(), seq: 4 }));
        let back = m.admit("t", late).expect_err("a session spawned across a close was kept");
        back.kill();
        assert!(m.get("t").is_none());
        // A kill sent up to an older launch spares a newer process (pty_kill runs off the main thread).
        let five = launched(&m, 5).unwrap();
        assert!(m.kill_target("t", Some(&LaunchId { page: "pg".into(), seq: 4 })).is_none(), "a sleep's late kill hit the wake's process");
        assert!(m.kill_target("t", Some(&LaunchId { page: "pg".into(), seq: 5 })).is_some());
        for s in [first, second, five] {
            s.kill();
        }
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

    /// Exit (lifecycle.rs): every terminal's tree is killed, its exit is not reported (the window is going), nothing more is
    /// admitted and the wait is bounded; a `pty_spawn` under way is waited for.
    #[test]
    fn shutdown_kills_every_terminal_and_admits_nothing_more() {
        let m = PtyManager::default();
        let (tx, rx) = mpsc::channel();
        let mut all = Vec::new();
        for id in ["a", "b"] {
            let tx = tx.clone();
            let mut sp = spec(&["/c", "ping -n 60 127.0.0.1 >nul"]);
            sp.id = id.into();
            let s = spawn(sp, Box::new(move |id, _code| { let _ = tx.send(id); })).unwrap();
            assert!(m.admit(id, s.clone()).is_ok());
            all.push(s);
        }
        std::thread::sleep(Duration::from_millis(500));
        let t0 = Instant::now();
        assert_eq!(m.shutdown(Duration::from_secs(10)), 0, "every terminal exited within the bound");
        assert!(t0.elapsed() < Duration::from_secs(10));
        assert!(all.iter().all(|s| s.exit_code().is_some()));
        assert!(m.ids().is_empty());
        assert!(rx.recv_timeout(Duration::from_millis(500)).is_err(), "exits at shutdown are not reported");
        // A process spawned now (a launch that raced the exit) is refused: the caller kills it.
        let late = spawn(spec(&["/c", "ping -n 60 127.0.0.1 >nul"]), Box::new(|_, _| {})).unwrap();
        let back = m.admit("c", late).expect_err("a session was admitted after the shutdown");
        back.kill();
        // A spawn under way holds the shutdown until it returns (bounded).
        let m2 = PtyManager::default();
        let t1 = Instant::now();
        std::thread::scope(|sc| {
            let busy = m2.spawning();
            sc.spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                drop(busy);
            });
            assert_eq!(m2.shutdown(Duration::from_secs(5)), 0);
            assert!(t1.elapsed() >= Duration::from_millis(250), "returned before the spawn under way finished");
        });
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

    // ---------- output delivery through a real ConPTY (see `OUTPUT_GAP`) ----------

    /// Records deliveries like `Timed`, and whether the session already read as finished when each one arrived.
    struct ExitWatch(Timed, Mutex<Option<Arc<Session>>>, AtomicBool);
    impl Sink for ExitWatch {
        fn data(&self, b: Vec<u8>) -> bool {
            if self.1.lock().as_ref().is_some_and(|s| s.exit_code().is_some()) {
                self.2.store(true, Ordering::SeqCst);
            }
            self.0.data(b)
        }
    }

    #[test]
    fn the_last_output_reaches_the_sink_before_the_exit_notice_and_the_exit_is_not_held() {
        let watch = Arc::new(ExitWatch(Timed(Mutex::new((Vec::new(), Vec::new()))), Mutex::new(None), AtomicBool::new(false)));
        let at_exit = Arc::new(Mutex::new(None::<(Vec<u8>, std::time::Instant)>));
        let (w2, a2) = (watch.clone(), at_exit.clone());
        let (tx, rx) = mpsc::channel();
        let s = spawn(
            spec(&["/c", "(for /L %i in (1,1,3000) do @echo line %i) & echo LAST-LINE"]),
            Box::new(move |_id, _code| {
                *a2.lock() = Some(((w2.0).0.lock().1.clone(), std::time::Instant::now()));
                let _ = tx.send(());
            }),
        )
        .unwrap();
        *watch.1.lock() = Some(s.clone());
        s.attach(watch.clone());
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !String::from_utf8_lossy(&(watch.0).0.lock().1).contains("[6n") && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        s.write(b"\x1b[1;1R").unwrap();
        rx.recv_timeout(Duration::from_secs(60)).expect("did not exit");
        std::thread::sleep(Duration::from_millis(300)); // anything late would land now
        watch.1.lock().take(); // (the session holds this sink: break the cycle)
        let (seen, exit_at) = at_exit.lock().take().unwrap();
        let g = (watch.0).0.lock();
        assert!(String::from_utf8_lossy(&seen).contains("LAST-LINE"), "the exit notice came before the last output");
        assert_eq!(seen, g.1, "output reached the sink after the exit notice");
        assert!(!watch.2.load(Ordering::SeqCst), "the session read as finished while its output was still being delivered");
        // The watcher waits 250 ms and then for the deliverer: a deliverer that never finishes (the reader's sender kept
        // alive somewhere) would hold every exit for DELIVER_MAX (about 1250 ms here).
        let last = g.0.last().unwrap().0;
        assert!(exit_at - last < Duration::from_millis(1100), "exit notice {:?} after the last output", exit_at - last);
    }

    #[test]
    fn every_reattach_mid_burst_gets_the_stream_once_without_gaps_or_duplicates() {
        let (tx, rx) = mpsc::channel();
        let s = spawn(
            spec(&["/c", "for /L %i in (1,1,8000) do @echo line %i"]),
            Box::new(move |_id, code| {
                let _ = tx.send(code);
            }),
        )
        .unwrap();
        let first = Arc::new(Collect(Mutex::new(vec![])));
        s.attach(first.clone());
        answer_cursor(&s, &first);
        // A webview reload / a pane moved while output pours in: the UI attaches again and again.
        let mut sinks = vec![first];
        while rx.try_recv().is_err() {
            std::thread::sleep(Duration::from_millis(15));
            let next = Arc::new(Collect(Mutex::new(vec![])));
            s.attach(next.clone());
            sinks.push(next);
            assert!(sinks.len() < 4000, "did not exit");
        }
        let full = s.tail_bytes(RING_CAP);
        assert!(String::from_utf8_lossy(&full).contains("line 8000"));
        assert!(full.len() < RING_CAP, "the ring wrapped: the test needs less output");
        assert!(sinks.len() > 3, "too few reattaches to mean anything");
        // Each destination got the history at its attach and then live output: always a prefix of the whole stream.
        for (i, k) in sinks.iter().enumerate() {
            let got = k.0.lock();
            assert!(full.starts_with(&got), "attach #{i}: {} bytes that are not the stream's start", got.len());
        }
        assert_eq!(*sinks.last().unwrap().0.lock(), full, "the last destination missed output");
    }

    /// A destination that stops accepting output, the way a failed Tauri `Channel` send does: no panic, it just says so. With
    /// `after_marker`, it delivers everything until the batch that carries the ready marker, and fails from that one on.
    struct Refusing {
        after_marker: bool,
        failing: AtomicBool,
    }
    impl Sink for Refusing {
        fn data(&self, b: Vec<u8>) -> bool {
            if self.after_marker && String::from_utf8_lossy(&b).contains(&format!("ORCH-{NONCE}")) {
                self.failing.store(true, Ordering::SeqCst);
            }
            !self.failing.load(Ordering::SeqCst) && self.after_marker
        }
    }

    /// Launches `script` with an armed handshake and `sink` attached, answers ConPTY's cursor query blind (a refusing sink can't
    /// show it; repeats are harmless), waits for the marker's time to pass and returns how many times the vault was asked.
    fn vault_reads_with(script: &str, sink: Arc<dyn Sink>) -> usize {
        let (calls, read) = recorder();
        let s = spawn_with(spec(&["/c", script]), Some(armed()), Box::new(|_, _| {}), read).unwrap();
        s.attach(sink);
        for _ in 0..3 {
            std::thread::sleep(Duration::from_millis(400));
            let _ = s.write(b"\x1b[1;1R");
        }
        std::thread::sleep(Duration::from_secs(5));
        s.kill();
        let n = calls.lock().len();
        n
    }

    #[test]
    fn if_the_output_cannot_be_delivered_the_handshake_stops_and_the_token_is_never_read() {
        // Audit P-11 (TERM-07): the window's channel fails (a returned error, not a panic) while ssh logs in, and the ready
        // marker comes later. Nobody can see this pane, so the marker must never make Rust read and type the token.
        let script = format!("ping -n 3 127.0.0.1 >nul & echo ORCH-{NONCE} & ping -n 3 127.0.0.1 >nul");
        // Control: the same launch with a working destination does read the token (so the cases below are not vacuous).
        assert_eq!(vault_reads_with(&script, Arc::new(Collect(Mutex::new(vec![])))), 1, "control: the marker was not seen");
        let broken = Arc::new(Refusing { after_marker: false, failing: AtomicBool::new(true) });
        assert_eq!(vault_reads_with(&script, broken), 0, "the token was read for a pane whose output goes nowhere");
    }

    #[test]
    fn a_delivery_that_fails_on_the_markers_own_batch_never_sends_the_token() {
        // The batch with the marker is the first one the window doesn't get: the handshake is fed only with delivered output,
        // so it never fires.
        let script = format!("ping -n 3 127.0.0.1 >nul & echo ORCH-{NONCE} & ping -n 3 127.0.0.1 >nul");
        let sink = Arc::new(Refusing { after_marker: true, failing: AtomicBool::new(false) });
        assert_eq!(vault_reads_with(&script, sink), 0, "the token was read for a marker the window never got");
    }

    #[test]
    fn a_close_while_the_vault_is_read_never_writes_the_token() {
        // The marker fired and the vault is being read (Credential Manager can take a while) when the pane is closed: the token
        // read must not be written, nor the agent variables.
        let script = format!("echo ORCH-{NONCE} & set /p A= & echo GOT[!A!] & ping -n 3 127.0.0.1 >nul");
        let slot: Arc<Mutex<Option<Arc<Session>>>> = Arc::new(Mutex::new(None));
        let (slot2, reads) = (slot.clone(), Arc::new(Mutex::new(0usize)));
        let reads2 = reads.clone();
        let read: Arc<dyn Fn(&str) -> Option<String> + Send + Sync> = Arc::new(move |_k: &str| {
            *reads2.lock() += 1;
            // The pane closes while the vault answers (what `pty_close` does to the session).
            if let Some(s) = slot2.lock().as_ref() {
                s.revoke_handshake();
            }
            Some(CANARY.to_string())
        });
        let s = spawn_with(spec(&["/v:on", "/c", &script]), Some(armed()), Box::new(|_, _| {}), read).unwrap();
        *slot.lock() = Some(s.clone());
        let sink = Arc::new(Collect(Mutex::new(vec![])));
        s.attach(sink.clone());
        answer_cursor(&s, &sink);
        std::thread::sleep(Duration::from_secs(4));
        s.kill();
        slot.lock().take(); // (the reader closure holds the session: break the cycle)
        let out = String::from_utf8_lossy(&sink.0.lock()).to_string();
        assert_eq!(*reads.lock(), 1, "the marker did not fire (vacuous): {out:?}");
        assert!(!out.contains(CANARY) && !out.contains(":T:") && !out.contains(":E:"), "the token reached the process: {out:?}");
        // Only the tokenless end line (the script then reports "no token" and exits instead of waiting at its read).
        assert!(!out.contains("GOT[") || out.contains(&format!("GOT[{NONCE}.]")), "{out:?}");
    }

    #[test]
    fn a_reloaded_window_revokes_the_old_pages_handshakes() {
        // Audit P-11: after a webview reload the old page's channels are gone (and a Tauri send to them doesn't even fail), so
        // the first message of the new page revokes every handshake started by the old one.
        let m = PtyManager::default();
        let old_launch = LaunchId { page: "old".into(), seq: 1 };
        let _ = m.claim("a", Some(&old_launch)).unwrap();
        let s = spawn_with(spec(&["/c", "ping -n 30 127.0.0.1 >nul"]), Some(armed()), Box::new(|_, _| {}), recorder().1).unwrap();
        s.set_launch(old_launch);
        assert!(m.admit("a", s.clone()).is_ok());
        assert!(s.may_send_token());
        let _ = m.claim("b", Some(&LaunchId { page: "new".into(), seq: 1 })).unwrap();
        assert!(!s.may_send_token(), "the old page's session kept its handshake");
        assert!(s.handshake.lock().is_none());
        s.kill();
    }

    #[test]
    fn a_replaced_process_has_its_handshake_dropped_at_once() {
        // Supersede (relaunch, account switch) and kill revoke: the armed handshake (and its agent variables) is gone right
        // away, not when the old process finally ends.
        let s = spawn_with(spec(&["/c", "ping -n 30 127.0.0.1 >nul"]), Some(armed()), Box::new(|_, _| {}), recorder().1).unwrap();
        assert!(s.handshake.lock().is_some());
        s.supersede();
        assert!(s.handshake.lock().is_none(), "a superseded session kept its handshake");
        assert!(!s.may_send_token());
        s.kill();
    }

    // ---------- output delivery benchmark (by hand: a real sshd; see docs/ARCHITECTURE.md) ----------

    /// Records every delivery: when, and how many bytes.
    struct Timed(Mutex<(Vec<(std::time::Instant, usize)>, Vec<u8>)>);
    impl Sink for Timed {
        fn data(&self, b: Vec<u8>) -> bool {
            let mut g = self.0.lock();
            g.0.push((std::time::Instant::now(), b.len()));
            g.1.extend(b);
            true
        }
    }

    /// A throwaway sshd with python3 and `scripts/perf-tui.py` copied to `~/tui.py`: `ORCHESTRA_E2E_PERF=<port>`, `ORCHESTRA_E2E_PERF_USER`,
    /// `ORCHESTRA_E2E_PERF_KEY` (private key file) and `ORCHESTRA_E2E_PERF_KH` (its own known_hosts file).
    fn perf_ssh(cmd: &str) -> SpawnSpec {
        let var = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("missing {k}"));
        let (port, user, key, kh) = (var("ORCHESTRA_E2E_PERF"), var("ORCHESTRA_E2E_PERF_USER"), var("ORCHESTRA_E2E_PERF_KEY"), var("ORCHESTRA_E2E_PERF_KH"));
        let (key, kh) = (key.as_str(), kh.as_str());
        let mut sp = spec(&[]);
        sp.program = r"C:\Windows\System32\OpenSSH\ssh.exe".into();
        sp.cols = 120;
        sp.rows = 40;
        // Only that key (never the agent's), only that known_hosts (no spaces in its path), no ~/.ssh/config.
        sp.args = ["-F", "none", "-tt", "-i", key, "-o", "IdentitiesOnly=yes", "-o", "IdentityAgent=none", "-o", &format!("UserKnownHostsFile={kh}"),
            "-o", "StrictHostKeyChecking=yes", "-o", "BatchMode=yes", "-p", &port, &format!("{user}@127.0.0.1"), cmd]
            .iter().map(|s| s.to_string()).collect();
        sp
    }

    fn wait_for(s: &Session, sink: &Timed, needle: &str, secs: u64) {
        let deadline = std::time::Instant::now() + Duration::from_secs(secs);
        let mut answered = false;
        loop {
            let text = String::from_utf8_lossy(&sink.0.lock().1).to_string();
            if !answered && text.contains("[6n") {
                let _ = s.write(b"\x1b[1;1R");
                answered = true;
            }
            if text.contains(needle) {
                return;
            }
            assert!(std::time::Instant::now() < deadline, "no {needle:?} in {:?}", text.char_indices().rev().nth(299).map_or(&text[..], |(i, _)| &text[i..]));
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn report(name: &str, sink: &Timed, from: usize) {
        let g = sink.0.lock();
        let d = &g.0[from..];
        let bytes: usize = d.iter().map(|x| x.1).sum();
        let secs = (d.last().unwrap().0 - d[0].0).as_secs_f64().max(1e-3);
        let mut sizes: Vec<usize> = d.iter().map(|x| x.1).collect();
        sizes.sort_unstable();
        let small = sizes.iter().filter(|&&n| n < 1024).count();
        let mut gaps: Vec<f64> = d.windows(2).map(|w| (w[1].0 - w[0].0).as_secs_f64() * 1000.0).collect();
        gaps.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let g = |p: f64| gaps.get(((gaps.len() as f64 * p) as usize).min(gaps.len().saturating_sub(1))).copied().unwrap_or(0.0);
        eprintln!(
            "PERF {name}: {} deliveries, {bytes} bytes in {secs:.2} s = {:.0} deliveries/s, median {} B, {small} under 1 KiB (eval path); gap between deliveries p10 {:.1} / p50 {:.1} / p90 {:.1} ms",
            d.len(), d.len() as f64 / secs, sizes[sizes.len() / 2], g(0.1), g(0.5), g(0.9)
        );
    }

    #[test]
    #[ignore = "needs a real sshd: ORCHESTRA_E2E_PERF"]
    fn perf_output_delivery_over_ssh() {
        for (name, cmd, done) in [
            ("flood (seq 1 300000)", "seq 1 300000; echo FLOOD-DONE", "FLOOD-DONE"),
            ("tui (600 redraws, 5 ms apart)", "python3 tui.py 600 0.005", "TUI-DONE"),
        ] {
            let s = spawn_with(perf_ssh(cmd), None, Box::new(|_, _| {}), Arc::new(|_| None)).unwrap();
            let sink = Arc::new(Timed(Mutex::new((Vec::new(), Vec::new()))));
            s.attach(sink.clone());
            wait_for(&s, &sink, done, 60);
            report(name, &sink, 0);
            s.kill();
        }
        // Echo: one key at a time into a remote `cat`, from the write to the echoed byte arriving at the sink.
        let s = spawn_with(perf_ssh("echo READY; cat"), None, Box::new(|_, _| {}), Arc::new(|_| None)).unwrap();
        let sink = Arc::new(Timed(Mutex::new((Vec::new(), Vec::new()))));
        s.attach(sink.clone());
        wait_for(&s, &sink, "READY", 30);
        std::thread::sleep(Duration::from_millis(500));
        let mut lat = Vec::new();
        for i in 0..60u8 {
            let key = b'a' + (i % 26);
            let before = sink.0.lock().1.len();
            let t0 = std::time::Instant::now();
            s.write(&[key]).unwrap();
            loop {
                if sink.0.lock().1[before..].contains(&key) {
                    break;
                }
                assert!(t0.elapsed() < Duration::from_secs(5), "no echo");
                std::thread::yield_now();
            }
            lat.push(t0.elapsed().as_secs_f64() * 1000.0);
            std::thread::sleep(Duration::from_millis(30));
        }
        lat.sort_by(|a, b| a.partial_cmp(b).unwrap());
        eprintln!("PERF echo: p50 {:.2} ms, p95 {:.2} ms, max {:.2} ms", lat[lat.len() / 2], lat[lat.len() * 95 / 100], lat[lat.len() - 1]);
        s.kill();
    }
}
