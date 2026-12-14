use super::*;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("orch-mcpw-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

const SECRET: &str = "s3cr3tvalueXYZ";
const HSECRET: &str = "hdrS3cretQQQ";

fn stdio_input(name: &str) -> DefInput {
    DefInput {
        name: name.into(),
        transport: "stdio".into(),
        command: Some("npx".into()),
        args: vec!["-y".into(), "@modelcontextprotocol/server-github".into(), "a b".into()],
        env: vec![Kv { key: "GITHUB_TOKEN".into(), value: SECRET.into() }],
        ..Default::default()
    }
}

fn http_input(name: &str) -> DefInput {
    DefInput {
        name: name.into(),
        transport: "http".into(),
        url: Some("https://mcp.example.com/mcp".into()),
        headers: vec![Kv { key: "X-Api-Key".into(), value: HSECRET.into() }],
        ..Default::default()
    }
}

#[test]
fn builds_commands_per_tool() {
    let d = def_from_input(&stdio_input("github")).unwrap();
    // Claude
    let c = translate(&d, "claude").unwrap();
    // Claude: the entry Orchestra writes is the JSON `add-json` would store.
    let j = claude_json_of(&c);
    assert_eq!(j, json!({"type":"stdio","command":"npx","args":["-y","@modelcontextprotocol/server-github","a b"],"env":{"GITHUB_TOKEN":SECRET}}));
    assert_eq!(claude_remove_args("github"), ["mcp", "remove", "github", "--scope", "user"]);
    // Codex
    let x = translate(&d, "codex").unwrap();
    assert_eq!(
        codex_add_args(&x),
        ["mcp", "add", "github", "--env", &format!("GITHUB_TOKEN={SECRET}"), "--", "npx", "-y", "@modelcontextprotocol/server-github", "a b"]
    );
    assert_eq!(codex_remove_args("github"), ["mcp", "remove", "github"]);
    // opencode
    let o = translate(&d, "opencode").unwrap();
    assert_eq!(
        opencode_value_of(&o),
        json!({"type":"local","command":["npx","-y","@modelcontextprotocol/server-github","a b"],"environment":{"GITHUB_TOKEN":SECRET},"enabled":true})
    );
    // HTTP with token in a variable
    let mut hi = http_input("remote");
    hi.headers.clear();
    hi.bearer_env_var = Some("MY_TOKEN".into());
    let h = def_from_input(&hi).unwrap();
    assert_eq!(codex_add_args(&translate(&h, "codex").unwrap()), ["mcp", "add", "remote", "--url", "https://mcp.example.com/mcp", "--bearer-token-env-var", "MY_TOKEN"]);
    let hc = translate(&h, "claude").unwrap();
    assert_eq!(claude_json_of(&hc), json!({"type":"http","url":"https://mcp.example.com/mcp","headers":{"Authorization":"Bearer ${MY_TOKEN}"}}));
    let ho = translate(&h, "opencode").unwrap();
    assert_eq!(opencode_value_of(&ho)["headers"], json!({"Authorization":"Bearer {env:MY_TOKEN}"}));
    // Claude «Bearer ${X}» → Codex --bearer-token-env-var X
    let mut from_claude = hc.clone();
    from_claude.env_headers.clear();
    from_claude.env_passthrough.clear();
    let back = translate(&from_claude, "codex").unwrap();
    assert_eq!(back.env_headers, vec![("Authorization".to_string(), "MY_TOKEN".to_string())]);
}

#[test]
fn what_cli_cannot_express_is_blocked() {
    let h = def_from_input(&http_input("remote")).unwrap();
    let e = translate(&h, "codex").unwrap_err();
    assert!(e.contains("X-Api-Key"), "{e}");
    assert!(translate(&h, "claude").is_ok());
    assert!(translate(&h, "opencode").is_ok());
    let mut sse = h.clone();
    sse.transport = "sse";
    sse.headers.clear();
    assert!(translate(&sse, "codex").is_err());
    let mut cwd = def_from_input(&stdio_input("x")).unwrap();
    cwd.cwd = Some("C:\\work".into());
    for p in ["claude", "codex", "opencode"] {
        assert!(translate(&cwd, p).is_err(), "{p}");
    }
    // Codex: pass-through env_vars can't be written via the CLI.
    let mut pass = def_from_input(&stdio_input("x")).unwrap();
    pass.env_passthrough.push("HOME_TOKEN".into());
    assert!(translate(&pass, "codex").is_err());
    assert_eq!(translate(&pass, "claude").unwrap().env.last().unwrap(), &("HOME_TOKEN".to_string(), "${HOME_TOKEN}".to_string()));
    // Form validation
    for bad in ["", "-x", "a b", "a/b", "ñ"] {
        let mut i = stdio_input(bad);
        i.name = bad.into();
        assert!(def_from_input(&i).is_err(), "{bad:?}");
    }
    let mut i = stdio_input("ok");
    i.command = None;
    assert!(def_from_input(&i).is_err());
    let mut i = http_input("ok");
    i.url = Some("ftp://x".into());
    assert!(def_from_input(&i).is_err());
}

/// Fake HOME with a Claude account, a Codex account and the opencode config.
fn fake_home(tag: &str) -> PathBuf {
    let h = tmp(tag);
    let cl = h.join(".claude-a");
    std::fs::create_dir_all(&cl).unwrap();
    std::fs::write(
        cl.join(".claude.json"),
        json!({
            "mcpServers": {"github": {"type":"stdio","command":"npx","args":["-y","other"],"env":{"GITHUB_TOKEN": SECRET}}},
            "projects": {"C:/p": {"mcpServers": {"onlylocal": {"command":"x"}}}}
        })
        .to_string(),
    )
    .unwrap();
    let cx = h.join(".codex-b");
    std::fs::create_dir_all(&cx).unwrap();
    std::fs::write(cx.join("config.toml"), "model = \"x\"\n\n[mcp_servers.github]\ncommand = \"npx\"\n\n[mcp_servers.\"dotted.name\"]\nurl = \"u\"\n").unwrap();
    std::fs::create_dir_all(h.join("oc")).unwrap();
    h
}

fn env_of(h: &Path) -> Env<'_> {
    Env { home: h, opencode_dir: h.join("oc") }
}

fn ids(h: &Path) -> Vec<String> {
    vec![
        format!("claude:{}", h.join(".claude-a").display()),
        format!("codex:{}", h.join(".codex-b").display()),
        "opencode:global".into(),
    ]
}

fn no_source(_: &SourceRef) -> Result<RawDef, String> {
    Err("no source".into())
}

#[test]
fn plan_shows_exact_commands_without_secrets() {
    let h = fake_home("plan");
    let env = env_of(&h);
    let change = Change::Add { def: stdio_input("github"), targets: ids(&h), replace: false };
    let steps = plan(&env, &change, &no_source).unwrap();
    // Claude and Codex already have it (different) and replacing wasn't requested → blocked; opencode → add.
    assert!(steps[0].public.blocked.as_deref().unwrap().contains("already exists"));
    assert!(steps[1].public.blocked.is_some());
    assert_eq!(steps[2].public.action, "add");
    assert!(steps[2].public.lines[0].starts_with("opencode.json: mcp.github = "), "{:?}", steps[2].public.lines);
    let change = Change::Add { def: stdio_input("github"), targets: ids(&h), replace: true };
    let steps = plan(&env, &change, &no_source).unwrap();
    assert_eq!(steps[0].public.action, "replace");
    // Claude: one in-place edit of the account's file, which replaces the entry (no remove + add-json).
    assert_eq!(
        steps[0].public.lines,
        [".claude.json: mcpServers.github = {\"args\":[\"-y\",\"@modelcontextprotocol/server-github\",\"a b\"],\"command\":\"npx\",\"env\":{\"GITHUB_TOKEN\":\"•••\"},\"type\":\"stdio\"}"]
    );
    match &steps[0].ops[..] {
        [Op::JsonSet { path, value }] => {
            assert_eq!(path, &["mcpServers", "github"]);
            assert_eq!(value["env"]["GITHUB_TOKEN"], SECRET);
        }
        o => panic!("{o:?}"),
    }
    // With show_arg: on the CI runner the path contains «~» (RUNNER~1) and is quoted.
    assert_eq!(
        steps[1].public.lines,
        [
            format!(
                "CODEX_HOME={} codex mcp add github --env GITHUB_TOKEN=••• -- npx -y @modelcontextprotocol/server-github 'a b'",
                show_arg(&h.join(".codex-b").display().to_string())
            ),
            "config.toml: Orchestra writes the values into [mcp_servers.github] (the command above only carries placeholders)".into()
        ]
    );
    // Neither what is shown nor what is executed carries a secret: Codex gets placeholders, then the values are written.
    let json = serde_json::to_string(&steps.iter().map(|s| &s.public).collect::<Vec<_>>()).unwrap();
    assert!(!json.contains(SECRET), "secret leaked in the preview: {json}");
    match &steps[1].ops[..] {
        [Op::Cli(c), Op::CodexFill { name, fills }] => {
            assert!(!c.args.iter().any(|a| a.contains(SECRET)), "secret on Codex's command line: {:?}", c.args);
            assert_eq!(name, "github");
            assert!(fills.iter().any(|(t, v)| v == SECRET && c.args.contains(&format!("GITHUB_TOKEN={t}"))), "{fills:?}");
        }
        o => panic!("{o:?}"),
    }
    // Same definition → nothing to do.
    let mut same = stdio_input("github");
    same.args = vec!["-y".into(), "other".into()];
    let steps = plan(&env, &Change::Add { def: same, targets: ids(&h)[..1].to_vec(), replace: false }, &no_source).unwrap();
    assert_eq!(steps[0].public.action, "skip");
    // Remove: Claude and Codex have it; opencode doesn't; Claude's local one isn't touched.
    let steps = plan(&env, &Change::Remove { name: "github".into(), targets: ids(&h), include_local: false }, &no_source).unwrap();
    assert_eq!(steps.iter().map(|s| s.public.action).collect::<Vec<_>>(), ["remove", "remove", "skip"]);
    assert_eq!(steps[1].public.lines, [format!("CODEX_HOME={} codex mcp remove github", show_arg(&h.join(".codex-b").display().to_string()))]);
    let steps = plan(&env, &Change::Remove { name: "onlylocal".into(), targets: ids(&h)[..1].to_vec(), include_local: false }, &no_source).unwrap();
    assert!(steps[0].public.note.as_deref().unwrap().contains("local"));
    assert!(codex_toml_has("[mcp_servers.\"dotted.name\"]\n", "dotted.name"));
    // Account that doesn't exist → blocked, nothing made up.
    let steps = plan(&env, &Change::Remove { name: "x".into(), targets: vec!["claude:C:\\nope".into()], include_local: false }, &no_source).unwrap();
    assert!(steps[0].public.blocked.is_some());
    let _ = std::fs::remove_dir_all(&h);
}

