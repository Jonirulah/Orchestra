use super::*;
use serde_json::json;
use std::cell::RefCell;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("orch-so-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn read_json(f: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(f).unwrap_or_default()).unwrap_or(Value::Null)
}

/// Double of `claude mcp add-json/remove` and `agy mcp add/remove`: edits the file the tool would edit.
fn fake_cli(home: &Path) -> impl Fn(&CliOp) -> Result<(bool, String), String> + '_ {
    move |op: &CliOp| {
        let envv = |k: &str| op.env.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone());
        let (file, key) = match op.program {
            "claude" => (PathBuf::from(envv("CLAUDE_CONFIG_DIR").unwrap()).join(".claude.json"), "mcpServers"),
            "agy" => (PathBuf::from(envv("USERPROFILE").unwrap_or_else(|| home.to_string_lossy().into_owned())).join(".gemini").join("config").join("mcp_config.json"), "mcpServers"),
            p => return Err(format!("unexpected program {p}")),
        };
        let mut v = read_json(&file);
        if v.is_null() {
            v = json!({});
        }
        if v.get(key).is_none() {
            v[key] = json!({});
        }
        match (op.program, op.args[1].as_str()) {
            ("claude", "add-json") => v[key][op.args[2].as_str()] = serde_json::from_str(&op.args[3]).unwrap(),
            ("claude", "remove") | ("agy", "remove") => {
                v[key].as_object_mut().unwrap().remove(op.args[2].as_str());
            }
            ("agy", "add") => {
                let mut env = serde_json::Map::new();
                let mut i = 2;
                while op.args[i] == "--env" {
                    let (k, val) = op.args[i + 1].split_once('=').unwrap();
                    env.insert(k.into(), json!(val));
                    i += 2;
                }
                let name = op.args[i].clone();
                assert_eq!(op.args[i + 1], "--");
                v[key][name.as_str()] = json!({ "command": op.args[i + 2], "args": op.args[i + 3..], "env": env });
            }
            other => return Err(format!("unexpected {other:?}")),
        }
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, serde_json::to_string_pretty(&v).unwrap()).unwrap();
        Ok((true, "done".into()))
    }
}

#[test]
fn finds_node_only_on_path() {
    let d = tmp("node");
    let bin = d.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("node.exe"), b"").unwrap();
    let path = std::env::join_paths([d.join("nada"), bin.clone()]).unwrap();
    assert_eq!(find_node(Some(&path)), Some(bin.join("node.exe")));
    // Without node on PATH (what the card sees so it does not let you switch it on).
    let none = std::env::join_paths([d.join("nothing")]).unwrap();
    assert_eq!(find_node(Some(&none)), None);
    assert_eq!(find_node(None), None);
}

#[test]
fn finds_agy_like_the_server() {
    let d = tmp("agy");
    let lad = d.join("lad");
    std::fs::create_dir_all(lad.join("agy").join("bin")).unwrap();
    assert_eq!(find_agy(None, Some(&lad), &d), None);
    std::fs::write(lad.join("agy").join("bin").join("agy.exe"), b"").unwrap();
    assert_eq!(find_agy(None, Some(&lad), &d), Some(lad.join("agy").join("bin").join("agy.exe")));
}

#[test]
fn scans_antigravity_accounts_without_reading_tokens() {
    let home = tmp("agyacc");
    std::fs::create_dir_all(home.join(".antigravity-work").join(".gemini").join("antigravity-cli")).unwrap();
    std::fs::create_dir_all(home.join(".antigravity-empty")).unwrap();
    std::fs::create_dir_all(home.join("otra").join(".gemini").join("antigravity-cli")).unwrap();
    let a = agy_accounts(&home);
    assert_eq!(a.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["default", "antigravity-work"]);
    assert_eq!(a[0].dir, None);
    assert_eq!(a[1].label, "work");
    assert!(agy_dir_valid(&home.join("otra")));
    assert!(!agy_dir_valid(&home.join(".antigravity-empty")));
    // A folder added by hand in the config shows up as manual (and does not repeat the detected ones).
    let dir = home.join("other").to_string_lossy().into_owned();
    let w = a[1].dir.clone().unwrap();
    let cfg = json!({ "accounts": [{ "id": "other", "label": "Other", "dir": dir, "type": "agy" }, { "id": "w", "dir": w, "type": "agy" }, { "id": "c", "dir": dir, "type": "codex" }] });
    let m = manual_accounts(&cfg, "agy", &a);
    assert_eq!(m.len(), 1);
    assert_eq!((m[0].id.as_str(), m[0].detected), ("other", false));
    assert_eq!(agy_env(Some("X:\\c"), &home)[2], ("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".to_string(), "1".to_string()));
    // Default in the real user folder: no variables (normal keychain).
    let real = PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
    assert!(agy_env(None, &real).is_empty());
    // With another user folder (isolated e2e): Default is that folder, with tokens in a file; never the real keychain.
    let e = agy_env(None, &home);
    assert_eq!(e[0], ("USERPROFILE".to_string(), home.to_string_lossy().into_owned()));
    assert_eq!(e[2].1, "1");
}

