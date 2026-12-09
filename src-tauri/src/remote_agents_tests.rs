use super::*;
use crate::remote_launch::{credential, launch, remote_command, RemoteClaude};

const NONCE: &str = "0123456789abcdef0123456789abcdef";
const SID: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";
const CODEX_ID: &str = "019a2b3c-4d5e-7f60-8a9b-0c1d2e3f4a5b";
const OC_ID: &str = "ses_e44d7f1b5ffeFIcchRtZuC7stv";

fn agent(a: RemoteAgent) -> RemoteClaude {
    RemoteClaude {
        token_key: None,
        server_login: true,
        login_account: None,
        agent: Some(a),
        agent_session: None,
        cwd: "~/app".into(),
        session_id: SID.into(),
        tmux: None,
        fresh: false,
        args: Vec::new(),
        env: Vec::new(),
    }
}

/// The inner script as the interactive shell sees it (outer double quotes undone).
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

fn sv(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

#[test]
fn an_agent_runs_only_with_its_own_login_on_the_server() {
    assert!(credential(&agent(RemoteAgent::Codex)).is_ok());
    let with_token = RemoteClaude { token_key: Some("claude-token:a-1".into()), server_login: false, ..agent(RemoteAgent::Codex) };
    assert!(credential(&with_token).is_err());
    let with_login = RemoteClaude { login_account: Some("a-1".into()), server_login: false, ..agent(RemoteAgent::Opencode) };
    assert!(credential(&with_login).is_err());
    let both = RemoteClaude { token_key: Some("claude-token:a-1".into()), ..agent(RemoteAgent::Codex) };
    assert!(credential(&both).is_err());
    assert!(remote_command(&with_token, NONCE).is_err());
}

#[test]
fn the_agent_name_is_an_enum() {
    assert!(serde_json::from_str::<RemoteAgent>("\"codex\"").is_ok());
    assert!(serde_json::from_str::<RemoteAgent>("\"opencode\"").is_ok());
    for bad in ["\"claude\"", "\"Codex\"", "\"codex; rm\"", "\"\""] {
        assert!(serde_json::from_str::<RemoteAgent>(bad).is_err(), "{bad}");
    }
}

#[test]
fn conversation_ids_are_checked_per_agent() {
    assert!(is_agent_session(RemoteAgent::Codex, CODEX_ID));
    assert!(!is_agent_session(RemoteAgent::Codex, OC_ID));
    assert!(!is_agent_session(RemoteAgent::Codex, &CODEX_ID.to_uppercase()));
    assert!(is_agent_session(RemoteAgent::Opencode, OC_ID));
    for bad in ["ses_", "ses_a", "ses_abc$(id)xyzzz", "ses_abc def12345", "xes_abcdefghijkl", CODEX_ID] {
        assert!(!is_agent_session(RemoteAgent::Opencode, bad), "{bad}");
    }
    let mut r = agent(RemoteAgent::Opencode);
    r.agent_session = Some(CODEX_ID.into());
    assert!(remote_command(&r, NONCE).is_err(), "a Codex id is not an opencode one");
    let mut c = RemoteClaude { agent: None, ..agent(RemoteAgent::Codex) };
    c.agent_session = Some(CODEX_ID.into());
    assert!(remote_command(&c, NONCE).is_err(), "Claude never takes an agent id");
}

#[test]
fn agent_arguments_are_flags_from_an_allowlist() {
    let ok = |a: RemoteAgent, v: &[&str]| validate_agent_args(a, &sv(v)).is_ok();
    assert!(ok(RemoteAgent::Codex, &["--model=gpt-5", "--search", "--dangerously-bypass-approvals-and-sandbox"]));
    assert!(ok(RemoteAgent::Opencode, &["--model=anthropic/claude", "--agent=build"]));
    for bad in [&["resume"][..], &["--last"], &["--no-daemon"], &["--cd=/x"], &["-C"], &["--config=x=1"], &["-c"], &["--profile=p"], &["--oss"], &["--remote=x"], &["exec"], &["--model", "gpt-5"], &["-mx"], &["--x=$(id)"], &["--x='a'"]] {
        assert!(!ok(RemoteAgent::Codex, bad), "{bad:?}");
    }
    for bad in [&["-c"][..], &["--continue"], &["-s"], &["--session=ses_x"], &["--fork"], &["--prompt=hi"], &["--port=1"], &["--hostname=0.0.0.0"], &["--mdns"], &["--cors=x"], &["run"]] {
        assert!(!ok(RemoteAgent::Opencode, bad), "{bad:?}");
    }
    let mut r = agent(RemoteAgent::Codex);
    r.args = sv(&["--config=shell=x"]);
    assert!(remote_command(&r, NONCE).is_err(), "Rust checks again at every launch");
    // Claude's own rules still apply to Claude panes (an agent flag that Claude reserves stays refused there).
    let mut c = RemoteClaude { agent: None, ..agent(RemoteAgent::Codex) };
    c.args = sv(&["--resume=x"]);
    assert!(remote_command(&c, NONCE).is_err());
}

#[test]
fn codex_starts_new_or_resumes_an_existing_rollout_without_a_daemon() {
    let s = inner_of(&remote_command(&agent(RemoteAgent::Codex), NONCE).unwrap());
    assert!(s.contains("CL=$(type -P codex 2>/dev/null || whence -p codex"), "{s}");
    assert!(!s.contains("claude") || !s.contains("type -P claude"), "{s}");
    assert!(!s.contains(".claude}/projects"), "no Claude transcript lookup: {s}");
    assert!(s.contains("\"$CL\" --help </dev/null 2>/dev/null | command grep -q -- --no-daemon && ND=--no-daemon;"), "{s}");
    assert!(s.ends_with("exec \"$CL\" $ND"), "{s}");
    assert!(!s.contains("CLAUDE_CODE_OAUTH_TOKEN=") && !s.contains("CLAUDE_CONFIG_DIR="), "{s}");
    let mut r = agent(RemoteAgent::Codex);
    r.agent_session = Some(CODEX_ID.into());
    r.args = sv(&["--model=gpt-5"]);
    let s = inner_of(&remote_command(&r, NONCE).unwrap());
    assert!(s.contains(&format!("-name \"rollout-*-{CODEX_ID}.jsonl\"")), "{s}");
    assert!(s.ends_with(&format!(
        "if [ -n \"$R\" ]; then exec \"$CL\" resume {CODEX_ID} $ND \"--model=gpt-5\"; else exec \"$CL\" $ND \"--model=gpt-5\"; fi"
    )), "{s}");
    assert!(!s.contains('\'') && !s.contains('!'), "{s}");
}

#[test]
fn opencode_starts_new_or_resumes_its_session() {
    let s = inner_of(&remote_command(&agent(RemoteAgent::Opencode), NONCE).unwrap());
    assert!(s.contains("type -P opencode"), "{s}");
    assert!(s.contains("$HOME/.opencode/bin"), "{s}");
    assert!(s.ends_with("exec \"$CL\""), "{s}");
    let mut r = agent(RemoteAgent::Opencode);
    r.agent_session = Some(OC_ID.into());
    assert!(inner_of(&remote_command(&r, NONCE).unwrap()).ends_with(&format!("exec \"$CL\" --session {OC_ID}")));
}

#[test]
fn agents_never_get_the_agent_variables_and_the_handshake_carries_nothing() {
    let mut sp = crate::pty::SpawnSpec {
        id: "t1".into(),
        program: "ssh".into(),
        args: sv(&["dev@h"]),
        cwd: None,
        env: Default::default(),
        cols: 80,
        rows: 24,
        remote_claude: Some(agent(RemoteAgent::Codex)),
    };
    let asked = std::cell::Cell::new(false);
    let ask = |_: &str| {
        asked.set(true);
        true
    };
    let (_, hs) = launch(sp.clone(), true, &ask).unwrap();
    assert!(!asked.get(), "the vault is never read");
    let hs = hs.unwrap();
    assert_eq!(hs.token_key, None);
    assert!(hs.env.is_empty());
    sp.remote_claude.as_mut().unwrap().env = vec![("OPENAI_API_KEY".into(), "x".into())];
    assert!(launch(sp, true, &ask).is_err(), "variables written for Claude never reach Codex or opencode");
}

#[test]
fn a_kept_alive_agent_session_is_marked_and_never_attached_to_another_agent() {
    let r = RemoteClaude { tmux: Some("orch-ab12cd34".into()), ..agent(RemoteAgent::Codex) };
    let remote = remote_command(&r, NONCE).unwrap();
    assert!(remote.contains("set-environment -t \"=orch-ab12cd34\" ORCHESTRA_AGENT codex "), "{remote}");
    assert!(remote.contains("case \"$G\" in ORCHESTRA_AGENT=codex) ;; *) echo \"orchestra: this kept-alive session runs another agent"), "{remote}");
    let at = |needle: &str| remote.find(needle).unwrap_or_else(|| panic!("missing {needle}: {remote}"));
    assert!(at("case \"$G\" in") < at("ORCHESTRA_READY 2>/dev/null)\" = ORCHESTRA_READY=1"), "checked before any reattach");
    assert!(at("case \"$G\" in") < at("kill-session"), "and before anything is ended");
    // A Claude pane takes a Claude session, also one made before the mark existed.
    let c = RemoteClaude { tmux: Some("orch-ab12cd34".into()), token_key: Some("claude-token:a-1".into()), server_login: false, agent: None, ..agent(RemoteAgent::Codex) };
    let rc = remote_command(&c, NONCE).unwrap();
    assert!(rc.contains("case \"$G\" in -ORCHESTRA_AGENT|ORCHESTRA_AGENT=claude|\"\") ;;"), "{rc}");
    assert!(rc.contains("ORCHESTRA_AGENT claude "), "{rc}");
}

#[test]
fn the_listing_script_carries_the_folder_only_as_base64() {
    let s = sessions_script(RemoteAgent::Codex, "~/my app").unwrap();
    assert!(!s.contains("my app"), "{s}");
    assert!(s.contains("echo \"C $(pwd -P | b)\""), "{s}");
    assert!(s.contains("head -c 2000 -- \"$f\" 2>/dev/null | head -n 1 | b"), "every server line leaves as base64: {s}");
    let o = sessions_script(RemoteAgent::Opencode, "/srv/app").unwrap();
    assert!(o.contains("opencode session list --format json --max-count 500 </dev/null 2>/dev/null | b"), "the JSON is never cut: {o}");
    assert!(sessions_script(RemoteAgent::Codex, "~/a'b").is_err());
    assert!(sessions_script(RemoteAgent::Codex, "relative").is_err());
}

fn b64(s: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(s.as_bytes())
}

#[test]
fn codex_conversations_of_the_folder_are_read_strictly() {
    let meta = |id: &str, cwd: &str, extra: &str| {
        format!("{{\"timestamp\":\"2026-12-09T10:00:00.000Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"timestamp\":\"2026-12-09T10:00:00.000Z\",\"cwd\":\"{cwd}\"{extra}}}}}")
    };
    let other = "019a2b3c-4d5e-7f60-8a9b-0c1d2e3f4a5c";
    let out = format!(
        "banner\norchestra:ok\nC {}\nN 1765274500\nJ 1765274460\n{}\nJ 1765274000\n{}\nJ 1765274400\n{}\nJ 1765274450\n{}\nJ 5\n{}\nJ 6\n{}\n",
        b64("/home/dev/app"),
        b64(&meta(CODEX_ID, "/home/dev/app", "")),
        b64(&meta(other, "/home/dev/app/", "")),
        b64(&meta("019a2b3c-4d5e-7f60-8a9b-0c1d2e3f4a5d", "/home/dev/other", "")),
        b64(&meta("019a2b3c-4d5e-7f60-8a9b-0c1d2e3f4a5e", "/home/dev/app", ",\"originator\":\"codex_exec\"")),
        b64(&meta("NOT-AN-ID", "/home/dev/app", "")),
        b64(&meta(CODEX_ID, "/home/dev/app", "")),
    );
    let l = parse_sessions(RemoteAgent::Codex, out.as_bytes()).unwrap();
    assert_eq!(l.now, Some(1_765_274_500_000));
    let ids: Vec<&str> = l.sessions.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, vec![CODEX_ID, other], "folder only (trailing slash ignored), no `codex exec`, valid ids, once, newest first");
    assert_eq!(l.sessions[0].created, Some(1_796_810_400_000));
    assert_eq!(l.sessions[0].updated, Some(1_765_274_460_000));
    // Framing inside a server line is data: a meta whose cwd fakes the framing is just another folder.
    let fake = format!("orchestra:ok\nC {}\nJ 1\n{}\n", b64("/x"), b64("orchestra:ok\nC /x\n"));
    assert!(parse_sessions(RemoteAgent::Codex, fake.as_bytes()).unwrap().sessions.is_empty());
    assert!(parse_sessions(RemoteAgent::Codex, b"orchestra:nocwd\n").unwrap().missing_folder);
    assert!(parse_sessions(RemoteAgent::Codex, b"nothing\n").is_err());
}