#[test]
fn copy_reads_secrets_from_source_in_rust() {
    let h = fake_home("copy");
    let env = env_of(&h);
    let src = |s: &SourceRef| -> Result<RawDef, String> {
        assert_eq!(s.name, "github");
        let mut d = def_from_input(&stdio_input("github")).unwrap();
        d.scope = "user";
        Ok(d)
    };
    let from = SourceRef { account_id: ids(&h)[0].clone(), scope: "user".into(), name: "github".into(), project_path: None };
    let steps = plan(&env, &Change::Copy { from, targets: vec![ids(&h)[2].clone()], replace: false, include_local: false }, &src).unwrap();
    match &steps[0].ops[0] {
        Op::OcSet { value, .. } => assert_eq!(value["environment"]["GITHUB_TOKEN"], SECRET),
        _ => panic!(),
    }
    assert!(!steps[0].public.lines.join(" ").contains(SECRET));
    let _ = std::fs::remove_dir_all(&h);
}

/// Simulates the CLI: Claude's `add-json`/`remove` write to the `.claude.json` of CLAUDE_CONFIG_DIR.
fn fake_claude(op: &CliOp) -> Result<(bool, String), String> {
    let dir = op.env.iter().find(|(k, _)| k == "CLAUDE_CONFIG_DIR").map(|(_, v)| PathBuf::from(v)).unwrap();
    let f = dir.join(".claude.json");
    let mut v: Value = std::fs::read_to_string(&f).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({}));
    match op.args[1].as_str() {
        "add-json" => {
            if v["mcpServers"].get(&op.args[2]).is_some() {
                return Ok((false, format!("MCP server {} already exists in user config", op.args[2])));
            }
            v["mcpServers"][&op.args[2]] = serde_json::from_str(&op.args[3]).unwrap();
        }
        "remove" => {
            if v["mcpServers"].as_object_mut().and_then(|m| m.remove(&op.args[2])).is_none() {
                return Ok((false, "not found".into()));
            }
        }
        _ => panic!(),
    }
    std::fs::write(&f, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    Ok((true, format!("ok {SECRET}")))
}

#[test]
fn backup_undo_and_external_change() {
    let h = fake_home("undo");
    let env = env_of(&h);
    let root = h.join("backups");
    let claude_file = h.join(".claude-a").join(".claude.json");
    let oc_file = h.join("oc").join("opencode.json");
    let original = std::fs::read(&claude_file).unwrap();
    assert!(!oc_file.exists());
    let targets = vec![ids(&h)[0].clone(), ids(&h)[2].clone()];
    let r = apply(&env, &Change::Add { def: stdio_input("github"), targets: targets.clone(), replace: true }, &no_source, &root, &fake_claude).unwrap();
    assert_eq!(r.steps.iter().map(|s| s.status).collect::<Vec<_>>(), ["ok", "ok"], "{:?}", r.steps);
    assert_eq!(r.steps.iter().map(|s| s.verified).collect::<Vec<_>>(), [Some(true), Some(true)]);
    assert!(!r.steps[0].msg.contains(SECRET), "CLI output must be scrubbed: {}", r.steps[0].msg);
    assert!(r.undo_id.is_some());
    let after = std::fs::read(&claude_file).unwrap();
    assert_ne!(after, original);
    assert!(oc_file.exists());
    let info = undo_info(&root).unwrap();
    assert_eq!(info.files.len(), 2);
    // Someone changes the file afterwards: nothing is overwritten, not even the other file.
    std::fs::write(&claude_file, b"{\"changed\":true}").unwrap();
    let e = undo_last(&root).unwrap_err();
    assert!(e.contains(".claude.json"), "{e}");
    assert_eq!(std::fs::read(&claude_file).unwrap(), b"{\"changed\":true}");
    assert!(oc_file.exists());
    // It's back as it was left → undone: Claude as before, opencode.json (didn't exist) deleted.
    std::fs::write(&claude_file, &after).unwrap();
    undo_last(&root).unwrap();
    assert_eq!(std::fs::read(&claude_file).unwrap(), original);
    assert!(!oc_file.exists());
    assert!(undo_info(&root).is_none());
    assert!(undo_last(&root).is_err());
    // A step that changes nothing leaves no undo entry.
    let r = apply(&env, &Change::Remove { name: "nope".into(), targets: targets.clone(), include_local: false }, &no_source, &root, &fake_claude).unwrap();
    assert!(r.undo_id.is_none());
    // Rotation: 12 changes → at most 10 copies per file and 10 entries.
    for i in 0..12 {
        let mut d = stdio_input("rot");
        d.args = vec![format!("v{i}")];
        apply(&env, &Change::Add { def: d, targets: targets.clone(), replace: true }, &no_source, &root, &fake_claude).unwrap();
    }
    assert_eq!(read_journal(&root).len(), 10);
    for d in std::fs::read_dir(root.join("files")).unwrap().flatten() {
        let n = std::fs::read_dir(d.path()).unwrap().count();
        assert!(n <= 2 * KEEP_SNAPSHOTS, "{} has {n} snapshots", d.path().display());
    }
    // And the last one can be undone: «rot» goes back to v10.
    undo_last(&root).unwrap();
    let v: Value = serde_json::from_slice(&std::fs::read(&claude_file).unwrap()).unwrap();
    assert_eq!(v["mcpServers"]["rot"]["args"], json!(["v10"]));
    let _ = std::fs::remove_dir_all(&h);
}

#[test]
fn failed_cli_reports_and_keeps_going() {
    let h = fake_home("fail");
    let env = env_of(&h);
    let root = h.join("backups");
    let fail = |_: &CliOp| -> Result<(bool, String), String> { Ok((false, format!("boom {SECRET}"))) };
    let r = apply(&env, &Change::Add { def: stdio_input("new1"), targets: ids(&h), replace: false }, &no_source, &root, &fail).unwrap();
    // Claude no longer goes through a CLI to add; Codex fails and leaves nothing behind.
    assert_eq!(r.steps.iter().map(|s| s.status).collect::<Vec<_>>(), ["ok", "failed", "ok"]);
    assert!(r.steps[1].msg.contains("boom") && !r.steps[1].msg.contains(SECRET), "{}", r.steps[1].msg);
    assert!(!std::fs::read_to_string(h.join(".codex-b").join("config.toml")).unwrap().contains("new1"));
    let _ = std::fs::remove_dir_all(&h);
}

const OC: &str = r#"{
  "$schema": "https://opencode.ai/config.json",
  // theme picked by hand
  "theme": "tokyonight",
  "mcp": {
    /* the unity one */
    "unityMCP": {
      "type": "remote",
      "url": "http://localhost:8080/mcp", // local
      "enabled": true
    },
    "other": { "type": "local", "command": ["x"] },
  },
  "provider": {} // end
}
"#;

/// Name order from the file isn't guaranteed (serde_json sorts); they're compared sorted.
fn names(t: &str) -> Vec<String> {
    let mut v: Vec<String> = parse_opencode(t).unwrap().into_iter().map(|d| d.name).collect();
    v.sort();
    v
}

