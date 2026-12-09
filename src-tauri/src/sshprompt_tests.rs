use super::*;
use std::sync::mpsc;

// ---------- prompt shapes ----------

#[test]
fn only_ssh_own_prompt_shapes_are_accepted() {
    // ssh's password prompt.
    let s = parse_prompt("ana@srv.example.com's password: ").unwrap();
    assert_eq!((s.kind, s.server_text, s.plain_password), (PromptKind::Password, false, true));
    assert_eq!(s.who, Some(("ana".into(), "srv.example.com".into())));
    // A local key passphrase.
    let s = parse_prompt("Enter passphrase for key 'C:\\Users\\me\\.ssh\\id_ed25519': ").unwrap();
    assert_eq!((s.kind, s.server_text, s.who.clone()), (PromptKind::Passphrase, false, None));
    // Keyboard-interactive (measured on OpenSSH for Windows 9.5 against PAM): the server's text after `(user@host) `.
    let s = parse_prompt("(pwuser@127.0.0.1) Password: ").unwrap();
    assert_eq!((s.kind, s.server_text, s.plain_password), (PromptKind::Password, true, true));
    assert_eq!(s.text, "Password:");
    let s = parse_prompt("(otpuser@127.0.0.1) Verification code: ").unwrap();
    assert_eq!((s.kind, s.plain_password), (PromptKind::Code, false));
    // Password AND code words: a code (never saved).
    assert_eq!(parse_prompt("(u@h) Password or OTP token: ").unwrap().kind, PromptKind::Code);
    assert_eq!(parse_prompt("(u@h) Duo two-factor login. Passcode or option (1-3): ").unwrap().kind, PromptKind::Code);
    assert_eq!(parse_prompt("(u@h) Favourite colour? ").unwrap().kind, PromptKind::Other);
    // Server text that imitates ssh's passphrase prompt is server text: never a passphrase.
    let s = parse_prompt("(u@h) Enter passphrase for key 'C:\\Users\\me\\.ssh\\id_ed25519': ").unwrap();
    assert!(s.server_text);
    assert_ne!(s.kind, PromptKind::Passphrase);
    // "Current password" is a password question but not a plain one: no Save.
    let s = parse_prompt("(u@h) Current password: ").unwrap();
    assert_eq!((s.kind, s.plain_password), (PromptKind::Password, false));
}

#[test]
fn host_key_questions_and_unknown_shapes_are_refused() {
    for p in [
        "Are you sure you want to continue connecting (yes/no/[fingerprint])? ",
        "Please type 'yes', 'no' or the fingerprint: ",
        "Please type 'yes' or 'no': ",
        "Warning: the ED25519 host key for 'h' differs from the key for the IP address '1.2.3.4'\nAre you sure you want to continue connecting (yes/no)? ",
        "Password: ",
        "Enter ana@h's old password: ",
        "Enter ana@h's new password: ",
        "Retype ana@h's new password: ",
        "Enter PIN for ECDSA-SK key C:\\k: ",
        "",
        "(no-at-sign) Password: ",
        "(a b@h) Password: ",
        "@h's password: ",
        "ana@'s password: ",
    ] {
        assert!(parse_prompt(p).is_none(), "{p:?}");
    }
    assert!(parse_prompt(&format!("(u@h) {}", "x".repeat(5000))).is_none(), "oversized");
}

#[test]
fn shown_text_is_plain_and_keeps_the_end() {
    assert_eq!(sanitize("a\u{202E}b\u{200B}c\x1b[31m\td\r\ne"), "abc[31m d e");
    let long = format!("{}QUESTION?", "banner ".repeat(100));
    let s = sanitize(&long);
    assert!(s.starts_with('…') && s.ends_with("QUESTION?"), "{s}");
    assert_eq!(s.chars().count(), 300);
}

#[test]
fn answers_ssh_can_take() {
    assert!(valid_answer("pw with spaces & ñ \"q\""));
    assert!(valid_answer(""));
    assert!(!valid_answer("a\nb"));
    assert!(!valid_answer("a\rb"));
    assert!(!valid_answer("a\0b"));
    assert!(valid_answer(&"x".repeat(MAX_ANSWER)));
    assert!(!valid_answer(&"x".repeat(MAX_ANSWER + 1)));
    // Bytes, not characters: ssh would cut a long non-ASCII answer silently.
    assert!(!valid_answer(&"ñ".repeat(MAX_ANSWER / 2 + 1)));
    assert!(!valid_answer("tab\there"), "no control characters");
}

#[test]
fn the_vault_only_fits_the_matching_prompt() {
    let pw = parse_prompt("(u@h) Password: ").unwrap();
    let own_pw = parse_prompt("u@h's password: ").unwrap();
    let pp = parse_prompt("Enter passphrase for key 'C:\\k': ").unwrap();
    let fake_pp = parse_prompt("(u@h) Enter passphrase for key 'C:\\k': ").unwrap();
    let code = parse_prompt("(u@h) Verification code: ").unwrap();
    assert!(vault_fits("host:h1:password", &pw));
    assert!(vault_fits("host:h1:password", &own_pw));
    assert!(!vault_fits("host:h1:password", &pp));
    assert!(!vault_fits("host:h1:password", &code));
    assert!(vault_fits("host:h1:passphrase", &pp));
    assert!(!vault_fits("host:h1:passphrase", &fake_pp));
    assert!(!vault_fits("host:h1:passphrase", &pw));
    assert!(!vault_fits("claude-token:acc1", &pw), "an account token is never an ssh answer");
    // Defense in depth: even a passphrase-kind shape that came from server text never gets the passphrase entry.
    let forged = Shape { kind: PromptKind::Passphrase, server_text: true, who: None, text: String::new(), plain_password: false };
    assert!(!vault_fits("host:h1:passphrase", &forged));
}