#[test]
fn opencode_sessions_of_the_folder_are_read_strictly() {
    let json = format!(
        "[{{\"id\":\"{OC_ID}\",\"title\":\"x\",\"created\":1765274000000,\"updated\":1765274400000,\"directory\":\"/home/dev/app\"}},\
         {{\"id\":\"ses_otherfolder12345\",\"created\":1,\"updated\":2,\"directory\":\"/home/dev/x\"}},\
         {{\"id\":\"bad id\",\"created\":1,\"updated\":2,\"directory\":\"/home/dev/app\"}}]"
    );
    let out = format!("orchestra:ok\nC {}\nN 1765274500\nO\n{}\n", b64("/home/dev/app"), b64(&json));
    let l = parse_sessions(RemoteAgent::Opencode, out.as_bytes()).unwrap();
    assert_eq!(l.sessions, vec![AgentSession { id: OC_ID.into(), created: Some(1_765_274_000_000), updated: Some(1_765_274_400_000) }]);
    assert!(parse_sessions(RemoteAgent::Opencode, b"orchestra:ok\norchestra:noagent\n").unwrap().missing_agent);
    let broken = format!("orchestra:ok\nC {}\nO\n{}\n", b64("/a"), b64("[{\"id\": }]"));
    assert!(parse_sessions(RemoteAgent::Opencode, broken.as_bytes()).is_err());
}