#[test]
fn jsonc_edit_keeps_comments_and_format() {
    let v = json!({"type":"local","command":["npx","-y","pkg"],"enabled":true});
    // Add
    let a = jsonc::set_mcp(OC, "github", &v).unwrap();
    for keep in ["// theme picked by hand", "/* the unity one */", "// local", "// end", "\"theme\": \"tokyonight\""] {
        assert!(a.contains(keep), "lost {keep:?}:\n{a}");
    }
    assert_eq!(names(&a), ["github", "other", "unityMCP"]);
    assert!(a.contains("\n    \"github\": {\n      \"command\": ["), "indent:\n{a}");
    assert!(a.find("\"github\"").unwrap() > a.find("\"other\"").unwrap(), "new member goes last");
    assert_eq!(&a[..a.find("\"other\"").unwrap()], &OC[..OC.find("\"other\"").unwrap()], "text before must not change");
    // Replace
    let b = jsonc::set_mcp(&a, "unityMCP", &json!({"type":"remote","url":"http://h/mcp"})).unwrap();
    assert!(b.contains("/* the unity one */") && b.contains("// end"));
    assert_eq!(parse_opencode(&b).unwrap().into_iter().find(|d| d.name == "unityMCP").unwrap().url.as_deref(), Some("http://h/mcp"));
    // Remove (in the middle, at the end, the only one)
    let c = jsonc::remove_mcp(&a, "other").unwrap();
    assert_eq!(names(&c), ["github", "unityMCP"]);
    assert!(c.contains("// theme picked by hand") && c.contains("// end"));
    assert!(!c.contains("\"other\""));
    let d = jsonc::remove_mcp(&c, "github").unwrap();
    assert_eq!(names(&d), ["unityMCP"]);
    let e = jsonc::remove_mcp(&d, "unityMCP").unwrap();
    assert!(names(&e).is_empty());
    assert!(e.contains("// end") && e.contains("\"theme\""));
    assert!(jsonc::remove_mcp(&e, "unityMCP").is_err());
    // Removing and putting it back leaves the file as it was.
    assert_eq!(jsonc::remove_mcp(&a, "github").unwrap(), OC);
    // No mcp key, empty object, empty file, BOM
    let f = jsonc::set_mcp("{\n  \"theme\": \"x\" // c\n}\n", "g", &v).unwrap();
    assert_eq!(names(&f), ["g"]);
    assert!(f.contains("// c"));
    let g = jsonc::set_mcp("{ \"mcp\": {} }", "g", &v).unwrap();
    assert_eq!(names(&g), ["g"]);
    let h = jsonc::set_mcp("", "g", &v).unwrap();
    assert_eq!(names(&h), ["g"]);
    let i = jsonc::set_mcp("\u{feff}{\"mcp\":{\"a\":{\"type\":\"local\",\"command\":[\"a\"]}}}", "g", &v).unwrap();
    assert_eq!(names(&i), ["a", "g"]);
    // `opencode mcp add` format (2.2.5): mcp.servers.<name>
    let s = "{\n  \"mcp\": {\n    \"servers\": {\n      \"t3\": {\"type\":\"local\",\"command\":[\"z\"]}\n    }\n  }\n}\n";
    assert_eq!(names(s), ["t3"]);
    let s2 = jsonc::set_mcp(s, "t3", &v).unwrap();
    assert_eq!(parse_opencode(&s2).unwrap()[0].args, ["-y", "pkg"]);
    assert_eq!(names(&jsonc::remove_mcp(s, "t3").unwrap()).len(), 0);
    // If it already uses `mcp.servers`, the new one goes there too.
    let s3 = jsonc::set_mcp(s, "new_one", &v).unwrap();
    assert_eq!(names(&s3), ["new_one", "t3"]);
    assert!(s3.find("\"new_one\"").unwrap() > s3.find("\"servers\"").unwrap());
    // A string with braces and comments inside doesn't confuse the scanner.
    let tricky = "{\"mcp\":{\"a\":{\"type\":\"local\",\"command\":[\"echo\",\"} // { /*\"]}}}";
    let t2 = jsonc::set_mcp(tricky, "b", &v).unwrap();
    assert_eq!(names(&t2), ["a", "b"]);
    assert_eq!(parse_opencode(&t2).unwrap().into_iter().find(|d| d.name == "a").unwrap().args, ["} // { /*"]);
}

#[test]
fn npm_shim_is_unwrapped() {
    let d = tmp("shim");
    let exe = d.join("node_modules").join("@opencode").join("cli").join("bin");
    std::fs::create_dir_all(&exe).unwrap();
    std::fs::write(exe.join("opencode.exe"), b"").unwrap();
    let shim = "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\nCALL :find_dp0\r\n\"%dp0%\\node_modules\\@opencode\\cli\\bin\\opencode.exe\"   %*\r\n";
    let (p, pre) = unwrap_cmd_shim(&d.join("opencode.cmd"), shim).unwrap();
    assert_eq!(p, exe.join("opencode.exe"));
    assert!(pre.is_empty());
    std::fs::create_dir_all(d.join("node_modules").join("pkg")).unwrap();
    std::fs::write(d.join("node_modules").join("pkg").join("cli.js"), b"").unwrap();
    std::fs::write(d.join("node.exe"), b"").unwrap();
    let node_shim = "@IF EXIST \"%~dp0\\node.exe\" (\r\n  \"%~dp0\\node.exe\"  \"%~dp0\\node_modules\\pkg\\cli.js\" %*\r\n)";
    let (p, pre) = unwrap_cmd_shim(&d.join("x.cmd"), node_shim).unwrap();
    // The shim's own node.exe (empty here) wins; the script goes before the arguments.
    assert!(p.ends_with("node.exe"));
    assert_eq!(pre, [d.join("node_modules").join("pkg").join("cli.js").to_string_lossy().into_owned()]);
    assert!(unwrap_cmd_shim(&d.join("y.cmd"), "@echo hi").is_none());
    let _ = std::fs::remove_dir_all(&d);
}

