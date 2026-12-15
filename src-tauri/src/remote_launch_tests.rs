use super::*;

const NONCE: &str = "0123456789abcdef0123456789abcdef";
const SID: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";
/// Dummy token used as a canary: it must never appear in anything built for `ssh` or the server.
const CANARY: &str = "sk-ant-oat01-CANARYdummyTOKENnotREAL_0123456789";

fn rc(cwd: &str) -> RemoteClaude {
    RemoteClaude {
        token_key: Some("claude-token:a-1".into()),
        server_login: false,
        login_account: None,
        agent: None,
        agent_session: None,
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
    assert_eq!(*handshake_payload(NONCE, Some(CANARY), &[]), format!("\r{NONCE}:T:{CANARY}\r{NONCE}.\r"));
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
    let report = at(&format!("printf \"\\033]7503;%s;%s;%s\\007\" \"{NONCE}\" \"$A\" \"$M\";"));
    // Otherwise: leftovers ended (and confirmed gone), then "created" (opens the gated watch), then the new session with the
    // handshake inside.
    let kill = at(&format!("else {tm} kill-session -t \"=orch-ab12cd34\" >/dev/null 2>&1; {{ Z=1; for"));
    let created = at(&format!("needed).\"; exit 1; }}; printf \"\\033]7503;%s;created\\007\" \"{NONCE}\"; "));
    // The history size is set in the same tmux call, before the session (and its pane) exists, on Orchestra's server only.
    let create = at(&format!(
        "{tm} start-server \";\" set-option -g history-limit 50000 \";\" new-session -d -s orch-ab12cd34 -e \"S=$S\" \"$R\""
    ));
    assert!(remote.contains(&format!("{tm} set-option -t \"=orch-ab12cd34:\" mouse on")), "{remote}");
    assert!(ready < report && report < kill && kill < create && create < created);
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
    assert_eq!(w.feed(b"ACCOUNT=acc-b\x1b\\"), Hit::Report(Some("acc-b".into()), false));
    // Fired: a ready marker afterwards (a reattached Claude printing it, a forged one) sends nothing.
    assert_eq!(w.feed(format!("ORCH-{NONCE}").as_bytes()), Hit::None);
    // Unknown or malformed account: a report all the same (it disarms), with no account.
    for body in ["", "-ORCHESTRA_ACCOUNT", "ORCHESTRA_ACCOUNT=a b", "acc-b", "ORCHESTRA_ACCOUNT=../x"] {
        let mut w = MarkerWatch::new(NONCE);
        assert_eq!(w.feed(format!("\x1b]7503;{NONCE};{body}\x07").as_bytes()), Hit::Report(None, false), "{body}");
    }
}

/// The end command's exit code says whether the session is gone. Runs the inner script in a real `sh` with `tmux` replaced by a
/// shell function that plays each outcome (Git's `sh` on Windows); skipped where there is no `sh`.
#[test]
fn ending_a_session_reports_failure_unless_it_is_gone() {
    let cmd = end_command("orch-ab12cd34").unwrap();
    let inner = cmd.strip_prefix("sh -c '").and_then(|c| c.strip_suffix('\'')).expect("sh -c '…'");
    assert!(!inner.contains('\''), "the script sits inside single quotes");
    // `tmux -L orchestra -f /dev/null <verb> …`: the verb is $5. KILL / HAS = their exit codes, MSG = what has-session prints.
    let fake = "tmux() { case \"$5\" in kill-session) return \"$KILL\";; has-session) [ -n \"$MSG\" ] && echo \"$MSG\" >&2; return \"$HAS\";; esac; return 9; }; ";
    let run = |kill: u8, has: u8, msg: &str, notmux: bool| -> Option<i32> {
        let script = if notmux { format!("PATH=/nonexistent; {inner}") } else { format!("{fake}{inner}") };
        let out = std::process::Command::new("sh").arg("-c").arg(&script).env("KILL", kill.to_string()).env("HAS", has.to_string()).env("MSG", msg).output().ok()?;
        out.status.code()
    };
    let Some(ended) = run(0, 0, "", false) else {
        // CI (Windows with Git's sh) must run it: a skip there would hide a regression.
        assert!(std::env::var_os("CI").is_none(), "sh is needed on CI");
        eprintln!("no sh here: skipped");
        return;
    };
    assert_eq!(ended, 0, "tmux ended it");
    let absent = Some(END_ABSENT);
    assert_eq!(run(1, 1, "can't find session: orch-ab12cd34", false), absent, "already gone");
    assert_eq!(run(1, 1, "session not found: orch-ab12cd34", false), absent, "already gone (older tmux)");
    assert_eq!(run(1, 1, "no server running on /tmp/tmux-1000/orchestra", false), absent, "no Orchestra tmux server");
    assert_eq!(run(1, 1, "error connecting to /tmp/tmux-1000/orchestra (No such file or directory)", false), absent, "no socket");
    assert_eq!(run(1, 0, "", false), Some(1), "the session is still there");
    assert_eq!(run(1, 1, "error connecting to /tmp/tmux-1000/orchestra (Permission denied)", false), Some(1), "a socket it may not open");
    assert_eq!(run(1, 1, "", false), Some(1), "an error with no words");
    assert_eq!(run(1, 1, "lost server", false), Some(1), "an error tmux words differently");
    assert_eq!(run(1, 1, "", true), absent, "no tmux on this PATH: the launch could not have made a session");
}

#[test]
fn the_end_outcome_comes_from_the_exit_code() {
    assert_eq!(end_outcome(Some(0)), EndOutcome::Ended);
    assert_eq!(end_outcome(Some(END_ABSENT)), EndOutcome::Absent);
    assert_eq!(end_outcome(Some(255)), EndOutcome::Unreachable, "ssh's own failure: nothing is known about the session");
    for c in [Some(1), Some(2), Some(127), None] {
        assert_eq!(end_outcome(c), EndOutcome::Failed, "{c:?}");
    }
    assert_eq!(serde_json::to_string(&EndOutcome::Unreachable).unwrap(), "\"unreachable\"", "the frontend's strings");
}

/// A fresh launch (an account switch) starts a new session only once the old one is known to be gone: when tmux could not end it
/// (still there, or an answer it can't read), the script stops before reattaching or creating anything. Same real-`sh` play as
/// above, on the fresh part of the keep-alive script.
#[test]
fn a_fresh_launch_never_goes_on_while_the_old_session_may_still_run() {
    let remote = remote_command(&keep(true), NONCE).unwrap();
    let tm = "tmux -L orchestra -f /dev/null";
    let start = remote.find(&format!("{tm} kill-session -t \"=orch-ab12cd34\" >/dev/null 2>&1; {{ Z=1; for")).expect("the fresh kill comes first");
    let ready = remote.find("G=$(").unwrap();
    assert!(start < ready, "checked before anything reads or reattaches the session: {remote}");
    let plain = remote_command(&keep(false), NONCE).unwrap();
    assert!(!plain[..plain.find("G=$(").unwrap()].contains("kill-session"), "only a fresh launch ends the session before reattaching");
    let part = &remote[start..ready];
    assert!(part.ends_with("exit 1; }; "), "{part}");
    let fake = "tmux() { case \"$5\" in kill-session) return \"$KILL\";; has-session) [ -n \"$MSG\" ] && echo \"$MSG\" >&2; return \"$HAS\";; esac; return 9; }; ";
    let run = |kill: u8, has: u8, msg: &str| -> Option<i32> {
        let script = format!("{fake}{part}exit 7");
        let out = std::process::Command::new("sh").arg("-c").arg(&script).env("KILL", kill.to_string()).env("HAS", has.to_string()).env("MSG", msg).output().ok()?;
        out.status.code()
    };
    let Some(gone) = run(0, 1, "can't find session: orch-ab12cd34") else {
        assert!(std::env::var_os("CI").is_none(), "sh is needed on CI");
        eprintln!("no sh here: skipped");
        return;
    };
    assert_eq!(gone, 7, "ended: the launch goes on");
    assert_eq!(run(1, 1, "no server running on /tmp/tmux-1000/orchestra"), Some(7), "nothing to end");
    assert_eq!(run(1, 0, ""), Some(1), "still there: stops");
    assert_eq!(run(0, 0, ""), Some(1), "kill said yes but the session is still there: stops");
    assert_eq!(run(1, 1, "error connecting to /tmp/tmux-1000/orchestra (Permission denied)"), Some(1), "can't tell: stops");
    assert_eq!(run(1, 1, "lost server"), Some(1), "can't tell: stops");
    // The tmux server shutting down right after the kill: asked again, and the next answer ("no server") lets it go on.
    // (`$(…)` is a subshell: the first answer is remembered in a file.)
    let mark = std::env::temp_dir().join(format!("orch-flaky-{}", std::process::id()));
    let _ = std::fs::remove_file(&mark);
    let flaky = "tmux() { case \"$5\" in kill-session) return 0;; has-session) if [ -e \"$F\" ]; then echo 'no server running on /tmp/x' >&2; else : > \"$F\"; echo 'server exited unexpectedly' >&2; fi; return 1;; esac; return 9; }; ";
    let out = std::process::Command::new("sh").arg("-c").arg(format!("{flaky}{part}exit 7")).env("F", &mark).output().unwrap();
    let _ = std::fs::remove_file(&mark);
    assert_eq!(out.status.code(), Some(7), "a transient answer is asked again");
}

#[test]
fn ending_a_session_has_no_terminal_no_token_and_a_known_host_key() {
    let mut sp = spec("ssh", &["-p", "2222", "dev@h"]);
    sp.remote_claude = Some(keep(false));
    let a = end_args(&sp).unwrap();
    assert_eq!(&a[..5], &["-o", "StrictHostKeyChecking=yes", "-T", "-p", "2222"], "{a:?}");
    assert_eq!(a.last().unwrap(), &end_command("orch-ab12cd34").unwrap());
    assert!(a.last().unwrap().contains("kill-session -t \"=orch-ab12cd34\""), "{a:?}");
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


/// Feeds `stream` cut at the given points; returns every hit and whether `created` was seen.
fn feed_cut(stream: &[u8], cuts: &[usize], keep_alive: bool) -> (Vec<Hit>, bool) {
    let mut w = if keep_alive { MarkerWatch::new_keep_alive(NONCE) } else { MarkerWatch::new(NONCE) };
    let (mut hits, mut created, mut at) = (Vec::new(), false, 0);
    for &c in cuts.iter().chain([stream.len()].iter()) {
        let h = w.feed(&stream[at..c]);
        created |= w.take_created();
        if h != Hit::None {
            hits.push(h);
        }
        at = c;
    }
    (hits, created)
}

#[test]
fn the_watch_gives_the_same_answer_however_the_output_is_cut_or_merged() {
    // The reader feeds the watch every raw ConPTY read; how reads are cut depends on timing, and the output delivery merges
    // them for the window only. Whatever the cut (one read, any two pieces, byte by byte) the answer must be the same.
    let kept = format!(
        "\x1b[2Jdecoy ORCH-ffffffffffffffffffffffffffffffff\x1b]0;t\x07\x1b]7503;{NONCE};created\x07\r\n\x1b[31mORCH-{NONCE}\x1b[0m\r\nORCH-{NONCE}"
    );
    let report = format!("\x1b(Bwelcome\x1b]7503;{NONCE};ORCHESTRA_ACCOUNT=acc-b\x07\r\nORCH-{NONCE}");
    for (stream, keep_alive, want, want_created) in [
        (kept.as_bytes(), true, Hit::Ready, true),
        (report.as_bytes(), false, Hit::Report(Some("acc-b".into()), false), false),
    ] {
        let whole = feed_cut(stream, &[], keep_alive);
        assert_eq!(whole, (vec![want.clone()], want_created), "in one read");
        for i in 1..stream.len() {
            assert_eq!(feed_cut(stream, &[i], keep_alive), whole, "cut at byte {i}");
        }
        let bytes: Vec<usize> = (1..stream.len()).collect();
        assert_eq!(feed_cut(stream, &bytes, keep_alive), whole, "byte by byte");
    }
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
    assert!(err.contains("needs an account token, the server's own login or the account's login"), "{err}");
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
    assert_eq!(w.feed(format!("\x1b]7503;{NONCE};ORCHESTRA_ACCOUNT=@server\x07").as_bytes()), Hit::Report(Some(SERVER_LOGIN.into()), false));
    let mut w = MarkerWatch::new(NONCE);
    assert_eq!(w.feed(format!("\x1b]7503;{NONCE};ORCHESTRA_ACCOUNT=@evil\x07").as_bytes()), Hit::Report(None, false));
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
    assert_eq!(*handshake_payload(NONCE, Some(CANARY), &env), format!("\r{NONCE}:E:A1=x=y\r{NONCE}:E:B2=z\r{NONCE}:T:{CANARY}\r{NONCE}.\r"));
    assert_eq!(*handshake_payload(NONCE, None, &env), format!("\r{NONCE}:E:A1=x=y\r{NONCE}:E:B2=z\r{NONCE}.\r"));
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

// ---------- an account's own login on the server (plan F6.1) ----------

fn login(id: &str) -> RemoteClaude {
    RemoteClaude { token_key: None, login_account: Some(id.into()), ..rc("~/app") }
}

#[test]
fn exactly_one_sign_in_per_launch() {
    assert_eq!(credential(&rc("~")).unwrap(), Cred::Token("claude-token:a-1"));
    assert_eq!(credential(&login("acc-1")).unwrap(), Cred::Login("acc-1"));
    let server = RemoteClaude { token_key: None, server_login: true, ..rc("~") };
    assert_eq!(credential(&server).unwrap(), Cred::Server);
    // Two at once, none, or a bad account id: refused.
    let both = RemoteClaude { login_account: Some("acc-1".into()), ..rc("~") };
    assert!(credential(&both).is_err());
    let server_and_login = RemoteClaude { server_login: true, ..login("acc-1") };
    assert!(credential(&server_and_login).is_err());
    let none = RemoteClaude { token_key: None, ..rc("~") };
    assert!(credential(&none).is_err());
    for bad in ["", ".", "..", "../x", "a/b", "a b", "a\"b", "$HOME", "-x", "a;b", &"x".repeat(81)] {
        assert!(credential(&login(bad)).is_err(), "{bad:?}");
        assert!(remote_command(&login(bad), NONCE).is_err(), "{bad:?}");
    }
}

#[test]
fn an_own_login_runs_claude_in_the_account_folder_and_never_reads_the_vault() {
    let mut sp = spec("ssh", &["dev@h"]);
    *sp.remote_claude.as_mut().unwrap() = login("acc-1");
    let asked = std::cell::Cell::new(false);
    let ask = |_: &str| {
        asked.set(true);
        false
    };
    let (out, hs) = launch(sp, true, &ask).unwrap();
    assert!(!asked.get(), "the vault is not looked at");
    let hs = hs.unwrap();
    assert_eq!(hs.token_key, None);
    assert_eq!(hs.born, "acc-1");
    let s = inner_of(out.args.last().unwrap());
    assert!(!s.contains("CLAUDE_CODE_OAUTH_TOKEN="), "no token is ever exported: {s}");
    assert!(s.contains("O=\"$HOME/.orchestra/claude-accounts/acc-1\";"), "{s}");
    assert!(s.contains("T=; [ -n \"$D\" ] ||"), "no token is taken, the end line is required: {s}");
    assert!(s.ends_with(&format!(
        "then CLAUDE_CONFIG_DIR=\"$O\" exec \"$CL\" --resume={SID}; else CLAUDE_CONFIG_DIR=\"$O\" exec \"$CL\" --session-id {SID}; fi"
    )), "{s}");
    // The folder is prepared before the marker (a failure there never reaches the handshake), after the transcript lookup in the
    // shared projects, and refused when it is a link.
    let at = |needle: &str| s.find(needle).unwrap_or_else(|| panic!("missing {needle}: {s}"));
    assert!(at("R=; command find") < at("O=\"$HOME") && at("O=\"$HOME") < at("printf \"orchestra: delivering"), "{s}");
    assert!(s.contains("( umask 077; mkdir -p \"$O\" ) && chmod 700 \"$HOME/.orchestra\" \"$HOME/.orchestra/claude-accounts\" \"$O\" ||"), "{s}");
    assert!(s.contains("ln -s \"$C/projects\" \"$O/projects\""), "{s}");
    assert!(s.contains("ln -s \"$C/settings.json\" \"$O/settings.json\""), "{s}");
    assert!(s.contains("unset C;"), "{s}");
    assert!(!s.contains('!') && !s.contains('\''), "{s}");
}

#[test]
fn an_own_login_refuses_other_credentials_in_the_variables() {
    let mut sp = spec("ssh", &["dev@h"]);
    let mut r = login("acc-1");
    r.env = vec![("ANTHROPIC_API_KEY".into(), "x".into())];
    *sp.remote_claude.as_mut().unwrap() = r;
    assert!(launch(sp.clone(), true, &|_: &str| true).is_err());
    sp.remote_claude.as_mut().unwrap().env = vec![("O".into(), "/tmp/evil".into())];
    assert!(launch(sp, true, &|_: &str| true).is_err(), "the folder variable of the exec line is reserved");
}

#[test]
fn a_kept_alive_own_login_is_marked_with_its_account() {
    let r = RemoteClaude { tmux: Some(NAME.into()), ..login("acc-7") };
    let remote = remote_command(&r, NONCE).unwrap();
    assert!(remote.contains("set-environment -t \"=orch-ab12cd34\" ORCHESTRA_ACCOUNT acc-7 "), "{remote}");
    assert!(remote.contains("set-environment -t \"=orch-ab12cd34\" ORCHESTRA_SIGNIN login "), "{remote}");
    // A reattach reports how the session signs in; only a real account's `login` counts.
    assert!(remote.contains("ORCHESTRA_SIGNIN 2>/dev/null); printf \"\\033]7503;%s;%s;%s\\007\""), "{remote}");
    let rep = |body: &str| MarkerWatch::new(NONCE).feed(format!("\x1b]7503;{NONCE};{body}\x07").as_bytes());
    assert_eq!(rep("ORCHESTRA_ACCOUNT=acc-7;ORCHESTRA_SIGNIN=login"), Hit::Report(Some("acc-7".into()), true));
    assert_eq!(rep("ORCHESTRA_ACCOUNT=acc-7;ORCHESTRA_SIGNIN=token"), Hit::Report(Some("acc-7".into()), false));
    assert_eq!(rep("ORCHESTRA_ACCOUNT=acc-7;"), Hit::Report(Some("acc-7".into()), false), "an older session: no mark");
    assert_eq!(rep("ORCHESTRA_ACCOUNT=acc-7"), Hit::Report(Some("acc-7".into()), false));
    assert_eq!(rep("ORCHESTRA_ACCOUNT=@server;ORCHESTRA_SIGNIN=login"), Hit::Report(Some(SERVER_LOGIN.into()), false));
    assert_eq!(rep("ORCHESTRA_ACCOUNT=../x;ORCHESTRA_SIGNIN=login"), Hit::Report(None, false));
    let tok = remote_command(&keep(false), NONCE).unwrap();
    assert!(tok.contains("ORCHESTRA_SIGNIN token "), "{tok}");
}

/// Runs the login preparation in a real `sh` against a fake home. Unix only: Git Bash on Windows makes copies for `ln -s`, so
/// the links are checked there by hand on a Linux server (see the PR).
#[cfg(unix)]
#[test]
fn the_login_folder_links_projects_and_settings_and_writes_nothing_else() {
    let root = std::env::temp_dir().join(format!("orch-login-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let home = root.join("home");
    std::fs::create_dir_all(home.join(".claude/projects/-w")).unwrap();
    std::fs::create_dir_all(home.join("w")).unwrap();
    std::fs::write(home.join(".claude/settings.json"), "{\"statusLine\":1}").unwrap();
    let run = |h: &std::path::Path| {
        let script = format!("cd \"$HOME/w\" || exit 9; {}echo done", login_prep("acc-1", "exit"));
        let out = std::process::Command::new("sh").arg("-c").arg(&script).env("HOME", h).env_remove("CLAUDE_CONFIG_DIR").output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    assert!(run(&home).contains("done"));
    let o = home.join(".orchestra/claude-accounts/acc-1");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&o).unwrap().permissions().mode() & 0o777, 0o700);
    assert!(std::fs::symlink_metadata(o.join("projects")).unwrap().file_type().is_symlink());
    assert!(o.join("projects/-w").is_dir(), "projects is the shared one");
    assert_eq!(std::fs::read_to_string(o.join("settings.json")).unwrap(), "{\"statusLine\":1}");
    assert!(!o.join(".claude.json").exists(), "nothing is seeded: Claude's own first run asks for the login");
    // Again: fine. A real `projects` folder there (a Claude that recreated it): refused before the marker.
    assert!(run(&home).contains("done"));
    std::fs::remove_file(o.join("projects")).unwrap();
    std::fs::create_dir(o.join("projects")).unwrap();
    let out = run(&home);
    assert!(!out.contains("done") && out.contains("is not a link"), "{out}");
    // A symlinked parent is refused.
    let home2 = root.join("home2");
    std::fs::create_dir_all(home2.join("w")).unwrap();
    std::fs::create_dir_all(root.join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(root.join("elsewhere"), home2.join(".orchestra")).unwrap();
    let out = run(&home2);
    assert!(!out.contains("done") && out.contains("symbolic link"), "{out}");
    assert!(!root.join("elsewhere/claude-accounts").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_login_preparation_refuses_links_and_an_empty_home() {
    let s = login_prep("acc-1", "exit");
    assert!(s.starts_with("[ -n \"$HOME\" ] || {"), "{s}");
    assert!(s.contains("for O in \"$HOME/.orchestra\" \"$HOME/.orchestra/claude-accounts\" \"$HOME/.orchestra/claude-accounts/acc-1\"; do [ -L \"$O\" ] && {"), "{s}");
    assert!(s.contains("[ -L \"$O/projects\" ] || { echo \"orchestra: ~/.orchestra/claude-accounts/acc-1/projects is not a link"), "a real projects folder stops the launch: {s}");
    assert!(!s.contains("claude.json"), "nothing seeded: {s}");
    assert!(!s.contains('!') && !s.contains('\''), "{s}");
    // In login mode the server's own exported credentials can't win, and that happens before the variables are exported.
    let i = inner_of(&remote_command(&login("acc-1"), NONCE).unwrap());
    let unset = i.find("unset CLAUDE_CODE_OAUTH_TOKEN ANTHROPIC_API_KEY ANTHROPIC_AUTH_TOKEN;").expect(&i);
    assert!(unset < i.find("for W in").unwrap(), "{i}");
    let t = inner_of(&remote_command(&rc("~"), NONCE).unwrap());
    assert!(!t.contains("unset CLAUDE_CODE_OAUTH_TOKEN"), "{t}");
}

#[test]
fn signing_out_takes_only_an_account_id_and_never_follows_links() {
    assert!(logout_script("../x").is_none());
    assert!(logout_script("a b").is_none());
    assert!(logout_script("..").is_none());
    let s = logout_script("acc-1").unwrap();
    assert!(s.starts_with("[ -n \"$HOME\" ] || { echo orchestra:notours; exit 0; }\n"), "{s}");
    assert!(s.contains("\"$HOME/.orchestra/claude-accounts/acc-1\"; do if [ -L \"$O\" ]; then echo orchestra:notours"), "{s}");
    // Only this account's own-login sessions, only on Orchestra's tmux server, end before the logout.
    assert!(s.contains("[ \"$a\" = \"ORCHESTRA_ACCOUNT=acc-1\" ] && [ \"$m\" = \"ORCHESTRA_SIGNIN=login\" ]; then tmux -L orchestra -f /dev/null kill-session"), "{s}");
    assert!(!s.contains("tmux kill") && !s.contains("tmux ls"), "never the user's own tmux server: {s}");
    let at0 = |needle: &str| s.find(needle).unwrap();
    assert!(at0("kill-session") < at0("auth logout"), "{s}");
    assert!(s.contains("CLAUDE_CONFIG_DIR=\"$O\" \"$CL\" auth logout </dev/null"), "{s}");
    let at = |needle: &str| s.find(needle).unwrap_or_else(|| panic!("missing {needle}: {s}"));
    // The folder must not be a link; `projects` is removed as a link, and a real `projects` stops everything before `rm -rf`.
    assert!(at("then echo orchestra:notours; exit 0; fi; done") < at("rm -rf"));
    // A real `projects` is refused before anything else happens (no session ended, no logout).
    assert!(at("if [ -L \"$O/projects\" ]; then :; elif [ -e \"$O/projects\" ]; then echo orchestra:notours; exit 0; fi") < at("kill-session"), "{s}");
    assert!(at("if [ -L \"$O/projects\" ]; then rm -f \"$O/projects\"; fi") < at("rm -rf \"$O\""), "{s}");
    assert_eq!(parse_logout(b"orchestra:removed\n").unwrap(), Logout::Removed);
    assert_eq!(parse_logout(b"orchestra:nologout\norchestra:removed\n").unwrap(), Logout::RemovedNoLogout);
    assert_eq!(parse_logout(b"orchestra:nodir\n").unwrap(), Logout::Missing);
    assert_eq!(parse_logout(b"orchestra:notours\n").unwrap(), Logout::NotOurs);
    assert!(parse_logout(b"xx orchestra:removed\n").is_err(), "whole lines only");
    assert!(parse_logout(b"").is_err());
}
