//! Addon "Second Opinion": an MCP server (stdio, Node) that lets an agent ask models from another family for an opinion
//! (Gemini through Antigravity CLI, GPT through Codex CLI, OpenRouter, a local server), passing them the conversation.
//!
//! - The server is a single bundled .mjs (scripts/build-second-opinion.mjs), embedded in the exe like ConPTY
//!   (conpty_bundle.rs) and extracted to `<data>/addons/second-opinion.mjs` when it is switched on or the card is opened.
//! - It is registered as the user-level MCP server `second-opinion` in the accounts the user ticks, with the MCP manager
//!   (mcp_manager::write) for Claude, Codex and opencode, and with `agy mcp add/remove` for Antigravity. So it works in
//!   any session of that account even when Orchestra is closed.
//! - Only an entry that Orchestra added is removed or replaced: the mark is the SECOND_OPINION_DATA_DIR variable in its
//!   `env`. A foreign `second-opinion` is left alone and reported.
//! - Its config (models.json: models, Google/Codex accounts it uses, limits), the log and the quota cache
//!   live in `<data>/addons/second-opinion/`, not next to the script. The server reads it again on every call.

use crate::mcp_manager::write::{self, Change, CliOp, DefInput, Env, Kv};
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const MCP_NAME: &str = "second-opinion";
/// OpenRouter key in the vault (optional).
pub const KEY_OPENROUTER: &str = "addon.second-opinion.openrouter";
/// Variable that marks an entry as added by Orchestra (and tells the server where its data is).
const MARKER: &str = "SECOND_OPINION_DATA_DIR";
const SCRIPT: &[u8] = include_bytes!("../addons/second-opinion.mjs");
const TEMPLATE: &str = include_str!("../../addons/second-opinion/models.default.json");
const AGY_TIMEOUT: Duration = Duration::from_secs(45);
/// `agy usage` at most once a minute per account, unless asked by hand.
const USAGE_EVERY: Duration = Duration::from_secs(60);

// ---------- paths and files ----------

#[derive(Debug, Clone)]
pub(crate) struct Paths {
    pub base: PathBuf,
    pub script: PathBuf,
    pub data: PathBuf,
}

pub(crate) fn paths(base: &Path) -> Paths {
    let addons = base.join("addons");
    Paths { base: base.to_path_buf(), script: addons.join("second-opinion.mjs"), data: addons.join(MCP_NAME) }
}

fn config_file(p: &Paths) -> PathBuf {
    p.data.join("models.json")
}

/// Config file of the first version (Spanish keys). Migrated to models.json and kept as `modelos.json.bak`.
fn old_config_file(p: &Paths) -> PathBuf {
    p.data.join("modelos.json")
}

/// Old Spanish config keys -> English ones, per section (compatibility list: do not translate these strings).
const OLD_TOP: &[(&str, &str)] = &[("proveedores", "providers"), ("modelos", "models"), ("consejo_por_defecto", "panel_default"), ("max_tokens_salida", "max_output_tokens")];
const OLD_PROVIDER: &[(&str, &str)] = &[("tipo", "type"), ("entrada", "input"), ("clave", "key"), ("razonamiento", "reasoning"), ("nota", "note")];
const OLD_MODEL: &[(&str, &str)] = &[("proveedor", "provider"), ("nota", "note"), ("precio", "price")];
const OLD_ACCOUNT: &[(&str, &str)] = &[("tipo", "type")];

fn rename_keys(v: &mut Value, map: &[(&str, &str)]) -> bool {
    let Some(o) = v.as_object_mut() else { return false };
    let mut changed = false;
    for (old, new) in map {
        if let Some(x) = o.remove(*old) {
            changed = true;
            // The new key wins if both are there.
            o.entry(new.to_string()).or_insert(x);
        }
    }
    if o.get("input").and_then(Value::as_str) == Some("archivo") {
        o.insert("input".into(), Value::String("file".into()));
        changed = true;
    }
    changed
}

/// Translates a config written with the old Spanish keys (same mapping as the server's migrateConfig). Returns whether it changed.
pub(crate) fn migrate_config(v: &mut Value) -> bool {
    let mut changed = rename_keys(v, OLD_TOP);
    for (section, map) in [("providers", OLD_PROVIDER), ("models", OLD_MODEL)] {
        if let Some(o) = v.get_mut(section).and_then(Value::as_object_mut) {
            for (_, item) in o.iter_mut() {
                changed |= rename_keys(item, map);
            }
        }
    }
    if let Some(a) = v.get_mut("accounts").and_then(Value::as_array_mut) {
        for item in a.iter_mut() {
            changed |= rename_keys(item, OLD_ACCOUNT);
        }
    }
    changed
}

/// models.json with English keys: from modelos.json (first version) if that is all there is, or rewritten in place if
/// it still has old keys. Nothing is lost: unknown keys are kept and the old file stays as modelos.json.bak.
/// Providers added in later versions (today: `claude`) reach configs written before them: the provider, its template
/// models (if the name is free; enabled, not in the panel) and its Default account (if the config lists accounts).
/// Only once: if the user removes the models later, the provider stays and nothing is added again.
pub(crate) fn add_new_providers(v: &mut Value) -> bool {
    let t: Value = serde_json::from_str(TEMPLATE).unwrap_or(Value::Null);
    let mut changed = false;
    for name in ["claude"] {
        let (Some(provs), Some(tp)) = (v.get("providers").and_then(Value::as_object), t["providers"].get(name)) else { continue };
        if provs.contains_key(name) {
            continue;
        }
        v["providers"][name] = tp.clone();
        if let (Some(models), Some(tm)) = (v.get_mut("models").and_then(Value::as_object_mut), t["models"].as_object()) {
            for (n, m) in tm.iter().filter(|(_, m)| m["provider"] == name) {
                models.entry(n.clone()).or_insert_with(|| m.clone());
            }
        }
        if let Some(accs) = v.get_mut("accounts").and_then(Value::as_array_mut) {
            if !accs.iter().any(|a| a["type"] == name) {
                accs.extend(t["accounts"].as_array().into_iter().flatten().filter(|a| a["type"] == name).cloned());
            }
        }
        changed = true;
    }
    changed
}

