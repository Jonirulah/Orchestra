//! In-app answers for the login prompts of background `ssh` calls the user started (Files drawer, transfers, the text
//! editor, files dropped on a pane, a pasted image, the Claude status action). See docs/SECURITY.md, "The SSH helper".
//!
//! How it fits together:
//! - The call site asks for a `Ticket` (one per `ssh` process). The ticket gives that child its environment: the usual
//!   askpass variables plus `ORCHESTRA_ASKPASS_CHANNEL` (a `127.0.0.1` port) and `ORCHESTRA_ASKPASS_TICKET` (32 random
//!   bytes). Nothing else gets them: never the main process environment, never a terminal pane (`pty.rs` removes them).
//! - ssh runs this exe as SSH_ASKPASS for each prompt. With a ticket the helper is a dumb pipe: it sends the prompt to the
//!   broker over the loopback channel and does what the broker says: read the vault itself (as before; the saved secret
//!   never crosses the channel), print the answer the user typed, or exit.
//! - The broker decides. Only the three prompt shapes ssh itself builds are allowed (`user@host's password: `,
//!   `Enter passphrase for key '…': ` and keyboard-interactive `(user@host) <server text>`); anything else (a host-key
//!   question, an unknown shape) kills that ssh. A prompt the vault can answer is answered from the vault once per ticket;
//!   the rest is shown to the user in a dialog (`ssh-prompt` event), one at a time per server.
//! - Cancel, timeout or the app going away KILL the ssh first and only then release the helper. Measured against OpenSSH
//!   for Windows 9.5: an askpass that exits without an answer makes ssh send an EMPTY password as a real attempt (and try
//!   again, up to NumberOfPasswordPrompts), which feeds fail2ban and lockouts; killing ssh while the helper waits sends
//!   nothing.
//! - Hosts reached through a jump host (Orchestra's or one from `~/.ssh/config`) get no ticket: the jump's own `ssh` is a
//!   separate process that inherits the environment and survives the kill (measured), so cancel could not stop it.

use parking_lot::{Condvar, Mutex};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::remote_metrics::Dest;

pub const ENV_CHANNEL: &str = "ORCHESTRA_ASKPASS_CHANNEL";
pub const ENV_TICKET: &str = "ORCHESTRA_ASKPASS_TICKET";
/// How long a dialog waits for the user. sshd's LoginGraceTime (often 60–120 s) runs from the TCP accept.
pub const PROMPT_WAIT: Duration = Duration::from_secs(90);
/// After a Cancel (or a timeout), further prompts for that server are refused without a dialog for this long, unless the
/// user retries from the drawer first: queued transfers must not each ask again.
pub const DECLINED_FOR: Duration = Duration::from_secs(60);
/// ssh reads at most 1023 bytes of an askpass answer (bytes, not characters).
pub const MAX_ANSWER: usize = 1000;
const MAX_REQUEST: usize = 8 * 1024;
const MAX_CONNS: usize = 8;
/// Shown text of a prompt (the end is kept: it is where the question is).
const MAX_SHOWN: usize = 300;

// ---------- prompt shapes (pure) ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PromptKind {
    /// A password (ssh's own `user@host's password:` or a keyboard-interactive prompt that asks for one).
    Password,
    /// The passphrase of a local key file (ssh's own prompt; never server text).
    Passphrase,
    /// A one-time code (2FA, OTP, token, PIN…). Never saved.
    Code,
    /// Any other keyboard-interactive question of the server.
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub kind: PromptKind,
    /// Keyboard-interactive: the text after `(user@host) ` comes from the server.
    pub server_text: bool,
    /// `user@host` that ssh named in the prompt (absent for a key passphrase).
    pub who: Option<(String, String)>,
    /// What the dialog shows (sanitized, capped).
    pub text: String,
    /// Exactly a password question (`…'s password:` or a server `Password:`): the only kind that may be saved.
    pub plain_password: bool,
}

fn user_host(s: &str) -> Option<(String, String)> {
    let (u, h) = s.rsplit_once('@')?;
    let ok = |x: &str| !x.is_empty() && x.len() <= 255 && !x.chars().any(|c| c.is_whitespace() || c.is_control());
    (ok(u) && ok(h)).then(|| (u.to_string(), h.to_string()))
}

/// Whole words that make a question a one-time code (matched word by word, so "typing" or "alpine" is not a PIN).
const CODE_WORDS: &[&str] = &["code", "otp", "token", "verification", "2fa", "duo", "authenticator", "pin", "passcode", "totp", "mfa"];
const CODE_PHRASES: &[&str] = &["one-time", "one time", "two-factor", "two factor"];

