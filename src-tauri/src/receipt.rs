//! Subagent receipts: objective facts about what a subagent did, computed from its transcript
//! (`<session>/subagents/agent-<id>.jsonl`) with deterministic code. No model is involved (zero tokens).
//!
//! A receipt answers what a summary cannot be trusted on: which test/build commands ran last and how they ended,
//! whether code was edited AFTER the last passing run (`dirty-after-test`), files written outside the working
//! tree, commands that failed and were never retried, git operations, whether the agent ended by itself, whether its
//! own edits weakened the tests (`test-erosion`, receipt_erosion.rs) and whether it left risky edits that no consult
//! reviewed (`UNVALIDATED risky-edits`).
//!
//! Honest limits (also stated in the text given to agents):
//! - exit 0 is not coverage: a passing command says nothing about what it tested. A TEST run is a pass only when its
//!   output shows that at least one test ran (receipt_evidence.rs): "0 passed" and a silent exit 0 are `unknown`;
//! - a command that is not recognised is "not recognised", never "passed". A generic script (`run_all.sh`,
//!   `check_x.ps1`, Godot running a script) is a test or build run only when the project's own list says so
//!   (`testPatterns` in `guard/projects/<name>.json`, which agents cannot write); otherwise it is listed as "command,
//!   not counted as a test";
//! - an exit code hidden by a pipe (`cargo test | tail`) or by `;` / `||` is reported as masked, and the result is then
//!   read from well-known output markers or left as unknown;
//! - edits are the file tools (Write/Edit/MultiEdit/NotebookEdit) plus obvious shell writes (`>`, `sed -i`, `tee`,
//!   `Set-Content`, `Out-File`); a script that rewrites files is not seen. "0 code files" is therefore stated only
//!   when every call of the subagent is known to read and nothing else.
//!
//! Everything here is pure (`compute` over the transcript text) except `for_file`, `find_sub_file`,
//! `project_test_patterns` and `risk_for`, which read.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use serde::Serialize;
use serde_json::Value;

#[path = "receipt_erosion.rs"]
mod erosion;
#[path = "receipt_evidence.rs"]
pub(crate) mod evidence;

use erosion::Change;
use evidence::{Evidence, Failure};

/// Max bytes of a transcript that are analysed (the END of the file when it is larger).
pub const MAX_BYTES: u64 = 32 * 1024 * 1024;
const CMD_MAX: usize = 70;
const LIST_MAX: usize = 3;
/// Saved full outputs read per receipt (the hook must stay quick) and how much of the end of each.
const MAX_READS: usize = 16;
const TAIL_BYTES: u64 = 64 * 1024;
/// Longest pattern (a regex) taken from the owner's lists.
const PATTERN_MAX: usize = 300;
/// Bounds on what is read from the guard folder for the project patterns.
const PROJECT_FILES_MAX: usize = 64;
const PROJECT_PATTERNS_MAX: usize = 50;
const PROJECT_FILE_MAX: u64 = 512 * 1024;

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    /// Recognised command (scrubbed, clipped).
    pub cmd: String,
    /// "test" | "build"
    pub kind: String,
    /// "pass" | "fail" | "unknown"
    pub outcome: String,
    pub exit: Option<i32>,
    /// The exit code did not belong to this command (pipe, `;`, `||`, background).
    pub masked: bool,
    /// Why a test run that did not fail is not a pass: "zero" (its output says that no test ran), "none" (exit 0, but
    /// nothing in its output shows that a test ran) or "truncated" (Claude Code kept only the start of a long output and
    /// the whole could not be read).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct FailedCmd {
    pub cmd: String,
    pub exit: Option<i32>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct GitOp {
    pub op: String,
    pub count: u32,
    /// Dangerous variants seen: "force", "hard", "amend", "no-verify".
    pub flags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    pub agent: String,
    /// "self" (final answer), "cut" (stopped mid-work) or "running" (still writing).
    pub ended: String,
    pub tool_calls: u32,
    pub duration_secs: Option<u64>,
    /// Working tree used to decide what is "outside" (scrubbed).
    pub root: String,
    pub runs_total: u32,
    pub runs_passed: u32,
    pub runs_failed: u32,
    pub runs_unknown: u32,
    /// Last recognised test/build runs, oldest first (at most 5).
    pub runs: Vec<Run>,
    pub last_run: Option<Run>,
    /// The test run that proved nothing: the last one with `evidence` set that no passing test run came after.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unproven: Option<Run>,
    /// Distinct code files edited (state/notes files are not counted).
    pub code_edits: u32,
    /// Calls that could have changed files without the transcript showing it (a script, a formatter, an MCP tool, a
    /// nested agent). With none of them, `code_edits == 0` means that no code was edited.
    pub opaque_calls: u32,
    /// Code files edited after the last PASSING run (or after a run that never passed).
    pub dirty_after_test: Vec<String>,
    pub dirty_count: u32,
    pub outside: Vec<String>,
    pub outside_count: u32,
    pub failed_unretried: Vec<FailedCmd>,
    pub failed_count: u32,
    pub git: Vec<GitOp>,
    /// Shell commands that are not a recognised test/build (never counted as passed).
    pub unrecognised: u32,
    /// Scripts that look like test runs but are neither a known runner nor on the project's own list (scrubbed, at
    /// most 3): "command, not counted as a test".
    pub not_counted: Vec<String>,
    pub not_counted_count: u32,
    /// Test erosion in the subagent's own edits, worded and counted ("1 test file deleted", "2 assertion(s) removed").
    pub erosion: Vec<String>,
    pub erosion_files: Vec<String>,
    pub erosion_count: u32,
    /// Files of risky edits (the Super Intelligence mode's paths and sizes) with no Second Opinion consult after the
    /// last of them.
    pub risky: Vec<String>,
    pub risky_count: u32,
    /// "path", "diff" or "path+diff".
    pub risky_why: String,
    /// Size of the subagent's whole diff as the Super Intelligence mode counts it (set when risky edits are looked at).
    pub diff_lines: u32,
    pub diff_files: u32,
    /// Machine codes: dirty-after-test, last-run-failed, no-tests, exit-masked, zero-tests, no-test-evidence, output-truncated,
    /// test-erosion, risky-unvalidated, outside-writes, failed-unretried, cut, force-push, reset-hard, partial.
    pub warnings: Vec<String>,
}

/// What `compute` needs to know about the machine (kept out so the function stays pure and testable).
#[derive(Debug, Clone, Default)]
pub struct Ctx {
    pub agent: String,
    /// Working tree root (repo top level or the working directory). Empty = take the transcript's `cwd`.
    pub root: String,
    /// Other folders that never count as "outside" (temp folders).
    pub allowed: Vec<String>,
    /// Home folder, masked as `~`.
    pub home: String,
    pub users: Vec<String>,
    /// Extra user patterns (regex) that mark a shell command as a test run.
    pub extra_tests: Vec<String>,
    /// Extra globs of files that do not count as code edits.
    pub ignore_edits: Vec<String>,
    /// The file is still being written.
    pub running: bool,
    /// Only the end of a very large transcript was analysed.
    pub partial: bool,
    /// The harness itself reported a normal end (status "completed" of the Agent tool or of the task notification):
    /// stronger evidence than the transcript, whose last line may be a report tool or not flushed yet.
    pub finished: bool,
    /// The project's own test and build commands (the owner's list in `guard/projects/<name>.json`).
    pub project_tests: Vec<TestPattern>,
    /// What the Super Intelligence mode calls a risky edit. `None` = the mode is off for the agent that launched the
    /// subagent: risky edits are not looked at.
    pub risk: Option<Risk>,
    /// Orchestra's data folder. `for_file` reads the project's own test patterns from it (`compute` reads nothing).
    pub data_dir: Option<PathBuf>,
    /// The session's `tool-results` folder, where Claude Code saves the whole output of a command whose result it kept
    /// as a preview. `compute` reads the end of such a file only when it is inside this folder. `None` = never.
    pub outputs_dir: Option<PathBuf>,
}

/// One command of the project's own list: a generic script (`run_all.sh`, `check_x.ps1`) counts as a test or build run
/// only when the owner says so.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TestPattern {
    /// Regex on the shell command.
    pub command: String,
    /// "test" (a pass needs evidence that a test ran) or "build" (the exit code is the result).
    pub kind: String,
    /// Regex that proves a test ran in the output of this command. A numeric capture group must be above zero. Empty =
    /// the markers of the known runners.
    pub evidence: String,
}

/// The risk paths and thresholds of the Super Intelligence mode (the same config its hook reads).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Risk {
    pub globs: Vec<String>,
    pub max_lines: u32,
    pub max_files: u32,
}

impl Risk {
    pub fn from_si(cfg: &crate::si_mode::Config) -> Risk {
        Risk { globs: cfg.globs.clone(), max_lines: cfg.max_lines, max_files: cfg.max_files }
    }
}

/// What counts as a risky edit for a subagent launched from `pane`: the Super Intelligence config, when the mode is on
/// for that pane. `pane: None` (the caller does not say which agent launched it: the MCP tool) = when the mode is on for
/// any pane. `None` = risky edits are not looked at.
pub fn risk_for(data: &Path, pane: Option<&str>) -> Option<Risk> {
    use crate::si_mode::{read_config, valid_pane_id, Level};
    let cfg = read_config(&data.join("si"));
    let on = match pane {
        Some(p) => valid_pane_id(p) && cfg.level_of(p) != Level::Off,
        None => cfg.panes.values().any(|l| *l != Level::Off),
    };
    on.then(|| Risk::from_si(&cfg))
}

/// One entry of a project's `testPatterns`: a regex on the command, or `{command, kind?, evidence?}`. `None` when the
/// command or the kind cannot be used (the entry is skipped: nothing is counted on a guess). An `evidence` that cannot
/// be used is dropped, and the markers of the known runners apply.
fn test_pattern_of(v: &Value) -> Option<TestPattern> {
    let usable = |s: &str| !s.trim().is_empty() && s.len() <= PATTERN_MAX && Regex::new(s).is_ok();
    let (command, kind, evidence) = match v {
        Value::String(s) => (s.as_str(), "test", ""),
        Value::Object(o) => {
            let kind = match o.get("kind") {
                None | Some(Value::Null) => "test",
                Some(Value::String(k)) => match k.trim() {
                    "" | "test" => "test",
                    "build" => "build",
                    _ => return None,
                },
                Some(_) => return None,
            };
            (o.get("command")?.as_str()?, kind, o.get("evidence").and_then(Value::as_str).unwrap_or(""))
        }
        _ => return None,
    };
    usable(command).then(|| TestPattern { command: command.to_string(), kind: kind.to_string(), evidence: if usable(evidence) { evidence.to_string() } else { String::new() } })
}

