use std::path::Path;

use serde_json::{json, Value};

use super::*;

const TS_SOURCE: &str = include_str!("../../../src/lib/agentkinds.ts");
const EDITS: &str = include_str!("../../../src/lib/fixtures/agentkinds_edits.json");
const AGREE: &str = include_str!("../../../src/lib/fixtures/agentkinds_agree.json");

fn raw() -> Value {
    serde_json::from_str(SOURCE).unwrap()
}

fn parse_value(v: &Value) -> Result<Vec<AgentKind>, String> {
    parse(&serde_json::to_string(v).unwrap())
}

#[derive(Debug, Clone)]
enum Seg {
    Key(String),
    Idx(usize),
}

fn at<'a>(root: &'a mut Value, path: &[Seg]) -> &'a mut Value {
    path.iter().fold(root, |v, s| match s {
        Seg::Key(k) => v.get_mut(k.as_str()).unwrap(),
        Seg::Idx(i) => v.get_mut(*i).unwrap(),
    })
}

/// Path of every object inside `v`.
fn objects(v: &Value, path: &mut Vec<Seg>, out: &mut Vec<Vec<Seg>>) {
    match v {
        Value::Object(o) => {
            out.push(path.clone());
            for (k, x) in o {
                path.push(Seg::Key(k.clone()));
                objects(x, path, out);
                path.pop();
            }
        }
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                path.push(Seg::Idx(i));
                objects(x, path, out);
                path.pop();
            }
        }
        _ => {}
    }
}

fn object_paths() -> Vec<Vec<Seg>> {
    let mut out = Vec::new();
    objects(&raw(), &mut Vec::new(), &mut out);
    out
}

#[test]
fn the_embedded_file_parses_and_the_typed_model_carries_exactly_what_the_file_says() {
    let kinds = parse(SOURCE).expect("agentkinds.json must parse");
    // Nothing dropped, defaulted or renamed on the way: serializing the model gives the file back.
    let file: KindsFile = serde_json::from_str(SOURCE).unwrap();
    assert_eq!(serde_json::to_value(&file).unwrap(), raw());
    assert_eq!(kinds, all());
    let ids: Vec<&str> = all().iter().map(|k| k.id.as_str()).collect();
    assert_eq!(&ids[..4], ["claude", "codex", "opencode", "antigravity"]);
}

#[test]
fn strict_an_unknown_field_anywhere_in_the_file_is_an_error() {
    let paths = object_paths();
    assert!(paths.len() > 60, "objects found: {}", paths.len());
    for p in paths {
        let mut data = raw();
        at(&mut data, &p).as_object_mut().unwrap().insert("surprise".into(), json!(1));
        let err = parse_value(&data).expect_err(&format!("extra field at {p:?}"));
        assert!(err.contains("unknown field"), "{p:?}: {err}");
    }
}

#[test]
fn strict_every_field_of_the_file_is_required() {
    let mut n = 0;
    for p in object_paths() {
        let keys: Vec<String> = at(&mut raw(), &p).as_object().unwrap().keys().cloned().collect();
        for key in keys {
            let mut data = raw();
            at(&mut data, &p).as_object_mut().unwrap().remove(&key);
            let err = parse_value(&data).expect_err(&format!("without {p:?}.{key}"));
            assert!(err.contains("missing field"), "{p:?}.{key}: {err}");
            n += 1;
        }
    }
    assert!(n > 250, "fields checked: {n}");
}

/// The same list of edits as the `shared edits` test of agentkinds.test.ts: both parsers reject and accept the same files.
#[test]
fn shared_edits_both_parsers_reject_and_accept_the_same_files() {
    let edits: Value = serde_json::from_str(EDITS).unwrap();
    let apply = |e: &Value| {
        let mut data = raw();
        let mut path: Vec<Seg> = match e["kind"].as_u64() {
            Some(i) => vec![Seg::Key("kinds".into()), Seg::Idx(i as usize)],
            None => vec![],
        };
        path.extend(e["path"].as_array().unwrap().iter().map(|s| match s.as_u64() {
            Some(i) => Seg::Idx(i as usize),
            None => Seg::Key(s.as_str().unwrap().to_string()),
        }));
        let (last, parent) = path.split_last().unwrap();
        let slot = at(&mut data, parent);
        match last {
            Seg::Key(k) => {
                assert!(slot.get(k.as_str()).is_some(), "the edit must replace an existing field: {e}");
                slot[k.as_str()] = e["value"].clone();
            }
            Seg::Idx(i) => slot[*i] = e["value"].clone(),
        }
        data
    };
    let invalid = edits["invalid"].as_array().unwrap();
    assert!(invalid.len() >= 80, "invalid edits: {}", invalid.len());
    for e in invalid {
        assert!(parse_value(&apply(e)).is_err(), "must be rejected: {e}");
    }
    for e in edits["valid"].as_array().unwrap() {
        if let Err(err) = parse_value(&apply(e)) {
            panic!("must be accepted: {e}: {err}");
        }
    }
}