#[test]
fn the_existing_vault_helper_refuses_passphrases_to_server_text() {
    use crate::vault::{is_server_prompt, prompt_matches};
    assert!(is_server_prompt("(u@h) Enter passphrase for key 'x': "));
    assert!(!is_server_prompt("Enter passphrase for key 'C:\\a (b)\\k': "));
    assert!(!is_server_prompt("(not a prefix) Password: "));
    assert!(!prompt_matches("(u@h) Enter passphrase for key 'x': ", "host:h1:passphrase"));
    assert!(prompt_matches("Enter passphrase for key 'C:\\k': ", "host:h1:passphrase"));
    // A password for a keyboard-interactive Password prompt keeps working (PAM servers ask that way).
    assert!(prompt_matches("(u@h) Password: ", "host:h1:password"));
}

#[test]
fn the_askpass_mode_never_falls_through_to_the_app() {
    // With the marker variable, any argument count is the askpass (a prompt split in two by quoting must not start the app).
    let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert!(crate::vault::is_askpass_args(&a(&["orchestra.exe", "(u@h) Say \"hi\""]), true));
    assert!(crate::vault::is_askpass_args(&a(&["orchestra.exe", "(u@h) Say", "hi\""]), true));
    assert!(!crate::vault::is_askpass_args(&a(&["orchestra.exe"]), true));
    assert!(!crate::vault::is_askpass_args(&a(&["orchestra.exe", "x", "y"]), false));
    assert!(crate::vault::is_askpass_args(&a(&["orchestra.exe", "--askpass", "x"]), false));
}

#[test]
fn versions() {
    assert_eq!(parse_version("OpenSSH_for_Windows_9.5p2, LibreSSL 3.8.2"), Some((9, 5)));
    assert_eq!(parse_version("OpenSSH_8.1p1, OpenSSL 1.1.1"), Some((8, 1)));
    assert_eq!(parse_version("OpenSSH_10.2p1, OpenSSL 3.5.4 30 Sep 2025"), Some((10, 2)));
    assert_eq!(parse_version("garbage"), None);
    assert!(version_ok((8, 5)) && version_ok((9, 5)) && version_ok((10, 0)));
    assert!(!version_ok((8, 4)) && !version_ok((8, 1)) && !version_ok((7, 9)));
}

#[test]
fn ssh_g_output() {
    let r = parse_g("user ana\nhostname 10.0.0.5\nport 22\nproxycommand none\n");
    assert_eq!(r, Resolved { user: "ana".into(), host: "10.0.0.5".into(), proxied: false });
    assert!(parse_g("user a\nhostname h\nproxyjump bastion\n").proxied);
    assert!(parse_g("user a\nhostname h\nproxycommand nc %h %p\n").proxied);
}

#[test]
fn the_channel_is_only_loopback() {
    assert!(channel_addr("127.0.0.1:5000").is_some());
    for bad in ["10.0.0.1:5000", "0.0.0.0:5000", "localhost:5000", "127.0.0.1:0", "[::1]:5000", "evil.example.com:80", ""] {
        assert!(channel_addr(bad).is_none(), "{bad}");
    }
}

// ---------- broker ----------

#[derive(Default)]
struct FakeSink {
    shown: Mutex<Vec<PromptEvent>>,
    ended: Mutex<Vec<(String, String)>>,
    logins: Mutex<Vec<(String, bool)>>,
    refuse: AtomicBool,
}
impl Sink for FakeSink {
    fn prompt(&self, ev: &PromptEvent) -> bool {
        if self.refuse.load(Ordering::SeqCst) {
            return false;
        }
        self.shown.lock().push(ev.clone());
        true
    }
    fn end(&self, id: &str, reason: &str) {
        self.ended.lock().push((id.into(), reason.into()));
    }
    fn login_end(&self, login_id: &str, ok: bool) {
        self.logins.lock().push((login_id.into(), ok));
    }
}

struct FakeEnv {
    vault: Mutex<HashSet<String>>,
    ok: bool,
    proxied: bool,
}
impl Env for FakeEnv {
    fn ssh_ok(&self) -> bool {
        self.ok
    }
    fn resolve(&self, d: &Dest) -> Option<Resolved> {
        Some(Resolved { user: d.user.clone().unwrap_or_else(|| "me".into()), host: d.host.clone(), proxied: self.proxied })
    }
    fn vault_has(&self, key: &str) -> bool {
        self.vault.lock().contains(key)
    }
    fn exe(&self) -> String {
        "C:\\Orchestra\\orchestra.exe".into()
    }
}

fn env(vault: &[&str]) -> Arc<FakeEnv> {
    Arc::new(FakeEnv { vault: Mutex::new(vault.iter().map(|s| s.to_string()).collect()), ok: true, proxied: false })
}

fn dest() -> Dest {
    Dest { user: Some("ana".into()), host: "srv".into(), port: 22, host_id: Some("h-1".into()), ..Default::default() }
}

struct Rig {
    sink: Arc<FakeSink>,
    broker: Arc<Broker>,
}
fn rig(vault: &[&str], wait: Duration) -> Rig {
    let sink = Arc::new(FakeSink::default());
    let broker = Broker::with_wait(sink.clone(), env(vault), wait);
    Rig { sink, broker }
}

