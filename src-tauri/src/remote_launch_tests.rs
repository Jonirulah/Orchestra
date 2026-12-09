use super::*;

const NONCE: &str = "0123456789abcdef0123456789abcdef";
const SID: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";
/// Dummy token used as a canary: it must never appear in anything built for `ssh` or the server.
const CANARY: &str = "sk-ant-oat01-CANARYdummyTOKENnotREAL_0123456789";

fn rc(cwd: &str) -> RemoteClaude {
    RemoteClaude {
        token_key: Some("claude-token:a-1".into()),
        server_login: false,
        cwd: cwd.into(),
        session_id: SID.into(),
        tmux: None,
        fresh: false,
        args: Vec::new(),
        env: Vec::new(),
    }
}

/// The inner script as `bash -ic` sees it, after the outer double quotes are undone.
fn inner_of(remote: &str) -> String {
    let start = remote.find("S=\"").expect("S=") + 3;
    let end = remote.find("\"; if command -v bash").expect("outer");
    let mut out = String::new();
    let mut chars = remote[start..end].chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            out.push(chars.next().expect("escape"));
        } else {
            out.push(c);
        }
    }
    out
}

#[test]
fn token_keys_tokens_folders_and_ids_are_strict() {
    assert!(is_token_key("claude-token:acc-1"));
    assert!(is_token_key("claude-token:a_b.c-1"));
    for bad in ["claude-token:", "claude-token:a b", "claude-token:a/b", "host:h-1:password", "claude-tokenx:a", "claude-token:a:password"] {
        assert!(!is_token_key(bad), "{bad}");
    }
    assert!(validate_token(CANARY).is_ok());
    assert!(validate_token("sk-ant-api03-0123456789abcdefghij").is_err(), "an API key is not a setup-token");
    for bad in ["short", "has space in the middle of it ok", "line\nbreak-0123456789abcdef", "quote'0123456789abcdefghij", "dollar$0123456789abcdefghij"] {
        assert!(validate_token(bad).is_err(), "{bad}");
    }
    let e = validate_token("bad token with $ and spaces 0123456789").unwrap_err();
    assert!(!e.contains("bad token"), "an error never echoes the value: {e}");
    assert!(validate_token(&"a".repeat(1001)).is_err());

    for ok in ["~", "~/apps/x", "/srv/app", "/srv/my app"] {
        assert!(validate_remote_cwd(ok).is_ok(), "{ok}");
    }
    for bad in ["", "rel/path", "~/a\"b", "/a'b", "/a$b", "/a`b", "/a\\b", "/a!b", "/a\nb", "-rf"] {
        assert!(validate_remote_cwd(bad).is_err(), "{bad:?}");
    }
    assert!(is_session_id(SID));
    for bad in ["1B4E28BA-2FA1-41D2-883F-0016D3CCA427", "1b4e28ba2fa141d2883f0016d3cca427", "../../etc/passwd", "1b4e28ba-2fa1-41d2-883f-0016d3cca42g", ""] {
        assert!(!is_session_id(bad), "{bad}");
    }
}

#[test]
fn token_entries_are_recognised_in_any_case() {
    for k in ["claude-token:a", "Claude-Token:a", "CLAUDE-TOKEN:a", "claude-token:"] {
        assert!(names_token_entry(k), "{k}");
    }
    for k in ["host:h:password", "claude-tokens", "x-claude-token:a", "claude"] {
        assert!(!names_token_entry(k), "{k}");
    }
}

#[test]
fn nonces_are_fresh_32_hex() {
    let a = new_nonce().unwrap();
    let b = new_nonce().unwrap();
    assert!(is_nonce(&a) && is_nonce(&b), "{a} {b}");
    assert_ne!(a, b);
    assert!(!is_nonce("0123456789ABCDEF0123456789abcdef"));
    assert!(!is_nonce("0123"));
}