#[test]
fn patterns_and_value_lists_are_the_ones_of_agentkinds_ts() {
    let ts = TS_SOURCE.replace("\\/", "/");
    for (name, pattern) in PATTERNS {
        assert!(ts.contains(&format!("const {name} = /{pattern}/;")), "agentkinds.ts has another {name}");
    }
    assert_eq!(ts.matches("\nconst RE_").count(), PATTERNS.len(), "agentkinds.ts has a pattern this side lacks");
    for (name, values) in LISTS {
        let list = values.iter().map(|v| format!("'{v}'")).collect::<Vec<_>>().join(", ");
        assert!(ts.contains(&format!("const {name} = [{list}] as const;")), "agentkinds.ts has another {name}");
    }
    assert_eq!(ts.matches("] as const;").count(), LISTS.len(), "agentkinds.ts has a list this side lacks");
}

/// Twin of `TypeScript and Rust derive the same from the descriptors` (agentkinds.test.ts): same file, same fixture.
#[test]
fn derives_the_same_as_typescript_from_the_descriptors() {
    let home = Path::new("C:\\Users\\u");
    let win = |s: String| s.replace('/', "\\");
    let pairs = |rules: &[EnvRule], dir: &Path| env_of(rules, dir).iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>();
    let mut kinds = serde_json::Map::new();
    for k in all() {
        let own = home.join(format!("{}work", k.account.dir_prefix));
        let join = |parts: Vec<&[String]>| parts.concat().join(" ");
        let cmd = std::slice::from_ref(&k.launch.command);
        let isolated = k.launch.isolated_args.as_slice();
        kinds.insert(
            k.id.clone(),
            json!({
                "ownDir": own.to_string_lossy(),
                "defaultDir": win(k.default_dir(home).to_string_lossy().into_owned()),
                "env": pairs(&k.account.env, &own),
                "processEnv": pairs(&k.account.process_env, &own),
                "launch": join(vec![cmd, isolated]),
                "login": k.launch.login_args.as_ref().map(|l| join(vec![cmd, l.as_slice(), isolated])),
                "resume": k.launch.resume_args.as_ref().map(|r| r.iter().map(|a| a.replace("{id}", "ID")).collect::<Vec<_>>().join(" ")),
            }),
        );
    }
    let now = json!({
        "ids": all().iter().map(|k| k.id.as_str()).collect::<Vec<_>>(),
        "stable": all().iter().filter(|k| k.status == "stable").map(|k| k.id.as_str()).collect::<Vec<_>>(),
        "kinds": kinds,
    });
    let expected: Value = serde_json::from_str(AGREE).unwrap();
    for (id, v) in expected["kinds"].as_object().unwrap() {
        assert_eq!(now["kinds"].get(id), Some(v), "kind {id}");
    }
    assert_eq!(now, expected);
}

#[test]
fn lookups_by_id_and_by_alias() {
    assert_eq!(get("codex").map(|k| k.name.as_str()), Some("Codex"));
    assert!(get("agy").is_none(), "get is by id only");
    assert_eq!(find("agy").map(|k| k.id.as_str()), Some("antigravity"));
    assert_eq!(find(" AGY ").map(|k| k.id.as_str()), Some("antigravity"));
    assert_eq!(find("Antigravity").map(|k| k.id.as_str()), Some("antigravity"));
    assert!(find("gemini").is_none());
    assert!(find("").is_none());
}

#[test]
fn process_names() {
    let claude = get("claude").unwrap();
    assert!(claude.is_process("claude.exe") && claude.is_process("claude") && !claude.is_process("node.exe"));
    let agy = get("antigravity").unwrap();
    assert!(agy.is_process("agy.exe") && agy.is_process("AGY.EXE") && agy.is_process("agy"));
    assert!(!agy.is_process("agyle.exe") && !agy.is_process("antigravity.exe"));
    // Claude is found by its session file first: the name-only scan is for the rest, in the order of the file.
    let plain: Vec<&str> = plain_process_kinds().map(|k| k.id.as_str()).collect();
    assert_eq!(&plain[..3], ["codex", "opencode", "antigravity"]);
    assert!(!plain.contains(&"claude"));
    assert_eq!(machine_kind("agy"), Some("agy"));
    assert_eq!(machine_kind("antigravity-helper"), Some("agy"));
    assert_eq!(machine_kind("claude"), Some("claude"));
    assert_eq!(machine_kind("claude-code"), None);
    assert_eq!(machine_kind("codex-x86_64"), Some("codex"));
    assert_eq!(machine_kind("opencode"), None);
    // The process name of the experimental agents is not in their documentation: nothing is matched by name.
    for k in all().iter().filter(|k| k.status == "experimental") {
        for n in ["copilot.exe", "qwen.exe", "node.exe", "", &format!("{}.exe", k.launch.command)] {
            assert!(!k.is_process(n), "{} must not claim {n}", k.id);
        }
    }
}