/// A ticket whose "ssh" is a counter of kills.
fn ticket(r: &Rig, d: &Dest) -> (Ticket, Arc<AtomicUsize>) {
    let t = r.broker.ticket(d).expect("ticket");
    let kills = Arc::new(AtomicUsize::new(0));
    let k = kills.clone();
    t.on_kill(move || {
        k.fetch_add(1, Ordering::SeqCst);
    });
    (t, kills)
}

fn envmap(t: &Ticket) -> HashMap<String, String> {
    t.env().into_iter().collect()
}

/// The helper's side, in a thread (as ssh would run it): returns what it would do.
fn helper(t: &Ticket, prompt: &str, mode: &str) -> mpsc::Receiver<HelperReply> {
    let e = envmap(t);
    let (ch, tk) = (e[ENV_CHANNEL].clone(), e[ENV_TICKET].clone());
    let (prompt, mode) = (prompt.to_string(), mode.to_string());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(ask_broker(&ch, &tk, &prompt, &mode));
    });
    rx
}

fn wait_shown(r: &Rig, n: usize) -> PromptEvent {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(e) = r.sink.shown.lock().get(n - 1) {
            return e.clone();
        }
        assert!(Instant::now() < end, "prompt {n} never shown");
        std::thread::sleep(Duration::from_millis(10));
    }
}

const RECV: Duration = Duration::from_secs(5);

#[test]
fn the_child_env_carries_names_and_the_channel_never_a_secret() {
    let r = rig(&[], PROMPT_WAIT);
    let d = Dest { secret_key: Some("host:h-1:password".into()), ..dest() };
    let (t, _) = ticket(&r, &d);
    let e = envmap(&t);
    assert_eq!(e["SSH_ASKPASS"], "C:\\Orchestra\\orchestra.exe");
    assert_eq!(e["SSH_ASKPASS_REQUIRE"], "force");
    assert_eq!(e[crate::vault::ENV_MODE], "1");
    assert_eq!(e[crate::vault::ENV_KEY], "host:h-1:password");
    assert!(channel_addr(&e[ENV_CHANNEL]).is_some());
    assert_eq!(e[ENV_TICKET].len(), 64);
    assert_eq!(e.len(), 6);
    // Each call has its own ticket.
    let (t2, _) = ticket(&r, &d);
    assert_ne!(envmap(&t2)[ENV_TICKET], e[ENV_TICKET]);
}

#[test]
fn no_ticket_for_jump_hosts_proxies_or_old_ssh() {
    let r = rig(&[], PROMPT_WAIT);
    assert!(r.broker.ticket(&Dest { jump: Some("bastion".into()), ..dest() }).is_none());
    assert!(r.broker.ticket(&Dest { host: "-oProxyCommand=x".into(), ..dest() }).is_none(), "invalid dest");
    let proxied = Broker::new(Arc::new(FakeSink::default()), Arc::new(FakeEnv { vault: Default::default(), ok: true, proxied: true }));
    assert!(proxied.ticket(&dest()).is_none());
    let old = Broker::new(Arc::new(FakeSink::default()), Arc::new(FakeEnv { vault: Default::default(), ok: false, proxied: false }));
    assert!(old.ticket(&dest()).is_none());
    r.broker.shutdown();
    assert!(r.broker.ticket(&dest()).is_none(), "after shutdown");
}

#[test]
fn a_typed_answer_reaches_only_its_helper() {
    let r = rig(&[], PROMPT_WAIT);
    let (t, kills) = ticket(&r, &dest());
    let rx = helper(&t, "(ana@srv) Password: ", "");
    let ev = wait_shown(&r, 1);
    assert_eq!((ev.kind, ev.server_text, ev.retry, ev.vault_rejected), (PromptKind::Password, true, false, false));
    assert_eq!(ev.target, "ana@srv:22");
    assert_eq!(ev.host_id.as_deref(), Some("h-1"));
    assert!(ev.can_save, "a plain password of the target itself");
    assert!(t.prompting(), "watchdogs pause while the dialog is up");
    assert_eq!(r.broker.answer(&ev.id, Some("s3cret".into())), Ok(true));
    assert_eq!(rx.recv_timeout(RECV).unwrap(), HelperReply::Text(zeroize::Zeroizing::new("s3cret".into())));
    assert!(!t.prompting());
    assert_eq!(kills.load(Ordering::SeqCst), 0);
    assert_eq!(r.broker.answer(&ev.id, Some("again".into())), Ok(false), "one answer per prompt");
    // A wrong ticket gets nothing, and is not shown.
    let bad = ask_broker(&envmap(&t)[ENV_CHANNEL], &"0".repeat(64), "(ana@srv) Password: ", "");
    assert_eq!(bad, HelperReply::No);
    assert_eq!(r.sink.shown.lock().len(), 1);
    // The call logged in: the UI hears so (it may save the password now), and the server counts as "prompted".
    let login = ev.login_id.clone();
    t.succeeded();
    drop(t);
    assert_eq!(r.sink.logins.lock().as_slice(), &[(login, true)]);
    assert!(r.broker.prompted(&dest().key()));
}