/// Is this server text asking for a one-time code? Names like `user@host` are left out first (a host called `pin-01`).
pub fn asks_code(said: &str) -> bool {
    let low = said.to_lowercase();
    let kept: Vec<&str> = low.split_whitespace().filter(|w| !w.contains('@')).collect();
    let text = kept.join(" ");
    CODE_PHRASES.iter().any(|p| text.contains(p))
        || text.split(|c: char| !c.is_alphanumeric()).any(|w| CODE_WORDS.contains(&w))
}

/// Which of ssh's own prompt shapes this is, or `None` (refused: the ssh is killed). Host-key questions never match.
pub fn parse_prompt(p: &str) -> Option<Shape> {
    if p.len() > 4096 {
        return None;
    }
    // ssh's password prompt: `user@host's password: ` (the expired-password flow says `old`/`new` and does not match).
    if !p.starts_with('(') {
        if let Some(rest) = p.strip_suffix("'s password: ") {
            let who = user_host(rest)?;
            return Some(Shape { kind: PromptKind::Password, server_text: false, text: sanitize(p), who: Some(who), plain_password: true });
        }
        if p.starts_with("Enter passphrase for key '") && p.ends_with("': ") {
            return Some(Shape { kind: PromptKind::Passphrase, server_text: false, text: sanitize(p), who: None, plain_password: false });
        }
        return None;
    }
    // Keyboard-interactive (OpenSSH 8.5+): `(user@host) ` + what the server sent.
    let close = p.find(") ")?;
    let who = user_host(&p[1..close])?;
    let said = &p[close + 2..];
    let low = said.to_lowercase();
    let kind = if asks_code(said) {
        PromptKind::Code
    } else if low.contains("password") {
        PromptKind::Password
    } else {
        PromptKind::Other
    };
    let bare = low.trim().trim_end_matches(':').trim();
    let plain_password = kind == PromptKind::Password && bare == "password";
    Some(Shape { kind, server_text: true, text: sanitize(said), who: Some(who), plain_password })
}

/// Text that came from ssh or the server, for display: no control, bidi or invisible characters, single spaces, at most
/// `MAX_SHOWN` characters keeping the END (the question is at the end of a long banner).
pub fn sanitize(s: &str) -> String {
    let bad = |c: char| {
        c.is_control()
            || matches!(c as u32, 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2069 | 0xFEFF | 0x061C | 0x00AD)
    };
    let mut out = String::with_capacity(s.len().min(1024));
    let mut space = false;
    for c in s.chars() {
        let c = if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c };
        if bad(c) {
            continue;
        }
        if c == ' ' {
            if space {
                continue;
            }
            space = true;
        } else {
            space = false;
        }
        out.push(c);
    }
    let t = out.trim();
    let n = t.chars().count();
    if n <= MAX_SHOWN {
        return t.to_string();
    }
    let tail: String = t.chars().skip(n - (MAX_SHOWN - 1)).collect();
    format!("…{tail}")
}

/// An answer the user typed: what ssh can take (one line, no control characters, at most `MAX_ANSWER` UTF-8 bytes: ssh
/// reads 1023 bytes and would cut a longer one silently).
pub fn valid_answer(a: &str) -> bool {
    a.len() <= MAX_ANSWER && !a.chars().any(|c| c.is_control())
}

/// Does the vault entry `key` fit this prompt? Only the target's own prompts: a password entry for a password question,
/// a passphrase entry for ssh's own key-passphrase prompt (never for server text that imitates it).
pub fn vault_fits(key: &str, s: &Shape) -> bool {
    if crate::remote_launch::names_token_entry(key) {
        return false;
    }
    match s.kind {
        PromptKind::Password => key.ends_with(":password"),
        PromptKind::Passphrase => !s.server_text && key.ends_with(":passphrase"),
        _ => false,
    }
}

/// `OpenSSH_for_Windows_9.5p2, LibreSSL …` / `OpenSSH_8.1p1 …` → (major, minor).
pub fn parse_version(v: &str) -> Option<(u32, u32)> {
    let i = v.find("OpenSSH_")? + "OpenSSH_".len();
    let rest = &v[i..];
    let rest = rest.strip_prefix("for_Windows_").unwrap_or(rest);
    let mut it = rest.split(|c: char| !c.is_ascii_digit());
    let major = it.next()?.parse().ok()?;
    let minor = it.next()?.parse().ok()?;
    Some((major, minor))
}

/// The `(user@host)` prefix of keyboard-interactive prompts arrived in OpenSSH 8.5 and SSH_ASKPASS_REQUIRE in 8.4.
pub fn version_ok(v: (u32, u32)) -> bool {
    v >= (8, 5)
}

/// What `ssh -G` says about a destination: the user and host name ssh will use and whether it goes through a proxy.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Resolved {
    pub user: String,
    pub host: String,
    pub proxied: bool,
}