fn migrate_files(p: &Paths) -> Result<(), String> {
    let cfg = config_file(p);
    let old = old_config_file(p);
    let (src, from_old) = if cfg.exists() { (cfg.clone(), false) } else if old.exists() { (old.clone(), true) } else { return Ok(()) };
    let Some(mut v) = std::fs::read_to_string(&src).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { return Ok(()) };
    let migrated = migrate_config(&mut v);
    let (repaired, forget) = repair_account_ids(&mut v);
    if add_new_providers(&mut v) | migrated || from_old || repaired {
        write_atomic(&cfg, serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?.as_bytes())?;
    }
    if from_old {
        let _ = std::fs::rename(&old, p.data.join("modelos.json.bak"));
    }
    forget_records(p, &forget);
    Ok(())
}

// ---------- account ids ----------

/// The folder as the ids see it: `\` separators, no trailing one, lower case (Windows folders ignore case).
fn norm_dir(dir: &str) -> String {
    dir.replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// FNV-1a (32 bits) of the normalised folder, 8 hex digits. The same function is in `src/lib/secondopinion.ts`.
pub(crate) fn dir_hash(dir: &str) -> String {
    let h = norm_dir(dir).bytes().fold(0x811c_9dc5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
    format!("{h:08x}")
}

/// `base` if no other account of the list has it; otherwise `<base>-<hash of the folder>` (stable: it depends on the
/// folder, not on the order), and a counter only if even that is taken.
pub(crate) fn unique_id(base: &str, dir: Option<&str>, taken: &HashSet<String>) -> String {
    if !taken.contains(base) {
        return base.to_string();
    }
    let h = format!("{base}-{}", dir_hash(dir.unwrap_or("default")));
    if !taken.contains(&h) {
        return h;
    }
    (2..).map(|n| format!("{h}-{n}")).find(|c| !taken.contains(c)).unwrap_or(h)
}

/// Gives every account of a list its own id: the first keeps it, a later one with the same id gets [`unique_id`].
fn dedupe_ids(list: &mut [LlmAccount]) {
    let mut taken = HashSet::new();
    for a in list.iter_mut() {
        a.id = unique_id(&a.id, a.dir.as_deref(), &taken);
        taken.insert(a.id.clone());
    }
}

/// The id of a saved account as the addon reads it (`String(a.id)`); a missing one is made from its folder.
fn saved_id(a: &Value) -> String {
    match &a["id"] {
        Value::String(s) => s.clone(),
        Value::Null => a["dir"].as_str().map(|d| account_id(Path::new(d))).unwrap_or_else(|| "default".into()),
        other => other.to_string(),
    }
}

/// Repairs saved accounts that the addon could mix up (it finds an account by its type and id, and keeps its quota and
/// live-test records under them): the same folder twice keeps its first entry; two folders with one id keep it for the
/// first (what a pinned or follow-up call found until now) and give the next a new [`unique_id`]. Returns whether
/// anything changed and the `<type>:<id>` records to forget: they may have been earned by the other folder. Running it
/// again changes nothing.
pub(crate) fn repair_account_ids(v: &mut Value) -> (bool, Vec<String>) {
    let Some(accs) = v.get_mut("accounts").and_then(Value::as_array_mut) else { return (false, vec![]) };
    let kind = |a: &Value| a["type"].as_str().unwrap_or("agy").to_string();
    let mut taken: HashMap<String, HashSet<String>> = HashMap::new();
    for a in accs.iter() {
        taken.entry(kind(a)).or_default().insert(saved_id(a));
    }
    let mut seen_ids: HashSet<(String, String)> = HashSet::new();
    let mut seen_dirs: HashSet<(String, String)> = HashSet::new();
    let mut forget = Vec::new();
    let mut changed = false;
    let mut keep = Vec::new();
    for mut a in accs.drain(..) {
        let ty = kind(&a);
        if !seen_dirs.insert((ty.clone(), a["dir"].as_str().map(norm_dir).unwrap_or_default())) {
            changed = true;
            continue;
        }
        let id = saved_id(&a);
        if a["id"] != Value::String(id.clone()) {
            changed = true;
        }
        let id = if seen_ids.contains(&(ty.clone(), id.clone())) {
            let set = taken.entry(ty.clone()).or_default();
            let new = unique_id(&id, a["dir"].as_str(), set);
            set.insert(new.clone());
            forget.push(format!("{ty}:{id}"));
            changed = true;
            new
        } else {
            id
        };
        if a.is_object() {
            a["id"] = Value::String(id.clone());
        }
        seen_ids.insert((ty, id));
        keep.push(a);
    }
    *accs = keep;
    forget.sort();
    forget.dedup();
    (changed, forget)
}

/// Drops the quota and live-test records of repaired ids (`quota.json`, `probes.json` of the addon's data).
fn forget_records(p: &Paths, keys: &[String]) {
    if keys.is_empty() {
        return;
    }
    for name in ["quota.json", "probes.json"] {
        let f = p.data.join(name);
        let Some(mut v) = std::fs::read_to_string(&f).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { continue };
        let Some(o) = v.as_object_mut() else { continue };
        let before = o.len();
        for k in keys {
            o.remove(k.as_str());
        }
        if o.len() != before {
            let _ = write_atomic(&f, v.to_string().as_bytes());
        }
    }
}

/// The first `(type, id)` that two saved accounts share, if any.
pub(crate) fn duplicate_account(v: &Value) -> Option<(String, String)> {
    let mut seen = HashSet::new();
    v["accounts"].as_array().into_iter().flatten().map(|a| (a["type"].as_str().unwrap_or("agy").to_string(), saved_id(a))).find(|k| !seen.insert(k.clone()))
}

/// Extracts the script if it is missing or changed (after updating Orchestra), copies the model template if there is none
pub(crate) fn ensure_files(p: &Paths) -> Result<(), String> {
    std::fs::create_dir_all(&p.data).map_err(|e| format!("could not create {}: {e}", p.data.display()))?;
    if std::fs::read(&p.script).ok().as_deref() != Some(SCRIPT) {
        write_atomic(&p.script, SCRIPT)?;
    }
    migrate_files(p)?;
    let cfg = config_file(p);
    if !cfg.exists() {
        write_atomic(&cfg, TEMPLATE.as_bytes())?;
    }
    Ok(())
}

fn write_atomic(f: &Path, bytes: &[u8]) -> Result<(), String> {
    // Its own temporary name: two windows of the card may save at once.
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = f.with_extension(format!("tmp-orchestra-{}-{n}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("could not write {}: {e}", f.display()))?;
    std::fs::rename(&tmp, f).map_err(|e| format!("could not write {}: {e}", f.display()))
}

// ---------- programs ----------

/// First `<name>` of `names` in some folder of `path`.
pub(crate) fn find_on_path(path: Option<&OsStr>, names: &[&str]) -> Option<PathBuf> {
    let path = path?;
    std::env::split_paths(path).find_map(|d| names.iter().map(|n| d.join(n)).find(|f| f.is_file()))
}

pub(crate) fn find_node(path: Option<&OsStr>) -> Option<PathBuf> {
    find_on_path(path, &["node.exe", "node"])
}

/// Like the server (agyExe): `%LOCALAPPDATA%\agy\bin`, `~\.local\bin` and PATH.
pub(crate) fn find_agy(path: Option<&OsStr>, local_app_data: Option<&Path>, home: &Path) -> Option<PathBuf> {
    let fixed = [local_app_data.map(|l| l.join("agy").join("bin").join("agy.exe")), Some(home.join(".local").join("bin").join("agy.exe"))];
    fixed.into_iter().flatten().find(|f| f.is_file()).or_else(|| find_on_path(path, &["agy.exe", "agy"]))
}

pub(crate) fn find_codex(path: Option<&OsStr>, local_app_data: Option<&Path>) -> Option<PathBuf> {
    find_on_path(path, &["codex.exe", "codex.cmd", "codex"])
        .or_else(|| local_app_data.map(|l| l.join("Programs").join("OpenAI").join("Codex").join("bin").join("codex.exe")).filter(|f| f.is_file()))
}

/// Claude Code CLI (provider `claude` of the addon: `claude -p`, read-only). Same places the server looks.
pub(crate) fn find_claude(path: Option<&OsStr>, home: &Path) -> Option<PathBuf> {
    find_on_path(path, &["claude.exe", "claude.cmd", "claude"]).or_else(|| Some(home.join(".local").join("bin").join("claude.exe")).filter(|f| f.is_file()))
}

// ---------- Antigravity (Google), Codex and Claude accounts ----------

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LlmAccount {
    /// "default" or the folder name (without the leading dot).
    pub id: String,
    pub label: String,
    /// None = the default account (agy: the keychain one; Codex: ~/.codex).
    pub dir: Option<String>,
    /// Found when scanning home (otherwise, added by hand in the config).
    pub detected: bool,
}

/// Is it an agy account folder? (what `agy` leaves with USERPROFILE=<folder>).
pub(crate) fn agy_dir_valid(d: &Path) -> bool {
    d.join(".gemini").join("antigravity-cli").is_dir()
}

pub(crate) fn codex_dir_valid(d: &Path) -> bool {
    d.join("auth.json").is_file() || d.join("config.toml").is_file()
}

pub(crate) fn account_id(dir: &Path) -> String {
    let n = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let n = n.trim_start_matches('.');
    let id: String = n.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_ascii_lowercase() } else { '-' }).collect();
    if id.is_empty() || id == "default" { format!("dir-{id}") } else { id }
}

/// Default + each `~\.antigravity-<name>` with `.gemini\antigravity-cli\` (format of Orchestra's accounts).
/// Reads no tokens: it only checks that the folder exists.
pub(crate) fn agy_accounts(home: &Path) -> Vec<LlmAccount> {
    let mut out = vec![LlmAccount { id: "default".into(), label: "Default".into(), dir: None, detected: true }];
    if let Ok(rd) = std::fs::read_dir(home) {
        let mut dirs: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir() && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(".antigravity-")) && agy_dir_valid(p))
            .collect();
        dirs.sort();
        for d in dirs {
            let id = account_id(&d);
            out.push(LlmAccount { label: id.trim_start_matches("antigravity-").to_string(), id, dir: Some(d.to_string_lossy().into_owned()), detected: true });
        }
    }
    dedupe_ids(&mut out);
    out
}