#[test]
fn a_wrong_ticket_gets_nothing_while_another_is_live() {
    let r = rig(&[], Duration::from_millis(300));
    let (t, kills) = ticket(&r, &dest());
    let e = envmap(&t);
    let mut wrong = e[ENV_TICKET].clone();
    wrong.replace_range(0..1, if wrong.starts_with('0') { "1" } else { "0" });
    assert_eq!(ask_broker(&e[ENV_CHANNEL], &wrong, "(ana@srv) Password: ", ""), HelperReply::No);
    assert_eq!(ask_broker(&e[ENV_CHANNEL], &"f".repeat(64), "(ana@srv) Password: ", ""), HelperReply::No);
    assert!(r.sink.shown.lock().is_empty(), "nothing shown for a wrong ticket");
    assert_eq!(kills.load(Ordering::SeqCst), 0, "and the real call is untouched");
    assert!(!t.cancelled());
}

#[test]
fn a_revoked_ticket_gets_nothing() {
    let r = rig(&[], PROMPT_WAIT);
    let (t, _) = ticket(&r, &dest());
    let e = envmap(&t);
    drop(t);
    assert_eq!(ask_broker(&e[ENV_CHANNEL], &e[ENV_TICKET], "(ana@srv) Password: ", ""), HelperReply::No);
    assert!(r.sink.shown.lock().is_empty());
    assert!(r.sink.logins.lock().is_empty(), "no typed login, no login event");
}

#[test]
fn save_is_offered_only_for_a_plain_password_of_the_target() {
    let r = rig(&[], PROMPT_WAIT);
    let cases: [(&str, bool); 6] = [
        ("ana@srv's password: ", true),
        ("(ana@SRV) Password: ", true),
        ("(other@srv) Password: ", false),   // another user (e.g. ssh_config rewrote it)
        ("(ana@bastion) Password: ", false), // another host
        ("(ana@srv) Verification code: ", false),
        ("(ana@srv) Current password: ", false),
    ];
    for (i, (p, save)) in cases.iter().enumerate() {
        let (t, _) = ticket(&r, &dest());
        let rx = helper(&t, p, "");
        let ev = wait_shown(&r, i + 1);
        assert_eq!(ev.can_save, *save, "{p}");
        r.broker.answer(&ev.id, Some("x".into())).unwrap();
        rx.recv_timeout(RECV).unwrap();
    }
    // Without a saved host id (quick connection) there is nothing to save to.
    let (t, _) = ticket(&r, &Dest { host_id: None, ..dest() });
    let rx = helper(&t, "ana@srv's password: ", "");
    let ev = wait_shown(&r, cases.len() + 1);
    assert!(!ev.can_save);
    r.broker.answer(&ev.id, None).unwrap();
    rx.recv_timeout(RECV).unwrap();
}

#[test]
fn refused_prompts_kill_the_ssh_before_it_gets_no_answer() {
    let r = rig(&[], PROMPT_WAIT);
    for (p, mode) in [("Are you sure you want to continue connecting (yes/no/[fingerprint])? ", ""), ("Please type 'yes' or 'no': ", ""), ("(ana@srv) Password: ", "confirm")] {
        let (t, kills) = ticket(&r, &dest());
        assert_eq!(helper(&t, p, mode).recv_timeout(RECV).unwrap(), HelperReply::No);
        assert_eq!(kills.load(Ordering::SeqCst), 1, "{p}");
        assert!(t.cancelled());
    }
    assert!(r.sink.shown.lock().is_empty(), "never shown");
    // FIDO "touch your key" notice: nothing to answer, nothing to kill.
    let (t, kills) = ticket(&r, &dest());
    assert_eq!(helper(&t, "Confirm user presence for key ED25519-SK", "none").recv_timeout(RECV).unwrap(), HelperReply::No);
    assert_eq!(kills.load(Ordering::SeqCst), 0);
}

#[test]
fn the_vault_answers_first_once_then_the_user_is_asked() {
    let r = rig(&["host:h-1:password"], PROMPT_WAIT);
    let d = Dest { secret_key: Some("host:h-1:password".into()), ..dest() };
    let (t, _) = ticket(&r, &d);
    assert_eq!(helper(&t, "(ana@srv) Password: ", "").recv_timeout(RECV).unwrap(), HelperReply::Vault);
    assert!(r.sink.shown.lock().is_empty());
    // ssh asks again on the same call: the saved password was rejected.
    let rx = helper(&t, "(ana@srv) Password: ", "");
    let ev = wait_shown(&r, 1);
    assert!(ev.vault_rejected);
    r.broker.answer(&ev.id, Some("new".into())).unwrap();
    assert_eq!(rx.recv_timeout(RECV).unwrap(), HelperReply::Text(zeroize::Zeroizing::new("new".into())));
    // The 2FA code after the password: always the user.
    let rx = helper(&t, "(ana@srv) Verification code: ", "");
    let ev = wait_shown(&r, 2);
    assert_eq!((ev.kind, ev.vault_rejected, ev.can_save), (PromptKind::Code, false, false));
    r.broker.answer(&ev.id, Some("123456".into())).unwrap();
    assert_eq!(rx.recv_timeout(RECV).unwrap(), HelperReply::Text(zeroize::Zeroizing::new("123456".into())));
    // The passphrase entry is never used for a server's imitation of the passphrase prompt.
    let d2 = Dest { secret_key: Some("host:h-2:passphrase".into()), host_id: Some("h-2".into()), ..dest() };
    let r2 = rig(&["host:h-2:passphrase"], PROMPT_WAIT);
    let (t2, _) = ticket(&r2, &d2);
    let rx = helper(&t2, "(ana@srv) Enter passphrase for key 'C:\\k': ", "");
    let ev = wait_shown(&r2, 1);
    assert!(ev.server_text);
    r2.broker.answer(&ev.id, None).unwrap();
    assert_eq!(rx.recv_timeout(RECV).unwrap(), HelperReply::No);
    // A vault entry that does not exist is not claimed (the helper would answer nothing: an empty password).
    let r3 = rig(&[], PROMPT_WAIT);
    let (t3, _) = ticket(&r3, &d);
    let rx = helper(&t3, "(ana@srv) Password: ", "");
    let ev = wait_shown(&r3, 1);
    assert!(!ev.vault_rejected);
    r3.broker.answer(&ev.id, None).unwrap();
    rx.recv_timeout(RECV).unwrap();
}

