//! "Super Intelligence" mode: Second Opinion consults that are ENFORCED (Claude Code hooks) and VISIBLE (pane line).
//!
//! - Level per pane (`off` / `consult` / `debate` / `max`) and the trigger rules live in `<data>/si/config.json`,
//!   written by the UI (`si_sync`). A pane is known to the hook by the `ORCHESTRA_PANE` variable Orchestra sets.
//! - The hooks are Orchestra's own exe (`orchestra.exe --si-hook <data>/si`), wired in a settings file of Orchestra's
//!   (`<data>/bin/orchestra-settings-si*.json`) that is passed with `--settings` only to the Claudes Orchestra launches.
//!   The user's settings files are never touched; without the mode the usual settings file (no hooks) is used.
//! - The decision is a pure function over the transcript lines of the turn + the config ([`Turn::feed`], [`decide`]).
//!   Everything fails OPEN: a missing or odd transcript, config or input never blocks a session.
//!
//! Contract checked with Claude Code 2.1.339 (real run): hooks from `--settings` are honored; exec form (`command` +
//! `args`) needs no shell; `Stop` gets `stop_hook_active` and blocks with `{"decision":"block","reason"}`;
//! `PreToolUse` denies with `hookSpecificOutput.permissionDecision`; `UserPromptSubmit` adds `additionalContext`.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{json, Value};

/// Starts every text the hooks give the agent: it is how a later hook call knows it already spoke in this turn.
pub const MARKER: &str = "[Orchestra SI]";
/// Variable with the pane id, set by Orchestra on the terminals it launches.
pub const PANE_ENV: &str = "ORCHESTRA_PANE";
const HOOK_FLAG: &str = "--si-hook";
const CONFIG_NAME: &str = "config.json";
const LOG_NAME: &str = "hook.log";
const LOG_MAX: u64 = 256 * 1024;
/// How much of the end of the transcript a hook reads (a turn longer than this is judged on its last part).
const HOOK_TAIL_BYTES: u64 = 4 * 1024 * 1024;
/// Tool calls that are not reads (shell, edits…) in one turn that count as "long work".
pub const LONG_WORK_CALLS: u32 = 25;
/// Subagent types that only read or look things up: launching them is not a risk signal.
const READ_ONLY_AGENTS: &[&str] = &["explore", "web-fetch", "claude-code-guide", "statusline-setup"];
const MAX_GLOBS: usize = 64;
const MAX_GLOB_LEN: usize = 200;
const MAX_PANES: usize = 512;

pub const DEFAULT_GLOBS: &[&str] = &[
    "**/net/**",
    "**/network/**",
    "**/anticheat/**",
    "**/vault/**",
    "**/vault.*",
    "**/physics/**",
    "**/auth/**",
    "**/*auth*.*",
    "**/security/**",
    "**/migrations/**",
    "**/release*",
    "**/deploy*",
    "**/.github/workflows/**",
];
pub const DEFAULT_MAX_LINES: u32 = 150;
pub const DEFAULT_MAX_FILES: u32 = 6;

// ---------- level and config ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Off,
    Consult,
    Debate,
    Max,
}

impl Level {
    pub fn parse(s: &str) -> Option<Level> {
        match s {
            "off" => Some(Level::Off),
            "consult" => Some(Level::Consult),
            "debate" => Some(Level::Debate),
            "max" => Some(Level::Max),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Off => "off",
            Level::Consult => "consult",
            Level::Debate => "debate",
            Level::Max => "max",
        }
    }
}

/// When a consult is required: only on risk signals (default) or on every turn that edits files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Risk,
    Always,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub panes: HashMap<String, Level>,
    pub trigger: Trigger,
    /// Sensitive paths (globs with `*`, `**` and `?`, matched case-insensitively against the whole path with `/`).
    pub globs: Vec<String>,
    /// A turn that changes at least this many lines, or this many files, is a "large diff".
    pub max_lines: u32,
    pub max_files: u32,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            panes: HashMap::new(),
            trigger: Trigger::Risk,
            globs: DEFAULT_GLOBS.iter().map(|s| s.to_string()).collect(),
            max_lines: DEFAULT_MAX_LINES,
            max_files: DEFAULT_MAX_FILES,
        }
    }
}

/// Pane ids are made by the UI (`p-…`): only letters, digits, `-` and `_` are accepted (never a path).
pub fn valid_pane_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn valid_glob(g: &str) -> bool {
    !g.is_empty() && g.len() <= MAX_GLOB_LEN && !g.chars().any(|c| c.is_control()) && g.matches('*').count() <= 8
}

impl Config {
    /// From untrusted JSON (the UI's, or the file on disk): whatever is odd is dropped or takes its default.
    pub fn from_value(v: &Value) -> Config {
        let mut c = Config::default();
        if let Some(m) = v["panes"].as_object() {
            for (k, lv) in m.iter().take(MAX_PANES) {
                if let (true, Some(l)) = (valid_pane_id(k), lv.as_str().and_then(Level::parse)) {
                    if l != Level::Off {
                        c.panes.insert(k.clone(), l);
                    }
                }
            }
        }
        if v["trigger"].as_str() == Some("always") {
            c.trigger = Trigger::Always;
        }
        if let Some(a) = v["globs"].as_array() {
            c.globs = a.iter().filter_map(|g| g.as_str()).map(str::trim).filter(|g| valid_glob(g)).take(MAX_GLOBS).map(str::to_string).collect();
        }
        if let Some(n) = v["maxLines"].as_u64().filter(|n| (1..=100_000).contains(n)) {
            c.max_lines = n as u32;
        }
        if let Some(n) = v["maxFiles"].as_u64().filter(|n| (1..=10_000).contains(n)) {
            c.max_files = n as u32;
        }
        c
    }