#[test]
fn ownership_from_files() {
    assert_eq!(codex_state("[mcp_servers.other]\ncommand = \"x\"\n"), "off");
    assert_eq!(codex_state("[mcp_servers.second-opinion]\ncommand = \"node\"\n[mcp_servers.second-opinion.env]\nSECOND_OPINION_DATA_DIR = \"C:/d\"\n"), "ours");
    assert_eq!(codex_state("[mcp_servers.\"second-opinion\"]\ncommand = \"node\"\n[other]\nSECOND_OPINION_DATA_DIR = 1\n"), "foreign");
    assert_eq!(agy_state(""), "off");
    assert_eq!(agy_state(r#"{"mcpServers":{"unityMCP":{"command":"u"}}}"#), "off");
    assert_eq!(agy_state(r#"{"mcpServers":{"second-opinion":{"command":"node","env":{"SECOND_OPINION_DATA_DIR":"d"}}}}"#), "ours");
    assert_eq!(agy_state(r#"{"mcpServers":{"second-opinion":{"command":"node"}}}"#), "foreign");
    assert_eq!(decide("off", true), Action::Add);
    assert_eq!(decide("ours", true), Action::Replace);
    assert_eq!(decide("ours", false), Action::Remove);
    assert!(matches!(decide("foreign", true), Action::Nothing(_)));
    assert!(matches!(decide("foreign", false), Action::Nothing(_)));
}

#[test]
fn entry_has_marker_host_and_key_only_if_set() {
    let p = paths(Path::new("C:\\datos"));
    let t = |provider: &'static str| AgentTarget { id: format!("{provider}:x"), provider, label: "x".into(), dir: "C:\\cx".into(), is_default: false, state: "off", error: None };
    let d = def_for(&t("claude"), &p, None, None);
    assert_eq!((d.name.as_str(), d.command.as_deref(), d.args.clone()), ("second-opinion", Some("node"), vec![p.script.to_string_lossy().into_owned()]));
    let keys = |d: &DefInput| d.env.iter().map(|k| k.key.clone()).collect::<Vec<_>>();
    assert_eq!(keys(&d), ["SECOND_OPINION_DATA_DIR", "SECOND_OPINION_ORCHESTRA_DIR"]);
    let c = def_for(&t("codex"), &p, Some("sk-or-123"), None);
    assert_eq!(keys(&c), ["SECOND_OPINION_DATA_DIR", "SECOND_OPINION_ORCHESTRA_DIR", "SECOND_OPINION_HOST", "CODEX_HOME", "OPENROUTER_API_KEY"]);
    assert_eq!(c.env[3].value, "C:\\cx");
    let a = def_for(&t("agy"), &p, Some(""), None);
    assert_eq!(a.env[2].value, "agy");
    let e = agy_entry(&a);
    assert_eq!((e["command"].as_str(), e["disabled"].as_bool()), (Some("node"), Some(false)));
    assert_eq!(e["args"], json!([p.script.to_string_lossy()]));
    assert_eq!(e["env"]["SECOND_OPINION_HOST"], "agy");
}

/// Switching on in two Claude accounts: written in the free one; the one that already has a foreign `second-opinion` is not touched.
/// Switching off removes only ours. The other entries stay the same. Without node: nothing is switched on.
#[test]
fn register_and_unregister_claude_only_ours() {
    let home = tmp("reg");
    let base = home.join("orchdata");
    let a = home.join(".claude-a");
    let b = home.join(".claude-b");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    std::fs::write(a.join(".claude.json"), r#"{"mcpServers":{"keep":{"type":"stdio","command":"k","args":[]}}}"#).unwrap();
    std::fs::write(b.join(".claude.json"), r#"{"mcpServers":{"second-opinion":{"type":"stdio","command":"node","args":["mine.mjs"]},"consejo":{"type":"stdio","command":"node","args":["c.mjs"]}}}"#).unwrap();
    let p = paths(&base);
    ensure_files(&p).unwrap();
    let env = Env { home: &home, opencode_dir: home.join("oc") };
    let runner = fake_cli(&home);
    let calls = RefCell::new(0);
    let counting = |op: &CliOp| {
        *calls.borrow_mut() += 1;
        runner(op)
    };
    let ida = format!("claude:{}", a.to_string_lossy());
    let idb = format!("claude:{}", b.to_string_lossy());
    let targets = agent_targets(&env, &Value::Null, false, false);
    let st = |id: &str, t: &[AgentTarget]| t.iter().find(|x| x.id == id).unwrap().state;
    assert_eq!((st(&ida, &targets), st(&idb, &targets)), ("off", "foreign"));

    // Without node on PATH: nothing.
    let no_node = Ctx { env: &env, paths: &p, node: false, key: None, agy_exe: None, backups: base.join("mcp-backups"), run: &counting };
    let r = register(&no_node, &targets, std::slice::from_ref(&ida), true);
    assert_eq!(r[0].status, "skipped");
    assert_eq!(*calls.borrow(), 0);

    let ctx = Ctx { node: true, ..no_node };
    let r = register(&ctx, &targets, &[ida.clone(), idb.clone()], true);
    assert_eq!((r[0].status, r[1].status), ("ok", "skipped"), "{r:?}");
    let ja = read_json(&a.join(".claude.json"));
    assert_eq!(ja["mcpServers"]["second-opinion"]["command"], "node");
    assert_eq!(ja["mcpServers"]["second-opinion"]["args"][0], p.script.to_string_lossy().as_ref());
    assert_eq!(ja["mcpServers"]["second-opinion"]["env"]["SECOND_OPINION_DATA_DIR"], p.data.to_string_lossy().as_ref());
    assert_eq!(ja["mcpServers"]["keep"]["command"], "k");
    let jb = read_json(&b.join(".claude.json"));
    assert_eq!(jb["mcpServers"]["second-opinion"]["args"][0], "mine.mjs", "the foreign entry is left as it is");

    let targets = agent_targets(&env, &Value::Null, false, false);
    assert_eq!(st(&ida, &targets), "ours");
    let r = register(&ctx, &targets, &[ida.clone(), idb.clone()], false);
    assert_eq!((r[0].status, r[1].status), ("ok", "skipped"), "{r:?}");
    let ja = read_json(&a.join(".claude.json"));
    assert!(ja["mcpServers"].get("second-opinion").is_none());
    assert_eq!(ja["mcpServers"]["keep"]["command"], "k");
    let jb = read_json(&b.join(".claude.json"));
    assert_eq!(jb["mcpServers"]["second-opinion"]["args"][0], "mine.mjs");
    assert_eq!(jb["mcpServers"]["consejo"]["args"][0], "c.mjs");
}

/// Antigravity: the entry is written by Orchestra (`agy mcp add` would put the OpenRouter key on its command line);
/// `agy mcp remove` in that account's environment; other entries (e.g. unityMCP) are not touched.
#[test]
fn register_agy_account_written_removed_by_cli() {
    let home = tmp("regagy");
    let base = home.join("orchdata");
    let acc = home.join(".antigravity-w");
    std::fs::create_dir_all(acc.join(".gemini").join("antigravity-cli")).unwrap();
    std::fs::create_dir_all(acc.join(".gemini").join("config")).unwrap();
    let cfgf = acc.join(".gemini").join("config").join("mcp_config.json");
    std::fs::write(&cfgf, r#"{"mcpServers":{"unityMCP":{"command":"u","args":[]}}}"#).unwrap();
    let p = paths(&base);
    ensure_files(&p).unwrap();
    let env = Env { home: &home, opencode_dir: home.join("oc") };
    let runner = fake_cli(&home);
    let seen = RefCell::new(Vec::new());
    let spy = |op: &CliOp| {
        seen.borrow_mut().push(op.env.clone());
        runner(op)
    };
    const KEY: &str = "sk-or-v1-planted0123456789";
    let ctx = Ctx { env: &env, paths: &p, node: true, key: Some(KEY.into()), agy_exe: Some(home.join("bin").join("agy.exe")), backups: base.join("b"), run: &spy };
    let targets = agent_targets(&env, &Value::Null, false, false);
    let id = "agy:antigravity-w".to_string();
    assert_eq!(targets.iter().find(|t| t.id == id).unwrap().state, "off");
    let r = register(&ctx, &targets, std::slice::from_ref(&id), true);
    assert_eq!(r[0].status, "ok", "{r:?}");
    assert!(seen.borrow().is_empty(), "adding runs no CLI, so the key is on no command line");
    let v = read_json(&cfgf);
    assert_eq!(v["mcpServers"]["second-opinion"]["env"]["SECOND_OPINION_HOST"], "agy");
    assert_eq!(v["mcpServers"]["second-opinion"]["env"]["OPENROUTER_API_KEY"], KEY);
    assert_eq!(v["mcpServers"]["second-opinion"]["disabled"], false);
    assert_eq!(v["mcpServers"]["unityMCP"]["command"], "u");
    let targets = agent_targets(&env, &Value::Null, false, false);
    let r = register(&ctx, &targets, std::slice::from_ref(&id), false);
    assert_eq!(r[0].status, "ok", "{r:?}");
    let e = seen.borrow()[0].clone();
    assert!(e.contains(&("USERPROFILE".to_string(), acc.to_string_lossy().into_owned())));
    assert!(e.contains(&("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".to_string(), "1".to_string())));
    let v = read_json(&cfgf);
    assert!(v["mcpServers"].get("second-opinion").is_none());
    assert_eq!(v["mcpServers"]["unityMCP"]["command"], "u");
}

#[test]
fn files_extracted_and_user_config_kept() {
    let base = tmp("files");
    let p = paths(&base);
    ensure_files(&p).unwrap();
    assert_eq!(std::fs::read(&p.script).unwrap(), SCRIPT);
    std::fs::write(config_file(&p), "{\"mine\":1}").unwrap();
    std::fs::write(&p.script, b"old").unwrap();
    ensure_files(&p).unwrap();
    assert_eq!(std::fs::read(&p.script).unwrap(), SCRIPT, "stale script replaced");
    assert_eq!(std::fs::read_to_string(config_file(&p)).unwrap(), "{\"mine\":1}", "user config not overwritten");
    let t: Value = serde_json::from_str(TEMPLATE).unwrap();
    assert_eq!(t["accounts"][0]["id"], "default");
    assert!(!TEMPLATE.to_lowercase().contains("users\\"), "no personal paths in the template");
    assert!(t["models"].is_object() && t["providers"].is_object() && t.get("modelos").is_none(), "template keys in English");
}

/// A config of the first version (modelos.json, Spanish keys) becomes models.json with English keys, losing nothing:
/// unknown keys stay, the new key wins over an old duplicate, input "archivo" becomes "file", and the old file is kept as .bak.
#[test]
fn old_spanish_config_is_migrated_without_losing_anything() {
    let base = tmp("migrate");
    let p = paths(&base);
    std::fs::create_dir_all(&p.data).unwrap();
    let old = json!({
        "proveedores": { "google": { "tipo": "agy", "entrada": "archivo", "nota": "n", "args": ["-x"] }, "or": { "base": "b", "clave": "K", "razonamiento": "openrouter" } },
        "modelos": { "argon": { "proveedor": "google", "id": "a", "nota": "Argon", "enabled": false, "custom": 7 }, "q": { "proveedor": "or", "id": "q", "precio": [1, 2] } },
        "accounts": [{ "id": "default", "dir": null, "enabled": true, "tipo": "codex" }],
        "consejo_por_defecto": ["argon"], "max_tokens_salida": 999, "ask_default": "argon", "timeout_s": 30, "mine": { "keep": true }
    });
    std::fs::write(p.data.join("modelos.json"), old.to_string()).unwrap();
    ensure_files(&p).unwrap();
    let v = read_json(&config_file(&p));
    assert_eq!(v["providers"]["google"], json!({ "type": "agy", "input": "file", "note": "n", "args": ["-x"] }));
    assert_eq!(v["providers"]["or"], json!({ "base": "b", "key": "K", "reasoning": "openrouter" }));
    assert_eq!(v["models"]["argon"], json!({ "provider": "google", "id": "a", "note": "Argon", "enabled": false, "custom": 7 }));
    assert_eq!(v["models"]["q"]["price"], json!([1, 2]));
    assert_eq!(v["accounts"][0]["type"], "codex");
    assert_eq!((v["panel_default"].clone(), v["max_output_tokens"].clone(), v["ask_default"].clone(), v["timeout_s"].clone()), (json!(["argon"]), json!(999), json!("argon"), json!(30)));
    assert_eq!(v["mine"], json!({ "keep": true }), "unknown keys are kept");
    for k in ["proveedores", "modelos", "consejo_por_defecto", "max_tokens_salida"] {
        assert!(v.get(k).is_none(), "{k} left behind");
    }
    assert!(!p.data.join("modelos.json").exists() && p.data.join("modelos.json.bak").exists(), "old file kept as .bak");
    // models.json that still has old keys (written by an older card) is rewritten in place; the new key wins.
    std::fs::write(config_file(&p), json!({ "providers": { "claude": {} }, "modelos": { "x": { "proveedor": "p" } }, "models": { "y": { "provider": "p" } } }).to_string()).unwrap();
    ensure_files(&p).unwrap();
    let v = read_json(&config_file(&p));
    assert_eq!(v["models"], json!({ "y": { "provider": "p" } }));
    assert!(v.get("modelos").is_none());
    // An English config is not touched (byte for byte).
    let en = "{\"providers\":{\"claude\":{}},\"models\":{}}";
    std::fs::write(config_file(&p), en).unwrap();
    ensure_files(&p).unwrap();
    assert_eq!(std::fs::read_to_string(config_file(&p)).unwrap(), en);
}

#[test]
fn parses_usage_and_models() {
    let u = parse_usage(r#"noise {"status":"SUCCESS","command":{"data":{"groups":[{"buckets":[{"id":"gemini-5h","remaining_fraction":0,"reset_time":"R"},{"id":"gemini-weekly","remaining_fraction":0.75}]}]}}}"#);
    assert_eq!(u["signedIn"], true);
    assert_eq!(u["buckets"]["gemini-5h"]["f"], 0);
    assert_eq!(u["buckets"]["gemini-weekly"]["f"], 0.75);
    let n = parse_usage(r#"{"status":"ERROR","error":"not signed in"}"#);
    assert_eq!((n["signedIn"].as_bool(), n["error"].as_str()), (Some(false), Some("not signed in")));
    let m = parse_models("Fetching available models...\ngemini-4-neon-high\tGemini 4 Neon (High)\nclaude-opus-5-5-high\tClaude Opus 5.5 (High)\n");
    assert_eq!(m, vec![("gemini-4-neon-high".to_string(), "Gemini 4 Neon (High)".to_string()), ("claude-opus-5-5-high".to_string(), "Claude Opus 5.5 (High)".to_string())]);
}

#[test]
fn usage_at_most_once_a_minute_unless_forced() {
    let t0 = Instant::now();
    assert!(usage_due("so-test-a", false, t0));
    assert!(!usage_due("so-test-a", false, t0 + Duration::from_secs(30)));
    assert!(usage_due("so-test-a", true, t0 + Duration::from_secs(31)));
    assert!(usage_due("so-test-b", false, t0 + Duration::from_secs(31)));
    assert!(usage_due("so-test-a", false, t0 + Duration::from_secs(95)));
}

/// A config written before the `claude` provider existed gets it once: provider, claude-opus/claude-sonnet (enabled, not in
/// the panel) and the Default Claude account; the rest stays. If the user removes those models, they do not come back.
#[test]
fn claude_provider_reaches_older_configs_once() {
    let base = tmp("newprov");
    let p = paths(&base);
    std::fs::create_dir_all(&p.data).unwrap();
    let old = json!({ "providers": { "google": { "type": "agy" } }, "models": { "argon": { "provider": "google", "id": "a" }, "claude-opus": { "provider": "google", "id": "mine" } },
        "accounts": [{ "id": "default", "dir": null, "enabled": true, "type": "agy" }], "panel_default": ["argon"] });
    std::fs::write(config_file(&p), old.to_string()).unwrap();
    ensure_files(&p).unwrap();
    let v = read_json(&config_file(&p));
    assert_eq!(v["providers"]["claude"]["type"], "claude");
    assert_eq!(v["models"]["claude-opus"], json!({ "provider": "google", "id": "mine" }), "a name already taken is not overwritten");
    assert_eq!((v["models"]["claude-sonnet"]["provider"].clone(), v["models"]["claude-sonnet"]["id"].clone()), (json!("claude"), json!("sonnet")));
    assert!(v["models"]["claude-sonnet"].get("enabled").is_none(), "enabled");
    assert_eq!(v["panel_default"], json!(["argon"]), "not added to the panel");
    assert_eq!(v["accounts"].as_array().unwrap().iter().filter(|a| a["type"] == "claude").count(), 1);
    assert_eq!(v["models"]["argon"], json!({ "provider": "google", "id": "a" }));
    // The user removes the Claude models: they stay removed.
    let mut v2 = v.clone();
    v2["models"].as_object_mut().unwrap().remove("claude-sonnet");
    std::fs::write(config_file(&p), v2.to_string()).unwrap();
    ensure_files(&p).unwrap();
    assert!(read_json(&config_file(&p))["models"].get("claude-sonnet").is_none());
}

#[test]
fn consult_labels_resolve_names_and_defaults() {
    use crate::agents::Consult;
    let template: Value = serde_json::from_str(TEMPLATE).unwrap();
    let one = |m: &str| Consult { panel: false, models: vec![m.into()], follow_up: None };
    // Template labels, also for a user config written before labels existed (same alias and id).
    let mut old = template.clone();
    for (_, m) in old["models"].as_object_mut().unwrap() {
        m.as_object_mut().unwrap().remove("label");
    }
    assert_eq!(consult_labels_with(&old, &template, &[one("neon")]), vec!["Gemini 4 Neon"]);
    // The user's own label wins; a model the user re-pointed to another id does not take the template's label.
    let cfg = json!({"models": {"neon": {"provider": "google", "id": "gemini-4-neon-xhigh", "label": "Neon (mine)"},
        "argon": {"provider": "google", "id": "something-else"}, "luna": {"provider": "openrouter", "id": "openai/gpt-6.2-luna", "label": "GPT-6.2 Luna"}},
        "ask_default": "luna", "panel_default": ["neon", "luna"]});
    assert_eq!(consult_labels_with(&cfg, &template, &[one("neon")]), vec!["Neon (mine)"]);
    assert_eq!(consult_labels_with(&cfg, &template, &[one("argon")]), vec!["argon"]);
    assert_eq!(consult_labels_with(&cfg, &template, &[one("unknown")]), vec!["unknown"]);
    // Defaults, and no repeats across parallel calls.
    assert_eq!(consult_labels_with(&cfg, &template, &[Consult { panel: false, models: vec![], follow_up: None }]), vec!["GPT-6.2 Luna"]);
    assert_eq!(
        consult_labels_with(&cfg, &template, &[Consult { panel: true, models: vec![], follow_up: None }, one("luna")]),
        vec!["Neon (mine)", "GPT-6.2 Luna"]
    );
    // No data folder: the template alone.
    assert_eq!(consult_labels(None, &[Consult { panel: true, models: vec![], follow_up: None }]), vec!["Gemini 4 Argon", "Gemini 4 Neon"]);
}

#[test]
fn consult_labels_of_a_follow_up_read_the_thread() {
    use crate::agents::Consult;
    let base = tmp("threads");
    let dir = paths(&base).data.join("threads");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("panel-abc123.json"), r#"{"id":"panel-abc123","members":{"argon":{"turns":1},"neon":{"turns":1}}}"#).unwrap();
    std::fs::write(base.join("addons").join("evil.json"), r#"{"members":{"grok":{}}}"#).unwrap();
    let fu = |id: &str, models: Vec<String>| Consult { panel: true, models, follow_up: Some(id.into()) };
    assert_eq!(consult_labels(Some(&base), &[fu("panel-abc123", vec![])]), vec!["Gemini 4 Argon", "Gemini 4 Neon"]);
    // Naming some models of the thread: only those.
    assert_eq!(consult_labels(Some(&base), &[fu("panel-abc123", vec!["neon".into()])]), vec!["Gemini 4 Neon"]);
    // A thread that is gone, or an id that is a path: not the defaults, and never a file outside the threads folder.
    assert_eq!(consult_labels(Some(&base), &[fu("panel-000000", vec![])]), vec!["thread panel-000000"]);
    assert_eq!(consult_labels(Some(&base), &[fu("../../evil", vec![])]), vec!["follow-up"]);
    for bad in ["../x", "..", "a/b", "ab", "Panel-abc", "-abc", "a\\b", &"x".repeat(42)] {
        assert!(!valid_thread_id(bad), "{bad}");
    }
    assert!(valid_thread_id("neon-4f2a9c"));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn doctor_without_node_is_the_report() {
    let p = paths(&tmp("doctor-nonode"));
    let v = doctor_in(&p, None, Some("sk-or-secret"), false, None, None);
    assert_eq!(v["error"], "node-missing");
    assert!(v["node"].is_null());
}

#[test]
fn doctor_report_is_the_first_line() {
    let v = parse_doctor("{\"t\":1,\"models\":{}}\n[second-opinion] ready\n");
    assert_eq!(v["t"], 1);
    let e = parse_doctor("\nTypeError: boom\n");
    assert!(e["error"].as_str().unwrap().contains("TypeError: boom"), "{e}");
    assert!(parse_doctor("")["error"].is_string());
}

/// The real server through Node (skipped where there is no Node): the report comes back and is parsed.
#[test]
fn doctor_runs_the_server() {
    let Some(node) = find_node(std::env::var_os("PATH").as_deref()) else { return };
    let p = paths(&tmp("doctor-run"));
    ensure_files(&p).unwrap();
    // No enabled model: nothing is launched or asked over the network, only the self-test of the read-only tools runs.
    std::fs::write(p.data.join("models.json"), r#"{"providers":{},"models":{}}"#).unwrap();
    let v = doctor_in(&p, Some(&node), None, true, None, None);
    assert_eq!(v["self"]["read"], true, "{v}");
    assert_eq!(v["self"]["confined"], true, "{v}");
    assert!(v["models"].as_object().is_some_and(|m| m.is_empty()), "{v}");
    assert!(p.data.join("doctor.json").exists());
}

// ---------- account identity (ACC-01, ACC-16) ----------

#[test]
fn folders_whose_names_differ_only_in_punctuation_get_different_ids() {
    let home = tmp("ids");
    for n in [".codex-team.one", ".codex-team-one"] {
        std::fs::create_dir_all(home.join(n)).unwrap();
        std::fs::write(home.join(n).join("auth.json"), "{}").unwrap();
    }
    let a = codex_accounts(&home);
    let ids: Vec<&str> = a.iter().map(|x| x.id.as_str()).collect();
    assert_eq!(ids.len(), 2, "{ids:?}");
    assert_ne!(ids[0], ids[1], "two folders, two ids");
    // The first keeps the readable id; the other gets one made from its folder, the same every time.
    assert!(ids.contains(&"codex-team-one"));
    assert_eq!(codex_accounts(&home).iter().map(|x| x.id.clone()).collect::<Vec<_>>(), ids);
    // A lone folder keeps today's id: nothing moves for anyone without a clash.
    let solo = tmp("ids-solo");
    std::fs::create_dir_all(solo.join(".codex-team.one")).unwrap();
    std::fs::write(solo.join(".codex-team.one").join("auth.json"), "{}").unwrap();
    assert_eq!(codex_accounts(&solo)[0].id, "codex-team-one");
}

#[test]
fn unique_ids_depend_on_the_folder_not_on_the_order() {
    let taken: HashSet<String> = ["a".to_string()].into();
    let x = unique_id("a", Some("C:\\Users\\u\\.codex-a.1"), &taken);
    assert_eq!(x, format!("a-{}", dir_hash("C:\\Users\\u\\.codex-a.1")));
    assert_eq!(unique_id("a", Some("c:/users/u/.codex-a.1/"), &taken), x, "the same folder however it is spelled");
    assert_ne!(unique_id("a", Some("C:\\other\\.codex-a.1"), &taken), x, "same name, another parent");
    assert_eq!(unique_id("b", Some("C:\\x"), &taken), "b");
    let more: HashSet<String> = ["a".to_string(), x.clone()].into();
    assert_eq!(unique_id("a", Some("C:\\Users\\u\\.codex-a.1"), &more), format!("{x}-2"));
    // The same numbers as secondopinion.ts (its test checks these too).
    assert_eq!(dir_hash(""), "811c9dc5");
    assert_eq!(dir_hash("C:\\Users\\u\\.codex-team.one"), dir_hash("c:/users/u/.codex-team.one"));
    assert_eq!(dir_hash("a"), "e40c292c");
    assert_eq!(dir_hash("C:\\Users\\Ñu\\.codex-team.one"), "df4b73e8", "UTF-8 bytes, lower case");
}

#[test]
fn a_saved_config_with_a_shared_id_is_repaired_once_and_its_records_forgotten() {
    let mut v = json!({ "providers": {}, "models": {}, "accounts": [
        { "id": "codex-team-one", "dir": "C:\\u\\.codex-team.one", "type": "codex", "enabled": true },
        { "id": "codex-team-one", "dir": "C:\\u\\.codex-team-one", "type": "codex", "enabled": true },
        { "id": "codex-team-one", "dir": "C:\\u\\.antigravity-x", "enabled": true },
        { "id": "default", "dir": null, "type": "codex" },
        { "id": "other", "dir": "c:/u/.codex-team.one/", "type": "codex" },
        { "id": 7, "dir": "C:\\u\\.codex-7", "type": "codex" },
    ]});
    let (changed, forget) = repair_account_ids(&mut v);
    assert!(changed);
    assert_eq!(forget, ["codex:codex-team-one"], "the shared id's quota and live-test records may be the other folder's");
    let accs = v["accounts"].as_array().unwrap();
    let ids: Vec<&str> = accs.iter().map(|a| a["id"].as_str().unwrap()).collect();
    assert_eq!(accs.len(), 5, "the same folder twice keeps one entry: {ids:?}");
    assert_eq!(ids[0], "codex-team-one", "the first keeps the id (what a pinned or follow-up call found until now)");
    assert_eq!(ids[1], format!("codex-team-one-{}", dir_hash("C:\\u\\.codex-team-one")));
    assert_eq!(ids[2], "codex-team-one", "another type (missing = agy) is another namespace");
    assert_eq!(ids[4], "7", "the addon reads ids as text");
    assert_eq!(duplicate_account(&v), None);
    let before = v.clone();
    assert_eq!(repair_account_ids(&mut v), (false, vec![]), "running it again changes nothing");
    assert_eq!(v, before);
}

#[test]
fn the_repair_runs_with_the_files_and_drops_the_records_of_the_shared_id() {
    let p = paths(&tmp("repair-files"));
    std::fs::create_dir_all(&p.data).unwrap();
    let cfg = json!({ "providers": { "codex": { "type": "codex" } }, "models": {}, "accounts": [
        { "id": "x", "dir": "C:\\u\\.codex-x.1", "type": "codex" }, { "id": "x", "dir": "C:\\u\\.codex-x-1", "type": "codex" } ]});
    std::fs::write(p.data.join("models.json"), cfg.to_string()).unwrap();
    std::fs::write(p.data.join("probes.json"), r#"{"codex:x":{"writeBlocked":true},"agy:x":{"writeBlocked":true}}"#).unwrap();
    std::fs::write(p.data.join("quota.json"), r#"{"codex:x":{"exhausted":1},"codex:y":{}}"#).unwrap();
    ensure_files(&p).unwrap();
    let v = read_json(&p.data.join("models.json"));
    assert_eq!(duplicate_account(&v), None);
    let probes = read_json(&p.data.join("probes.json"));
    assert!(probes.get("codex:x").is_none() && probes.get("agy:x").is_some(), "{probes}");
    let quota = read_json(&p.data.join("quota.json"));
    assert!(quota.get("codex:x").is_none() && quota.get("codex:y").is_some(), "{quota}");
    // Saving a config that still has one is refused (the card never sends it; a hand edit could).
    assert!(duplicate_account(&cfg).is_some());
}

#[test]
fn the_server_learns_the_user_folder_only_when_it_is_not_the_profile() {
    let home = PathBuf::from("C:\\Users\\u");
    assert_eq!(user_home_env(&home, Some(&home)), None, "ordinary entries carry no path that could go stale");
    assert_eq!(user_home_env(&home, Some(Path::new("C:\\Users\\other"))), Some(("SECOND_OPINION_USER_HOME".to_string(), "C:\\Users\\u".to_string())));
    let p = paths(Path::new("C:\\datos"));
    let t = AgentTarget { id: "codex:x".into(), provider: "codex", label: "x".into(), dir: "C:\\cx".into(), is_default: false, state: "off", error: None };
    let d = def_for(&t, &p, None, user_home_env(&home, Some(Path::new("C:\\elsewhere"))));
    assert!(d.env.iter().any(|k| k.key == "SECOND_OPINION_USER_HOME" && k.value == "C:\\Users\\u"));
}