/// REAL end-to-end test with NEW TEST accounts (never the user's):
/// `%USERPROFILE%\.claude-orchtest`, `%USERPROFILE%\.codex-orchtest`, opencode in a temporary folder. Deleted at the end.
/// `cargo test --bin orchestra real_e2e_isolated -- --ignored --nocapture`
#[test]
#[ignore]
fn real_e2e_isolated() {
    let home = PathBuf::from(std::env::var("USERPROFILE").unwrap());
    let cl = home.join(".claude-orchtest");
    let cx = home.join(".codex-orchtest");
    assert!(!cl.exists() && !cx.exists(), "test folders already exist; remove them first");
    std::fs::create_dir_all(&cl).unwrap();
    std::fs::create_dir_all(&cx).unwrap();
    let oc = tmp("e2e-oc");
    let root = tmp("e2e-backups");
    let env = Env { home: &home, opencode_dir: oc.join("opencode") };
    let cleanup = || {
        let _ = std::fs::remove_dir_all(&cl);
        let _ = std::fs::remove_dir_all(&cx);
        let _ = std::fs::remove_dir_all(&oc);
        let _ = std::fs::remove_dir_all(&root);
    };
    let r = std::panic::catch_unwind(|| {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("mcp_manager").join("fake_mcp.ps1");
        let def = DefInput {
            name: "orchtest-fake".into(),
            transport: "stdio".into(),
            command: Some("powershell".into()),
            args: vec!["-NoProfile".into(), "-ExecutionPolicy".into(), "Bypass".into(), "-File".into(), script.to_string_lossy().into_owned()],
            env: vec![Kv { key: "FAKE_MODE".into(), value: "ok".into() }, Kv { key: "FAKE_SECRET".into(), value: SECRET.into() }],
            ..Default::default()
        };
        let targets = vec![format!("claude:{}", cl.display()), format!("codex:{}", cx.display()), "opencode:global".into()];
        // A real account has been used before: let Claude write its first-run state now, so it is not mistaken for a
        // change made after the apply (Orchestra writes Claude's entry itself, without running Claude).
        let _ = run_cli(&CliOp { program: "claude", args: vec!["mcp".into(), "list".into()], env: vec![("CLAUDE_CONFIG_DIR".into(), cl.to_string_lossy().into_owned())], cwd: None });
        let change = Change::Add { def, targets: targets.clone(), replace: false };
        for s in plan(&env, &change, &no_source).unwrap() {
            println!("PLAN {} {}: {}", s.public.account_id, s.public.action, s.public.lines.join(" | "));
        }
        let r = apply(&env, &change, &no_source, &root, &run_cli).unwrap();
        for s in &r.steps {
            println!("APPLY {} {} verified={:?}: {}", s.account_id, s.status, s.verified, s.msg);
        }
        assert!(r.steps.iter().all(|s| s.status == "ok" && s.verified == Some(true)), "{:?}", r.steps);
        let claude_env = vec![("CLAUDE_CONFIG_DIR".to_string(), cl.to_string_lossy().into_owned())];
        let codex_env = vec![("CODEX_HOME".to_string(), cx.to_string_lossy().into_owned())];
        let cli = |p: &'static str, a: &[&str], e: &[(String, String)]| run_cli(&CliOp { program: p, args: a.iter().map(|s| s.to_string()).collect(), env: e.to_vec(), cwd: None }).unwrap();
        let (_, out) = cli("claude", &["mcp", "list"], &claude_env);
        println!("claude mcp list: {}", short_msg(&out, &[SECRET.into()]));
        assert!(out.contains("orchtest-fake"), "{out}");
        let (_, out) = cli("codex", &["mcp", "list", "--json"], &codex_env);
        let list = parse_codex_list(&out).unwrap();
        println!("codex mcp list --json: {:?}", list.iter().map(|d| (&d.name, &d.command)).collect::<Vec<_>>());
        assert!(list.iter().any(|d| d.name == "orchtest-fake" && d.env.iter().any(|(k, v)| k == "FAKE_SECRET" && v == SECRET)));
        // opencode with its TEST config (XDG_*), never the real one.
        let oc_env: Vec<(String, String)> = [("XDG_CONFIG_HOME", ""), ("XDG_DATA_HOME", "data"), ("XDG_STATE_HOME", "state")]
            .iter()
            .map(|(k, sub)| (k.to_string(), oc.join(sub).to_string_lossy().trim_end_matches('\\').to_string()))
            .collect();
        // `opencode mcp list` (2.2.5) only shows the state of servers already started; the loaded config comes from
        // `debug config` (which normalizes `mcp.<name>` to `mcp.servers.<name>`).
        let (_, out) = cli("opencode", &["debug", "config", "--standalone"], &oc_env);
        let path_json = serde_json::to_string(&env.opencode_dir.join("opencode.json").to_string_lossy()).unwrap();
        let loaded = out.contains("\"orchtest-fake\"") && out.contains(&path_json);
        println!("opencode debug config: test file loaded with orchtest-fake = {loaded}");
        assert!(loaded, "{out}");
        // Probe with the definition left in each account.
        let (cdef, cenv) = find_def(&home, &targets[0], "user", "orchtest-fake", None).unwrap();
        println!("probe claude: {:?}", probe_def(&cdef, &cenv, Duration::from_secs(15)));
        // Undo: the three files go back to how they were.
        let u = undo_last(&root).unwrap();
        println!("UNDO {}: {:?}", u.summary, u.files);
        let (_, out) = cli("claude", &["mcp", "list"], &claude_env);
        assert!(!out.contains("orchtest-fake"), "after undo: {out}");
        let (_, out) = cli("codex", &["mcp", "list", "--json"], &codex_env);
        assert!(!parse_codex_list(&out).unwrap().iter().any(|d| d.name == "orchtest-fake"));
        println!("after undo: absent in claude and codex; opencode file exists = {}", env.opencode_dir.join("opencode.json").exists());
        // Again, and remove with the real function.
        apply(&env, &change, &no_source, &root, &run_cli).unwrap();
        let r = apply(&env, &Change::Remove { name: "orchtest-fake".into(), targets: targets.clone(), include_local: false }, &no_source, &root, &run_cli).unwrap();
        for s in &r.steps {
            println!("REMOVE {} {} verified={:?}: {}", s.account_id, s.status, s.verified, s.msg);
        }
        assert!(r.steps.iter().all(|s| s.status == "ok" && s.verified == Some(true)), "{:?}", r.steps);
        let (_, out) = cli("codex", &["mcp", "list", "--json"], &codex_env);
        assert!(!parse_codex_list(&out).unwrap().iter().any(|d| d.name == "orchtest-fake"));
    });
    cleanup();
    assert!(!cl.exists() && !cx.exists(), "cleanup failed");
    println!("test folders removed");
    if let Err(e) = r {
        std::panic::resume_unwind(e);
    }
}

#[test]
fn add_in_local_or_project_scope_is_claude_only_and_written_in_place() {
    let h = fake_home("scope");
    let env = env_of(&h);
    let root = h.join("backups");
    let proj = h.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let mut d = stdio_input("db");
    d.scope = Some("project".into());
    d.project_path = Some(proj.to_string_lossy().into_owned());
    let steps = plan(&env, &Change::Add { def: d.clone(), targets: ids(&h), replace: false }, &no_source).unwrap();
    // Claude: its .mcp.json, written by Orchestra (no CLI, so no value on a command line).
    let s = &steps[0].public;
    assert_eq!(s.blocked, None, "{s:?}");
    assert_eq!(PathBuf::from(&s.file), proj.join(".mcp.json"));
    assert!(s.lines[0].starts_with(".mcp.json: mcpServers.db = {"), "{:?}", s.lines);
    assert!(!s.lines.join(" ").contains(SECRET));
    assert!(matches!(&steps[0].ops[..], [Op::JsonSet { .. }]), "{:?}", steps[0].ops);
    // Codex and opencode: they don't have that scope → blocked with the reason, nothing to run.
    for s in &steps[1..] {
        assert!(s.public.blocked.as_deref().is_some_and(|b| b.contains("only has a global one")), "{:?}", s.public);
        assert!(s.ops.is_empty());
    }
    let r = apply(&env, &Change::Add { def: d.clone(), targets: vec![ids(&h)[0].clone()], replace: false }, &no_source, &root, &no_cli).unwrap();
    assert_eq!((r.steps[0].status, r.steps[0].verified), ("ok", Some(true)), "{:?}", r.steps);
    let v: Value = serde_json::from_str(&std::fs::read_to_string(proj.join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(v["mcpServers"]["db"]["env"]["GITHUB_TOKEN"], SECRET);
    // Already in the .mcp.json with the same definition → nothing to do.
    let steps = plan(&env, &Change::Add { def: d.clone(), targets: vec![ids(&h)[0].clone()], replace: false }, &no_source).unwrap();
    assert_eq!(steps[0].public.action, "skip", "{:?}", steps[0].public);
    // local: the account's .claude.json, under projects[<folder>]; a key already there (other slashes) is reused.
    d.scope = Some("local".into());
    let claude_file = h.join(".claude-a").join(".claude.json");
    let mut cj: Value = serde_json::from_str(&std::fs::read_to_string(&claude_file).unwrap()).unwrap();
    // As Claude may have it: other case and a trailing slash (Windows paths compare without case).
    let key = format!("{}/", proj.to_string_lossy().replace('\\', "/").to_uppercase());
    cj["projects"][key.as_str()] = json!({"allowedTools": []});
    std::fs::write(&claude_file, cj.to_string()).unwrap();
    let steps = plan(&env, &Change::Add { def: d.clone(), targets: vec![ids(&h)[0].clone()], replace: false }, &no_source).unwrap();
    assert!(steps[0].public.lines[0].starts_with(".claude.json: projects["), "{:?}", steps[0].public.lines);
    assert!(steps[0].public.file.ends_with(".claude.json"));
    let r = apply(&env, &Change::Add { def: d.clone(), targets: vec![ids(&h)[0].clone()], replace: false }, &no_source, &root, &no_cli).unwrap();
    assert_eq!((r.steps[0].status, r.steps[0].verified), ("ok", Some(true)), "{:?}", r.steps);
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&claude_file).unwrap()).unwrap();
    assert_eq!(v["projects"][key.as_str()]["mcpServers"]["db"]["env"]["GITHUB_TOKEN"], SECRET);
    assert_eq!(v["projects"][key.as_str()]["allowedTools"], json!([]), "the rest of the project entry stays");
    assert_eq!(v["projects"].as_object().unwrap().len(), 2, "no second key for the same folder: {v}");
    d.project_path = None;
    let steps = plan(&env, &Change::Add { def: d, targets: vec![ids(&h)[0].clone()], replace: false }, &no_source).unwrap();
    assert!(steps[0].public.blocked.is_some());
    let _ = std::fs::remove_dir_all(&h);
}

/// Review v3, serious 5: the same MCP in user and in a project's local. «Remove» touches only the user one (the
/// account file, `--scope user`) and warns that the local one stays.
#[test]
fn remove_with_user_and_local_touches_only_user_and_says_so() {
    let h = tmp("rm2scopes");
    let cl = h.join(".claude-a");
    std::fs::create_dir_all(&cl).unwrap();
    let gh = json!({"type":"stdio","command":"npx","args":["-y","gh"]});
    std::fs::write(cl.join(".claude.json"), json!({"mcpServers": {"github": gh}, "projects": {"C:/Dev/game": {"mcpServers": {"github": gh}}}}).to_string()).unwrap();
    std::fs::create_dir_all(h.join("oc")).unwrap();
    let env = env_of(&h);
    let id = format!("claude:{}", cl.display());
    let steps = plan(&env, &Change::Remove { name: "github".into(), targets: vec![id], include_local: false }, &no_source).unwrap();
    assert_eq!(steps[0].public.action, "remove");
    assert_eq!(steps[0].public.file, cl.join(".claude.json").to_string_lossy());
    assert!(steps[0].public.lines[0].ends_with("claude mcp remove github --scope user"), "{:?}", steps[0].public.lines);
    assert!(steps[0].public.note.as_deref().unwrap_or("").contains("local scope"), "{:?}", steps[0].public.note);
    let _ = std::fs::remove_dir_all(&h);
}