pub fn parse_g(out: &str) -> Resolved {
    let mut r = Resolved::default();
    for line in out.lines() {
        let mut it = line.trim().splitn(2, ' ');
        let (k, v) = (it.next().unwrap_or("").to_ascii_lowercase(), it.next().unwrap_or("").trim());
        match k.as_str() {
            "user" => r.user = v.to_string(),
            "hostname" => r.host = v.to_string(),
            "proxyjump" | "proxycommand" if !v.is_empty() && !v.eq_ignore_ascii_case("none") => r.proxied = true,
            _ => {}
        }
    }
    r
}

// ---------- environment / outside world ----------

/// Where the dialogs go. The app uses Tauri events; tests answer programmatically.
pub trait Sink: Send + Sync {
    /// Shows a prompt. `false` = it could not be shown (treated as Cancel).
    fn prompt(&self, ev: &PromptEvent) -> bool;
    /// A shown prompt is gone without an answer: `timeout`, `closed` (ssh ended) or `cancelled` (another one was).
    fn end(&self, id: &str, reason: &str);
    /// A call whose login was typed by the user ended: `ok` = it logged in (the frontend may now save the password).
    fn login_end(&self, login_id: &str, ok: bool);
}

/// What the broker needs from the system. `SystemEnv` is the real one.
pub trait Env: Send + Sync {
    /// Is the `ssh` that will run new enough (8.5+)?
    fn ssh_ok(&self) -> bool;
    /// `ssh -G` for this destination (None = unknown: no ticket).
    fn resolve(&self, d: &Dest) -> Option<Resolved>;
    /// Does the vault hold this entry? (Read in this process; the secret itself never crosses the channel.)
    fn vault_has(&self, key: &str) -> bool;
    /// The askpass exe.
    fn exe(&self) -> String;
}

pub struct SystemEnv;

fn quiet(c: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

impl Env for SystemEnv {
    fn ssh_ok(&self) -> bool {
        static OK: OnceLock<bool> = OnceLock::new();
        *OK.get_or_init(|| {
            let Ok(o) = quiet(std::process::Command::new("ssh").arg("-V")).output() else { return false };
            let v = format!("{}{}", String::from_utf8_lossy(&o.stderr), String::from_utf8_lossy(&o.stdout));
            parse_version(&v).is_some_and(version_ok)
        })
    }
    fn resolve(&self, d: &Dest) -> Option<Resolved> {
        // Cached a minute per target: one `ssh -G` per transfer would also re-run a `Match exec` of ~/.ssh/config each time.
        static CACHE: OnceLock<Mutex<HashMap<String, (Instant, Option<Resolved>)>>> = OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);
        let key = format!("{}|{}", d.key(), d.identity.as_deref().unwrap_or(""));
        if let Some((at, r)) = cache.lock().get(&key) {
            if at.elapsed() < Duration::from_secs(60) {
                return r.clone();
            }
        }
        let r = Self::resolve_now(d);
        cache.lock().insert(key, (Instant::now(), r.clone()));
        r
    }
    fn vault_has(&self, key: &str) -> bool {
        crate::vault::exists(key)
    }
    fn exe(&self) -> String {
        std::env::current_exe().unwrap_or_default().to_string_lossy().into_owned()
    }
}

impl SystemEnv {
    fn resolve_now(d: &Dest) -> Option<Resolved> {
        let mut c = std::process::Command::new("ssh");
        c.arg("-G").arg("-p").arg(d.port.to_string());
        if let Some(u) = &d.user {
            c.arg("-l").arg(u);
        }
        c.arg("--").arg(&d.host);
        let o = quiet(&mut c).output().ok()?;
        if !o.status.success() {
            return None;
        }
        let r = parse_g(&String::from_utf8_lossy(&o.stdout));
        (!r.user.is_empty() && !r.host.is_empty()).then_some(r)
    }
}

/// Sent to the UI (`ssh-prompt`). Everything in it is public: no secret, no vault value.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptEvent {
    pub id: String,
    /// The call (one ssh). `ssh-login-end` carries it.
    pub login_id: String,
    /// `user@host:port` from the call's own (validated) destination, not from the prompt.
    pub target: String,
    pub host_id: Option<String>,
    pub kind: PromptKind,
    /// The text came from the server (keyboard-interactive).
    pub server_text: bool,
    pub text: String,
    /// The same question again on this call (a wrong answer before).
    pub retry: bool,
    /// The saved secret was tried on this call and rejected.
    pub vault_rejected: bool,
    /// The structure allows saving this answer as the host's password (a plain password question of the target itself).
    pub can_save: bool,
    pub expires_in_secs: u64,
}

// ---------- broker ----------

enum Reply {
    Text(zeroize::Zeroizing<String>),
    Cancel,
    Closed,
}