    pub fn to_value(&self) -> Value {
        let mut panes: Vec<(&String, &Level)> = self.panes.iter().collect();
        panes.sort_by(|a, b| a.0.cmp(b.0));
        let panes: serde_json::Map<String, Value> = panes.into_iter().map(|(k, l)| (k.clone(), Value::String(l.as_str().into()))).collect();
        json!({
            "panes": panes,
            "trigger": if self.trigger == Trigger::Always { "always" } else { "risk" },
            "globs": self.globs,
            "maxLines": self.max_lines,
            "maxFiles": self.max_files,
        })
    }

    pub fn level_of(&self, pane: &str) -> Level {
        self.panes.get(pane).copied().unwrap_or(Level::Off)
    }
}

/// Reads `<si>/config.json`. Missing or broken = the defaults with no pane in the mode (everything allowed).
pub fn read_config(si_dir: &Path) -> Config {
    std::fs::read_to_string(si_dir.join(CONFIG_NAME))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .map(|v| Config::from_value(&v))
        .unwrap_or_default()
}

/// Writes the sanitized config (atomic, only if it changed).
pub fn write_config(si_dir: &Path, cfg: &Config) -> Result<(), String> {
    std::fs::create_dir_all(si_dir).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(&cfg.to_value()).unwrap_or_default() + "\n";
    crate::quota::write_if_changed(&si_dir.join(CONFIG_NAME), &text).map(|_| ())
}

// ---------- globs ----------

/// `*` = anything but `/`, `**` = anything, `?` = one character but `/`. Both sides already lowercase with `/`.
fn glob_match(pat: &[u8], text: &[u8]) -> bool {
    match pat.first() {
        None => text.is_empty(),
        Some(b'*') => {
            if pat.get(1) == Some(&b'*') {
                // `**/` also matches nothing ("**/net/**" matches "net/x").
                let rest = &pat[2..];
                if rest.strip_prefix(b"/").is_some_and(|r| glob_match(r, text)) {
                    return true;
                }
                (0..=text.len()).any(|i| glob_match(rest, &text[i..]))
            } else {
                let rest = &pat[1..];
                let mut i = 0;
                loop {
                    if glob_match(rest, &text[i..]) {
                        return true;
                    }
                    if i >= text.len() || text[i] == b'/' {
                        return false;
                    }
                    i += 1;
                }
            }
        }
        Some(b'?') => !text.is_empty() && text[0] != b'/' && glob_match(&pat[1..], &text[1..]),
        Some(c) => text.first() == Some(c) && glob_match(&pat[1..], &text[1..]),
    }
}

fn norm_path(p: &str) -> String {
    p.replace('\\', "/").to_lowercase()
}

/// The first sensitive glob this path matches.
pub fn sensitive_glob<'a>(path: &str, globs: &'a [String]) -> Option<&'a str> {
    let p = norm_path(path);
    globs.iter().map(String::as_str).find(|g| glob_match(norm_path(g).as_bytes(), p.as_bytes()))
}

// ---------- the turn, from the transcript ----------

/// A Second Opinion call of the turn (dry runs are not consults).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConsultCall {
    pub panel: bool,
    pub follow_up: bool,
    pub cross: bool,
    pub rounds: u32,
    /// The advisor did not get the agent's narrative (`context: "blind"` / `"fresh"`, or `include_session: false`),
    /// asked for by the agent OR picked by Second Opinion on its own: the answer's `[context_used=…]` tag says so.
    pub cold: bool,
}

/// Second Opinion states the context it really used in a fixed tag on the FIRST line of the answer:
/// `[context_used=continue|fresh|blind(+blind_one) by=agent|default]`. `Some(true)` = at least one advisor answered
/// without the session thread. Only the first line is read: the rest is the advisor's text, which is untrusted.
pub fn context_used_cold(result: &str) -> Option<bool> {
    let first = result.lines().next()?;
    let first = first.get(..first.char_indices().nth(2000).map_or(first.len(), |(i, _)| i))?;
    let at = first.find("[context_used=")?;
    let tag = &first[at + "[context_used=".len()..];
    let tag = &tag[..tag.find(']')?];
    let (mode, by) = tag.split_once(" by=")?;
    if !matches!(by, "agent" | "default") {
        return None;
    }
    match mode {
        "continue" => Some(false),
        "fresh" | "blind" | "continue+blind_one" | "fresh+blind_one" | "blind+blind_one" => Some(true),
        _ => None,
    }
}