pub(crate) fn codex_accounts(home: &Path) -> Vec<LlmAccount> {
    let mut out: Vec<LlmAccount> = crate::mcp_manager::codex_dirs(home)
        .into_iter()
        .map(|(d, def)| {
            if def {
                LlmAccount { id: "default".into(), label: "Default".into(), dir: None, detected: true }
            } else {
                let id = account_id(&d);
                LlmAccount { label: id.clone(), id, dir: Some(d.to_string_lossy().into_owned()), detected: true }
            }
        })
        .collect();
    dedupe_ids(&mut out);
    out
}

/// Claude accounts for the `claude` provider: Default (~/.claude, no CLAUDE_CONFIG_DIR) + each `~\.claude-<name>`.
/// The label is the folder name, never the account email.
pub(crate) fn claude_accounts(home: &Path) -> Vec<LlmAccount> {
    let mut out = vec![LlmAccount { id: "default".into(), label: "Default".into(), dir: None, detected: true }];
    for (d, _, def) in crate::mcp_manager::claude_dirs(home) {
        if def {
            continue;
        }
        let id = account_id(&d);
        out.push(LlmAccount { label: id.clone(), id, dir: Some(d.to_string_lossy().into_owned()), detected: true });
    }
    dedupe_ids(&mut out);
    out
}

/// Accounts added by hand in the config (`accounts` with a folder that did not show up when scanning).
fn manual_accounts(cfg: &Value, kind: &str, detected: &[LlmAccount]) -> Vec<LlmAccount> {
    let mut out = Vec::new();
    for a in cfg["accounts"].as_array().into_iter().flatten() {
        if a["type"].as_str().unwrap_or("agy") != kind {
            continue;
        }
        let Some(dir) = a["dir"].as_str() else { continue };
        if detected.iter().chain(out.iter()).any(|d: &LlmAccount| d.dir.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(dir))) {
            continue;
        }
        out.push(LlmAccount {
            id: a["id"].as_str().map(str::to_string).unwrap_or_else(|| account_id(Path::new(dir))),
            label: a["label"].as_str().unwrap_or(dir).to_string(),
            dir: Some(dir.to_string()),
            detected: false,
        });
    }
    out
}

