//! "Super Intelligence" mode: Second Opinion consults that are ENFORCED (Claude Code hooks) and VISIBLE (pane line).
//!
//! - Level per pane (`off` / `consult` / `debate` / `max`) and the trigger rules live in `<data>/si/config.json`,
//!   written by the UI (`si_sync`). A pane is known to the hook by the `ORCHESTRA_PANE` variable Orchestra sets.
//! - The hooks are Orchestra's own exe (`orchestra.exe --si-hook <data>/si`), wired in a settings file of Orchestra's
//!   (`<data>/bin/orchestra-settings-si*.json`) that is passed with `--settings` only to the Claudes Orchestra launches.
//!   The user's settings files are never touched; without the mode the usual settings file (no hooks) is used.
//! - The decision is a pure function over the transcript lines of the turn + the config ([`Turn::feed`], [`decide`]).
//!   Everything fails OPEN: a missing or odd transcript, config or input never blocks a session.
//! - The level cannot be met as a formality. A consult counts only if it ANSWERED (an error result, or an answer that
//!   says nobody answered, is not a consult) in an assistant message AFTER the last code change of the turn (edits,
//!   shell writes, a subagent that came back with edits); cold means BLIND; a debate needs answers from two model
//!   families. What cannot be shown from the transcript does not count ([`standing`]).
//! - When the hook lets a turn or a launch go without the level being met (it holds only once per turn), that is said:
//!   "unvalidated" in the hook log and in `<data>/si/unvalidated/<pane>.json`, which the indicator shows until a
//!   consult answers ([`Mark`]).
//! - [`hook_decide`] is the entry point for every agent's hooks: hook input and output in Claude Code's shape.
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
/// Folder under `<data>/si` with one file per pane the hook let go without the level being met.
const MARK_DIR: &str = "unvalidated";
const LOG_MAX: u64 = 256 * 1024;
/// How much of the end of the transcript a hook reads (a turn longer than this is judged on its last part).
const HOOK_TAIL_BYTES: u64 = 4 * 1024 * 1024;
/// Tool calls that are not reads (shell, edits…) in one turn that count as "long work".
pub const LONG_WORK_CALLS: u32 = 25;
/// Subagent types that only read or look things up: launching them is not a risk signal (`statusline-setup` is not
/// one: it has Edit).
const READ_ONLY_AGENTS: &[&str] = &["explore", "web-fetch", "claude-code-guide"];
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

const TAG: &str = "[context_used=";
/// Per turn: consults, subagent returns, receipts and edits of notes that are followed one by one.
const MAX_TRACKED: usize = 400;

/// The context Second Opinion says it really used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextMode {
    /// The session's thread went on: the advisor has the agent's own account of things.
    Continue,
    /// A new thread. Not blind.
    Fresh,
    /// No transcript at all: the diff and the question.
    Blind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextUsed {
    pub mode: ContextMode,
    /// `+blind_one`: one member of the panel was asked blind.
    pub blind_one: bool,
}

/// The counters Second Opinion states right after the tag: who really answered in this call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    /// Distinct model families among the members that answered.
    pub families: u32,
    pub answered: u32,
    pub failed: u32,
    pub cross: u32,
    pub truncated: u32,
    /// `avail=`: model families usable right now. `None` = not said (an older Second Opinion).
    pub avail: Option<u32>,
    /// `delta=`: files a blind advisor that answered really got (0 = none). `None` = not said.
    pub delta: Option<u32>,
}

/// What came back from a consult.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Answer {
    /// An error result, or an answer that says nobody answered (`answered=0`): not a consult.
    pub failed: bool,
    pub context: Option<ContextUsed>,
    /// `None` = the answer does not say (an older Second Opinion): nothing about families can be shown.
    pub counts: Option<Counts>,
}

/// ` families=2 answered=2 failed=0 cross=0 truncated=0`: a run of ` key=digits` that starts right where the tag ends.
/// Anything else ends the run, so nothing further along the line can supply a counter.
fn counts_after(tail: &str) -> Option<Counts> {
    let mut c = Counts::default();
    let (mut families, mut answered, mut failed) = (false, false, false);
    let mut rest = tail;
    while let Some(r) = rest.strip_prefix(' ') {
        let word = &r[..r.find(' ').unwrap_or(r.len())];
        let Some((key, val)) = word.split_once('=') else { break };
        // The run may close the parenthesis the tag sits in.
        let digits = val.trim_end_matches([')', ',', '.', ';']);
        if digits.is_empty() || digits.len() > 6 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            break;
        }
        let n: u32 = digits.parse().unwrap_or(0);
        match key {
            "families" => (c.families, families) = (n, true),
            "answered" => (c.answered, answered) = (n, true),
            "failed" => (c.failed, failed) = (n, true),
            "cross" => c.cross = n,
            "truncated" => c.truncated = n,
            "avail" => c.avail = Some(n),
            "delta" => c.delta = Some(n),
            _ => break,
        }
        if digits.len() != val.len() {
            break;
        }
        rest = &r[word.len()..];
    }
    (families && answered && failed).then_some(c)
}

/// Second Opinion states what it really did in a fixed tag on the FIRST line of the answer, with the counters right
/// after it: `[context_used=continue|fresh|blind(+blind_one) by=agent|default] families=<n> answered=<n> failed=<n>
/// cross=<0|1> truncated=<0|1>`. Only the first line is read: the rest is the advisor's text, which is untrusted.
pub fn answer_head(result: &str) -> (Option<ContextUsed>, Option<Counts>) {
    let none = (None, None);
    let Some(first) = result.lines().next() else { return none };
    let first = &first[..first.char_indices().nth(2000).map_or(first.len(), |(i, _)| i)];
    let Some(at) = first.find(TAG) else { return none };
    let rest = &first[at + TAG.len()..];
    let Some(end) = rest.find(']') else { return none };
    let Some((mode, by)) = rest[..end].split_once(" by=") else { return none };
    if !matches!(by, "agent" | "default") {
        return none;
    }
    let (mode, blind_one) = match mode.strip_suffix("+blind_one") {
        Some(m) => (m, true),
        None => (mode, false),
    };
    let mode = match mode {
        "continue" => ContextMode::Continue,
        "fresh" => ContextMode::Fresh,
        "blind" => ContextMode::Blind,
        _ => return none,
    };
    (Some(ContextUsed { mode, blind_one }), counts_after(&rest[end + 1..]))
}

/// `Some(true)` = the tag says an advisor was asked BLIND (the whole call, or one member of the panel). A fresh thread
/// is not blind. `None` = no tag. Whether that advisor answered is for [`ConsultCall::is_cold`] to say. (The hook
/// reads the tag through [`answer_head`]; this view of it is what the tests of the tag pin.)
#[cfg(test)]
pub fn context_used_cold(result: &str) -> Option<bool> {
    answer_head(result).0.map(|c| c.mode == ContextMode::Blind || c.blind_one)
}

/// A Second Opinion call of the turn (dry runs are not consults).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConsultCall {
    pub panel: bool,
    pub follow_up: bool,
    pub cross: bool,
    pub rounds: u32,
    /// The agent asked for it blind (`context: "blind"`). What counts is what the answer says ([`Answer::context`]);
    /// this is all there is when the answer carries no tag (an older Second Opinion).
    pub cold: bool,
    /// The agent chose the models itself (`models` / `model`) instead of leaving the choice to Second Opinion.
    pub picked: bool,
    /// Which assistant message made the call (their order in the transcript): "after the last edit" is measured in it.
    pub at: u32,
    /// What came back. `None` = no result yet: a call without an answer is not a consult.
    pub answer: Option<Answer>,
    /// The tool_use id of the call (its work-tree snapshot is kept under it).
    pub id: String,
}

impl ConsultCall {
    /// A result came back, without error, and it does not say that nobody answered.
    pub fn answered(&self) -> bool {
        self.answer.as_ref().is_some_and(|a| !a.failed)
    }

    fn counts(&self) -> Option<Counts> {
        self.answer.as_ref().filter(|a| !a.failed).and_then(|a| a.counts)
    }

    /// An advisor that answered had none of the agent's narrative: the answer says blind (one blind member of a panel
    /// counts only when every member answered, or the blind one may be the one that did not). Without a tag, what the
    /// agent asked for. A follow-up continues a thread: never cold. `fresh` and `include_session: false` never count.
    pub fn is_cold(&self) -> bool {
        let Some(a) = self.answer.as_ref().filter(|a| !a.failed) else { return false };
        if self.follow_up {
            return false;
        }
        match a.context {
            Some(c) => c.mode == ContextMode::Blind || (c.blind_one && a.counts.is_some_and(|k| k.failed == 0)),
            None => self.cold,
        }
    }

    /// [`Self::is_cold`] for a turn: when the turn changed code, a blind advisor that got NO file (`delta=0`) reviewed
    /// nothing and is not cold. Without the `delta` counter, what the tag says stands.
    pub fn is_cold_in(&self, code_changed: bool) -> bool {
        self.is_cold() && !(code_changed && self.empty_blind())
    }