struct TicketState {
    secret: String,
    login_id: String,
    dest_key: String,
    label: String,
    host_id: Option<String>,
    vault_key: Option<String>,
    resolved: Resolved,
    kill: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    prompting: AtomicUsize,
    cancelled: AtomicBool,
    done: AtomicBool,
    ok: AtomicBool,
    ui: AtomicBool,
    vault_used: Mutex<HashSet<PromptKind>>,
    /// Prompt texts the vault answered on this call: the same text again means the saved secret was rejected.
    vault_texts: Mutex<Vec<String>>,
    seen: Mutex<Vec<String>>,
    /// Why the call was stopped (the first reason wins): `cancelled`, `timeout`, `refused`, `declined`, `unshown`, `closed`.
    reason: Mutex<Option<&'static str>>,
}

impl TicketState {
    /// Kills the ssh (first) and remembers it, so later prompts of this call are refused.
    fn cancel(&self, why: &'static str) {
        self.reason.lock().get_or_insert(why);
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(k) = self.kill.lock().as_ref() {
            k();
        }
    }
}

struct Pending {
    ticket: Arc<TicketState>,
    tx: std::sync::mpsc::Sender<Reply>,
}

#[derive(Default)]
struct Inner {
    tickets: HashMap<String, Arc<TicketState>>,
    pending: HashMap<String, Pending>,
    /// A dialog is on screen: the next prompt waits.
    showing: bool,
    declined: HashMap<String, Instant>,
    /// Servers where a typed login worked in this run (transfers then share one connection, see sftp.rs).
    prompted: HashSet<String>,
    port: Option<u16>,
    /// Set by `shutdown`: no new tickets, the listener stops.
    closed: bool,
}

pub struct Broker {
    sink: Arc<dyn Sink>,
    env: Arc<dyn Env>,
    inner: Mutex<Inner>,
    cv: Condvar,
    conns: AtomicUsize,
    /// `PROMPT_WAIT` (shorter in tests).
    wait: Duration,
}

fn random_hex(n: usize) -> Option<String> {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).ok()?;
    Some(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn bind_loopback() -> std::io::Result<TcpListener> {
    use socket2::{Domain, Protocol, Socket, Type};
    let sock = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        #[link(name = "ws2_32")]
        extern "system" {
            fn setsockopt(s: usize, level: i32, optname: i32, optval: *const u8, optlen: i32) -> i32;
        }
        let on: i32 = 1;
        // SO_EXCLUSIVEADDRUSE (as mcp.rs): nobody else can bind the same port.
        unsafe {
            setsockopt(sock.as_raw_socket() as usize, 0xffff, !4i32, &on as *const i32 as *const u8, 4);
        }
    }
    sock.bind(&SocketAddr::from(([127, 0, 0, 1], 0)).into())?;
    sock.listen(16)?;
    Ok(sock.into())
}

#[derive(Deserialize)]
struct Request {
    t: String,
    p: String,
    #[serde(default)]
    m: String,
}

impl Broker {
    pub fn new(sink: Arc<dyn Sink>, env: Arc<dyn Env>) -> Arc<Self> {
        Self::with_wait(sink, env, PROMPT_WAIT)
    }

    pub fn with_wait(sink: Arc<dyn Sink>, env: Arc<dyn Env>, wait: Duration) -> Arc<Self> {
        Arc::new(Broker { sink, env, inner: Mutex::new(Inner::default()), cv: Condvar::new(), conns: AtomicUsize::new(0), wait })
    }

    /// Starts the loopback listener the first time (one per app run, only once an interactive call needs it).
    fn port(self: &Arc<Self>) -> Option<u16> {
        let mut g = self.inner.lock();
        if g.closed {
            return None;
        }
        if let Some(p) = g.port {
            return Some(p);
        }
        let l = bind_loopback().ok()?;
        let port = l.local_addr().ok()?.port();
        let me = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("ssh-prompt".into())
            .spawn(move || {
                for s in l.incoming() {
                    let Some(b) = me.upgrade() else { return };
                    if b.inner.lock().closed {
                        return;
                    }
                    let Ok(s) = s else { continue };
                    // Only connections that have not sent a valid ticket yet count (a dialog can hold its own for minutes).
                    // Over the cap: dropped unanswered; the helper then waits instead of answering (see `stall`).
                    if b.conns.fetch_add(1, Ordering::SeqCst) >= MAX_CONNS {
                        b.conns.fetch_sub(1, Ordering::SeqCst);
                        continue;
                    }
                    std::thread::spawn(move || b.serve(s));
                }
            })
            .ok()?;
        g.port = Some(port);
        Some(port)
    }

