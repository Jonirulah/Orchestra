use super::*;

const NONCE: &str = "0123456789abcdef0123456789abcdef";
const SID: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";
/// Dummy token used as a canary: it must never appear in anything built for `ssh` or the server.
const CANARY: &str = "sk-ant-oat01-CANARYdummyTOKENnotREAL_0123456789";

fn rc(cwd: &str) -> RemoteClaude {
    RemoteClaude { token_key: "claude-token:a-1".into(), cwd: cwd.into(), session_id: SID.into() }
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
    assert!(at("cd ~/\"apps/x\" || exit 1;") < marker);
    assert!(at("command find") < marker, "the transcript lookup runs before the token exists");
    assert!(s.contains("type -P claude"), "an alias or a function is not claude: {s}");
    // Echo off right before the marker, and no marker if it cannot be turned off.
    let stty = at("stty -echo 2>/dev/null || {");
    assert!(stty < marker && s[stty..marker].contains("exit 1"), "fail closed when echo cannot be turned off");
    assert!(s.contains(&format!("{NONCE}:T:*) T=\"${{L#{NONCE}:T:}}\";;")), "{s}");
    assert!(s.contains(&format!("{NONCE}.) break;;")), "{s}");
    // The token goes only into the environment of the exec'd claude: never `export`ed, nothing runs after it.
    assert!(!s.contains("export "), "{s}");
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
    assert_eq!(handshake_payload(NONCE, CANARY), format!("\r{NONCE}:T:{CANARY}\r{NONCE}.\r"));
}

// ---------- MarkerWatch ----------

#[test]
fn the_marker_fires_once_even_split_wrapped_and_painted() {
    let mut w = MarkerWatch::new(NONCE);
    assert!(!w.feed(b"\x1b[2J\x1b[Horchestra: delivering...\r\nORCH-0123456789"));
    // Wrapped in a narrow pane: ConPTY moves the cursor and breaks the line in the middle; an OSC title in between.
    assert!(!w.feed(b"abcdef\x1b[3;1H\x1b]0;title\x07012345\r\n6789ab"));
    assert!(w.feed(b"cdef\x1b[0m"));
    assert!(!w.feed(b"ORCH-0123456789abcdef0123456789abcdef"), "fires once: a later repaint sends nothing");
}

#[test]
fn only_the_exact_marker_fires() {
    let mut w = MarkerWatch::new(NONCE);
    // The command line pieces (as `ssh -v` "Sending command" or an xtrace would show them), another nonce, a prefix: nothing.
    assert!(!w.feed(b"printf ... \"ORCH-\" \"0123456789abcdef0123456789abcdef\""));
    assert!(!w.feed(b"debug1: Sending command: sh -c 'S=\"...\\\"ORCH-\\\" \\\"0123456789abcdef0123456789abcdef\\\"'"));
    assert!(!w.feed(b"+ printf 'orchestra: ...%s%s' ORCH- 0123456789abcdef0123456789abcdef"));
    assert!(!w.feed(b"ORCH-ffffffffffffffffffffffffffffffff"));
    assert!(!w.feed(b"ORCH-0123456789abcdef0123456789abcde"));
    assert!(!w.feed(b"0123456789abcdef0123456789abcdef"));
    // Charset selection (`ESC ( B`, sent by tmux and others) leaves nothing behind.
    assert!(!w.feed(b"\x1b(BORCH-0123456789abcdef0123456789abcde"));
    assert!(w.feed(b"\x1b(Bf"), "ESC ( B in the middle of the marker");
    let mut w = MarkerWatch::new(NONCE);
    // A sequence cut between two reads hides nothing and invents nothing.
    assert!(!w.feed(b"\x1b["));
    assert!(w.feed(b"31mORCH-0123456789abcdef0123456789abcdef"));
}

#[test]
fn the_tail_stays_bounded() {
    let mut w = MarkerWatch::new(NONCE);
    for _ in 0..100 {
        w.feed(&[b'a'; 1000]);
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
    s.remote_claude.as_mut().unwrap().token_key = "host:h-1:password".into();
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
    assert_eq!(hs_a.token_key, "claude-token:a-1");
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
fn encrypted_backup_never_carries_an_account_token() {
    // The encrypted backup's allowlist (encbackup.rs) must keep `claude-token:` entries out: they are never exported,
    // read or written, and cannot be renamed into an allowlisted entry on import.
    for key in ["claude-token:a-1", "claude-token:host:h1:password", "host:h1:password:claude-token"] {
        assert!(crate::encbackup::classify(key).is_none(), "{key}");
    }
    assert!(!crate::encbackup::compatible("claude-token:a-1", "host:h1:password"));
    assert!(crate::encbackup::classify("host:h1:password").is_some(), "the allowlist itself still works");
}