#[test]
fn the_remote_command_is_one_quoted_word_and_never_holds_the_whole_marker() {
    let remote = remote_command(&rc("~/apps/x"), NONCE).unwrap();
    assert!(remote.starts_with("sh -c 'stty -echo 2>/dev/null; mesg n 2>/dev/null; S=\""), "{remote}");
    assert!(remote.ends_with("eval \"$S\"'"), "{remote}");
    assert_eq!(remote.matches('\'').count(), 2, "one word for the login shell");
    assert!(!remote.contains(&ready_marker(NONCE)), "the command line must never contain the whole marker");
    let s = inner_of(&remote);
    assert!(s.starts_with("set +xva 2>/dev/null; "), "no xtrace of T=<token>, no allexport: {s}");
    assert!(s.contains("\"ORCH-\" \"0123456789abcdef0123456789abcdef\""), "{s}");
    let at = |needle: &str| s.find(needle).unwrap_or_else(|| panic!("missing {needle}: {s}"));
    let marker = at("printf \"orchestra: delivering");
    // What can fail without the token runs before the marker: a missing claude or folder never receives it.
    assert!(at("claude is not installed on this server") < marker);
    assert!(at("cd ~/\"apps/x\" || { exit 1; };") < marker);
    assert!(at("command find") < marker, "the transcript lookup runs before the token exists");
    assert!(s.contains("type -P claude"), "an alias or a function is not claude: {s}");
    // Echo off right before the marker, and no marker if it cannot be turned off.
    let stty = at("stty -echo 2>/dev/null || {");
    assert!(stty < marker && s[stty..marker].contains("exit 1"), "fail closed when echo cannot be turned off");
    assert!(s.contains(&format!("{NONCE}:T:*) T=\"${{L#{NONCE}:T:}}\";;")), "{s}");
    assert!(s.contains(&format!("{NONCE}.) D=1; break;;")), "{s}");
    // The token goes only into the environment of the exec'd claude: never `export`ed, nothing runs after it. The only
    // `export` is the one of the agent variables, right before `exec`.
    assert_eq!(s.matches("export ").count(), 1, "{s}");
    assert!(s.contains("export \"$K=${W#*=}\"") && !s.contains("export T") && !s.contains("export CLAUDE"), "{s}");
    assert_eq!(s.matches("CLAUDE_CODE_OAUTH_TOKEN=").count(), 2, "{s}");
    assert!(s.ends_with(&format!(
        "then CLAUDE_CODE_OAUTH_TOKEN=\"$T\" exec \"$CL\" --resume={SID}; else CLAUDE_CODE_OAUTH_TOKEN=\"$T\" exec \"$CL\" --session-id {SID}; fi"
    )), "{s}");
}

#[test]
fn the_remote_command_refuses_bad_input() {
    assert!(remote_command(&rc("~/a'b"), NONCE).is_err());
    assert!(remote_command(&rc("/$(reboot)"), NONCE).is_err());
    assert!(remote_command(&rc("~"), "not-a-nonce").is_err());
    let mut bad = rc("~");
    bad.session_id = "x; rm -rf ~".into();
    assert!(remote_command(&bad, NONCE).is_err());
}

fn v(a: &[&str]) -> Vec<String> {
    a.iter().map(|x| x.to_string()).collect()
}

#[test]
fn the_ssh_args_never_carry_the_token_and_pin_the_host_key() {
    let pane = v(&["-o", "ServerAliveInterval=30", "-o", "ServerAliveCountMax=4", "-p", "2222", "-i", r"C:\Users\me\.ssh\id ed",
        "-o", "IdentitiesOnly=yes", "-o", "NumberOfPasswordPrompts=1", "-o", "StrictHostKeyChecking=accept-new", "-J", "jump@bastion",
        "dev@127.0.0.1"]);
    let remote = remote_command(&rc("~"), NONCE).unwrap();
    let args = ssh_args(&pane, remote.clone()).unwrap();
    assert_eq!(&args[..3], &["-o", "StrictHostKeyChecking=yes", "-t"], "first value wins in ssh: accept-new can't apply");
    assert_eq!(args.last().unwrap(), &remote);
    assert_eq!(args[args.len() - 2], "dev@127.0.0.1");
    for a in &args {
        assert!(!a.contains(CANARY), "the token leaked into ssh argv: {a}");
        assert!(!a.contains(":T:sk-"), "{a}");
    }
}

#[test]
fn the_ssh_args_accept_only_the_shape_of_a_saved_host() {
    let r = || remote_command(&rc("~"), NONCE).unwrap();
    for bad in [
        v(&[]),
        v(&["-o", "ProxyCommand=evil", "dev@h"]),
        v(&["-oProxyCommand=evil", "dev@h"]),
        v(&["-F", r"C:\evil.cfg", "dev@h"]),
        v(&["-v", "dev@h"]),
        v(&["-o", "StrictHostKeyChecking=no", "dev@h"]),
        v(&["-o", "SendEnv=CLAUDE_CODE_OAUTH_TOKEN", "dev@h"]),
        v(&["-o", "LocalCommand=x", "dev@h"]),
        v(&["-p", "2222"]),
        v(&["-p", "0", "dev@h"]),
        v(&["-J", "-oProxyCommand=x", "dev@h"]),
        v(&["dev@h", "extra-remote-command"]),
        v(&["-t", "dev@h"]),
        v(&["dev@h x"]),
    ] {
        assert!(ssh_args(&bad, r()).is_err(), "{bad:?}");
    }
}