#[test]
fn cancel_kills_first_and_refuses_the_rest_for_that_server_until_retry() {
    let r = rig(&[], PROMPT_WAIT);
    let (a, kills_a) = ticket(&r, &dest());
    let (b, kills_b) = ticket(&r, &dest());
    let (other, kills_o) = ticket(&r, &Dest { host: "elsewhere".into(), host_id: Some("h-9".into()), ..dest() });
    let rx_a = helper(&a, "(ana@srv) Password: ", "");
    let ev_a = wait_shown(&r, 1);
    // One dialog on screen at a time, for every server: the others wait (and their 90 s have not started).
    let rx_b = helper(&b, "(ana@srv) Password: ", "");
    let rx_o = helper(&other, "(ana@elsewhere) Password: ", "");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(r.sink.shown.lock().len(), 1, "queued, not shown");
    assert!(b.prompting() && other.prompting(), "queued prompts pause watchdogs too");
    // Cancel: this ssh is killed before its helper is released, and the queued one for the same server is refused.
    r.broker.answer(&ev_a.id, None).unwrap();
    assert_eq!(rx_a.recv_timeout(RECV).unwrap(), HelperReply::No);
    assert_eq!(kills_a.load(Ordering::SeqCst), 1);
    assert_eq!(a.stop_reason(), Some("cancelled"));
    assert_eq!(rx_b.recv_timeout(RECV).unwrap(), HelperReply::No);
    assert_eq!(kills_b.load(Ordering::SeqCst), 1);
    assert_eq!(b.stop_reason(), Some("declined"));
    // The other server is not refused: its prompt is shown next.
    let ev_o = wait_shown(&r, 2);
    assert!(ev_o.target.contains("elsewhere"));
    assert_eq!(kills_o.load(Ordering::SeqCst), 0);
    r.broker.answer(&ev_o.id, Some("x".into())).unwrap();
    assert!(matches!(rx_o.recv_timeout(RECV).unwrap(), HelperReply::Text(_)));
    // A NEW call for the cancelled server is refused too (queued transfers must not each ask again)…
    let (c, kills_c) = ticket(&r, &dest());
    assert_eq!(helper(&c, "(ana@srv) Password: ", "").recv_timeout(RECV).unwrap(), HelperReply::No);
    assert_eq!(kills_c.load(Ordering::SeqCst), 1);
    // …until the user retries.
    r.broker.retry(&dest().key());
    let (d2, _) = ticket(&r, &dest());
    let rx_d = helper(&d2, "(ana@srv) Password: ", "");
    let ev_d = wait_shown(&r, 3);
    r.broker.answer(&ev_d.id, Some("ok".into())).unwrap();
    assert!(matches!(rx_d.recv_timeout(RECV).unwrap(), HelperReply::Text(_)));
}

#[test]
fn refused_and_timed_out_calls_say_why() {
    let r = rig(&[], Duration::from_millis(200));
    let (t, _) = ticket(&r, &dest());
    helper(&t, "Enter PIN for ECDSA-SK key C:\\k: ", "").recv_timeout(RECV).unwrap();
    assert_eq!(t.stop_reason(), Some("refused"));
    let (t2, _) = ticket(&r, &Dest { host: "two".into(), ..dest() });
    helper(&t2, "(ana@two) Password: ", "").recv_timeout(RECV).unwrap();
    assert_eq!(t2.stop_reason(), Some("timeout"));
    let (t3, _) = ticket(&r, &Dest { host: "three".into(), ..dest() });
    assert_eq!(t3.stop_reason(), None);
}

#[test]
fn a_kill_handle_set_after_a_cancel_runs_at_once() {
    let r = rig(&[], PROMPT_WAIT);
    let t = r.broker.ticket(&dest()).unwrap();
    helper(&t, "Please type 'yes' or 'no': ", "").recv_timeout(RECV).unwrap(); // refused: cancelled, no handle yet
    let k = Arc::new(AtomicUsize::new(0));
    let k2 = k.clone();
    t.on_kill(move || {
        k2.fetch_add(1, Ordering::SeqCst);
    });
    assert_eq!(k.load(Ordering::SeqCst), 1);
}

#[test]
fn trickling_clients_do_not_hold_the_channel() {
    let r = rig(&[], PROMPT_WAIT);
    let (t, _) = ticket(&r, &dest());
    let addr = channel_addr(&envmap(&t)[ENV_CHANNEL]).unwrap();
    // More than MAX_CONNS clients that keep sending a byte every 300 ms (never a full line): each is dropped after 2 s in
    // total, however often it sends.
    let stop = Arc::new(AtomicBool::new(false));
    let hogs: Vec<_> = (0..MAX_CONNS + 2)
        .map(|_| {
            let stop = stop.clone();
            std::thread::spawn(move || {
                if let Ok(mut s) = TcpStream::connect(addr) {
                    while !stop.load(Ordering::SeqCst) && s.write_all(b" ").is_ok() {
                        std::thread::sleep(Duration::from_millis(300));
                    }
                }
            })
        })
        .collect();
    std::thread::sleep(Duration::from_millis(2600));
    // A real helper gets through afterwards.
    let rx = helper(&t, "(ana@srv) Password: ", "");
    let ev = wait_shown(&r, 1);
    r.broker.answer(&ev.id, Some("pw".into())).unwrap();
    assert!(matches!(rx.recv_timeout(RECV).unwrap(), HelperReply::Text(_)));
    stop.store(true, Ordering::SeqCst);
    for h in hogs {
        let _ = h.join();
    }
}

