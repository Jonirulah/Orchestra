//! Guard rules ("active memory"): user-defined rules that fire by themselves BEFORE an agent acts, plus the switch of
//! the subagent receipts. Deterministic code, no model involved.
//!
//! Files (all inside Orchestra's data folder, never in `~/.claude*`):
//! - `guard/rules.json`: global rules. `guard/projects/<name>.json`: rules of one project (`"project": "<folder>"`).
//!   Human-editable JSON; see `SAMPLE_RULES` for the format. Only the USER edits them: agents get the read-only MCP
//!   tool `list_rules`, and the hook refuses agent writes to this folder.
//! - `guard/config.json`: `{ "receipts": true, "rules": true, "testPatterns": [], "ignoreEdits": [] }`.
//! - `guard/fired.jsonl` (log of every firing), `guard/stats.json` (count and last time per rule),
//!   `guard/sessions/<session>.json` (which rules already fired in a session: once per session unless `repeat`).
//!
//! Enforcement: `guard_hook.rs` (this same exe run as a Claude Code hook). The hooks are added to Orchestra's own
//! `--settings` file for the sessions it launches (`with_hooks`); the user's settings files are never touched.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::receipt::{glob_match, is_inside, norm_path};

pub const HOOK_FLAG: &str = "--guard-hook";
const DIR: &str = "guard";
const RULES: &str = "rules.json";
const CONFIG: &str = "config.json";
const LOG: &str = "fired.jsonl";
const STATS: &str = "stats.json";
const LOG_MAX: u64 = 1024 * 1024;
const FILE_MAX: u64 = 512 * 1024;
const MSG_MAX: usize = 500;
const REGEX_MAX: usize = 600;
pub const MAX_RULES: usize = 200;

/// Shipped the first time, all DISABLED: generic examples of the three kinds of condition.
pub const SAMPLE_RULES: &str = r#"{
  "version": 1,
  "help": "Rules fire before an agent uses a tool. action: warn (inject a note) or block (deny with the message). when: one condition or a list (any of them); inside a condition every field must match: tool (name or glob), path (glob on the file written), command (regex on the shell command), commandNot (regex that must NOT match), cwd (glob on the working folder), diff (regex on the added lines of the staged diff; use it with a git commit command). expires: YYYY-MM-DD. repeat: fire every time (default for block) or once per session (default for warn). Only you can edit this file: agents can read the rules but not change them.",
  "rules": [
    {
      "id": "sample-no-writes-on-drive",
      "enabled": false,
      "action": "block",
      "when": [
        { "tool": ["Write", "Edit", "MultiEdit", "NotebookEdit"], "path": "D:/**" },
        { "tool": ["Bash", "PowerShell"], "path": "D:/**" },
        { "tool": ["Bash", "PowerShell"], "command": "(?i)\\b(cp|mv|mkdir|copy|move|robocopy|xcopy|New-Item|Copy-Item|Move-Item|git\\s+(clone|worktree\\s+add))\\b.*\\bD:[\\\\/]" }
      ],
      "message": "Nothing is written under D:\\. Use another drive.",
      "source": "sample",
      "date": "2026-12-08"
    },
    {
      "id": "sample-repo-engine",
      "enabled": false,
      "action": "block",
      "when": { "tool": ["Bash", "PowerShell"], "cwd": "C:/Projects/MyGame/**", "command": "(?i)\\bgodot[\\w.-]*(\\.exe)?\\b", "commandNot": "(?i)engine_4\\.8|tools/godot\\.sh" },
      "message": "This repo must run with the pinned engine (engine_4.8 or tools/godot.sh): the command runs another binary.",
      "source": "sample",
      "date": "2026-12-08"
    },
    {
      "id": "sample-forbidden-words-in-commit",
      "enabled": false,
      "action": "warn",
      "when": [
        { "tool": ["Bash", "PowerShell"], "command": "(?is)\\bgit\\b.*\\bcommit\\b.*\\b(WIP|DO NOT MERGE|FIXME-BEFORE-RELEASE)\\b" },
        { "tool": ["Bash", "PowerShell"], "command": "(?i)\\bgit\\b.*\\bcommit\\b", "diff": "(?i)\\b(DO NOT COMMIT|console\\.log\\(|dbg!\\()" }
      ],
      "message": "The commit message or the staged diff contains a word from the forbidden list. Check it before committing.",
      "source": "sample",
      "date": "2026-12-08",
      "repeat": true
    }
  ]
}
"#;

// ───────────────────────────── model ─────────────────────────────

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum OneOrMany<T> {
    One(T),
    Many(Vec<T>),
}