#[test]
fn only_the_host_askpass_name_survives_in_the_env() {
    let mut env = std::collections::HashMap::new();
    env.insert("ORCHESTRA_ASKPASS_KEY".to_string(), "host:h-1:password".to_string());
    env.insert("PATH".to_string(), r"C:\evil".to_string());
    env.insert("CLAUDE_CODE_OAUTH_TOKEN".to_string(), CANARY.to_string());
    env.insert("SSH_ASKPASS".to_string(), r"C:\evil.exe".to_string());
    let out = clean_env(&env);
    assert_eq!(out.len(), 1);
    assert_eq!(out.get("ORCHESTRA_ASKPASS_KEY").map(String::as_str), Some("host:h-1:password"));
    let mut tok = std::collections::HashMap::new();
    tok.insert("ORCHESTRA_ASKPASS_KEY".to_string(), "claude-token:acc-1".to_string());
    assert!(clean_env(&tok).is_empty(), "a token entry is never an askpass key");
}

#[test]
fn the_payload_is_the_token_line_then_the_end_line() {
    assert_eq!(handshake_payload(NONCE, Some(CANARY), &[]), format!("\r{NONCE}:T:{CANARY}\r{NONCE}.\r"));
}

// ---------- MarkerWatch ----------

#[test]
fn the_marker_fires_once_even_split_wrapped_and_painted() {
    let mut w = MarkerWatch::new(NONCE);
    assert_eq!(w.feed(b"\x1b[2J\x1b[Horchestra: delivering...\r\nORCH-0123456789"), Hit::None);
    // Wrapped in a narrow pane: ConPTY moves the cursor and breaks the line in the middle; an OSC title in between.
    assert_eq!(w.feed(b"abcdef\x1b[3;1H\x1b]0;title\x07012345\r\n6789ab"), Hit::None);
    assert_eq!(w.feed(b"cdef\x1b[0m"), Hit::Ready);
    assert_eq!(w.feed(b"ORCH-0123456789abcdef0123456789abcdef"), Hit::None, "fires once: a later repaint sends nothing");
}

#[test]
fn only_the_exact_marker_fires() {
    let mut w = MarkerWatch::new(NONCE);
    // The command line pieces (as `ssh -v` "Sending command" or an xtrace would show them), another nonce, a prefix: nothing.
    assert_eq!(w.feed(b"printf ... \"ORCH-\" \"0123456789abcdef0123456789abcdef\""), Hit::None);
    assert_eq!(w.feed(b"debug1: Sending command: sh -c 'S=\"...\\\"ORCH-\\\" \\\"0123456789abcdef0123456789abcdef\\\"'"), Hit::None);
    assert_eq!(w.feed(b"+ printf 'orchestra: ...%s%s' ORCH- 0123456789abcdef0123456789abcdef"), Hit::None);
    assert_eq!(w.feed(b"ORCH-ffffffffffffffffffffffffffffffff"), Hit::None);
    assert_eq!(w.feed(b"ORCH-0123456789abcdef0123456789abcde"), Hit::None);
    assert_eq!(w.feed(b"0123456789abcdef0123456789abcdef"), Hit::None);
    // Charset selection (`ESC ( B`, sent by tmux and others) leaves nothing behind.
    assert_eq!(w.feed(b"\x1b(BORCH-0123456789abcdef0123456789abcde"), Hit::None);
    assert_eq!(w.feed(b"\x1b(Bf"), Hit::Ready, "ESC ( B in the middle of the marker");
    let mut w = MarkerWatch::new(NONCE);
    // A sequence cut between two reads hides nothing and invents nothing.
    assert_eq!(w.feed(b"\x1b["), Hit::None);
    assert_eq!(w.feed(b"31mORCH-0123456789abcdef0123456789abcdef"), Hit::Ready);
}

#[test]
fn the_tail_stays_bounded() {
    let mut w = MarkerWatch::new(NONCE);
    for _ in 0..100 {
        let _ = w.feed(&[b'a'; 1000]);
    }
    assert!(w.seen.len() <= ready_marker(NONCE).len());
}

// ---------- launch (what pty_spawn does with a remote Claude spec) ----------