#[test]
fn a_dead_channel_is_lost_not_no() {
    // Nothing listens there: the helper must stall (not exit, which would send an empty password).
    let free = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    assert_eq!(ask_broker(&format!("127.0.0.1:{port}"), &"a".repeat(64), "(u@h) Password: ", ""), HelperReply::Lost);
    assert_eq!(ask_broker("10.0.0.1:22", &"a".repeat(64), "(u@h) Password: ", ""), HelperReply::Lost);
}

#[test]
fn the_vault_is_called_rejected_only_when_its_own_question_comes_back() {
    let r = rig(&["host:h-1:password"], PROMPT_WAIT);
    let d = Dest { secret_key: Some("host:h-1:password".into()), ..dest() };
    let (t, _) = ticket(&r, &d);
    assert_eq!(helper(&t, "(ana@srv) Password: ", "").recv_timeout(RECV).unwrap(), HelperReply::Vault);
    // PAM's expired-password flow asks another password question: not "the saved one was rejected".
    let rx = helper(&t, "(ana@srv) Current password: ", "");
    let ev = wait_shown(&r, 1);
    assert!(!ev.vault_rejected);
    r.broker.answer(&ev.id, Some("x".into())).unwrap();
    rx.recv_timeout(RECV).unwrap();
    // Without a saved secret, a second Password prompt is a retry, never "saved password rejected".
    let r2 = rig(&[], PROMPT_WAIT);
    let (t2, _) = ticket(&r2, &d);
    for n in 1..=2 {
        let rx = helper(&t2, "(ana@srv) Password: ", "");
        let ev = wait_shown(&r2, n);
        assert!(!ev.vault_rejected);
        assert_eq!(ev.retry, n == 2);
        r2.broker.answer(&ev.id, Some("x".into())).unwrap();
        rx.recv_timeout(RECV).unwrap();
    }
}

#[test]
fn code_words_are_whole_words() {
    assert!(asks_code("Verification code:"));
    assert!(asks_code("Enter your OTP:"));
    assert!(asks_code("One-time password:"));
    assert!(asks_code("PIN:"));
    assert!(!asks_code("Password for typing@alpine-pin:"), "names are not words");
    assert!(!asks_code("Password (typing is hidden):"));
    assert!(!asks_code("Password for vscode:"));
    assert_eq!(parse_prompt("(ana@pin-01) Password for ana@pin-01: ").unwrap().kind, PromptKind::Password);
}

#[test]
fn a_wrong_answer_is_rejected_and_the_prompt_stays() {
    let r = rig(&[], PROMPT_WAIT);
    let (t, _) = ticket(&r, &dest());
    let rx = helper(&t, "(ana@srv) Password: ", "");
    let ev = wait_shown(&r, 1);
    assert!(r.broker.answer(&ev.id, Some("two\nlines".into())).is_err());
    assert!(r.broker.answer(&ev.id, Some("x".repeat(MAX_ANSWER + 1))).is_err());
    assert_eq!(r.broker.answer(&ev.id, Some("fine".into())), Ok(true));
    assert!(matches!(rx.recv_timeout(RECV).unwrap(), HelperReply::Text(_)));
    // The same question again on the same call is marked as a retry.
    let rx = helper(&t, "(ana@srv) Password: ", "");
    let ev = wait_shown(&r, 2);
    assert!(ev.retry);
    r.broker.answer(&ev.id, None).unwrap();
    rx.recv_timeout(RECV).unwrap();
}

#[test]
fn timeout_kills_and_tells_the_ui() {
    let r = rig(&[], Duration::from_millis(300));
    let (t, kills) = ticket(&r, &dest());
    let rx = helper(&t, "(ana@srv) Password: ", "");
    let ev = wait_shown(&r, 1);
    assert_eq!(rx.recv_timeout(RECV).unwrap(), HelperReply::No);
    assert_eq!(kills.load(Ordering::SeqCst), 1);
    assert!(r.sink.ended.lock().contains(&(ev.id.clone(), "timeout".into())));
    assert_eq!(r.broker.answer(&ev.id, Some("late".into())), Ok(false));
}

#[test]
fn the_call_ending_closes_its_dialog() {
    let r = rig(&[], PROMPT_WAIT);
    let (t, _) = ticket(&r, &dest());
    let rx = helper(&t, "(ana@srv) Password: ", "");
    let ev = wait_shown(&r, 1);
    drop(t); // ssh died / the transfer was cancelled
    assert_eq!(rx.recv_timeout(RECV).unwrap(), HelperReply::No);
    assert!(r.sink.ended.lock().contains(&(ev.id.clone(), "closed".into())));
}

#[test]
fn a_dialog_that_cannot_be_shown_is_a_cancel() {
    let r = rig(&[], PROMPT_WAIT);
    r.sink.refuse.store(true, Ordering::SeqCst);
    let (t, kills) = ticket(&r, &dest());
    assert_eq!(helper(&t, "(ana@srv) Password: ", "").recv_timeout(RECV).unwrap(), HelperReply::No);
    assert_eq!(kills.load(Ordering::SeqCst), 1);
}

