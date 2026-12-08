//! Snapshot of what the per-agent lists and lookups of the backend produced for the four agents Orchestra already knew
//! (Claude, Codex, opencode, Antigravity). `legacy_snapshot.json` was written on rel-060 (5eec2a5), BEFORE those lists
//! moved to the agent descriptors (`src/lib/agentkinds.json`): this test is the proof that moving them changed nothing.
//!
//! A deliberate behaviour change shows up as a diff of the snapshot in the commit that makes it. To rewrite it:
//! `AGENTKINDS_SNAPSHOT=write cargo test --bins agent_kinds::legacy_tests`

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

const SNAPSHOT: &str = include_str!("legacy_snapshot.json");
const LEGACY: [&str; 4] = ["claude", "codex", "opencode", "antigravity"];

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("orch-kinds-legacy-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A path as text with the temporary home replaced by `~`, so the snapshot does not depend on the machine. Separators stay as
/// the backend produced them (`~\.local/share/opencode` is what the UI has always received).
fn rel(s: &str, home: &Path) -> String {
    s.replace(&*home.to_string_lossy(), "~")
}

fn rel_value(v: Value, home: &Path) -> Value {
    match v {
        Value::String(s) => Value::String(rel(&s, home)),
        Value::Array(a) => Value::Array(a.into_iter().map(|x| rel_value(x, home)).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, x)| (k, rel_value(x, home))).collect()),
        other => other,
    }
}