/// Environment of an agy account: Default without variables; a folder with Orchestra's format.
/// If the addon's user folder is not the process one (isolated e2e), Default is that folder, with tokens in a file.
pub(crate) fn agy_env(dir: Option<&str>, home: &Path) -> Vec<(String, String)> {
    let proc_home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    match dir {
        None if proc_home.as_deref() == Some(home) => vec![],
        None => agy_env(Some(&home.to_string_lossy()), home),
        Some(d) => vec![
            ("USERPROFILE".into(), d.to_string()),
            ("HOME".into(), home.to_string_lossy().into_owned()),
            ("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".into(), "1".into()),
        ],
    }
}

/// Folder where agy keeps its config (the mcp_config.json one) for an account.
fn agy_home(dir: Option<&str>, home: &Path) -> PathBuf {
    dir.map(PathBuf::from).unwrap_or_else(|| home.to_path_buf())
}

// ---------- where it is available (agent accounts) ----------

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentTarget {
    /// "claude:<dir>" | "codex:<dir>" | "opencode:global" | "agy:<id>"
    pub id: String,
    pub provider: &'static str,
    pub label: String,
    pub dir: String,
    pub is_default: bool,
    /// "off" | "ours" | "foreign"
    pub state: &'static str,
    pub error: Option<String>,
}

fn is_ours(env: &[(String, String)]) -> bool {
    env.iter().any(|(k, _)| k == MARKER)
}

/// `[mcp_servers.second-opinion]` section (and its subtables) of a Codex config.toml.
pub(crate) fn codex_state(toml: &str) -> &'static str {
    let mut inside = false;
    let mut found = false;
    let mut ours = false;
    for line in toml.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            let h = l.trim_start_matches('[').trim_end_matches(']').replace('"', "");
            inside = h == format!("mcp_servers.{MCP_NAME}") || h.starts_with(&format!("mcp_servers.{MCP_NAME}."));
            found |= inside;
            continue;
        }
        if inside && l.contains(MARKER) {
            ours = true;
        }
    }
    match (found, ours) {
        (false, _) => "off",
        (true, true) => "ours",
        _ => "foreign",
    }
}

/// `mcpServers.second-opinion` of agy's mcp_config.json.
pub(crate) fn agy_state(text: &str) -> &'static str {
    let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let e = &v["mcpServers"][MCP_NAME];
    if e.is_null() {
        "off"
    } else if e["env"].get(MARKER).is_some() {
        "ours"
    } else {
        "foreign"
    }
}

fn agy_config(dir: Option<&str>, home: &Path) -> PathBuf {
    agy_home(dir, home).join(".gemini").join("config").join("mcp_config.json")
}

fn state_of(env: &Env, id: &str) -> Result<&'static str, String> {
    if id.starts_with("codex:") {
        let t = write::resolve_target(env, id)?;
        return Ok(codex_state(&std::fs::read_to_string(&t.file).unwrap_or_default()));
    }
    Ok(match write::existing_def(env, id, MCP_NAME)? {
        None => "off",
        Some(d) if is_ours(&d.env) => "ours",
        Some(_) => "foreign",
    })
}

pub(crate) fn agent_targets(env: &Env, cfg: &Value, codex_installed: bool, opencode: bool) -> Vec<AgentTarget> {
    let mut out = Vec::new();
    let mut push = |id: String, provider: &'static str, label: String, dir: String, is_default: bool| {
        let (state, error) = match state_of(env, &id) {
            Ok(s) => (s, None),
            Err(e) => ("off", Some(e)),
        };
        out.push(AgentTarget { id, provider, label, dir, state, error, is_default });
    };
    for (d, f, def) in crate::mcp_manager::claude_dirs(env.home) {
        let label = crate::mcp_manager::parse_claude_json(&std::fs::read_to_string(&f).unwrap_or_default()).ok().and_then(|(_, e)| e);
        let name = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        push(format!("claude:{}", d.to_string_lossy()), "claude", label.unwrap_or(name), d.to_string_lossy().into_owned(), def);
    }
    if codex_installed {
        for (d, def) in crate::mcp_manager::codex_dirs(env.home) {
            let name = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            push(format!("codex:{}", d.to_string_lossy()), "codex", name, d.to_string_lossy().into_owned(), def);
        }
    }
    if opencode {
        push("opencode:global".into(), "opencode", "opencode".into(), env.opencode_dir.to_string_lossy().into_owned(), true);
    }
    let detected = agy_accounts(env.home);
    let manual = manual_accounts(cfg, "agy", &detected);
    // `agy:<id>` names the account to register in: two accounts must never share it.
    let mut all: Vec<LlmAccount> = detected.into_iter().chain(manual).collect();
    dedupe_ids(&mut all);
    for a in all {
        let f = agy_config(a.dir.as_deref(), env.home);
        let state = agy_state(&std::fs::read_to_string(&f).unwrap_or_default());
        out.push(AgentTarget {
            id: format!("agy:{}", a.id),
            provider: "agy",
            label: a.label,
            dir: agy_home(a.dir.as_deref(), env.home).to_string_lossy().into_owned(),
            is_default: a.dir.is_none(),
            state,
            error: None,
        });
    }
    out
}

// ---------- entry that gets registered ----------

/// The addon's user folder, for the server, only when it is not this process's own profile (the isolated e2e's
/// `ORCHESTRA_SO_HOME`). Otherwise the server asks the OS for the profile itself, so ordinary entries never carry a path
/// that could go stale. It is where the Default accounts live: the server's own environment is its CALLER's.
pub(crate) fn user_home_env(home: &Path, proc_home: Option<&Path>) -> Option<(String, String)> {
    (proc_home != Some(home)).then(|| ("SECOND_OPINION_USER_HOME".to_string(), home.to_string_lossy().into_owned()))
}

fn proc_home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)
}