    /// A ticket for one interactive ssh call, or `None` (the call then runs as before: BatchMode unless a vault secret).
    /// No ticket for: a jump host, a proxy in `~/.ssh/config`, an ssh older than 8.5, a broker that is shutting down.
    pub fn ticket(self: &Arc<Self>, d: &Dest) -> Option<Ticket> {
        if d.validate().is_err() || d.jump.is_some() || !self.env.ssh_ok() {
            return None;
        }
        let resolved = self.env.resolve(d)?;
        if resolved.proxied {
            return None;
        }
        let port = self.port()?;
        let st = Arc::new(TicketState {
            secret: random_hex(32)?,
            login_id: random_hex(8)?,
            dest_key: d.key(),
            label: format!("{}{}:{}", d.user.as_deref().map(|u| format!("{u}@")).unwrap_or_default(), d.host, d.port),
            host_id: d.host_id.clone(),
            vault_key: d.secret_key.clone(),
            resolved,
            kill: Mutex::new(None),
            prompting: AtomicUsize::new(0),
            cancelled: AtomicBool::new(false),
            done: AtomicBool::new(false),
            ok: AtomicBool::new(false),
            ui: AtomicBool::new(false),
            vault_used: Mutex::new(HashSet::new()),
            vault_texts: Mutex::new(Vec::new()),
            seen: Mutex::new(Vec::new()),
            reason: Mutex::new(None),
        });
        self.inner.lock().tickets.insert(st.secret.clone(), st.clone());
        Some(Ticket { st, broker: self.clone(), port })
    }

    /// Did a typed login work for this server in this run?
    pub fn prompted(&self, dest_key: &str) -> bool {
        self.inner.lock().prompted.contains(dest_key)
    }

    /// The user retries from the drawer: prompts for this server may show again.
    pub fn retry(&self, dest_key: &str) {
        self.inner.lock().declined.remove(dest_key);
    }

    /// The UI's answer. `Ok(false)` = no longer pending; `Err` = an answer ssh can't take (the prompt stays).
    pub fn answer(&self, id: &str, answer: Option<String>) -> Result<bool, String> {
        if let Some(a) = &answer {
            if !valid_answer(a) {
                return Err("The answer must be one line of at most 1000 bytes".into());
            }
        }
        let p = self.inner.lock().pending.remove(id);
        let Some(p) = p else { return Ok(false) };
        let r = match answer {
            Some(a) => Reply::Text(zeroize::Zeroizing::new(a)),
            None => Reply::Cancel,
        };
        Ok(p.tx.send(r).is_ok())
    }

    /// App exit: every waiting helper is released after its ssh is killed, and no new ticket is given.
    pub fn shutdown(&self) {
        let mut g = self.inner.lock();
        g.closed = true;
        for t in g.tickets.values() {
            t.cancel("closed");
        }
        for (_, p) in g.pending.drain() {
            let _ = p.tx.send(Reply::Closed);
        }
        drop(g);
        self.cv.notify_all();
    }

    fn find(&self, secret: &str) -> Option<Arc<TicketState>> {
        let g = self.inner.lock();
        // Constant-time comparison against every live ticket (a handful at most).
        let mut hit = None;
        for (k, t) in &g.tickets {
            if crate::mcp::ct_eq(k.as_bytes(), secret.as_bytes()) {
                hit = Some(t.clone());
            }
        }
        hit
    }

    fn serve(&self, s: TcpStream) {
        let req = Self::read_request(&s);
        // Counted while unauthenticated only: from here on it holds no slot.
        self.conns.fetch_sub(1, Ordering::SeqCst);
        let Some(req) = req else { return };
        let reply = match self.find(&req.t) {
            Some(t) => self.decide(&t, &req.p, &req.m),
            None => zeroize::Zeroizing::new(NO_REPLY.to_string()),
        };
        let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
        let mut w = &s;
        let _ = w.write_all(reply.as_bytes()).and_then(|_| w.write_all(b"\n")).and_then(|_| w.flush());
    }

    /// One JSON line of at most `MAX_REQUEST` bytes, all of it within 2 s (not 2 s per read: a trickle can't hold a slot).
    fn read_request(s: &TcpStream) -> Option<Request> {
        let end = Instant::now() + Duration::from_secs(2);
        let mut line: Vec<u8> = Vec::new();
        let mut buf = [0u8; 1024];
        loop {
            let left = end.checked_duration_since(Instant::now()).filter(|d| !d.is_zero())?;
            s.set_read_timeout(Some(left)).ok()?;
            let n = (&*s).read(&mut buf).ok()?;
            if n == 0 {
                return None;
            }
            line.extend_from_slice(&buf[..n]);
            if let Some(i) = line.iter().position(|b| *b == b'\n') {
                return serde_json::from_slice::<Request>(&line[..i]).ok();
            }
            if line.len() > MAX_REQUEST {
                return None;
            }
        }
    }

