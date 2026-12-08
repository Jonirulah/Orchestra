//! Subagent receipts: objective facts about what a subagent did, computed from its transcript
//! (`<session>/subagents/agent-<id>.jsonl`) with deterministic code. No model is involved (zero tokens).
//!
//! A receipt answers what a summary cannot be trusted on: which test/build commands ran last and how they ended,
//! whether code was edited AFTER the last passing run (`dirty-after-test`), files written outside the working
//! tree, commands that failed and were never retried, git operations, and whether the agent ended by itself.
//!
//! Honest limits (also stated in the text given to agents):
//! - exit 0 is not coverage: a passing command says nothing about what it tested;
//! - a command that is not recognised is "not recognised", never "passed";
//! - an exit code hidden by a pipe (`cargo test | tail`) or by `;` / `||` is reported as masked, and the result is then
//!   read from well-known output markers or left as unknown;
//! - edits are the file tools (Write/Edit/MultiEdit/NotebookEdit) plus obvious shell writes (`>`, `sed -i`, `tee`,
//!   `Set-Content`, `Out-File`); a script that rewrites files is not seen.
//!
//! Everything here is pure (`compute` over the transcript text) except `for_file` / `find_sub_file`, which read.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use serde::Serialize;
use serde_json::Value;

/// Max bytes of a transcript that are analysed (the END of the file when it is larger).
pub const MAX_BYTES: u64 = 32 * 1024 * 1024;
const CMD_MAX: usize = 70;
const LIST_MAX: usize = 3;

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
    /// Distinct code files edited (state/notes files are not counted).
    pub code_edits: u32,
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
    /// Machine codes: dirty-after-test, last-run-failed, no-tests, exit-masked, outside-writes, failed-unretried,
    /// cut, force-push, reset-hard, partial.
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
}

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