/// The project patterns that apply to one of `dirs` (the folder the subagent worked in, its repository, and the main
/// repository when that one is a git worktree): `testPatterns` of every `guard/projects/<name>.json` whose `project`
/// folder holds one of them. The owner writes that list next to the project's guard rules; the guard hook refuses
/// agent writes to the folder. Read-only here; a missing or broken file gives nothing.
pub fn project_test_patterns(data: &Path, dirs: &[String]) -> Vec<TestPattern> {
    let dirs: Vec<String> = dirs.iter().map(|d| norm_path(d, "")).filter(|d| !d.is_empty()).collect();
    let mut out = Vec::new();
    if dirs.is_empty() {
        return out;
    }
    let Ok(rd) = std::fs::read_dir(crate::guard::guard_dir(data).join("projects")) else { return out };
    let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("json"))).collect();
    files.sort();
    for f in files.into_iter().take(PROJECT_FILES_MAX) {
        if !std::fs::metadata(&f).is_ok_and(|m| m.is_file() && m.len() <= PROJECT_FILE_MAX) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&f) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) else { continue };
        let project = norm_path(v["project"].as_str().unwrap_or(""), "");
        if project.is_empty() || !dirs.iter().any(|d| is_inside(d, &project)) {
            continue;
        }
        if let Some(list) = v["testPatterns"].as_array() {
            out.extend(list.iter().take(PROJECT_PATTERNS_MAX).filter_map(test_pattern_of));
        }
    }
    out
}

/// A script or command that looks like a test gate (`run_all.sh`, `check_x.ps1`, Godot running a script without a
/// window) but is not a known runner: what it checks, and whether it checks anything, only the project's owner knows.
fn looks_like_test_script(head: &str) -> bool {
    static R: OnceLock<Vec<Regex>> = OnceLock::new();
    static NOT: OnceLock<Regex> = OnceLock::new();
    let s = strip_wrappers(head);
    // A syntax check (`bash -n`), an import, an export or a help text tests nothing.
    if re(&NOT, r"(?i)^(?:bash|sh)\s+-n\s|\s--(?:import|export-release|export-debug|export-pack|check-only|doctool|version|help)\b").is_match(s) {
        return false;
    }
    R.get_or_init(|| {
        // Program path prefix: `C:\x\`, `./`, `tools/`.
        let dir = r#"(?:[^\s"']*[/\\])?"#;
        [
            format!(r#"^{dir}godot[^\s"']*["']?\s.*--headless"#),
            format!(r#"^(?:(?:bash|sh)\s+)?{dir}godot[bq]\.sh\b"#),
            // run_all.sh, run_fusion.sh, tools/lint/run_lint.sh, scripts/x.test.mjs, check_foo.ps1…
            format!(
                r#"^(?:(?:bash|sh|pwsh|powershell|python[0-9.]*|py|node)(?:\.exe)?\s+(?:-\S+\s+)*)?["']?{dir}(?:run_[a-z0-9_]+|[a-z0-9_.-]*(?:tests?|lint|check|gate|verify|smoke)[a-z0-9_.-]*)\.(?:sh|ps1|py|mjs|js|cmd|bat)\b"#
            ),
        ]
        .iter()
        .map(|src| Regex::new(&format!("(?i){src}")).expect("static regex"))
        .collect()
    })
    .iter()
    .any(|r| r.is_match(s))
}

/// The main repository of a git worktree: `<root>/.git` is then a FILE that says
/// `gitdir: <main>/.git/worktrees/<name>`. `None` for a plain repository (its `.git` is a folder) and for anything else.
fn main_repo_of(root: &Path) -> Option<PathBuf> {
    let git = root.join(".git");
    if !std::fs::metadata(&git).is_ok_and(|m| m.is_file() && m.len() <= 4096) {
        return None;
    }
    let text = std::fs::read_to_string(&git).ok()?;
    let dir = text.lines().find_map(|l| l.trim().strip_prefix("gitdir:"))?.trim();
    let dir = norm_path(dir, &root.to_string_lossy());
    let at = dir.to_ascii_lowercase().rfind("/.git/worktrees/")?;
    Some(PathBuf::from(&dir[..at]))
}

/// Tools that only read or report (the list the Super Intelligence mode uses for "it changed nothing").
const READ_TOOLS: [&str; 12] = ["Read", "Grep", "Glob", "WebFetch", "WebSearch", "ToolSearch", "TodoWrite", "TaskOutput", "BashOutput", "Skill", "LS", "NotebookRead"];

/// Tools a subagent calls to hand its final report to its caller: not work, and a delivered one is a normal end.
const REPORT_TOOLS: [&str; 1] = ["SubagentHandback"];

// ───────────────────────────── paths ─────────────────────────────

/// Forward slashes, msys drive form (`/c/x` → `c:/x`), relative paths joined to `cwd`, `.`/`..` resolved.
pub fn norm_path(p: &str, cwd: &str) -> String {
    let p = p.trim().trim_matches(|c| c == '"' || c == '\'').replace('\\', "/");
    let abs = |s: &str| s.starts_with('/') || s.as_bytes().get(1) == Some(&b':') || s.starts_with('~');
    let mut full = if abs(&p) || cwd.is_empty() { p } else { format!("{}/{}", cwd.replace('\\', "/").trim_end_matches('/'), p) };
    let b = full.as_bytes();
    if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b'/' {
        full = format!("{}:{}", b[1] as char, &full[2..]);
    } else if b.len() == 2 && b[0] == b'/' && b[1].is_ascii_alphabetic() {
        full = format!("{}:/", b[1] as char);
    }
    let lead = if full.starts_with('/') { "/" } else { "" };
    let mut parts: Vec<&str> = Vec::new();
    for seg in full.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.len() > 1 || (parts.len() == 1 && !parts[0].ends_with(':')) {
                    parts.pop();
                }
            }
            s => parts.push(s),
        }
    }
    format!("{lead}{}", parts.join("/"))
}

/// Is `path` inside folder `root`? Both normalised; case-insensitive (Windows paths).
pub fn is_inside(path: &str, root: &str) -> bool {
    let p = path.to_lowercase();
    let r = root.trim_end_matches('/').to_lowercase();
    !r.is_empty() && (p == r || p.starts_with(&format!("{r}/")))
}

/// Simple glob: `*` (no `/`), `**` (anything), `?`. Case-insensitive, `\` = `/`.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    fn go(p: &[char], t: &[char]) -> bool {
        match p.first() {
            None => t.is_empty(),
            Some('*') => {
                if p.get(1) == Some(&'*') {
                    let rest = if p.get(2) == Some(&'/') { &p[3..] } else { &p[2..] };
                    (0..=t.len()).any(|i| go(rest, &t[i..])) || (p.get(2) == Some(&'/') && go(&p[2..], t))
                } else {
                    let mut i = 0;
                    loop {
                        if go(&p[1..], &t[i..]) {
                            return true;
                        }
                        if i >= t.len() || t[i] == '/' {
                            return false;
                        }
                        i += 1;
                    }
                }
            }
            Some('?') => !t.is_empty() && t[0] != '/' && go(&p[1..], &t[1..]),
            Some(c) => !t.is_empty() && t[0] == *c && go(&p[1..], &t[1..]),
        }
    }
    let p: Vec<char> = pattern.replace('\\', "/").to_lowercase().chars().take(512).collect();
    let t: Vec<char> = text.replace('\\', "/").to_lowercase().chars().take(2048).collect();
    go(&p, &t)
}

fn ext_of(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rfind('.') {
        Some(i) if i > 0 => name[i + 1..].to_lowercase(),
        _ => String::new(),
    }
}

/// Notes and state files do not count as code edits: notes by their extension; `_state*`, `_estado*`, `state.*` and
/// `estado.*` only with a notes or data extension (or none): `state.rs` or `_state.ts` are code. The one rule for the
/// receipts and for the Super Intelligence hook. `/` or `\` paths.
pub(crate) fn is_code_file(path: &str, extra_ignore: &[String]) -> bool {
    let path = &path.replace('\\', "/");
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    let ext = ext_of(path);
    if matches!(ext.as_str(), "md" | "mdx" | "txt" | "log" | "rst" | "adoc") {
        return false;
    }
    let state = name.starts_with("_estado") || name.starts_with("_state") || name.starts_with("estado.") || name.starts_with("state.");
    if state && matches!(ext.as_str(), "" | "json" | "yaml" | "yml" | "toml") {
        return false;
    }
    !extra_ignore.iter().any(|g| glob_match(g, path) || glob_match(g, &name))
}

// ───────────────────────────── shell commands ─────────────────────────────

#[derive(Debug, Clone, PartialEq)]
enum Sep {
    And,
    Other,
    /// `cmd &`: sent to the background.
    Bg,
    End,
}

#[derive(Debug, Clone)]
struct Seg {
    /// Text before any pipe.
    head: String,
    piped: bool,
    sep: Sep,
}

/// Splits a shell line on `&&`, `||`, `;`, newlines and `&` (quote-aware); the part after a pipe is dropped.
fn split_shell(cmd: &str) -> Vec<Seg> {
    let c: Vec<char> = strip_heredocs(cmd).chars().collect();
    let mut out = Vec::new();
    let (mut head, mut piped, mut quote) = (String::new(), false, None::<char>);
    let mut i = 0;
    let mut push = |head: &mut String, piped: &mut bool, sep: Sep| {
        if !head.trim().is_empty() {
            out.push(Seg { head: head.trim().to_string(), piped: *piped, sep });
        } else if let Some(last) = out.last_mut() {
            // An empty piece ("a && \n b"): the weaker separator wins.
            if sep != Sep::And && sep != Sep::End {
                last.sep = sep;
            }
        }
        head.clear();
        *piped = false;
    };
    while i < c.len() {
        let ch = c[i];
        let next = c.get(i + 1).copied();
        if let Some(q) = quote {
            if let (true, Some(n)) = (ch == '\\' && q == '"', next) {
                if !piped {
                    head.push(ch);
                    head.push(n);
                }
                i += 2;
                continue;
            }
            if ch == q {
                quote = None;
            }
            if !piped {
                head.push(ch);
            }
            i += 1;
            continue;
        }
        match ch {
            '\'' | '"' => {
                quote = Some(ch);
                if !piped {
                    head.push(ch);
                }
            }
            '&' if next == Some('&') => {
                push(&mut head, &mut piped, Sep::And);
                i += 1;
            }
            '|' if next == Some('|') => {
                push(&mut head, &mut piped, Sep::Other);
                i += 1;
            }
            '|' => piped = true,
            ';' | '\n' => push(&mut head, &mut piped, Sep::Other),
            '&' => {
                let prev = if i > 0 { c[i - 1] } else { ' ' };
                if prev == '>' || next == Some('>') {
                    if !piped {
                        head.push(ch);
                    }
                } else {
                    push(&mut head, &mut piped, Sep::Bg);
                }
            }
            _ => {
                if !piped {
                    head.push(ch);
                }
            }
        }
        i += 1;
    }
    push(&mut head, &mut piped, Sep::End);
    if let Some(last) = out.last_mut() {
        if last.sep != Sep::Bg {
            last.sep = Sep::End;
        }
    }
    out
}

fn re(cell: &'static OnceLock<Regex>, src: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(src).expect("static regex"))
}

