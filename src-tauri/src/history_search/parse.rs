//! Parsers of ONE transcript line for the three agents. Each line gives 0..n `Entry` (user text, assistant text, tool call,
//! tool result). What is dropped on purpose:
//! - injected blocks that repeat in every session (`<system-reminder>`, CLAUDE.md, Codex `<environment_context>`,
//!   Antigravity `<ADDITIONAL_METADATA>`…): with them every session would match every query;
//! - Claude `isMeta` lines (skill bodies, caveats) and compact summaries, thinking, images;
//! - calls to `search_history` / `read_history` and their results (each search would become a hit for itself).
//!
//! Formats:
//! - Claude Code: `<config>/projects/<slug>/<session>.jsonl` (+ `<session>/subagents/agent-<id>.jsonl`), one event per
//!   line (`type` user/assistant, `message.content` string or blocks). Verified with this PC's files.
//! - Codex: `<CODEX_HOME>/sessions/YYYY/MM/DD/rollout-*.jsonl`. Current shape `{timestamp, type, payload}` with
//!   `session_meta`, `turn_context`, `response_item` (message, function_call, function_call_output, custom_tool_call…);
//!   older files have the items unwrapped. Built from the documented format and fixtures: NOT verified with a live install.
//! - Antigravity (`agy`): `<USERPROFILE>/.gemini/antigravity-cli/brain/<id>/.system_generated/logs/transcript_full.jsonl`,
//!   one step per line (`USER_INPUT`, `PLANNER_RESPONSE` with `content` + `tool_calls`, `GENERIC` = tool output).
//!   Verified with this PC's files.

use serde::Deserialize;
use serde_json::Value;

pub const USER_MAX: usize = 6000;
pub const ASSISTANT_MAX: usize = 4000;
pub const CALL_MAX: usize = 300;
pub const RESULT_MAX: usize = 1500;
/// Lines longer than this are skipped (they are pasted images or huge tool dumps).
pub const LINE_MAX: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fmt {
    Claude,
    Codex,
    Agy,
}