/// `mcp__<…second-opinion>__ask` / `__ask_panel`: the consult it makes, if it really sends something.
pub fn consult_of(name: &str, input: &Value) -> Option<ConsultCall> {
    let (server, tool) = name.strip_prefix("mcp__")?.rsplit_once("__")?;
    if !(server.ends_with(crate::second_opinion::MCP_NAME) || server.ends_with("second_opinion")) || input["dry_run"].as_bool() == Some(true) {
        return None;
    }
    let panel = match tool {
        "ask" => false,
        "ask_panel" => true,
        _ => return None,
    };
    let context = input["context"].as_str().unwrap_or("");
    Some(ConsultCall {
        panel,
        follow_up: input["follow_up"].as_str().is_some_and(|s| !s.trim().is_empty()),
        cross: input["cross"].as_bool() == Some(true),
        rounds: input["rounds"].as_u64().unwrap_or(0).min(9) as u32,
        cold: context == "blind" || context == "fresh" || input["include_session"].as_bool() == Some(false),
    })
}

/// Does this shell command look like a test or a build? (only these count for "failed twice in a row").
fn is_test_or_build(cmd: &str) -> bool {
    const WORDS: &[&str] = &["test", "build", "clippy", "check", "lint", "tsc", "make", "compile", "godot", "msbuild", "gradle", "ctest"];
    let c = cmd.to_lowercase();
    WORDS.iter().any(|w| c.contains(w))
}

/// Same command = same text up to the first pipe or redirection, spaces collapsed.
fn command_key(cmd: &str) -> String {
    let cut = cmd.find(['|', '>']).unwrap_or(cmd.len());
    let mut head = &cmd[..cut];
    // "… 2>&1": the descriptor number belongs to the redirection.
    if cmd[cut..].starts_with('>') && head.ends_with(|c: char| c.is_ascii_digit()) && head[..head.len() - 1].ends_with(char::is_whitespace) {
        head = &head[..head.len() - 1];
    }
    head.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase().chars().take(160).collect()
}

fn count_lines(s: &str) -> u32 {
    if s.is_empty() {
        0
    } else {
        s.lines().count().min(1_000_000) as u32
    }
}

/// What the current turn did, as far as the hooks and the indicator care. Fed line by line; a new user prompt resets it
/// (the session counter stays).
#[derive(Debug, Clone, Default)]
pub struct Turn {
    pub prompt_id: Option<String>,
    /// Files changed with Edit / Write / MultiEdit / NotebookEdit (each once).
    pub files: Vec<String>,
    /// Lines written or replaced by those edits.
    pub lines: u32,
    /// Agents / tasks / workflows launched (read-only kinds apart).
    pub agents: u32,
    /// Tool calls that are not reads.
    pub work_calls: u32,
    pub consults: Vec<ConsultCall>,
    /// The Stop hook already blocked in this turn.
    pub stop_blocked: bool,
    /// The launch hook already denied in this turn.
    pub launch_denied: bool,
    /// A test or build command that failed twice in a row.
    pub failed_twice: Option<String>,
    /// The last answered consult asked the agent for something and no follow-up went out since.
    pub needs_input: bool,
    /// Consults seen in everything fed (not reset by a new turn).
    pub session_consults: u32,
    runs: HashMap<String, String>,
    streak: HashMap<String, u32>,
    /// Consult calls without a result yet: tool_use id -> index in `consults`.
    pending_consults: HashMap<String, usize>,
    /// Launch calls (Agent / Task / Workflow) without a result yet.
    pending_launches: HashSet<String>,
}

const EDIT_TOOLS: &[&str] = &["Edit", "Write", "MultiEdit", "NotebookEdit"];
const LAUNCH_TOOLS: &[&str] = &["Agent", "Task", "Workflow"];
const SHELL_TOOLS: &[&str] = &["Bash", "PowerShell"];
const READ_TOOLS: &[&str] = &["Read", "Grep", "Glob", "WebFetch", "WebSearch", "ToolSearch", "TodoWrite", "TaskOutput", "BashOutput", "Skill", "LS", "NotebookRead"];