#[test]
fn shutdown_kills_and_releases_everything() {
    let r = rig(&[], PROMPT_WAIT);
    let (t, kills) = ticket(&r, &dest());
    let rx = helper(&t, "(ana@srv) Password: ", "");
    wait_shown(&r, 1);
    r.broker.shutdown();
    assert_eq!(rx.recv_timeout(RECV).unwrap(), HelperReply::No);
    assert!(kills.load(Ordering::SeqCst) >= 1);
}

#[test]
fn junk_on_the_channel_is_ignored() {
    let r = rig(&[], PROMPT_WAIT);
    let (t, _) = ticket(&r, &dest());
    let addr = channel_addr(&envmap(&t)[ENV_CHANNEL]).unwrap();
    // An HTTP request (a browser) and an oversized line: closed without an answer, nothing shown.
    for junk in [b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".to_vec(), vec![b'x'; MAX_REQUEST + 10]] {
        let mut s = TcpStream::connect(addr).unwrap();
        let _ = s.write_all(&junk);
        let _ = s.write_all(b"\n");
        let mut out = String::new();
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = s.read_to_string(&mut out);
        assert!(out.is_empty() || out.contains("\"no\""), "{out}");
    }
    assert!(r.sink.shown.lock().is_empty());
}

/// The whole path against a REAL sshd with the REAL Orchestra exe as SSH_ASKPASS and the system `ssh`, with its own
/// known_hosts (never the user's). The "user" is this test: it answers the dialogs.
/// `ORCH_PROMPT_TEST=port:known_hosts_path` (users pwuser / otpuser of the test container, see the PR),
/// `ORCH_PROMPT_PW`, `ORCH_PROMPT_OTP_PW`, `ORCH_PROMPT_TOTP_SECRET`. `cargo test e2e_prompt -- --ignored --nocapture`
#[test]
#[ignore]
fn e2e_prompt_real_server() {
    let spec = std::env::var("ORCH_PROMPT_TEST").expect("ORCH_PROMPT_TEST=port:known_hosts");
    let (port, kh) = spec.split_once(':').unwrap();
    let pw = std::env::var("ORCH_PROMPT_PW").unwrap();
    let otp_pw = std::env::var("ORCH_PROMPT_OTP_PW").unwrap();
    let totp_secret = std::env::var("ORCH_PROMPT_TOTP_SECRET").unwrap();
    let ssh = std::env::var("ORCH_PROMPT_SSH").unwrap_or_else(|_| "C:\\Windows\\System32\\OpenSSH\\ssh.exe".into());
    let exe = {
        let me = std::env::current_exe().unwrap();
        me.ancestors().skip(1).map(|d| d.join("orchestra.exe")).find(|p| p.is_file()).expect("orchestra.exe")
    };
    struct RealEnv(String);
    impl Env for RealEnv {
        fn ssh_ok(&self) -> bool {
            true
        }
        fn resolve(&self, d: &Dest) -> Option<Resolved> {
            Some(Resolved { user: d.user.clone()?, host: d.host.clone(), proxied: false })
        }
        fn vault_has(&self, key: &str) -> bool {
            crate::vault::exists(key)
        }
        fn exe(&self) -> String {
            self.0.clone()
        }
    }
    let sink = Arc::new(FakeSink::default());
    let broker = Broker::with_wait(sink.clone(), Arc::new(RealEnv(exe.to_string_lossy().into())), Duration::from_secs(20));

    let run = |user: &str, secret_key: Option<String>, answer: &dyn Fn(&PromptEvent) -> Option<String>| -> (Option<i32>, String, usize, Vec<PromptEvent>) {
        let before = sink.shown.lock().len();
        let d = Dest { user: Some(user.into()), host: "127.0.0.1".into(), port: port.parse().unwrap(), host_id: Some("h-e2e".into()), secret_key, ..Default::default() };
        let t = broker.ticket(&d).unwrap();
        let mut a = crate::remote_metrics::base_args_with(&d, true);
        let at = a.iter().position(|x| x == "--").unwrap();
        a.splice(at..at, ["-o".to_string(), format!("UserKnownHostsFile={kh}"), "-o".into(), "GlobalKnownHostsFile=none".into(), "-o".into(), "PubkeyAuthentication=no".into()]);
        a.push("echo".into());
        a.push("LOGIN_OK".into());
        let mut c = std::process::Command::new(&ssh);
        c.args(&a).envs(t.env());
        let out = crate::mcp_exec::run_process_login(c, std::process::Stdio::null(), None, Duration::from_secs(20), 4096, &t);
        // The "user": answers each dialog as it shows up while the call runs.
        let ok = out.exit_code == Some(0) && String::from_utf8_lossy(&out.stdout).contains("LOGIN_OK");
        if ok {
            t.succeeded();
        }
        let _ = answer;
        let shown: Vec<PromptEvent> = sink.shown.lock()[before..].to_vec();
        let kills = if t.cancelled() { 1 } else { 0 };
        drop(t);
        (out.exit_code, String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr), kills, shown)
    };
    // An answering thread: watches the sink and answers with what the current script says.
    type Script = Box<dyn Fn(&PromptEvent) -> Option<String> + Send + Sync>;
    let script: Arc<Mutex<Option<Script>>> = Arc::new(Mutex::new(None));
    {
        let (sink, broker, script) = (sink.clone(), broker.clone(), script.clone());
        std::thread::spawn(move || {
            let mut done = 0;
            loop {
                let next = sink.shown.lock().get(done).cloned();
                if let Some(ev) = next {
                    done += 1;
                    let a = script.lock().as_ref().and_then(|f| f(&ev));
                    let _ = broker.answer(&ev.id, a);
                } else {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        });
    }
    let totp = |secret: &str| -> String {
        let key = base32_decode(secret);
        let step = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() / 30).to_be_bytes();
        let h = hmac_sha1(&key, &step);
        let o = (h[19] & 15) as usize;
        let v = (u32::from_be_bytes([h[o], h[o + 1], h[o + 2], h[o + 3]]) & 0x7fff_ffff) % 1_000_000;
        format!("{v:06}")
    };

    // 1. Password (keyboard-interactive) typed in the dialog.
    let p1 = pw.clone();
    *script.lock() = Some(Box::new(move |_| Some(p1.clone())));
    let (code, out, _, shown) = run("pwuser", None, &|_| None);
    eprintln!("1: {code:?} {out:?} {shown:?}");
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(shown.len(), 1);
    assert!(shown[0].can_save && shown[0].kind == PromptKind::Password);

    // 2. Wrong password, then the right one, on the same call (retry flag).
    let p2 = pw.clone();
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    *script.lock() = Some(Box::new(move |_| Some(if n2.fetch_add(1, Ordering::SeqCst) == 0 { "wrong".into() } else { p2.clone() })));
    let (code, out, _, shown) = run("pwuser", None, &|_| None);
    eprintln!("2: {code:?} {shown:?}");
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(shown.len(), 2);
    assert!(!shown[0].retry && shown[1].retry);

    // 3. Password then a 2FA code (two prompts in a row on one call).
    let (op, sec) = (otp_pw.clone(), totp_secret.clone());
    *script.lock() = Some(Box::new(move |ev| Some(if ev.kind == PromptKind::Code { totp(&sec) } else { op.clone() })));
    let (code, out, _, shown) = run("otpuser", None, &|_| None);
    eprintln!("3: {code:?} {shown:?}");
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(shown.iter().map(|e| e.kind).collect::<Vec<_>>(), [PromptKind::Password, PromptKind::Code]);
    assert!(!shown[1].can_save, "never offer to save a code");

    // 4. Cancel: ssh is killed, no further prompt.
    *script.lock() = Some(Box::new(|_| None));
    let (code, out, kills, shown) = run("pwuser", None, &|_| None);
    eprintln!("4: {code:?} {out:?} kills={kills} {shown:?}");
    assert_ne!(code, Some(0));
    assert_eq!(kills, 1);
    assert_eq!(shown.len(), 1);
    broker.retry(&Dest { user: Some("pwuser".into()), host: "127.0.0.1".into(), port: port.parse().unwrap(), ..Default::default() }.key());

    // 5. A stale saved password: the vault is tried once, then the dialog says it was rejected.
    let key = format!("host:test-e2e-prompt-{}:password", std::process::id());
    crate::vault::set(&key, "stale-password").unwrap();
    let p5 = pw.clone();
    *script.lock() = Some(Box::new(move |_| Some(p5.clone())));
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run("pwuser", Some(key.clone()), &|_| None)));
    let _ = crate::vault::delete(&key);
    let (code, out, _, shown) = res.unwrap();
    eprintln!("5: {code:?} {shown:?}");
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(shown.len(), 1);
    assert!(shown[0].vault_rejected);
}