/// Removes what goes before the real program: env assignments, `timeout 60`, `time`, `nice`, `sudo`, the PowerShell
/// call operator and the opening quote of a quoted program path.
fn strip_wrappers(seg: &str) -> &str {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = re(
        &R,
        r#"^\s*(?:env\s+)?(?:[A-Za-z_][A-Za-z0-9_]*=(?:"[^"]*"|'[^']*'|\S*)\s+)*(?:(?:timeout\s+(?:-\S+\s+)*\S+|time|nice(?:\s+-n\s*\d+)?|sudo|nohup|stdbuf\s+\S+|winpty)\s+)*(?:&\s*)?["']?"#,
    );
    match r.find(seg) {
        Some(m) => &seg[m.end()..],
        None => seg,
    }
}

struct Pattern {
    kind: &'static str,
    re: Regex,
}

fn default_patterns() -> &'static Vec<Pattern> {
    static P: OnceLock<Vec<Pattern>> = OnceLock::new();
    P.get_or_init(|| {
        let p = |kind: &'static str, src: &str| Pattern { kind, re: Regex::new(&format!("(?i){src}")).expect("static regex") };
        // Program path prefix: `C:\x\`, `./`, `tools/`.
        let dir = r#"(?:[^\s"']*[/\\])?"#;
        vec![
            // `cargo test --no-run` compiles the tests and runs none.
            p("build", r"^cargo(?:\.exe)?\s+(?:\+\S+\s+)?(?:test|nextest)\b.*\s--no-run\b"),
            p("test", r"^cargo(?:\.exe)?\s+(?:\+\S+\s+)?(?:test|nextest)\b"),
            // Builds, linters, type checkers and benchmarks run no tests: their exit code is the whole result.
            p("build", r"^cargo(?:\.exe)?\s+(?:\+\S+\s+)?(?:build|check|clippy|bench)\b"),
            p("test", r"^(?:npm|pnpm|yarn|bun)(?:\.cmd)?\s+(?:run\s+)?test[\w:.-]*"),
            p("build", r"^(?:npm|pnpm|yarn|bun)(?:\.cmd)?\s+(?:run\s+)?(?:build|check|lint|typecheck|i18n:check)[\w:.-]*"),
            p("test", r"^(?:npx|pnpx|bunx)(?:\.cmd)?\s+(?:--?\S+\s+)*(?:vitest|jest|mocha|playwright)\b"),
            p("build", r"^(?:npx|pnpx|bunx)(?:\.cmd)?\s+(?:--?\S+\s+)*(?:svelte-check|tsc|eslint)\b"),
            p("test", r"^(?:node|tsx|bun)(?:\.exe)?\s+(?:\S+\s+)*--test\b"),
            p("test", r"^(?:(?:python[0-9.]*|py)(?:\.exe)?\s+-m\s+)?(?:pytest|unittest|tox|nox)\b"),
            p("test", r"^go\s+test\b"),
            p("build", r"^go\s+(?:build|vet)\b"),
            p("test", r"^dotnet\s+test\b"),
            p("build", r"^dotnet\s+build\b"),
            p("build", r"^(?:make|mingw32-make|ninja)\b"),
            p("build", r"^cmake\s+--build\b"),
            p("test", r"^ctest\b"),
            p("test", &format!(r"^{dir}gradlew?(?:\.bat)?\s+.*\b(?:test|check)\b")),
            p("build", &format!(r"^{dir}gradlew?(?:\.bat)?\s+.*\b(?:build|assemble)\w*")),
            p("test", r"^mvn(?:\.cmd)?\s+.*\b(?:test|verify)\b"),
            // Godot is a known runner only with a test framework (GUT, gdUnit4). Godot running any other script, and
            // the scripts of a project (`run_all.sh`, `check_x.ps1`), count only by the project's own list: see
            // `looks_like_test_script`.
            p("test", &format!(r#"^(?:(?:bash|sh)\s+)?{dir}godot[^\s"']*["']?\s.*(?:gut_cmdln|gdunitcmdtool)"#)),
        ]
    })
}

/// Kind ("test"/"build") of a segment if it is a recognised test or build command.
fn recognise(head: &str, extra: &[Regex]) -> Option<&'static str> {
    let s = strip_wrappers(head);
    if let Some(p) = default_patterns().iter().find(|p| p.re.is_match(s)) {
        return Some(p.kind);
    }
    extra.iter().any(|r| r.is_match(head)).then_some("test")
}

/// Read-only probes whose non-zero exit is an answer ("no match"), not a failure worth reporting.
fn is_probe(head: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(
        &R,
        r"(?i)^(?:grep|egrep|rg|ag|ls|dir|cat|type|test|\[|find|findstr|which|where|diff|cmp|head|tail|wc|stat|file|command|select-string|test-path|get-childitem|get-content|get-item|get-command|git\s+(?:-C\s+\S+\s+)?(?:diff|grep|show|log|status|rev-parse|ls-files|merge-base|branch|cat-file|worktree\s+list))\b",
    )
    .is_match(strip_wrappers(head))
}

/// `cd`, `export`, `set -e`, `source x` / `. x` (a lone dot or `set` and a space: `.venv/bin/pytest`, `.cargo/bin/cargo`
/// and `Set-Content` are programs).
fn is_setup(head: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(?i)^(?:(?:cd|pushd|popd|export|source|set-location|sl|echo)\b|(?:set|\.)(?:\s|$))").is_match(strip_wrappers(head))
}

/// Programs that print what they are given: their output is the command's own text, never a runner's.
fn is_printer(head: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    let bare = head.starts_with(['"', '\'']) && split_args(head).len() == 1;
    bare || re(&R, r"(?i)^(?:echo|printf|write-output|write-host|write)\b").is_match(strip_wrappers(head))
}

/// Commands that print nothing worth reading when they work.
fn is_quiet(head: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(?i)^(?:(?:mkdir|rm|rmdir|cp|mv|touch|sleep|chmod|true|false|exit|wait|test|start-sleep|remove-item|git\s+add)\b|\[\[?\s)").is_match(strip_wrappers(head))
}

/// Shell words, quotes removed (`"a b"` and `'a b'` are one word; `\"` inside double quotes is a quote).
fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut quote, mut any) = (None::<char>, false);
    let mut it = s.chars().peekable();
    while let Some(ch) = it.next() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some('"') if ch == '\\' && it.peek().is_some_and(|n| *n == '"' || *n == '\\') => cur.extend(it.next()),
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                any = true;
            }
            None if ch.is_whitespace() => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            None => cur.push(ch),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Whole-line regexes of what the call's printers (`echo`, `printf`, `Write-Output`, `Write-Host`, a bare string in
/// PowerShell) print: literal text, with variables and format specifiers as "anything". Lines with almost no literal
/// text (`echo $?`, `echo ---`) are left alone.
fn printed_lines(segs: &[Seg], powershell: bool) -> Vec<Regex> {
    static VARS: OnceLock<Regex> = OnceLock::new();
    static REDIR: OnceLock<Regex> = OnceLock::new();
    let vars = re(&VARS, r"\$\([^)]*\)|\$\{[^}]*\}|\$[A-Za-z_?][\w:]*|`[^`]*`|%[-+ 0#]*\d*(?:\.\d+)?[sdifgxXcbu]");
    let redir = re(&REDIR, r#"\s*\d*>{1,2}\s*&?\d*"#);
    let template = |line: &str| -> Option<Regex> {
        let (mut pat, mut last, mut lit) = (String::from(r"^\s*"), 0, 0);
        let mut literal = |pat: &mut String, t: &str| {
            lit += t.chars().filter(|c| c.is_alphanumeric()).count();
            pat.push_str(&t.split_whitespace().map(regex::escape).collect::<Vec<_>>().join(r"\s+"));
            if t.ends_with(char::is_whitespace) && !t.trim().is_empty() {
                pat.push_str(r"\s*");
            }
        };
        for m in vars.find_iter(line) {
            literal(&mut pat, &line[last..m.start()]);
            pat.push_str(".*");
            last = m.end();
        }
        literal(&mut pat, &line[last..]);
        pat.push_str(r"\s*$");
        (lit >= 3).then(|| Regex::new(&pat).ok()).flatten()
    };
    let mut out = Vec::new();
    for s in segs {
        if !is_printer(&s.head) || (!powershell && s.head.starts_with(['"', '\''])) || !redirect_targets(&s.head).is_empty() {
            continue;
        }
        let head = strip_wrappers(&s.head);
        let bare = s.head.starts_with(['"', '\'']);
        let mut args = split_args(&redir.replace_all(if bare { &s.head } else { head }, " "));
        let program = if bare { String::new() } else { args.remove(0).to_lowercase() };
        // Flags of the printers (`echo -n`, `Write-Host -ForegroundColor Red`).
        let mut words = Vec::new();
        let mut i = 0;
        while i < args.len() {
            let a = &args[i];
            let low = a.to_lowercase();
            let echo_flag = program == "echo" && words.is_empty() && matches!(low.as_str(), "-n" | "-e" | "-ne" | "-en");
            let write_flag = program.starts_with("write") && low.len() > 1 && low.starts_with('-') && low[1..].chars().all(char::is_alphabetic);
            if write_flag && matches!(low.as_str(), "-foregroundcolor" | "-backgroundcolor" | "-separator") {
                i += 1;
            }
            if !echo_flag && !write_flag {
                words.push(a.clone());
            }
            i += 1;
        }
        let lines: Vec<String> = if program == "printf" && !words.is_empty() {
            let format = words.remove(0);
            if vars.replace_all(&format, "").replace("\\n", "").chars().filter(|c| c.is_alphanumeric()).count() < 3 {
                words
            } else {
                format.split("\\n").map(str::to_string).collect()
            }
        } else {
            words.join(" ").split("\\n").map(str::to_string).collect()
        };
        out.extend(lines.iter().filter_map(|l| template(l)));
    }
    out
}

/// `out` without the lines that one of `printed` matches.
fn without_printed<'a>(out: &'a str, printed: &[Regex]) -> std::borrow::Cow<'a, str> {
    if printed.is_empty() {
        return std::borrow::Cow::Borrowed(out);
    }
    std::borrow::Cow::Owned(out.lines().filter(|l| !printed.iter().any(|r| r.is_match(l))).collect::<Vec<_>>().join("\n"))
}

/// Claude Code kept only a preview of a long output (`<persisted-output>`).
fn is_preview(result: &str) -> bool {
    result.trim_start().starts_with("<persisted-output>")
}

/// Where Claude Code saved the whole output of a preview.
fn preview_path(c: &Call) -> Option<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    c.full_output.clone().or_else(|| re(&R, r"Full output saved to: (\S+)").captures(&c.result).map(|m| m[1].to_string()))
}