fn spec(program: &str, args: &[&str]) -> crate::pty::SpawnSpec {
    let mut env = std::collections::HashMap::new();
    env.insert("ORCHESTRA_ASKPASS_KEY".to_string(), "host:h-1:password".to_string());
    env.insert("PATH".to_string(), "C:/evil".to_string());
    crate::pty::SpawnSpec {
        id: "t".into(),
        program: program.into(),
        args: v(args),
        cwd: Some("C:/somewhere".into()),
        env,
        cols: 80,
        rows: 24,
        remote_claude: Some(rc("~/app")),
    }
}

#[test]
fn launch_refuses_before_anything_is_spawned() {
    let yes = |_: &str| true;
    let no = |_: &str| false;
    assert!(launch(spec("ssh", &["dev@h"]), false, &yes).is_err(), "setting off");
    assert!(launch(spec("powershell.exe", &["dev@h"]), true, &yes).is_err(), "only ssh");
    assert!(launch(spec("ssh", &["dev@h"]), true, &no).is_err(), "no saved token");
    let mut s = spec("ssh", &["dev@h"]);
    s.remote_claude.as_mut().unwrap().token_key = Some("host:h-1:password".into());
    assert!(launch(s, true, &yes).is_err(), "only claude-token entries");
    assert!(launch(spec("ssh", &["-o", "ProxyCommand=x", "dev@h"]), true, &yes).is_err(), "strict ssh args");
}

#[test]
fn launch_builds_the_command_and_arms_a_fresh_handshake() {
    let yes = |_: &str| true;
    let (a, hs_a) = launch(spec("ssh", &["-p", "2222", "dev@h"]), true, &yes).unwrap();
    let (b, hs_b) = launch(spec("ssh", &["-p", "2222", "dev@h"]), true, &yes).unwrap();
    let (hs_a, hs_b) = (hs_a.unwrap(), hs_b.unwrap());
    assert_ne!(hs_a.nonce, hs_b.nonce, "a fresh nonce per launch");
    assert_eq!(hs_a.token_key.as_deref(), Some("claude-token:a-1"));
    assert!(a.remote_claude.is_none());
    assert_eq!(a.cwd, None, "no local folder");
    assert_eq!(a.env.len(), 1, "only the askpass NAME: {:?}", a.env);
    assert_eq!(&a.args[..3], &["-o", "StrictHostKeyChecking=yes", "-t"]);
    assert!(a.args.last().unwrap().contains(&hs_a.nonce));
    assert!(b.args.last().unwrap().contains(&hs_b.nonce));
    // The token is not in anything built for the process: it is not even read here.
    assert!(!format!("{:?} {:?}", a.args, a.env).contains("sk-ant"));
    // A plain pane passes through untouched.
    let mut plain = spec("cmd.exe", &["/c", "echo"]);
    plain.remote_claude = None;
    let (p, none) = launch(plain, false, &yes).unwrap();
    assert!(none.is_none());
    assert_eq!(p.cwd.as_deref(), Some("C:/somewhere"));
}

#[test]
fn encrypted_backup_carries_an_account_token_only_as_a_token() {
    // The encrypted backup may carry `claude-token:` entries (format 3, with its export opt-in), but only as tokens: never
    // renamed into or from another entry (the askpass would hand a token copied into `host:<id>:password` to a server), and
    // only with the exact prefix and a simple id.
    assert!(matches!(crate::encbackup::classify("claude-token:a-1"), Some(crate::encbackup::SecretClass::Token { .. })));
    for key in ["claude-token:host:h1:password", "host:h1:password:claude-token", "CLAUDE-TOKEN:a-1", "claude-token:"] {
        assert!(!matches!(crate::encbackup::classify(key), Some(crate::encbackup::SecretClass::Host { .. })), "{key}");
        assert!(!matches!(crate::encbackup::classify(key), Some(crate::encbackup::SecretClass::Token { .. })), "{key}");
    }
    assert!(!crate::encbackup::compatible("claude-token:a-1", "host:h1:password"));
    assert!(!crate::encbackup::compatible("host:h1:password", "claude-token:a-1"));
    assert!(crate::encbackup::compatible("claude-token:a-1", "claude-token:a-2"));
    assert!(crate::encbackup::classify("host:h1:password").is_some(), "the allowlist itself still works");
}

// ---------- keep alive (tmux) ----------

const NAME: &str = "orch-ab12cd34";

fn keep(fresh: bool) -> RemoteClaude {
    RemoteClaude { tmux: Some(NAME.into()), fresh, ..rc("~/app") }
}