#[test]
fn environment_rules() {
    let dir = Path::new("C:\\Users\\u\\.opencode-w");
    assert_eq!(env_value("{dir}", dir), "C:\\Users\\u\\.opencode-w");
    assert_eq!(env_value("{dir}/data", dir), "C:\\Users\\u\\.opencode-w\\data");
    assert_eq!(env_value("{dir}/a/b", dir), "C:\\Users\\u\\.opencode-w\\a\\b");
    assert_eq!(env_value("{parent}", dir), "C:\\Users\\u");
    assert_eq!(env_value("1", dir), "1");
    assert_eq!(
        env_of(&get("opencode").unwrap().account.env, dir),
        vec![("XDG_DATA_HOME".to_string(), "C:\\Users\\u\\.opencode-w\\data".to_string()), ("XDG_STATE_HOME".to_string(), "C:\\Users\\u\\.opencode-w\\state".to_string())]
    );
}

#[test]
fn capabilities_come_from_the_descriptor_and_an_unknown_kind_has_none() {
    let c = caps("claude");
    assert_eq!((c.hooks, c.si_mode, c.guard_rules, c.receipts, c.verified), ("claude", true, true, true, "live"));
    assert_eq!(caps("agy"), caps("antigravity"));
    let none = Caps { hooks: "none", si_mode: false, guard_rules: false, receipts: false, verified: "docs-only" };
    assert_eq!(caps("gemini"), none);
    assert_eq!(caps(""), none);
    for k in all().iter().filter(|k| k.status == "experimental") {
        assert_eq!(caps(&k.id), none, "{}", k.id);
    }
}

/// The history search reads the transcripts of exactly the kinds that name one of its parsers.
#[test]
fn every_transcript_parser_of_the_history_search_belongs_to_a_kind() {
    use crate::history_search::parse::Fmt;
    for (fmt, parser) in [(Fmt::Claude, "claude"), (Fmt::Codex, "codex"), (Fmt::Agy, "agy")] {
        let k = get(fmt.provider()).unwrap_or_else(|| panic!("no kind for {}", fmt.provider()));
        assert_eq!(k.transcripts.as_ref().and_then(|t| t.parser.as_deref()), Some(parser), "{}", k.id);
    }
    let with_parser = all().iter().filter(|k| k.transcripts.as_ref().is_some_and(|t| t.parser.is_some())).count();
    assert_eq!(with_parser, 3);
}

/// The agy adapter (providers.rs) has its own constants: they must say what the Antigravity descriptor says.
#[test]
fn the_agy_adapter_runs_what_the_antigravity_descriptor_says() {
    use crate::providers::{agy_env, AGY_FILE_TOKEN_ENV, AGY_TIMEOUT, AGY_USAGE_ARGS};
    let k = get("antigravity").unwrap();
    assert_eq!(k.launch.adapter, "agy");
    let status = k.session_status.as_ref().expect("antigravity has a status command");
    assert_eq!(status.args, AGY_USAGE_ARGS);
    assert_eq!(std::time::Duration::from_secs(status.timeout_secs), AGY_TIMEOUT);
    assert_eq!(status.parser, "agy-usage");

    // Own folder: the adapter's environment is the descriptor's `env` + `processEnv` (the order is the adapter's).
    let home = Path::new("C:\\Users\\u");
    let dir = home.join(".antigravity-work");
    let mut adapter = agy_env(Some(&dir), home);
    let mut described: Vec<(String, String)> = env_of(&k.account.env, &dir).into_iter().chain(env_of(&k.account.process_env, &dir)).collect();
    adapter.sort();
    described.sort();
    assert_eq!(adapter, described);
    assert!(k.account.process_env.iter().any(|r| r.var == AGY_FILE_TOKEN_ENV && r.value == "1"));
    // The usual folder: no variable at all.
    assert!(agy_env(None, home).is_empty());
}

/// The history search receives ONE home variable from its caller (`CODEX_HOME`): a descriptor naming another one would
/// be silently ignored, so it is an error here.
#[test]
fn the_history_search_knows_every_home_variable_the_descriptors_name() {
    use crate::history_search::sources::ENV_HOME_PASSED;
    let named: Vec<(&str, &str)> = all().iter()
        .filter_map(|k| Some((k.id.as_str(), k.transcripts.as_ref()?.env_home.as_deref()?)))
        .collect();
    assert_eq!(named, vec![("codex", ENV_HOME_PASSED)]);
}