/// What is written in each account: `node <script>` with the paths already resolved (Orchestra may be closed).
pub(crate) fn def_for(t: &AgentTarget, p: &Paths, openrouter_key: Option<&str>, user_home: Option<(String, String)>) -> DefInput {
    let mut env = vec![
        Kv { key: MARKER.into(), value: p.data.to_string_lossy().into_owned() },
        Kv { key: "SECOND_OPINION_ORCHESTRA_DIR".into(), value: p.base.to_string_lossy().into_owned() },
    ];
    if let Some((key, value)) = user_home {
        env.push(Kv { key, value });
    }
    if t.provider != "claude" {
        env.push(Kv { key: "SECOND_OPINION_HOST".into(), value: t.provider.into() });
    }
    // Codex does not pass its whole environment to MCP servers: the server needs to know which CODEX_HOME to read the session from.
    if t.provider == "codex" {
        env.push(Kv { key: "CODEX_HOME".into(), value: t.dir.clone() });
    }
    if let Some(k) = openrouter_key.filter(|k| !k.is_empty()) {
        env.push(Kv { key: "OPENROUTER_API_KEY".into(), value: k.into() });
    }
    DefInput {
        name: MCP_NAME.into(),
        transport: "stdio".into(),
        command: Some("node".into()),
        args: vec![p.script.to_string_lossy().into_owned()],
        env,
        ..Default::default()
    }
}

/// The entry `agy mcp add` writes in `mcp_config.json` (agy 1.5: `args`, `command`, `disabled`, `env`). Orchestra writes it
/// itself: `agy mcp add` only takes env values as `--env K=V` on its command line, and the OpenRouter key is one of them.
pub(crate) fn agy_entry(d: &DefInput) -> Value {
    serde_json::json!({
        "command": d.command.clone().unwrap_or_default(),
        "args": d.args,
        "disabled": false,
        "env": d.env.iter().map(|kv| (kv.key.clone(), Value::String(kv.value.clone()))).collect::<serde_json::Map<_, _>>(),
    })
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RegResult {
    pub id: String,
    /// "ok" | "failed" | "skipped"
    pub status: &'static str,
    pub msg: String,
}

/// What to do in an account given what is there and what was asked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Action {
    Add,
    Replace,
    Remove,
    Nothing(&'static str),
}

pub(crate) fn decide(state: &str, on: bool) -> Action {
    match (state, on) {
        ("off", true) => Action::Add,
        ("ours", true) => Action::Replace,
        ("ours", false) => Action::Remove,
        ("off", false) => Action::Nothing("not registered"),
        // A "second-opinion" that Orchestra did not add: neither overwritten nor removed.
        _ => Action::Nothing("there is already a second-opinion entry that Orchestra did not add: left as it is"),
    }
}

pub(crate) struct Ctx<'a> {
    pub env: &'a Env<'a>,
    pub paths: &'a Paths,
    pub node: bool,
    pub key: Option<String>,
    pub agy_exe: Option<PathBuf>,
    pub backups: PathBuf,
    pub run: write::Runner<'a>,
}

pub(crate) fn register(ctx: &Ctx, targets: &[AgentTarget], ids: &[String], on: bool) -> Vec<RegResult> {
    let mut out = Vec::new();
    for id in ids {
        let Some(t) = targets.iter().find(|t| &t.id == id) else {
            out.push(RegResult { id: id.clone(), status: "failed", msg: "unknown account".into() });
            continue;
        };
        let action = decide(t.state, on);
        if on && !ctx.node && action != Action::Remove {
            out.push(RegResult { id: id.clone(), status: "skipped", msg: "Node.js is not on PATH".into() });
            continue;
        }
        let def = def_for(t, ctx.paths, ctx.key.as_deref(), user_home_env(ctx.env.home, proc_home().as_deref()));
        let r = match action {
            Action::Nothing(why) => RegResult { id: id.clone(), status: "skipped", msg: why.into() },
            _ if t.provider == "agy" => register_agy(ctx, t, &def, action),
            Action::Add | Action::Replace => via_manager(ctx, id, Change::Add { def, targets: vec![id.clone()], replace: action == Action::Replace }),
            Action::Remove => via_manager(ctx, id, Change::Remove { name: MCP_NAME.into(), targets: vec![id.clone()], include_local: false }),
        };
        out.push(r);
    }
    out
}

fn via_manager(ctx: &Ctx, id: &str, change: Change) -> RegResult {
    let src = |_: &write::SourceRef| -> Result<crate::mcp_manager::RawDef, String> { Err("no source".into()) };
    match write::apply(ctx.env, &change, &src, &ctx.backups, ctx.run) {
        Ok(r) => match r.steps.into_iter().next() {
            Some(s) => RegResult { id: id.into(), status: s.status, msg: s.msg },
            None => RegResult { id: id.into(), status: "failed", msg: "nothing done".into() },
        },
        Err(e) => RegResult { id: id.into(), status: "failed", msg: e },
    }
}

fn register_agy(ctx: &Ctx, t: &AgentTarget, def: &DefInput, action: Action) -> RegResult {
    let Some(exe) = &ctx.agy_exe else {
        return RegResult { id: t.id.clone(), status: "failed", msg: "agy is not installed".into() };
    };
    let dir = (!t.is_default).then_some(t.dir.as_str());
    let mut env = agy_env(dir, ctx.env.home);
    // run_cli looks for the program in the PATH it is given: agy's folder first.
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = exe.parent().map(|p| vec![p.to_path_buf()]).unwrap_or_default();
    dirs.extend(std::env::split_paths(&path));
    env.push(("PATH".into(), std::env::join_paths(dirs).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()));
    let secrets: Vec<&str> = def.env.iter().filter(|kv| kv.key.contains("KEY")).map(|kv| kv.value.as_str()).collect();
    let file = agy_config(dir, ctx.env.home);
    if action != Action::Remove {
        // Written here, not with `agy mcp add`: the values would be on its command line.
        let want = agy_entry(def);
        let r = write::set_json_key(&file, &["mcpServers", MCP_NAME], &want);
        // Read back: the entry is exactly the one written (values included), not only marked as ours.
        let now: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap_or_default()).unwrap_or(Value::Null);
        return match r {
            Ok(()) if now["mcpServers"][MCP_NAME] == want => RegResult { id: t.id.clone(), status: "ok", msg: String::new() },
            Ok(()) => RegResult { id: t.id.clone(), status: "failed", msg: format!("{} not updated", file.display()) },
            Err(e) => RegResult { id: t.id.clone(), status: "failed", msg: crate::mcp_manager::scrub_msg(&e, &secrets) },
        };
    }
    let op = CliOp { program: "agy", args: vec!["mcp".into(), "remove".into(), MCP_NAME.into()], env, cwd: None };
    match (ctx.run)(&op) {
        Ok((ok, text)) => {
            let now = agy_state(&std::fs::read_to_string(&file).unwrap_or_default());
            let want = if action == Action::Remove { "off" } else { "ours" };
            let msg = crate::mcp_manager::scrub_msg(text.trim().lines().last().unwrap_or(""), &secrets);
            if ok && now == want {
                RegResult { id: t.id.clone(), status: "ok", msg }
            } else {
                RegResult { id: t.id.clone(), status: "failed", msg: if msg.is_empty() { format!("{} not updated", file.display()) } else { msg } }
            }
        }
        Err(e) => RegResult { id: t.id.clone(), status: "failed", msg: e },
    }
}