    /// The broker's decision for one prompt of one call, as the JSON line the helper reads.
    fn decide(&self, t: &Arc<TicketState>, prompt: &str, mode: &str) -> zeroize::Zeroizing<String> {
        t.prompting.fetch_add(1, Ordering::SeqCst);
        let out = self.decide_inner(t, prompt, mode);
        t.prompting.fetch_sub(1, Ordering::SeqCst);
        zeroize::Zeroizing::new(match out {
            Decision::Vault => r#"{"a":"vault"}"#.to_string(),
            Decision::Text(a) => {
                // Built by hand so the only copies of the answer are wiped buffers.
                let v = zeroize::Zeroizing::new(serde_json::to_string(a.as_str()).unwrap_or_default());
                let mut line = String::with_capacity(v.len() + 16);
                line.push_str(r#"{"a":"text","v":"#);
                line.push_str(&v);
                line.push('}');
                line
            }
            Decision::No => NO_REPLY.to_string(),
        })
    }

    fn decide_inner(&self, t: &Arc<TicketState>, prompt: &str, mode: &str) -> Decision {
        // FIDO "touch your key" notice: nothing to answer, nothing to kill.
        if mode == "none" {
            return Decision::No;
        }
        if t.cancelled.load(Ordering::SeqCst) || t.done.load(Ordering::SeqCst) {
            t.cancel("closed");
            return Decision::No;
        }
        let Some(shape) = (mode != "confirm").then(|| parse_prompt(prompt)).flatten() else {
            // A question Orchestra does not answer (host key, anything unknown): stop this ssh before it gets "no answer".
            t.cancel("refused");
            return Decision::No;
        };
        // The saved secret first, once per call and kind. It was rejected only if ssh asks the very question it answered.
        let vault_rejected = t.vault_texts.lock().iter().any(|x| x == prompt);
        if let Some(k) = &t.vault_key {
            if vault_fits(k, &shape) && !t.vault_used.lock().contains(&shape.kind) && self.env.vault_has(k) {
                t.vault_used.lock().insert(shape.kind);
                t.vault_texts.lock().push(prompt.to_string());
                return Decision::Vault;
            }
        }
        let retry = {
            let mut seen = t.seen.lock();
            let r = seen.iter().any(|x| x == prompt);
            seen.push(prompt.to_string());
            r
        };
        // One dialog on screen at a time (for every server: a prompt waiting behind another dialog must not run out of time
        // unseen; its 90 s start when it is shown). A Cancel refuses the rest for that server for a while.
        {
            let mut g = self.inner.lock();
            loop {
                if g.closed || t.cancelled.load(Ordering::SeqCst) || t.done.load(Ordering::SeqCst) {
                    drop(g);
                    t.cancel("closed");
                    return Decision::No;
                }
                if g.declined.get(&t.dest_key).is_some_and(|at| at.elapsed() < DECLINED_FOR) {
                    drop(g);
                    t.cancel("declined");
                    return Decision::No;
                }
                if !g.showing {
                    break;
                }
                self.cv.wait_for(&mut g, Duration::from_millis(500));
            }
            g.showing = true;
        }
        let out = self.ask_user(t, &shape, retry, vault_rejected);
        self.inner.lock().showing = false;
        self.cv.notify_all();
        out
    }

    fn ask_user(&self, t: &Arc<TicketState>, shape: &Shape, retry: bool, vault_rejected: bool) -> Decision {
        let Some(id) = random_hex(8) else {
            t.cancel("unshown");
            return Decision::No;
        };
        let target_hop = shape.who.as_ref().is_some_and(|(u, h)| *u == t.resolved.user && h.eq_ignore_ascii_case(&t.resolved.host));
        let ev = PromptEvent {
            id: id.clone(),
            login_id: t.login_id.clone(),
            target: t.label.clone(),
            host_id: t.host_id.clone(),
            kind: shape.kind,
            server_text: shape.server_text,
            text: shape.text.clone(),
            retry,
            vault_rejected,
            can_save: shape.plain_password && target_hop && t.host_id.is_some(),
            expires_in_secs: self.wait.as_secs(),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.inner.lock().pending.insert(id.clone(), Pending { ticket: t.clone(), tx });
        // The call may have ended (or been cancelled) between the queue and here: its drop could not see this prompt.
        if t.done.load(Ordering::SeqCst) || t.cancelled.load(Ordering::SeqCst) {
            self.inner.lock().pending.remove(&id);
            t.cancel("closed");
            return Decision::No;
        }
        if !self.sink.prompt(&ev) {
            self.inner.lock().pending.remove(&id);
            t.cancel("unshown");
            return Decision::No;
        }
        let r = rx.recv_timeout(self.wait);
        self.inner.lock().pending.remove(&id);
        match r {
            Ok(Reply::Text(a)) => {
                t.ui.store(true, Ordering::SeqCst);
                Decision::Text(a)
            }
            Ok(Reply::Cancel) => {
                self.decline(t, "cancelled");
                Decision::No
            }
            Ok(Reply::Closed) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                self.sink.end(&id, "closed");
                t.cancel("closed");
                Decision::No
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                self.sink.end(&id, "timeout");
                self.decline(t, "timeout");
                Decision::No
            }
        }
    }

    /// Cancel or timeout: this ssh is killed, and further prompts for the same server are refused for `DECLINED_FOR`
    /// (prompts queued behind it see the mark and stop their own ssh).
    fn decline(&self, t: &Arc<TicketState>, why: &'static str) {
        t.cancel(why);
        self.inner.lock().declined.insert(t.dest_key.clone(), Instant::now());
        self.cv.notify_all();
    }
}

const NO_REPLY: &str = r#"{"a":"no"}"#;

enum Decision {
    Vault,
    Text(zeroize::Zeroizing<String>),
    No,
}

/// One interactive ssh call. Dropping it revokes the channel for that call.
pub struct Ticket {
    st: Arc<TicketState>,
    broker: Arc<Broker>,
    port: u16,
}

impl Ticket {
    /// The child's extra environment: askpass, the vault entry NAME (if any) and this call's channel. Never a secret.
    pub fn env(&self) -> Vec<(String, String)> {
        let mut v = vec![
            ("SSH_ASKPASS".to_string(), self.broker.env.exe()),
            ("SSH_ASKPASS_REQUIRE".to_string(), "force".to_string()),
            (crate::vault::ENV_MODE.to_string(), "1".to_string()),
            (ENV_CHANNEL.to_string(), format!("127.0.0.1:{}", self.port)),
            (ENV_TICKET.to_string(), self.st.secret.clone()),
        ];
        if let Some(k) = &self.st.vault_key {
            v.push((crate::vault::ENV_KEY.to_string(), k.clone()));
        }
        v
    }
    /// How to stop this call's ssh (cancel, timeout, refused prompt). Runs at once if the call was already stopped.
    pub fn on_kill(&self, f: impl Fn() + Send + Sync + 'static) {
        let mut k = self.st.kill.lock();
        if self.st.cancelled.load(Ordering::SeqCst) {
            f();
        }
        *k = Some(Box::new(f));
    }
    /// Why the call was stopped, if it was: `cancelled` / `declined` (the user), `timeout`, `refused` (a question Orchestra
    /// does not answer: host key, PIN, expired password…), `unshown`, `closed`.
    pub fn stop_reason(&self) -> Option<&'static str> {
        if self.cancelled() {
            Some(self.st.reason.lock().unwrap_or("cancelled"))
        } else {
            None
        }
    }
    /// A prompt of this call is waiting (on the user or in the queue): watchdogs don't count this time.
    pub fn prompting(&self) -> bool {
        self.st.prompting.load(Ordering::SeqCst) > 0
    }
    pub fn cancelled(&self) -> bool {
        self.st.cancelled.load(Ordering::SeqCst)
    }
    /// The call logged in.
    pub fn succeeded(&self) {
        self.st.ok.store(true, Ordering::SeqCst);
    }
    pub fn dest_key(&self) -> &str {
        &self.st.dest_key
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        let st = &self.st;
        st.done.store(true, Ordering::SeqCst);
        let ok = st.ok.load(Ordering::SeqCst);
        let mut g = self.broker.inner.lock();
        g.tickets.remove(&st.secret);
        let ids: Vec<String> = g.pending.iter().filter(|(_, p)| Arc::ptr_eq(&p.ticket, st)).map(|(k, _)| k.clone()).collect();
        for id in ids {
            if let Some(p) = g.pending.remove(&id) {
                let _ = p.tx.send(Reply::Closed);
            }
        }
        if ok && st.ui.load(Ordering::SeqCst) {
            g.prompted.insert(st.dest_key.clone());
        } else if ok {
            // Logged in without typing (the password was saved meanwhile): transfers can go back to parallel connections.
            g.prompted.remove(&st.dest_key);
        }
        drop(g);
        self.broker.cv.notify_all();
        if st.ui.load(Ordering::SeqCst) {
            self.broker.sink.login_end(&st.login_id, ok);
        }
    }
}

