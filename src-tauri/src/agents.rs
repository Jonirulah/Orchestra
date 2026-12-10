//! Watching the agents (Claude Code, Codex, opencode) that run inside the panes.
//!
//! Pane -> agent link: the PTY has a pid; the process tree is walked until a `claude` is
//! found whose pid has `<config>/sessions/<pid>.json`. That gives the
//! state (busy/idle/waiting), the session and its transcript. Read ONLY; nothing is ever written to ~/.claude*.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;
use sysinfo::{ProcessesToUpdate, System};
use tauri::State;

use crate::pty::PtyManager;
use crate::tokens::{self, Tokens};

const TAIL_BYTES: u64 = 1_500_000;
const SUB_ACTIVE_SECS: u64 = 25;
/// A finished subagent stays in the list for this long (so you can see it ended) and then disappears.
const HIDE_DONE_SECS: u64 = 90;
/// A subagent that its `.meta.json` reports alive but whose file has not been touched for this long is considered dead
/// (the session was killed or cut off): without this it would stay "active" forever.
const SUB_STALE_SECS: u64 = 3600;
/// Max length of the last prompt sent to the UI (the UI trims it again for the card).
const PROMPT_CHARS: usize = 300;

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Todo {
    pub content: String,
    pub status: String,
    pub active_form: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sub {
    pub id: String,
    pub kind: String,
    pub description: String,
    /// "running" | "done"
    pub state: String,
    pub background: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AgentInfo {
    pub pane_id: String,
    /// "claude" | "codex" | "opencode" | "antigravity"
    pub agent: String,
    pub pid: u32,
    pub session_id: Option<String>,
    pub name: Option<String>,
    pub title: Option<String>,
    pub cwd: Option<String>,
    /// "busy" | "idle" | "waiting" | "running"
    pub status: String,
    /// Claude itself wrote `status` in its session file (otherwise `status` is the "idle" default): the automatic hibernation
    /// only trusts a status Claude reported.
    pub status_known: bool,
    pub config_dir: Option<String>,
    pub current: Option<String>,
    pub ctx_tokens: u64,
    pub last_request_at: Option<u64>,
    pub cache_ttl: u64,
    /// Model of the last response (e.g. "claude-opus-5-5"), if known.
    pub model: Option<String>,
    /// The user's last prompt (first part, already trimmed).
    pub last_prompt: Option<String>,
    /// Epoch (s) when the session started (`startedAt` from sessions/<pid>.json).
    pub started_at: Option<u64>,
    /// Tool waiting for permission when the state is "waiting".
    pub waiting_for: Option<String>,
    /// Display names of the models a pending Second Opinion call is asking right now (only while "busy").
    pub consulting: Vec<String>,
    /// Super Intelligence mode line of this pane (`None` = the pane is not in the mode).
    pub si: Option<crate::si_mode::SiInfo>,
    /// Spend of the session (main thread) and of its subagents.
    pub tokens: Tokens,
    pub sub_tokens: Tokens,
    pub todos: Vec<Todo>,
    pub subagents: Vec<Sub>,
}

// ---------- process tree ----------

fn descendants(sys: &System, root: u32) -> Vec<(u32, String)> {
    let mut kids: HashMap<u32, Vec<u32>> = HashMap::new();
    for (pid, p) in sys.processes() {
        if let Some(pp) = p.parent() {
            kids.entry(pp.as_u32()).or_default().push(pid.as_u32());
        }
    }
    let mut out = Vec::new();
    let mut q = VecDeque::from([root]);
    let mut seen = HashSet::new();
    while let Some(pid) = q.pop_front() {
        if !seen.insert(pid) {
            continue;
        }
        let name = sys
            .process(sysinfo::Pid::from_u32(pid))
            .map(|p| p.name().to_string_lossy().to_lowercase())
            .unwrap_or_default();
        out.push((pid, name));
        if let Some(k) = kids.get(&pid) {
            q.extend(k.iter().copied());
        }
    }
    out
}

// ---------- transcript ----------

#[derive(Debug, Clone, Default)]
struct Call {
    id: String,
    kind: String,
    description: String,
    background: bool,
    agent_id: Option<String>,
    finished: bool,
    /// Epoch (s) when Claude Code reported the end (`<task-notification>`): exact end, no guessing from file dates.
    done_at: Option<u64>,
    /// The end notice arrived: it is final (it does not go back to "running" because of a late write to the subagent's file).
    notified: bool,
}

/// `<task-notification>` that Claude Code appends to the transcript when a background subagent finishes:
/// returns (id of the `Agent` call, status). Only looks at the start of the text: the summary can be long.
fn parse_notification(txt: &str) -> Option<(String, String)> {
    let t = txt.trim_start();
    if !t.starts_with("<task-notification>") {
        return None;
    }
    let tag = |name: &str| -> Option<String> {
        let open = format!("<{name}>");
        let s = t.find(&open)? + open.len();
        let e = t[s..].find(&format!("</{name}>"))? + s;
        Some(t[s..e].trim().to_string())
    };
    Some((tag("tool-use-id")?, tag("status").unwrap_or_default()))
}

#[derive(Debug, Clone, Default)]
pub struct Parsed {
    pub title: Option<String>,
    pub current: Option<String>,
    pub ctx_tokens: u64,
    /// Epoch (s) of the last request to the model and the TTL of its cache (3600 or 300).
    pub last_request_at: Option<u64>,
    pub cache_ttl: u64,
    pub todos: Vec<Todo>,
    /// Model of the last real response (`<synthetic>` ones are ignored).
    pub model: Option<String>,
    /// Last prompt typed by the user (no tool results, notices or local commands).
    pub last_prompt: Option<String>,
    /// Second Opinion calls still without a result (several if Claude fired them in parallel).
    pub consults: Vec<Consult>,
    /// The current turn as the Super Intelligence mode sees it (edits, launches, consults).
    pub si: crate::si_mode::Turn,
    calls: Vec<Call>,
}

/// A call to the Second Opinion addon: the models it names (empty = the addon's default) and whether it asks a panel.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Consult {
    pub panel: bool,
    pub models: Vec<String>,
    /// `follow_up`: the thread it continues (its models are read from the thread when none are named).
    pub follow_up: Option<String>,
}

/// Is this tool call a Second Opinion consult (`mcp__<…second-opinion>__ask` / `__ask_panel`)? Dry runs send nothing,
/// so they are not consults.
fn consult_call(name: &str, input: &Value) -> Option<Consult> {
    let (server, tool) = name.strip_prefix("mcp__")?.rsplit_once("__")?;
    if !(server.ends_with(crate::second_opinion::MCP_NAME) || server.ends_with("second_opinion")) || input["dry_run"].as_bool() == Some(true) {
        return None;
    }
    let names = |v: &Value| -> Vec<String> {
        match v {
            Value::String(s) => vec![s.clone()],
            Value::Array(a) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            _ => vec![],
        }
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
    };
    let follow_up = input["follow_up"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    match tool {
        "ask" => Some(Consult { panel: false, models: names(&input["model"]), follow_up }),
        "ask_panel" => Some(Consult { panel: true, models: names(&input["models"]), follow_up }),
        _ => None,
    }
}

/// Text of a user message if it is a prompt typed by a person; `None` for metadata, subagent
/// notices, messages from other sessions, compaction summaries, local commands and tool results.
fn human_prompt(v: &Value) -> Option<String> {
    if v["isMeta"].as_bool() == Some(true) || v["isCompactSummary"].as_bool() == Some(true) {
        return None;
    }
    if let Some(kind) = v["origin"]["kind"].as_str() {
        if kind != "human" {
            return None;
        }
    }
    let content = &v["message"]["content"];
    let txt = match content {
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            if items.iter().any(|it| it["type"] == "tool_result") {
                return None;
            }
            items.iter().filter(|it| it["type"] == "text").filter_map(|it| it["text"].as_str()).collect::<Vec<_>>().join(" ")
        }
        _ => return None,
    };
    let t = txt.trim();
    if t.is_empty() || t.starts_with('<') || t.starts_with("[Request interrupted") {
        return None;
    }
    // Only the first line with text: enough to remember what it is about.
    let first = t.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or(t);
    Some(short(first, PROMPT_CHARS))
}

/// "2026-11-06T18:24:11.123Z" -> epoch seconds (UTC), no dependencies.
pub fn iso_to_epoch(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() < 19 { return None; }
    let n = |a: usize, z: usize| s.get(a..z)?.parse::<i64>().ok();
    let (y, m, d, hh, mm, ss) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?);
    // days since 1970-01-01 (Howard Hinnant's algorithm)
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    u64::try_from(days * 86400 + hh * 3600 + mm * 60 + ss).ok()
}