// ---------- what a session is consulting ----------

/// Display names of the models that pending Second Opinion calls ask, in order and without repeats: the model's
/// `label` in the user's config, else the template's `label` for the same alias and id, else the alias. A call with
/// no models asks the configured default (`ask_default` / `panel_default`), or, with `follow_up`, the models of that
/// thread (`<data>/threads/<id>.json`). `base` = Orchestra's data folder.
pub(crate) fn consult_labels(base: Option<&Path>, calls: &[crate::agents::Consult]) -> Vec<String> {
    let template: Value = serde_json::from_str(TEMPLATE).unwrap_or(Value::Null);
    let cfg: Value = base
        .and_then(|b| std::fs::read_to_string(config_file(&paths(b))).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .filter(|v: &Value| v["models"].is_object())
        .unwrap_or_else(|| template.clone());
    let calls: Vec<crate::agents::Consult> = calls
        .iter()
        .map(|c| match (&c.follow_up, base) {
            (Some(id), Some(b)) if c.models.is_empty() => {
                // A thread that is gone (or an id that is not one): say so instead of guessing the defaults.
                let mut models = thread_members(&paths(b).data, id);
                if models.is_empty() {
                    models.push(if valid_thread_id(id) { format!("thread {id}") } else { "follow-up".to_string() });
                }
                crate::agents::Consult { models, ..c.clone() }
            }
            _ => c.clone(),
        })
        .collect();
    consult_labels_with(&cfg, &template, &calls)
}

/// Is this a thread id the addon could have made? (`[a-z0-9][a-z0-9-]{2,40}`: never a path.)
pub(crate) fn valid_thread_id(id: &str) -> bool {
    (3..=41).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !id.starts_with('-')
}

/// Models of a Second Opinion thread, in the order the addon wrote them (empty if the id is not valid or the
/// thread is gone).
pub(crate) fn thread_members(data: &Path, id: &str) -> Vec<String> {
    if !valid_thread_id(id) {
        return vec![];
    }
    let text = std::fs::read_to_string(data.join("threads").join(format!("{id}.json"))).unwrap_or_default();
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    v["members"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default()
}

pub(crate) fn consult_labels_with(cfg: &Value, template: &Value, calls: &[crate::agents::Consult]) -> Vec<String> {
    let label = |alias: &str| -> String {
        let text = |v: &Value| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        let mine = &cfg["models"][alias];
        let theirs = &template["models"][alias];
        text(&mine["label"])
            .or_else(|| if mine.is_null() || mine["id"] == theirs["id"] { text(&theirs["label"]) } else { None })
            .unwrap_or_else(|| alias.to_string())
    };
    let mut out: Vec<String> = Vec::new();
    for c in calls {
        let aliases: Vec<String> = if !c.models.is_empty() {
            c.models.clone()
        } else if c.panel {
            cfg["panel_default"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
        } else {
            cfg["ask_default"].as_str().map(|s| vec![s.to_string()]).unwrap_or_default()
        };
        for a in aliases {
            let l = label(&a);
            if !out.contains(&l) {
                out.push(l);
            }
        }
    }
    out
}

// ---------- agy quota and models ----------

static LAST_USAGE: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

/// Is it time to ask `agy usage` for this account? (at most once a minute unless by hand).
pub(crate) fn usage_due(id: &str, force: bool, now: Instant) -> bool {
    let mut g = LAST_USAGE.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    if !force && m.get(id).is_some_and(|t| now.duration_since(*t) < USAGE_EVERY) {
        return false;
    }
    m.insert(id.to_string(), now);
    true
}

/// From the `agy usage --json` JSON to { signedIn, buckets: { "<id>": { f, reset } } } (the same the server caches).
pub(crate) fn parse_usage(text: &str) -> Value {
    let start = text.find('{').unwrap_or(0);
    let mut de = serde_json::Deserializer::from_str(&text[start..]).into_iter::<Value>();
    let v = de.next().and_then(Result::ok).unwrap_or(Value::Null);
    let mut buckets = serde_json::Map::new();
    for g in v["command"]["data"]["groups"].as_array().into_iter().flatten() {
        for b in g["buckets"].as_array().into_iter().flatten() {
            if let Some(id) = b["id"].as_str() {
                buckets.insert(id.into(), serde_json::json!({ "f": b["remaining_fraction"], "reset": b["reset_time"] }));
            }
        }
    }
    let signed = !buckets.is_empty();
    let err = if signed { Value::Null } else { v["error"].clone() };
    serde_json::json!({ "signedIn": signed, "buckets": buckets, "error": err })
}

fn run_agy(exe: &Path, args: &[&str], env: &[(String, String)]) -> Option<(bool, String)> {
    let mut path = vec![exe.parent()?.to_path_buf()];
    path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
    let mut e = env.to_vec();
    e.push(("PATH".into(), std::env::join_paths(path).ok()?.to_string_lossy().into_owned()));
    e.push(("NO_COLOR".into(), "1".into()));
    crate::providers::run_capture("agy", args, &e, AGY_TIMEOUT)
}

/// Asks for the quota and stores it in the server cache (`quota.json`, key `agy:<id>`), so that it rotates without waiting.
fn usage_now(p: &Paths, exe: &Path, id: &str, dir: Option<&str>, home: &Path) -> Value {
    let r = run_agy(exe, &["usage", "--json"], &agy_env(dir, home));
    let v = match r {
        Some((_, text)) => parse_usage(&text),
        None => serde_json::json!({ "signedIn": false, "buckets": {}, "error": "agy usage: timed out" }),
    };
    if v["signedIn"].as_bool() == Some(true) {
        let f = p.data.join("quota.json");
        let mut cache: Value = std::fs::read_to_string(&f).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| serde_json::json!({}));
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        cache[format!("agy:{id}")] = serde_json::json!({ "t": t, "buckets": v["buckets"] });
        let _ = write_atomic(&f, cache.to_string().as_bytes());
    }
    v
}

/// `agy models`: lines "<id>\t<name>".
pub(crate) fn parse_models(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let (id, name) = l.split_once('\t')?;
            let id = id.trim();
            (!id.is_empty() && !id.contains(' ')).then(|| (id.to_string(), name.trim().to_string()))
        })
        .collect()
}