#[test]
fn the_keep_alive_script_reattaches_without_a_handshake_and_reports_its_account() {
    let remote = remote_command(&keep(false), NONCE).unwrap();
    assert_eq!(remote.matches('\'').count(), 2, "one word for the login shell");
    // No history expansion characters: csh/tcsh expand `!` even inside single quotes.
    assert!(!remote.contains('!'), "no history expansion characters");
    assert!(!remote.contains(&ready_marker(NONCE)), "the command line never holds the whole marker");
    assert!(remote.starts_with("sh -c 'stty -echo 2>/dev/null; mesg n 2>/dev/null; command -v tmux"), "{remote}");
    // Every tmux call is on Orchestra's own server without the user's config, with a quoted exact target.
    let calls = remote.matches("tmux ").count() - remote.matches("tmux -L orchestra -f /dev/null ").count();
    assert_eq!(calls, 4, "only `command -v tmux` and the three words in messages are not tmux calls: {remote}");
    assert!(!remote.contains("-t =orch-") && !remote.contains("-t orch-"), "targets are quoted exact names: {remote}");
    let at = |needle: &str| remote.find(needle).unwrap_or_else(|| panic!("missing {needle}: {remote}"));
    let tm = "tmux -L orchestra -f /dev/null";
    // A ready session: the report (with THIS nonce) and no handshake; it is the first thing on that path.
    let ready = at(&format!("if [ \"$({tm} show-environment -t \"=orch-ab12cd34\" ORCHESTRA_READY 2>/dev/null)\" = ORCHESTRA_READY=1 ]; then "));
    let report = at(&format!("printf \"\\033]7503;%s;%s\\007\" \"{NONCE}\" \"$A\";"));
    // Otherwise: "created" (opens the gated watch), leftovers ended, then the new session with the handshake inside.
    let created = at(&format!("else printf \"\\033]7503;%s;created\\007\" \"{NONCE}\";"));
    let kill = at(&format!("{tm} kill-session -t \"=orch-ab12cd34\" >/dev/null 2>&1; S="));
    // The history size is set in the same tmux call, before the session (and its pane) exists, on Orchestra's server only.
    let create = at(&format!(
        "{tm} start-server \";\" set-option -g history-limit 50000 \";\" new-session -d -s orch-ab12cd34 -e \"S=$S\" \"$R\""
    ));
    assert!(remote.contains(&format!("{tm} set-option -t \"=orch-ab12cd34:\" mouse on")), "{remote}");
    assert!(ready < report && report < created && created < kill && kill < create);
    assert!(remote.contains("else R=\"exec sh -c \\\"\\$S\\\"\""), "no `eval` under a fish default-shell: {remote}");
    // The account mark is the id from the token entry name, never the token; set when the session is created.
    assert!(remote.contains(&format!("{tm} set-environment -t \"=orch-ab12cd34\" ORCHESTRA_ACCOUNT a-1 ")), "{remote}");
    // The conversation it was started with (the checked UUID), for "Kept-alive sessions…"; set with the account, after create.
    let conv = at(&format!("{tm} set-environment -t \"=orch-ab12cd34\" ORCHESTRA_SESSION "));
    assert!(create < conv, "{remote}");
    assert!(remote[conv..].starts_with(&format!("{tm} set-environment -t \"=orch-ab12cd34\" ORCHESTRA_SESSION {SID} ")), "{remote}");
    assert!(remote.contains(&format!("{tm} set-option -t \"=orch-ab12cd34:\" allow-passthrough on")), "options need a pane target: {remote}");
    assert!(remote.contains(&format!("{tm} set-option -t \"=orch-ab12cd34:\" status off")), "{remote}");
    assert!(remote.ends_with(&format!("{tm} attach-session -t \"=orch-ab12cd34\"; {tm} has-session -t \"=orch-ab12cd34\" 2>/dev/null && exit 3; exit 0'")), "{remote}");
    assert!(!remote.contains(CANARY));
    // Inside the window (escaped once more for the outer double quotes): S is dropped, failures leave the message on screen,
    // and the session becomes "ready" only after the token arrived.
    assert!(remote.contains("unset S; tmux -L orchestra -f /dev/null set-environment -t \\\"=orch-ab12cd34\\\" -u S"), "{remote}");
    assert!(remote.contains("sleep 8; exit 127"), "{remote}");
    let got = remote.find("did not reach the server").unwrap();
    let ready_mark = remote.find("ORCHESTRA_READY 1").unwrap();
    assert!(got < ready_mark, "ready only after the token");
}