// ---------- the app's broker ----------

static GLOBAL: OnceLock<Arc<Broker>> = OnceLock::new();

/// The app's broker (`None` before `init` and in unit tests: calls then run as before, without a channel).
pub fn global() -> Option<&'static Arc<Broker>> {
    GLOBAL.get()
}

/// A ticket for a user-started background call (see the module docs), or `None`.
pub fn ticket_for(d: &Dest) -> Option<Ticket> {
    global()?.ticket(d)
}

/// Did a typed login work for this server in this run (`sftp.rs` then keeps one transfer connection)?
pub fn prompted(dest_key: &str) -> bool {
    global().is_some_and(|b| b.prompted(dest_key))
}

struct TauriSink(tauri::AppHandle);

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct EndEvent<'a> {
    id: &'a str,
    reason: &'a str,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct LoginEndEvent<'a> {
    login_id: &'a str,
    ok: bool,
}

impl Sink for TauriSink {
    fn prompt(&self, ev: &PromptEvent) -> bool {
        use tauri::{Emitter, Manager};
        if self.0.emit("ssh-prompt", ev).is_err() {
            return false;
        }
        if let Some(w) = self.0.get_webview_window("main") {
            // Noticeable in the taskbar if the window is behind; focus is not stolen (the user could be typing elsewhere).
            let _ = w.request_user_attention(Some(tauri::UserAttentionType::Critical));
        }
        true
    }
    fn end(&self, id: &str, reason: &str) {
        use tauri::Emitter;
        let _ = self.0.emit("ssh-prompt-end", EndEvent { id, reason });
    }
    fn login_end(&self, login_id: &str, ok: bool) {
        use tauri::Emitter;
        let _ = self.0.emit("ssh-login-end", LoginEndEvent { login_id, ok });
    }
}

