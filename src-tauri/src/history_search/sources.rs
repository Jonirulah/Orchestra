//! Where the transcripts are: accounts of each provider and their files. Only READS (listing folders, and for
//! Antigravity one read-only SQLite query to learn the conversation's workspace).
//!
//! - Claude Code: every `~/.claude` / `~/.claude-*` folder. Accounts usually share `projects` through a junction, so
//!   roots are deduplicated by canonical path. A transcript does not say which account wrote it: the account is taken
//!   from the per-account folders that ARE separate (`session-env/<id>`, `file-history/<id>`, `history.jsonl`), and
//!   otherwise it is the owner of the root (the default account first).
//! - Codex: `~/.codex`, `~/.codex-*` and `CODEX_HOME` → `sessions/**/rollout-*.jsonl` and `archived_sessions/*.jsonl`.
//! - Antigravity: `~/.gemini` and `~/.antigravity-*/.gemini` → `antigravity-cli/brain/<id>/.system_generated/logs/
//!   transcript_full.jsonl` (or `transcript.jsonl`).

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use super::parse::Fmt;

#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    pub fmt: Fmt,
    /// Account folder as Orchestra knows it (`~/.claude-x`, `~/.codex-x`, `~/.antigravity-x` or `~/.gemini`).
    pub dir: PathBuf,
    pub is_default: bool,
}

impl Account {
    /// Stable key stored in the index (normalized folder). Never shown: the label is resolved when answering.
    pub fn key(&self) -> String {
        norm_dir(&self.dir)
    }
}

/// Folder normalized for comparisons: forward slashes, no trailing slash, lowercase on Windows.
pub fn norm_dir(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.trim_end_matches('/').to_string();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub path: PathBuf,
    pub fmt: Fmt,
    /// Session key: `claude:<id>`, `claude:<id>/agent-<x>`, `codex:<id>`, `antigravity:<id>`.
    pub key: String,
    /// Raw session id (Claude: of the main session, also for subagents).
    pub session_id: String,
    pub account: String,
    pub sub: bool,
    /// Key of the parent session (subagents).
    pub parent: Option<String>,
}

fn sorted_dirs(home: &Path, prefix: &str) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(home) else { return vec![] };
    let mut v: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(prefix)))
        .collect();
    v.sort();
    v
}

/// The variable whose folder `accounts` receives apart (`transcripts.envHome` of Codex's descriptor).
pub const ENV_HOME_PASSED: &str = "CODEX_HOME";

/// Accounts of the agents whose conversations are read, found under `home` (+ `codex_home` = `CODEX_HOME` if set).
/// Which agents, their usual folder, the prefix of their own folders and what must exist inside come from the agent
/// descriptors (crate::agent_kinds): the kinds that name a transcript parser, in the order of the file.
pub fn accounts(home: &Path, codex_home: Option<&Path>) -> Vec<Account> {
    let mut out = Vec::new();
    for kind in crate::agent_kinds::all() {
        let Some(tr) = kind.transcripts.as_ref() else { continue };
        let Some(fmt) = tr.parser.as_deref().and_then(Fmt::of_parser) else { continue };
        let usual = kind.default_dir(home);
        if usual.is_dir() && kind.account.default_dir_marker.as_ref().is_none_or(|m| home.join(m).is_dir()) {
            out.push(Account { fmt, dir: usual, is_default: true });
        }
        for d in sorted_dirs(home, &kind.account.dir_prefix) {
            if kind.account.own_dir_marker.as_ref().is_none_or(|m| d.join(m).is_dir()) {
                out.push(Account { fmt, dir: d, is_default: false });
            }
        }
        let extra = if tr.env_home.as_deref() == Some(ENV_HOME_PASSED) { codex_home } else { None };
        if let Some(ch) = extra.filter(|p| p.is_dir()) {
            if !out.iter().any(|a| a.fmt == fmt && norm_dir(&a.dir) == norm_dir(ch)) {
                out.push(Account { fmt, dir: ch.to_path_buf(), is_default: false });
            }
        }
    }
    out
}

/// First folder name of each of those agents' usual folder (`.claude`, `.codex`, `.gemini`): public names, never an account's.
pub fn usual_folder_names() -> Vec<String> {
    crate::agent_kinds::all()
        .iter()
        .filter(|k| k.transcripts.as_ref().is_some_and(|t| t.parser.is_some()))
        .filter_map(|k| k.account.default_dir.split('/').next().map(str::to_ascii_lowercase))
        .collect()
}

/// Folder with agy's data for an account (`~/.gemini/antigravity-cli` or `<acc>/.gemini/antigravity-cli`).
pub fn agy_root(a: &Account) -> PathBuf {
    if a.is_default {
        a.dir.join("antigravity-cli")
    } else {
        a.dir.join(".gemini").join("antigravity-cli")
    }
}

fn files_with_ext(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut v: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some(ext) && p.is_file())
        .collect();
    v.sort();
    v
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut v: Vec<PathBuf> = rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect();
    v.sort();
    v
}

fn stem(p: &Path) -> String {
    p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string()
}