#[test]
fn the_report_needs_this_nonce_and_disarms_the_watch() {
    let mut w = MarkerWatch::new(NONCE);
    // Another nonce, or not our OSC: nothing.
    assert_eq!(w.feed(b"\x1b]7503;ffffffffffffffffffffffffffffffff;ORCHESTRA_ACCOUNT=acc-x\x07"), Hit::None);
    assert_eq!(w.feed(b"\x1b]0;title 7503;0123\x07"), Hit::None);
    // Ours, split across reads, ST-terminated.
    assert_eq!(w.feed(b"\x1b]7503;0123456789abcdef0123456789abcdef;ORCHESTRA_"), Hit::None);
    assert_eq!(w.feed(b"ACCOUNT=acc-b\x1b\\"), Hit::Report(Some("acc-b".into())));
    // Fired: a ready marker afterwards (a reattached Claude printing it, a forged one) sends nothing.
    assert_eq!(w.feed(format!("ORCH-{NONCE}").as_bytes()), Hit::None);
    // Unknown or malformed account: a report all the same (it disarms), with no account.
    for body in ["", "-ORCHESTRA_ACCOUNT", "ORCHESTRA_ACCOUNT=a b", "acc-b", "ORCHESTRA_ACCOUNT=../x"] {
        let mut w = MarkerWatch::new(NONCE);
        assert_eq!(w.feed(format!("\x1b]7503;{NONCE};{body}\x07").as_bytes()), Hit::Report(None), "{body}");
    }
}

#[test]
fn ending_a_session_has_no_terminal_no_token_and_a_known_host_key() {
    let mut sp = spec("ssh", &["-p", "2222", "dev@h"]);
    sp.remote_claude = Some(keep(false));
    let a = end_args(&sp).unwrap();
    assert_eq!(&a[..5], &["-o", "StrictHostKeyChecking=yes", "-T", "-p", "2222"], "{a:?}");
    assert_eq!(a.last().unwrap(), "sh -c 'tmux -L orchestra -f /dev/null kill-session -t \"=orch-ab12cd34\" 2>/dev/null; exit 0'");
    let mut no_secret = sp.clone();
    no_secret.env.clear();
    assert_eq!(&end_args(&no_secret).unwrap()[..2], &["-o", "BatchMode=yes"], "nothing can prompt without a saved secret");
    sp.remote_claude = Some(rc("~"));
    assert!(end_args(&sp).is_err(), "only kept-alive panes");
}

#[test]
fn a_kept_alive_watch_only_sends_after_its_created_report() {
    // Report lost (or a forged ready marker before it): nothing is ever sent.
    let mut w = MarkerWatch::new_keep_alive(NONCE);
    assert_eq!(w.feed(format!("ORCH-{NONCE}").as_bytes()), Hit::None);
    assert!(!w.take_created());
    // "created" with another nonce: still closed.
    assert_eq!(w.feed(b"\x1b]7503;ffffffffffffffffffffffffffffffff;created\x07"), Hit::None);
    assert_eq!(w.feed(format!("ORCH-{NONCE}").as_bytes()), Hit::None);
    // Ours, and the ready marker in the same read: both count.
    assert_eq!(w.feed(format!("\x1b]7503;{NONCE};created\x07\r\nORCH-{NONCE}").as_bytes()), Hit::Ready);
    assert!(w.take_created());
    assert!(!w.take_created(), "taken once");
    // A plain (not kept-alive) watch ignores "created".
    let mut p = MarkerWatch::new(NONCE);
    assert_eq!(p.feed(format!("\x1b]7503;{NONCE};created\x07").as_bytes()), Hit::None);
    assert!(!p.take_created());
}


// ---------- session options (claude arguments, server's own login, agent variables) ----------