/// Is launching this a risk signal? (read-only subagent kinds are not).
pub fn is_work_launch(tool: &str, input: &Value) -> bool {
    if !LAUNCH_TOOLS.contains(&tool) {
        return false;
    }
    let kind = input["subagent_type"].as_str().unwrap_or("").to_lowercase();
    !READ_ONLY_AGENTS.contains(&kind.as_str())
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .filter_map(|it| it["text"].as_str().or_else(|| it["content"].as_str()))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

impl Turn {
    fn new_turn(&mut self, prompt_id: Option<String>) {
        *self = Turn { prompt_id, session_consults: self.session_consults, ..Default::default() };
    }

    fn add_file(&mut self, input: &Value) {
        let p = input["file_path"].as_str().or_else(|| input["notebook_path"].as_str()).unwrap_or("");
        if !p.is_empty() && !self.files.iter().any(|f| f.eq_ignore_ascii_case(p)) && self.files.len() < 2000 {
            self.files.push(p.to_string());
        }
    }

    fn tool_use(&mut self, name: &str, id: &str, input: &Value) {
        if let Some(c) = consult_of(name, input) {
            if c.follow_up {
                self.needs_input = false;
            }
            self.consults.push(c);
            self.session_consults += 1;
            if !id.is_empty() {
                self.pending_consults.insert(id.to_string(), self.consults.len() - 1);
            }
            return;
        }
        if READ_TOOLS.contains(&name) || name.starts_with("mcp__") {
            return;
        }
        self.work_calls += 1;
        if EDIT_TOOLS.contains(&name) {
            self.add_file(input);
            let n = match name {
                "Write" => count_lines(input["content"].as_str().unwrap_or("")),
                "MultiEdit" => input["edits"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|e| count_lines(e["old_string"].as_str().unwrap_or("")).max(count_lines(e["new_string"].as_str().unwrap_or(""))))
                    .sum(),
                "NotebookEdit" => count_lines(input["new_source"].as_str().unwrap_or("")),
                _ => count_lines(input["old_string"].as_str().unwrap_or("")).max(count_lines(input["new_string"].as_str().unwrap_or(""))),
            };
            self.lines = self.lines.saturating_add(n);
        } else if is_work_launch(name, input) {
            self.agents += 1;
            if !id.is_empty() {
                self.pending_launches.insert(id.to_string());
            }
        } else if SHELL_TOOLS.contains(&name) {
            let cmd = input["command"].as_str().unwrap_or("");
            if !id.is_empty() && is_test_or_build(cmd) {
                self.runs.insert(id.to_string(), command_key(cmd));
            }
        }
    }

    fn tool_result(&mut self, it: &Value) {
        let id = it["tool_use_id"].as_str().unwrap_or("");
        let failed = it["is_error"].as_bool() == Some(true);
        if let Some(key) = self.runs.remove(id) {
            if failed {
                let n = self.streak.entry(key.clone()).or_insert(0);
                *n += 1;
                if *n >= 2 && self.failed_twice.is_none() {
                    self.failed_twice = Some(key);
                }
            } else {
                self.streak.remove(&key);
            }
            return;
        }
        if let Some(i) = self.pending_consults.remove(id) {
            let text = text_of(&it["content"]);
            // Advisors end with this heading when they need something only the agent can get.
            self.needs_input = !failed && text.contains("What I need from the agent");
            // The context Second Opinion really used (its default may be fresh or blind without the agent asking).
            if !failed && context_used_cold(&text) == Some(true) {
                if let Some(c) = self.consults.get_mut(i) {
                    c.cold = true;
                }
            }
            return;
        }
        let text = text_of(&it["content"]);
        // Our own deny of a launch. Claude Code 2.1.339 gives the agent the bare reason as an error result (it starts
        // with the marker); older builds prefixed it with "PreToolUse:<tool> hook error".
        let ours = text.trim_start().starts_with(MARKER) || (text.contains(MARKER) && text.contains("PreToolUse"));
        if self.pending_launches.remove(id) && failed && ours || text.contains(MARKER) && text.contains("PreToolUse") {
            self.launch_denied = true;
        }
    }

    /// One parsed line of the transcript (lines of other kinds and of subagents are ignored).
    pub fn feed(&mut self, v: &Value) {
        if v["isSidechain"].as_bool() == Some(true) {
            return;
        }
        match v["type"].as_str() {
            Some("assistant") => {
                for it in v["message"]["content"].as_array().into_iter().flatten() {
                    if it["type"] == "tool_use" {
                        self.tool_use(it["name"].as_str().unwrap_or(""), it["id"].as_str().unwrap_or(""), &it["input"]);
                    }
                }
            }
            Some("user") => {
                let content = &v["message"]["content"];
                let results: Vec<&Value> = content.as_array().into_iter().flatten().filter(|it| it["type"] == "tool_result").collect();
                if !results.is_empty() {
                    for it in results {
                        self.tool_result(it);
                    }
                    return;
                }
                let meta = v["isMeta"].as_bool() == Some(true);
                if meta {
                    let text = text_of(content);
                    if text.contains(MARKER) && text.contains("Stop hook") {
                        self.stop_blocked = true;
                    }
                    return;
                }
                // A prompt: the user's, or a notice that wakes the agent up. Same `promptId` = same turn.
                // Without `promptId` (older Claude Code) every prompt starts a turn.
                match (v["promptId"].as_str(), self.prompt_id.as_deref()) {
                    (Some(p), Some(cur)) if p == cur => {}
                    (None, Some(_)) => {}
                    (p, _) => self.new_turn(p.map(str::to_string)),
                }
            }
            _ => {}
        }
    }

    /// Feeds the lines of a transcript (or its tail: the first line may be cut, a broken line is skipped).
    pub fn feed_text(&mut self, text: &str) {
        for line in text.lines() {
            // Only user and assistant lines matter; the huge request lines are not even deserialized.
            if !(line.contains(r#""type":"user""#) || line.contains(r#""type":"assistant""#)) {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(line) {
                self.feed(&v);
            }
        }
    }
}

// ---------- risk and requirement ----------

/// Why a consult is required in this turn.
#[derive(Debug, Clone, PartialEq)]
pub enum Reason {
    /// A changed file matches a sensitive glob (the path).
    Path(String),
    Diff { lines: u32, files: u32 },
    /// A test or build failed twice in a row (the command).
    Failures(String),
    Agents(u32),
    Long(u32),
    /// Trigger `always`: the turn changed files.
    Edits(u32),
}

impl Reason {
    pub fn code(&self) -> &'static str {
        match self {
            Reason::Path(_) => "path",
            Reason::Diff { .. } => "diff",
            Reason::Failures(_) => "failures",
            Reason::Agents(_) => "agents",
            Reason::Long(_) => "long",
            Reason::Edits(_) => "edits",
        }
    }
    /// Short detail for the indicator's tooltip.
    pub fn detail(&self) -> String {
        match self {
            Reason::Path(p) => p.clone(),
            Reason::Diff { lines, files } => format!("{lines} lines, {files} files"),
            Reason::Failures(c) => c.clone(),
            Reason::Agents(n) | Reason::Long(n) | Reason::Edits(n) => n.to_string(),
        }
    }
    /// The same, as a sentence for the agent.
    fn sentence(&self) -> String {
        match self {
            Reason::Path(p) => format!("it changed a sensitive path ({p})"),
            Reason::Diff { lines, files } => format!("it is a large change ({lines} lines in {files} files)"),
            Reason::Failures(c) => format!("the same test or build failed twice in a row (`{c}`)"),
            Reason::Agents(n) => format!("it launched agents or background work ({n})"),
            Reason::Long(n) => format!("it was long work ({n} tool calls that change or run things)"),
            Reason::Edits(n) => format!("it changed files ({n})"),
        }
    }
}

/// The first risk signal of the turn, most specific first. `None` = nothing that calls for a consult.
pub fn risk(turn: &Turn, cfg: &Config) -> Option<Reason> {
    if let Some(p) = turn.files.iter().find(|f| sensitive_glob(f, &cfg.globs).is_some()) {
        return Some(Reason::Path(p.replace('\\', "/")));
    }
    let files = turn.files.len() as u32;
    if turn.lines >= cfg.max_lines || files >= cfg.max_files {
        return Some(Reason::Diff { lines: turn.lines, files });
    }
    if let Some(c) = &turn.failed_twice {
        return Some(Reason::Failures(c.clone()));
    }
    if turn.agents > 0 {
        return Some(Reason::Agents(turn.agents));
    }
    if turn.work_calls >= LONG_WORK_CALLS {
        return Some(Reason::Long(turn.work_calls));
    }
    if cfg.trigger == Trigger::Always && files > 0 {
        return Some(Reason::Edits(files));
    }
    None
}

/// Did the turn's consults already meet the level? consult: any consult. debate: a panel (or a cross follow-up).
/// max: that, plus one advisor asked cold and an answer back (follow-up).
pub fn satisfied(level: Level, consults: &[ConsultCall]) -> bool {
    let any = !consults.is_empty();
    let panel = consults.iter().any(|c| c.panel || c.cross);
    match level {
        Level::Off => true,
        Level::Consult => any,
        Level::Debate => panel,
        Level::Max => panel && consults.iter().any(|c| c.cold) && consults.iter().any(|c| c.follow_up),
    }
}

/// What the level asks for: the minimum, in the agent's words (only `max` spells out the steps).
fn style(level: Level) -> &'static str {
    match level {
        Level::Off => "",
        Level::Consult => "Ask ONE Second Opinion advisor (tool `ask`) to review your conclusion and the files you touched. Whether to continue this session's thread or to ask cold is your call: ask cold when what the advisor already heard could bias it.",
        Level::Debate => "Put your conclusion and the files you touched to a Second Opinion PANEL (tool `ask_panel`) with one cross round (`rounds: 1`, or a `follow_up` with `cross: true`). Whether the panel continues this session's thread or starts cold is your call.",
        Level::Max => "Put your conclusion and the files you touched to a Second Opinion PANEL (tool `ask_panel`) with one cross round, and have at least one advisor consulted COLD: only the diff and the user's original request, none of your own narrative (`context: \"blind\"`, or `include_session: false` with the diff as files). Then answer EVERY objection with evidence (code, a test run, a measurement) in a `follow_up` before you finish.",
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    Allow,
    /// Stop hook: keep the agent working (reason for the agent).
    Block(String),
    /// PreToolUse hook: refuse the tool call (reason for the agent).
    Deny(String),
    /// UserPromptSubmit hook: one line of context.
    Context(String),
}

/// The hook's answer. `input` = the JSON Claude Code passes on stdin; `turn` = the current turn from the transcript.
pub fn decide(input: &Value, level: Level, cfg: &Config, turn: &Turn) -> Decision {
    if level == Level::Off {
        return Decision::Allow;
    }
    // Inside a subagent nothing is enforced: its transcript is not the one read here.
    if input["agent_id"].as_str().is_some_and(|s| !s.is_empty()) {
        return Decision::Allow;
    }
    match input["hook_event_name"].as_str() {
        Some("UserPromptSubmit") => {
            let when = if cfg.trigger == Trigger::Always {
                "a turn changes files, launches agents or is long work".to_string()
            } else {
                format!(
                    "a turn shows risk (sensitive paths, a change of {}+ lines or {}+ files, the same test or build failing twice, launching agents, long work)",
                    cfg.max_lines, cfg.max_files
                )
            };
            Decision::Context(format!(
                "{MARKER} Super Intelligence mode is on for this terminal at level \"{}\". When {when}, a Second Opinion consult is expected before the turn ends, and the plan is expected to be consulted before agents are launched; a hook checks it once per turn. Trivial turns need nothing.",
                level.as_str()
            ))
        }
        Some("Stop") => {
            if input["stop_hook_active"].as_bool() == Some(true) || turn.stop_blocked {
                return Decision::Allow; // never twice in a turn
            }
            let Some(reason) = risk(turn, cfg) else { return Decision::Allow };
            if satisfied(level, &turn.consults) {
                return Decision::Allow;
            }
            let had = if turn.consults.is_empty() { "no Second Opinion consult happened" } else { "the Second Opinion consults so far do not meet this level" };
            Decision::Block(format!(
                "{MARKER} Super Intelligence mode (level \"{}\"): this turn needs a second opinion because {}, and {had}. {} Then finish. This check runs once per turn; if Second Opinion is unavailable, say so and finish.",
                level.as_str(),
                reason.sentence(),
                style(level)
            ))
        }
        Some("PreToolUse") => {
            let tool = input["tool_name"].as_str().unwrap_or("");
            if !is_work_launch(tool, &input["tool_input"]) || turn.launch_denied || !turn.consults.is_empty() {
                return Decision::Allow;
            }
            Decision::Deny(format!(
                "{MARKER} Super Intelligence mode (level \"{}\"): consult the PLAN before launching work. {} Ask about the plan (what you will launch and why), then launch again. This check runs once per turn; if Second Opinion is unavailable, say so and launch again.",
                level.as_str(),
                match level {
                    Level::Consult => "One Second Opinion advisor (tool `ask`) is enough.",
                    _ => "Use a Second Opinion panel (tool `ask_panel`) with one cross round.",
                }
            ))
        }
        _ => Decision::Allow,
    }
}

/// What the hook prints on stdout (nothing = allow).
pub fn render(d: &Decision) -> Option<String> {
    let v = match d {
        Decision::Allow => return None,
        Decision::Block(r) => json!({ "decision": "block", "reason": r }),
        Decision::Deny(r) => json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": r } }),
        Decision::Context(t) => json!({ "hookSpecificOutput": { "hookEventName": "UserPromptSubmit", "additionalContext": t } }),
    };
    Some(v.to_string())
}

// ---------- the hook process ----------

pub fn is_hook_invocation(args: &[String]) -> bool {
    args.get(1).map(String::as_str) == Some(HOOK_FLAG)
}

fn read_tail(path: &Path, max: u64) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(max);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::with_capacity((len - start) as usize);
    f.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    // A cut first line is not JSON: it is skipped by the parser.
    Some(text)
}