/// Every file and folder under `root`, relative, sorted; files carry their text.
fn tree_of(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let r = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            if p.is_dir() {
                out.push(format!("{r}/"));
                walk(&p, root, out);
            } else {
                out.push(format!("{r} = {:?}", std::fs::read_to_string(&p).unwrap_or_default()));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

const PROCESS_NAMES: [&str; 20] = [
    "claude.exe", "claude", "claude-code.exe", "codex.exe", "codex", "codex-x86_64-pc-windows-msvc.exe", "codexa.exe", "opencode.exe",
    "opencode", "opencode-cli.exe", "agy.exe", "agy", "AGY.EXE", "agyle.exe", "antigravity.exe", "antigravity-helper.exe", "gemini.exe",
    "node.exe", "powershell.exe", "",
];

fn processes() -> Value {
    let mut pane = serde_json::Map::new();
    let mut machine = serde_json::Map::new();
    for n in PROCESS_NAMES {
        // The pane scanner sees lowercase names (`descendants` lowers them); the upper-case one is kept to pin `eq_ignore_ascii_case`.
        let found = crate::agents::detect_plain(&[(7, "powershell.exe".to_string()), (9, n.to_string())], "p1");
        pane.insert(n.to_string(), found.map(|a| json!({ "agent": a.agent, "pid": a.pid, "status": a.status })).unwrap_or(Value::Null));
        machine.insert(n.to_string(), json!(crate::machine::procs::kind_of(n, false)));
    }
    // First match wins when a pane has several agents in its tree.
    let both = |names: &[&str]| {
        let tree: Vec<(u32, String)> = names.iter().enumerate().map(|(i, n)| (i as u32 + 1, n.to_string())).collect();
        crate::agents::detect_plain(&tree, "p1").map(|a| a.agent)
    };
    json!({
        "pane": pane,
        "machine": machine,
        "paneOrder": {
            "agy+opencode+codex": both(&["agy.exe", "opencode.exe", "codex.exe"]),
            "agy+opencode": both(&["agy.exe", "opencode.exe"]),
            "agy": both(&["cmd.exe", "agy.exe"]),
        },
    })
}

fn detect(home: &Path) -> Value {
    let bin = home.join("bin");
    let lad = home.join("lad");
    for d in [".codex", ".local/share/opencode", ".gemini/antigravity-cli", ".antigravity-a/.gemini/antigravity-cli", ".antigravity-b", ".antigravity-", "bin", "lad/agy/bin", ".claude", ".claude-work", ".codex-work", ".opencode-work"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    for f in ["codex.cmd", "opencode.exe", "agy.exe"] {
        std::fs::write(bin.join(f), "").unwrap();
    }
    std::fs::write(lad.join("agy/bin/agy.exe"), "").unwrap();
    let path = std::env::join_paths([bin.clone()]).unwrap();
    let empty = home.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    // `kinds` (the same facts for every descriptor, new agents included) was added next to the fields the UI already read.
    let ser = |d: crate::providers::ProviderDetect| {
        let mut v = serde_json::to_value(d).unwrap();
        v.as_object_mut().unwrap().remove("kinds");
        rel_value(v, home)
    };
    json!({
        "all": ser(crate::providers::detect_in(Some(home), Some(path.as_os_str()), Some(&lad))),
        "onlyLocalAppData": ser(crate::providers::detect_in(Some(home), None, Some(&lad))),
        "nothing": ser(crate::providers::detect_in(Some(&empty), None, None)),
        "noHome": ser(crate::providers::detect_in(None, Some(path.as_os_str()), None)),
        "agyAccountDirs": crate::providers::agy_account_dirs(home).iter().map(|d| rel(d, home)).collect::<Vec<_>>(),
    })
}

fn account_dirs(home: &Path) -> Value {
    let h = home.to_string_lossy().into_owned();
    let cases: Vec<String> = [
        ".codex-work", ".opencode-work", ".antigravity-work", ".claude-work", ".codex-", ".codex", ".codex-a b", ".codex-ñ", ".opencode-a.b_c-d",
        ".antigravity-x/y", ".copilot-work", ".qwen-work",
    ]
    .iter()
    .map(|n| format!("{h}\\{n}"))
    .chain(["relative\\.codex-x".to_string(), format!("{h}\\sub\\.codex-x"), format!("{h}\\..\\.codex-x")])
    .collect();
    let mut out = serde_json::Map::new();
    for p in LEGACY.iter().chain(["gemini", ""].iter()) {
        let mut per = serde_json::Map::new();
        for c in &cases {
            let r = match crate::providers::valid_account_dir(p, c, home) {
                Ok(d) => format!("ok {}", rel(&d.to_string_lossy(), home)),
                Err(e) => format!("err {e}"),
            };
            per.insert(rel(c, home), json!(r));
        }
        out.insert(p.to_string(), Value::Object(per));
    }
    Value::Object(out)
}

fn prepare(home: &Path) -> Value {
    let mut out = serde_json::Map::new();
    for p in LEGACY {
        let dir = home.join(format!(".{p}-new"));
        let first = crate::providers::prepare_in(p, &dir.to_string_lossy(), home);
        let files = tree_of(&dir);
        let second = crate::providers::prepare_in(p, &dir.to_string_lossy(), home);
        let show = |r: Result<crate::providers::ProviderPrepared, String>| match r {
            Ok(x) => json!({ "created": x.created, "wroteConfig": x.wrote_config }),
            Err(e) => json!({ "err": e }),
        };
        // A folder that already had content: nothing of the user's is touched.
        let used = home.join(format!(".{p}-used"));
        std::fs::create_dir_all(&used).unwrap();
        std::fs::write(used.join("keep.txt"), "x").unwrap();
        let third = crate::providers::prepare_in(p, &used.to_string_lossy(), home);
        out.insert(p.to_string(), json!({ "first": show(first), "files": files, "again": show(second), "used": show(third), "usedFiles": tree_of(&used) }));
    }
    Value::Object(out)
}

#[allow(clippy::type_complexity)] // the shape `providers::status_command` returns
fn status(home: &Path) -> Value {
    let mut out = serde_json::Map::new();
    for p in LEGACY {
        let own = home.join(format!(".{p}-work")).to_string_lossy().into_owned();
        let show = |r: Result<(&'static str, Vec<&'static str>, Vec<(String, String)>), String>| match r {
            Ok((prog, args, env)) => json!({ "prog": prog, "args": args, "env": env.iter().map(|(k, v)| format!("{k}={}", rel(v, home))).collect::<Vec<_>>() }),
            Err(e) => json!({ "err": e }),
        };
        out.insert(
            p.to_string(),
            json!({
                "default": show(crate::providers::status_command(p, "", true, home)),
                "own": show(crate::providers::status_command(p, &own, false, home)),
                "ownBadDir": show(crate::providers::status_command(p, "C:\\elsewhere\\.x", false, home)),
            }),
        );
    }
    let agy = |d: Option<&Path>| crate::providers::agy_env(d, home).iter().map(|(k, v)| format!("{k}={}", rel(v, home))).collect::<Vec<_>>();
    out.insert("agyEnv".into(), json!({ "default": agy(None), "own": agy(Some(&home.join(".antigravity-work"))) }));
    out.insert("agyUsageArgs".into(), json!(crate::providers::AGY_USAGE_ARGS));
    Value::Object(out)
}

fn history(home: &Path) -> Value {
    use crate::history_search::sources;
    let list = |v: Vec<sources::Account>| {
        v.iter().map(|a| format!("{} {} {}", a.fmt.provider(), rel(&a.dir.to_string_lossy(), home), if a.is_default { "default" } else { "own" })).collect::<Vec<_>>()
    };
    let extra = home.join("elsewhere-codex");
    std::fs::create_dir_all(&extra).unwrap();
    let keys = [
        "claude:0a1b2c3d", "codex:0a1b2c3d", "antigravity:0a1b2c3d", "opencode:0a1b2c3d", "agy:0a1b2c3d", "gemini:0a1b2c3d", "copilot:0a1b2c3d",
        "qwen:0a1b2c3d", "claude:a/agent-x", "claude:..", "CLAUDE:x", ":x", "x",
    ];
    json!({
        "accounts": list(sources::accounts(home, None)),
        "accountsWithCodexHome": list(sources::accounts(home, Some(&extra))),
        "accountsCodexHomeIsDefault": list(sources::accounts(home, Some(&home.join(".codex")))),
        "validSessionKey": keys.iter().map(|k| (k.to_string(), json!(crate::history_search::valid_session_key(k)))).collect::<serde_json::Map<_, _>>(),
    })
}

fn snapshot() -> Value {
    let home = tmp("home");
    let out = json!({
        "processes": processes(),
        "detect": detect(&home),
        "accountDirs": account_dirs(&home),
        "prepare": prepare(&home),
        "status": status(&home),
        "history": history(&home),
    });
    let _ = std::fs::remove_dir_all(&home);
    out
}

#[test]
fn legacy_agents_produce_what_they_produced_before_the_descriptors() {
    let now = snapshot();
    if std::env::var("AGENTKINDS_SNAPSHOT").as_deref() == Ok("write") {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/agent_kinds/legacy_snapshot.json");
        std::fs::write(file, format!("{}\n", serde_json::to_string_pretty(&now).unwrap())).unwrap();
        return;
    }
    let before: Value = serde_json::from_str(SNAPSHOT).unwrap();
    // Section by section, so a failure names what moved.
    for (k, v) in before.as_object().unwrap() {
        assert_eq!(now.get(k), Some(v), "section {k}");
    }
    assert_eq!(now, before);
}