/// Session id → account key, from the per-account folders that are not shared (session-env, file-history,
/// history.jsonl). The first account that mentions a session wins.
pub fn claude_session_accounts(accounts: &[Account]) -> HashMap<String, String> {
    #[derive(serde::Deserialize)]
    struct H {
        #[serde(rename = "sessionId")]
        session_id: Option<String>,
    }
    let mut map = HashMap::new();
    for a in accounts.iter().filter(|a| a.fmt == Fmt::Claude) {
        let key = a.key();
        for sub in ["session-env", "file-history"] {
            let dir = a.dir.join(sub);
            // A junction to another account's folder says nothing about this account.
            if std::fs::canonicalize(&dir).is_ok_and(|c| c.parent().map(norm_dir) != std::fs::canonicalize(&a.dir).ok().map(|d| norm_dir(&d))) {
                continue;
            }
            for d in subdirs(&dir) {
                map.entry(stem(&d)).or_insert_with(|| key.clone());
            }
        }
        if let Ok(f) = std::fs::File::open(a.dir.join("history.jsonl")) {
            for line in BufReader::new(f).lines().map_while(Result::ok) {
                if let Ok(H { session_id: Some(id) }) = serde_json::from_str::<H>(&line) {
                    map.entry(id).or_insert_with(|| key.clone());
                }
            }
        }
    }
    map
}

/// oauth `accountUuid` → account key (Claude), read from each account's `.claude.json` (`~/.claude.json` for the
/// default one). Only that field is kept; the rest of the file (e-mail, tokens…) is ignored.
pub fn claude_account_uuids(accounts: &[Account], home: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for a in accounts.iter().filter(|a| a.fmt == Fmt::Claude) {
        let file = if a.is_default { home.join(".claude.json") } else { a.dir.join(".claude.json") };
        let Ok(text) = std::fs::read_to_string(file) else { continue };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
        if let Some(u) = v.pointer("/oauthAccount/accountUuid").and_then(|u| u.as_str()) {
            map.entry(u.to_string()).or_insert_with(|| a.key());
        }
    }
    map
}

/// All transcript files of these accounts. `claude_map` = `claude_session_accounts`.
pub fn discover(accounts: &[Account], claude_map: &HashMap<String, String>) -> Vec<Source> {
    let mut out = Vec::new();
    let mut seen_roots: HashSet<PathBuf> = HashSet::new();
    let mut seen_files: HashSet<PathBuf> = HashSet::new();
    let mut push = |out: &mut Vec<Source>, s: Source| {
        let c = std::fs::canonicalize(&s.path).unwrap_or_else(|_| s.path.clone());
        if seen_files.insert(c) {
            out.push(s);
        }
    };
    // Default account first, so a shared root belongs to it.
    let mut order: Vec<&Account> = accounts.iter().collect();
    order.sort_by_key(|a| (a.fmt.code(), !a.is_default));
    for a in order {
        match a.fmt {
            Fmt::Claude => {
                let root = a.dir.join("projects");
                let Ok(canon) = std::fs::canonicalize(&root) else { continue };
                if !seen_roots.insert(canon) {
                    continue;
                }
                for proj in subdirs(&root) {
                    for f in files_with_ext(&proj, "jsonl") {
                        let id = stem(&f);
                        let account = claude_map.get(&id).cloned().unwrap_or_else(|| a.key());
                        push(&mut out, Source { key: format!("claude:{id}"), session_id: id.clone(), path: f, fmt: Fmt::Claude, account, sub: false, parent: None });
                    }
                    for sess in subdirs(&proj) {
                        let id = stem(&sess);
                        let account = claude_map.get(&id).cloned().unwrap_or_else(|| a.key());
                        for f in files_with_ext(&sess.join("subagents"), "jsonl") {
                            let agent = stem(&f);
                            push(
                                &mut out,
                                Source {
                                    key: format!("claude:{id}/{agent}"),
                                    session_id: id.clone(),
                                    path: f,
                                    fmt: Fmt::Claude,
                                    account: account.clone(),
                                    sub: true,
                                    parent: Some(format!("claude:{id}")),
                                },
                            );
                        }
                    }
                }
            }
            Fmt::Codex => {
                let mut files = Vec::new();
                // sessions/YYYY/MM/DD/rollout-*.jsonl (depth 3), archived_sessions/*.jsonl
                for y in subdirs(&a.dir.join("sessions")) {
                    for m in subdirs(&y) {
                        for d in subdirs(&m) {
                            files.extend(files_with_ext(&d, "jsonl"));
                        }
                    }
                }
                files.extend(files_with_ext(&a.dir.join("archived_sessions"), "jsonl"));
                for f in files {
                    let s = stem(&f);
                    // rollout-2025-01-01T10-00-00-<uuid>: the id is the last 36 characters.
                    let id = if s.len() >= 36 && s.is_char_boundary(s.len() - 36) { s[s.len() - 36..].to_string() } else { s };
                    push(&mut out, Source { key: format!("codex:{id}"), session_id: id, path: f, fmt: Fmt::Codex, account: a.key(), sub: false, parent: None });
                }
            }
            Fmt::Agy => {
                for conv in subdirs(&agy_root(a).join("brain")) {
                    let logs = conv.join(".system_generated").join("logs");
                    let f = [logs.join("transcript_full.jsonl"), logs.join("transcript.jsonl")].into_iter().find(|p| p.is_file());
                    let Some(f) = f else { continue };
                    let id = stem(&conv);
                    push(&mut out, Source { key: format!("antigravity:{id}"), session_id: id, path: f, fmt: Fmt::Agy, account: a.key(), sub: false, parent: None });
                }
            }
        }
    }
    out
}