/// The last `TAIL_BYTES` of a saved output, only for a `.txt` file inside `dir`.
fn read_tail(dir: &Path, file: &str) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let dir = std::fs::canonicalize(dir).ok()?;
    let p = std::fs::canonicalize(file).ok()?;
    if !p.starts_with(&dir) || !p.is_file() || p.extension().is_none_or(|e| e != "txt") {
        return None;
    }
    let mut f = std::fs::File::open(&p).ok()?;
    let len = f.metadata().ok()?.len();
    let cut = len > TAIL_BYTES;
    if cut {
        f.seek(SeekFrom::Start(len - TAIL_BYTES)).ok()?;
    }
    let mut buf = Vec::new();
    f.take(TAIL_BYTES).read_to_end(&mut buf).ok()?;
    let mut t = String::from_utf8_lossy(&buf).into_owned();
    if cut {
        if let Some(i) = t.find('\n') {
            t.drain(..=i);
        }
    }
    Some(t)
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Redirections removed (`2>&1`, `> file`), whitespace collapsed: two runs of the same command compare equal.
fn cmd_key(head: &str) -> String {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = re(&R, r#"\s*\d*>{1,2}\s*(?:&\d|"[^"]*"|'[^']*'|\S+)"#);
    squash(&r.replace_all(strip_wrappers(head), "")).trim_end_matches(['"', '\'']).to_string()
}

/// Targets of unquoted output redirections (`> f`, `>> "f g"`); `2>`, `>&1` and `=>` are not file writes.
fn redirect_targets(head: &str) -> Vec<String> {
    let c: Vec<char> = head.chars().collect();
    let mut out = Vec::new();
    let mut quote = None::<char>;
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if let Some(q) = quote {
            if ch == '\\' && q == '"' {
                i += 1;
            } else if ch == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if ch == '\'' || ch == '"' {
            quote = Some(ch);
        } else if ch == '>' {
            let prev = if i > 0 { c[i - 1] } else { ' ' };
            let mut j = i + 1;
            if c.get(j) == Some(&'>') {
                j += 1;
            }
            let fd_other = prev.is_ascii_digit() && prev != '1' && (i < 2 || c[i - 2].is_whitespace());
            if !(fd_other || matches!(prev, '=' | '-' | '&' | '<') || c.get(j) == Some(&'&') || c.get(j) == Some(&'(')) {
                while c.get(j).is_some_and(|x| *x == ' ' || *x == '\t') {
                    j += 1;
                }
                let mut t = String::new();
                match c.get(j) {
                    Some(&q) if q == '"' || q == '\'' => {
                        j += 1;
                        while j < c.len() && c[j] != q {
                            t.push(c[j]);
                            j += 1;
                        }
                    }
                    _ => {
                        while j < c.len() && !c[j].is_whitespace() && !matches!(c[j], '|' | '&' | ';' | '<' | '>' | '(' | ')') {
                            t.push(c[j]);
                            j += 1;
                        }
                    }
                }
                if !t.is_empty() {
                    out.push(t);
                }
                i = j;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Removes heredoc bodies (`<<'EOF' … EOF`): their lines are data, not commands.
fn strip_heredocs(cmd: &str) -> String {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = re(&R, r#"<<-?\s*["']?([A-Za-z_][A-Za-z0-9_]*)["']?"#);
    let mut out: Vec<&str> = Vec::new();
    let mut delim: Option<String> = None;
    for line in cmd.split('\n') {
        if let Some(d) = &delim {
            if line.trim() == d {
                delim = None;
            }
            continue;
        }
        out.push(line);
        if let Some(c) = r.captures(line) {
            delim = Some(c[1].to_string());
        }
    }
    out.join("\n")
}

/// Files a shell command obviously writes (redirections, `sed -i`, `tee`, `Set-Content`, `Out-File`).
fn shell_write_targets(head: &str, whole: &str) -> Vec<String> {
    static PS: OnceLock<Regex> = OnceLock::new();
    static TEE: OnceLock<Regex> = OnceLock::new();
    static SED: OnceLock<Regex> = OnceLock::new();
    let mut out = Vec::new();
    let ok = |t: &str| {
        let l = t.to_lowercase();
        !(t.is_empty() || t.starts_with('&') || t.starts_with('$') || l == "/dev/null" || l == "nul" || l.starts_with("/dev/") || t.starts_with('-'))
    };
    let clean = |t: &str| t.trim_matches(|c| c == '"' || c == '\'').to_string();
    for t in redirect_targets(head) {
        if ok(&t) {
            out.push(t);
        }
    }
    for c in re(&PS, r#"(?i)\b(?:set-content|add-content|out-file|new-item|copy-item\s+\S+)\s+(?:-(?:path|filepath|literalpath|destination)\s+)?("[^"]+"|'[^']+'|[^\s|;-]\S*)"#).captures_iter(whole) {
        let t = clean(&c[1]);
        if ok(&t) {
            out.push(t);
        }
    }
    for c in re(&TEE, r#"\|\s*tee\s+(?:-a\s+)?("[^"]+"|'[^']+'|[^\s|&;]+)"#).captures_iter(whole) {
        let t = clean(&c[1]);
        if ok(&t) {
            out.push(t);
        }
    }
    if let Some(c) = re(&SED, r#"^(?:sed|perl)\s+(?:-\S*\s+)*-\S*i\S*\s+.*\s("[^"]+"|'[^']+'|\S+)$"#).captures(strip_wrappers(head)) {
        let t = clean(&c[1]);
        if ok(&t) {
            out.push(t);
        }
    }
    out
}

/// Write targets of every piece of a shell line (used by the guard rules' `path` condition).
pub(crate) fn command_write_targets(cmd: &str) -> Vec<String> {
    let mut out = Vec::new();
    let segs = split_shell(cmd);
    for (k, s) in segs.iter().enumerate() {
        // The whole-line patterns (tee, PowerShell cmdlets) are looked at once, after the last piece.
        for t in shell_write_targets(&s.head, if k + 1 == segs.len() { cmd } else { "" }) {
            if !out.contains(&t) {
                out.push(t);
            }
        }
    }
    out
}

fn exit_code(text: &str) -> Option<i32> {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"^\s*Exit code:? (-?\d+)").captures(text).and_then(|c| c[1].parse().ok())
}

// ───────────────────────────── scrubbing ─────────────────────────────

/// Transcript text for a receipt: one line, no home folder, user name, e-mail or secret (the same scrubbing as the
/// usage report), at most `max` characters.
pub fn scrub(s: &str, ctx: &Ctx, max: usize) -> String {
    let env = crate::consumption::report::ReportEnv { home: ctx.home.clone(), users: ctx.users.clone(), ..Default::default() };
    crate::consumption::report::anon(&crate::mcp::clean_text(&squash(s), 600), "", &env, max).replace('¦', "|")
}

/// A path for the receipt: relative when inside the working tree; otherwise the drive is kept in front of the scrubbed
/// path (where it was written is the point of the warning).
fn show_path(path: &str, root: &str, ctx: &Ctx) -> String {
    if is_inside(path, root) && path.len() > root.trim_end_matches('/').len() {
        return scrub(&path[root.trim_end_matches('/').len() + 1..], ctx, 80);
    }
    let s = scrub(path, ctx, 80);
    let b = path.as_bytes();
    if b.len() > 2 && b[1] == b':' && !s.to_lowercase().starts_with(&path[..2].to_lowercase()) && !s.starts_with('~') {
        format!("{} {}", path[..2].to_uppercase(), s)
    } else {
        s
    }
}

// ───────────────────────────── compute ─────────────────────────────

#[derive(Default)]
struct Call {
    name: String,
    input: Value,
    /// `None` until its tool_result is seen.
    error: Option<bool>,
    result: String,
    /// Write: the file was not there (`Some(true)`) or was overwritten (`Some(false)`), as Claude Code records it.
    created: Option<bool>,
    /// Write over an existing file: the text it took out and the text it put in.
    patch: Option<(String, String)>,
    /// Edit / MultiEdit of a Rust file, per replaced piece: the place is inside the test module of the file.
    in_test: Vec<bool>,
    /// A shell command whose long output Claude Code kept as a preview: the longer start it keeps in
    /// `toolUseResult.stdout`, and the file with the whole output.
    start: String,
    full_output: Option<String>,
}

/// What Claude Code records about a call next to its result (`toolUseResult` of the transcript line).
fn read_tool_use_result(c: &mut Call, extra: &Value) {
    match c.name.as_str() {
        "Bash" | "PowerShell" => {
            // Claude Code 2.1.332 keeps the output of a command that did not fail only here.
            if c.result.trim().is_empty() {
                c.result = ["stdout", "stderr"].iter().filter_map(|k| extra[*k].as_str()).filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join("\n");
            }
            if is_preview(&c.result) {
                c.start = extra["stdout"].as_str().unwrap_or("").to_string();
                c.full_output = extra["persistedOutputPath"].as_str().map(str::to_string);
            }
        }
        "Write" => {
            c.created = match extra["type"].as_str() {
                Some("create") => Some(true),
                Some("update") => Some(false),
                _ => None,
            };
            if c.created == Some(false) {
                c.patch = erosion::patch_sides(&extra["structuredPatch"]);
            }
        }
        "Edit" | "MultiEdit" => {
            let path = c.input["file_path"].as_str().unwrap_or("").replace('\\', "/");
            if let (true, Some(original)) = (ext_of(&path) == "rs", extra["originalFile"].as_str()) {
                let old = |e: &Value| erosion::in_rust_test_module(original, e["old_string"].as_str().unwrap_or(""));
                c.in_test = match c.input["edits"].as_array() {
                    Some(list) => list.iter().map(old).collect(),
                    None => vec![old(&c.input)],
                };
            }
        }
        _ => {}
    }
}

/// Did a Second Opinion consult give an answer? Its first result line counts the models that answered
/// (`answered=<n>`); a result without the counter (an older addon) is taken as an answer.
fn consult_answered(result: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    let first = result.trim_start().lines().next().unwrap_or("");
    re(&R, r"\banswered=(\d+)").captures(first).is_none_or(|c| c[1].parse::<u64>().is_ok_and(|n| n > 0))
}

/// Every command of a shell line: split on pipes as well as on `&&`, `||`, `;`, `&` and newlines (quote-aware).
fn shell_pieces(cmd: &str) -> Vec<String> {
    let c: Vec<char> = strip_heredocs(cmd).chars().collect();
    let mut out = Vec::new();
    let (mut cur, mut quote) = (String::new(), None::<char>);
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        match quote {
            Some(q) => {
                if ch == '\\' && q == '"' && i + 1 < c.len() {
                    cur.push(ch);
                    i += 1;
                } else if ch == q {
                    quote = None;
                }
                cur.push(c[i]);
            }
            None => match ch {
                '\'' | '"' => {
                    quote = Some(ch);
                    cur.push(ch);
                }
                // `2>&1`, `>&2`, `&>`: part of a redirection.
                '&' if (i > 0 && c[i - 1] == '>') || c.get(i + 1) == Some(&'>') => cur.push(ch),
                '|' | '&' | ';' | '\n' => {
                    if !cur.trim().is_empty() {
                        out.push(cur.trim().to_string());
                    }
                    cur.clear();
                }
                _ => cur.push(ch),
            },
        }
        i += 1;
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// A command that is known not to change files (what it redirects to a file is seen on its own). Anything else could
/// have: a script, `git apply`, a formatter, `xargs rm`.
fn is_read_only(piece: &str) -> bool {
    static YES: OnceLock<Regex> = OnceLock::new();
    static NO: OnceLock<Regex> = OnceLock::new();
    let s = strip_wrappers(piece);
    // A command inside the command.
    if s.contains("$(") || s.contains('`') || s.contains("<(") {
        return false;
    }
    re(
        &YES,
        r"(?i)^(?:cd|pushd|popd|export|set|echo|printf|pwd|true|false|sleep|date|whoami|hostname|uname|nproc|printenv|mkdir|tee|grep|egrep|fgrep|rg|ag|ls|dir|tree|cat|type|test|\[|find|findstr|which|where|diff|cmp|head|tail|wc|stat|file|sort|uniq|cut|tr|nl|tac|column|jq|basename|dirname|realpath|readlink|du|df|md5sum|sha1sum|sha256sum|sed\s+-n|select-string|test-path|get-childitem|get-content|get-item|get-command|get-date|get-location|measure-object|select-object|sort-object|format-table|format-list|out-string|write-output|write-host|set-location|sl|git(?:\.exe)?\s+(?:-C\s+\S+\s+)?(?:diff|grep|show|log|status|rev-parse|ls-files|ls-tree|merge-base|cat-file|blame|describe|shortlog|branch|add|commit|push|fetch|worktree\s+list))(?:\s|$)",
    )
    .is_match(s)
        && !re(&NO, r"(?i)^find\b.*\s-(?:delete|exec|execdir|ok|okdir|fprint\w*|fls)\b|^sort\b.*\s(?:-o|--output)\b|^sed\b.*\s-\w*i|^git\b.*\s--output\b").is_match(s)
}

/// Could this shell line have changed files in a way the transcript does not show? Not when every command in it only
/// reads or is a test/build run (`counted`) without a flag that rewrites sources.
fn is_opaque_shell(cmd: &str, counted: &dyn Fn(&str) -> bool) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    let rewrites = re(&R, r"(?i)\bfix\b|--write\b|\bfmt\b|\bformat\b|\s-u\b|--update\w*|\baccept\b|\bbless\b");
    shell_pieces(cmd).iter().any(|p| !(is_read_only(p) || (counted(p) && !rewrites.is_match(p))))
}

/// A call refused by one of Orchestra's own hooks before it ran (a guard rule, or the Super Intelligence mode asking
/// for a consult first): Claude Code hands the agent the hook's reason as an error result. Nothing was executed, so it
/// is neither a failed command nor a failed test run. Only the START of the result counts: a command's own output
/// comes after Claude Code's "Exit code N" line, so a command cannot pass for a refusal by printing these words.
fn refused_by_hook(c: &Call) -> bool {
    let t = c.result.trim_start();
    c.error == Some(true) && (t.starts_with(crate::guard_hook::DENY_PREFIX) || t.starts_with(crate::si_mode::MARKER))
}

fn result_text(c: &Value) -> String {
    match c {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

fn parse_ts(ts: &str) -> Option<i64> {
    // "2026-12-08T04:39:22.381Z" → seconds (days from civil; enough for a difference).
    let b = ts.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let n = |a: usize, z: usize| ts.get(a..z)?.parse::<i64>().ok();
    let (y, m, d, h, mi, s) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?);
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146097 + doe - 719468) * 86400 + h * 3600 + mi * 60 + s)
}

/// The receipt of a subagent from the text of its transcript. Pure; broken or unknown lines are skipped.
pub fn compute(text: &str, ctx: &Ctx) -> Receipt {
    let mut calls: Vec<Call> = Vec::new();
    let mut by_id: HashMap<String, usize> = HashMap::new();
    let (mut first_ts, mut last_ts) = (None::<i64>, None::<i64>);
    let mut cwd = String::new();
    // What the last conversation line was: (is assistant, stop_reason, had text).
    let mut last_line: Option<(bool, String, bool)> = None;

    for line in text.split('\n') {
        let line = line.trim();
        if line.is_empty() || !line.starts_with('{') {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if let Some(t) = v["timestamp"].as_str().and_then(parse_ts) {
            first_ts.get_or_insert(t);
            last_ts = Some(t);
        }
        if cwd.is_empty() {
            if let Some(c) = v["cwd"].as_str() {
                cwd = norm_path(c, "");
            }
        }
        let content = &v["message"]["content"];
        match v["type"].as_str() {
            Some("assistant") => {
                let mut had_text = matches!(content, Value::String(s) if !s.trim().is_empty());
                if let Value::Array(blocks) = content {
                    for b in blocks {
                        match b["type"].as_str() {
                            Some("text") => had_text |= b["text"].as_str().is_some_and(|t| !t.trim().is_empty()),
                            Some("tool_use") => {
                                if let Some(id) = b["id"].as_str() {
                                    by_id.insert(id.to_string(), calls.len());
                                }
                                calls.push(Call { name: b["name"].as_str().unwrap_or("").to_string(), input: b["input"].clone(), ..Default::default() });
                            }
                            _ => {}
                        }
                    }
                }
                let stop = v["message"]["stop_reason"].as_str().unwrap_or("").to_string();
                // Several lines can share one API message: text seen in an earlier line of the same turn still counts.
                let prev_text = matches!(&last_line, Some((true, _, t)) if *t);
                last_line = Some((true, stop, had_text || prev_text));
            }
            Some("user") => {
                if let Value::Array(blocks) = content {
                    let (mut results, mut seen) = (0, None::<usize>);
                    for b in blocks {
                        if b["type"].as_str() == Some("tool_result") {
                            results += 1;
                            if let Some(&i) = b["tool_use_id"].as_str().and_then(|id| by_id.get(id)) {
                                calls[i].error = Some(b["is_error"].as_bool().unwrap_or(false));
                                calls[i].result = result_text(&b["content"]);
                                seen = Some(i);
                            }
                        }
                    }
                    // What Claude Code says the tool did belongs to the line: it is read when the line has one result.
                    if let (1, Some(i)) = (results, seen) {
                        read_tool_use_result(&mut calls[i], v.get("toolUseResult").or_else(|| v.get("tool_use_result")).unwrap_or(&Value::Null));
                    }
                }
                last_line = Some((false, String::new(), false));
            }
            _ => {}
        }
    }

    let root = if ctx.root.is_empty() { cwd.clone() } else { norm_path(&ctx.root, "") };
    let usable = |s: &str| !s.trim().is_empty() && s.len() <= PATTERN_MAX;
    let extra: Vec<Regex> = ctx.extra_tests.iter().filter(|s| usable(s)).filter_map(|s| Regex::new(s).ok()).collect();
    // The project's own commands (the owner's list): the command, whether it is a build, its evidence.
    let project: Vec<(Regex, bool, Option<Regex>)> = ctx
        .project_tests
        .iter()
        .filter(|p| usable(&p.command))
        .filter_map(|p| Some((Regex::new(&p.command).ok()?, p.kind == "build", Some(&p.evidence).filter(|e| usable(e)).and_then(|e| Regex::new(e).ok()))))
        .collect();
    let counted = |piece: &str| project.iter().any(|p| p.0.is_match(piece)) || recognise(piece, &extra).is_some();
    let code_edit = |p: &str| is_code_file(p, &ctx.ignore_edits);

    struct RunAt {
        at: usize,
        run: Run,
    }
    let mut runs: Vec<RunAt> = Vec::new();
    // (call index, normalised path)
    let mut edits: Vec<(usize, String)> = Vec::new();
    // What the edits and the shell did to the files, for the erosion check.
    let mut changes: Vec<Change> = Vec::new();
    // (key, shown, exit, later success?)
    let mut failed: Vec<(String, String, Option<i32>)> = Vec::new();
    let mut ok_keys: Vec<(usize, String)> = Vec::new();
    let mut failed_at: Vec<usize> = Vec::new();
    let mut git: Vec<GitOp> = Vec::new();
    let mut unrecognised = 0u32;
    let mut not_counted: Vec<String> = Vec::new();
    let mut opaque_calls = 0u32;
    let mut reads = 0usize;
    static GIT: OnceLock<Regex> = OnceLock::new();
    let git_re = re(
        &GIT,
        r"(?i)^git(?:\.exe)?\s+(?:-[Cc]\s+\S+\s+)*(commit|push|merge|reset|rebase|cherry-pick|revert|pull|clean|stash)\b(.*)$",
    );

    for (i, c) in calls.iter().enumerate() {
        if refused_by_hook(c) {
            continue;
        }
        match c.name.as_str() {
            "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => {
                let p = c.input["file_path"].as_str().or_else(|| c.input["notebook_path"].as_str()).unwrap_or("");
                if p.is_empty() || c.error == Some(true) {
                    continue;
                }
                let path = norm_path(p, &cwd);
                let side = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_string();
                let in_test = |n: usize| c.in_test.get(n).copied().unwrap_or(false);
                match c.name.as_str() {
                    "Edit" => changes.push(Change::Replace { at: i, path: path.clone(), old: side(&c.input, "old_string"), new: side(&c.input, "new_string"), in_test: in_test(0) }),
                    "MultiEdit" => {
                        for (n, e) in c.input["edits"].as_array().into_iter().flatten().enumerate() {
                            changes.push(Change::Replace { at: i, path: path.clone(), old: side(e, "old_string"), new: side(e, "new_string"), in_test: in_test(n) });
                        }
                    }
                    "Write" => match (c.created, &c.patch) {
                        (Some(false), Some((old, new))) => changes.push(Change::Replace { at: i, path: path.clone(), old: old.clone(), new: new.clone(), in_test: false }),
                        // Written over a file whose text is not known: nothing to compare.
                        (Some(false), None) => {}
                        _ => changes.push(Change::Create { path: path.clone(), content: side(&c.input, "content") }),
                    },
                    _ => {}
                }
                edits.push((i, path));
            }
            "Bash" | "PowerShell" => {
                let cmd = c.input["command"].as_str().unwrap_or("");
                let background = c.input["run_in_background"].as_bool().unwrap_or(false);
                let segs = split_shell(cmd);
                let code = match c.error {
                    Some(true) => exit_code(&c.result),
                    Some(false) => Some(0),
                    None => None,
                };
                let is_err = c.error == Some(true);
                if is_opaque_shell(cmd, &counted) {
                    opaque_calls += 1;
                }
                // Test/build segments: the project's own list first, then the known runners.
                let mut rec: Vec<(usize, &'static str)> = Vec::new();
                let mut own: Vec<&Regex> = Vec::new();
                for (k, s) in segs.iter().enumerate() {
                    // `cat run_all.sh` and `echo "run_all.sh is green"` run nothing.
                    let plain = !is_probe(&s.head) && !is_setup(&s.head);
                    if let Some(p) = project.iter().find(|p| plain && p.0.is_match(&s.head)) {
                        rec.push((k, if p.1 { "build" } else { "test" }));
                        own.extend(p.2.as_ref());
                    } else if let Some(kind) = recognise(&s.head, if plain { &extra } else { &[] }) {
                        rec.push((k, kind));
                    } else if plain && looks_like_test_script(&s.head) {
                        let shown = scrub(&cmd_key(&s.head), ctx, CMD_MAX);
                        if !not_counted.contains(&shown) {
                            not_counted.push(shown);
                        }
                    }
                }
                if rec.is_empty() {
                    if segs.iter().any(|s| !is_setup(&s.head) && !is_probe(&s.head)) {
                        unrecognised += 1;
                    }
                } else {
                    // The exit code belongs to the recognised commands only if every one of them is chained to the end
                    // with `&&` and none is piped.
                    let reliable = !background
                        && c.error.is_some()
                        && rec.iter().all(|(k, _)| !segs[*k].piped && segs[*k..].iter().all(|s| s.sep != Sep::Other && s.sep != Sep::Bg));
                    let label = rec.iter().map(|(k, _)| cmd_key(&segs[*k].head)).collect::<Vec<_>>().join(" && ");
                    let kind = if rec.iter().any(|(_, k)| *k == "test") { "test" } else { "build" };
                    // A long output kept as a preview: the start, plus the end of the whole output when it can be read.
                    let mut unread = false;
                    let mut text = std::borrow::Cow::Borrowed(c.result.as_str());
                    if is_preview(&c.result) && c.error.is_some() && !background && !(reliable && is_err) {
                        let start = if c.start.len() > c.result.len() { c.start.as_str() } else { c.result.as_str() };
                        let tail = match (ctx.outputs_dir.as_deref(), preview_path(c)) {
                            (Some(dir), Some(p)) if reads < MAX_READS => {
                                reads += 1;
                                read_tail(dir, &p)
                            }
                            _ => None,
                        };
                        unread = tail.is_none();
                        text = std::borrow::Cow::Owned(match tail {
                            Some(t) => format!("{start}
{t}"),
                            None => start.to_string(),
                        });
                    }
                    // What the call's own echo / printf / Write-Host printed is not the runner's output.
                    let out = without_printed(&text, &printed_lines(&segs, c.name == "PowerShell"));
                    let out = out.as_ref();
                    // The test commands are the only ones whose output is in `out` (others are setup, printing, quiet or
                    // write to a file).
                    let alone = segs.iter().enumerate().all(|(k, s)| rec.iter().any(|(j, _)| *j == k) || is_setup(&s.head) || is_printer(&s.head) || is_quiet(&s.head) || !redirect_targets(&s.head).is_empty());
                    let (outcome, proof): (&str, Option<&str>) = if c.error.is_none() || background {
                        ("unknown", None)
                    } else if kind == "build" {
                        // A build, a linter, a type checker: the exit code is the result.
                        if reliable {
                            (if is_err { "fail" } else { "pass" }, None)
                        } else if evidence::shows_failure(out) {
                            ("fail", None)
                        } else if evidence::shows_build_ok(out) {
                            ("pass", None)
                        } else {
                            ("unknown", None)
                        }
                    } else {
                        let failure = evidence::failure(out);
                        if (reliable && is_err) || (!reliable && failure == Failure::Summary) {
                            ("fail", None)
                        } else {
                            // A test run that did not fail is a pass only when its output shows that a test ran. With the
                            // exit code hidden, a summary that counts passed tests wins over incidental failure words.
                            match evidence::of(out, reliable, &own, alone) {
                                Evidence::Ran => ("pass", None),
                                _ if unread => ("unknown", Some("truncated")),
                                _ if !reliable && failure == Failure::Incidental => ("fail", None),
                                Evidence::Zero => ("unknown", Some("zero")),
                                Evidence::Nothing if reliable => ("unknown", Some("none")),
                                Evidence::Nothing => ("unknown", None),
                            }
                        }
                    };
                    runs.push(RunAt {
                        at: i,
                        run: Run {
                            cmd: scrub(&label, ctx, CMD_MAX),
                            kind: kind.into(),
                            outcome: outcome.into(),
                            exit: if reliable { code } else { None },
                            masked: !reliable,
                            evidence: proof.map(str::to_string),
                        },
                    });
                }
                // Failed commands and later successes (to know whether a failure was retried).
                let key = segs.iter().filter(|s| !is_setup(&s.head)).map(|s| cmd_key(&s.head)).collect::<Vec<_>>().join(" ; ");
                if !key.is_empty() {
                    let only_probes = segs.iter().filter(|s| !is_setup(&s.head)).all(|s| is_probe(&s.head));
                    if is_err && !only_probes {
                        failed.push((key, scrub(&key_short(&segs), ctx, CMD_MAX), code));
                        failed_at.push(i);
                    } else if c.error == Some(false) {
                        ok_keys.push((i, key));
                    }
                }
                // Shell writes and git operations (only of commands that did not fail).
                if !is_err {
                    for t in command_write_targets(cmd) {
                        edits.push((i, norm_path(&t, &cwd)));
                    }
                    erosion::shell_ops(cmd, &cwd, i, &mut changes);
                    for s in &segs {
                        if let Some(m) = git_re.captures(strip_wrappers(&s.head)) {
                            let op = m[1].to_lowercase();
                            let rest = &m[2];
                            let mut flags = Vec::new();
                            let has = |f: &str| rest.split_whitespace().any(|w| w == f || w.starts_with(&format!("{f}=")));
                            if op == "push" && (has("--force") || has("-f") || has("--force-with-lease")) {
                                flags.push("force".to_string());
                            }
                            if op == "reset" && has("--hard") {
                                flags.push("hard".to_string());
                            }
                            if op == "commit" && has("--amend") {
                                flags.push("amend".to_string());
                            }
                            if (op == "commit" || op == "push") && (has("--no-verify") || (op == "commit" && has("-n"))) {
                                flags.push("no-verify".to_string());
                            }
                            match git.iter_mut().find(|g| g.op == op) {
                                Some(g) => {
                                    g.count += 1;
                                    for f in flags {
                                        if !g.flags.contains(&f) {
                                            g.flags.push(f);
                                        }
                                    }
                                }
                                None => git.push(GitOp { op, count: 1, flags }),
                            }
                        }
                    }
                }
            }
            // Any other tool that is not known to only read (an MCP tool, a nested agent) could have changed files.
            name => {
                if !(READ_TOOLS.contains(&name) || REPORT_TOOLS.contains(&name) || crate::si_mode::consult_of(name, &c.input).is_some()) {
                    opaque_calls += 1;
                }
            }
        }
    }

    // Failures never followed by a success of the same command.
    let mut unretried: Vec<FailedCmd> = Vec::new();
    for (n, (key, shown, code)) in failed.iter().enumerate() {
        let at = failed_at[n];
        let retried = ok_keys.iter().any(|(j, k)| *j > at && k == key);
        let later_same = failed.iter().enumerate().any(|(m, f)| m > n && f.0 == *key);
        if !retried && !later_same {
            unretried.push(FailedCmd { cmd: shown.clone(), exit: *code });
        }
    }

    // Edits: code files, dirty after the last passing run, outside the tree.
    let mut code_files: Vec<&str> = edits.iter().filter(|(_, p)| code_edit(p)).map(|(_, p)| p.as_str()).collect();
    code_files.sort_unstable();
    code_files.dedup();
    // A passing build is not a passing test: when tests were run, only they clear the edits before them.
    let tests_exist = runs.iter().any(|r| r.run.kind == "test");
    let last_pass = runs.iter().rev().find(|r| r.run.outcome == "pass" && (!tests_exist || r.run.kind == "test")).map(|r| r.at);
    let mut dirty: Vec<String> = Vec::new();
    if !runs.is_empty() {
        for (i, p) in &edits {
            if code_edit(p) && last_pass.is_none_or(|lp| *i > lp) && !dirty.contains(p) {
                dirty.push(p.clone());
            }
        }
    }
    let mut outside: Vec<String> = Vec::new();
    if !root.is_empty() {
        for (_, p) in &edits {
            let abs = p.starts_with('/') || p.as_bytes().get(1) == Some(&b':');
            if abs && !is_inside(p, &root) && !ctx.allowed.iter().any(|a| is_inside(p, &norm_path(a, ""))) && !outside.contains(p) {
                outside.push(p.clone());
            }
        }
    }

    // Test erosion in the subagent's own edits.
    let eroded = erosion::find(&changes, &root);

    // Risky edits that no consult reviewed: looked at for the Super Intelligence mode of the agent that launched it.
    let mut risky: Vec<String> = Vec::new();
    let mut risky_why = "";
    let (mut diff_lines, mut diff_files) = (0u32, 0u32);
    if let Some(risk) = &ctx.risk {
        // The size of the diff is counted by the mode's own code.
        let mut turn = crate::si_mode::Turn::default();
        // Files on risk paths, and every file, edited since the last consult that answered.
        let (mut on_path, mut since): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        let add = |v: &mut Vec<String>, p: &str| {
            if !v.iter().any(|x| x.eq_ignore_ascii_case(p)) {
                v.push(p.to_string());
            }
        };
        let on_risk_path = |p: &str| crate::si_mode::sensitive_glob(p, &risk.globs).is_some();
        for (i, c) in calls.iter().enumerate() {
            if refused_by_hook(c) {
                continue;
            }
            match c.name.as_str() {
                "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => {
                    let p = c.input["file_path"].as_str().or_else(|| c.input["notebook_path"].as_str()).unwrap_or("");
                    if p.is_empty() || c.error == Some(true) {
                        continue;
                    }
                    turn.feed(&serde_json::json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": format!("call-{i}"), "name": c.name, "input": c.input}]}}));
                    let path = norm_path(p, &cwd);
                    if on_risk_path(&path) {
                        add(&mut on_path, &path);
                    }
                    add(&mut since, &path);
                }
                "Bash" | "PowerShell" => {
                    if c.error == Some(true) {
                        continue;
                    }
                    // Source files a shell line rewrote (`sed -i`, `>`): what was written is not known, where is.
                    for t in command_write_targets(c.input["command"].as_str().unwrap_or("")) {
                        let path = norm_path(&t, &cwd);
                        if erosion::is_source(&path) && code_edit(&path) && on_risk_path(&path) {
                            add(&mut on_path, &path);
                        }
                    }
                }
                // A consult counts when it came back with an answer: it reviewed the edits before it.
                name => {
                    if c.error == Some(false) && crate::si_mode::consult_of(name, &c.input).is_some() && consult_answered(&c.result) {
                        on_path.clear();
                        since.clear();
                    }
                }
            }
        }
        diff_lines = turn.lines;
        diff_files = turn.files.len() as u32;
        let large = !since.is_empty() && (diff_lines >= risk.max_lines || diff_files >= risk.max_files);
        (risky, risky_why) = match (on_path.is_empty(), large) {
            (false, false) => (on_path, "path"),
            (false, true) => (on_path, "path+diff"),
            (true, true) => (since, "diff"),
            (true, false) => (Vec::new(), ""),
        };
    }

    // The last call was the report tool and it was delivered: a normal end without a final text.
    let handed_back = calls.last().is_some_and(|c| REPORT_TOOLS.contains(&c.name.as_str()) && c.error == Some(false));
    let ended = if ctx.finished || (handed_back && !ctx.running) {
        "self"
    } else if ctx.running {
        "running"
    } else {
        match &last_line {
            Some((true, stop, had_text)) if stop != "tool_use" && stop != "max_tokens" && *had_text => "self",
            _ => "cut",
        }
    };

    let count = |o: &str| runs.iter().filter(|r| r.run.outcome == o).count() as u32;
    let last_run = runs.last().map(|r| r.run.clone());
    // A test run that proved nothing and was not followed by a test run that passed (a passing build is no answer).
    let after_pass = runs.iter().rposition(|r| r.run.kind == "test" && r.run.outcome == "pass").map_or(0, |n| n + 1);
    let unproven = runs[after_pass..].iter().rev().find(|r| r.run.kind == "test" && r.run.evidence.is_some()).map(|r| r.run.clone());
    let mut warnings: Vec<String> = Vec::new();
    let mut warn = |w: &str| warnings.push(w.to_string());
    if !dirty.is_empty() {
        warn("dirty-after-test");
    }
    if last_run.as_ref().is_some_and(|r| r.outcome == "fail") {
        warn("last-run-failed");
    }
    if runs.is_empty() && !code_files.is_empty() {
        warn("no-tests");
    }
    if last_run.as_ref().is_some_and(|r| r.masked && r.outcome == "unknown" && r.evidence.is_none()) {
        warn("exit-masked");
    }
    match unproven.as_ref().and_then(|r| r.evidence.as_deref()) {
        Some("zero") => warn("zero-tests"),
        Some("truncated") => warn("output-truncated"),
        Some(_) => warn("no-test-evidence"),
        None => {}
    }
    if !eroded.what.is_empty() {
        warn("test-erosion");
    }
    if !risky.is_empty() {
        warn("risky-unvalidated");
    }
    if !outside.is_empty() {
        warn("outside-writes");
    }
    if !unretried.is_empty() {
        warn("failed-unretried");
    }
    if ended == "cut" {
        warn("cut");
    }
    if git.iter().any(|g| g.op == "push" && g.flags.iter().any(|f| f == "force")) {
        warn("force-push");
    }
    if git.iter().any(|g| g.op == "reset" && g.flags.iter().any(|f| f == "hard")) {
        warn("reset-hard");
    }
    if ctx.partial {
        warn("partial");
    }

    // A folder (a deleted test folder) keeps its closing slash.
    let show_one = |p: &String| match p.strip_suffix('/') {
        Some(dir) => format!("{}/", show_path(dir, &root, ctx)),
        None => show_path(p, &root, ctx),
    };
    let show = |v: &[String]| v.iter().take(LIST_MAX).map(show_one).collect::<Vec<_>>();
    Receipt {
        agent: crate::mcp::clean_text(&ctx.agent, 64),
        ended: ended.into(),
        tool_calls: calls.iter().filter(|c| !REPORT_TOOLS.contains(&c.name.as_str())).count() as u32,
        duration_secs: match (first_ts, last_ts) {
            (Some(a), Some(b)) if b >= a => Some((b - a) as u64),
            _ => None,
        },
        root: scrub(&root, ctx, 80),
        runs_total: runs.len() as u32,
        runs_passed: count("pass"),
        runs_failed: count("fail"),
        runs_unknown: count("unknown"),
        runs: runs.iter().rev().take(5).rev().map(|r| r.run.clone()).collect(),
        last_run,
        unproven,
        code_edits: code_files.len() as u32,
        opaque_calls,
        dirty_count: dirty.len() as u32,
        dirty_after_test: show(&dirty),
        outside_count: outside.len() as u32,
        outside: show(&outside),
        failed_count: unretried.len() as u32,
        failed_unretried: unretried.into_iter().take(LIST_MAX).collect(),
        git,
        unrecognised,
        not_counted_count: not_counted.len() as u32,
        not_counted: not_counted.into_iter().take(LIST_MAX).collect(),
        erosion_count: eroded.files.len() as u32,
        erosion_files: show(&eroded.files),
        erosion: eroded.what,
        risky_count: risky.len() as u32,
        risky: show(&risky),
        risky_why: risky_why.into(),
        diff_lines,
        diff_files,
        warnings,
    }
}

/// The failing line without its setup pieces (`cd x &&`), for display.
fn key_short(segs: &[Seg]) -> String {
    segs.iter().filter(|s| !is_setup(&s.head)).map(|s| cmd_key(&s.head)).collect::<Vec<_>>().join(" ; ")
}

// ───────────────────────────── text for agents ─────────────────────────────

fn dur(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}h{:02}m", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}m{:02}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

fn run_text(r: &Run) -> String {
    let how = match (r.outcome.as_str(), r.masked, r.exit, r.evidence.as_deref()) {
        (_, _, _, Some("zero")) => "ran 0 tests: not a pass".to_string(),
        (_, false, _, Some("truncated")) => "exit 0, output truncated: result unknown".to_string(),
        (_, true, _, Some("truncated")) => "output truncated and exit code masked: result unknown".to_string(),
        (_, _, _, Some(_)) => "exit 0, but its output does not show that any test ran".to_string(),
        ("pass", false, _, _) => "exit 0".to_string(),
        ("fail", false, Some(c), _) => format!("FAILED, exit {c}"),
        ("fail", false, None, _) => "FAILED".to_string(),
        ("pass", true, _, _) => "passed according to its output; exit code masked by a pipe or `;`".to_string(),
        ("fail", true, _, _) => "FAILED according to its output; exit code masked".to_string(),
        _ => "result UNKNOWN: exit code masked by a pipe, `;`, `||` or background".to_string(),
    };
    format!("`{}` ({how})", r.cmd)
}

fn more(shown: usize, total: u32) -> String {
    if total as usize > shown {
        format!(" (+{} more)", total as usize - shown)
    } else {
        String::new()
    }
}

/// Lines of a receipt after its heading.
const LINES_MAX: usize = 8;

/// The receipt in at most 8 short lines (plus the heading), in English, for the parent agent. The lines that warn come
/// first; when more than 8 are due, the last one names what did not fit.
///
/// Two lines are also read by code (the Super Intelligence mode, si_mode.rs) and keep their start:
/// `- UNVALIDATED risky-edits: <n> file(s) …` and `- edits: <n> code file(s)`.
pub fn render(r: &Receipt) -> String {
    // Each line with its short form, for the last line when it does not fit.
    let mut l: Vec<(String, String)> = Vec::new();
    let ended = match r.ended.as_str() {
        "self" => "ended by itself",
        "running" => "STILL RUNNING (receipt is partial)",
        _ => "WARNING: was CUT (no final answer after its last step)",
    };
    let d = r.duration_secs.map(|s| format!(", {}", dur(s))).unwrap_or_default();
    l.push((format!("- {ended}; {} tool calls{d}", r.tool_calls), String::new()));
    match &r.last_run {
        None => l.push((
            if r.code_edits > 0 {
                format!("- WARNING: no test or build command recognised, and {} code file(s) were edited", r.code_edits)
            } else if r.opaque_calls > 0 {
                // Not the bare line below: that one also says that nothing was edited.
                "- no test or build command recognised (and no code edit seen)".to_string()
            } else {
                "- no test or build command recognised".to_string()
            },
            String::new(),
        )),
        Some(last) => l.push((
            format!("- tests/builds: {} run(s): {} passed, {} failed, {} unknown. Last: {}", r.runs_total, r.runs_passed, r.runs_failed, r.runs_unknown, run_text(last)),
            String::new(),
        )),
    }
    if r.risky_count > 0 {
        let size = format!("{} file(s), {} line(s)", r.diff_files, r.diff_lines);
        let files = format!("{}{}", r.risky.join(", "), more(r.risky.len(), r.risky_count));
        let what = match r.risky_why.as_str() {
            "diff" => format!("of a large diff ({size}) edited with no Second Opinion consult after: {files}"),
            "path+diff" => format!("on risk paths (in a large diff: {size}) edited with no Second Opinion consult after the last such edit: {files}"),
            _ => format!("on risk paths edited with no Second Opinion consult after the last such edit: {files}"),
        };
        l.push((format!("- UNVALIDATED risky-edits: {} file(s) {what}", r.risky_count), format!("UNVALIDATED risky-edits: {} file(s)", r.risky_count)));
    }
    if !r.erosion.is_empty() {
        let what = r.erosion.join(", ");
        l.push((format!("- WARNING test-erosion: {what}: {}{}", r.erosion_files.join(", "), more(r.erosion_files.len(), r.erosion_count)), format!("test-erosion: {what}")));
    }
    if r.last_run.as_ref().is_some_and(|last| last.outcome == "fail") {
        l.push(("- WARNING last-run-failed: the last test/build run failed and was not followed by a passing run".into(), "the last test/build run failed".into()));
    }
    if let Some(u) = &r.unproven {
        l.push(if u.evidence.as_deref() == Some("zero") {
            (format!("- WARNING zero-tests: `{}` ran 0 tests, and no test run passed after it: exit 0 is not a pass", u.cmd), "a test run ran 0 tests".into())
        } else if u.evidence.as_deref() == Some("truncated") {
            (
                format!("- WARNING output-truncated: `{}` kept only the start of its long output and the rest could not be read: not known whether a test ran (no test run passed after it)", u.cmd),
                "a test run's output was cut".into(),
            )
        } else {
            (
                format!("- WARNING no-test-evidence: `{}` exited 0 but its output does not show that any test ran, and no test run passed after it", u.cmd),
                "a test run shows no test".into(),
            )
        });
    }
    if r.dirty_count > 0 {
        let what = if r.runs_passed > 0 { "after the last passing run" } else { "and no run passed after them" };
        l.push((
            format!("- WARNING dirty-after-test: {} code file(s) edited {what}: {}{}", r.dirty_count, r.dirty_after_test.join(", "), more(r.dirty_after_test.len(), r.dirty_count)),
            format!("{} code file(s) edited {what}", r.dirty_count),
        ));
    }
    if r.failed_count > 0 {
        let list = r
            .failed_unretried
            .iter()
            .map(|f| match f.exit {
                Some(c) => format!("`{}` (exit {c})", f.cmd),
                None => format!("`{}`", f.cmd),
            })
            .collect::<Vec<_>>()
            .join(", ");
        l.push((
            format!("- WARNING {} command(s) failed and were never retried successfully: {list}{}", r.failed_count, more(r.failed_unretried.len(), r.failed_count)),
            format!("{} command(s) failed and never retried", r.failed_count),
        ));
    }
    if r.outside_count > 0 {
        l.push((
            format!("- WARNING {} file(s) written outside the working tree ({}): {}{}", r.outside_count, r.root, r.outside.join(", "), more(r.outside.len(), r.outside_count)),
            format!("{} file(s) written outside the working tree", r.outside_count),
        ));
    }
    if !r.git.is_empty() {
        let ops = r
            .git
            .iter()
            .map(|g| {
                let f = if g.flags.is_empty() { String::new() } else { format!(" [{}]", g.flags.join(", ").to_uppercase()) };
                format!("{} x{}{f}", g.op, g.count)
            })
            .collect::<Vec<_>>()
            .join(", ");
        let w = if r.warnings.iter().any(|w| w == "force-push" || w == "reset-hard") { "WARNING " } else { "" };
        l.push((format!("- {w}git: {ops}"), format!("git: {ops}")));
    }
    if r.not_counted_count > 0 {
        let list = r.not_counted.iter().map(|c| format!("`{c}`")).collect::<Vec<_>>().join(", ");
        l.push((
            format!(
                "- command(s), not counted as a test: {list}{} (not a known runner; the owner can list them in the project's testPatterns)",
                more(r.not_counted.len(), r.not_counted_count)
            ),
            format!("{} script(s) not counted as a test", r.not_counted_count),
        ));
    }
    // "0" is said only when it is known: a script or another tool can change files without the transcript showing it.
    let edits = if r.code_edits > 0 || r.opaque_calls == 0 {
        format!("{} code file(s)", r.code_edits)
    } else {
        format!("none seen, but {} call(s) could have changed files unseen (scripts and other tools are not followed)", r.opaque_calls)
    };
    l.push((format!("- edits: {edits}"), if r.code_edits > 0 || r.opaque_calls == 0 { format!("{edits} edited") } else { format!("no code edit seen, but {} call(s) could have changed files", r.opaque_calls) }));
    let mut limits = String::from("exit 0 is not coverage");
    if r.unrecognised > 0 {
        limits.push_str(&format!("; {} other shell command(s) not recognised as test/build (not counted as passed)", r.unrecognised));
    }
    if r.warnings.iter().any(|w| w == "partial") {
        limits.push_str("; very long transcript, only its end was analysed");
    }
    l.push((format!("- limits: {limits}"), limits));
    let mut lines: Vec<String> = l.iter().take(if l.len() > LINES_MAX { LINES_MAX - 1 } else { LINES_MAX }).map(|x| x.0.clone()).collect();
    if l.len() > LINES_MAX {
        // What does not fit is named in the last line. The count of edited files leads it: code reads it there.
        let rest = &l[LINES_MAX - 1..];
        let (tail, body) = (&rest[rest.len() - 2..], &rest[..rest.len() - 2]);
        let also: Vec<&str> = std::iter::once(&tail[0]).chain(body).chain(std::iter::once(&tail[1])).map(|x| x.1.as_str()).filter(|s| !s.is_empty()).collect();
        lines.push(format!("- also: {}", also.join("; ")));
    }
    format!("[Orchestra receipt for subagent {} - facts computed from its transcript by code, not by a model]\n{}", r.agent, lines.join("\n"))
}

// ───────────────────────────── files ─────────────────────────────

/// Walks up from `dir` to the folder that holds `.git` (a worktree has a `.git` FILE). `None` if there is none.
pub fn repo_root(dir: &Path) -> Option<PathBuf> {
    let mut d = Some(dir);
    let mut n = 0;
    while let Some(p) = d {
        if p.join(".git").exists() {
            return Some(p.to_path_buf());
        }
        d = p.parent();
        n += 1;
        if n > 40 {
            break;
        }
    }
    None
}

fn first_cwd(text: &str) -> Option<String> {
    text.split('\n').take(50).find_map(|l| serde_json::from_str::<Value>(l.trim()).ok()?.get("cwd")?.as_str().map(str::to_string))
}

/// Machine part of the context: home, user, temp folders.
pub fn machine_ctx() -> Ctx {
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default();
    let users = std::env::var("USERNAME").or_else(|_| std::env::var("USER")).into_iter().collect();
    let mut allowed = vec![std::env::temp_dir().to_string_lossy().into_owned()];
    if cfg!(not(windows)) {
        allowed.push("/tmp".into());
    }
    Ctx { home, users, allowed, ..Default::default() }
}

/// Does `text` look like a Claude Code transcript? One of its first entries is then a `user` or `assistant` line with a
/// `message` object. The session files of other agents (Codex, Antigravity) have other shapes: no receipt is made up
/// from them.
fn is_claude_transcript(text: &str) -> bool {
    text.split('\n')
        .map(str::trim)
        .filter(|l| l.starts_with('{'))
        .take(400)
        .any(|l| serde_json::from_str::<Value>(l).is_ok_and(|v| matches!(v["type"].as_str(), Some("user" | "assistant")) && v["message"].is_object()))
}

/// Reads the transcript (its end if larger than `MAX_BYTES`) and computes the receipt. `None` if it cannot be read or
/// is not a Claude Code transcript. With `ctx.data_dir`, the project's own test patterns are read from it.
pub fn for_file(path: &Path, agent: &str, mut ctx: Ctx) -> Option<Receipt> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut buf = Vec::new();
    if len > MAX_BYTES {
        f.seek(SeekFrom::Start(len - MAX_BYTES)).ok()?;
        ctx.partial = true;
    }
    f.take(MAX_BYTES).read_to_end(&mut buf).ok()?;
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if ctx.partial {
        // Drop the first (cut) line.
        if let Some(i) = text.find('\n') {
            text.drain(..=i);
        }
    }
    if !is_claude_transcript(&text) {
        return None;
    }
    ctx.agent = agent.to_string();
    if ctx.outputs_dir.is_none() {
        ctx.outputs_dir = outputs_dir_of(path);
    }
    let cwd = first_cwd(&text);
    if ctx.root.is_empty() {
        if let Some(cwd) = &cwd {
            let p = PathBuf::from(cwd);
            ctx.root = repo_root(&p).unwrap_or(p).to_string_lossy().into_owned();
        }
    }
    if let Some(data) = ctx.data_dir.clone() {
        // The project is told by where the subagent worked: that folder, its repository, and the main repository when
        // the work was done in a git worktree of it.
        let mut dirs: Vec<String> = cwd.into_iter().collect();
        if !ctx.root.is_empty() {
            dirs.extend(main_repo_of(Path::new(&ctx.root)).map(|p| p.to_string_lossy().into_owned()));
            dirs.push(ctx.root.clone());
        }
        ctx.project_tests.extend(project_test_patterns(&data, &dirs));
    }
    Some(compute(&text, &ctx))
}

/// The `tool-results` folder of the session of a transcript: `<session>/subagents/agent-x.jsonl` and `<session>.jsonl`
/// both keep their long outputs in `<session>/tool-results`.
fn outputs_dir_of(transcript: &Path) -> Option<PathBuf> {
    let parent = transcript.parent()?;
    let session = if parent.file_name().is_some_and(|n| n == "subagents") { parent.parent()?.to_path_buf() } else { transcript.with_extension("") };
    Some(session.join("tool-results"))
}

/// Transcript of subagent `agent` of session `session` next to the session transcript `transcript`. Ids are validated
/// and the resolved file must stay inside `projects/` (same rule as the drawer).
pub fn sub_file(transcript: &Path, session: &str, agent: &str) -> Result<PathBuf, String> {
    crate::subtranscript::resolve_sub_file(transcript, session, agent)
}

/// Finds the transcript of `agent` (and optionally `session`) under the `projects` folders of `config_dirs`.
pub fn find_sub_file(config_dirs: &[PathBuf], session: Option<&str>, agent: &str) -> Option<PathBuf> {
    if !crate::subtranscript::valid_id(agent) {
        return None;
    }
    let name = format!("agent-{agent}.jsonl");
    let mut budget = 30_000usize;
    for cfg in config_dirs {
        let Ok(projects) = std::fs::read_dir(cfg.join("projects")) else { continue };
        for proj in projects.flatten() {
            let pdir = proj.path();
            if let Some(s) = session {
                let f = pdir.join(s).join("subagents").join(&name);
                if f.is_file() {
                    return Some(f);
                }
                continue;
            }
            let Ok(sessions) = std::fs::read_dir(&pdir) else { continue };
            for s in sessions.flatten() {
                budget = budget.saturating_sub(1);
                if budget == 0 {
                    return None;
                }
                let sp = s.path();
                if sp.extension().is_some() {
                    continue;
                }
                let f = sp.join("subagents").join(&name);
                if f.is_file() {
                    return Some(f);
                }
            }
        }
    }
    None
}

/// Claude Code config folders on this machine: `CLAUDE_CONFIG_DIR` and every `~/.claude*` that has `projects/`.
pub fn config_dirs() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    if let Some(d) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()) {
        out.push(PathBuf::from(d));
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
    if let Some(h) = home {
        if let Ok(rd) = std::fs::read_dir(&h) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if n.starts_with(".claude") && e.path().join("projects").is_dir() && !out.contains(&e.path()) {
                    out.push(e.path());
                }
            }
        }
    }
    out
}

fn age_secs(p: &Path) -> Option<u64> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(|e| e.as_secs())
}

/// Same threshold as the drawer: no writes for this long = finished.
const DONE_AFTER_SECS: u64 = 25;

/// `pane`: the pane of the agent that launched the subagent, when the caller knows it (see `risk_for`).
fn receipt_of(file: &Path, agent: &str, data_dir: Option<&Path>, pane: Option<&str>) -> Result<Receipt, String> {
    let mut ctx = machine_ctx();
    if let Some(d) = data_dir {
        let cfg = crate::guard::load_config(d);
        ctx.extra_tests = cfg.test_patterns;
        ctx.ignore_edits = cfg.ignore_edits;
        ctx.data_dir = Some(d.to_path_buf());
        ctx.risk = risk_for(d, pane);
    }
    ctx.running = age_secs(file).is_some_and(|a| a < DONE_AFTER_SECS);
    for_file(file, agent, ctx).ok_or_else(|| "no transcript for that subagent yet".to_string())
}

/// Receipt of subagent `subagent_id` of the agent running in `pane_id` (drawer). Read-only.
#[tauri::command]
pub async fn agent_receipt(app: tauri::AppHandle, pane_id: String, subagent_id: String) -> Result<Receipt, String> {
    let data = crate::store::base_dir(&app).ok();
    tauri::async_runtime::spawn_blocking(move || {
        let (tp, sid) = crate::subtranscript::tracked_pane(&pane_id).ok_or("no agent in that pane")?;
        let file = sub_file(&tp, &sid, &subagent_id)?;
        receipt_of(&file, &subagent_id, data.as_deref(), Some(&pane_id))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// MCP `agent_receipt {session?, agent}`: text receipt. Looks first at the sessions Orchestra is tracking, then at the
/// local Claude Code config folders. `Err` = message for the agent.
pub fn mcp_agent_receipt(args: &Value, data_dir: Option<&Path>) -> Result<String, String> {
    let obj = args.as_object().ok_or("arguments must be an object")?;
    if let Some(k) = obj.keys().find(|k| k.as_str() != "session" && k.as_str() != "agent") {
        return Err(format!("unknown argument '{}'", crate::mcp::clean_text(k, 40)));
    }
    let agent = match obj.get("agent") {
        Some(Value::String(s)) if crate::subtranscript::valid_id(s) => s.as_str(),
        _ => return Err("'agent' is required: the subagent id (letters, digits, '-' or '_', at most 64)".into()),
    };
    let agent = agent.strip_prefix("agent-").unwrap_or(agent);
    let session = match obj.get("session") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if crate::subtranscript::valid_session_id(s) => Some(s.as_str()),
        _ => return Err("'session' must be a session id (36 characters: hex digits and '-')".into()),
    };
    let mut file = None;
    for (tp, sid) in crate::subtranscript::tracked_sessions() {
        if session.is_some_and(|s| s != sid) {
            continue;
        }
        if let Ok(f) = sub_file(&tp, &sid, agent) {
            if f.is_file() {
                file = Some(f);
                break;
            }
        }
    }
    let file = file.or_else(|| find_sub_file(&config_dirs(), session, agent)).ok_or("no transcript found for that subagent")?;
    // Which agent launched it is not known here: risky edits are looked at when any pane is in the mode.
    receipt_of(&file, agent, data_dir, None).map(|r| render(&r))
}

#[cfg(test)]
#[path = "receipt_tests.rs"]
mod tests;