/// Serious 4: «Match» to a version an account already has doesn't touch it (no changes); one with another version is replaced.
#[test]
fn equalize_skips_accounts_that_already_have_the_version() {
    let h = fake_home("equal");
    let env = env_of(&h);
    let src = |_: &SourceRef| -> Result<RawDef, String> {
        let mut d = def_from_input(&DefInput { name: "github".into(), transport: "stdio".into(), command: Some("npx".into()), args: vec!["-y".into(), "other".into()], env: vec![Kv { key: "GITHUB_TOKEN".into(), value: SECRET.into() }], ..Default::default() }).unwrap();
        d.scope = "user";
        Ok(d)
    };
    let from = SourceRef { account_id: ids(&h)[0].clone(), scope: "user".into(), name: "github".into(), project_path: None };
    let steps = plan(&env, &Change::Copy { from, targets: vec![ids(&h)[0].clone(), ids(&h)[2].clone()], replace: true, include_local: false }, &src).unwrap();
    assert_eq!(steps.iter().map(|s| s.public.action).collect::<Vec<_>>(), ["skip", "add"]);
    assert!(steps[0].public.note.as_deref().unwrap().contains("same definition"));
    let _ = std::fs::remove_dir_all(&h);
}

/// Review v4, serious 4: «Remove» with the include-local option also removes each project's copy with
/// `claude mcp remove <name> --scope local` launched IN that folder (the CLI decides the project from the current folder).
#[test]
fn remove_including_local_runs_local_remove_in_each_project_folder() {
    let h = tmp("rmlocal");
    let cl = h.join(".claude-a");
    std::fs::create_dir_all(&cl).unwrap();
    let gh = json!({"type":"stdio","command":"npx","args":["-y","gh"]});
    std::fs::write(cl.join(".claude.json"), json!({"mcpServers": {"github": gh}, "projects": {"C:/Dev/game": {"mcpServers": {"github": gh}}, "C:/Dev/web": {"mcpServers": {"other": gh}}}}).to_string()).unwrap();
    std::fs::create_dir_all(h.join("oc")).unwrap();
    let env = env_of(&h);
    let id = format!("claude:{}", cl.display());
    let steps = plan(&env, &Change::Remove { name: "github".into(), targets: vec![id.clone()], include_local: true }, &no_source).unwrap();
    let l = &steps[0].public.lines;
    assert_eq!(l.len(), 2, "{l:?}");
    assert!(l[0].ends_with("claude mcp remove github --scope user"), "{l:?}");
    assert!(l[1].starts_with("cd C:/Dev/game && ") && l[1].ends_with("claude mcp remove github --scope local"), "{l:?}");
    match &steps[0].ops[1] {
        Op::Cli(op) => assert_eq!(op.cwd.as_deref(), Some("C:/Dev/game")),
        o => panic!("{o:?}"),
    }
    // Only in local: without the option it's skipped; with it, the project's one is removed.
    std::fs::write(cl.join(".claude.json"), json!({"projects": {"C:/Dev/game": {"mcpServers": {"github": gh}}}}).to_string()).unwrap();
    let s0 = plan(&env, &Change::Remove { name: "github".into(), targets: vec![id.clone()], include_local: false }, &no_source).unwrap();
    assert_eq!(s0[0].public.action, "skip");
    let s1 = plan(&env, &Change::Remove { name: "github".into(), targets: vec![id], include_local: true }, &no_source).unwrap();
    assert_eq!(s1[0].public.action, "remove");
    assert_eq!(s1[0].public.lines.len(), 1);
    let _ = std::fs::remove_dir_all(&h);
}

/// «Match» with the include-local option: removes the local copies with a DIFFERENT version (they'd keep winning in their
/// folder); those that already have the chosen version stay.
#[test]
fn equalize_including_local_removes_only_differing_local_copies() {
    let h = tmp("eqlocal");
    let cl = h.join(".claude-a");
    std::fs::create_dir_all(&cl).unwrap();
    let a = json!({"type":"stdio","command":"npx","args":["-y","gh"]});
    let b = json!({"type":"stdio","command":"npx","args":["-y","gh@0.5.0"]});
    std::fs::write(cl.join(".claude.json"), json!({"mcpServers": {"github": b}, "projects": {"C:/Dev/old": {"mcpServers": {"github": b}}, "C:/Dev/new": {"mcpServers": {"github": a}}}}).to_string()).unwrap();
    std::fs::create_dir_all(h.join("oc")).unwrap();
    let env = env_of(&h);
    let id = format!("claude:{}", cl.display());
    let src = |_: &SourceRef| -> Result<RawDef, String> {
        let mut d = def_from_input(&DefInput { name: "github".into(), transport: "stdio".into(), command: Some("npx".into()), args: vec!["-y".into(), "gh".into()], ..Default::default() }).unwrap();
        d.scope = "user";
        Ok(d)
    };
    let from = SourceRef { account_id: "claude:elsewhere".into(), scope: "user".into(), name: "github".into(), project_path: None };
    let steps = plan(&env, &Change::Copy { from: from.clone(), targets: vec![id.clone()], replace: true, include_local: true }, &src).unwrap();
    let l = &steps[0].public.lines;
    assert_eq!(steps[0].public.action, "replace");
    assert!(l.iter().any(|x| x.starts_with("cd C:/Dev/old && ") && x.ends_with("--scope local")), "{l:?}");
    assert!(!l.iter().any(|x| x.contains("C:/Dev/new")), "the one that's already A stays: {l:?}");
    let s0 = plan(&env, &Change::Copy { from, targets: vec![id], replace: true, include_local: false }, &src).unwrap();
    assert!(!s0[0].public.lines.iter().any(|x| x.contains("--scope local")));
    let _ = std::fs::remove_dir_all(&h);
}

// ---------- v7: state actions (Approve / Turn on / Turn off), on test files ----------

fn no_cli(_: &CliOp) -> Result<(bool, String), String> {
    Err("no CLI in state actions".into())
}

#[test]
fn approve_writes_settings_local_like_claude_code_and_undoes() {
    let h = fake_home("approve");
    let env = env_of(&h);
    let root = h.join("backups");
    let proj = h.join("proj");
    std::fs::create_dir_all(proj.join(".claude")).unwrap();
    std::fs::write(proj.join(".mcp.json"), r#"{"mcpServers":{"postgres":{"command":"pg"}}}"#).unwrap();
    let local = proj.join(".claude").join("settings.local.json");
    // There's already something in settings.local.json (permissions): kept as is, only the list is added.
    let before = "{\n  \"permissions\": {\n    \"allow\": [\"Bash(ls)\"]\n  }\n}\n";
    std::fs::write(&local, before).unwrap();
    let ch = Change::Approve { account_id: ids(&h)[0].clone(), name: "postgres".into(), project_path: proj.to_string_lossy().into_owned() };
    // Preview: the exact file and the resulting list.
    let p = plan(&env, &ch, &no_source).unwrap();
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].public.file, local.to_string_lossy());
    assert_eq!(p[0].public.lines, vec![r#"["enabledMcpjsonServers"] = ["postgres"]"#.to_string()]);
    let r = apply(&env, &ch, &no_source, &root, &no_cli).unwrap();
    assert_eq!(r.steps[0].status, "ok", "{:?}", r.steps);
    assert_eq!(r.steps[0].verified, Some(true));
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&local).unwrap()).unwrap();
    assert_eq!(v["enabledMcpjsonServers"], json!(["postgres"]));
    assert_eq!(v["permissions"]["allow"], json!(["Bash(ls)"]));
    // The view's reader already reports it as approved.
    let cf = crate::mcp_manager::parse_claude_file("{}").unwrap();
    let (defs, _) = crate::mcp_manager::project_defs(&cf, None, &[proj.to_string_lossy().into_owned()]);
    assert_eq!(defs.iter().find(|d| d.name == "postgres").unwrap().enabled, Some(true));
    // Undo: the file is back exactly as before.
    assert_eq!(undo_info(&root).unwrap().summary, "approve postgres");
    undo_last(&root).unwrap();
    assert_eq!(std::fs::read_to_string(&local).unwrap(), before);
    // Without settings.local.json: it's created, and undo deletes it.
    std::fs::remove_file(&local).unwrap();
    apply(&env, &ch, &no_source, &root, &no_cli).unwrap();
    assert!(local.exists());
    undo_last(&root).unwrap();
    assert!(!local.exists());
}