/// The decision for one hook call, reading the config and the transcript. Pure but for those two reads.
pub fn hook_decision(si_dir: &Path, pane: Option<&str>, stdin: &str) -> (Decision, Level) {
    let Some(pane) = pane.filter(|p| valid_pane_id(p)) else { return (Decision::Allow, Level::Off) };
    let cfg = read_config(si_dir);
    let level = cfg.level_of(pane);
    if level == Level::Off {
        return (Decision::Allow, level);
    }
    let Ok(input) = serde_json::from_str::<Value>(stdin) else { return (Decision::Allow, level) };
    let mut turn = Turn::default();
    if input["hook_event_name"].as_str() != Some("UserPromptSubmit") {
        // No transcript (or unreadable): the turn looks empty, so nothing is required.
        if let Some(text) = input["transcript_path"].as_str().and_then(|p| read_tail(Path::new(p), HOOK_TAIL_BYTES)) {
            turn.feed_text(&text);
        }
    }
    (decide(&input, level, &cfg, &turn), level)
}

/// Entry point for the adapters of other agents (`agent_hook.rs`): a Claude-Code-shaped hook input in, the
/// Claude-Code-shaped hook output out (`None` = say nothing). `dir` = the folder `--si-hook` takes; the pane comes
/// from `ORCHESTRA_PANE`, as in [`run_hook`].
pub fn hook_decide(input: &Value, dir: &Path) -> Option<Value> {
    let pane = std::env::var(PANE_ENV).ok();
    let (d, _) = hook_decision(dir, pane.as_deref(), &input.to_string());
    serde_json::from_str(&render(&d)?).ok()
}