/// Notes and state files do not count as code edits.
fn is_code_file(path: &str, extra_ignore: &[String]) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    if matches!(ext_of(path).as_str(), "md" | "mdx" | "txt" | "log" | "rst" | "adoc") {
        return false;
    }
    if name.starts_with("_estado") || name.starts_with("_state") || name.starts_with("estado.") || name.starts_with("state.") {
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
            p("test", r"^cargo(?:\.exe)?\s+(?:\+\S+\s+)?(?:test|nextest|bench)\b"),
            p("build", r"^cargo(?:\.exe)?\s+(?:\+\S+\s+)?(?:build|check|clippy)\b"),
            p("test", r"^(?:npm|pnpm|yarn|bun)(?:\.cmd)?\s+(?:run\s+)?(?:test|check|lint|typecheck|i18n:check)[\w:.-]*"),
            p("build", r"^(?:npm|pnpm|yarn|bun)(?:\.cmd)?\s+(?:run\s+)?build[\w:.-]*"),
            p("test", r"^(?:npx|pnpx|bunx)(?:\.cmd)?\s+(?:--?\S+\s+)*(?:vitest|jest|mocha|playwright|svelte-check|tsc|eslint)\b"),
            p("test", r"^(?:node|tsx|bun)(?:\.exe)?\s+(?:\S+\s+)*--test\b"),
            p("test", r"^(?:(?:python[0-9.]*|py)(?:\.exe)?\s+-m\s+)?(?:pytest|unittest|tox|nox)\b"),
            p("test", r"^go\s+(?:test|vet)\b"),
            p("build", r"^go\s+build\b"),
            p("test", r"^dotnet\s+test\b"),
            p("build", r"^dotnet\s+build\b"),
            p("build", r"^(?:make|mingw32-make|ninja)\b"),
            p("build", r"^cmake\s+--build\b"),
            p("test", r"^ctest\b"),
            p("test", &format!(r"^{dir}gradlew?(?:\.bat)?\s+.*\b(?:test|check)\b")),
            p("build", &format!(r"^{dir}gradlew?(?:\.bat)?\s+.*\b(?:build|assemble)\w*")),
            p("test", r"^mvn(?:\.cmd)?\s+.*\b(?:test|verify)\b"),
            p("test", &format!(r#"^{dir}godot[^\s"']*["']?\s.*--headless"#)),
            p("test", &format!(r#"^(?:(?:bash|sh)\s+)?{dir}godot[bq]\.sh\b"#)),
            // Project gate scripts: run_all.sh, run_fusion.sh, tools/lint/run_lint.sh, scripts/x.test.mjs, check_foo.ps1…
            p(
                "test",
                &format!(
                    r#"^(?:(?:bash|sh|pwsh|powershell|python[0-9.]*|py|node)(?:\.exe)?\s+(?:-\S+\s+)*)?["']?{dir}(?:run_[a-z0-9_]+|[a-z0-9_.-]*(?:tests?|lint|check|gate|verify|smoke)[a-z0-9_.-]*)\.(?:sh|ps1|py|mjs|js|cmd|bat)\b"#
                ),
            ),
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

fn is_setup(head: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(?i)^(?:cd|pushd|popd|export|set|source|\.|set-location|sl|echo)\b").is_match(strip_wrappers(head))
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

/// Result read from well-known output markers when the exit code cannot be trusted. `None` = cannot tell.
fn outcome_from_output(text: &str) -> Option<bool> {
    static FAIL: OnceLock<Regex> = OnceLock::new();
    static PASS: OnceLock<Regex> = OnceLock::new();
    let fail = re(
        &FAIL,
        r"(?m)test result: FAILED|error: could not compile|^error(?:\[E\d+\])?:|\b[1-9]\d* (?:failed|failing|errors?)\b|^FAILED\b|^\s*FAIL\b|npm ERR!|Traceback \(most recent call last\)|SCRIPT ERROR|panicked at|\bfailures:\s*$",
    );
    if fail.is_match(text) {
        return Some(false);
    }
    let pass = re(
        &PASS,
        r"(?m)test result: ok\b|\b\d+ passed\b|\b0 errors\b|^\s*Finished\b.*\bprofile\b|All tests passed|^\s*PASS\b|\bTests:\s+\d+ passed|\bpass(?:ed)? \d+\b",
    );
    pass.is_match(text).then_some(true)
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

struct Call {
    name: String,
    input: Value,
    /// `None` until its tool_result is seen.
    error: Option<bool>,
    result: String,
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
                                calls.push(Call {
                                    name: b["name"].as_str().unwrap_or("").to_string(),
                                    input: b["input"].clone(),
                                    error: None,
                                    result: String::new(),
                                });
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
                    for b in blocks {
                        if b["type"].as_str() == Some("tool_result") {
                            if let Some(&i) = b["tool_use_id"].as_str().and_then(|id| by_id.get(id)) {
                                calls[i].error = Some(b["is_error"].as_bool().unwrap_or(false));
                                calls[i].result = result_text(&b["content"]);
                            }
                        }
                    }
                }
                last_line = Some((false, String::new(), false));
            }
            _ => {}
        }
    }

    let root = if ctx.root.is_empty() { cwd.clone() } else { norm_path(&ctx.root, "") };
    let extra: Vec<Regex> = ctx.extra_tests.iter().filter(|s| s.len() <= 300).filter_map(|s| Regex::new(s).ok()).collect();

    struct RunAt {
        at: usize,
        run: Run,
    }
    let mut runs: Vec<RunAt> = Vec::new();
    // (call index, normalised path)
    let mut edits: Vec<(usize, String)> = Vec::new();
    // (key, shown, exit, later success?)
    let mut failed: Vec<(String, String, Option<i32>)> = Vec::new();
    let mut ok_keys: Vec<(usize, String)> = Vec::new();
    let mut failed_at: Vec<usize> = Vec::new();
    let mut git: Vec<GitOp> = Vec::new();
    let mut unrecognised = 0u32;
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
                if !p.is_empty() && c.error != Some(true) {
                    edits.push((i, norm_path(p, &cwd)));
                }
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
                // Recognised test/build segments.
                let mut rec: Vec<(usize, &'static str)> = Vec::new();
                for (k, s) in segs.iter().enumerate() {
                    if let Some(kind) = recognise(&s.head, &extra) {
                        rec.push((k, kind));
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
                    let outcome = if reliable {
                        Some(!is_err)
                    } else if c.error.is_some() && !background {
                        // A failure of the whole line with a recognised command in it is still a failure when the output says so.
                        outcome_from_output(&c.result)
                    } else {
                        None
                    };
                    runs.push(RunAt {
                        at: i,
                        run: Run {
                            cmd: scrub(&label, ctx, CMD_MAX),
                            kind: kind.into(),
                            outcome: match outcome {
                                Some(true) => "pass",
                                Some(false) => "fail",
                                None => "unknown",
                            }
                            .into(),
                            exit: if reliable { code } else { None },
                            masked: !reliable,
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
            _ => {}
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
    let code_edit = |p: &str| is_code_file(p, &ctx.ignore_edits);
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
    if last_run.as_ref().is_some_and(|r| r.masked && r.outcome == "unknown") {
        warn("exit-masked");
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

    let show = |v: &[String]| v.iter().take(LIST_MAX).map(|p| show_path(p, &root, ctx)).collect::<Vec<_>>();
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
        code_edits: code_files.len() as u32,
        dirty_count: dirty.len() as u32,
        dirty_after_test: show(&dirty),
        outside_count: outside.len() as u32,
        outside: show(&outside),
        failed_count: unretried.len() as u32,
        failed_unretried: unretried.into_iter().take(LIST_MAX).collect(),
        git,
        unrecognised,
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
    let how = match (r.outcome.as_str(), r.masked, r.exit) {
        ("pass", false, _) => "exit 0".to_string(),
        ("fail", false, Some(c)) => format!("FAILED, exit {c}"),
        ("fail", false, None) => "FAILED".to_string(),
        ("pass", true, _) => "passed according to its output; exit code masked by a pipe or `;`".to_string(),
        ("fail", true, _) => "FAILED according to its output; exit code masked".to_string(),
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

/// The receipt in at most 8 short lines (plus the heading), in English, for the parent agent.
pub fn render(r: &Receipt) -> String {
    let mut l: Vec<String> = Vec::new();
    let ended = match r.ended.as_str() {
        "self" => "ended by itself",
        "running" => "STILL RUNNING (receipt is partial)",
        _ => "WARNING: was CUT (no final answer after its last step)",
    };
    let d = r.duration_secs.map(|s| format!(", {}", dur(s))).unwrap_or_default();
    l.push(format!("- {ended}; {} tool calls{d}", r.tool_calls));
    match &r.last_run {
        None => l.push(if r.code_edits > 0 {
            format!("- WARNING: no test or build command recognised, and {} code file(s) were edited", r.code_edits)
        } else {
            "- no test or build command recognised".to_string()
        }),
        Some(last) => {
            l.push(format!(
                "- tests/builds: {} run(s): {} passed, {} failed, {} unknown. Last: {}",
                r.runs_total,
                r.runs_passed,
                r.runs_failed,
                r.runs_unknown,
                run_text(last)
            ));
            if last.outcome == "fail" {
                l.push("- WARNING last-run-failed: the last test/build run failed and was not followed by a passing run".into());
            }
        }
    }
    if r.dirty_count > 0 {
        let what = if r.runs_passed > 0 { "after the last passing run" } else { "and no run passed after them" };
        l.push(format!(
            "- WARNING dirty-after-test: {} code file(s) edited {what}: {}{}",
            r.dirty_count,
            r.dirty_after_test.join(", "),
            more(r.dirty_after_test.len(), r.dirty_count)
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
        l.push(format!("- WARNING {} command(s) failed and were never retried successfully: {list}{}", r.failed_count, more(r.failed_unretried.len(), r.failed_count)));
    }
    if r.outside_count > 0 {
        l.push(format!(
            "- WARNING {} file(s) written outside the working tree ({}): {}{}",
            r.outside_count,
            r.root,
            r.outside.join(", "),
            more(r.outside.len(), r.outside_count)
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
        l.push(format!("- {w}git: {ops}"));
    }
    let mut limits = String::from("- limits: exit 0 is not coverage");
    if r.unrecognised > 0 {
        limits.push_str(&format!("; {} other shell command(s) not recognised as test/build (not counted as passed)", r.unrecognised));
    }
    if r.warnings.iter().any(|w| w == "partial") {
        limits.push_str("; very long transcript, only its end was analysed");
    }
    l.push(limits);
    l.truncate(8);
    format!("[Orchestra receipt for subagent {} - facts computed from its transcript by code, not by a model]\n{}", r.agent, l.join("\n"))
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

/// Reads the transcript (its end if larger than `MAX_BYTES`) and computes the receipt. `None` if it cannot be read.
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
    ctx.agent = agent.to_string();
    if ctx.root.is_empty() {
        if let Some(cwd) = first_cwd(&text) {
            let p = PathBuf::from(&cwd);
            ctx.root = repo_root(&p).unwrap_or(p).to_string_lossy().into_owned();
        }
    }
    Some(compute(&text, &ctx))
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

fn receipt_of(file: &Path, agent: &str, data_dir: Option<&Path>) -> Result<Receipt, String> {
    let mut ctx = machine_ctx();
    if let Some(d) = data_dir {
        let cfg = crate::guard::load_config(d);
        ctx.extra_tests = cfg.test_patterns;
        ctx.ignore_edits = cfg.ignore_edits;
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
        receipt_of(&file, &subagent_id, data.as_deref())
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
    receipt_of(&file, agent, data_dir).map(|r| render(&r))
}

#[cfg(test)]
#[path = "receipt_tests.rs"]
mod tests;