/// Workspace of an Antigravity conversation: the first `file:///` URI in `conversations/<id>.db`
/// (`trajectory_metadata_blob`, a protobuf), preferring one outside the temp folder. Opened read-only and immutable
/// (no lock, no journal: nothing is ever written).
pub fn agy_workspace(transcript: &Path) -> Option<String> {
    // …/antigravity-cli/brain/<id>/.system_generated/logs/transcript*.jsonl
    let conv = transcript.parent()?.parent()?.parent()?;
    let id = conv.file_name()?.to_str()?;
    let db = conv.parent()?.parent()?.join("conversations").join(format!("{id}.db"));
    if !db.is_file() {
        return None;
    }
    let uri = format!("file:{}?mode=ro&immutable=1", db.to_string_lossy().replace('\\', "/").replace('?', "%3f").replace('#', "%23"));
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let c = rusqlite::Connection::open_with_flags(uri, flags).ok()?;
    let blob: Vec<u8> = c.query_row("SELECT data FROM trajectory_metadata_blob LIMIT 1", [], |r| r.get(0)).ok()?;
    workspace_from_blob(&blob)
}

/// First `file:///…` path in a blob (percent-decoded), preferring paths outside `AppData/Local/Temp`.
pub fn workspace_from_blob(blob: &[u8]) -> Option<String> {
    let needle = b"file:///";
    let mut found: Vec<String> = Vec::new();
    let mut i = 0;
    while i + needle.len() <= blob.len() {
        if &blob[i..i + needle.len()] == needle {
            let start = i + needle.len();
            let end = blob[start..].iter().position(|&b| b < 0x20 || b == b'"' || b >= 0x7f).map(|p| start + p).unwrap_or(blob.len());
            if let Ok(s) = std::str::from_utf8(&blob[start..end]) {
                let s = percent_decode(s);
                if !s.is_empty() && !found.contains(&s) {
                    found.push(s);
                }
            }
            i = end;
        } else {
            i += 1;
        }
    }
    let is_temp = |s: &str| s.to_ascii_lowercase().contains("/appdata/local/temp/") || s.starts_with("tmp/");
    found.iter().find(|s| !is_temp(s)).or(found.first()).cloned()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Labels of the accounts: «Claude · <name>» with the name the user gave the account in Orchestra (state.json);
/// otherwise «Claude · default» / «Claude · 2»… Never the folder name.
/// A name that only repeats the account folder (`.claude-work` → "work", what Orchestra puts on detected accounts) is not a
/// label: showing it would show the folder name. Such accounts get the numbered fallback.
fn folder_like(name: &str, dir: &str) -> bool {
    let n = name.to_lowercase();
    let n = n.trim_start_matches('.');
    Path::new(dir).components().any(|c| {
        let c = c.as_os_str().to_string_lossy().to_lowercase();
        let c = c.trim_start_matches('.');
        // kinds: the folder prefix of every agent kind (`.claude-`, `.codex-`...) without its dot, plus `gemini-`.
        let mut prefixes = crate::agent_kinds::all().iter().map(|k| k.account.dir_prefix.trim_start_matches('.')).chain(["gemini-"]);
        let bare = prefixes.find_map(|p| c.strip_prefix(p)).unwrap_or(c);
        !bare.is_empty() && (n == c || n == bare)
    })
}

pub fn labels(accounts: &[Account], state_json: Option<&str>) -> HashMap<String, String> {
    let mut named: HashMap<String, String> = HashMap::new();
    if let Some(v) = state_json.and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok()) {
        for a in v.get("accounts").and_then(|a| a.as_array()).into_iter().flatten() {
            let (Some(dir), Some(name)) = (a.get("dir").and_then(|d| d.as_str()), a.get("name").and_then(|n| n.as_str())) else { continue };
            let name: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
            if !name.trim().is_empty() && !folder_like(name.trim(), dir) {
                named.insert(norm_dir(Path::new(dir)), name.trim().to_string());
            }
        }
    }
    let mut out = HashMap::new();
    let mut counters: HashMap<i64, usize> = HashMap::new();
    for a in accounts {
        let product = match a.fmt {
            Fmt::Claude => "Claude",
            Fmt::Codex => "Codex",
            Fmt::Agy => "Antigravity",
        };
        let n = counters.entry(a.fmt.code()).or_insert(0);
        *n += 1;
        let name = named.get(&a.key()).cloned().unwrap_or_else(|| if a.is_default { "default".into() } else { format!("{}", *n) });
        out.insert(a.key(), format!("{product} · {name}"));
    }
    out
}