fn log_line(si_dir: &Path, line: &str) {
    let f = si_dir.join(LOG_NAME);
    if std::fs::metadata(&f).map(|m| m.len() > LOG_MAX).unwrap_or(false) {
        let _ = std::fs::remove_file(&f);
    }
    if let Ok(mut h) = std::fs::OpenOptions::new().create(true).append(true).open(&f) {
        let _ = writeln!(h, "{line}");
    }
}

/// `orchestra.exe --si-hook <si dir>`: reads the hook JSON on stdin, prints the decision and exits 0. Always 0:
/// any failure (panic included) allows.
pub fn run_hook(args: &[String]) -> i32 {
    let started = std::time::Instant::now();
    let _ = std::panic::catch_unwind(|| {
        let Some(si_dir) = args.get(2).map(PathBuf::from) else { return };
        let mut stdin = String::new();
        if std::io::stdin().take(8 * 1024 * 1024).read_to_string(&mut stdin).is_err() {
            return;
        }
        let pane = std::env::var(PANE_ENV).ok();
        let (d, level) = hook_decision(&si_dir, pane.as_deref(), &stdin);
        if let Some(out) = render(&d) {
            let _ = std::io::stdout().write_all(out.as_bytes());
            let _ = std::io::stdout().flush();
        }
        if level != Level::Off {
            let event = serde_json::from_str::<Value>(&stdin).ok().and_then(|v| v["hook_event_name"].as_str().map(str::to_string)).unwrap_or_default();
            let what = match &d {
                Decision::Allow => "allow",
                Decision::Block(_) => "block",
                Decision::Deny(_) => "deny",
                Decision::Context(_) => "context",
            };
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            log_line(&si_dir, &json!({ "t": t, "pane": pane, "level": level.as_str(), "event": event, "decision": what, "ms": started.elapsed().as_millis() as u64 }).to_string());
        }
    });
    0
}