fn short(s: &str, n: usize) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > n {
        format!("{}…", one.chars().take(n).collect::<String>())
    } else {
        one
    }
}

fn base(p: &str) -> &str {
    p.rsplit(['\\', '/']).next().unwrap_or(p)
}

fn summarize(name: &str, input: &Value) -> String {
    let s = |k: &str| input[k].as_str().unwrap_or("");
    match name {
        "Bash" | "PowerShell" => format!("{name}: {}", short(s("command"), 70)),
        "Read" | "Write" | "Edit" | "NotebookEdit" => format!("{name}: {}", base(s("file_path"))),
        "Grep" | "Glob" => format!("{name}: {}", short(s("pattern"), 50)),
        "Agent" | "Task" => format!("subagent: {}", short(s("description"), 60)),
        "WebFetch" | "WebSearch" => format!("{name}: {}", short(&format!("{}{}", s("url"), s("query")), 60)),
        _ => match consult_call(name, input) {
            Some(Consult { models, follow_up: Some(t), .. }) if models.is_empty() => format!("Second Opinion: follow-up {t}"),
            Some(c) if c.models.is_empty() => format!("Second Opinion: {}", if c.panel { "default panel" } else { "default model" }),
            Some(c) => format!("Second Opinion: {}", c.models.join(", ")),
            None => name.to_string(),
        },
    }
}