    /// Blind, and the answer says the advisor got no file to look at (`delta=0`).
    fn empty_blind(&self) -> bool {
        self.answer.as_ref().is_some_and(|a| a.context.is_some_and(|c| c.mode == ContextMode::Blind || c.blind_one)) && self.counts().and_then(|k| k.delta) == Some(0)
    }

    /// One model family is all there is: the answer says so (`avail=1`, a panel that one family answered); without
    /// that counter, Second Opinion's own panel (the agent did not pick the models), nobody failed, one family.
    fn alone(&self) -> bool {
        match self.counts() {
            Some(k) if k.avail.is_some() => self.panel && k.families == 1 && k.avail == Some(1),
            k => self.panel && !self.picked && k.is_some_and(|k| k.families == 1 && k.failed == 0),
        }
    }

    /// This consult shows by itself that one family is all there is (a follow-up goes to whoever is in the thread:
    /// only its `avail=` says what is available).
    fn shows_alone(&self) -> bool {
        self.alone() && (!self.follow_up || self.counts().is_some_and(|k| k.avail.is_some()))
    }
}

fn names_given(v: &Value) -> bool {
    match v {
        Value::String(s) => !s.trim().is_empty(),
        Value::Array(a) => a.iter().any(|s| s.as_str().is_some_and(|s| !s.trim().is_empty())),
        _ => false,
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
    Some(ConsultCall {
        panel,
        follow_up: input["follow_up"].as_str().is_some_and(|s| !s.trim().is_empty()),
        cross: input["cross"].as_bool() == Some(true),
        rounds: input["rounds"].as_u64().unwrap_or(0).min(9) as u32,
        cold: input["context"].as_str() == Some("blind"),
        picked: names_given(&input[if panel { "models" } else { "model" }]),
        at: 0,
        answer: None,
        id: String::new(),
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

/// Notes and state files are not code: the one rule of the subagent receipts (`receipt::is_code_file`).
fn is_note(path: &str) -> bool {
    !crate::receipt::is_code_file(path, &[])
}

/// What changed the code last (for the words the agent gets).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Edit,
    Shell,
    Subagent,
}

/// What the return of a subagent says about the code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// Its receipt says `UNVALIDATED risky-edits`.
    Risky,
    Edited,
    /// Shown to have changed no code.
    Clean,
    /// Nothing says either way: taken as a change (what cannot be shown does not count).
    Unknown,
}

/// An edit whose result has not been read yet.
#[derive(Debug, Clone)]
struct PendingEdit {
    path: String,
    lines: u32,
    at: u32,
    note: bool,
}

/// A foreground subagent that came back.
#[derive(Debug, Clone)]
struct Return {
    at: u32,
    agent: Option<String>,
    /// What Claude Code itself says it used (`toolUseResult`).
    stats: Verdict,
}

/// A subagent receipt (Orchestra's own hook added it to the context).
#[derive(Debug, Clone)]
struct ReceiptSeen {
    at: u32,
    agent: String,
    verdict: Verdict,
}

const RECEIPT_HEAD: &str = "[Orchestra receipt for subagent ";

/// `<n> code file(s)…` at the very start of `s`.
fn leading_code_files(s: &str) -> Option<u32> {
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > 6 || !s[digits..].starts_with(" code file(s)") {
        return None;
    }
    s[..digits].parse().ok()
}

/// What a receipt says about code edits. Only the places where the receipt itself states a count are read (the start
/// of a `- label: ` line), never the commands and file names it quotes, which are the subagent's.
fn receipt_verdict(body: &str) -> Verdict {
    let mut stated: Option<u32> = None;
    let mut no_runs_no_edits = false;
    for line in body.lines() {
        let Some(l) = line.strip_prefix("- ") else { continue };
        if let Some(rest) = l.strip_prefix("UNVALIDATED risky-edits") {
            // "- UNVALIDATED risky-edits: <n> file(s) …": an explicit 0 is the only thing that is not risky.
            let n = rest.strip_prefix(": ").map(|r| r.bytes().take_while(u8::is_ascii_digit).count()).filter(|d| *d > 0).and_then(|d| rest[2..2 + d].parse::<u32>().ok());
            if n != Some(0) {
                return Verdict::Risky;
            }
            continue;
        }
        if l == "no test or build command recognised" {
            // The receipt writes this line only when no code file was edited (otherwise it is a WARNING with the count).
            no_runs_no_edits = true;
            continue;
        }
        let n = l.strip_prefix("WARNING: no test or build command recognised, and ").and_then(leading_code_files).or_else(|| {
            let (label, rest) = l.split_once(": ")?;
            let plain = !label.is_empty() && label.len() <= 40 && label.bytes().all(|b| b.is_ascii_alphabetic() || b == b' ' || b == b'-');
            plain.then(|| leading_code_files(rest)).flatten()
        });
        if let Some(n) = n {
            stated = Some(stated.map_or(n, |m| m.max(n)));
        }
    }
    match stated {
        Some(0) => Verdict::Clean,
        Some(_) => Verdict::Edited,
        None if no_runs_no_edits => Verdict::Clean,
        None => Verdict::Unknown,
    }
}

/// What Claude Code says a subagent used (`toolUseResult` of the Agent call): edit tools = it edited; only tools that
/// read = it changed nothing; a shell, other tools or no detail = cannot tell.
fn stats_verdict(r: &Value) -> Verdict {
    if !r.is_object() {
        return Verdict::Unknown;
    }
    let stats = &r["toolStats"];
    let n = |k: &str| stats[k].as_u64();
    let tools: Option<Vec<&str>> = r["toolsUsed"].as_array().filter(|a| a.iter().all(Value::is_string)).map(|a| a.iter().filter_map(Value::as_str).collect());
    if tools.as_ref().is_some_and(|t| t.iter().any(|t| EDIT_TOOLS.contains(t))) || n("editFileCount").is_some_and(|c| c > 0) {
        return Verdict::Edited;
    }
    let quiet = match &tools {
        Some(t) => t.iter().all(|t| READ_TOOLS.contains(t)) && n("bashCount").unwrap_or(0) == 0,
        None => stats.is_object() && n("editFileCount") == Some(0) && n("bashCount") == Some(0) && n("otherToolCount") == Some(0),
    };
    if quiet {
        Verdict::Clean
    } else {
        Verdict::Unknown
    }
}

/// Our own refusal of a launch, as the agent gets it. Claude Code 2.1.339 gives the bare reason as an error result (it
/// starts with the marker); older builds prefixed it with "PreToolUse:<tool> hook error".
fn is_our_deny(text: &str) -> bool {
    text.trim_start().starts_with(MARKER) || (text.contains(MARKER) && text.contains("PreToolUse"))
}

/// A path whose change matters for a consult: code, or anything under a sensitive path.
fn counts_as_change(path: &str, cfg: &Config) -> bool {
    !is_note(path) || sensitive_glob(path, &cfg.globs).is_some()
}

/// What the snapshots of the work tree ([`crate::si_tree`]) say about the turn. Paths are absolute, with `/`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TreeFacts {
    /// The work tree's top level (forward slashes).
    pub root: String,
    /// Consults with a snapshot taken when they were sent (tool_use id) -> what changed since.
    pub consults: HashMap<String, Vec<String>>,
    /// What changed since the prompt of the turn (`None` = no snapshot of it).
    pub turn_files: Option<Vec<String>>,
    /// Lines of the files in `turn_files` that the transcript does not know (`None` = not known).
    pub turn_lines: Option<u32>,
}

/// What the current turn did, as far as the hooks and the indicator care. Fed line by line; a new user prompt resets it
/// (what belongs to the session stays).
#[derive(Debug, Clone, Default)]
pub struct Turn {
    pub prompt_id: Option<String>,
    /// Files changed with Edit / Write / MultiEdit / NotebookEdit (each once; an edit that failed is taken back).
    pub files: Vec<String>,
    /// Lines written or replaced by those edits.
    pub lines: u32,
    /// Agents / tasks / workflows launched (read-only kinds and launches refused by a hook apart).
    pub agents: u32,
    /// Tool calls that are not reads.
    pub work_calls: u32,
    /// Second Opinion calls of the turn, answered or not.
    pub consults: Vec<ConsultCall>,
    /// The Stop hook already blocked in this turn.
    pub stop_blocked: bool,
    /// The launch hook already denied in this turn.
    pub launch_denied: bool,
    /// A test or build command that failed twice in a row.
    pub failed_twice: Option<String>,
    /// The last answered consult asked the agent for something and no follow-up was answered since.
    pub needs_input: bool,
    /// Consults that ANSWERED in everything fed (not reset by a new turn).
    pub session_consults: u32,
    /// Another Stop hook (not ours) held this turn: its feedback is in the transcript.
    pub foreign_stop: bool,
    /// Subagent receipts of this turn that say `UNVALIDATED risky-edits`.
    pub risky_subagents: u32,
    /// When the last consult answered (epoch seconds of its result line; 0 = never, or lines without a date). Not
    /// reset by a new turn.
    pub last_answer_t: u64,
    /// When our hooks last spoke in this turn (Stop feedback, a refused launch).
    pub asked_t: u64,
    /// User and assistant lines recognised in everything fed. 0 = not a transcript this code can read.
    pub seen: u32,
    /// What the work tree says (set by the hook from its snapshots; `None` = no snapshot, the transcript decides).
    pub tree: Option<TreeFacts>,
    /// The last message with an edit of a code file that went through (edit tools).
    edit_at: Option<u32>,
    /// Ordinal of the current assistant message (one message = several lines, one per content block).
    batch: u32,
    batch_msg: Option<String>,
    /// The last change that is code for sure.
    last_code: Option<(u32, ChangeKind)>,
    /// Edits of notes: a change only if the path is sensitive (known with the config).
    note_edits: Vec<(u32, String)>,
    /// Edit calls per file (lowercase path) that did not fail.
    file_refs: HashMap<String, u32>,
    pending_edits: HashMap<String, PendingEdit>,
    returns: Vec<Return>,
    receipts: Vec<ReceiptSeen>,
    runs: HashMap<String, String>,
    streak: HashMap<String, u32>,
    /// Consult calls without a result yet: tool_use id -> index in `consults`.
    pending_consults: HashMap<String, usize>,
    /// Launch calls (Agent / Task / Workflow) without a result yet: tool_use id -> the message that made them.
    pending_launches: HashMap<String, u32>,
    /// Other calls without a result yet (their results are never a refused launch).
    plain_calls: HashSet<String>,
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

fn line_time(v: &Value) -> u64 {
    v["timestamp"].as_str().and_then(crate::agents::iso_to_epoch).unwrap_or(0)
}

impl Turn {
    fn new_turn(&mut self, prompt_id: Option<String>) {
        *self = Turn {
            prompt_id,
            session_consults: self.session_consults,
            last_answer_t: self.last_answer_t,
            seen: self.seen,
            batch: self.batch,
            batch_msg: self.batch_msg.take(),
            ..Default::default()
        };
    }

    fn mark_code(&mut self, at: u32, kind: ChangeKind) {
        if self.last_code.is_none_or(|(b, _)| at >= b) {
            self.last_code = Some((at, kind));
        }
    }

    /// An edit that went through.
    fn edited(&mut self, e: PendingEdit) {
        if !e.note {
            self.edit_at = self.edit_at.max(Some(e.at));
            return self.mark_code(e.at, ChangeKind::Edit);
        }
        if self.note_edits.len() >= MAX_TRACKED {
            let (at, _) = self.note_edits.remove(0);
            self.mark_code(at, ChangeKind::Edit);
        }
        self.note_edits.push((e.at, e.path));
    }

    /// An edit that failed (or was refused): nothing changed.
    fn unedit(&mut self, e: &PendingEdit) {
        self.lines = self.lines.saturating_sub(e.lines);
        if e.path.is_empty() {
            return;
        }
        let key = e.path.to_lowercase();
        let left = self.file_refs.get_mut(&key).map_or(0, |n| {
            *n = n.saturating_sub(1);
            *n
        });
        if left == 0 {
            self.file_refs.remove(&key);
            self.files.retain(|f| !f.eq_ignore_ascii_case(&e.path));
        }
    }

    /// A foreground subagent came back (`extra` = the `toolUseResult` of its line, when there is one).
    fn returned(&mut self, extra: &Value, failed: bool) {
        let agent = extra["agentId"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(|s| s.chars().take(80).collect::<String>());
        let stats = if failed { Verdict::Unknown } else { stats_verdict(extra) };
        if self.returns.len() < MAX_TRACKED {
            self.returns.push(Return { at: self.batch, agent, stats });
        } else {
            self.mark_code(self.batch, ChangeKind::Subagent);
        }
    }

    /// Subagent receipts in what a hook added to the context. Each starts a line with its heading.
    fn receipts_in(&mut self, text: &str) {
        let starts: Vec<usize> = text.match_indices(RECEIPT_HEAD).map(|(i, _)| i).filter(|i| *i == 0 || text.as_bytes()[*i - 1] == b'\n').collect();
        for (k, at) in starts.iter().enumerate() {
            let one = &text[at + RECEIPT_HEAD.len()..starts.get(k + 1).copied().unwrap_or(text.len())];
            let agent: String = one.lines().next().unwrap_or("").split(" - ").next().unwrap_or("").trim().chars().take(80).collect();
            let verdict = receipt_verdict(one);
            if verdict == Verdict::Risky {
                self.risky_subagents = self.risky_subagents.saturating_add(1);
            }
            if self.receipts.len() < MAX_TRACKED {
                self.receipts.push(ReceiptSeen { at: self.batch, agent, verdict });
            } else if matches!(verdict, Verdict::Risky | Verdict::Edited) {
                self.mark_code(self.batch, ChangeKind::Subagent);
            }
        }
    }

    /// The last change to the code in this turn: the assistant message it belongs to, and what made it. Edits and shell
    /// writes of code, edits of anything under a sensitive path, edits still without a result, and subagents that came
    /// back unless they are SHOWN to have changed no code (their receipt first, then what Claude Code says they used).
    pub fn last_change(&self, cfg: &Config) -> Option<(u32, ChangeKind)> {
        let mut best = self.last_code;
        let mut put = |at: u32, kind: ChangeKind| {
            if best.is_none_or(|(b, _)| at >= b) {
                best = Some((at, kind));
            }
        };
        let sensitive = |p: &str| sensitive_glob(p, &cfg.globs).is_some();
        for (at, path) in &self.note_edits {
            if sensitive(path) {
                put(*at, ChangeKind::Edit);
            }
        }
        for e in self.pending_edits.values() {
            if !e.note || sensitive(&e.path) {
                put(e.at, ChangeKind::Edit);
            }
        }
        for r in &self.returns {
            let receipt = r.agent.as_ref().and_then(|a| self.receipts.iter().rev().find(|x| &x.agent == a)).map(|x| x.verdict);
            if receipt.filter(|v| *v != Verdict::Unknown).unwrap_or(r.stats) != Verdict::Clean {
                put(r.at, ChangeKind::Subagent);
            }
        }
        // Receipts of subagents that did not come back in this turn (background ones, with their notice).
        for x in &self.receipts {
            if matches!(x.verdict, Verdict::Risky | Verdict::Edited) && !self.returns.iter().any(|r| r.agent.as_deref() == Some(x.agent.as_str())) {
                put(x.at, ChangeKind::Subagent);
            }
        }
        best
    }

    /// This consult came after the last change to the code of the turn (it may have reviewed it). With a snapshot of the
    /// work tree taken when it was sent: no code file changed since, whatever changed it, and no edit tool changed
    /// code in a later message (a path the snapshot cannot see: outside the repository, ignored). Without one: the
    /// order of the transcript.
    fn saw_last_change(&self, c: &ConsultCall, cfg: &Config) -> bool {
        if let Some(since) = self.tree.as_ref().and_then(|t| t.consults.get(&c.id)) {
            return !since.iter().any(|p| counts_as_change(p, cfg)) && !self.certain_change_after(c.at, cfg);
        }
        self.last_change(cfg).is_none_or(|(at, _)| c.at > at)
    }

    /// The transcript SHOWS a change in a message after `at`: an edit tool's edit of code (or of a sensitive path), or a
    /// subagent receipt that says it edited.
    fn certain_change_after(&self, at: u32, cfg: &Config) -> bool {
        let sensitive = |p: &str| sensitive_glob(p, &cfg.globs).is_some();
        self.edit_at.is_some_and(|e| e > at)
            || self.note_edits.iter().any(|(e, p)| *e > at && sensitive(p))
            || self.pending_edits.values().any(|e| e.at > at && (!e.note || sensitive(&e.path)))
            || self.receipts.iter().any(|x| x.at > at && matches!(x.verdict, Verdict::Risky | Verdict::Edited))
    }

    /// What changed since the last answered consult that has a snapshot, for the agent: up to three paths (relative to
    /// the repository) and how many more. Empty when nothing it knows of changed.
    fn named_changes(&self, cfg: &Config) -> String {
        let Some(t) = &self.tree else { return String::new() };
        let Some(since) = self.consults.iter().rev().filter(|c| c.answered()).find_map(|c| t.consults.get(&c.id)) else { return String::new() };
        let root = format!("{}/", t.root.trim_end_matches('/'));
        let files: Vec<&str> = since.iter().filter(|p| counts_as_change(p, cfg)).map(|p| p.strip_prefix(&root).unwrap_or(p)).collect();
        if files.is_empty() {
            return String::new();
        }
        let more = if files.len() > 3 { format!(" (+{} more)", files.len() - 3) } else { String::new() };
        format!(" Changed since the last consult: {}{more}.", files.iter().take(3).map(|f| format!("`{f}`")).collect::<Vec<_>>().join(", "))
    }

    /// The turn changed code: the transcript shows it, or the work tree does.
    fn code_changed(&self, cfg: &Config) -> bool {
        self.last_change(cfg).is_some() || self.tree.as_ref().and_then(|t| t.turn_files.as_ref()).is_some_and(|f| f.iter().any(|p| counts_as_change(p, cfg)))
    }

    /// Files the work tree shows changed in this turn join the edit tools' ones (each once), with their lines.
    pub fn add_tree_files(&mut self, cfg: &Config) {
        let Some(t) = &self.tree else { return };
        let Some(files) = &t.turn_files else { return };
        let known: HashSet<String> = self.files.iter().map(|f| norm_path(f)).collect();
        let new: Vec<String> = files.iter().filter(|p| counts_as_change(p, cfg) && !known.contains(&norm_path(p))).cloned().collect();
        self.lines = self.lines.saturating_add(t.turn_lines.unwrap_or(0));
        self.files.extend(new);
    }

    /// The message that carries the launch being checked now (PreToolUse), when the transcript already has it.
    fn launch_at(&self, tool_use_id: Option<&str>) -> Option<u32> {
        tool_use_id.and_then(|id| self.pending_launches.get(id)).copied().or_else(|| self.pending_launches.values().copied().max())
    }

    fn tool_use(&mut self, name: &str, id: &str, input: &Value) {
        if let Some(mut c) = consult_of(name, input) {
            c.at = self.batch;
            c.id = id.chars().take(128).collect();
            if self.consults.len() < MAX_TRACKED {
                self.consults.push(c);
                if !id.is_empty() {
                    self.pending_consults.insert(id.to_string(), self.consults.len() - 1);
                }
            }
            return;
        }
        let edit = EDIT_TOOLS.contains(&name);
        let launch = is_work_launch(name, input);
        if !edit && !launch && !id.is_empty() {
            if self.plain_calls.len() >= MAX_TRACKED {
                self.plain_calls.clear();
            }
            self.plain_calls.insert(id.to_string());
        }
        if READ_TOOLS.contains(&name) || name.starts_with("mcp__") {
            return;
        }
        self.work_calls += 1;
        if edit {
            let path = input["file_path"].as_str().or_else(|| input["notebook_path"].as_str()).unwrap_or("").to_string();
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
            if !path.is_empty() {
                *self.file_refs.entry(path.to_lowercase()).or_insert(0) += 1;
                if !self.files.iter().any(|f| f.eq_ignore_ascii_case(&path)) && self.files.len() < 2000 {
                    self.files.push(path.clone());
                }
            }
            let e = PendingEdit { note: !path.is_empty() && is_note(&path), path, lines: n, at: self.batch };
            if id.is_empty() {
                self.edited(e); // no id to wait a result for
            } else {
                self.pending_edits.insert(id.to_string(), e);
            }
        } else if launch {
            self.agents += 1;
            if !id.is_empty() {
                self.pending_launches.insert(id.to_string(), self.batch);
            }
        } else if SHELL_TOOLS.contains(&name) {
            let cmd = input["command"].as_str().unwrap_or("");
            // Writes the command line shows (redirections, `sed -i`, `tee`, `Set-Content`…), whatever its exit code.
            if crate::receipt::command_write_targets(cmd).iter().any(|t| !is_note(t)) {
                self.mark_code(self.batch, ChangeKind::Shell);
            }
            if !id.is_empty() && is_test_or_build(cmd) {
                self.runs.insert(id.to_string(), command_key(cmd));
            }
        }
    }

    /// `extra` = the `toolUseResult` of the line; `t` = when the line was written.
    fn tool_result(&mut self, it: &Value, extra: &Value, t: u64) {
        let id = it["tool_use_id"].as_str().unwrap_or("");
        let failed = it["is_error"].as_bool() == Some(true);
        let plain = self.plain_calls.remove(id);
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
            let (context, counts) = answer_head(&text);
            // A consult that failed is not a consult: an error result, or an answer in which nobody answered.
            let failed = failed || counts.is_some_and(|c| c.answered == 0);
            if !failed {
                // Advisors end with this heading when they need something only the agent can get.
                self.needs_input = text.contains("What I need from the agent");
                self.session_consults = self.session_consults.saturating_add(1);
                self.last_answer_t = self.last_answer_t.max(t);
            }
            if let Some(c) = self.consults.get_mut(i) {
                c.answer = Some(Answer { failed, context, counts });
            }
            return;
        }
        if let Some(e) = self.pending_edits.remove(id) {
            if failed {
                self.unedit(&e);
            } else {
                self.edited(e);
            }
            return;
        }
        if self.pending_launches.remove(id).is_some() {
            if failed {
                let text = text_of(&it["content"]);
                let ours = is_our_deny(&text);
                if ours {
                    self.launch_denied = true;
                    self.asked_t = self.asked_t.max(t);
                }
                if ours || text.trim_start().starts_with(crate::guard_hook::DENY_PREFIX) {
                    // Refused before it started: no agent ran.
                    self.agents = self.agents.saturating_sub(1);
                    return;
                }
            }
            // A background launch only says it started: its receipt comes later, with its notice.
            if extra["isAsync"].as_bool() != Some(true) && extra["status"].as_str() != Some("async_launched") {
                self.returned(extra, failed);
            }
            return;
        }
        if plain || !failed {
            return;
        }
        // A result whose call is not in what was read (the tail starts mid-turn): our refusal of a launch still shows.
        if is_our_deny(&text_of(&it["content"])) {
            self.launch_denied = true;
            self.asked_t = self.asked_t.max(t);
        }
    }

    /// One parsed line of the transcript (lines of other kinds and of subagents are ignored).
    pub fn feed(&mut self, v: &Value) {
        if v["isSidechain"].as_bool() == Some(true) {
            return;
        }
        match v["type"].as_str() {
            Some("assistant") => {
                self.seen = self.seen.saturating_add(1);
                // One message is written as several lines (one per content block): they share `message.id`.
                let msg = v["message"]["id"].as_str().filter(|s| !s.is_empty());
                if msg.is_none() || self.batch_msg.as_deref() != msg {
                    self.batch = self.batch.saturating_add(1);
                    self.batch_msg = msg.map(str::to_string);
                }
                for it in v["message"]["content"].as_array().into_iter().flatten() {
                    if it["type"] == "tool_use" {
                        self.tool_use(it["name"].as_str().unwrap_or(""), it["id"].as_str().unwrap_or(""), &it["input"]);
                    }
                }
            }
            Some("user") => {
                self.seen = self.seen.saturating_add(1);
                let content = &v["message"]["content"];
                let results: Vec<&Value> = content.as_array().into_iter().flatten().filter(|it| it["type"] == "tool_result").collect();
                if !results.is_empty() {
                    let t = line_time(v);
                    // What Claude Code says the tool did belongs to the line: only told apart when the line has one result.
                    let extra = if results.len() == 1 { v.get("toolUseResult").or_else(|| v.get("tool_use_result")).unwrap_or(&Value::Null) } else { &Value::Null };
                    for it in results {
                        self.tool_result(it, extra, t);
                    }
                    return;
                }
                let meta = v["isMeta"].as_bool() == Some(true);
                if meta {
                    let text = text_of(content);
                    if text.contains("Stop hook") {
                        if text.contains(MARKER) {
                            self.stop_blocked = true;
                            self.asked_t = self.asked_t.max(line_time(v));
                        } else if text.trim_start().starts_with("Stop hook feedback") {
                            self.foreign_stop = true;
                        }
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
            Some("attachment") => {
                let a = &v["attachment"];
                match a["type"].as_str() {
                    // What a hook added to the context. Tool results never get here: only this is read for receipts.
                    Some("hook_additional_context") => match &a["content"] {
                        Value::String(s) => self.receipts_in(s),
                        Value::Array(items) => {
                            for s in items.iter().filter_map(Value::as_str) {
                                self.receipts_in(s);
                            }
                        }
                        _ => {}
                    },
                    // A Stop hook that held the agent (Claude Code also writes its feedback as a meta user line: either
                    // one is enough). Text that cannot be read says nothing about whose hook it was.
                    Some("hook_blocking_error") if a["hookEvent"] == "Stop" => {
                        let text = a["blockingError"]["blockingError"].as_str().unwrap_or("");
                        if text.contains(MARKER) {
                            self.stop_blocked = true;
                            self.asked_t = self.asked_t.max(line_time(v));
                        } else if !text.trim().is_empty() {
                            self.foreign_stop = true;
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// Feeds the lines of a transcript (or its tail: the first line may be cut, a broken line is skipped). Lines of
    /// another agent's format are simply not recognised: the turn stays empty and nothing is counted.
    pub fn feed_text(&mut self, text: &str) {
        for line in text.lines() {
            // Only user, assistant and attachment lines matter; the huge request lines are not even deserialized.
            if !(line.contains(r#""type":"user""#) || line.contains(r#""type":"assistant""#) || line.contains(r#""type":"attachment""#)) {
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
    /// A subagent's receipt says it left risky edits that no consult reviewed (how many receipts).
    Subagent(u32),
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
            Reason::Subagent(_) => "subagent",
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
            Reason::Subagent(n) | Reason::Agents(n) | Reason::Long(n) | Reason::Edits(n) => n.to_string(),
        }
    }
    /// The same, as a sentence for the agent.
    fn sentence(&self) -> String {
        match self {
            Reason::Path(p) => format!("it changed a sensitive path ({p})"),
            Reason::Subagent(n) => format!("a subagent came back with risky edits that no Second Opinion consult reviewed ({n})"),
            Reason::Diff { lines, files } => format!("it is a large change ({lines} lines in {files} files)"),
            Reason::Failures(c) => format!("the same test or build failed twice in a row (`{c}`)"),
            Reason::Agents(n) => format!("it launched agents or background work ({n})"),
            Reason::Long(n) => format!("it was long work ({n} tool calls that change or run things)"),
            Reason::Edits(n) => format!("it changed files ({n})"),
        }
    }
}

const REASON_CODES: &[&str] = &["path", "subagent", "diff", "failures", "agents", "long", "edits"];

/// The first risk signal of the turn, most specific first. `None` = nothing that calls for a consult.
pub fn risk(turn: &Turn, cfg: &Config) -> Option<Reason> {
    if let Some(p) = turn.files.iter().find(|f| sensitive_glob(f, &cfg.globs).is_some()) {
        return Some(Reason::Path(p.replace('\\', "/")));
    }
    if turn.risky_subagents > 0 {
        return Some(Reason::Subagent(turn.risky_subagents));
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

/// What is still missing for the level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unmet {
    /// No consult was made in this turn.
    NoConsult,
    /// Consults were made and none answered.
    Failed,
    /// Every consult that answered came before the last code change.
    Stale,
    /// One model family answered (and not because one is all there is).
    Families,
    /// The answer does not say which families answered.
    Counts,
    /// max: nobody was asked blind.
    Cold,
    /// max: no follow-up with the answers to the objections.
    FollowUp,
}

impl Unmet {
    pub fn code(self) -> &'static str {
        match self {
            Unmet::NoConsult => "none",
            Unmet::Failed => "failed",
            Unmet::Stale => "stale",
            Unmet::Families => "families",
            Unmet::Counts => "counts",
            Unmet::Cold => "cold",
            Unmet::FollowUp => "followup",
        }
    }
}

const UNMET_CODES: &[&str] = &["none", "failed", "stale", "families", "counts", "cold", "followup"];

/// Where the turn's consults stand against the level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Standing {
    /// `None` = the level is met.
    pub unmet: Option<Unmet>,
    /// The panel part is met with ONE model family: Second Opinion's own panel, nobody failed, one family is all there is.
    pub one_family: bool,
}

/// Did the turn's consults meet the level? Only consults that ANSWERED, in a message AFTER the last code change, count.
/// consult: one. debate: answers from two model families (or Second Opinion's own panel when one family is all there
/// is). max: that, plus one advisor asked blind and a follow-up with the answers.
pub fn standing(level: Level, turn: &Turn, cfg: &Config) -> Standing {
    standing_at(level, turn, cfg, None)
}

/// `launch` = the bar for launching work: the plan must have been answered BEFORE the message that launches
/// (`Some(message)`), and for `max` the panel is enough there (the blind look and the answers come at the end).
fn standing_at(level: Level, turn: &Turn, cfg: &Config, launch: Option<u32>) -> Standing {
    let unmet = |u: Unmet| Standing { unmet: Some(u), one_family: false };
    if level == Level::Off {
        return Standing::default();
    }
    let valid: Vec<&ConsultCall> = turn.consults.iter().filter(|c| c.answered() && turn.saw_last_change(c, cfg) && launch.is_none_or(|l| c.at < l)).collect();
    if valid.is_empty() {
        return unmet(if turn.consults.is_empty() {
            Unmet::NoConsult
        } else if !turn.consults.iter().any(ConsultCall::answered) {
            Unmet::Failed
        } else {
            Unmet::Stale
        });
    }
    if level == Level::Consult {
        return Standing::default();
    }
    let families = |c: &ConsultCall| c.counts().map(|k| k.families);
    let one_family = if valid.iter().any(|c| families(c).is_some_and(|n| n >= 2)) {
        false
    } else if valid.iter().any(|c| c.alone()) && turn.consults.iter().any(ConsultCall::shows_alone) {
        // A follow-up goes to whoever is in the thread: one family there says nothing about what is available. It
        // counts once a panel of Second Opinion's own choosing showed, in this turn, that one family is all there is.
        true
    } else {
        return unmet(if valid.iter().any(|c| c.panel && families(c).is_none()) { Unmet::Counts } else { Unmet::Families });
    };
    if level == Level::Max && launch.is_none() {
        if !valid.iter().any(|c| c.is_cold_in(turn.code_changed(cfg))) {
            return Standing { unmet: Some(Unmet::Cold), one_family };
        }
        if !valid.iter().any(|c| c.follow_up) {
            return Standing { unmet: Some(Unmet::FollowUp), one_family };
        }
    }
    Standing { unmet: None, one_family }
}

/// What the level asks for: the minimum, in the agent's words (only `max` spells out the steps).
fn style(level: Level) -> &'static str {
    match level {
        Level::Off => "",
        Level::Consult => "Ask ONE Second Opinion advisor (tool `ask`) to review your conclusion and the files you touched. Whether to continue this session's thread or to ask blind (`context: \"blind\"`) is your call: ask blind when what the advisor already heard could bias it.",
        Level::Debate => "Put your conclusion and the files you touched to a Second Opinion PANEL (tool `ask_panel`) with one cross round (`rounds: 1`, or a `follow_up` with `cross: true`). Leave `models` out so that Second Opinion picks advisors of two different model families: answers from one family are not a debate. Whether the panel continues this session's thread or starts blind is your call.",
        Level::Max => "Put your conclusion and the files you touched to a Second Opinion PANEL (tool `ask_panel`, `models` left out so that two model families answer) with one cross round, and have at least one advisor consulted COLD: only the diff and the user's original request, none of your own narrative (`context: \"blind\"`; a fresh thread is not cold). Then answer EVERY objection with evidence (code, a test run, a measurement) in a `follow_up` before you finish.",
    }
}

/// Why the consults so far are not enough, for the agent.
fn had(unmet: Unmet, last: Option<ChangeKind>) -> &'static str {
    match unmet {
        Unmet::NoConsult => "no Second Opinion consult happened",
        Unmet::Failed => "no Second Opinion consult answered (a consult that fails does not count)",
        Unmet::Stale if last == Some(ChangeKind::Subagent) => "the Second Opinion consults of this turn came before your last code change (a subagent came back with edits), so nobody reviewed it",
        Unmet::Stale => "the Second Opinion consults of this turn came before your last code change, so nobody reviewed it",
        Unmet::Families => "the Second Opinion consults so far do not meet this level: the answers came from one model family, and a debate needs two families",
        Unmet::Counts => "the Second Opinion consults so far do not meet this level: the panel's answer does not say which model families answered (an older Second Opinion)",
        Unmet::Cold => "the Second Opinion consults so far do not meet this level: no advisor was asked blind",
        Unmet::FollowUp => "the Second Opinion consults so far do not meet this level: no `follow_up` answered the objections",
    }
}

/// What the hook let go without the level being met.
#[derive(Debug, Clone, PartialEq)]
pub struct Unvalidated {
    /// Code of the risk signal ("path", "agents"…).
    pub reason: String,
    pub detail: String,
    /// Code of what was missing ("none", "failed", "stale"…).
    pub unmet: &'static str,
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
    /// Nothing is said (the turn ends, the call runs) although the level is NOT met: the hook already spoke once in
    /// this turn, or it cannot see enough to hold anything. Recorded as "unvalidated".
    Yield(Unvalidated),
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
                "{MARKER} Super Intelligence mode is on for this terminal at level \"{}\". When {when}, a Second Opinion consult is expected before the turn ends, and the plan is expected to be consulted before agents are launched; a hook checks it once per turn. Only a consult that answers after your last code change counts. Trivial turns need nothing.",
                level.as_str()
            ))
        }
        Some("Stop") => {
            let Some(reason) = risk(turn, cfg) else { return Decision::Allow };
            let Some(unmet) = standing(level, turn, cfg).unmet else { return Decision::Allow };
            // Never twice in a turn: ours already spoke (the transcript shows it), or Claude Code is already
            // continuing after a Stop hook and nothing shows that it was somebody else's.
            if turn.stop_blocked || (input["stop_hook_active"].as_bool() == Some(true) && !turn.foreign_stop) {
                return Decision::Yield(Unvalidated { reason: reason.code().into(), detail: reason.detail(), unmet: unmet.code() });
            }
            let again = match level {
                Level::Max => "a `follow_up` to the panel and one advisor asked blind",
                Level::Debate => "a `follow_up` to the panel is enough",
                _ => "a `follow_up` is enough",
            };
            // A blind consult that does not count: say why. One that got no file AFTER the last change: how to fix it
            // in one step; one that came before the last change: just that.
            let blind = |c: &&ConsultCall| c.answered() && c.is_cold();
            let empty = if unmet != Unmet::Cold {
                ""
            } else if turn.consults.iter().filter(blind).any(|c| c.empty_blind() && turn.saw_last_change(c, cfg)) {
                " The blind advisor was shown NO file (`delta=0`): you probably committed before consulting, so the diff against HEAD is empty. Ask blind again with `base_ref` set to the commit before your changes, or attach the files you changed."
            } else if turn.consults.iter().filter(blind).any(|c| !turn.saw_last_change(c, cfg)) {
                " The blind consult came before your last code change, so it did not see it: ask blind again."
            } else {
                ""
            };
            let named = if unmet == Unmet::Stale { turn.named_changes(cfg) } else { String::new() };
            Decision::Block(format!(
                "{MARKER} Super Intelligence mode (level \"{}\"): this turn needs a second opinion because {}, and {}.{named}{empty} {} Then finish. Only a consult that answers without error AFTER your last code change counts: if you change code after it, consult again ({again}). This check runs once per turn; if Second Opinion is unavailable, say so and finish: the turn is then recorded as unvalidated.",
                level.as_str(),
                reason.sentence(),
                had(unmet, turn.last_change(cfg).map(|(_, kind)| kind)),
                style(level)
            ))
        }
        Some("PreToolUse") => {
            let tool = input["tool_name"].as_str().unwrap_or("");
            if !is_work_launch(tool, &input["tool_input"]) {
                return Decision::Allow;
            }
            // The plan must have been answered before the message that launches: an answer that arrives with the
            // launch was not read before launching.
            let own = turn.launch_at(input["tool_use_id"].as_str()).unwrap_or(u32::MAX);
            let Some(unmet) = standing_at(level, turn, cfg, Some(own)).unmet else { return Decision::Allow };
            // Never twice in a turn. And a transcript this code cannot read shows neither a consult nor our own
            // refusal: refusing there would refuse for ever.
            if turn.launch_denied || turn.seen == 0 {
                return Decision::Yield(Unvalidated { reason: "agents".into(), detail: tool.chars().take(40).collect(), unmet: unmet.code() });
            }
            let so_far = match unmet {
                Unmet::Failed => " A consult that fails does not count.",
                Unmet::Stale => " The consults of this turn came before your last code change, or in the same message as the launch: they did not see what you are launching on.",
                Unmet::Families => " The answers so far came from one model family.",
                Unmet::Counts => " The panel's answer so far does not say which model families answered.",
                _ => "",
            };
            let named = if unmet == Unmet::Stale { turn.named_changes(cfg) } else { String::new() };
            Decision::Deny(format!(
                "{MARKER} Super Intelligence mode (level \"{}\"): consult the PLAN before launching work. {} Ask about the plan (what you will launch and why), read the answer, then launch again.{so_far}{named} This check runs once per turn; if Second Opinion is unavailable, say so and launch again: the launch is then recorded as unvalidated.",
                level.as_str(),
                match level {
                    Level::Consult => "One Second Opinion advisor (tool `ask`) is enough.",
                    _ => "Use a Second Opinion panel (tool `ask_panel`, `models` left out so that two model families answer) with one cross round.",
                }
            ))
        }
        _ => Decision::Allow,
    }
}

/// What the hook prints on stdout (nothing = allow).
pub fn render(d: &Decision) -> Option<String> {
    let v = match d {
        Decision::Allow | Decision::Yield(_) => return None,
        Decision::Block(r) => json!({ "decision": "block", "reason": r }),
        Decision::Deny(r) => json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": r } }),
        Decision::Context(t) => json!({ "hookSpecificOutput": { "hookEventName": "UserPromptSubmit", "additionalContext": t } }),
    };
    Some(v.to_string())
}

// ---------- "unvalidated": what the hook let go ----------

/// `<si>/unvalidated/<pane>.json`: the last time the hook let this pane go on without the level being met. The
/// indicator shows "unvalidated" from it until a consult answers.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mark {
    /// When (epoch seconds, this machine's clock: the same one that dates the transcript lines).
    pub t: u64,
    pub session: String,
    pub event: String,
    pub level: String,
    pub reason: String,
    pub detail: String,
    pub unmet: String,
}

fn mark_path(si_dir: &Path, pane: &str) -> Option<PathBuf> {
    valid_pane_id(pane).then(|| si_dir.join(MARK_DIR).join(format!("{pane}.json")))
}

fn clean_session(s: &str) -> String {
    if !s.is_empty() && s.len() <= 80 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        s.to_string()
    } else {
        String::new()
    }
}

pub fn write_mark(si_dir: &Path, pane: &str, m: &Mark) {
    let Some(path) = mark_path(si_dir, pane) else { return };
    if std::fs::create_dir_all(si_dir.join(MARK_DIR)).is_err() {
        return;
    }
    let v = json!({ "t": m.t, "session": m.session, "event": m.event, "level": m.level, "reason": m.reason, "detail": m.detail, "unmet": m.unmet });
    let _ = crate::quota::write_if_changed(&path, &(v.to_string() + "\n"));
}

/// The mark of a pane, if there is one and it reads well (whatever is odd in it is dropped).
pub fn read_mark(si_dir: &Path, pane: &str) -> Option<Mark> {
    let path = mark_path(si_dir, pane)?;
    if std::fs::metadata(&path).ok()?.len() > 8 * 1024 {
        return None;
    }
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let code = |k: &str, known: &[&str]| v[k].as_str().filter(|s| known.contains(s)).unwrap_or("").to_string();
    Some(Mark {
        t: v["t"].as_u64()?,
        session: clean_session(v["session"].as_str().unwrap_or("")),
        event: code("event", &["Stop", "PreToolUse"]),
        level: code("level", &["consult", "debate", "max"]),
        reason: code("reason", REASON_CODES),
        detail: v["detail"].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(200).collect(),
        unmet: code("unmet", UNMET_CODES),
    })
}

pub fn clear_mark(si_dir: &Path, pane: &str) {
    if let Some(p) = mark_path(si_dir, pane) {
        let _ = std::fs::remove_file(p);
    }
}

/// Is the pane still "unvalidated"? In the session it was made in, until a turn whose consults MEET the level (the
/// standing the Stop hook judges by) has an answer after the mark. Any consult is not enough: one advisor about
/// something else does not lift a mark made at "max".
fn mark_stands(m: &Mark, session: Option<&str>, turn: &Turn, level: Level, cfg: &Config) -> bool {
    let same_session = m.session.is_empty() || session.is_none_or(|s| s == m.session);
    same_session && !(turn.last_answer_t > m.t && standing(level, turn, cfg).unmet.is_none())
}

/// Marks of panes that are no longer in the mode.
fn prune_marks(si_dir: &Path, cfg: &Config) {
    let Ok(rd) = std::fs::read_dir(si_dir.join(MARK_DIR)) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.strip_suffix(".json").is_some_and(|pane| cfg.panes.contains_key(pane)) {
            let _ = std::fs::remove_file(e.path());
        }
    }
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

/// The turn a hook call is about. The prompt hook needs no transcript; a missing or unreadable one, or one in another
/// agent's format, is an empty turn (nothing can be shown, so nothing is counted and nothing is held).
fn turn_for(input: &Value) -> Turn {
    let mut turn = Turn::default();
    if input["hook_event_name"].as_str() != Some("UserPromptSubmit") {
        if let Some(text) = input["transcript_path"].as_str().and_then(|p| read_tail(Path::new(p), HOOK_TAIL_BYTES)) {
            turn.feed_text(&text);
        }
    }
    turn
}

/// What one hook call decides, reading the config and the transcript; pure but for those two reads (no log line, no
/// mark). `None` = the pane is not in the mode. With the decision go the level, the config and the turn it was taken on.
fn decision_of(si_dir: &Path, pane: &str, input: &Value) -> Option<(Decision, Level, Config, Turn, Option<&'static str>)> {
    if !valid_pane_id(pane) {
        return None;
    }
    let cfg = read_config(si_dir);
    let level = cfg.level_of(pane);
    if level == Level::Off {
        return None;
    }
    let mut turn = turn_for(input);
    let tree = tree_for(si_dir, pane, input, &mut turn, &cfg);
    let d = decide(input, level, &cfg, &turn);
    Some((d, level, cfg, turn, tree))
}

/// At a Stop or a launch check: what the work tree says since the turn's prompt (Stop only) and since each answered
/// consult that has a snapshot, put in `turn.tree` (the files of the turn join the risk signals). Runs git only when
/// there is a snapshot to compare with. Returns a code for the log (`None` = nothing to do): `ok`, `ok-lines-unknown`,
/// `none` (no snapshot to compare with), or why there is no snapshot now (`nogit`, `notrepo`, `timeout`, `cap`…);
/// then the transcript decides alone.
fn tree_for(si_dir: &Path, pane: &str, input: &Value, turn: &mut Turn, cfg: &Config) -> Option<&'static str> {
    use crate::si_tree as tree;
    let stop = match input["hook_event_name"].as_str() {
        Some("Stop") => true,
        Some("PreToolUse") if is_work_launch(input["tool_name"].as_str().unwrap_or(""), &input["tool_input"]) => false,
        _ => return None,
    };
    if input["agent_id"].as_str().is_some_and(|s| !s.is_empty()) {
        return None;
    }
    let snaps: Vec<(String, tree::Snapshot)> =
        turn.consults.iter().filter(|c| c.answered() && !c.id.is_empty()).filter_map(|c| tree::load_consult(si_dir, pane, &c.id).map(|s| (c.id.clone(), s))).collect();
    let start = if stop { tree::load_turn(si_dir, pane) } else { None };
    if snaps.is_empty() && start.is_none() {
        return Some("none");
    }
    let git = tree::Git::default();
    let now = match tree::take(input["cwd"].as_str().unwrap_or(""), &git) {
        Ok(s) => s,
        Err(code) => return Some(code),
    };
    // What the commits between a snapshot's HEAD and now changed, once per HEAD.
    let mut committed: HashMap<Option<String>, Option<Vec<String>>> = HashMap::new();
    let mut since = |then: &tree::Snapshot| -> Option<Vec<String>> {
        if !then.root.eq_ignore_ascii_case(&now.root) {
            return None;
        }
        let between = if then.head == now.head {
            Vec::new()
        } else {
            committed.entry(then.head.clone()).or_insert_with(|| now.head.as_deref().and_then(|h| tree::committed_between(&now.root, then.head.as_deref(), h, &git).ok())).clone()?
        };
        Some(tree::changed(then, &now, &between, |p| tree::stat_of(&now.root, p)))
    };
    let mut facts = TreeFacts { root: now.root.clone(), ..Default::default() };
    for (id, s) in &snaps {
        if let Some(rel) = since(s) {
            facts.consults.insert(id.clone(), tree::absolute(&now.root, &rel));
        }
    }
    let mut code = "ok";
    if let Some(rel) = start.as_ref().and_then(&mut since) {
        let abs = tree::absolute(&now.root, &rel);
        let known: HashSet<String> = turn.files.iter().map(|f| norm_path(f)).collect();
        let unknown: Vec<String> = rel.iter().zip(&abs).filter(|(_, a)| counts_as_change(a, cfg) && !known.contains(&norm_path(a))).map(|(r, _)| r.clone()).collect();
        facts.turn_lines = tree::lines_since(&now.root, start.as_ref().and_then(|s| s.head.as_deref()), &unknown, &git);
        if facts.turn_lines.is_none() {
            code = "ok-lines-unknown";
        }
        facts.turn_files = Some(abs);
    }
    turn.tree = Some(facts);
    turn.add_tree_files(cfg);
    Some(code)
}

/// The snapshot of the work tree when an advisor is asked (PreToolUse of a Second Opinion call): what the advisor
/// could see. Kept under the call's tool_use id; one log line. Nothing is ever refused here.
///
/// An adapter that passes only the answer (PostToolUse; Codex) gets one taken then, when there is none for the call:
/// later than the question, so a change made while the advisor worked counts as seen, but far better than none.
fn consult_snapshot(input: &Value, dir: &Path) {
    let started = std::time::Instant::now();
    if input["agent_id"].as_str().is_some_and(|s| !s.is_empty()) {
        return;
    }
    let Some(pane) = input["orchestra_pane"].as_str().map(str::to_string).or_else(|| std::env::var(PANE_ENV).ok()).filter(|p| valid_pane_id(p)) else { return };
    let level = read_config(dir).level_of(&pane);
    if level == Level::Off {
        return;
    }
    let id = input["tool_use_id"].as_str().unwrap_or("");
    let event = input["hook_event_name"].as_str().unwrap_or("");
    if event == "PostToolUse" && crate::si_tree::load_consult(dir, &pane, id).is_some() {
        return;
    }
    let code = match crate::si_tree::take(input["cwd"].as_str().unwrap_or(""), &crate::si_tree::Git::default()) {
        Ok(s) if crate::si_tree::store_consult(dir, &pane, id, &s) => "ok",
        Ok(_) => "store",
        Err(code) => code,
    };
    let line = json!({ "t": now_secs(), "pane": pane, "level": level.as_str(), "event": event, "decision": "allow", "tree": code, "ms": started.elapsed().as_millis() as u64 });
    log_line(dir, &line.to_string());
}

/// [`decision_of`] for a hook input still in text, for the tests that only look at the decision.
#[cfg(test)]
pub fn hook_decision(si_dir: &Path, pane: Option<&str>, stdin: &str) -> (Decision, Level) {
    let off = (Decision::Allow, Level::Off);
    let (Some(pane), Ok(input)) = (pane, serde_json::from_str::<Value>(stdin)) else { return off };
    decision_of(si_dir, pane, &input).map_or(off, |(d, level, ..)| (d, level))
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

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// One hook call, for any agent: the hook input in Claude Code's shape comes in, the hook output in Claude Code's
/// shape goes out (`None` = say nothing: the turn ends, the tool runs). Adapters of other agents translate their own
/// payloads to and from these shapes. `dir` = `<data>/si`. Everything fails OPEN: a pane that is not in the mode, odd
/// input, a transcript in a format this code cannot read… never hold anything.
///
/// - The pane is `input.orchestra_pane` when the caller gives it (adapters, tests), else the `ORCHESTRA_PANE`
///   variable Orchestra sets on the terminals it launches. Top-level fields of the input are written by the agent's
///   harness or its adapter, never by the model.
/// - Besides answering it writes one line in the hook log and, when it lets something go without the level being met,
///   the pane's "unvalidated" mark (see [`Mark`]).
/// - It never panics: whatever goes wrong inside is an allow.
pub fn hook_decide(input: &Value, dir: &Path) -> Option<Value> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decide_and_record(input, dir))).ok().flatten()
}

fn decide_and_record(input: &Value, dir: &Path) -> Option<Value> {
    let started = std::time::Instant::now();
    if input["hook_event_name"].as_str() == Some("PostToolUse") && consult_of(input["tool_name"].as_str().unwrap_or(""), &input["tool_input"]).is_some() {
        consult_snapshot(input, dir);
    }
    if input["hook_event_name"].as_str() == Some("PreToolUse") {
        let tool = input["tool_name"].as_str().unwrap_or("");
        // The write barrier: before anything else (subagents and panes whose level is off included), from the call
        // alone.
        if let Some(d) = barrier(input, dir, tool) {
            return Some(d);
        }
        // An advisor is asked: the work tree as it is now is what it could see.
        if consult_of(tool, &input["tool_input"]).is_some() {
            consult_snapshot(input, dir);
            return None;
        }
        // A file or shell call is only looked at for the barrier: no config, no transcript, no log line.
        if !LAUNCH_TOOLS.contains(&tool) {
            return None;
        }
    }
    let pane = input["orchestra_pane"].as_str().map(str::to_string).or_else(|| std::env::var(PANE_ENV).ok())?;
    let pane = pane.as_str();
    let (d, level, cfg, turn, tree) = decision_of(dir, pane, input)?;
    let event = input["hook_event_name"].as_str().unwrap_or("");
    // A new turn: the work tree as it is at the prompt (the files the turn changes are counted against it).
    let tree = if event == "UserPromptSubmit" {
        let s = crate::si_tree::take(input["cwd"].as_str().unwrap_or(""), &crate::si_tree::Git::default());
        crate::si_tree::store_turn(dir, pane, s.as_ref().ok());
        crate::si_tree::prune(dir);
        Some(s.err().unwrap_or("ok"))
    } else {
        tree
    };
    let what = match &d {
        Decision::Allow | Decision::Yield(_) => "allow",
        Decision::Block(_) => "block",
        Decision::Deny(_) => "deny",
        Decision::Context(_) => "context",
    };
    let now = now_secs();
    let mut line = json!({ "t": now, "pane": pane, "level": level.as_str(), "event": event, "decision": what });
    let session = clean_session(input["session_id"].as_str().unwrap_or(""));
    if let Decision::Yield(u) = &d {
        // The level was not met and the hook lets go: said in the log and kept for the indicator.
        line["unvalidated"] = json!(true);
        line["reason"] = json!(u.reason);
        line["unmet"] = json!(u.unmet);
        let detail = u.detail.chars().filter(|c| !c.is_control()).take(200).collect();
        write_mark(dir, pane, &Mark { t: now, session, event: event.to_string(), level: level.as_str().into(), reason: u.reason.clone(), detail, unmet: u.unmet.into() });
    } else if matches!(event, "Stop" | "PreToolUse") {
        if event == "Stop" && d == Decision::Allow && risk(&turn, &cfg).is_some() && standing(level, &turn, &cfg).one_family {
            line["oneFamily"] = json!(true);
        }
        // A consult answered since the hook last let go (or the pane runs another session): no longer unvalidated.
        if let Some(m) = read_mark(dir, pane) {
            if !mark_stands(&m, Some(&session).filter(|s| !s.is_empty()).map(String::as_str), &turn, level, &cfg) {
                clear_mark(dir, pane);
            }
        }
    }
    if event != "UserPromptSubmit" && turn.seen == 0 {
        line["transcript"] = json!("unreadable");
    }
    if let Some(code) = tree {
        line["tree"] = json!(code);
    }
    line["ms"] = json!(started.elapsed().as_millis() as u64);
    log_line(dir, &line.to_string());
    render(&d).and_then(|s| serde_json::from_str(&s).ok())
}

/// The write barrier ([`crate::si_protect`]): a refusal with a generic reason and a code; the detail goes to the log.
fn barrier(input: &Value, dir: &Path, tool: &str) -> Option<Value> {
    let started = std::time::Instant::now();
    let cwd = input["cwd"].as_str().unwrap_or("");
    let hit = crate::si_protect::write_hit(tool, &input["tool_input"], cwd, &crate::si_protect::protected_dirs(dir), &crate::si_protect::Homes::from_env())?;
    let code = crate::si_protect::DENY_CODE;
    let pane = input["orchestra_pane"].as_str().map(str::to_string).or_else(|| std::env::var(PANE_ENV).ok()).filter(|p| valid_pane_id(p)).unwrap_or_default();
    let detail: String = format!("{tool} writes {}", hit.target).chars().filter(|c| !c.is_control()).take(200).collect();
    let mut line = json!({ "t": now_secs(), "pane": pane, "event": "PreToolUse", "decision": "deny", "code": code, "detail": detail });
    if input["agent_id"].as_str().is_some_and(|s| !s.is_empty()) {
        line["subagent"] = json!(true);
    }
    line["ms"] = json!(started.elapsed().as_millis() as u64);
    log_line(dir, &line.to_string());
    let reason = format!("[Orchestra] Refused: this call would change Orchestra's own files (the Super Intelligence mode, its programs or the guard rules), which agents may not change. Leave them as they are; the user changes them in Orchestra. Code {code}.");
    render(&Decision::Deny(reason)).and_then(|s| serde_json::from_str(&s).ok())
}

/// `orchestra.exe --si-hook <si dir>` (Claude Code's hooks): reads the hook JSON on stdin, prints the decision and
/// exits 0. A thin wrapper over [`hook_decide`]. Always 0: any failure (panic included) allows.
pub fn run_hook(args: &[String]) -> i32 {
    let _ = std::panic::catch_unwind(|| {
        let Some(si_dir) = args.get(2).map(PathBuf::from) else { return };
        let mut stdin = String::new();
        if std::io::stdin().take(8 * 1024 * 1024).read_to_string(&mut stdin).is_err() {
            return;
        }
        let Ok(mut input) = serde_json::from_str::<Value>(&stdin) else { return };
        // A Claude pane is known by its environment only.
        if let Some(o) = input.as_object_mut() {
            o.remove("orchestra_pane");
        }
        if let Some(out) = hook_decide(&input, &si_dir) {
            let _ = std::io::stdout().write_all(out.to_string().as_bytes());
            let _ = std::io::stdout().flush();
        }
    });
    0
}

// ---------- settings file with the hooks ----------

/// The tools the PreToolUse hook sees: launches (the plan check) and the file and shell tools (the write barrier,
/// decided from the call alone: [`crate::si_protect`]).
pub const PRE_TOOL_MATCHER: &str = "Agent|Task|Workflow|Write|Edit|MultiEdit|NotebookEdit|Bash|PowerShell";
/// Second Opinion's advisor calls (the server may be registered with a prefix, e.g. by a plugin): the snapshot of the
/// work tree the consult is checked against. A regular expression for Claude Code (it has `.`), anchored. The same
/// names [`consult_of`] accepts.
pub const CONSULT_MATCHER: &str = "^mcp__.*second[-_]opinion__ask(_panel)?$";

/// The `hooks` block: Orchestra's exe in exec form (no shell), with a short timeout.
pub fn hooks_json(exe: &Path, si_dir: &Path) -> Value {
    let cmd = exe.to_string_lossy().replace('\\', "/");
    let dir = si_dir.to_string_lossy().replace('\\', "/");
    let hook = json!({ "type": "command", "command": cmd, "args": [HOOK_FLAG, dir], "timeout": 10 });
    json!({
        "Stop": [{ "hooks": [hook] }],
        "UserPromptSubmit": [{ "hooks": [hook] }],
        "PreToolUse": [{ "matcher": PRE_TOOL_MATCHER, "hooks": [hook] }, { "matcher": CONSULT_MATCHER, "hooks": [hook] }],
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
    /// Consults that ANSWERED in this turn / in the session.
    pub turn: u32,
    pub session: u32,
    /// "idle" (nothing calls for a consult) | "due" (a risk signal and the level not met yet) | "blocked" (the hook
    /// already asked) | "pending" (an advisor asked for something and got no answer yet) | "ok" (consulted) |
    /// "unvalidated" (the hook let the pane go on without the level being met, and no consult answered since).
    pub state: String,
    /// Why a consult is required: "path" | "subagent" | "diff" | "failures" | "agents" | "long" | "edits".
    pub reason: Option<String>,
    pub reason_detail: Option<String>,
    /// What the level still lacks, while a consult is required: "none" (no consult) | "failed" (none answered) |
    /// "stale" (they came before the last code change) | "families" | "counts" | "cold" | "followup".
    pub unmet: Option<String>,
    /// The panel answered with ONE model family because one is all Second Opinion had.
    pub one_family: bool,
}

pub fn info_of(level: Level, cfg: &Config, turn: &Turn, live_calls: u32) -> SiInfo {
    let reason = risk(turn, cfg);
    let st = standing(level, turn, cfg);
    let answered = turn.consults.iter().filter(|c| c.answered()).count() as u32;
    let due = reason.is_some() && st.unmet.is_some();
    let state = if turn.needs_input {
        "pending"
    } else if due {
        if turn.stop_blocked || turn.launch_denied {
            "blocked"
        } else {
            "due"
        }
    } else if answered > 0 {
        "ok"
    } else {
        "idle"
    };
    SiInfo {
        level: level.as_str().into(),
        turn: answered,
        session: turn.session_consults.max(live_calls),
        state: state.into(),
        reason_detail: reason.as_ref().map(|r| r.detail().chars().take(200).collect()),
        unmet: st.unmet.filter(|_| reason.is_some()).map(|u| u.code().to_string()),
        one_family: st.one_family,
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
    let si = base.join("si");
    let cfg = read_config(&si);
    let level = cfg.level_of(pane);
    if level == Level::Off {
        return None;
    }
    let live = session.map(|s| live_calls(&crate::second_opinion::paths(base).data, s)).unwrap_or(0);
    let mut info = info_of(level, &cfg, turn, live);
    // The hook let this pane go on without the level being met and no consult answered since: that is what shows,
    // unless the hook is holding the agent again right now.
    if let Some(m) = read_mark(&si, pane).filter(|m| mark_stands(m, session, turn, level, &cfg)) {
        if !(info.state == "blocked" && turn.asked_t > m.t) {
            info.state = "unvalidated".into();
            if info.reason.is_none() && !m.reason.is_empty() {
                info.reason = Some(m.reason);
                info.reason_detail = Some(m.detail).filter(|d| !d.is_empty());
            }
            if info.unmet.is_none() && !m.unmet.is_empty() {
                info.unmet = Some(m.unmet);
            }
        }
    }
    Some(info)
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

/// Saves the config where the hooks read it and drops the "unvalidated" marks of panes that left the mode.
pub fn sync_in(si_dir: &Path, cfg: &Config) -> Result<(), String> {
    write_config(si_dir, cfg)?;
    prune_marks(si_dir, cfg);
    Ok(())
}

/// Saves the levels per pane and the trigger rules (sanitized) where the hooks read them.
#[tauri::command]
pub fn si_sync(app: tauri::AppHandle, config: Value) -> Result<(), String> {
    sync_in(&crate::store::base_dir(&app)?.join("si"), &Config::from_value(&config))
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
#[cfg(test)]
#[path = "si_mode_formality_tests.rs"]
mod formality_tests;