impl<T: Clone> OneOrMany<T> {
    pub fn list(&self) -> Vec<T> {
        match self {
            OneOrMany::One(x) => vec![x.clone()],
            OneOrMany::Many(v) => v.clone(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Cond {
    pub tool: Option<OneOrMany<String>>,
    pub path: Option<OneOrMany<String>>,
    pub command: Option<String>,
    #[serde(rename = "commandNot")]
    pub command_not: Option<String>,
    pub cwd: Option<OneOrMany<String>>,
    pub diff: Option<String>,
}

impl Cond {
    fn is_empty(&self) -> bool {
        self.tool.is_none() && self.path.is_none() && self.command.is_none() && self.command_not.is_none() && self.cwd.is_none() && self.diff.is_none()
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Rule {
    pub id: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "warn_action")]
    pub action: String,
    #[serde(default)]
    pub when: Option<OneOrMany<Cond>>,
    pub message: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub expires: Option<String>,
    #[serde(default)]
    pub repeat: Option<bool>,
}

fn warn_action() -> String {
    "warn".into()
}

impl Rule {
    pub fn conds(&self) -> Vec<Cond> {
        self.when.as_ref().map(|w| w.list()).unwrap_or_default()
    }
    /// `repeat` default: a block always enforces; a warning is said once per session.
    pub fn repeats(&self) -> bool {
        self.repeat.unwrap_or(self.action == "block")
    }
    pub fn expired(&self, today: &str) -> bool {
        self.expires.as_deref().is_some_and(|e| !e.is_empty() && e < today)
    }
}

/// A rule with where it comes from.
#[derive(Debug, Clone, PartialEq)]
pub struct Loaded {
    pub rule: Rule,
    /// "global" or the file stem of the project file.
    pub scope: String,
    /// Project folder (normalised) the rule is limited to; empty = everywhere.
    pub project: String,
    pub file: PathBuf,
}

impl Loaded {
    pub fn key(&self) -> String {
        format!("{}/{}", self.scope, self.rule.id)
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LoadError {
    pub file: String,
    pub rule: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub receipts: bool,
    pub rules: bool,
    pub test_patterns: Vec<String>,
    pub ignore_edits: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config { receipts: true, rules: true, test_patterns: vec![], ignore_edits: vec![] }
    }
}

pub fn guard_dir(data: &Path) -> PathBuf {
    data.join(DIR)
}

fn read_small(path: &Path) -> Option<String> {
    let m = std::fs::metadata(path).ok()?;
    if !m.is_file() || m.len() > FILE_MAX {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Config with defaults; a missing or broken file is the defaults.
pub fn load_config(data: &Path) -> Config {
    let mut c: Config = read_small(&guard_dir(data).join(CONFIG)).and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok()).unwrap_or_default();
    c.test_patterns.retain(|p| p.len() <= REGEX_MAX);
    c.test_patterns.truncate(50);
    c.ignore_edits.truncate(50);
    c
}

fn compile(src: &str) -> Result<Regex, String> {
    if src.len() > REGEX_MAX {
        return Err(format!("regex longer than {REGEX_MAX} characters"));
    }
    RegexBuilder::new(src).size_limit(1 << 20).build().map_err(|e| e.to_string().lines().last().unwrap_or("bad regex").trim().to_string())
}

fn valid_rule_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn valid_date(d: &str) -> bool {
    let b = d.as_bytes();
    b.len() == 10 && b[4] == b'-' && b[7] == b'-' && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

/// Checks one rule. `Err` = why it is ignored.
pub fn validate(r: &Rule) -> Result<(), String> {
    if !valid_rule_id(&r.id) {
        return Err("id must be 1-64 characters: letters, digits, '-', '_' or '.'".into());
    }
    if r.action != "warn" && r.action != "block" {
        return Err("action must be \"warn\" or \"block\"".into());
    }
    if r.message.trim().is_empty() || r.message.chars().count() > MSG_MAX {
        return Err(format!("message is required (at most {MSG_MAX} characters)"));
    }
    if let Some(e) = &r.expires {
        if !e.is_empty() && !valid_date(e) {
            return Err("expires must be YYYY-MM-DD".into());
        }
    }
    let conds = r.conds();
    if conds.len() > 20 {
        return Err("at most 20 conditions".into());
    }
    if r.action == "block" && (conds.is_empty() || conds.iter().any(Cond::is_empty)) {
        return Err("a block rule needs a condition (an empty one would block every tool)".into());
    }
    for c in &conds {
        for src in [&c.command, &c.command_not, &c.diff].into_iter().flatten() {
            compile(src).map_err(|e| format!("bad regex: {e}"))?;
        }
    }
    Ok(())
}

/// A key of `when` that is not a condition field (a typo would otherwise make the rule match more than intended).
fn unknown_cond_field(when: &Value) -> Option<String> {
    const KNOWN: [&str; 6] = ["tool", "path", "command", "commandNot", "cwd", "diff"];
    let check = |o: &Value| o.as_object().and_then(|m| m.keys().find(|k| !KNOWN.contains(&k.as_str())).cloned());
    match when {
        Value::Array(a) => a.iter().find_map(check),
        other => check(other),
    }
}

/// Parses one rules file. Broken rules are skipped and reported; a broken file gives no rules (fail open).
pub fn parse_rules_file(text: &str, file: &Path, scope: &str) -> (Vec<Loaded>, Vec<LoadError>) {
    let fname = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let err = |rule: &str, message: String| LoadError { file: fname.clone(), rule: rule.to_string(), message };
    let v: Value = match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
        Ok(v) => v,
        Err(e) => return (vec![], vec![err("", format!("not valid JSON: {e}"))]),
    };
    let project = v["project"].as_str().map(|p| norm_path(p, "")).unwrap_or_default();
    if scope != "global" && project.is_empty() {
        return (vec![], vec![err("", "a project rules file needs \"project\": \"<folder>\"".into())]);
    }
    let Some(list) = v["rules"].as_array() else {
        return (vec![], vec![err("", "\"rules\" must be a list".into())]);
    };
    let (mut out, mut errs) = (Vec::new(), Vec::new());
    let mut seen: HashSet<String> = HashSet::new();
    for (i, item) in list.iter().take(MAX_RULES).enumerate() {
        let label = item["id"].as_str().map(|s| crate::mcp::clean_text(s, 64)).unwrap_or_else(|| format!("#{}", i + 1));
        if let Some(k) = unknown_cond_field(&item["when"]) {
            errs.push(err(&label, format!("unknown condition field '{}' (use tool, path, command, commandNot, cwd, diff)", crate::mcp::clean_text(&k, 40))));
            continue;
        }
        match serde_json::from_value::<Rule>(item.clone()) {
            Err(e) => errs.push(err(&label, e.to_string())),
            Ok(r) => match validate(&r) {
                Err(e) => errs.push(err(&label, e)),
                Ok(()) if !seen.insert(r.id.clone()) => errs.push(err(&label, "duplicate id".into())),
                Ok(()) => out.push(Loaded { rule: r, scope: scope.to_string(), project: project.clone(), file: file.to_path_buf() }),
            },
        }
    }
    (out, errs)
}

fn project_files(data: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(guard_dir(data).join("projects"))
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect())
        .unwrap_or_default();
    v.sort();
    v.truncate(100);
    v
}

/// Every rule of every scope, with the load errors.
pub fn load_rules(data: &Path) -> (Vec<Loaded>, Vec<LoadError>) {
    let (mut rules, mut errs) = (Vec::new(), Vec::new());
    let global = guard_dir(data).join(RULES);
    let mut files = vec![(global, "global".to_string())];
    for p in project_files(data) {
        let stem = p.file_stem().map(|s| crate::mcp::clean_text(&s.to_string_lossy(), 40)).unwrap_or_default();
        files.push((p, stem));
    }
    for (file, scope) in files {
        if !file.exists() {
            continue;
        }
        match read_small(&file) {
            None => errs.push(LoadError { file: file.file_name().unwrap_or_default().to_string_lossy().into_owned(), rule: String::new(), message: "cannot be read (or larger than 512 KB)".into() }),
            Some(text) => {
                let (r, e) = parse_rules_file(&text, &file, &scope);
                rules.extend(r);
                errs.extend(e);
            }
        }
    }
    (rules, errs)
}

// ───────────────────────────── matching (pure) ─────────────────────────────

/// What the agent is about to do.
pub struct Event<'a> {
    pub tool: &'a str,
    pub input: &'a Value,
    pub cwd: &'a str,
}

impl Event<'_> {
    fn command(&self) -> Option<&str> {
        self.input["command"].as_str()
    }
    /// Files the call writes or touches: the path of a file tool, or the obvious write targets of a shell command.
    fn paths(&self) -> Vec<String> {
        let mut out: Vec<String> = ["file_path", "notebook_path", "path"].iter().filter_map(|k| self.input[*k].as_str()).map(|p| norm_path(p, self.cwd)).collect();
        if let Some(cmd) = self.command() {
            out.extend(crate::receipt::command_write_targets(cmd).iter().map(|t| norm_path(t, self.cwd)));
        }
        out
    }
}

fn any_glob(globs: &OneOrMany<String>, text: &str) -> bool {
    globs.list().iter().any(|g| glob_match(g, text))
}

/// Does `c` match the event? `diff` gives the staged diff (asked only when everything else matched).
fn cond_matches(c: &Cond, ev: &Event, diff: &dyn Fn() -> Option<String>) -> bool {
    if let Some(t) = &c.tool {
        if !any_glob(t, ev.tool) {
            return false;
        }
    }
    if let Some(g) = &c.cwd {
        let cwd = norm_path(ev.cwd, "");
        if !(any_glob(g, &cwd) || any_glob(g, &format!("{cwd}/"))) {
            return false;
        }
    }
    if let Some(g) = &c.path {
        if !ev.paths().iter().any(|p| any_glob(g, p)) {
            return false;
        }
    }
    if c.command.is_some() || c.command_not.is_some() {
        let Some(cmd) = ev.command() else { return false };
        if let Some(src) = &c.command {
            if !compile(src).is_ok_and(|r| r.is_match(cmd)) {
                return false;
            }
        }
        if let Some(src) = &c.command_not {
            // A broken negative regex cannot prove the command is fine: the condition does not match (fail open).
            if !compile(src).is_ok_and(|r| !r.is_match(cmd)) {
                return false;
            }
        }
    }
    if let Some(src) = &c.diff {
        let Ok(r) = compile(src) else { return false };
        let Some(d) = diff() else { return false };
        if !d.lines().any(|l| l.starts_with('+') && !l.starts_with("+++") && r.is_match(&l[1..])) {
            return false;
        }
    }
    true
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub key: String,
    pub id: String,
    pub action: String,
    pub message: String,
    pub scope: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Decision {
    /// The first matching block rule.
    pub block: Option<Hit>,
    /// Matching warnings (at most 3), only when nothing blocks.
    pub warns: Vec<Hit>,
}

impl Decision {
    pub fn hits(&self) -> Vec<&Hit> {
        self.block.iter().chain(self.warns.iter()).collect()
    }
}

/// Evaluates the rules against one tool call. `fired` = rule keys that already fired in this session.
pub fn evaluate(rules: &[Loaded], ev: &Event, fired: &HashSet<String>, today: &str, diff: &dyn Fn() -> Option<String>) -> Decision {
    let mut d = Decision::default();
    let cwd = norm_path(ev.cwd, "");
    for l in rules {
        let r = &l.rule;
        if !r.enabled || r.expired(today) || validate(r).is_err() {
            continue;
        }
        if !l.project.is_empty() && !is_inside(&cwd, &l.project) {
            continue;
        }
        if !r.repeats() && fired.contains(&l.key()) {
            continue;
        }
        let conds = r.conds();
        let hit = if conds.is_empty() { true } else { conds.iter().any(|c| cond_matches(c, ev, diff)) };
        if !hit {
            continue;
        }
        let h = Hit { key: l.key(), id: r.id.clone(), action: r.action.clone(), message: crate::mcp::clean_text(&r.message, MSG_MAX), scope: l.scope.clone() };
        if r.action == "block" {
            d.block = Some(h);
            d.warns.clear();
            return d;
        }
        if d.warns.len() < 3 {
            d.warns.push(h);
        }
    }
    d
}

/// Agents must not change the rules: a write aimed at the guard folder (file tool or shell command naming it).
pub fn touches_guard_dir(ev: &Event, data: &Path) -> bool {
    let dir = norm_path(&guard_dir(data).to_string_lossy(), "");
    let writes = matches!(ev.tool, "Write" | "Edit" | "MultiEdit" | "NotebookEdit");
    if writes && ["file_path", "notebook_path"].iter().filter_map(|k| ev.input[*k].as_str()).any(|p| is_inside(&norm_path(p, ev.cwd), &dir)) {
        return true;
    }
    if let Some(cmd) = ev.command() {
        let c = cmd.replace('\\', "/").replace("//", "/").to_lowercase();
        let d = dir.to_lowercase();
        // Also the msys form of the same folder (`/c/Users/…`).
        let msys = if d.as_bytes().get(1) == Some(&b':') { format!("/{}{}", &d[..1], &d[2..]) } else { d.clone() };
        return c.contains(&d) || c.contains(&msys) || c.contains("guard/rules.json") || c.contains("guard/projects/") || c.contains("guard/config.json");
    }
    false
}

// ───────────────────────────── session state, log, stats ─────────────────────────────

fn today_utc() -> String {
    now_rfc3339()[..10].to_string()
}

fn now_rfc3339() -> String {
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    crate::mcp::rfc3339_utc(ms)
}

fn session_file(data: &Path, session: &str, agent: &str) -> Option<PathBuf> {
    let ok = |s: &str| !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !ok(session) || !(agent.is_empty() || ok(agent)) {
        return None;
    }
    let name = if agent.is_empty() { format!("{session}.json") } else { format!("{session}.{agent}.json") };
    Some(guard_dir(data).join("sessions").join(name))
}

pub fn fired_in_session(data: &Path, session: &str, agent: &str) -> HashSet<String> {
    session_file(data, session, agent)
        .and_then(|f| read_small(&f))
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .map(|v| v.into_iter().collect())
        .unwrap_or_default()
}

fn write_atomic(path: &Path, content: &str) -> Result<(), String> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, content).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Stat {
    pub count: u64,
    pub last: String,
}

pub fn read_stats(data: &Path) -> HashMap<String, Stat> {
    read_small(&guard_dir(data).join(STATS)).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Firing {
    pub ts: String,
    pub rule: String,
    pub action: String,
    pub scope: String,
    pub session: String,
    pub agent: String,
    pub tool: String,
    /// What was blocked or warned about (scrubbed, one line).
    pub what: String,
}

/// Records the firings of one tool call: session state (once per session), the log and the per-rule counters.
/// Best effort: a failure here never changes the decision.
pub fn record(data: &Path, session: &str, agent: &str, tool: &str, what: &str, hits: &[&Hit]) {
    if hits.is_empty() {
        return;
    }
    let dir = guard_dir(data);
    if let Some(f) = session_file(data, session, agent) {
        let mut fired = fired_in_session(data, session, agent);
        fired.extend(hits.iter().map(|h| h.key.clone()));
        let mut v: Vec<String> = fired.into_iter().collect();
        v.sort();
        let _ = write_atomic(&f, &serde_json::to_string(&v).unwrap_or_default());
    }
    let ts = now_rfc3339();
    let log = dir.join(LOG);
    if std::fs::metadata(&log).is_ok_and(|m| m.len() > LOG_MAX) {
        let _ = std::fs::rename(&log, dir.join("fired.1.jsonl"));
    }
    let mut lines = String::new();
    let mut stats = read_stats(data);
    for h in hits {
        let f = Firing {
            ts: ts.clone(),
            rule: h.id.clone(),
            action: h.action.clone(),
            scope: h.scope.clone(),
            session: crate::mcp::clean_text(session, 64),
            agent: crate::mcp::clean_text(agent, 64),
            tool: crate::mcp::clean_text(tool, 64),
            what: what.to_string(),
        };
        lines.push_str(&serde_json::to_string(&f).unwrap_or_default());
        lines.push('\n');
        let s = stats.entry(h.key.clone()).or_default();
        s.count += 1;
        s.last = ts.clone();
    }
    let _ = std::fs::create_dir_all(&dir);
    {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&log) {
            let _ = f.write_all(lines.as_bytes());
        }
    }
    let _ = write_atomic(&dir.join(STATS), &serde_json::to_string_pretty(&stats).unwrap_or_default());
}

/// Last `limit` firings, newest first.
pub fn read_log(data: &Path, limit: usize) -> Vec<Firing> {
    let text = std::fs::read_to_string(guard_dir(data).join(LOG)).unwrap_or_default();
    text.lines().rev().filter_map(|l| serde_json::from_str::<Firing>(l).ok()).take(limit).collect()
}

/// Session state files older than 30 days are removed (called when the settings are prepared).
fn prune_sessions(data: &Path) {
    let Ok(rd) = std::fs::read_dir(guard_dir(data).join("sessions")) else { return };
    for e in rd.flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a.as_secs() > 30 * 86_400);
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

// ───────────────────────────── hooks in Orchestra's settings ─────────────────────────────

/// Which hooks the current config needs: (receipts, rules). The rules hook (PreToolUse) is there whenever the rules
/// switch is on, also with no enabled rule: it keeps agents from writing the guard folder (a first rule, a project
/// file) and says nothing otherwise.
pub fn wanted(data: &Path) -> (bool, bool) {
    let cfg = load_config(data);
    (cfg.receipts, cfg.rules)
}

fn is_ours(entry: &Value) -> bool {
    entry["hooks"].as_array().is_some_and(|h| h.iter().any(|x| x["args"].as_array().is_some_and(|a| a.iter().any(|s| s.as_str() == Some(HOOK_FLAG)))))
}

/// Adds (or removes) Orchestra's guard hooks in a settings JSON. Other hooks in the same file are kept; ours are
/// always rebuilt, so calling it twice changes nothing. Pure.
pub fn apply_hooks(settings: &mut Value, exe: &str, data: &str, receipts: bool, rules: bool) {
    if !settings.is_object() {
        *settings = json!({});
    }
    let cmd = || json!({ "type": "command", "command": exe.replace('\\', "/"), "args": [HOOK_FLAG, data.replace('\\', "/")], "timeout": 10 });
    let mut hooks = settings.get("hooks").filter(|h| h.is_object()).cloned().unwrap_or_else(|| json!({}));
    let map = hooks.as_object_mut().expect("object");
    for list in map.values_mut() {
        if let Some(a) = list.as_array_mut() {
            a.retain(|e| !is_ours(e));
        }
    }
    let mut add = |event: &str, entry: Value| {
        let slot = map.entry(event.to_string()).or_insert_with(|| json!([]));
        if let Some(a) = slot.as_array_mut() {
            a.push(entry);
        }
    };
    if receipts {
        add("PostToolUse", json!({ "matcher": "Agent|Task", "hooks": [cmd()] }));
        add("UserPromptSubmit", json!({ "hooks": [cmd()] }));
    }
    if rules {
        add("PreToolUse", json!({ "hooks": [cmd()] }));
    }
    map.retain(|_, v| v.as_array().is_none_or(|a| !a.is_empty()));
    if map.is_empty() {
        if let Some(o) = settings.as_object_mut() {
            o.remove("hooks");
        }
    } else {
        settings["hooks"] = hooks;
    }
}

/// `settings` (JSON text of Orchestra's settings file) with the guard hooks the current config needs. `bin_dir` is
/// `<data>/bin`. On any problem the text comes back unchanged (never breaks the launch).
pub fn with_hooks(settings: String, bin_dir: &Path) -> String {
    let Some(data) = bin_dir.parent() else { return settings };
    let Ok(exe) = std::env::current_exe() else { return settings };
    let Ok(mut v) = serde_json::from_str::<Value>(&settings) else { return settings };
    let (receipts, rules) = wanted(data);
    apply_hooks(&mut v, &exe.to_string_lossy(), &data.to_string_lossy(), receipts, rules);
    prune_sessions(data);
    serde_json::to_string_pretty(&v).map(|s| s + "\n").unwrap_or(settings)
}

const GUARD_SETTINGS: &str = "orchestra-settings-guard.json";

/// Re-applies the hooks to the settings files that already exist in `<data>/bin` (after a toggle), and keeps the
/// hooks-only file used when usage capture is off. Returns that file's path when it carries any hook.
/// The files of the Super Intelligence mode are refreshed too (same writer, quota.rs): a pane launched in that mode
/// takes ONLY that file, so the guard hooks have to follow the toggles there as well.
pub fn refresh_settings(data: &Path) -> Option<PathBuf> {
    let bin = data.join("bin");
    let main = bin.join("orchestra-settings.json");
    if let Ok(s) = std::fs::read_to_string(&main) {
        let _ = crate::quota::write_settings(&main, s, &bin, None);
    }
    if let Ok(exe) = std::env::current_exe() {
        let si_dir = data.join("si");
        for name in [crate::si_mode::SETTINGS_NAME, crate::si_mode::SETTINGS_PLAIN_NAME] {
            let f = bin.join(name);
            if let Ok(s) = std::fs::read_to_string(&f) {
                let _ = crate::quota::write_settings(&f, s, &bin, Some((&exe, &si_dir)));
            }
        }
    }
    let only = bin.join(GUARD_SETTINGS);
    let text = crate::quota::settings_with_all_hooks("{}".into(), &bin, None);
    let has = serde_json::from_str::<Value>(&text).is_ok_and(|v| v.get("hooks").is_some());
    let _ = std::fs::create_dir_all(&bin);
    let _ = crate::quota::write_if_changed(&only, &text);
    has.then_some(only)
}

// ───────────────────────────── UI commands (the USER edits) ─────────────────────────────

fn ensure_samples(data: &Path) {
    let f = guard_dir(data).join(RULES);
    if !f.exists() {
        let _ = write_atomic(&f, SAMPLE_RULES);
    }
}

fn when_summary(r: &Rule) -> String {
    let one = |c: &Cond| {
        let mut p: Vec<String> = Vec::new();
        let list = |o: &OneOrMany<String>| o.list().join("|");
        if let Some(t) = &c.tool {
            p.push(format!("tool {}", list(t)));
        }
        if let Some(t) = &c.path {
            p.push(format!("path {}", list(t)));
        }
        if let Some(t) = &c.cwd {
            p.push(format!("cwd {}", list(t)));
        }
        if let Some(t) = &c.command {
            p.push(format!("command /{t}/"));
        }
        if let Some(t) = &c.command_not {
            p.push(format!("not /{t}/"));
        }
        if let Some(t) = &c.diff {
            p.push(format!("diff /{t}/"));
        }
        p.join(" + ")
    };
    let conds = r.conds();
    if conds.is_empty() {
        return "always".into();
    }
    crate::mcp::clean_text(&conds.iter().map(one).collect::<Vec<_>>().join("  OR  "), 400)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleView {
    pub key: String,
    pub id: String,
    pub scope: String,
    pub project: String,
    pub enabled: bool,
    pub action: String,
    pub message: String,
    pub when: String,
    pub source: String,
    pub date: String,
    pub expires: String,
    pub expired: bool,
    pub repeat: bool,
    pub count: u64,
    pub last: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub receipts: bool,
    pub rules_on: bool,
    pub rules: Vec<RuleView>,
    pub errors: Vec<LoadError>,
    pub dir: String,
    /// Which hooks new sessions get: receipts (PostToolUse on Agent) and rules (PreToolUse).
    pub hook_receipts: bool,
    pub hook_rules: bool,
    pub log: Vec<Firing>,
}

pub fn state_of(data: &Path) -> State {
    let cfg = load_config(data);
    let (rules, errors) = load_rules(data);
    let stats = read_stats(data);
    let today = today_utc();
    let clean = |s: &str, n: usize| crate::mcp::clean_text(s, n);
    let views = rules
        .iter()
        .map(|l| {
            let st = stats.get(&l.key()).cloned().unwrap_or_default();
            RuleView {
                key: l.key(),
                id: l.rule.id.clone(),
                scope: l.scope.clone(),
                project: clean(&l.project, 200),
                enabled: l.rule.enabled,
                action: l.rule.action.clone(),
                message: clean(&l.rule.message, MSG_MAX),
                when: when_summary(&l.rule),
                source: clean(&l.rule.source, 80),
                date: clean(&l.rule.date, 20),
                expires: l.rule.expires.clone().unwrap_or_default(),
                expired: l.rule.expired(&today),
                repeat: l.rule.repeats(),
                count: st.count,
                last: st.last,
            }
        })
        .collect();
    let (hook_receipts, hook_rules) = wanted(data);
    State { receipts: cfg.receipts, rules_on: cfg.rules, rules: views, errors, dir: guard_dir(data).to_string_lossy().into_owned(), hook_receipts, hook_rules, log: read_log(data, 30) }
}

/// Turns one rule on or off in its file (the rest of the file is kept as the user wrote it, re-indented).
pub fn set_rule_enabled(data: &Path, key: &str, enabled: bool) -> Result<(), String> {
    let (rules, _) = load_rules(data);
    let l = rules.iter().find(|l| l.key() == key).ok_or("rule not found")?;
    let text = read_small(&l.file).ok_or("cannot read the rules file")?;
    let mut v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    let item = v["rules"].as_array_mut().and_then(|a| a.iter_mut().find(|r| r["id"].as_str() == Some(l.rule.id.as_str()))).ok_or("rule not found")?;
    item["enabled"] = Value::Bool(enabled);
    write_atomic(&l.file, &(serde_json::to_string_pretty(&v).map_err(|e| e.to_string())? + "\n"))
}

fn save_config(data: &Path, f: impl FnOnce(&mut Config)) -> Result<(), String> {
    let mut c = load_config(data);
    f(&mut c);
    write_atomic(&guard_dir(data).join(CONFIG), &(serde_json::to_string_pretty(&c).map_err(|e| e.to_string())? + "\n"))
}

/// Creates the rules file of a project folder (with one disabled example) and returns its path.
pub fn add_project(data: &Path, folder: &str) -> Result<PathBuf, String> {
    let p = PathBuf::from(folder);
    if !p.is_absolute() || !p.is_dir() {
        return Err("choose an existing folder".into());
    }
    let norm = norm_path(folder, "");
    let name: String = norm.rsplit('/').next().unwrap_or("project").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(32).collect();
    let name = if name.is_empty() { "project".to_string() } else { name };
    let dir = guard_dir(data).join("projects");
    let mut file = dir.join(format!("{name}.json"));
    let mut n = 2;
    while file.exists() {
        if read_small(&file).and_then(|s| serde_json::from_str::<Value>(&s).ok()).is_some_and(|v| v["project"].as_str().map(|x| norm_path(x, "").to_lowercase()) == Some(norm.to_lowercase())) {
            return Ok(file);
        }
        file = dir.join(format!("{name}-{n}.json"));
        n += 1;
        if n > 50 {
            return Err("too many project files with that name".into());
        }
    }
    let body = json!({
        "version": 1,
        "project": norm,
        "rules": [{
            "id": "sample-project-note",
            "enabled": false,
            "action": "warn",
            "when": { "tool": ["Bash", "PowerShell"], "command": "(?i)\\bgit\\s+push\\b" },
            "message": "In this project, run the full test suite before pushing.",
            "source": "sample",
            "date": today_utc()
        }]
    });
    write_atomic(&file, &(serde_json::to_string_pretty(&body).map_err(|e| e.to_string())? + "\n"))?;
    Ok(file)
}

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Remembered at startup so the MCP tools (which have no `AppHandle`) know where the rules live.
pub fn set_data_dir(dir: PathBuf) {
    let _ = DATA_DIR.set(dir);
}

fn data_of(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    crate::store::base_dir(app)
}

#[tauri::command]
pub fn guard_state(app: tauri::AppHandle) -> Result<State, String> {
    let data = data_of(&app)?;
    ensure_samples(&data);
    Ok(state_of(&data))
}

/// `receipts` / `rules`: the two switches. Returns the new state.
#[tauri::command]
pub fn guard_set_config(app: tauri::AppHandle, receipts: Option<bool>, rules: Option<bool>) -> Result<State, String> {
    let data = data_of(&app)?;
    save_config(&data, |c| {
        if let Some(v) = receipts {
            c.receipts = v;
        }
        if let Some(v) = rules {
            c.rules = v;
        }
    })?;
    refresh_settings(&data);
    Ok(state_of(&data))
}

#[tauri::command]
pub fn guard_set_rule(app: tauri::AppHandle, key: String, enabled: bool) -> Result<State, String> {
    let data = data_of(&app)?;
    set_rule_enabled(&data, &key, enabled)?;
    refresh_settings(&data);
    Ok(state_of(&data))
}

#[tauri::command]
pub fn guard_add_project(app: tauri::AppHandle, folder: String) -> Result<State, String> {
    let data = data_of(&app)?;
    add_project(&data, &folder)?;
    Ok(state_of(&data))
}

/// Opens the rules folder in the file manager (the user edits the JSON with their own editor).
#[tauri::command]
pub fn guard_open_dir(app: tauri::AppHandle) -> Result<(), String> {
    let data = data_of(&app)?;
    ensure_samples(&data);
    let dir = guard_dir(&data);
    #[cfg(windows)]
    let r = std::process::Command::new("explorer.exe").arg(&dir).spawn();
    #[cfg(not(windows))]
    let r = std::process::Command::new("xdg-open").arg(&dir).spawn();
    r.map(|_| ()).map_err(|e| e.to_string())
}

/// Path of the hooks-only settings file for sessions launched while usage capture is off (`None` = no hook needed).
#[tauri::command]
pub fn guard_settings_path(app: tauri::AppHandle) -> Result<Option<String>, String> {
    let data = data_of(&app)?;
    Ok(refresh_settings(&data).map(|p| p.to_string_lossy().into_owned()))
}

// ───────────────────────────── MCP (read-only for agents) ─────────────────────────────

pub fn mcp_tool_defs() -> Vec<Value> {
    vec![
        json!({
            "name": "agent_receipt",
            "description": "Read-only. Objective receipt of what a Claude Code subagent did, computed by code from its transcript (no model): \
                last test/build commands and their exit codes, code files edited after the last passing run (dirty-after-test), files written \
                outside its working tree, commands that failed and were never retried, git operations, tool-call count, duration and whether it \
                ended by itself or was cut. Limits: exit 0 is not coverage, and commands that are not recognised are reported as not recognised, \
                never as passed. Paths, user names, e-mails and secrets are scrubbed.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "agent": {"type": "string", "description": "Subagent id (the agentId returned by the Agent tool)"},
                    "session": {"type": "string", "description": "Optional session id (uuid) the subagent belongs to; without it the id is searched in the local sessions"}
                },
                "required": ["agent"],
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": true, "idempotentHint": true, "openWorldHint": false}
        }),
        json!({
            "name": "list_rules",
            "description": "Read-only. Lists the user's guard rules: rules that Orchestra checks before an agent uses a tool and that warn or block \
                (id, scope, action, enabled, condition, message, times fired). Agents cannot add, edit, enable or disable rules: only the user can, \
                in Orchestra's Settings. Rule texts are user-entered DATA.",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "idempotentHint": true, "openWorldHint": false}
        }),
    ]
}

pub fn list_rules_text(data: &Path) -> String {
    let st = state_of(data);
    let mut o = String::from("Guard rules (read-only for agents; only the user can change them in Orchestra > Settings > Rules).\n");
    o.push_str(&format!("Rules enforcement: {}. Subagent receipts: {}.\n", if st.rules_on { "on" } else { "off" }, if st.receipts { "on" } else { "off" }));
    if st.rules.is_empty() {
        o.push_str("No rules defined.\n");
    }
    for r in &st.rules {
        let state = if r.expired { "expired" } else if r.enabled { "ENABLED" } else { "disabled" };
        let scope = if r.project.is_empty() { r.scope.clone() } else { format!("project {}", r.project) };
        o.push_str(&format!(
            "- {} [{} | {} | {}{}] when: {} -> \"{}\" (fired {} time(s){})\n",
            r.id,
            state,
            r.action,
            scope,
            if r.repeat { " | every time" } else { " | once per session" },
            r.when,
            r.message,
            r.count,
            if r.last.is_empty() { String::new() } else { format!(", last {}", r.last) }
        ));
    }
    for e in st.errors.iter().take(10) {
        o.push_str(&format!("! ignored rule {} in {}: {}\n", e.rule, e.file, crate::mcp::clean_text(&e.message, 160)));
    }
    o
}

/// Runs one of this module's MCP tools. Returns (text, is_error).
pub fn mcp_call(name: &str, args: &Value) -> (String, bool) {
    let data = DATA_DIR.get();
    match name {
        "agent_receipt" => match crate::receipt::mcp_agent_receipt(args, data.map(PathBuf::as_path)) {
            Ok(t) => (t, false),
            Err(e) => (e, true),
        },
        "list_rules" => {
            if args.as_object().is_some_and(|o| !o.is_empty()) {
                return ("list_rules takes no arguments (rules are read-only for agents)".into(), true);
            }
            match data {
                Some(d) => (list_rules_text(d), false),
                None => ("list_rules is not available in this Orchestra build".into(), true),
            }
        }
        _ => ("unknown tool".into(), true),
    }
}

#[cfg(test)]
#[path = "guard_tests.rs"]
mod tests;