// ---------- settings file with the hooks ----------

/// The `hooks` block: Orchestra's exe in exec form (no shell), with a short timeout.
pub fn hooks_json(exe: &Path, si_dir: &Path) -> Value {
    let cmd = exe.to_string_lossy().replace('\\', "/");
    let dir = si_dir.to_string_lossy().replace('\\', "/");
    let hook = json!({ "type": "command", "command": cmd, "args": [HOOK_FLAG, dir], "timeout": 10 });
    json!({
        "Stop": [{ "hooks": [hook] }],
        "UserPromptSubmit": [{ "hooks": [hook] }],
        "PreToolUse": [{ "matcher": "Agent|Task|Workflow", "hooks": [hook] }],
    })
}

fn is_ours(entry: &Value) -> bool {
    entry["hooks"].as_array().is_some_and(|h| h.iter().any(|x| x["args"].as_array().is_some_and(|a| a.iter().any(|s| s.as_str() == Some(HOOK_FLAG)))))
}

/// Adds the mode's hooks to a settings JSON. Hooks of others in the same file (guard rules, receipts) are KEPT: only
/// the entries that run `--si-hook` are rebuilt, at the end of each event's list, so calling it twice changes nothing.
pub fn apply_hooks(settings: &mut Value, exe: &Path, si_dir: &Path) {
    if !settings.is_object() {
        *settings = json!({});
    }
    let mut hooks = settings.get("hooks").filter(|h| h.is_object()).cloned().unwrap_or_else(|| json!({}));
    let map = hooks.as_object_mut().expect("object");
    for list in map.values_mut() {
        if let Some(a) = list.as_array_mut() {
            a.retain(|e| !is_ours(e));
        }
    }
    if let Value::Object(mine) = hooks_json(exe, si_dir) {
        for (event, entries) in mine {
            let slot = map.entry(event).or_insert_with(|| json!([]));
            if !slot.is_array() {
                *slot = json!([]);
            }
            if let (Some(a), Value::Array(e)) = (slot.as_array_mut(), entries) {
                a.extend(e);
            }
        }
    }
    settings["hooks"] = hooks;
}

/// Content of the settings file with the hooks: `base` (may be empty; may already carry other hooks) plus ours.
pub fn settings_with_hooks(base: &str, exe: &Path, si_dir: &Path) -> String {
    let mut v: Value = serde_json::from_str(base).ok().filter(Value::is_object).unwrap_or_else(|| json!({}));
    apply_hooks(&mut v, exe, si_dir);
    serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
}

pub const SETTINGS_NAME: &str = "orchestra-settings-si.json";
pub const SETTINGS_PLAIN_NAME: &str = "orchestra-settings-si-plain.json";

/// Writes `<bin>/orchestra-settings-si.json` (with the statusline wrapper) or `…-si-plain.json` (hooks only) and
/// returns its path. Both also carry the guard hooks (rules, receipts) that are on: a pane takes ONE `--settings` file. The usual `orchestra-settings.json` is left as it is: launching without the mode keeps using it.
pub fn prepare_in(bin_dir: &Path, si_dir: &Path, exe: &Path, statusline: bool, skip_bypass_prompt: bool) -> Result<PathBuf, String> {
    std::fs::create_dir_all(si_dir).map_err(|e| e.to_string())?;
    let (name, base) = if statusline {
        let usual = crate::quota::prepare_in(bin_dir, skip_bypass_prompt)?;
        (SETTINGS_NAME, std::fs::read_to_string(usual).map_err(|e| e.to_string())?)
    } else {
        std::fs::create_dir_all(bin_dir).map_err(|e| e.to_string())?;
        let base = if skip_bypass_prompt { json!({ "skipDangerousModePermissionPrompt": true }) } else { json!({}) };
        (SETTINGS_PLAIN_NAME, base.to_string())
    };
    // One writer for every settings file of Orchestra (quota.rs): the guard hooks (rules, receipts) first, ours after.
    let path = bin_dir.join(name);
    crate::quota::write_settings(&path, base, bin_dir, Some((exe, si_dir)))?;
    Ok(path)
}

/// Removes the settings files with hooks (the mode was turned off everywhere). Sessions already running keep the
/// hooks they loaded, which allow everything once no pane has a level.
pub fn remove_in(bin_dir: &Path) {
    for n in [SETTINGS_NAME, SETTINGS_PLAIN_NAME] {
        let _ = std::fs::remove_file(bin_dir.join(n));
    }
}

