use super::*;
use std::net::TcpListener;

/// Each test's own temporary folder.
fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("orch-mcpm-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

const SECRETS: &[&str] = &[
    "envsecretvalue123",
    "hdrsecretvalue456",
    "querysecret789",
    "argsecretABC",
    "sk-ant-abcdefghijklmnop",
    "eqflagsecretXYZ",
    "urlpassword42",
];

fn claude_json() -> String {
    json!({
        "oauthAccount": {"emailAddress": "me@example.com"},
        "mcpServers": {
            "files": {
                "type": "stdio", "command": "npx",
                "args": ["-y", "@x/files", "--api-key", "argsecretABC", "--token=eqflagsecretXYZ", "sk-ant-abcdefghijklmnop"],
                "env": {"API_KEY": "envsecretvalue123"}
            },
            "remote": {"type": "http", "url": "https://u:urlpassword42@mcp.example.com/mcp?key=querysecret789&x=1", "headers": {"Authorization": "Bearer hdrsecretvalue456"}},
            "legacy": {"type": "sse", "url": "http://localhost:9/sse"},
            "plain": {"command": "node", "args": ["server.js"]}
        },
        "projects": {
            "C:/work/app": {
                "mcpServers": {"unity": {"type": "stdio", "command": "uvx", "args": ["mcp-unity"], "env": {}}},
                "disabledMcpServers": ["unity"]
            },
            "C:/work/empty": {"mcpServers": {}}
        }
    })
    .to_string()
}

// ---------- Claude ----------

#[test]
fn claude_user_and_local() {
    let (defs, email) = parse_claude_json(&claude_json()).unwrap();
    assert_eq!(email.as_deref(), Some("me@example.com"));
    assert_eq!(defs.len(), 5);
    let f = defs.iter().find(|d| d.name == "files").unwrap();
    assert_eq!((f.transport, f.scope, f.command.as_deref()), ("stdio", "user", Some("npx")));
    let r = defs.iter().find(|d| d.name == "remote").unwrap();
    assert_eq!(r.transport, "http");
    assert_eq!(defs.iter().find(|d| d.name == "legacy").unwrap().transport, "sse");
    // No "type": stdio.
    let p = defs.iter().find(|d| d.name == "plain").unwrap();
    assert_eq!((p.transport, p.raw_kind.as_str()), ("stdio", "stdio"));
    let u = defs.iter().find(|d| d.name == "unity").unwrap();
    assert_eq!((u.scope, u.project_path.as_deref(), u.enabled), ("local", Some("C:/work/app"), Some(false)));
}

#[test]
fn claude_empty_and_malformed() {
    assert!(parse_claude_json("{}").unwrap().0.is_empty());
    assert!(parse_claude_json(r#"{"mcpServers": null, "projects": {"a": {}}}"#).unwrap().0.is_empty());
    assert!(parse_claude_json("{\"mcpServers\": {").is_err());
}

#[test]
fn claude_accounts_in_a_home() {
    let home = tmp("home");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(home.join(".claude.json"), claude_json()).unwrap();
    std::fs::create_dir_all(home.join(".claude-work")).unwrap();
    std::fs::write(home.join(".claude-work").join(".claude.json"), "{ not json").unwrap();
    std::fs::create_dir_all(home.join(".claude-new")).unwrap(); // no .claude.json: neither MCP nor error
    let accs = list_in(&home);
    let claude: Vec<_> = accs.iter().filter(|a| a.provider == "claude").collect();
    assert_eq!(claude.len(), 3);
    assert!(claude[0].is_default && claude[0].servers.len() == 5 && claude[0].error.is_none());
    assert_eq!(claude[0].label.as_deref(), Some("me@example.com"));
    let new = claude.iter().find(|a| a.dir.ends_with(".claude-new")).unwrap();
    assert!(new.servers.is_empty() && new.error.is_none());
    let bad = claude.iter().find(|a| a.dir.ends_with(".claude-work")).unwrap();
    assert!(bad.error.as_deref().unwrap().contains("malformed"));
    // Nothing secret in what goes to the UI.
    let out = serde_json::to_string(&accs).unwrap();
    for s in SECRETS {
        assert!(!out.contains(s), "secret {s} leaked: {out}");
    }
    let _ = std::fs::remove_dir_all(&home);
}

// ---------- masking ----------

#[test]
fn masking_never_leaks() {
    let (defs, _) = parse_claude_json(&claude_json()).unwrap();
    let pubs: Vec<McpDef> = defs.iter().map(to_public).collect();
    let out = serde_json::to_string(&pubs).unwrap();
    for s in SECRETS {
        assert!(!out.contains(s), "secret {s} leaked: {out}");
    }
    let f = pubs.iter().find(|d| d.name == "files").unwrap();
    assert_eq!(f.args, vec!["-y", "@x/files", "--api-key", MASK, &format!("--token={MASK}"), MASK]);
    assert_eq!(f.env_keys, vec!["API_KEY"]);
    let r = pubs.iter().find(|d| d.name == "remote").unwrap();
    assert_eq!(r.url.as_deref(), Some(&*format!("https://u:{MASK}@mcp.example.com/mcp?key={MASK}&x={MASK}")));
    assert_eq!(r.header_keys, vec!["Authorization"]);
    // Paths and normal packages are left alone.
    assert_eq!(
        mask_args(&["C:\\Users\\x\\AppData\\Local\\server\\index.js".into(), "@modelcontextprotocol/server-filesystem".into()]),
        vec!["C:\\Users\\x\\AppData\\Local\\server\\index.js", "@modelcontextprotocol/server-filesystem"]
    );
    assert_eq!(mask_url("http://127.0.0.1:8080/mcp"), "http://127.0.0.1:8080/mcp");
}

#[test]
fn scrub_removes_secrets() {
    let m = scrub_msg("\n  Error: bad key envsecretvalue123 token=abc and ghp_abcdefghijklmnop1234\nsecond line", &["envsecretvalue123"]);
    assert!(!m.contains("envsecretvalue123") && !m.contains("ghp_abc") && !m.contains("=abc") && !m.contains("second"), "{m}");
    assert!(scrub_msg(&"x".repeat(500), &[]).chars().count() <= MSG_CAP + 1);
}

// ---------- fingerprint ----------

#[test]
fn fingerprint_same_and_different() {
    let (defs, _) = parse_claude_json(&claude_json()).unwrap();
    let f = defs.iter().find(|d| d.name == "files").unwrap().clone();
    let fp = fingerprint(&f);
    assert_eq!(fp.len(), 16);
    assert_eq!(fp, fingerprint(&f), "stable");
    // Different name, scope or enabled: same definition.
    let mut g = f.clone();
    g.name = "other".into();
    g.scope = "local";
    g.enabled = Some(false);
    assert_eq!(fingerprint(&g), fp);
    // Different env order: same.
    let mut a = f.clone();
    a.env = vec![("A".into(), "1".into()), ("B".into(), "2".into())];
    let mut b = f.clone();
    b.env = vec![("B".into(), "2".into()), ("A".into(), "1".into())];
    assert_eq!(fingerprint(&a), fingerprint(&b));
    // Same variable name with another value: different.
    let mut c = f.clone();
    c.env = vec![("API_KEY".into(), "other".into())];
    assert_ne!(fingerprint(&c), fp);
    let mut d = f.clone();
    d.args.push("--verbose".into());
    assert_ne!(fingerprint(&d), fp);
    // opencode stores command and arguments together: same fingerprint as Claude with the command separate.
    let oc = parse_opencode(r#"{"mcp":{"files":{"type":"local","command":["npx","-y","@x/files","--api-key","argsecretABC","--token=eqflagsecretXYZ","sk-ant-abcdefghijklmnop"],"environment":{"API_KEY":"envsecretvalue123"}}}}"#).unwrap();
    assert_eq!(fingerprint(&oc[0]), fp);
}

// ---------- opencode ----------

#[test]
fn opencode_jsonc() {
    let text = "\u{feff}{\n  // comment with \"quotes\"\n  \"$schema\": \"https://opencode.ai/config.json\",\n  /* block */\n  \"mcp\": {\n    \"unity\": { \"type\": \"remote\", \"url\": \"http://127.0.0.1:8080/mcp\", \"enabled\": true, },\n    \"fs\": { \"type\": \"local\", \"command\": [\"npx\", \"-y\", \"srv // not a comment\"], \"environment\": {\"TOKEN\": \"envsecretvalue123\"}, \"enabled\": false, // end\n    },\n  },\n}\n";
    let defs = parse_opencode(text).unwrap();
    assert_eq!(defs.len(), 2);
    let u = defs.iter().find(|d| d.name == "unity").unwrap();
    assert_eq!((u.transport, u.scope, u.enabled, u.url.as_deref()), ("http", "global", Some(true), Some("http://127.0.0.1:8080/mcp")));
    let f = defs.iter().find(|d| d.name == "fs").unwrap();
    assert_eq!((f.transport, f.command.as_deref(), f.enabled), ("stdio", Some("npx"), Some(false)));
    assert_eq!(f.args, vec!["-y", "srv // not a comment"]);
    assert!(!serde_json::to_string(&to_public(f)).unwrap().contains("envsecretvalue123"));
    assert!(parse_opencode("{\"mcp\": ").is_err());
    assert!(parse_opencode("{}").unwrap().is_empty());
}

// ---------- Codex ----------

#[test]
fn codex_real_fixture() {
    // Real output of `codex mcp list --json` (codex 0.167.0) with the values replaced.
    let text = include_str!("codex_list_fixture.json");
    let defs = parse_codex_list(text).unwrap();
    assert_eq!(defs.len(), 5);
    let names: Vec<&str> = defs.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, vec!["code-review", "codex_app", "cua_repl", "node_repl", "unityMCP"]);
    let cr = &defs[0];
    assert_eq!((cr.transport, cr.enabled, cr.auth_status.as_deref()), ("stdio", Some(false), Some("unsupported")));
    assert!(cr.env.is_empty() && cr.env_passthrough.len() == 21);
    assert!(defs[2].env.len() >= 10);
    let u = &defs[4];
    assert_eq!((u.transport, u.raw_kind.as_str(), u.url.as_deref()), ("http", "streamable_http", Some("http://127.0.0.1:8080/mcp")));
    let out = serde_json::to_string(&defs.iter().map(to_public).collect::<Vec<_>>()).unwrap();
    assert!(!out.contains("SECRET_ENV") && !out.contains("SECRET_HDR"), "{out}");
    // It's also read with text around it (stderr after).
    assert_eq!(parse_codex_list(&format!("{text}\nWARNING: something\n")).unwrap().len(), 5);
    assert!(parse_codex_list("Error: no config").is_err());
}

#[test]
fn codex_headers_from_env() {
    let text = r#"[{"name":"gh","enabled":true,"transport":{"type":"streamable_http","url":"https://x/mcp","bearer_token_env_var":"GH_TOKEN","http_headers":{"X-Key":"hdrsecretvalue456"},"env_http_headers":{"X-Org":"ORG_VAR"}},"auth_status":"bearer_token"}]"#;
    let d = &parse_codex_list(text).unwrap()[0];
    let p = to_public(d);
    assert_eq!(p.header_keys, vec!["X-Key", "X-Org", "Authorization"]);
    assert_eq!(p.env_passthrough, vec!["ORG_VAR", "GH_TOKEN"]);
    assert!(!serde_json::to_string(&p).unwrap().contains("hdrsecretvalue456"));
}

// ---------- stdio probe ----------

fn fake_def(mode: &str, pid_file: Option<&Path>) -> RawDef {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("mcp_manager").join("fake_mcp.ps1");
    let mut env = vec![("FAKE_MODE".to_string(), mode.to_string()), ("FAKE_SECRET".to_string(), "envsecretvalue123".to_string())];
    if let Some(p) = pid_file {
        env.push(("FAKE_PID_FILE".into(), p.to_string_lossy().into_owned()));
    }
    RawDef {
        name: "fake".into(),
        transport: "stdio",
        command: Some("powershell".into()),
        args: vec!["-NoProfile".into(), "-ExecutionPolicy".into(), "Bypass".into(), "-File".into(), script.to_string_lossy().into_owned()],
        env,
        scope: "user",
        raw_kind: "stdio".into(),
        ..Default::default()
    }
}

/// Is `pid` still the fake's grandchild (PING.EXE)? The image is checked too, so a pid reused by another program
/// while the test polls is not taken for a survivor.
fn alive(pid: u32) -> bool {
    use std::os::windows::process::CommandExt;
    let out = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .creation_flags(0x0800_0000)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).to_ascii_uppercase().contains(&format!("\"PING.EXE\",\"{pid}\""))
}

/// The grandchild's pid, once the fake wrote it. None: the fake never got that far.
fn read_pid(p: &Path) -> Option<u32> {
    std::fs::read_to_string(p).ok()?.trim().parse().ok()
}

/// Waits for `pid` to be gone: the job kill does not wait for the grandchild to finish dying, and a fixed 300 ms sleep
/// was not always enough on a busy runner.
fn gone_within(pid: u32, limit: Duration) -> bool {
    let end = Instant::now() + limit;
    loop {
        if !alive(pid) {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn probe_stdio_ok_and_tree_killed() {
    let d = tmp("ok");
    let pid_file = d.join("pid.txt");
    let r = probe_def(&fake_def("ok", Some(&pid_file)), &[], Duration::from_secs(20));
    // Cost: compact JSON of the 3 tools, `[{"name":"a"},{"name":"b"},{"name":"c"}]` = 40 bytes → ≈10 tokens.
    assert_eq!(r, ProbeResult::Ok { tools: 3, server_name: Some("fake-mcp".into()), version: Some("1.2.3".into()), tools_bytes: 40, tokens_est: 10 });
    let pid = read_pid(&pid_file).expect("the fake answered, so it wrote its grandchild's pid first");
    assert!(gone_within(pid, Duration::from_secs(10)), "grandchild {pid} survived");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn probe_stdio_timeout_kills_tree() {
    let d = tmp("hang");
    let pid_file = d.join("pid.txt");
    // The fake starts its grandchild before anything else, but PowerShell 5.1 alone can take longer than the 4 s timeout
    // to start on a busy CI runner. The probe then kills it before there is a tree, and there is no pid to check (this
    // failed on CI as NotFound from reading the pid file). Such a run checks nothing, so it is repeated with twice the
    // time; every run still has to time out, and on time.
    let mut timeout = Duration::from_secs(4);
    let pid = loop {
        let _ = std::fs::remove_file(&pid_file);
        let t0 = Instant::now();
        let r = probe_def(&fake_def("hang", Some(&pid_file)), &[], timeout);
        let took = t0.elapsed();
        assert_eq!(r, ProbeResult::Timeout);
        assert!(took < timeout + Duration::from_secs(3), "{took:?} for a timeout of {timeout:?}");
        if let Some(pid) = read_pid(&pid_file) {
            break pid;
        }
        assert!(timeout < Duration::from_secs(32), "the fake MCP server never started in {timeout:?}");
        timeout *= 2;
    };
    assert!(gone_within(pid, Duration::from_secs(10)), "grandchild {pid} survived");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn probe_stdio_failed_without_secret() {
    let r = probe_def(&fake_def("fail", None), &[], Duration::from_secs(20));
    let ProbeResult::Failed { msg } = r else { panic!("{r:?}") };
    assert!(msg.contains("fatal: invalid configuration value"), "{msg}");
    assert!(!msg.contains("envsecretvalue123"), "{msg}");
    // Command that doesn't exist.
    let mut d = fake_def("ok", None);
    d.command = Some("orchestra-no-such-command-xyz".into());
    assert!(matches!(probe_def(&d, &[], Duration::from_secs(5)), ProbeResult::Failed { .. }));
}

// ---------- http probe ----------

/// Minimal HTTP server: answers each POST with `answer(body)` → (status, content-type, body).
fn fake_http(answer: fn(&Value) -> (u16, &'static str, String)) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}/mcp", l.local_addr().unwrap().port());
    std::thread::spawn(move || {
        for s in l.incoming().take(8) {
            let Ok(mut s) = s else { break };
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut len = 0usize;
            loop {
                let mut line = String::new();
                if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; len];
            let _ = r.read_exact(&mut body);
            let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let (st, ct, b) = answer(&v);
            let _ = write!(s, "HTTP/1.1 {st} X\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nMcp-Session-Id: s1\r\nConnection: close\r\n\r\n{b}", b.len());
        }
    });
    url
}

fn http_def(url: &str) -> RawDef {
    RawDef {
        name: "h".into(),
        transport: "http",
        url: Some(url.into()),
        headers: vec![("Authorization".into(), "Bearer hdrsecretvalue456".into())],
        scope: "user",
        ..Default::default()
    }
}

#[test]
fn probe_http_ok_sse_and_auth() {
    let url = fake_http(|v| match v["method"].as_str() {
        Some("initialize") => (200, "application/json", json!({"jsonrpc":"2.0","id":v["id"],"result":{"serverInfo":{"name":"h","version":"9"}}}).to_string()),
        Some("tools/list") => (200, "text/event-stream", format!("event: message\ndata: {}\n\n", json!({"jsonrpc":"2.0","id":v["id"],"result":{"tools":[{"name":"x"}]}}))),
        _ => (202, "application/json", String::new()),
    });
    assert_eq!(
        probe_def(&http_def(&url), &[], Duration::from_secs(10)),
        ProbeResult::Ok { tools: 1, server_name: Some("h".into()), version: Some("9".into()), tools_bytes: 14, tokens_est: 4 }
    );
    let url = fake_http(|_| (401, "application/json", "{}".into()));
    assert_eq!(probe_def(&http_def(&url), &[], Duration::from_secs(10)), ProbeResult::NeedsAuth);
    let url = fake_http(|_| (500, "text/plain", "boom".into()));
    assert!(matches!(probe_def(&http_def(&url), &[], Duration::from_secs(10)), ProbeResult::Failed { .. }));
}

// ---------- real ----------

/// Lists the user's real accounts (read-only; doesn't probe).
/// `cargo test --bin orchestra real_listing -- --ignored --nocapture`
#[test]
#[ignore]
fn real_listing() {
    let home = home().unwrap();
    let all = list_all(&home, &[]);
    let out = serde_json::to_string(&all.iter().map(|(a, _)| a).collect::<Vec<_>>()).unwrap();
    // Text that is already public through another field (folder, command, arguments, cwd, variable names…): if an env
    // value matches it (e.g. CODEX_HOME = the account folder) it isn't a leak, it's a coincidence.
    let mut public = String::new();
    for (acc, _) in &all {
        public.push_str(&format!("{}\n{}\n{}\n", acc.id, acc.dir, acc.source));
        for d in &acc.servers {
            let fields = [
                d.name.as_str(),
                d.command.as_deref().unwrap_or(""),
                &d.args.join("\n"),
                d.cwd.as_deref().unwrap_or(""),
                d.url.as_deref().unwrap_or(""),
                &d.env_keys.join("\n"),
                &d.env_passthrough.join("\n"),
                &d.project_path.clone().unwrap_or_default(),
            ]
            .join("\n");
            public.push_str(&fields);
            public.push('\n');
        }
    }
    let (mut leaked, mut coincidences) = (0, 0);
    for (acc, raws) in &all {
        let by_scope = |s: &str| acc.servers.iter().filter(|d| d.scope == s).count();
        println!(
            "{} | {} MCP (user {}, local {}, global {}) | error: {}",
            acc.id,
            acc.servers.len(),
            by_scope("user"),
            by_scope("local"),
            by_scope("global"),
            acc.error.as_deref().unwrap_or("-")
        );
        for r in raws {
            for (k, s) in r.env.iter().chain(r.headers.iter()) {
                let enc = serde_json::to_string(s).unwrap();
                if s.len() >= 4 && out.contains(enc.trim_matches('"')) {
                    if public.contains(s.as_str()) {
                        coincidences += 1;
                    } else {
                        leaked += 1;
                        println!("  LEAK in {} key {k} (len {}, value not shown)", r.name, s.len());
                    }
                }
            }
        }
    }
    println!("env values equal to text already public in other fields (paths, versions, names): {coincidences}");
    println!("secret values found in the serialized listing: {leaked}");
    assert_eq!(leaked, 0);
}

/// The JSON shape `src/lib/backend.ts` expects (McpProbeResult).
#[test]
fn probe_result_json_shape() {
    let ok = ProbeResult::Ok { tools: 2, server_name: Some("s".into()), version: None, tools_bytes: 900, tokens_est: 225 };
    assert_eq!(
        serde_json::to_value(&ok).unwrap(),
        json!({"status": "ok", "tools": 2, "serverName": "s", "version": null, "toolsBytes": 900, "tokensEst": 225})
    );
    assert_eq!(serde_json::to_value(ProbeResult::NeedsAuth).unwrap(), json!({"status": "needsAuth"}));
    assert_eq!(serde_json::to_value(ProbeResult::Failed { msg: "m".into() }).unwrap(), json!({"status": "failed", "msg": "m"}));
    assert_eq!(serde_json::to_value(ProbeResult::Timeout).unwrap(), json!({"status": "timeout"}));
}

// ---------- token cost of the tools ----------

/// The definitions of ALL `tools/list` pages count (not just the last), with their compact JSON.
#[test]
fn tools_cost_sums_all_pages() {
    let page1 = json!([{"name": "read_file", "description": "Read a file from disk", "inputSchema": {"type": "object", "properties": {"path": {"type": "string"}}}}]);
    let page2 = json!([{"name": "write_file", "description": "Write a file", "inputSchema": {"type": "object"}}, {"name": "ls"}]);
    let mut all: Vec<Value> = page1.as_array().unwrap().clone();
    all.extend(page2.as_array().unwrap().iter().cloned());
    let expected = serde_json::to_vec(&Value::Array(all)).unwrap().len();
    let (p1, p2) = (page1.clone(), page2.clone());
    let r = dialog(move |m| {
        Ok(match (m["method"].as_str(), m["params"]["cursor"].as_str()) {
            (Some("initialize"), _) => Some(json!({"id": 1, "result": {"serverInfo": {"name": "fs"}}})),
            (Some("tools/list"), None) => Some(json!({"id": m["id"], "result": {"tools": p1, "nextCursor": "2"}})),
            (Some("tools/list"), Some(_)) => Some(json!({"id": m["id"], "result": {"tools": p2}})),
            _ => None,
        })
    });
    assert_eq!(r, ProbeResult::Ok { tools: 3, server_name: Some("fs".into()), version: None, tools_bytes: expected, tokens_est: expected.div_ceil(4) });
    assert!(expected > 200, "{expected}");
    // No tools: cost 0.
    let r = dialog(|m| {
        Ok(match m["method"].as_str() {
            Some("initialize") => Some(json!({"id": 1, "result": {}})),
            Some("tools/list") => Some(json!({"id": m["id"], "result": {"tools": []}})),
            _ => None,
        })
    });
    assert_eq!(r, ProbeResult::Ok { tools: 0, server_name: None, version: None, tools_bytes: 0, tokens_est: 0 });
}

// ---------- turned off, project .mcp.json, plugins and connectors ----------

/// Claude account with a user MCP turned off in a project, a `.mcp.json` in two open projects
/// (approved / rejected / not asked), a plugin with an MCP and claude.ai connectors.
#[test]
fn claude_disabled_project_plugins_connectors() {
    let home = tmp("proj");
    let acct = home.join(".claude-work");
    std::fs::create_dir_all(&acct).unwrap();
    let app = home.join("work").join("app");
    let other = home.join("work").join("other");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::create_dir_all(other.join(".claude")).unwrap();
    let app_key = app.to_string_lossy().replace('\\', "/"); // Claude stores paths with «/»
    std::fs::write(
        acct.join(".claude.json"),
        json!({
            "mcpServers": {"files": {"command": "npx", "args": ["-y", "@x/files"], "env": {"API_KEY": "envsecretvalue123"}}},
            "projects": {
                app_key.clone(): {
                    "disabledMcpServers": ["files", "claude.ai Miro"],
                    "enabledMcpjsonServers": ["db"],
                    "disabledMcpjsonServers": ["web"]
                }
            },
            "claudeAiMcpEverConnected": ["claude.ai Miro", "claude.ai Trello"]
        })
        .to_string(),
    )
    .unwrap();
    let mcpjson = json!({"mcpServers": {
        "db": {"command": "uvx", "args": ["mcp-db"], "env": {"DB_PASS": "envsecretvalue123"}},
        "web": {"type": "http", "url": "https://mcp.example.com/mcp", "headers": {"Authorization": "Bearer hdrsecretvalue456"}},
        "new": {"command": "node", "args": ["n.js"]}
    }})
    .to_string();
    std::fs::write(app.join(".mcp.json"), &mcpjson).unwrap();
    std::fs::write(other.join(".mcp.json"), &mcpjson).unwrap();
    // In «other» the project approves everything from its settings.local.json.
    std::fs::write(other.join(".claude").join("settings.local.json"), r#"{"enableAllProjectMcpServers": true}"#).unwrap();
    // Plugin with an MCP (manifest) and plugin without an MCP.
    let pdir = acct.join("plugins").join("cache").join("sentry");
    std::fs::create_dir_all(pdir.join(".claude-plugin")).unwrap();
    std::fs::write(pdir.join(".claude-plugin").join("plugin.json"), r#"{"name":"sentry","mcpServers":{"sentry":{"type":"http","url":"https://mcp.sentry.dev/mcp"}}}"#).unwrap();
    let ldir = acct.join("plugins").join("cache").join("lsp");
    std::fs::create_dir_all(&ldir).unwrap();
    std::fs::write(
        acct.join("plugins").join("installed_plugins.json"),
        json!({"version": 2, "plugins": {
            "sentry@dir": [{"scope": "user", "installPath": pdir.to_string_lossy()}],
            "lsp@dir": [{"scope": "user", "installPath": ldir.to_string_lossy()}]
        }})
        .to_string(),
    )
    .unwrap();
    std::fs::write(acct.join("settings.json"), r#"{"enabledPlugins": {"sentry@dir": true}}"#).unwrap();

    // With the path written with «\» (as Windows gives it to a pane) and repeated: the project is recognized and not duplicated.
    let projects = vec![app.to_string_lossy().into_owned(), app.to_string_lossy().into_owned(), other.to_string_lossy().into_owned()];
    let accs = list_with(&home, &projects);
    let a = accs.iter().find(|a| a.dir.ends_with(".claude-work")).unwrap();
    assert!(a.error.is_none(), "{:?}", a.error);
    let get = |name: &str, scope: &str, proj: Option<&Path>| {
        a.servers
            .iter()
            .find(|d| d.name == name && d.scope == scope && proj.is_none_or(|p| d.project_path.as_deref() == Some(&*p.to_string_lossy())))
            .unwrap_or_else(|| panic!("missing {name} {scope}"))
    };
    // disabledMcpServers turns off the user MCP in that project (and the connector).
    let files = get("files", "user", None);
    assert_eq!(files.disabled_in, vec![app_key.clone()]);
    assert_eq!(get("claude.ai Miro", "claudeai", None).disabled_in, vec![app_key.clone()]);
    assert!(get("claude.ai Trello", "claudeai", None).disabled_in.is_empty());
    assert_eq!(get("claude.ai Trello", "claudeai", None).managed_by.as_deref(), Some("claude.ai"));
    // .mcp.json: approved / rejected / not asked; in «other», everything approved by settings.local.json.
    assert_eq!(get("db", "project", Some(&app)).enabled, Some(true));
    assert_eq!(get("web", "project", Some(&app)).enabled, Some(false));
    assert_eq!(get("new", "project", Some(&app)).enabled, None);
    assert_eq!(get("new", "project", Some(&other)).enabled, Some(true));
    assert_eq!(a.servers.iter().filter(|d| d.scope == "project").count(), 6);
    // Same definition in two projects = same fingerprint.
    assert_eq!(get("db", "project", Some(&app)).fingerprint, get("db", "project", Some(&other)).fingerprint);
    // Plugin: only the one that brings an MCP, enabled according to enabledPlugins.
    let plug: Vec<_> = a.servers.iter().filter(|d| d.scope == "plugin").collect();
    assert_eq!(plug.len(), 1);
    assert_eq!(plug[0].managed_by.as_deref(), Some("plugin:sentry@dir"));
    assert_eq!(plug[0].enabled, Some(true));
    // Without open projects, the project-scope ones don't show up.
    let accs0 = list_in(&home);
    assert!(accs0.iter().all(|a| a.servers.iter().all(|d| d.scope != "project")));
    // The probe finds the project MCP (here it may or may not fail to start `node n.js`: it only matters that it finds it).
    let id = format!("claude:{}", acct.to_string_lossy());
    let (d, env) = find_def(&home, &id, "project", "db", Some(&app.to_string_lossy())).unwrap();
    assert_eq!(d.command.as_deref(), Some("uvx"));
    assert_eq!(env[0].0, "CLAUDE_CONFIG_DIR");
    assert!(find_def(&home, &id, "project", "db", None).is_err());
    // Nothing secret in what goes to the UI.
    let out = serde_json::to_string(&accs).unwrap();
    for s in SECRETS {
        assert!(!out.contains(s), "secret {s} leaked");
    }
    // mtime-based refresh: the signature changes when the .mcp.json is touched.
    let s1 = stamp_in(&home, &projects);
    assert_eq!(s1, stamp_in(&home, &projects));
    std::thread::sleep(Duration::from_millis(30));
    std::fs::write(app.join(".mcp.json"), r#"{"mcpServers":{}}"#).unwrap();
    assert_ne!(s1, stamp_in(&home, &projects));
    let _ = std::fs::remove_dir_all(&home);
}