impl Fmt {
    pub fn code(self) -> i64 {
        match self {
            Fmt::Claude => 0,
            Fmt::Codex => 1,
            Fmt::Agy => 2,
        }
    }
    /// The reader an agent descriptor names (`transcripts.parser` in agentkinds.json).
    pub fn of_parser(parser: &str) -> Option<Fmt> {
        match parser {
            "claude" => Some(Fmt::Claude),
            "codex" => Some(Fmt::Codex),
            "agy" => Some(Fmt::Agy),
            _ => None,
        }
    }
    pub fn provider(self) -> &'static str {
        match self {
            Fmt::Claude => "claude",
            Fmt::Codex => "codex",
            Fmt::Agy => "antigravity",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
    Tool,
}

impl Role {
    pub fn code(self) -> i64 {
        match self {
            Role::User => 0,
            Role::Assistant => 1,
            Role::Tool => 2,
        }
    }
    pub fn from_code(c: i64) -> Role {
        match c {
            0 => Role::User,
            1 => Role::Assistant,
            _ => Role::Tool,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => "tool",
        }
    }
    pub fn parse(s: &str) -> Option<Role> {
        match s {
            "user" => Some(Role::User),
            "assistant" => Some(Role::Assistant),
            "tool" => Some(Role::Tool),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Unique id of the source message + block (Claude `uuid#k`): the same message copied into a resumed/forked session
    /// is indexed once.
    pub uid: Option<String>,
    /// Unix seconds.
    pub ts: Option<i64>,
    pub role: Role,
    /// Tool name for calls and (when known) results.
    pub tool: Option<String>,
    /// `true` = tool result (role Tool).
    pub result: bool,
    pub text: String,
}

/// What a file says about its session (filled while reading lines).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Meta {
    pub session_id: Option<String>,
    pub cwd: Option<String>,
    /// Claude: `isSidechain` lines (subagent).
    pub sidechain: bool,
    /// Ids of our own tool calls (`search_history`/`read_history`) whose results must be skipped.
    pub own_calls: Vec<String>,
    /// Tool name by call id (to name the results).
    pub call_names: Vec<(String, String)>,
    /// Claude `session-owner` line: the account (oauth accountUuid) that wrote the session (the last one seen).
    pub owner: Option<String>,
    /// Claude `ai-title` line (the last one seen).
    pub title: Option<String>,
}

impl Meta {
    fn remember_call(&mut self, id: &str, name: &str) {
        if id.is_empty() {
            return;
        }
        if self.call_names.len() >= 64 {
            self.call_names.remove(0);
        }
        self.call_names.push((id.to_string(), name.to_string()));
        if is_own_tool(name) {
            if self.own_calls.len() >= 64 {
                self.own_calls.remove(0);
            }
            self.own_calls.push(id.to_string());
        }
    }
    fn call_name(&self, id: &str) -> Option<String> {
        self.call_names.iter().rev().find(|(i, _)| i == id).map(|(_, n)| n.clone())
    }
    fn is_own(&self, id: &str) -> bool {
        self.own_calls.iter().any(|i| i == id)
    }
}

/// Marker included in every `search_history`/`read_history` output: results that contain it are not indexed.
pub const OWN_MARKER: &str = "orchestra-history-v1";

/// `search_history` / `read_history` under any prefix (`mcp__orchestra__search_history`, `orchestra.read_history`…).
pub fn is_own_tool(name: &str) -> bool {
    let n = name.rsplit(['_', '.', ':', '/']).next().unwrap_or("");
    let full = name.to_ascii_lowercase();
    (n == "history") && (full.ends_with("search_history") || full.ends_with("read_history"))
}

/// Trims to `n` characters (with «…»).
pub fn clip(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

fn one_line(s: &str, n: usize) -> String {
    clip(&s.split_whitespace().collect::<Vec<_>>().join(" "), n)
}

/// Blocks that are injected by the harness and repeat in many sessions: removed with their content.
const DROP_BLOCKS: [&str; 10] = [
    "system-reminder",
    "local-command-caveat",
    "environment_context",
    "user_instructions",
    "ADDITIONAL_METADATA",
    "USER_SETTINGS_CHANGE",
    "EPHEMERAL_MESSAGE",
    // Second-opinion prompts (MCP `consejo`) carry the asking agent's whole transcript and folder tree: already
    // indexed where they come from.
    "transcripcion_de_la_sesion",
    "arbol_de_la_carpeta",
    "user-prompt-submit-hook",
];
/// Wrappers whose tags are removed but whose content stays.
const UNWRAP: [&str; 6] = ["USER_REQUEST", "command-name", "command-message", "command-args", "local-command-stdout", "user_query"];

fn drop_block(s: &str, tag: &str) -> String {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    if !s.contains(&open) {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(b) = rest.find(&open) {
        // `<tag>` or `<tag attr…>`, not `<tagger>`.
        let after = &rest[b + open.len()..];
        if !after.starts_with(['>', ' ', '\n', '\r', '\t']) {
            out.push_str(&rest[..b + open.len()]);
            rest = after;
            continue;
        }
        out.push_str(&rest[..b]);
        rest = match after.find(&close) {
            Some(e) => &after[e + close.len()..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// User text without injected blocks and wrappers; `None` if nothing is left.
pub fn clean_user(s: &str) -> Option<String> {
    let mut t = s.to_string();
    for tag in DROP_BLOCKS {
        t = drop_block(&t, tag);
    }
    for tag in UNWRAP {
        if t.contains(tag) {
            t = t.replace(&format!("<{tag}>"), "").replace(&format!("</{tag}>"), "");
        }
    }
    let t = t.trim();
    // Harness notices that are not the user's words.
    if t.is_empty()
        || t.starts_with("[Request interrupted by user")
        || t.starts_with("Caveat: The messages below were generated by the user while running local commands")
    {
        return None;
    }
    Some(t.to_string())
}

/// Short summary of a tool call's input: the command, path, pattern, URL… or the first text fields.
pub fn call_summary(name: &str, input: &Value) -> String {
    let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("");
    let raw = match input {
        Value::String(x) => x.clone(),
        _ => {
            let first = ["command", "cmd", "file_path", "path", "Path", "AbsolutePath", "pattern", "url", "query", "description", "prompt"]
                .iter()
                .find_map(|k| match input.get(*k) {
                    Some(Value::String(v)) if !v.is_empty() => Some(v.clone()),
                    Some(Value::Array(a)) if !a.is_empty() => Some(a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")),
                    _ => None,
                });
            match (name, first) {
                ("Grep" | "Glob", _) if !s("path").is_empty() => format!("{} ({})", s("pattern"), s("path")),
                (_, Some(f)) => f,
                (_, None) => input
                    .as_object()
                    .map(|o| o.values().filter_map(|v| v.as_str()).take(3).collect::<Vec<_>>().join(" "))
                    .unwrap_or_default(),
            }
        }
    };
    one_line(&raw, CALL_MAX)
}

fn call_entry(name: &str, input: &Value, ts: Option<i64>, uid: Option<String>) -> Entry {
    let sum = call_summary(name, input);
    let text = if sum.is_empty() { name.to_string() } else { format!("{name}: {sum}") };
    Entry { uid, ts, role: Role::Tool, tool: Some(clip(name, 64)), result: false, text }
}

fn text_entry(role: Role, text: &str, ts: Option<i64>, uid: Option<String>) -> Option<Entry> {
    let text = match role {
        Role::User => clip(&clean_user(text)?, USER_MAX),
        Role::Assistant => clip(text.trim(), ASSISTANT_MAX),
        Role::Tool => clip(text.trim(), RESULT_MAX),
    };
    if text.is_empty() {
        return None;
    }
    Some(Entry { uid, ts, role, tool: None, result: false, text })
}

fn result_entry(tool: Option<String>, text: &str, ts: Option<i64>, uid: Option<String>) -> Option<Entry> {
    let t = text.trim();
    if t.is_empty() || t.contains(OWN_MARKER) {
        return None;
    }
    Some(Entry { uid, ts, role: Role::Tool, tool, result: true, text: clip(t, RESULT_MAX) })
}

/// Text of a tool result: a string or `{type:"text", text}` blocks (images skipped).
fn content_text(c: &Value) -> String {
    match c {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

// ---------- dates ----------

/// Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// `YYYY-MM-DD`, `YYYY-MM-DDThh:mm[:ss[.fff]][Z|±hh:mm]` → Unix seconds (no zone = UTC).
pub fn parse_ts(s: &str) -> Option<i64> {
    let s = s.trim();
    let b = s.as_bytes();
    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r).and_then(|x| x.parse::<i64>().ok());
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    let mut secs = days_from_civil(y, mo, d) * 86400;
    if b.len() >= 16 && (b[10] == b'T' || b[10] == b' ') {
        let (h, mi) = (num(11..13)?, num(14..16)?);
        let sec = if b.len() >= 19 && b[16] == b':' { num(17..19)? } else { 0 };
        secs += h * 3600 + mi * 60 + sec;
        // Zone: the first '+' or '-' after the time, or 'Z'.
        let tail = &s[16..];
        if let Some(p) = tail.find(['+', '-']) {
            let z = &tail[p + 1..];
            let zh = z.get(0..2).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
            let zm = z.get(3..5).or_else(|| z.get(2..4)).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
            let off = zh * 3600 + zm * 60;
            secs += if tail.as_bytes()[p] == b'+' { -off } else { off };
        }
    }
    Some(secs)
}

/// Unix seconds → `YYYY-MM-DD hh:mm` (UTC).
pub fn fmt_ts(t: i64) -> String {
    let days = t.div_euclid(86400);
    let rem = t.rem_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", rem / 3600, (rem % 3600) / 60)
}

// ---------- Claude Code ----------

#[derive(Deserialize)]
struct ClaudeLine {
    #[serde(rename = "type")]
    kind: Option<String>,
    uuid: Option<String>,
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    cwd: Option<String>,
    timestamp: Option<String>,
    #[serde(rename = "isMeta", default)]
    is_meta: bool,
    #[serde(rename = "isSidechain", default)]
    is_sidechain: bool,
    #[serde(rename = "isCompactSummary", default)]
    is_compact_summary: bool,
    #[serde(rename = "isVisibleInTranscriptOnly", default)]
    transcript_only: bool,
    #[serde(rename = "accountUuid")]
    account_uuid: Option<String>,
    #[serde(rename = "aiTitle")]
    ai_title: Option<String>,
    message: Option<ClaudeMessage>,
}

#[derive(Deserialize)]
struct ClaudeMessage {
    content: Option<Value>,
}

fn parse_claude(line: &[u8], meta: &mut Meta) -> Vec<Entry> {
    let Ok(l) = serde_json::from_slice::<ClaudeLine>(line) else { return vec![] };
    if meta.session_id.is_none() {
        meta.session_id = l.session_id.clone();
    }
    if let Some(c) = l.cwd.as_ref().filter(|c| !c.is_empty()) {
        if meta.cwd.is_none() {
            meta.cwd = Some(c.clone());
        }
    }
    if l.is_sidechain {
        meta.sidechain = true;
    }
    let kind = l.kind.as_deref().unwrap_or("");
    match kind {
        "session-owner" => meta.owner = l.account_uuid.clone().filter(|u| u.len() <= 64),
        "ai-title" => meta.title = l.ai_title.as_deref().map(|t| super::scrub::scrub(&one_line(t, 120))),
        _ => {}
    }
    if !(kind == "user" || kind == "assistant") || l.is_meta || l.is_compact_summary || l.transcript_only {
        return vec![];
    }
    let ts = l.timestamp.as_deref().and_then(parse_ts);
    let Some(content) = l.message.and_then(|m| m.content) else { return vec![] };
    let uid = |k: usize| l.uuid.as_ref().map(|u| format!("{u}#{k}"));
    let role = if kind == "user" { Role::User } else { Role::Assistant };
    let mut out = Vec::new();
    match content {
        Value::String(s) => out.extend(text_entry(role, &s, ts, uid(0))),
        Value::Array(blocks) => {
            for (k, b) in blocks.iter().enumerate() {
                match b.get("type").and_then(Value::as_str) {
                    Some("text") => out.extend(text_entry(role, b.get("text").and_then(Value::as_str).unwrap_or(""), ts, uid(k))),
                    Some("tool_use") => {
                        let name = b.get("name").and_then(Value::as_str).unwrap_or("tool");
                        meta.remember_call(b.get("id").and_then(Value::as_str).unwrap_or(""), name);
                        if !is_own_tool(name) {
                            out.push(call_entry(name, b.get("input").unwrap_or(&Value::Null), ts, uid(k)));
                        }
                    }
                    Some("tool_result") => {
                        let id = b.get("tool_use_id").and_then(Value::as_str).unwrap_or("");
                        if meta.is_own(id) {
                            continue;
                        }
                        let text = content_text(b.get("content").unwrap_or(&Value::Null));
                        out.extend(result_entry(meta.call_name(id), &text, ts, uid(k)));
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    out
}

// ---------- Codex ----------

fn codex_item(p: &Value, ts: Option<i64>, meta: &mut Meta, out: &mut Vec<Entry>) {
    let s = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or("");
    match s("type") {
        "message" => {
            let role = match s("role") {
                "user" => Role::User,
                "assistant" => Role::Assistant,
                _ => return, // developer / system: instructions
            };
            match p.get("content") {
                Some(Value::String(t)) => out.extend(text_entry(role, t, ts, None)),
                Some(Value::Array(blocks)) => {
                    for b in blocks {
                        if let Some(t) = b.get("text").and_then(Value::as_str) {
                            out.extend(text_entry(role, t, ts, None));
                        }
                    }
                }
                _ => {}
            }
        }
        "function_call" | "custom_tool_call" | "local_shell_call" => {
            let name = match s("name") {
                "" if s("type") == "local_shell_call" => "shell",
                "" => "tool",
                n => n,
            };
            let call_id = if s("call_id").is_empty() { s("id") } else { s("call_id") };
            meta.remember_call(call_id, name);
            if is_own_tool(name) {
                return;
            }
            // `arguments` is a JSON string; `input` a string (custom tools); `action` an object (local shell).
            let input = match (p.get("arguments"), p.get("input"), p.get("action")) {
                (Some(Value::String(a)), _, _) => serde_json::from_str::<Value>(a).unwrap_or(Value::String(a.clone())),
                (Some(v), _, _) => v.clone(),
                (_, Some(v), _) => v.clone(),
                (_, _, Some(v)) => v.clone(),
                _ => Value::Null,
            };
            out.push(call_entry(name, &input, ts, None));
        }
        "function_call_output" | "custom_tool_call_output" | "local_shell_call_output" => {
            let id = s("call_id");
            if meta.is_own(id) {
                return;
            }
            // `output` is a string, sometimes JSON `{"output": "...", "metadata": {...}}`, or `{content: [...]}`.
            let text = match p.get("output") {
                Some(Value::String(o)) => match serde_json::from_str::<Value>(o) {
                    Ok(Value::Object(m)) => m.get("output").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| o.clone()),
                    _ => o.clone(),
                },
                Some(Value::Object(m)) => m
                    .get("output")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| m.get("content").map(content_text))
                    .unwrap_or_default(),
                Some(v) => content_text(v),
                None => String::new(),
            };
            out.extend(result_entry(meta.call_name(id), &text, ts, None));
        }
        _ => {} // reasoning, web_search_call…
    }
}

fn parse_codex(line: &[u8], meta: &mut Meta) -> Vec<Entry> {
    let Ok(v) = serde_json::from_slice::<Value>(line) else { return vec![] };
    let ts = v.get("timestamp").and_then(Value::as_str).and_then(parse_ts);
    let mut out = Vec::new();
    let set_meta = |meta: &mut Meta, p: &Value| {
        if meta.session_id.is_none() {
            meta.session_id = p.get("id").and_then(Value::as_str).map(str::to_string);
        }
        if let Some(c) = p.get("cwd").and_then(Value::as_str).filter(|c| !c.is_empty()) {
            if meta.cwd.is_none() {
                meta.cwd = Some(c.to_string());
            }
        }
    };
    match (v.get("type").and_then(Value::as_str), v.get("payload")) {
        (Some("session_meta"), Some(p)) => set_meta(meta, p),
        (Some("turn_context"), Some(p)) => {
            if meta.cwd.is_none() {
                meta.cwd = p.get("cwd").and_then(Value::as_str).filter(|c| !c.is_empty()).map(str::to_string);
            }
        }
        (Some("response_item"), Some(p)) => codex_item(p, ts, meta, &mut out),
        // event_msg repeats the response items (user_message / agent_message); compacted = summary.
        (Some("event_msg" | "compacted"), _) => {}
        // Older files: first line = session meta `{id, timestamp, instructions}`, then bare items.
        (_, None) => {
            if v.get("instructions").is_some() || (v.get("id").is_some() && v.get("type").is_none()) {
                set_meta(meta, &v);
            } else if v.get("record_type").is_none() {
                codex_item(&v, ts, meta, &mut out);
            }
        }
        _ => {}
    }
    out
}

// ---------- Antigravity ----------

/// Tool output header (`Created At: …\nCompleted At: …\n`) removed.
fn agy_result_text(s: &str) -> &str {
    let mut rest = s;
    for prefix in ["Created At:", "Completed At:"] {
        if rest.starts_with(prefix) {
            rest = rest.find('\n').map(|i| &rest[i + 1..]).unwrap_or("");
        }
    }
    rest
}

fn parse_agy(line: &[u8], meta: &mut Meta) -> Vec<Entry> {
    let Ok(v) = serde_json::from_slice::<Value>(line) else { return vec![] };
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
    let ts = parse_ts(s("created_at"));
    let step = v.get("step_index").and_then(Value::as_i64);
    let sid = meta.session_id.clone().unwrap_or_default();
    let uid = |k: usize| step.map(|i| format!("agy:{sid}:{i}#{k}"));
    let mut out = Vec::new();
    match s("type") {
        "USER_INPUT" => out.extend(text_entry(Role::User, s("content"), ts, uid(0))),
        "PLANNER_RESPONSE" => {
            out.extend(text_entry(Role::Assistant, s("content"), ts, uid(0)));
            if let Some(Value::Array(calls)) = v.get("tool_calls") {
                for (k, c) in calls.iter().enumerate() {
                    let name = c.get("name").and_then(Value::as_str).unwrap_or("tool");
                    if is_own_tool(name) {
                        meta.own_calls.push(format!("step:{}", step.unwrap_or(-1) + 1));
                        continue;
                    }
                    out.push(call_entry(name, c.get("args").unwrap_or(&Value::Null), ts, uid(k + 1)));
                }
            }
        }
        "GENERIC" => {
            // The result of an own call is the next step.
            if step.is_some_and(|i| meta.is_own(&format!("step:{i}"))) {
                return out;
            }
            out.extend(result_entry(None, agy_result_text(s("content")), ts, uid(0)));
        }
        _ => {}
    }
    out
}

/// Entries of one line of a file in format `fmt`.
pub fn parse_line(fmt: Fmt, line: &[u8], meta: &mut Meta) -> Vec<Entry> {
    let line = line.trim_ascii();
    if line.is_empty() || line.len() > LINE_MAX || line[0] != b'{' {
        return vec![];
    }
    let mut v = match fmt {
        Fmt::Claude => parse_claude(line, meta),
        Fmt::Codex => parse_codex(line, meta),
        Fmt::Agy => parse_agy(line, meta),
    };
    for e in &mut v {
        e.text = super::scrub::scrub(&e.text);
    }
    v
}