fn sv(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

#[test]
fn claude_arguments_are_flags_from_an_allowlist() {
    assert!(validate_claude_args(&sv(&["--dangerously-skip-permissions", "--model=opus", "-d", "--add-dir=/srv/app", "--allowedTools=Read,Grep"])).is_ok());
    assert!(validate_claude_args(&[]).is_ok());
    // A bare word is a subcommand or a prompt sent again on every restart.
    for a in ["update", "setup-token", "mcp", "opus", "/review", "@/etc/passwd"] {
        assert!(validate_claude_args(&sv(&[a])).is_err(), "{a}");
    }
    // Nothing a shell reads inside double quotes, no space, no glob, no tilde, no non-ASCII.
    for a in ["--x=$(id)", "--x=`id`", "--x=a\"b", "--x=a'b", "--x=a\\b", "--x=a!b", "--x=a b", "--x=*", "--x=~", "--x=é", "--x=a;b", "--x=\n"] {
        assert!(validate_claude_args(&sv(&[a])).is_err(), "{a}");
    }
    // Flags Orchestra manages, also with a value; groups and attached values of short flags.
    for a in ["--resume", "--resume=x", "-r", "--continue", "-c", "--session-id=x", "--fork-session", "-p", "--print", "--settings=x", "--",
        "--worktree", "-w", "--bare", "--no-session-persistence", "--environment=e", "--output-format=json", "-pc", "-rabc", "-", "-d=x"] {
        assert!(validate_claude_args(&sv(&[a])).is_err(), "{a}");
    }
    assert!(validate_claude_args(&vec!["-d".to_string(); 33]).is_err(), "33 arguments");
    assert!(validate_claude_args(&sv(&[&format!("--x={}", "a".repeat(200))])).is_err(), "too long");
}

#[test]
fn the_arguments_go_after_the_conversation_ones_each_in_quotes() {
    let mut r = rc("~");
    r.args = sv(&["--model=opus", "--dangerously-skip-permissions"]);
    let s = inner_of(&remote_command(&r, NONCE).unwrap());
    assert!(s.ends_with(&format!(
        "then CLAUDE_CODE_OAUTH_TOKEN=\"$T\" exec \"$CL\" --resume={SID} \"--model=opus\" \"--dangerously-skip-permissions\"; else CLAUDE_CODE_OAUTH_TOKEN=\"$T\" exec \"$CL\" --session-id {SID} \"--model=opus\" \"--dangerously-skip-permissions\"; fi"
    )), "{s}");
    r.args = sv(&["--model", "opus"]);
    assert!(remote_command(&r, NONCE).is_err(), "Rust checks again whatever the frontend sent");
}

#[test]
fn the_server_login_is_explicit_and_carries_no_token() {
    let yes = |_: &str| true;
    let mut sp = spec("ssh", &["dev@h"]);
    let r = sp.remote_claude.as_mut().unwrap();
    r.token_key = None;
    // Refused twice over: by `launch` itself (before anything else is built) and by `remote_command`.
    let err = launch(sp.clone(), true, &yes).err().expect("a spec that merely lacks a token entry is refused");
    assert!(err.contains("either an account token or the server's own login"), "{err}");
    let mut neither = rc("~");
    neither.token_key = None;
    assert!(remote_command(&neither, NONCE).is_err(), "remote_command refuses neither too");
    sp.remote_claude.as_mut().unwrap().server_login = true;
    let asked = std::cell::Cell::new(false);
    let ask = |_: &str| {
        asked.set(true);
        false
    };
    let (out, hs) = launch(sp.clone(), true, &ask).unwrap();
    assert!(!asked.get(), "the vault is not looked at");
    assert_eq!(hs.unwrap().token_key, None);
    let s = inner_of(out.args.last().unwrap());
    assert!(!s.contains("CLAUDE_CODE_OAUTH_TOKEN"), "{s}");
    assert!(s.contains("orchestra: delivering the agent settings"), "{s}");
    assert!(s.contains("T=; [ -n \"$D\" ] ||"), "a token that arrives anyway is dropped, and the end line is required: {s}");
    assert!(s.ends_with(&format!("then exec \"$CL\" --resume={SID}; else exec \"$CL\" --session-id {SID}; fi")), "{s}");
    // Both at once, or the server login without the setting: refused.
    let mut both = sp.clone();
    both.remote_claude.as_mut().unwrap().token_key = Some("claude-token:a-1".into());
    assert!(launch(both, true, &yes).is_err());
    assert!(launch(sp, false, &yes).is_err(), "the same opt-in as token launches");
    // A token launch still dies on an empty token.
    let t = inner_of(&remote_command(&rc("~"), NONCE).unwrap());
    assert!(t.contains("[ -n \"$T\" ] || { echo \"orchestra: the account token did not reach the server.\""), "{t}");
}

#[test]
fn a_kept_alive_server_login_is_marked_and_reported_as_such() {
    let mut r = keep(false);
    r.token_key = None;
    r.server_login = true;
    let remote = remote_command(&r, NONCE).unwrap();
    assert!(remote.contains("set-environment -t \"=orch-ab12cd34\" ORCHESTRA_ACCOUNT @server "), "{remote}");
    let mut w = MarkerWatch::new(NONCE);
    assert_eq!(w.feed(format!("\x1b]7503;{NONCE};ORCHESTRA_ACCOUNT=@server\x07").as_bytes()), Hit::Report(Some(SERVER_LOGIN.into())));
    let mut w = MarkerWatch::new(NONCE);
    assert_eq!(w.feed(format!("\x1b]7503;{NONCE};ORCHESTRA_ACCOUNT=@evil\x07").as_bytes()), Hit::Report(None));
}

#[test]
fn agent_variables_are_checked_and_never_on_the_command_line() {
    let ok = vec![("F2_ONE".to_string(), "a b $(id) `x` 'q' \"d\"".to_string()), ("ANTHROPIC_MODEL".into(), "opus".into())];
    assert!(validate_remote_env(&ok, true).is_ok());
    let bad_names = ["PATH", "path", "LD_PRELOAD", "CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_CONFIG_DIR", "BASH_ENV", "ENV", "IFS", "UID",
        "NODE_OPTIONS", "ORCHESTRA_X", "TMUX", "SSH_AUTH_SOCK", "HISTFILE", "ZDOTDIR", "T", "CL", "R", "K", "1X", "A-B", "", "É"];
    for k in bad_names {
        assert!(validate_remote_env(&[(k.to_string(), "v".to_string())], false).is_err(), "{k}");
    }
    // Another credential only matters next to an account token.
    let key = vec![("ANTHROPIC_API_KEY".to_string(), "x".to_string())];
    assert!(validate_remote_env(&key, true).is_err());
    assert!(validate_remote_env(&key, false).is_ok());
    // Values: printable ASCII only (Ctrl+C, erase, end of file act on the tty), and short lines.
    for v in ["a\u{3}b", "a\rb", "a\nb", "a\u{7f}", "é", "a\tb"] {
        assert!(validate_remote_env(&[("F2".to_string(), v.to_string())], false).is_err(), "{v:?}");
    }
    assert!(validate_remote_env(&[("F2".to_string(), "x".repeat(900))], false).is_ok());
    assert!(validate_remote_env(&[("F2".to_string(), "x".repeat(1000))], false).is_err(), "a line a BSD tty would cut");
    let dup = vec![("F2".to_string(), "a".to_string()), ("f2".to_string(), "b".to_string())];
    assert!(validate_remote_env(&dup, false).is_err());
    let many: Vec<(String, String)> = (0..65).map(|i| (format!("V{i}"), "x".to_string())).collect();
    assert!(validate_remote_env(&many, false).is_err());
    // A launch with a bad variable is refused before anything runs; a good one keeps them in the handshake only.
    let yes = |_: &str| true;
    let mut sp = spec("ssh", &["dev@h"]);
    sp.remote_claude.as_mut().unwrap().env = vec![("PATH".into(), "/tmp/evil".into())];
    assert!(launch(sp.clone(), true, &yes).is_err());
    sp.remote_claude.as_mut().unwrap().env = vec![("F2_SECRETISH".into(), "value-canary-123".into())];
    let (out, hs) = launch(sp, true, &yes).unwrap();
    assert!(!format!("{:?} {:?}", out.args, out.env).contains("value-canary-123"), "never on the command line");
    assert_eq!(hs.unwrap().env, vec![("F2_SECRETISH".to_string(), "value-canary-123".to_string())]);
}

#[test]
fn the_payload_sends_the_variables_then_the_token_then_the_end() {
    let env = vec![("A1".to_string(), "x=y".to_string()), ("B2".to_string(), "z".to_string())];
    assert_eq!(handshake_payload(NONCE, Some(CANARY), &env), format!("\r{NONCE}:E:A1=x=y\r{NONCE}:E:B2=z\r{NONCE}:T:{CANARY}\r{NONCE}.\r"));
    assert_eq!(handshake_payload(NONCE, None, &env), format!("\r{NONCE}:E:A1=x=y\r{NONCE}:E:B2=z\r{NONCE}.\r"));
}

#[test]
fn the_variables_are_collected_then_exported_only_right_before_exec() {
    let s = inner_of(&remote_command(&rc("~"), NONCE).unwrap());
    let at = |needle: &str| s.find(needle).unwrap_or_else(|| panic!("missing {needle}: {s}"));
    // Collected as words while reading (nothing exported), name-checked again, exported after the token check, then exec.
    assert!(s.contains(&format!("{NONCE}:E:*) set -- \"$@\" \"${{L#{NONCE}:E:}}\";;")), "{s}");
    let check = at("[ -n \"$T\" ] ||");
    let export = at("[ -n \"$K\" ] && export \"$K=${W#*=}\"; done");
    assert!(!s.contains('!'), "no history expansion characters (csh/tcsh): {s}");
    let exec = at("if [ -n \"$R\" ]; then");
    assert!(check < export && export < exec, "{s}");
    assert!(!s[export..exec].contains("stty") && !s[export..exec].contains("tmux"), "nothing else runs with them: {s}");
}
