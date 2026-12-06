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

/// Doble de `claude mcp add-json/remove` y de `agy mcp add/remove`: edita el fichero que editaría la herramienta.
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
    // Sin node en el PATH (lo que ve la tarjeta para no dejar activar).
    let sin = std::env::join_paths([d.join("nada")]).unwrap();
    assert_eq!(find_node(Some(&sin)), None);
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
    // Una carpeta añadida a mano en la config sale como manual (y no repite las detectadas).
    let dir = home.join("otra").to_string_lossy().into_owned();
    let w = a[1].dir.clone().unwrap();
    let cfg = json!({ "accounts": [{ "id": "otra", "label": "Otra", "dir": dir, "tipo": "agy" }, { "id": "w", "dir": w, "tipo": "agy" }, { "id": "c", "dir": dir, "tipo": "codex" }] });
    let m = manual_accounts(&cfg, "agy", &a);
    assert_eq!(m.len(), 1);
    assert_eq!((m[0].id.as_str(), m[0].detected), ("otra", false));
    assert_eq!(agy_env(Some("X:\\c"), &home)[2], ("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".to_string(), "1".to_string()));
    // La Default de la carpeta de usuario real: sin variables (llavero normal).
    let real = PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
    assert!(agy_env(None, &real).is_empty());
    // Con otra carpeta de usuario (e2e aislado): la Default es esa carpeta, con tokens en archivo; nunca el llavero real.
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
    let d = def_for(&t("claude"), &p, None);
    assert_eq!((d.name.as_str(), d.command.as_deref(), d.args.clone()), ("second-opinion", Some("node"), vec![p.script.to_string_lossy().into_owned()]));
    let keys = |d: &DefInput| d.env.iter().map(|k| k.key.clone()).collect::<Vec<_>>();
    assert_eq!(keys(&d), ["SECOND_OPINION_DATA_DIR", "SECOND_OPINION_ORCHESTRA_DIR"]);
    let c = def_for(&t("codex"), &p, Some("sk-or-123"));
    assert_eq!(keys(&c), ["SECOND_OPINION_DATA_DIR", "SECOND_OPINION_ORCHESTRA_DIR", "SECOND_OPINION_HOST", "CODEX_HOME", "OPENROUTER_API_KEY"]);
    assert_eq!(c.env[3].value, "C:\\cx");
    let a = def_for(&t("agy"), &p, Some(""));
    assert_eq!(a.env[2].value, "agy");
    assert_eq!(agy_add_args(&a)[..3], ["mcp", "add", "--env"]);
    let args = agy_add_args(&a);
    let i = args.iter().position(|x| x == "second-opinion").unwrap();
    assert_eq!(args[i + 1..i + 3], ["--", "node"]);
}

/// Activar en dos cuentas de Claude: en la libre se escribe; en la que ya tiene una `second-opinion` ajena no se toca.
/// Desactivar quita solo la nuestra. Las demás entradas siguen igual. Sin node: no se activa nada.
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

    // Sin node en el PATH: nada.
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

/// Antigravity: `agy mcp add/remove` en el entorno de esa cuenta; no toca otras entradas (p. ej. unityMCP).
#[test]
fn register_agy_account_by_cli() {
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
    let ctx = Ctx { env: &env, paths: &p, node: true, key: None, agy_exe: Some(home.join("bin").join("agy.exe")), backups: base.join("b"), run: &spy };
    let targets = agent_targets(&env, &Value::Null, false, false);
    let id = "agy:antigravity-w".to_string();
    assert_eq!(targets.iter().find(|t| t.id == id).unwrap().state, "off");
    let r = register(&ctx, &targets, std::slice::from_ref(&id), true);
    assert_eq!(r[0].status, "ok", "{r:?}");
    let v = read_json(&cfgf);
    assert_eq!(v["mcpServers"]["second-opinion"]["env"]["SECOND_OPINION_HOST"], "agy");
    assert_eq!(v["mcpServers"]["unityMCP"]["command"], "u");
    let e = seen.borrow()[0].clone();
    assert!(e.contains(&("USERPROFILE".to_string(), acc.to_string_lossy().into_owned())));
    assert!(e.contains(&("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".to_string(), "1".to_string())));
    let targets = agent_targets(&env, &Value::Null, false, false);
    let r = register(&ctx, &targets, std::slice::from_ref(&id), false);
    assert_eq!(r[0].status, "ok", "{r:?}");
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
    std::fs::write(config_file(&p), "{\"mio\":1}").unwrap();
    std::fs::write(&p.script, b"viejo").unwrap();
    ensure_files(&p).unwrap();
    assert_eq!(std::fs::read(&p.script).unwrap(), SCRIPT, "stale script replaced");
    assert_eq!(std::fs::read_to_string(config_file(&p)).unwrap(), "{\"mio\":1}", "user config not overwritten");
    let t: Value = serde_json::from_str(TEMPLATE).unwrap();
    assert_eq!(t["accounts"][0]["id"], "default");
    assert!(!TEMPLATE.to_lowercase().contains("users\\"), "no personal paths in the template");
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