/// Parses the lines of a transcript (it may start mid-session).
pub fn parse_transcript(text: &str) -> Parsed {
    let mut out = Parsed::default();
    let mut results: HashSet<String> = HashSet::new();
    let mut last_tool: Option<(String, String)> = None; // (id, summary)
    let mut consults: Vec<(String, Consult)> = Vec::new();
    for line in text.lines() {
        // Huge lines that add nothing are not even deserialized.
        if line.starts_with(r#"{"type":"api-request"#)
            || line.starts_with(r#"{"type":"file-history"#)
            || line.starts_with(r#"{"type":"queue-operation"#)
        {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v["isSidechain"].as_bool() == Some(true) {
            continue;
        }
        out.si.feed(&v);
        match v["type"].as_str() {
            Some("ai-title") => out.title = v["aiTitle"].as_str().map(str::to_string),
            Some("assistant") => {
                if let Some(m) = v["message"]["model"].as_str() {
                    if !m.is_empty() && !m.starts_with('<') {
                        out.model = Some(m.to_string());
                    }
                }
                let u = &v["message"]["usage"];
                if u.is_object() {
                    out.last_request_at = v["timestamp"].as_str().and_then(iso_to_epoch);
                    out.cache_ttl = if u["cache_creation"]["ephemeral_5m_input_tokens"].as_u64().unwrap_or(0) > 0 { 300 } else { 3600 };
                    out.ctx_tokens = u["input_tokens"].as_u64().unwrap_or(0)
                        + u["cache_read_input_tokens"].as_u64().unwrap_or(0)
                        + u["cache_creation_input_tokens"].as_u64().unwrap_or(0);
                }
                for it in v["message"]["content"].as_array().into_iter().flatten() {
                    if it["type"] != "tool_use" {
                        continue;
                    }
                    let name = it["name"].as_str().unwrap_or("");
                    let id = it["id"].as_str().unwrap_or("").to_string();
                    let input = &it["input"];
                    last_tool = Some((id.clone(), summarize(name, input)));
                    if let Some(c) = consult_call(name, input) {
                        consults.push((id.clone(), c));
                    }
                    match name {
                        "Agent" | "Task" => out.calls.push(Call {
                            id,
                            kind: input["subagent_type"].as_str().unwrap_or("agent").to_string(),
                            description: input["description"].as_str().unwrap_or("").to_string(),
                            background: input["run_in_background"].as_bool().unwrap_or(false),
                            ..Default::default()
                        }),
                        "TodoWrite" => {
                            out.todos = input["todos"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .map(|t| Todo {
                                    content: t["content"].as_str().unwrap_or("").to_string(),
                                    status: t["status"].as_str().unwrap_or("pending").to_string(),
                                    active_form: t["activeForm"].as_str().map(str::to_string),
                                })
                                .collect();
                        }
                        _ => {}
                    }
                }
            }
            Some("user") => {
                if let Some(p) = human_prompt(&v) {
                    out.last_prompt = Some(p);
                }
                // End notice of a background subagent (loose text, not a tool_result).
                let content = &v["message"]["content"];
                let note = content
                    .as_str()
                    .and_then(parse_notification)
                    .or_else(|| content.as_array().into_iter().flatten().filter_map(|it| it["text"].as_str()).find_map(parse_notification));
                if let Some((call_id, status)) = note {
                    if status != "running" {
                        if let Some(c) = out.calls.iter_mut().find(|c| c.id == call_id) {
                            c.finished = true;
                            c.notified = true;
                            c.done_at = v["timestamp"].as_str().and_then(iso_to_epoch);
                        }
                    }
                }
                for it in v["message"]["content"].as_array().into_iter().flatten() {
                    if it["type"] != "tool_result" {
                        continue;
                    }
                    let Some(id) = it["tool_use_id"].as_str() else { continue };
                    results.insert(id.to_string());
                    if let Some(c) = out.calls.iter_mut().find(|c| c.id == id) {
                        let r = &v["toolUseResult"];
                        if let Some(a) = r["agentId"].as_str() {
                            c.agent_id = Some(a.to_string());
                        }
                        match r["status"].as_str() {
                            Some("async_launched") => c.background = true,
                            Some("completed") | Some("failed") => c.finished = true,
                            _ => {
                                if !c.background {
                                    c.finished = true;
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out.current = last_tool.and_then(|(id, s)| if results.contains(&id) { None } else { Some(s) });
    out.consults = consults.into_iter().filter(|(id, _)| !results.contains(id)).map(|(_, c)| c).collect();
    out
}

fn read_tail(path: &Path) -> Option<String> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(TAIL_BYTES);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::with_capacity((len - start) as usize);
    f.read_to_end(&mut buf).ok()?;
    let mut s = String::from_utf8_lossy(&buf).into_owned();
    if start > 0 {
        // The first line is cut: it is dropped.
        if let Some(i) = s.find('\n') {
            s.drain(..=i);
        }
    }
    Some(s)
}

type CacheKey = (SystemTime, u64);
static CACHE: OnceLock<Mutex<HashMap<PathBuf, (CacheKey, Parsed)>>> = OnceLock::new();

fn parsed_cached(path: &Path) -> Option<Parsed> {
    let md = std::fs::metadata(path).ok()?;
    let key = (md.modified().ok()?, md.len());
    let cache = CACHE.get_or_init(Default::default);
    if let Some((k, p)) = cache.lock().get(path) {
        if *k == key {
            return Some(p.clone());
        }
    }
    let p = parse_transcript(&read_tail(path)?);
    cache.lock().insert(path.to_path_buf(), (key, p.clone()));
    Some(p)
}

pub(crate) fn find_transcript(config_dir: &Path, session_id: &str) -> Option<PathBuf> {
    let projects = config_dir.join("projects");
    let file = format!("{session_id}.jsonl");
    std::fs::read_dir(projects)
        .ok()?
        .flatten()
        .map(|e| e.path().join(&file))
        .find(|p| p.is_file())
}

fn subagents(parsed: &Parsed, transcript: &Path, session_id: &str) -> Vec<Sub> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    subagents_at(parsed, transcript, session_id, now)
}

/// What Claude Code stores next to each subagent in `subagents/agent-<id>.meta.json`.
#[derive(Debug, Clone, Default)]
struct Meta {
    agent_id: String,
    kind: String,
    description: String,
    tool_use_id: Option<String>,
    background: bool,
    finished: bool,
}

static META_CACHE: OnceLock<Mutex<HashMap<PathBuf, (CacheKey, Meta)>>> = OnceLock::new();

fn read_meta(path: &Path, agent_id: &str) -> Option<Meta> {
    let md = std::fs::metadata(path).ok()?;
    let key = (md.modified().ok()?, md.len());
    let cache = META_CACHE.get_or_init(Default::default);
    if let Some((k, m)) = cache.lock().get(path) {
        if *k == key {
            return Some(m.clone());
        }
    }
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let m = Meta {
        agent_id: agent_id.to_string(),
        kind: v["agentType"].as_str().unwrap_or("agent").to_string(),
        description: v["description"].as_str().unwrap_or("").to_string(),
        tool_use_id: v["toolUseId"].as_str().map(str::to_string),
        background: v["requestShape"].as_str() == Some("background"),
        finished: v["finished"].as_bool().unwrap_or(false),
    };
    cache.lock().insert(path.to_path_buf(), (key, m.clone()));
    Some(m)
}

/// All the `.meta.json` files of the subagents folder, in launch order (creation date).
fn read_metas(dir: &Path) -> Vec<Meta> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<(SystemTime, Meta)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let id = name.strip_prefix("agent-")?.strip_suffix(".meta.json")?.to_string();
            if !crate::subtranscript::valid_id(&id) {
                return None;
            }
            let p = e.path();
            let born = e.metadata().ok().and_then(|m| m.created().or_else(|_| m.modified()).ok()).unwrap_or(SystemTime::UNIX_EPOCH);
            read_meta(&p, &id).map(|m| (born, m))
        })
        .collect();
    v.sort_by_key(|(t, _)| *t);
    v.into_iter().map(|(_, m)| m).collect()
}

fn subagents_at(parsed: &Parsed, transcript: &Path, session_id: &str, now: u64) -> Vec<Sub> {
    let dir = transcript.parent().map(|p| p.join(session_id).join("subagents"));
    let mut out: Vec<Sub> = Vec::new();
    let file_age_of = |a: &str| -> Option<u64> {
        let d = dir.as_ref()?;
        std::fs::metadata(d.join(format!("agent-{a}.jsonl"))).and_then(|m| m.modified()).ok()?.elapsed().ok().map(|e| e.as_secs())
    };
    // 1) The `.meta.json` files: they cover the WHOLE session (the transcript is only read from the end) and say whether it finished.
    let metas = dir.as_deref().map(read_metas).unwrap_or_default();
    let mut seen: HashSet<String> = HashSet::new();
    for m in &metas {
        let call = parsed.calls.iter().find(|c| m.tool_use_id.as_deref() == Some(c.id.as_str()) || c.agent_id.as_deref() == Some(m.agent_id.as_str()));
        if let Some(c) = call {
            seen.insert(c.id.clone());
        }
        let notified = call.is_some_and(|c| c.notified);
        let file_age = file_age_of(&m.agent_id);
        let running = !m.finished && !notified && file_age.is_some_and(|a| a < SUB_STALE_SECS);
        let ended_ago = if running { None } else { call.and_then(|c| c.done_at).map(|t| now.saturating_sub(t)).or(file_age) };
        if ended_ago.is_some_and(|s| s > HIDE_DONE_SECS) {
            continue;
        }
        out.push(Sub {
            id: m.agent_id.clone(),
            kind: m.kind.clone(),
            description: m.description.clone(),
            state: if running { "running" } else { "done" }.into(),
            background: m.background || call.is_some_and(|c| c.background),
        });
    }
    // 2) Transcript calls without a `.meta.json` (not written yet, or Claude Code versions that lack it).
    for c in parsed.calls.iter().filter(|c| !seen.contains(&c.id)) {
        if c.agent_id.as_ref().is_some_and(|a| metas.iter().any(|m| &m.agent_id == a)) {
            continue;
        }
        // Age of the subagent's file (last write), if known.
        let file_age = c.agent_id.as_deref().and_then(file_age_of);
        let running = if c.notified {
            false // the end notice rules: no need to wait for the file to "cool down"
        } else if c.agent_id.is_some() && dir.is_some() && (!c.finished || c.background) {
            file_age.is_some_and(|a| a < SUB_ACTIVE_SECS)
        } else {
            !c.finished
        };
        // How long ago it finished: from the notice if there is one; otherwise from the file date.
        let ended_ago = if running { None } else { c.done_at.map(|t| now.saturating_sub(t)).or(file_age) };
        if ended_ago.is_some_and(|s| s > HIDE_DONE_SECS) {
            continue; // finished a while ago: no need to show it any more
        }
        out.push(Sub {
            id: c.agent_id.clone().unwrap_or_else(|| c.id.clone()),
            kind: c.kind.clone(),
            description: c.description.clone(),
            state: if running { "running" } else { "done" }.into(),
            background: c.background,
        });
    }
    // All the running ones + the last 5 finished.
    let done: Vec<usize> = out.iter().enumerate().filter(|(_, s)| s.state == "done").map(|(i, _)| i).collect();
    let drop_n = done.len().saturating_sub(5);
    let drop: HashSet<usize> = done.into_iter().take(drop_n).collect();
    let mut i = 0;
    out.retain(|_| {
        i += 1;
        !drop.contains(&(i - 1))
    });
    out
}

// ---------- API ----------

/// Seconds between 1601-01-01 (Windows FILETIME) and 1970-01-01.
const FILETIME_EPOCH_SECS: u64 = 11_644_473_600;
/// Slack between the process start according to the system (whole seconds) and the one Claude Code records.
const START_SLACK_SECS: u64 = 3;
/// Without `procStart` (old Claude Code versions): `startedAt` is written shortly after the process starts.
const STARTED_AT_MAX_LAG_SECS: u64 = 600;

/// Is it the sessions/<pid>.json of THIS process (started at `proc_start`, epoch in s) and not of a dead one with the same pid?
/// `procStart` = FILETIME (100 ns since 1601) of the process creation; if missing, `startedAt` (ms) cannot be earlier
/// than the process start nor much later. Without a process or without either mark, it is not trusted.
pub(crate) fn session_file_fits(v: &Value, proc_start: Option<u64>) -> bool {
    let Some(ps) = proc_start else { return false };
    let ft = v["procStart"].as_str().and_then(|s| s.parse::<u64>().ok()).or_else(|| v["procStart"].as_u64());
    if let Some(ft) = ft {
        let secs = (ft / 10_000_000).saturating_sub(FILETIME_EPOCH_SECS);
        return secs.abs_diff(ps) <= START_SLACK_SECS;
    }
    match v["startedAt"].as_u64() {
        Some(ms) => {
            let s = ms / 1000;
            s + START_SLACK_SECS >= ps && s <= ps + STARTED_AT_MAX_LAG_SECS
        }
        None => false,
    }
}

fn scan_one(sys: &System, pane_id: &str, root_pid: u32, dirs: &[PathBuf], so_base: Option<&Path>) -> Option<AgentInfo> {
    let tree = descendants(sys, root_pid);
    // Claude: some pid of the tree with sessions/<pid>.json in some account folder.
    for (pid, _) in &tree {
        for dir in dirs {
            let f = dir.join("sessions").join(format!("{pid}.json"));
            let Ok(txt) = std::fs::read_to_string(&f) else { continue };
            let Ok(v) = serde_json::from_str::<Value>(&txt) else { continue };
            // An orphan sessions/<pid>.json (Claude died without cleaning up) with a pid that Windows already gave to another
            // process of the pane would make the pane "adopt" someone else's session: it only counts if the file belongs to THIS process.
            if !session_file_fits(&v, sys.process(sysinfo::Pid::from_u32(*pid)).map(|p| p.start_time())) {
                continue;
            }
            let sid = v["sessionId"].as_str().map(str::to_string);
            let mut info = AgentInfo {
                pane_id: pane_id.into(),
                agent: "claude".into(),
                pid: *pid,
                session_id: sid.clone(),
                name: v["name"].as_str().map(str::to_string),
                cwd: v["cwd"].as_str().map(str::to_string),
                status: v["status"].as_str().unwrap_or("idle").to_string(),
                status_known: v["status"].is_string(),
                config_dir: Some(dir.to_string_lossy().into_owned()),
                started_at: v["startedAt"].as_u64().map(|ms| ms / 1000),
                ..Default::default()
            };
            if let Some(sid) = sid {
                if let Some(tp) = find_transcript(dir, &sid) {
                    crate::subtranscript::track(pane_id, &tp, &sid);
                    info.tokens = tokens::session_tokens(&tp, true);
                    if let Some(d) = tp.parent().map(|d| d.join(&sid).join("subagents")) {
                        info.sub_tokens = tokens::subagents_tokens_cached(&d);
                    }
                    if let Some(p) = parsed_cached(&tp) {
                        info.subagents = subagents(&p, &tp, &sid);
                        info.title = p.title;
                        if info.status == "waiting" {
                            info.waiting_for = p.current.clone();
                        }
                        info.current = if info.status == "busy" { p.current } else { None };
                        if info.status == "busy" && !p.consults.is_empty() {
                            info.consulting = crate::second_opinion::consult_labels(so_base, &p.consults);
                        }
                        info.si = so_base.and_then(|b| crate::si_mode::pane_info(b, pane_id, Some(&sid), &p.si));
                        info.model = p.model;
                        info.last_prompt = p.last_prompt;
                        info.ctx_tokens = p.ctx_tokens;
                        info.last_request_at = p.last_request_at;
                        info.cache_ttl = if p.cache_ttl == 0 { 3600 } else { p.cache_ttl };
                        info.todos = p.todos;
                    }
                }
            }
            return Some(info);
        }
    }
    // Claude already started but there is no session yet (e.g. it waits on "do you trust this folder?").
    // kinds: Claude's process names come from its descriptor (crate::agent_kinds).
    let claude = crate::agent_kinds::get("claude");
    if let Some((pid, _)) = tree.iter().find(|(_, n)| claude.is_some_and(|k| k.is_process(n))) {
        return Some(AgentInfo {
            pane_id: pane_id.into(),
            agent: "claude".into(),
            pid: *pid,
            status: "new".into(),
            ..Default::default()
        });
    }
    // kinds: an agent whose descriptor says its conversation is learned from its own log (`launch.sessions`) also says
    // which conversation, model and context it has (crate::agy_pane); the others are only "running".
    let mut info = detect_plain(&tree, pane_id)?;
    crate::agy_pane::fill(&mut info, &tree, sys, dirs);
    // agents-x (agy-x): the mode line of an Antigravity pane comes from what its hooks recorded (hooks_agy.rs).
    if let (true, Some(base)) = (info.agent == "antigravity", so_base) {
        info.si = crate::hooks_agy::pane_si(base, pane_id);
    }
    // codex-x: a Codex pane in the mode shows what its hooks recorded (hooks_codex.rs). `started` keeps a pane from
    // showing the state of a session that an earlier Codex process ran in it.
    if info.agent == "codex" {
        let started = sys.process(sysinfo::Pid::from_u32(info.pid)).map(|p| p.start_time());
        info.si = so_base.and_then(|b| crate::hooks_codex::pane_info(b, pane_id, started));
    }
    Some(info)
}

/// Agents with no session to watch (Codex, opencode): we only detect that they run, by process name.
/// opencode installed with npm: `opencode.cmd` launches `opencode.exe` (its own binary, no node) under the pane's shell;
/// Codex is `codex.exe` (and `codex-*.exe` helpers); Antigravity is `agy.exe` (exact name: the "agy" prefix is too short).
/// The pane's whole tree is checked.
pub(crate) fn detect_plain(tree: &[(u32, String)], pane_id: &str) -> Option<AgentInfo> {
    // kinds: which agents and which process names come from the descriptors (crate::agent_kinds), in the order of the file.
    for kind in crate::agent_kinds::plain_process_kinds() {
        if let Some((pid, _)) = tree.iter().find(|(_, n)| kind.is_process(n)) {
            return Some(AgentInfo {
                pane_id: pane_id.into(),
                agent: kind.id.clone(),
                pid: *pid,
                status: "running".into(),
                ..Default::default()
            });
        }
    }
    None
}

/// Returns the agent (if any) of each pane. The UI polls it every ~2 s.
#[tauri::command]
pub async fn agent_scan(
    app: tauri::AppHandle,
    ptys: State<'_, PtyManager>,
    ids: Vec<String>,
    dirs: Vec<String>,
) -> Result<Vec<AgentInfo>, String> {
    let panes: Vec<(String, u32)> = ids
        .into_iter()
        .filter_map(|id| ptys.get(&id).and_then(|s| s.pid).map(|p| (id, p)))
        .collect();
    let dirs: Vec<PathBuf> = dirs.into_iter().map(PathBuf::from).collect();
    let so_base = crate::store::base_dir(&app).ok();
    tauri::async_runtime::spawn_blocking(move || {
        let mut sys = System::new();
        sys.refresh_processes(ProcessesToUpdate::All, true);
        let found: Vec<AgentInfo> = panes
            .iter()
            .filter_map(|(id, pid)| scan_one(&sys, id, *pid, &dirs, so_base.as_deref()))
            .collect();
        // The subagent viewer can only read from the panes that have an agent right now.
        crate::subtranscript::retain_tracked(&found.iter().map(|a| a.pane_id.clone()).collect::<Vec<_>>());
        crate::machine::note_agents(&found);
        found
    })
    .await
    .map_err(|e| e.to_string())
}

/// Session UUID as Claude writes it (`[0-9a-f-]{36}`). It is the only thing accepted before using it as a
/// file name or as an argument of `claude --resume`.
pub(crate) fn is_session_id(id: &str) -> bool {
    id.len() == 36 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b) || b == b'-')
}

/// Does `<dir>/projects/*/<id>.jsonl` exist? Only the file's existence is checked (it is not read). `dir` must be
/// the folder of an account in the saved state (`state_json`) and `id` a session UUID; otherwise `false`.
fn session_exists(state_json: &str, dir: &str, id: &str) -> bool {
    if !is_session_id(id) || !crate::store::is_account_dir(state_json, dir) {
        return false;
    }
    find_transcript(Path::new(dir.trim()), id).is_some()
}

/// Does the transcript of this Claude session still exist? The UI asks before relaunching a pane with
/// `claude --resume <id>`: without a transcript, `--resume` would find nothing and the pane would start with an error.
#[tauri::command]
pub async fn claude_session_exists(app: tauri::AppHandle, dir: String, id: String) -> Result<bool, String> {
    let state = std::fs::read_to_string(crate::store::state_path(&app)?).unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || session_exists(&state, &dir, &id))
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn line(v: Value) -> String {
        v.to_string()
    }

    #[test]
    fn pending_second_opinion_calls() {
        let tu = |id: &str, name: &str, input: Value| line(json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}}));
        let res = |id: &str| line(json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": id, "content": "ok"}]}}));
        // One model, named.
        let p = parse_transcript(&tu("a", "mcp__second-opinion__ask", json!({"model": "neon", "question": "?"})));
        assert_eq!(p.consults, vec![Consult { panel: false, models: vec!["neon".into()], follow_up: None }]);
        assert_eq!(p.current.as_deref(), Some("Second Opinion: neon"));
        // Default model / default panel: no names.
        let p = parse_transcript(&tu("a", "mcp__second-opinion__ask", json!({"question": "?"})));
        assert_eq!(p.consults, vec![Consult { panel: false, models: vec![], follow_up: None }]);
        let p = parse_transcript(&tu("a", "mcp__plugin_x_second-opinion__ask_panel", json!({"question": "?"})));
        assert_eq!(p.consults, vec![Consult { panel: true, models: vec![], follow_up: None }]);
        // A follow-up: the thread it continues, and the label says so.
        let p = parse_transcript(&tu("a", "mcp__second-opinion__ask_panel", json!({"follow_up": "panel-4f2a9c", "question": "?", "cross": true})));
        assert_eq!(p.consults, vec![Consult { panel: true, models: vec![], follow_up: Some("panel-4f2a9c".into()) }]);
        assert_eq!(p.current.as_deref(), Some("Second Opinion: follow-up panel-4f2a9c"));
        // Two in parallel in one message, plus a Bash after them: both consults stay.
        let two = line(json!({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": "a", "name": "mcp__second-opinion__ask", "input": {"model": "neon"}},
            {"type": "tool_use", "id": "b", "name": "mcp__second-opinion__ask_panel", "input": {"models": ["argon", "claude-opus"]}},
            {"type": "tool_use", "id": "c", "name": "Bash", "input": {"command": "ls"}}]}}));
        let p = parse_transcript(&two);
        assert_eq!(p.consults.len(), 2);
        assert_eq!(p.current.as_deref(), Some("Bash: ls"));
        // Answered: nothing pending.
        let p = parse_transcript(&format!("{two}
{}
{}", res("a"), res("b")));
        assert!(p.consults.is_empty());
        // Dry runs and other servers' tools are not consults.
        assert!(parse_transcript(&tu("a", "mcp__second-opinion__ask", json!({"model": "neon", "dry_run": true}))).consults.is_empty());
        assert!(parse_transcript(&tu("a", "mcp__github__ask", json!({"model": "neon"}))).consults.is_empty());
    }

    #[test]
    fn subagents_todos_and_activity() {
        let l = [
            line(serde_json::json!({"type":"ai-title","aiTitle":"Terminal manager"})),
            line(serde_json::json!({"type":"assistant","isSidechain":false,"message":{
                "usage":{"input_tokens":2,"cache_read_input_tokens":1000,"cache_creation_input_tokens":300},
                "content":[
                  {"type":"tool_use","id":"a1","name":"Agent","input":{"description":"Revisar red","subagent_type":"critico","run_in_background":true}},
                  {"type":"tool_use","id":"a2","name":"Agent","input":{"description":"Medir fps","subagent_type":"peon"}},
                  {"type":"tool_use","id":"t1","name":"TodoWrite","input":{"todos":[
                      {"content":"Write parser","status":"completed","activeForm":"Writing parser"},
                      {"content":"Test","status":"in_progress","activeForm":"Testing"}]}},
                  {"type":"tool_use","id":"b1","name":"Bash","input":{"command":"cargo test"}}]}})),
            line(serde_json::json!({"type":"user","isSidechain":false,
                "toolUseResult":{"isAsync":true,"status":"async_launched","agentId":"ag-1"},
                "message":{"content":[{"type":"tool_result","tool_use_id":"a1"}]}})),
            // a subagent's lines (sidechain) do not count
            line(serde_json::json!({"type":"assistant","isSidechain":true,"message":{"content":[
                {"type":"tool_use","id":"zz","name":"Bash","input":{"command":"ignorar"}}]}})),
            r#"{"type":"api-request-blob","hash":"x"}"#.into(),
        ]
        .join("\n");
        let p = parse_transcript(&l);
        assert_eq!(p.title.as_deref(), Some("Terminal manager"));
        assert_eq!(p.ctx_tokens, 1302);
        assert_eq!(p.todos.len(), 2);
        assert_eq!(p.todos[1].status, "in_progress");
        assert_eq!(p.current.as_deref(), Some("Bash: cargo test")); // b1 without a result
        assert_eq!(p.calls.len(), 2);
        assert!(p.calls[0].background && p.calls[0].agent_id.as_deref() == Some("ag-1"));
        assert!(!p.calls[1].finished); // a2 still in the foreground
        let subs = subagents(&p, Path::new("x/x.jsonl"), "s");
        assert_eq!(subs.iter().filter(|s| s.state == "running").count(), 1); // a2; ag-1 without a file => inactive
        assert_eq!(subs[1].kind, "peon");
    }

    #[test]
    fn model_and_last_user_prompt() {
        let l = [
            line(serde_json::json!({"type":"user","origin":{"kind":"human"},"message":{"role":"user","content":"Fix the login
and then the tests"}})),
            line(serde_json::json!({"type":"assistant","message":{"model":"claude-opus-5-5","usage":{"input_tokens":1},"content":[]}})),
            // None of this is a prompt from the person:
            line(serde_json::json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"x"}]}})),
            line(serde_json::json!({"type":"user","isMeta":true,"message":{"content":"<system-reminder>hello</system-reminder>"}})),
            line(serde_json::json!({"type":"user","origin":{"kind":"task-notification"},"message":{"content":"<task-notification>
</task-notification>"}})),
            line(serde_json::json!({"type":"user","isMeta":true,"origin":{"kind":"peer"},"message":{"content":"Another Claude session sent a message"}})),
            line(serde_json::json!({"type":"user","isCompactSummary":true,"message":{"content":"This session is being continued"}})),
            line(serde_json::json!({"type":"user","message":{"content":"<command-name>/login</command-name>"}})),
            line(serde_json::json!({"type":"user","message":{"content":"[Request interrupted by user]"}})),
            // A synthetic response does not overwrite the real model.
            line(serde_json::json!({"type":"assistant","message":{"model":"<synthetic>","content":[]}})),
        ]
        .join("
");
        let p = parse_transcript(&l);
        assert_eq!(p.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(p.last_prompt.as_deref(), Some("Fix the login"));

        // The most recent prompt wins, also in list format with an image; and it is trimmed.
        let long_text = "keyword ".repeat(100);
        let l2 = [
            line(serde_json::json!({"type":"user","message":{"content":"first"}})),
            line(serde_json::json!({"type":"user","message":{"content":[{"type":"image"},{"type":"text","text":long_text}]}})),
        ]
        .join("
");
        let p2 = parse_transcript(&l2);
        let lp = p2.last_prompt.unwrap();
        assert!(lp.starts_with("keyword keyword") && lp.ends_with('…'));
        assert_eq!(lp.chars().count(), PROMPT_CHARS + 1);
        // No messages: nothing made up.
        let empty = parse_transcript("");
        assert!(empty.model.is_none() && empty.last_prompt.is_none());
    }

    fn background_subagent_lines(with_notice: Option<(&str, &str)>) -> String {
        let mut t = String::new();
        t.push_str(r#"{"type":"assistant","timestamp":"2026-11-06T18:00:00Z","message":{"usage":{"input_tokens":1},"content":[{"type":"tool_use","id":"toolu_A","name":"Agent","input":{"subagent_type":"obrero","description":"Haz algo"}}]}}"#);
        t.push('\n');
        t.push_str(r#"{"type":"user","timestamp":"2026-11-06T18:00:01Z","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_A"}]},"toolUseResult":{"status":"async_launched","agentId":"ag-9"}}"#);
        t.push('\n');
        if let Some((ts, status)) = with_notice {
            let nota = format!(
                "<task-notification>\\n<task-id>ag-9</task-id>\\n<tool-use-id>toolu_A</tool-use-id>\\n<status>{status}</status>\\n<summary>Agent \\\"Haz algo\\\" finished</summary>\\n</task-notification>"
            );
            t.push_str(&format!(r#"{{"type":"user","timestamp":"{ts}","isSidechain":false,"message":{{"role":"user","content":"{nota}"}}}}"#));
            t.push('\n');
        }
        t
    }

    #[test]
    fn the_end_notice_closes_the_subagent_at_once() {
        let now = iso_to_epoch("2026-11-06T18:05:00Z").unwrap();
        // No notice and no subagent file: nothing says it is still alive.
        let without = parse_transcript(&background_subagent_lines(None));
        assert!(without.calls[0].background && !without.calls[0].notified);
        // With a "completed" notice 10 s ago: finished, and still shown for a while.
        let with = parse_transcript(&background_subagent_lines(Some(("2026-11-06T18:04:50Z", "completed"))));
        assert!(with.calls[0].notified && with.calls[0].finished);
        let subs = subagents_at(&with, Path::new("x/x.jsonl"), "s", now);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].state, "done");
        assert_eq!(subs[0].kind, "obrero");
    }

    #[test]
    fn a_subagent_finished_long_ago_leaves_the_list() {
        let now = iso_to_epoch("2026-11-06T18:30:00Z").unwrap();
        let p = parse_transcript(&background_subagent_lines(Some(("2026-11-06T18:04:50Z", "completed"))));
        assert!(subagents_at(&p, Path::new("x/x.jsonl"), "s", now).is_empty());
        // A notice that is not an end notice (normal user text) closes nothing.
        assert!(parse_notification("hello <task-notification> does not start like this").is_none());
        assert_eq!(
            parse_notification("<task-notification>\n<tool-use-id>toolu_Z</tool-use-id>\n<status>failed</status>\n</task-notification>"),
            Some(("toolu_Z".to_string(), "failed".to_string()))
        );
    }

    /// Long session: subagents launched before the final chunk of the transcript come from their `.meta.json`, and one
    /// that has not written for minutes (waiting on a long command) stays "active" as long as its meta does not say `finished`.
    #[test]
    fn meta_json_files_count_all_live_subagents() {
        let base = std::env::temp_dir().join(format!("orch-meta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("s").join("subagents");
        std::fs::create_dir_all(&dir).unwrap();
        let meta = |id: &str, desc: &str, fin: bool, tu: &str| {
            let v = serde_json::json!({"agentType":"obrero","description":desc,"toolUseId":tu,"requestShape":"background","finished":fin});
            std::fs::write(dir.join(format!("agent-{id}.meta.json")), v.to_string()).unwrap();
            std::fs::write(dir.join(format!("agent-{id}.jsonl")), "{}\n").unwrap();
        };
        for i in 0..17 {
            meta(&format!("a{i:02}"), &format!("vivo {i}"), false, &format!("toolu_{i}"));
        }
        meta("b01", "acabado", true, "toolu_x");
        // The transcript (its end) only sees one of the 17, and also without a recent file under the old rule.
        let p = parse_transcript(&background_subagent_lines(None));
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let subs = subagents_at(&p, &base.join("s.jsonl"), "s", now);
        assert_eq!(subs.iter().filter(|s| s.state == "running").count(), 17);
        assert!(subs.iter().any(|s| s.description == "acabado" && s.state == "done"));
        assert!(subs.iter().all(|s| s.kind == "obrero" && s.background));
        // The transcript call ("ag-9", no meta) is not lost.
        assert!(subs.iter().any(|s| s.id == "ag-9"));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Against real data: `cargo test real -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_most_recent_transcript() {
        let home = std::env::var("USERPROFILE").unwrap();
        let projects = Path::new(&home).join(".claude").join("projects");
        let mut files: Vec<PathBuf> = std::fs::read_dir(projects)
            .unwrap()
            .flatten()
            .flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten())
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
            .collect();
        files.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).unwrap());
        // The most recent one with subagents (if there is none, the most recent one).
        let with_agent = files
            .iter()
            .rev()
            .take(25)
            .find(|p| read_tail(p).is_some_and(|t| t.contains(r#""name":"Agent","input""#)));
        let f = with_agent.unwrap_or_else(|| files.last().unwrap());
        let t0 = std::time::Instant::now();
        let p = parse_transcript(&read_tail(f).unwrap());
        let sid = f.file_stem().unwrap().to_string_lossy().to_string();
        let subs = subagents(&p, f, &sid);
        eprintln!("file: {} ({} KB)", f.file_name().unwrap().to_string_lossy(), std::fs::metadata(f).unwrap().len() / 1024);
        eprintln!("parse: {:?} | title: {:?} | ctx: {} | current: {:?}", t0.elapsed(), p.title, p.ctx_tokens, p.current);
        eprintln!("Agent calls: {} | todos: {}", p.calls.len(), p.todos.len());
        eprintln!("model: {:?} | last prompt: {:?}", p.model, p.last_prompt);
        for s in subs.iter().rev().take(6) {
            eprintln!("  [{}] {} · {} (bg={})", s.state, s.kind, s.description, s.background);
        }
    }

    /// Real link on an ALREADY live Claude session (launches nothing, spends no quota):
    /// takes a claude.exe with sessions/<pid>.json, uses its parent process as if it were a pane's
    /// PTY and checks that scan_one finds it with state, title, tokens and subagents.
    /// `cargo test real_claude_link -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_claude_link() {
        let home = std::env::var("USERPROFILE").unwrap();
        let dir = Path::new(&home).join(std::env::var("ORCH_REAL_DIR").unwrap_or(".claude".into()));
        let mut sys = System::new();
        sys.refresh_processes(ProcessesToUpdate::All, true);
        let mut tested = 0;
        for e in std::fs::read_dir(dir.join("sessions")).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(pid) = name.strip_suffix(".json").and_then(|n| n.parse::<u32>().ok()) else { continue };
            let Some(p) = sys.process(sysinfo::Pid::from_u32(pid)) else { continue }; // orphan file
            let Some(parent) = p.parent() else { continue };
            let t0 = std::time::Instant::now();
            let a = scan_one(&sys, "test", parent.as_u32(), std::slice::from_ref(&dir), None)
                .unwrap_or_else(|| panic!("session of pid {pid} not found from its parent {parent}"));
            eprintln!(
                "pid {pid}: state={} title={:?} ctx={} subagents={} (active {}) tokens: output {} read {} | subagents: output {} ({:?})",
                a.status,
                a.title,
                a.ctx_tokens,
                a.subagents.len(),
                a.subagents.iter().filter(|s| s.state == "running").count(),
                a.tokens.output,
                a.tokens.cache_read,
                a.sub_tokens.output,
                t0.elapsed()
            );
            assert_eq!(a.agent, "claude");
            assert_eq!(a.pid, pid);
            assert!(a.session_id.is_some());
            tested += 1;
        }
        assert!(tested > 0, "there is no live Claude session to test with");
        eprintln!("live sessions checked: {tested}");
    }

    #[test]
    fn iso_dates() {
        assert_eq!(iso_to_epoch("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(iso_to_epoch("2026-11-06T18:24:11.123Z"), Some(1793989451));
        assert_eq!(iso_to_epoch("2024-02-29T12:00:00Z"), Some(1709208000)); // leap year
        assert_eq!(iso_to_epoch("basura"), None);
    }

    #[test]
    fn cut_line_and_garbage() {
        let p = parse_transcript("{\"type\":\"assis\n\nno json\n{\"type\":\"ai-title\",\"aiTitle\":\"ok\"}");
        assert_eq!(p.title.as_deref(), Some("ok"));
        assert!(p.current.is_none());
    }

    fn tree(names: &[&str]) -> Vec<(u32, String)> {
        names.iter().enumerate().map(|(i, n)| (100 + i as u32, n.to_string())).collect()
    }

    #[test]
    fn detects_codex_and_opencode_in_the_pane_tree() {
        // Pane with powershell -> opencode.exe (global npm: opencode.cmd launches its own binary).
        let a = detect_plain(&tree(&["powershell.exe", "conhost.exe", "opencode.exe"]), "p1").unwrap();
        assert_eq!((a.agent.as_str(), a.pid, a.status.as_str(), a.pane_id.as_str()), ("opencode", 102, "running", "p1"));
        // With the shim in between (cmd.exe -> opencode.exe).
        let a = detect_plain(&tree(&["powershell.exe", "cmd.exe", "opencode.exe"]), "p2").unwrap();
        assert_eq!(a.agent, "opencode");
        // Codex: the executable and its helpers.
        let a = detect_plain(&tree(&["powershell.exe", "codex.exe", "codex-code-mode-host.exe"]), "p3").unwrap();
        assert_eq!((a.agent.as_str(), a.pid), ("codex", 101));
        // No agent (a plain shell, node for something else): nothing.
        assert!(detect_plain(&tree(&["powershell.exe", "node.exe", "git.exe"]), "p4").is_none());
        assert!(detect_plain(&[], "p5").is_none());
        // One agent is not mistaken for the other.
        assert_eq!(detect_plain(&tree(&["pwsh.exe", "opencode.exe"]), "p6").unwrap().agent, "opencode");
    }

    #[test]
    fn detects_antigravity_by_agy_exe() {
        let a = detect_plain(&tree(&["powershell.exe", "agy.exe"]), "p7").unwrap();
        assert_eq!((a.agent.as_str(), a.pid, a.status.as_str()), ("antigravity", 101, "running"));
        assert_eq!(detect_plain(&tree(&["powershell.exe", "conhost.exe", "AGY.EXE"]), "p8").unwrap().agent, "antigravity");
        // Exact name: other programs starting with "agy" do not count.
        assert!(detect_plain(&tree(&["powershell.exe", "agyle.exe", "agy-helper-x.exe"]), "p9").is_none());
    }

    // ---------- claude_session_exists ----------

    const SID: &str = "0b1f6c1e-2a3d-4e5f-8a9b-0c1d2e3f4a5b";

    fn fixture(tag: &str, with_transcript: bool) -> (PathBuf, String) {
        let d = std::env::temp_dir().join(format!("orch-resume-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let proj = d.join("acc").join("projects").join("C--work-demo");
        std::fs::create_dir_all(&proj).unwrap();
        if with_transcript {
            std::fs::write(proj.join(format!("{SID}.jsonl")), "{}
").unwrap();
        }
        let acc = d.join("acc");
        let state = serde_json::json!({ "accounts": [{ "id": "a1", "dir": acc.to_string_lossy() }] }).to_string();
        (d, state)
    }

    #[test]
    fn the_session_exists_if_some_project_has_the_transcript() {
        let (d, state) = fixture("ok", true);
        let acc = d.join("acc");
        assert!(session_exists(&state, &acc.to_string_lossy(), SID));
        // Same result with other slashes and casing (as in `open_account_dir`).
        if cfg!(windows) {
            assert!(session_exists(&state, &acc.to_string_lossy().replace('\\', "/").to_uppercase(), SID));
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn no_transcript_means_it_does_not_exist() {
        let (d, state) = fixture("missing", false);
        assert!(!session_exists(&state, &d.join("acc").to_string_lossy(), SID));
        // Another (valid) id that is not on disk.
        let (d2, state2) = fixture("other", true);
        assert!(!session_exists(&state2, &d2.join("acc").to_string_lossy(), "ffffffff-ffff-ffff-ffff-ffffffffffff"));
        let _ = std::fs::remove_dir_all(d);
        let _ = std::fs::remove_dir_all(d2);
    }

    #[test]
    fn an_id_with_a_path_or_malformed_is_rejected_without_touching_the_disk() {
        let (d, state) = fixture("badid", true);
        let acc = d.join("acc").to_string_lossy().into_owned();
        for bad in ["", "..", "../acc", "..\\..\\x", &format!("{SID}/.."), &format!("{SID}.jsonl"), "0B1F6C1E-2A3D-4E5F-8A9B-0C1D2E3F4A5B",
                    "0b1f6c1e-2a3d-4e5f-8a9b-0c1d2e3f4a5", "0b1f6c1e-2a3d-4e5f-8a9b-0c1d2e3f4a5bb", "0b1f6c1e-2a3d-4e5f-8a9b-0c1d2e3f4a5g"] {
            assert!(!is_session_id(bad), "{bad}");
            assert!(!session_exists(&state, &acc, bad), "{bad}");
        }
        assert!(is_session_id(SID));
        let _ = std::fs::remove_dir_all(d);
    }

    /// An orphan sessions/<pid>.json whose pid was reused by another process of the pane does not give its session to the pane
    /// (the cause of two panes ending up with swapped sessions on reopen).
    #[test]
    fn a_reused_pid_does_not_inherit_the_session_of_a_dead_claude() {
        let me = std::process::id();
        let d = std::env::temp_dir().join(format!("orch-reuse-{me}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sessions")).unwrap();
        let mut sys = System::new();
        sys.refresh_processes(ProcessesToUpdate::All, true);
        let start = sys.process(sysinfo::Pid::from_u32(me)).unwrap().start_time();
        let ft = |s: u64| ((s + FILETIME_EPOCH_SECS) * 10_000_000 + 1_234_567).to_string();
        let put = |extra: &str| {
            let txt = format!(r#"{{"pid":{me},"sessionId":"{SID}","cwd":"C:\\x","status":"idle","kind":"interactive"{extra}}}"#);
            std::fs::write(d.join("sessions").join(format!("{me}.json")), txt).unwrap();
        };
        let dirs = [d.clone()];
        // Orphan from a Claude that started an hour ago with this same pid.
        put(&format!(r#","procStart":"{}","startedAt":{}"#, ft(start - 3600), (start - 3600) * 1000));
        assert!(scan_one(&sys, "p", me, &dirs, None).is_none(), "orphan with a foreign procStart");
        // The one from this process.
        put(&format!(r#","procStart":"{}","startedAt":{}"#, ft(start), start * 1000 + 800));
        assert_eq!(scan_one(&sys, "p", me, &dirs, None).and_then(|a| a.session_id).as_deref(), Some(SID));
        // Without procStart (old Claude Code): startedAt rules.
        put(&format!(r#","startedAt":{}"#, (start - 3600) * 1000));
        assert!(scan_one(&sys, "p", me, &dirs, None).is_none(), "orphan without procStart");
        put(&format!(r#","startedAt":{}"#, start * 1000 + 1500));
        assert!(scan_one(&sys, "p", me, &dirs, None).is_some());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_start_mark_decides_whether_the_file_belongs_to_the_process() {
        let v = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        // Real sample: pid 103544, procStart 134394905506739305 = 2026-11-18 15:49:10 UTC = epoch 1795016950.
        let real = v(r#"{"procStart":"134394905506739305","startedAt":1795016952878}"#);
        assert!(session_file_fits(&real, Some(1_795_016_950)));
        assert!(session_file_fits(&real, Some(1_795_016_952)));
        assert!(!session_file_fits(&real, Some(1_795_016_950 + 60)));
        assert!(!session_file_fits(&real, Some(1_795_016_950 - 3600)));
        assert!(!session_file_fits(&real, None), "no process: not trusted");
        assert!(!session_file_fits(&v("{}"), Some(1_795_016_950)), "no marks: not trusted");
    }

    #[test]
    fn a_folder_that_is_not_an_account_is_rejected() {
        let (d, state) = fixture("notacc", true);
        // The folder exists and has the transcript, but it is not a saved account's folder.
        let proj_parent = d.join("acc").join("projects");
        assert!(!session_exists(&state, &proj_parent.to_string_lossy(), SID));
        assert!(!session_exists(&state, &d.to_string_lossy(), SID));
        assert!(!session_exists(&state, &format!("{}/../acc", d.join("acc").to_string_lossy()), SID));
        assert!(!session_exists(&state, "", SID));
        assert!(!session_exists("not json", &d.join("acc").to_string_lossy(), SID));
        let _ = std::fs::remove_dir_all(d);
    }
}