// ---------- Tauri commands ----------

/// User folder where the addon looks for and registers accounts. `ORCHESTRA_SO_HOME` is only for the isolated e2e:
/// changing USERPROFILE for the whole process leaves WebView2 without a debugging port (CDP).
fn home() -> Result<PathBuf, String> {
    std::env::var_os("ORCHESTRA_SO_HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE"))
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .ok_or_else(|| "No user folder".into())
}

fn local_app_data() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
}

fn read_config(p: &Paths) -> Value {
    let mut v = std::fs::read_to_string(config_file(p)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| serde_json::from_str(TEMPLATE).unwrap_or(Value::Null));
    migrate_config(&mut v);
    v
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub node: Option<String>,
    pub agy: Option<String>,
    pub codex: Option<String>,
    pub data_dir: String,
    pub has_key: bool,
    pub agents: Vec<AgentTarget>,
    pub google: Vec<LlmAccount>,
    pub codex_accounts: Vec<LlmAccount>,
    pub claude: Option<String>,
    pub claude_accounts: Vec<LlmAccount>,
}

fn status_in(base: &Path, home: &Path) -> Result<Status, String> {
    let p = paths(base);
    ensure_files(&p)?;
    let cfg = read_config(&p);
    let path = std::env::var_os("PATH");
    let env = Env::real(home);
    let codex = find_codex(path.as_deref(), local_app_data().as_deref());
    let opencode = crate::providers::on_path(path.as_deref(), &["opencode.exe", "opencode.cmd", "opencode.bat"]) || env.opencode_dir.is_dir();
    let agents = agent_targets(&env, &cfg, codex.is_some(), opencode);
    let mut google = agy_accounts(home);
    google.extend(manual_accounts(&cfg, "agy", &google.clone()));
    dedupe_ids(&mut google);
    let mut cx = codex_accounts(home);
    if cx.first().is_none_or(|a| a.dir.is_some()) {
        cx.insert(0, LlmAccount { id: "default".into(), label: "Default".into(), dir: None, detected: false });
    }
    cx.extend(manual_accounts(&cfg, "codex", &cx.clone()));
    dedupe_ids(&mut cx);
    let mut cl = claude_accounts(home);
    cl.extend(manual_accounts(&cfg, "claude", &cl.clone()));
    dedupe_ids(&mut cl);
    Ok(Status {
        node: find_node(path.as_deref()).map(|p| p.to_string_lossy().into_owned()),
        agy: find_agy(path.as_deref(), local_app_data().as_deref(), home).map(|p| p.to_string_lossy().into_owned()),
        codex: codex.map(|p| p.to_string_lossy().into_owned()),
        data_dir: p.data.to_string_lossy().into_owned(),
        has_key: crate::vault::exists(KEY_OPENROUTER),
        agents,
        google,
        codex_accounts: cx,
        claude: find_claude(path.as_deref(), home).map(|p| p.to_string_lossy().into_owned()),
        claude_accounts: cl,
    })
}

#[tauri::command]
pub async fn so_status(app: tauri::AppHandle) -> Result<Status, String> {
    let base = crate::store::base_dir(&app)?;
    let home = home()?;
    tauri::async_runtime::spawn_blocking(move || status_in(&base, &home)).await.map_err(|e| e.to_string())?
}