pub fn init(app: &tauri::AppHandle) {
    let _ = GLOBAL.set(Broker::new(Arc::new(TauriSink(app.clone())), Arc::new(SystemEnv)));
}

pub fn shutdown() {
    if let Some(b) = global() {
        b.shutdown();
    }
}

/// The UI answers an `ssh-prompt` (`null` = Cancel). `false` if it was no longer pending.
#[tauri::command]
pub fn ssh_prompt_answer(id: String, answer: Option<String>) -> Result<bool, String> {
    match global() {
        Some(b) => b.answer(&id, answer),
        None => Ok(false),
    }
}

/// The user retries a server from the Files drawer: a recent Cancel no longer refuses its prompts.
#[tauri::command]
pub fn ssh_login_retry(dest: Dest) {
    if let Some(b) = global() {
        b.retry(&dest.key());
    }
}

// ---------- helper side (this exe as SSH_ASKPASS) ----------

/// What the broker told the helper.
#[derive(Debug, PartialEq)]
pub enum HelperReply {
    /// Answer from the vault (the helper reads it itself, as without a channel).
    Vault,
    Text(zeroize::Zeroizing<String>),
    /// The broker decided not to answer and has ALREADY stopped this ssh.
    No,
    /// No decision came back (Orchestra gone, the channel full, a garbled reply): ssh is still running.
    Lost,
}

/// The channel address, only if it is a `127.0.0.1` port (an environment row can't point the helper elsewhere).
pub fn channel_addr(v: &str) -> Option<SocketAddr> {
    let a: SocketAddr = v.parse().ok()?;
    (a.ip() == std::net::IpAddr::from([127, 0, 0, 1]) && a.port() != 0).then_some(a)
}

/// Largest reply line the helper reads (an answer of 1000 bytes is at most ~6000 once JSON-escaped).
const MAX_REPLY: u64 = 16 * 1024;

/// Asks the broker about one prompt.
pub fn ask_broker(channel: &str, ticket: &str, prompt: &str, mode: &str) -> HelperReply {
    let Some(addr) = channel_addr(channel) else { return HelperReply::Lost };
    if ticket.len() != 64 || !ticket.bytes().all(|b| b.is_ascii_hexdigit()) {
        return HelperReply::Lost;
    }
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_secs(3)) else { return HelperReply::Lost };
    let req = serde_json::json!({ "t": ticket, "p": prompt, "m": mode }).to_string();
    if s.write_all(req.as_bytes()).and_then(|_| s.write_all(b"\n")).and_then(|_| s.flush()).is_err() {
        return HelperReply::Lost;
    }
    // No read timeout: the broker always answers or closes (the dialog has its own timeout; ssh is killed first).
    let mut line = zeroize::Zeroizing::new(Vec::new());
    if BufReader::new((&s).take(MAX_REPLY)).read_until(b'\n', &mut line).is_err() || !line.ends_with(b"\n") {
        return HelperReply::Lost;
    }
    #[derive(Deserialize)]
    struct R {
        a: String,
        #[serde(default)]
        v: Option<zeroize::Zeroizing<String>>,
    }
    let Ok(r) = serde_json::from_slice::<R>(&line) else { return HelperReply::Lost };
    match (r.a.as_str(), r.v) {
        ("vault", _) => HelperReply::Vault,
        ("text", Some(v)) if valid_answer(&v) => HelperReply::Text(v),
        ("no", _) => HelperReply::No,
        _ => HelperReply::Lost,
    }
}

/// The helper has no decision: it must NOT exit now (ssh would send an empty password as a real attempt). It waits, so the
/// call's own watchdog or timeout kills ssh first, and exits on its own after a while (an orphan helper does nothing).
pub fn stall() -> i32 {
    std::thread::sleep(Duration::from_secs(150));
    1
}

#[cfg(test)]
#[path = "sshprompt_tests.rs"]
mod tests;