#[test]
fn turn_off_and_on_in_claude_json_per_project() {
    let h = fake_home("toggle");
    let env = env_of(&h);
    let root = h.join("backups");
    let file = h.join(".claude-a").join(".claude.json");
    let original = std::fs::read_to_string(&file).unwrap();
    let off = Change::SetEnabled { account_id: ids(&h)[0].clone(), name: "onlylocal".into(), scope: "local".into(), project_path: Some(r"C:\p".into()), on: false };
    let p = plan(&env, &off, &no_source).unwrap();
    assert_eq!(p[0].public.lines, vec![r#"["projects"]["C:/p"]["disabledMcpServers"] = ["onlylocal"]"#.to_string()], "uses the project key as Claude writes it");
    let r = apply(&env, &off, &no_source, &root, &no_cli).unwrap();
    assert_eq!((r.steps[0].status, r.steps[0].verified), ("ok", Some(true)), "{:?}", r.steps);
    let cf = crate::mcp_manager::parse_claude_file(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(cf.defs.iter().find(|d| d.name == "onlylocal").unwrap().enabled, Some(false), "the reader sees it off");
    // Turn on: it leaves the list; the rest of the file (the user MCP with its secret) stays the same.
    let on = Change::SetEnabled { account_id: ids(&h)[0].clone(), name: "onlylocal".into(), scope: "local".into(), project_path: Some("C:/p".into()), on: true };
    apply(&env, &on, &no_source, &root, &no_cli).unwrap();
    let cf = crate::mcp_manager::parse_claude_file(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(cf.defs.iter().find(|d| d.name == "onlylocal").unwrap().enabled, Some(true));
    assert!(std::fs::read_to_string(&file).unwrap().contains(SECRET));
    // Already on: nothing to do (note, no steps).
    let p = plan(&env, &on, &no_source).unwrap();
    assert!(p[0].ops.is_empty() && p[0].public.note.as_deref() == Some("already on"));
    // Undo twice → the original file.
    undo_last(&root).unwrap();
    undo_last(&root).unwrap();
    let back: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(back, serde_json::from_str::<Value>(&original).unwrap());
    // Codex: blocked with the reason; opencode: the server's `enabled`.
    let cx = Change::SetEnabled { account_id: ids(&h)[1].clone(), name: "github".into(), scope: "user".into(), project_path: None, on: false };
    assert!(plan(&env, &cx, &no_source).unwrap()[0].public.blocked.as_deref().unwrap().contains("config.toml"));
    std::fs::write(h.join("oc").join("opencode.json"), "{\n  // comment\n  \"mcp\": {\n    \"x\": { \"type\": \"local\", \"command\": [\"x\"] }\n  }\n}\n").unwrap();
    let oc = Change::SetEnabled { account_id: "opencode:global".into(), name: "x".into(), scope: "global".into(), project_path: None, on: false };
    let r = apply(&env, &oc, &no_source, &root, &no_cli).unwrap();
    assert_eq!((r.steps[0].status, r.steps[0].verified), ("ok", Some(true)), "{:?}", r.steps);
    let t = std::fs::read_to_string(h.join("oc").join("opencode.json")).unwrap();
    assert!(t.contains("// comment") && t.contains("\"enabled\": false"), "{t}");
}

#[test]
fn jsonc_set_path_keeps_the_rest() {
    let t = "{\n  \"a\": 1,\n  \"projects\": {\n    \"C:/p\": {\n      \"allowedTools\": []\n    }\n  }\n}\n";
    let out = jsonc::set_path(t, &["projects", "C:/p", "disabledMcpServers"], &json!(["x"])).unwrap();
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["projects"]["C:/p"]["disabledMcpServers"], json!(["x"]));
    assert!(out.starts_with("{\n  \"a\": 1,\n  \"projects\""), "{out}");
    let out2 = jsonc::set_path(&out, &["projects", "C:/q", "disabledMcpServers"], &json!([])).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&out2).unwrap()["projects"]["C:/q"]["disabledMcpServers"], json!([]));
    assert_eq!(jsonc::set_path("", &["k"], &json!(["n"])).unwrap(), "{\n  \"k\": [\n    \"n\"\n  ]\n}\n");
}

// ---------- secrets never on a command line (Codex placeholders, Claude written in place, backups ACL) ----------

/// Double of `codex mcp add/remove`: writes config.toml the way codex 0.13x does (checked by hand in an isolated
/// CODEX_HOME): `[mcp_servers.<name>]` with command/args, `[mcp_servers.<name>.env]`, or url/bearer_token_env_var.
/// Every call is recorded, so a test can check every argument any CLI was given.
fn fake_codex(home: &Path, calls: &RefCell<Vec<CliOp>>, op: &CliOp) -> Result<(bool, String), String> {
    calls.borrow_mut().push(op.clone());
    let dir = op.env.iter().find(|(k, _)| k == "CODEX_HOME").map(|(_, v)| PathBuf::from(v)).unwrap_or_else(|| home.join(".codex"));
    let f = dir.join("config.toml");
    let mut doc: toml_edit::DocumentMut = std::fs::read_to_string(&f).unwrap_or_default().parse().unwrap();
    let name = op.args[2].clone();
    match op.args[1].as_str() {
        "add" => {
            let mut t = toml_edit::Table::new();
            let mut env = toml_edit::Table::new();
            let mut i = 3;
            while i < op.args.len() {
                match op.args[i].as_str() {
                    "--env" => {
                        let (k, v) = op.args[i + 1].split_once('=').unwrap();
                        env.insert(k, toml_edit::value(v));
                        i += 2;
                    }
                    "--url" => {
                        t.insert("url", toml_edit::value(op.args[i + 1].clone()));
                        i += 2;
                    }
                    "--bearer-token-env-var" => {
                        t.insert("bearer_token_env_var", toml_edit::value(op.args[i + 1].clone()));
                        i += 2;
                    }
                    "--" => {
                        t.insert("command", toml_edit::value(op.args[i + 1].clone()));
                        let mut a = toml_edit::Array::new();
                        for x in &op.args[i + 2..] {
                            a.push(x.as_str());
                        }
                        t.insert("args", toml_edit::value(a));
                        break;
                    }
                    other => panic!("unexpected {other}"),
                }
            }
            if !env.is_empty() {
                t.insert("env", toml_edit::Item::Table(env));
            }
            if doc.get("mcp_servers").is_none() {
                let mut m = toml_edit::Table::new();
                m.set_implicit(true);
                doc.insert("mcp_servers", toml_edit::Item::Table(m));
            }
            doc["mcp_servers"][name.as_str()] = toml_edit::Item::Table(t);
        }
        "remove" => {
            doc["mcp_servers"].as_table_like_mut().unwrap().remove(&name);
        }
        _ => panic!(),
    }
    std::fs::write(&f, doc.to_string()).unwrap();
    Ok((true, "Added".into()))
}

use std::cell::RefCell;

/// A value with everything TOML and JSON must escape.
const NASTY: &str = "q\"uo'te\\back\u{e9}\ttab";

fn secret_stdio(name: &str) -> DefInput {
    let mut d = stdio_input(name);
    d.env.push(Kv { key: "NASTY".into(), value: NASTY.into() });
    d.args.push("--api-key=argS3cretVALUE".into());
    d
}

#[test]
fn no_secret_reaches_any_command_line_and_the_values_are_written() {
    let h = fake_home("argv");
    let env = env_of(&h);
    let root = h.join("backups");
    let calls = RefCell::new(Vec::new());
    let run = |op: &CliOp| fake_codex(&h, &calls, op);
    let targets = ids(&h)[..2].to_vec(); // Claude (has a different github) and Codex (has one too)
    let r = apply(&env, &Change::Add { def: secret_stdio("github"), targets, replace: true }, &no_source, &root, &run).unwrap();
    assert_eq!(r.steps.iter().map(|s| (s.status, s.verified)).collect::<Vec<_>>(), [("ok", Some(true)), ("ok", Some(true))], "{:?}", r.steps);
    // Not a single argument of any CLI call carries a secret (Claude makes none: it is written in place).
    let calls = calls.borrow();
    assert_eq!(calls.iter().map(|c| c.program).collect::<Vec<_>>(), ["codex"]);
    for c in calls.iter() {
        for a in &c.args {
            for s in [SECRET, NASTY, "argS3cretVALUE"] {
                assert!(!a.contains(s), "{s} on {}'s command line: {:?}", c.program, c.args);
            }
        }
    }
    // Codex: the real values are in config.toml, no placeholder is left, the rest of the file is kept.
    let toml = std::fs::read_to_string(h.join(".codex-b").join("config.toml")).unwrap();
    assert!(!toml.contains(PLACEHOLDER), "{toml}");
    assert!(toml.starts_with("model = \"x\""), "{toml}");
    let doc: toml_edit::DocumentMut = toml.parse().unwrap();
    let e = &doc["mcp_servers"]["github"];
    assert_eq!(e["env"]["GITHUB_TOKEN"].as_str(), Some(SECRET));
    assert_eq!(e["env"]["NASTY"].as_str(), Some(NASTY));
    assert_eq!(e["command"].as_str(), Some("npx"));
    let args: Vec<&str> = e["args"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
    assert_eq!(args, ["-y", "@modelcontextprotocol/server-github", "a b", "--api-key=argS3cretVALUE"]);
    assert!(doc["mcp_servers"].get("dotted.name").is_some());
    // Claude: the entry was replaced in place with the real values.
    let v: Value = serde_json::from_str(&std::fs::read_to_string(h.join(".claude-a").join(".claude.json")).unwrap()).unwrap();
    assert_eq!(v["mcpServers"]["github"]["env"]["NASTY"], NASTY);
    assert_eq!(v["projects"]["C:/p"]["mcpServers"]["onlylocal"]["command"], "x");
    let _ = std::fs::remove_dir_all(&h);
}

#[test]
fn seal_codex_replaces_every_value_and_keeps_the_rest() {
    let mut d = def_from_input(&secret_stdio("s")).unwrap();
    d.url = Some("https://user:pa55word@mcp.example.com/v1/mcp?key=abc123&flag&x=&y=2#frag".into());
    d.args.push(String::new());
    let (s, fills) = seal_codex(&d).unwrap();
    let real = |t: &str| fills.iter().find(|(p, _)| p == t).map(|(_, v)| v.clone());
    assert!(fills.iter().all(|(t, _)| t.len() == PLACEHOLDER.len() + 32 && t.starts_with(PLACEHOLDER)));
    assert_eq!(s.command, d.command, "the program itself is not a value");
    assert_eq!(s.env.len(), d.env.len());
    for ((k, v), (k2, t)) in d.env.iter().zip(&s.env) {
        assert_eq!((k, real(t).as_deref()), (k2, Some(v.as_str())));
    }
    assert_eq!(s.args.last().unwrap(), "", "an empty argument needs no placeholder");
    for (a, t) in d.args.iter().zip(&s.args).filter(|(a, _)| !a.is_empty()) {
        assert_eq!(real(t).as_deref(), Some(a.as_str()));
    }
    let u = s.url.unwrap();
    assert!(u.starts_with("https://user:orchsec") && u.contains("@mcp.example.com/orchsec"), "{u}");
    for secret in ["pa55word", "abc123", "flag", "frag", "=2", "/v1", "/mcp"] {
        assert!(!u.contains(secret), "{secret} left in {u}");
    }
    assert!(u.contains("&x=&y=orchsec"), "an empty query value stays empty: {u}");
    // Putting the values back gives the original URL.
    let mut back = u.clone();
    for (t, v) in &fills {
        back = back.replace(t.as_str(), v);
    }
    assert_eq!(Some(back), d.url.clone());
    // Fresh every time.
    let (s2, _) = seal_codex(&d).unwrap();
    assert_ne!(s2.env, s.env);
}

#[test]
fn codex_fill_writes_escaped_values_and_refuses_what_it_cannot_complete() {
    let fills = vec![("orchsecAAA".to_string(), NASTY.to_string()), ("orchsecBBB".to_string(), "--key=v".to_string())];
    let text = "a = 1\n\n[mcp_servers.s]\ncommand = \"node\"\nargs = [\"x.js\", \"orchsecBBB\"]\n\n[mcp_servers.s.env]\nK = \"orchsecAAA\" # kept comment\n\n[mcp_servers.other]\nurl = \"u\"\n";
    let out = codex_fill(text, "s", &fills).unwrap();
    let doc: toml_edit::DocumentMut = out.parse().unwrap();
    assert_eq!(doc["mcp_servers"]["s"]["env"]["K"].as_str(), Some(NASTY));
    assert_eq!(doc["mcp_servers"]["s"]["args"][1].as_str(), Some("--key=v"));
    assert!(out.contains("# kept comment") && out.starts_with("a = 1"), "{out}");
    let mut d = RawDef { name: "s".into(), transport: "stdio", command: Some("node".into()), ..Default::default() };
    d.args = vec!["x.js".into(), "--key=v".into()];
    d.env = vec![("K".into(), NASTY.into())];
    assert!(codex_entry_matches(&out, &d));
    d.env[0].1 = "other".into();
    assert!(!codex_entry_matches(&out, &d), "a different value is not a match");
    // A placeholder the CLI did not write, or one outside the entry, or no entry: refused, without quoting the file.
    let missing = vec![("orchsecZZZ".to_string(), "v".to_string())];
    assert!(codex_fill(text, "s", &missing).is_err());
    assert!(codex_fill(text, "nope", &fills).is_err());
    let outside = text.replace("url = \"u\"", "url = \"orchsecAAA\"");
    let e = codex_fill(&outside, "s", &fills).unwrap_err();
    assert!(!e.contains(NASTY) && !e.contains("orchsec"), "{e}");
}

#[test]
fn codex_failures_leave_no_placeholder_and_restore_the_previous_entry() {
    let h = fake_home("codexfail");
    let env = env_of(&h);
    let root = h.join("backups");
    let file = h.join(".codex-b").join("config.toml");
    let cx = vec![ids(&h)[1].clone()];
    // 1) The CLI writes and then fails (as on a timeout): a new entry is removed.
    let calls = RefCell::new(Vec::new());
    let wrote_then_failed = |op: &CliOp| {
        fake_codex(&h, &calls, op)?;
        Err("timed out".to_string())
    };
    let r = apply(&env, &Change::Add { def: secret_stdio("fresh"), targets: cx.clone(), replace: false }, &no_source, &root, &wrote_then_failed).unwrap();
    assert_eq!(r.steps[0].status, "failed");
    assert!(r.steps[0].msg.contains("removed"), "{}", r.steps[0].msg);
    let t = std::fs::read_to_string(&file).unwrap();
    assert!(!t.contains(PLACEHOLDER) && !t.contains("fresh"), "{t}");
    // 2) Replacing an existing entry, and the values cannot be written (the CLI kept none of the placeholders): the
    //    previous entry comes back as it was.
    let before = std::fs::read_to_string(&file).unwrap();
    let mangled = |op: &CliOp| {
        let mut o = op.clone();
        for a in &mut o.args {
            if a.contains(PLACEHOLDER) {
                *a = a.replace(PLACEHOLDER, "mangled");
            }
        }
        fake_codex(&h, &calls, &o)
    };
    let r = apply(&env, &Change::Add { def: secret_stdio("github"), targets: cx, replace: true }, &no_source, &root, &mangled).unwrap();
    assert_eq!(r.steps[0].status, "failed", "{:?}", r.steps);
    assert!(r.steps[0].msg.contains("put back"), "{}", r.steps[0].msg);
    let after = std::fs::read_to_string(&file).unwrap();
    assert!(!after.contains("mangled") && !after.contains(PLACEHOLDER), "{after}");
    let doc: toml_edit::DocumentMut = after.parse().unwrap();
    let was: toml_edit::DocumentMut = before.parse().unwrap();
    assert_eq!(doc["mcp_servers"]["github"].to_string(), was["mcp_servers"]["github"].to_string());
    assert_eq!(doc.to_string(), was.to_string(), "the rest of the file is as it was too");
    // 3) The CLI fails without writing anything: the existing entry is left alone (nothing to clean).
    let nothing = |_: &CliOp| -> Result<(bool, String), String> { Ok((false, "refused".into())) };
    let r = apply(&env, &Change::Add { def: secret_stdio("github"), targets: vec![ids(&h)[1].clone()], replace: true }, &no_source, &root, &nothing).unwrap();
    assert_eq!(r.steps[0].status, "failed");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), after);
    let _ = std::fs::remove_dir_all(&h);
}