/// Registers (on) or removes (off) `second-opinion` in those agent accounts.
#[tauri::command]
pub async fn so_register(app: tauri::AppHandle, ids: Vec<String>, on: bool) -> Result<Vec<RegResult>, String> {
    let base = crate::store::base_dir(&app)?;
    let home = home()?;
    tauri::async_runtime::spawn_blocking(move || {
        let p = paths(&base);
        ensure_files(&p)?;
        let cfg = read_config(&p);
        let env = Env::real(&home);
        let path = std::env::var_os("PATH");
        let codex = find_codex(path.as_deref(), local_app_data().as_deref()).is_some();
        let opencode = crate::providers::on_path(path.as_deref(), &["opencode.exe", "opencode.cmd", "opencode.bat"]) || env.opencode_dir.is_dir();
        let targets = agent_targets(&env, &cfg, codex, opencode);
        let ctx = Ctx {
            env: &env,
            paths: &p,
            node: find_node(path.as_deref()).is_some(),
            key: crate::vault::get(KEY_OPENROUTER),
            agy_exe: find_agy(path.as_deref(), local_app_data().as_deref(), &home),
            backups: base.join("mcp-backups"),
            run: &write::run_cli,
        };
        Ok(register(&ctx, &targets, &ids, on))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn so_config_get(app: tauri::AppHandle) -> Result<String, String> {
    let p = paths(&crate::store::base_dir(&app)?);
    ensure_files(&p)?;
    std::fs::read_to_string(config_file(&p)).map_err(|e| e.to_string())
}

/// Saves the config the card edits (the UI validates it; here only that it is JSON with `models` and `providers`).
#[tauri::command]
pub fn so_config_set(app: tauri::AppHandle, text: String) -> Result<(), String> {
    let p = paths(&crate::store::base_dir(&app)?);
    let mut v: Value = serde_json::from_str(&text).map_err(|e| format!("invalid JSON: {e}"))?;
    migrate_config(&mut v);
    if !v["models"].is_object() || !v["providers"].is_object() {
        return Err("the config needs \"models\" and \"providers\"".into());
    }
    if let Some((ty, id)) = duplicate_account(&v) {
        return Err(format!("two {ty} accounts share the id \"{id}\": each account needs its own"));
    }
    std::fs::create_dir_all(&p.data).map_err(|e| e.to_string())?;
    write_atomic(&config_file(&p), serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?.as_bytes())
}

/// Quota of an agy account. `None` if it was asked less than a minute ago (and not by hand).
#[tauri::command]
pub async fn so_agy_usage(app: tauri::AppHandle, id: String, dir: Option<String>, force: bool) -> Result<Option<Value>, String> {
    let base = crate::store::base_dir(&app)?;
    let home = home()?;
    if !usage_due(&id, force, Instant::now()) {
        return Ok(None);
    }
    tauri::async_runtime::spawn_blocking(move || {
        let exe = find_agy(std::env::var_os("PATH").as_deref(), local_app_data().as_deref(), &home).ok_or("agy is not installed")?;
        Ok(Some(usage_now(&paths(&base), &exe, &id, dir.as_deref(), &home)))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn so_agy_models(dir: Option<String>) -> Result<Vec<(String, String)>, String> {
    let home = home()?;
    tauri::async_runtime::spawn_blocking(move || {
        let exe = find_agy(std::env::var_os("PATH").as_deref(), local_app_data().as_deref(), &home).ok_or("agy is not installed")?;
        match run_agy(&exe, &["models"], &agy_env(dir.as_deref(), &home)) {
            Some((true, text)) => Ok(parse_models(&text)),
            Some((false, text)) => Err(crate::mcp_manager::scrub_msg(text.trim().lines().last().unwrap_or("agy models failed"), &[])),
            None => Err("agy models: timed out".into()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------- health check of the advisors ----------

/// Runs the server with `--doctor` (cheap checks, cached by the server for 10 minutes; `force` checks again) or with
/// `--doctor-live <model>` (one real call, uses quota) and returns its JSON report. Without Node the server cannot run
/// at all, and that is the report.
pub(crate) fn doctor_in(p: &Paths, node: Option<&Path>, key: Option<&str>, force: bool, live: Option<&str>, user_home: Option<(String, String)>) -> Value {
    let Some(node) = node else {
        return serde_json::json!({ "node": null, "error": "node-missing" });
    };
    let script = p.script.to_string_lossy().into_owned();
    let mut args = vec![script.as_str()];
    match live {
        Some(m) => args.extend(["--doctor-live", m]),
        None if force => args.extend(["--doctor", "--force"]),
        None => args.push("--doctor"),
    }
    let mut env = vec![(MARKER.to_string(), p.data.to_string_lossy().into_owned())];
    if let Some(k) = key.filter(|k| !k.is_empty()) {
        env.push(("OPENROUTER_API_KEY".into(), k.into()));
    }
    env.extend(user_home);
    let timeout = Duration::from_secs(if live.is_some() { 900 } else { 120 });
    match crate::providers::run_capture_exe(node, &args, &env, &[], timeout) {
        None => serde_json::json!({ "error": "the health check timed out" }),
        Some((_, text)) => parse_doctor(&text),
    }
}

/// The report is the first line of stdout (stderr follows it); anything else is an error with the last line of output.
pub(crate) fn parse_doctor(text: &str) -> Value {
    let first = text.lines().next().unwrap_or("");
    match serde_json::from_str::<Value>(first) {
        Ok(v) if v.is_object() => v,
        _ => {
            let last = text.trim().lines().last().unwrap_or("no output");
            serde_json::json!({ "error": format!("the health check failed: {}", crate::mcp_manager::scrub_msg(last, &[])) })
        }
    }
}

#[tauri::command]
pub async fn so_doctor(app: tauri::AppHandle, force: bool, live: Option<String>) -> Result<Value, String> {
    let base = crate::store::base_dir(&app)?;
    let home = home()?;
    tauri::async_runtime::spawn_blocking(move || {
        let p = paths(&base);
        ensure_files(&p)?;
        let node = find_node(std::env::var_os("PATH").as_deref());
        Ok(doctor_in(&p, node.as_deref(), crate::vault::get(KEY_OPENROUTER).as_deref(), force, live.as_deref(), user_home_env(&home, proc_home().as_deref())))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Is this folder valid as an account? kind = "agy" | "codex". Returns the id it would have.
#[tauri::command]
pub fn so_check_dir(kind: String, dir: String) -> Result<String, String> {
    let d = Path::new(&dir);
    if !d.is_absolute() || !d.is_dir() {
        return Err("not an existing absolute folder".into());
    }
    let ok = match kind.as_str() {
        "codex" => codex_dir_valid(d),
        "claude" => d.join(".claude.json").is_file() || d.join(".credentials.json").is_file(),
        _ => agy_dir_valid(d),
    };
    if !ok {
        return Err(if kind == "claude" {
            "no .claude.json or .credentials.json inside (log in with Claude Code using CLAUDE_CONFIG_DIR=<folder>)".into()
        } else if kind == "codex" { "no auth.json or config.toml inside (log in with Codex using CODEX_HOME=<folder>)".into() } else { "no .gemini\\antigravity-cli inside (log in with agy using USERPROFILE=<folder>)".into() });
    }
    Ok(account_id(d))
}

#[tauri::command]
pub fn so_reveal(app: tauri::AppHandle) -> Result<(), String> {
    let p = paths(&crate::store::base_dir(&app)?);
    ensure_files(&p)?;
    #[cfg(windows)]
    let r = std::process::Command::new("explorer.exe").arg(&p.data).spawn();
    #[cfg(not(windows))]
    let r = std::process::Command::new("xdg-open").arg(&p.data).spawn();
    r.map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "second_opinion_tests.rs"]
mod tests;