fn base32_decode(s: &str) -> Vec<u8> {
    let mut bits = 0u64;
    let mut n = 0;
    let mut out = Vec::new();
    for c in s.bytes().filter(|c| *c != b'=') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'2'..=b'7' => c - b'2' + 26,
            _ => continue,
        } as u64;
        bits = (bits << 5) | v;
        n += 5;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    out
}

fn hmac_sha1(key: &[u8], msg: &[u8]) -> [u8; 20] {
    // Tiny SHA-1 for the test's TOTP only.
    fn sha1(data: &[u8]) -> [u8; 20] {
        let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
        let mut m = data.to_vec();
        let bitlen = (data.len() as u64) * 8;
        m.push(0x80);
        while m.len() % 64 != 56 {
            m.push(0);
        }
        m.extend_from_slice(&bitlen.to_be_bytes());
        for chunk in m.chunks(64) {
            let mut w = [0u32; 80];
            for i in 0..16 {
                w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
            }
            for i in 16..80 {
                w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
            }
            let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
            for (i, wi) in w.iter().enumerate() {
                let (f, k) = match i {
                    0..=19 => ((b & c) | (!b & d), 0x5A827999),
                    20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                    40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                    _ => (b ^ c ^ d, 0xCA62C1D6),
                };
                let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
                e = d;
                d = c;
                c = b.rotate_left(30);
                b = a;
                a = t;
            }
            h = [h[0].wrapping_add(a), h[1].wrapping_add(b), h[2].wrapping_add(c), h[3].wrapping_add(d), h[4].wrapping_add(e)];
        }
        let mut out = [0u8; 20];
        for (i, v) in h.iter().enumerate() {
            out[4 * i..4 * i + 4].copy_from_slice(&v.to_be_bytes());
        }
        out
    }
    let mut k = if key.len() > 64 { sha1(key).to_vec() } else { key.to_vec() };
    k.resize(64, 0);
    let ipad: Vec<u8> = k.iter().map(|b| b ^ 0x36).chain(msg.iter().copied()).collect();
    let inner = sha1(&ipad);
    let opad: Vec<u8> = k.iter().map(|b| b ^ 0x5c).chain(inner.iter().copied()).collect();
    sha1(&opad)
}