#[test]
fn seal_url_edge_cases_round_trip() {
    for url in [
        "http://[::1]:8080/mcp?k=v",
        "https://host/a@b/c?x=1&x=2&y=a%26b",
        "host-without-scheme/path?k=v",
        "https://TOKEN@host",
        "https://host/",
        "https://host",
    ] {
        let mut fills = Vec::new();
        let mut tok = |v: &str| -> Result<String, String> {
            if v.is_empty() {
                return Ok(String::new());
            }
            let t = format!("{PLACEHOLDER}{}x", fills.len());
            fills.push((t.clone(), v.to_string()));
            Ok(t)
        };
        let sealed = seal_url(url, &mut tok).unwrap();
        let mut back = sealed.clone();
        for (t, v) in fills.iter().rev() {
            back = back.replacen(t.as_str(), v, 1);
        }
        assert_eq!(back, url, "sealed as {sealed}");
        for secret in ["TOKEN", "k=v", "a@b", "%26"] {
            assert!(!sealed.contains(secret) || !url.contains(secret), "{secret} left in {sealed}");
        }
    }
    let mut n = 0;
    let s = seal_url("http://[::1]:8080/mcp", &mut |v| {
        if v.is_empty() {
            return Ok(String::new());
        }
        n += 1;
        Ok(format!("T{n}"))
    })
    .unwrap();
    assert!(s.starts_with("http://[::1]:8080/"), "the host and port stay: {s}");
}

#[test]
fn an_unreadable_config_is_never_replaced() {
    let h = fake_home("unreadable");
    let env = env_of(&h);
    let root = h.join("backups");
    let file = h.join(".claude-a").join(".claude.json");
    // Not UTF-8 (or locked): reading fails with something other than "not found".
    let bytes = b"{\"mcpServers\": {}, \"x\": \"\xff\xfe\"}".to_vec();
    std::fs::write(&file, &bytes).unwrap();
    let r = apply(&env, &Change::Add { def: stdio_input("n"), targets: vec![ids(&h)[0].clone()], replace: false }, &no_source, &root, &no_cli).unwrap();
    assert_eq!(r.steps[0].status, "failed", "{:?}", r.steps);
    assert_eq!(std::fs::read(&file).unwrap(), bytes, "the file is untouched");
    let _ = std::fs::remove_dir_all(&h);
}