// ---------- what the UI shows ----------

/// The mode line of a pane (second line of the indicator, agent tree row).
#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SiInfo {
    pub level: String,
    /// Consults in this turn / in the session.
    pub turn: u32,
    pub session: u32,
    /// "idle" (nothing calls for a consult) | "due" (a risk signal and no consult yet) | "blocked" (the hook already
    /// asked) | "pending" (an advisor asked for something and got no answer yet) | "ok" (consulted).
    pub state: String,
    /// Why a consult is required: "path" | "diff" | "failures" | "agents" | "long" | "edits".
    pub reason: Option<String>,
    pub reason_detail: Option<String>,
}

pub fn info_of(level: Level, cfg: &Config, turn: &Turn, live_calls: u32) -> SiInfo {
    let reason = risk(turn, cfg);
    let done = satisfied(level, &turn.consults);
    let state = if turn.needs_input {
        "pending"
    } else if reason.is_some() && !done {
        if turn.stop_blocked || turn.launch_denied {
            "blocked"
        } else {
            "due"
        }
    } else if !turn.consults.is_empty() {
        "ok"
    } else {
        "idle"
    };
    SiInfo {
        level: level.as_str().into(),
        turn: turn.consults.len() as u32,
        session: turn.session_consults.max(live_calls),
        state: state.into(),
        reason_detail: reason.as_ref().map(|r| r.detail().chars().take(200).collect()),
        reason: reason.map(|r| r.code().to_string()),
    }
}

/// Second Opinion calls of a session according to its live files (`<data>/live/<session>/<ms>-<alias>.jsonl`): one per
/// distinct `ms`. Covers the whole session even when the transcript tail does not.
fn live_calls(so_data: &Path, session: &str) -> u32 {
    if !crate::so_live::valid_key(session) {
        return 0;
    }
    let Ok(rd) = std::fs::read_dir(so_data.join("live").join(session)) else { return 0 };
    let ms: HashSet<u64> = rd.flatten().filter_map(|e| crate::so_live::parse_file_name(&e.file_name().to_string_lossy()).map(|(ms, _)| ms)).collect();
    ms.len().min(9999) as u32
}

/// For the agent scan: the mode line of this pane, or `None` when the pane is not in the mode.
pub fn pane_info(base: &Path, pane: &str, session: Option<&str>, turn: &Turn) -> Option<SiInfo> {
    let cfg = read_config(&base.join("si"));
    let level = cfg.level_of(pane);
    if level == Level::Off {
        return None;
    }
    let live = session.map(|s| live_calls(&crate::second_opinion::paths(base).data, s)).unwrap_or(0);
    Some(info_of(level, &cfg, turn, live))
}

/// Best Google quota left among the Second Opinion accounts, from the cache the addon keeps (`quota.json`):
/// per account the lowest bucket, then the best account (the addon rotates). `None` = nothing known or stale.
pub fn google_quota_left(quota_json: &str, now_ms: u64) -> Option<f64> {
    const FRESH_MS: u64 = 6 * 3600 * 1000;
    let v: Value = serde_json::from_str(quota_json).ok()?;
    v.as_object()?
        .iter()
        .filter(|(k, e)| k.starts_with("agy:") && e["t"].as_u64().is_some_and(|t| now_ms.saturating_sub(t) < FRESH_MS))
        .filter_map(|(_, e)| e["buckets"].as_object()?.values().filter_map(|b| b["f"].as_f64()).min_by(|a, b| a.total_cmp(b)))
        .max_by(|a, b| a.total_cmp(b))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Prepared {
    pub settings_path: String,
}

/// Prepares the settings file with the hooks and returns its path (for `--settings`).
#[tauri::command]
pub fn si_prepare(app: tauri::AppHandle, statusline: bool, skip_bypass_prompt: Option<bool>) -> Result<Prepared, String> {
    let base = crate::store::base_dir(&app)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let p = prepare_in(&base.join("bin"), &base.join("si"), &exe, statusline, skip_bypass_prompt.unwrap_or(false))?;
    Ok(Prepared { settings_path: p.to_string_lossy().into_owned() })
}

/// The mode was turned off: removes the settings files with hooks.
#[tauri::command]
pub fn si_remove(app: tauri::AppHandle) -> Result<(), String> {
    remove_in(&crate::store::base_dir(&app)?.join("bin"));
    Ok(())
}

/// Saves the levels per pane and the trigger rules (sanitized) where the hooks read them.
#[tauri::command]
pub fn si_sync(app: tauri::AppHandle, config: Value) -> Result<(), String> {
    write_config(&crate::store::base_dir(&app)?.join("si"), &Config::from_value(&config))
}

/// Fraction (0-1) of Google quota left for Second Opinion, if known.
#[tauri::command]
pub fn si_quota(app: tauri::AppHandle) -> Option<f64> {
    let base = crate::store::base_dir(&app).ok()?;
    let text = std::fs::read_to_string(crate::second_opinion::paths(&base).data.join("quota.json")).ok()?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64;
    google_quota_left(&text, now)
}

#[cfg(test)]
#[path = "si_mode_tests.rs"]
mod tests;