#[test]
fn duplicate_env_names_keep_the_last_value_like_codex() {
    let h = fake_home("dupenv");
    let env = env_of(&h);
    let root = h.join("backups");
    let calls = RefCell::new(Vec::new());
    let run = |op: &CliOp| fake_codex(&h, &calls, op);
    let mut d = stdio_input("dup");
    d.env.push(Kv { key: "GITHUB_TOKEN".into(), value: "second-value-1".into() });
    let r = apply(&env, &Change::Add { def: d, targets: vec![ids(&h)[1].clone()], replace: false }, &no_source, &root, &run).unwrap();
    assert_eq!(r.steps[0].status, "ok", "{:?}", r.steps);
    let doc: toml_edit::DocumentMut = std::fs::read_to_string(h.join(".codex-b").join("config.toml")).unwrap().parse().unwrap();
    assert_eq!(doc["mcp_servers"]["dup"]["env"]["GITHUB_TOKEN"].as_str(), Some("second-value-1"));
    let _ = std::fs::remove_dir_all(&h);
}

#[test]
fn claude_json_is_written_only_under_claudes_lock() {
    let h = fake_home("lock");
    let env = env_of(&h);
    let root = h.join("backups");
    let file = h.join(".claude-a").join(".claude.json");
    let original = std::fs::read(&file).unwrap();
    // A live Claude holds the lock (proper-lockfile: folder `<file>.lock`, fresh): nothing is written.
    let lock = PathBuf::from(format!("{}.lock", file.display()));
    std::fs::create_dir(&lock).unwrap();
    let r = apply(&env, &Change::Add { def: stdio_input("newone"), targets: vec![ids(&h)[0].clone()], replace: false }, &no_source, &root, &no_cli).unwrap();
    assert_eq!(r.steps[0].status, "failed", "{:?}", r.steps);
    assert!(r.steps[0].msg.contains("nothing written"), "{}", r.steps[0].msg);
    assert_eq!(std::fs::read(&file).unwrap(), original);
    std::fs::remove_dir(&lock).unwrap();
    let r = apply(&env, &Change::Add { def: stdio_input("newone"), targets: vec![ids(&h)[0].clone()], replace: false }, &no_source, &root, &no_cli).unwrap();
    assert_eq!(r.steps[0].status, "ok", "{:?}", r.steps);
    assert!(!lock.exists(), "the lock is released");
    let _ = std::fs::remove_dir_all(&h);
}

#[test]
fn a_symlinked_config_stays_a_link() {
    let h = tmp("symlink");
    let real = h.join("dotfiles").join("opencode.json");
    std::fs::create_dir_all(real.parent().unwrap()).unwrap();
    std::fs::write(&real, "{}").unwrap();
    let link = h.join("opencode.json");
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(&real, &link).is_ok();
    #[cfg(not(windows))]
    let made = std::os::unix::fs::symlink(&real, &link).is_ok();
    if !made {
        eprintln!("symlinks need Developer Mode or admin here: skipped");
        let _ = std::fs::remove_dir_all(&h);
        return;
    }
    set_json_key(&link, &["mcp", "x"], &json!({"type": "local"})).unwrap();
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    assert!(std::fs::read_to_string(&real).unwrap().contains("\"x\""));
    let _ = std::fs::remove_dir_all(&h);
}

#[cfg(windows)]
#[test]
fn backups_folder_is_restricted_to_the_current_user_old_files_included() {
    let h = fake_home("acl");
    let env = env_of(&h);
    let root = h.join("backups");
    // A folder an older Orchestra made, with a copy in it and the usual inherited permissions.
    let old = root.join("files").join("old.before");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, SECRET).unwrap();
    // With an explicit entry of its own for everyone: it must not keep it.
    let g = std::process::Command::new("icacls").arg(&old).args(["/grant", "*S-1-1-0:R"]).output().unwrap();
    assert!(g.status.success(), "could not set up the case");
    let r = apply(&env, &Change::Add { def: stdio_input("aclx"), targets: vec![ids(&h)[2].clone()], replace: false }, &no_source, &root, &no_cli).unwrap();
    assert!(r.undo_id.is_some());
    // `DOMAIN\user:` (the path itself contains the user name, so the name alone would prove nothing).
    let user = format!("{}\\{}:", std::env::var("USERDOMAIN").unwrap_or_default(), std::env::var("USERNAME").unwrap()).to_lowercase();
    let mut checked = 0;
    let mut stack = vec![root.clone()];
    while let Some(p) = stack.pop() {
        if p.is_dir() {
            stack.extend(std::fs::read_dir(&p).unwrap().flatten().map(|e| e.path()));
        }
        let acl = String::from_utf8_lossy(&std::process::Command::new("icacls").arg(&p).output().unwrap().stdout).to_lowercase();
        assert!(acl.contains(&user), "{}: {acl}", p.display());
        for broad in ["everyone", "builtin\\users", "authenticated users", "nt authority\\system", "builtin\\administrators"] {
            assert!(!acl.contains(broad), "{} is accessible to {broad}: {acl}", p.display());
        }
        checked += 1;
    }
    assert!(checked >= 4, "root, files, the old copy and the new ones: {checked}");
    let _ = std::fs::remove_dir_all(&h);
}

#[test]
fn codex_entry_is_checked_value_by_value() {
    let h = fake_home("codexverify");
    let env = env_of(&h);
    let root = h.join("backups");
    let calls = RefCell::new(Vec::new());
    // A Codex that writes another command than the one it was given: no value to fill, but the check sees it.
    let wrong = |op: &CliOp| {
        let mut o = op.clone();
        if let Some(i) = o.args.iter().position(|a| a == "--") {
            o.args[i + 1] = "other".into();
        }
        fake_codex(&h, &calls, &o)
    };
    let def = DefInput { name: "plain".into(), transport: "stdio".into(), command: Some("tool".into()), ..Default::default() };
    let r = apply(&env, &Change::Add { def: def.clone(), targets: vec![ids(&h)[1].clone()], replace: false }, &no_source, &root, &wrong).unwrap();
    assert_eq!((r.steps[0].status, r.steps[0].verified), ("failed", Some(false)), "{:?}", r.steps);
    let right = |op: &CliOp| fake_codex(&h, &calls, op);
    let r = apply(&env, &Change::Add { def, targets: vec![ids(&h)[1].clone()], replace: true }, &no_source, &root, &right).unwrap();
    assert_eq!((r.steps[0].status, r.steps[0].verified), ("ok", Some(true)), "{:?}", r.steps);
    let _ = std::fs::remove_dir_all(&h);
}

#[test]
fn codex_http_servers_are_written_without_codex_mcp_add() {
    // `codex mcp add --url` probes the URL and may start a hidden OAuth sign-in: Orchestra writes the entry itself.
    let h = fake_home("codexhttp");
    let env = env_of(&h);
    let root = h.join("backups");
    let file = h.join(".codex-b").join("config.toml");
    let mut d = http_input("remote");
    d.headers.clear();
    d.bearer_env_var = Some("REMOTE_TOKEN".into());
    d.url = Some("https://mcp.example.com/k/pathS3cret/mcp?key=queryS3cret".into());
    let steps = plan(&env, &Change::Add { def: d.clone(), targets: vec![ids(&h)[1].clone()], replace: false }, &no_source).unwrap();
    assert!(matches!(&steps[0].ops[..], [Op::CodexHttpSet { .. }]), "{:?}", steps[0].ops);
    assert!(steps[0].public.lines[0].starts_with("config.toml: mcp_servers.remote = {"), "{:?}", steps[0].public.lines);
    assert!(!steps[0].public.lines[0].contains("queryS3cret"), "{:?}", steps[0].public.lines);
    let never = |op: &CliOp| -> Result<(bool, String), String> { panic!("no CLI for a Codex HTTP add: {:?}", op.args) };
    let r = apply(&env, &Change::Add { def: d.clone(), targets: vec![ids(&h)[1].clone()], replace: false }, &no_source, &root, &never).unwrap();
    assert_eq!((r.steps[0].status, r.steps[0].verified), ("ok", Some(true)), "{:?}", r.steps);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.starts_with("model = \"x\""), "the rest of the file stays: {text}");
    let doc: toml_edit::DocumentMut = text.parse().unwrap();
    assert_eq!(doc["mcp_servers"]["remote"]["url"].as_str(), d.url.as_deref());
    assert_eq!(doc["mcp_servers"]["remote"]["bearer_token_env_var"].as_str(), Some("REMOTE_TOKEN"));
    assert!(doc["mcp_servers"].get("github").is_some() && doc["mcp_servers"].get("dotted.name").is_some());
    // Replace: the entry is rewritten whole (no leftover keys).
    d.bearer_env_var = None;
    let r = apply(&env, &Change::Add { def: d, targets: vec![ids(&h)[1].clone()], replace: true }, &no_source, &root, &never).unwrap();
    assert_eq!(r.steps[0].status, "ok", "{:?}", r.steps);
    let doc: toml_edit::DocumentMut = std::fs::read_to_string(&file).unwrap().parse().unwrap();
    assert!(doc["mcp_servers"]["remote"].get("bearer_token_env_var").is_none());
    let _ = std::fs::remove_dir_all(&h);
}
