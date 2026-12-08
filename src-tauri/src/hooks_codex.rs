//! Codex CLI as a hooked agent: `orchestra.exe --agent-hook codex <event> <data dir>`.
//!
//! Orchestra starts Codex panes with four hooks registered on the command line (`-c hooks.<Event>=…`, built in
//! src/lib/codexhooks.ts from [`hook_command`]). Codex runs this exe for each of them with its hook payload on
//! stdin. The adapter turns that payload into the Claude-Code-shaped input of the two decision cores
//! (`si_mode::hook_decide`, `guard_hook::hook_decide`) and their answer into what Codex accepts.
//!
//! The Super Intelligence core reads the turn from a Claude Code transcript. Codex's own transcript "isn't a stable
//! interface for hooks" (its docs), so the adapter keeps a SHADOW transcript per session, written from the hook
//! payloads themselves: one Claude-shaped line per prompt, tool call and tool result, with the least each line needs
//! (tool names, file paths, line counts, the scrubbed shell command and the first line of a Second Opinion answer,
//! which is the tag the mode reads; never prompts, file contents or command output). The pane id comes from the hook
//! process's environment (`ORCHESTRA_PANE`, set by Orchestra when it starts the pane), never from the payload.
//!
//! What the mode decides is logged by its own core (`<data>/si/hook.log`, one line per decision, by pane id); the
//! adapter adds a line only when a guard rule decided (`"agent":"codex","by":"guard"`).
//!
//! EXPERIMENTAL (not verified live): written from the documentation and the source of Codex CLI rust-v0.174.0
//! (https://learn.chatgpt.com/docs/hooks.md, https://github.com/openai/codex/tree/rust-v0.174.0/codex-rs/hooks).
//! Codex was not installed where this was built; `scripts/e2e-si-codex.mjs` is the live check.
//!
//! Fail OPEN: anything unexpected prints nothing and exits 0, which Codex reads as "no decision".

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::si_mode::{self, Level};

/// What the output of a run shows, compiled from the receipts' own file (receipt.rs keeps it private): the shell's
/// result in Codex has no exit code, so "failed" is read from its output the same way.
/// Loaded twice on purpose: receipt.rs is not this module's to change.
#[path = "receipt_evidence.rs"]
#[allow(dead_code, clippy::duplicate_mod)]
mod evidence;

/// The `<kind>` of `--agent-hook <kind> <event> <dir>`.
pub const KIND: &str = "codex";
/// The hook events Orchestra registers in Codex, ONE command each. Changing this list, the command, the matcher or the
/// timeout changes the hook declarations, and Codex asks every user to review them again (trust goes by their hash).
/// `PreModelRequest` only tells the adapter where one model response ends and the next begins (it prints nothing).
pub const EVENTS: [&str; 5] = ["PreToolUse", "PostToolUse", "UserPromptSubmit", "Stop", "PreModelRequest"];
/// Handler `timeout` in seconds. A hook that takes longer is dropped by Codex and the turn goes on (fail open).
pub const TIMEOUT_SECS: u32 = 20;
/// The Codex CLI release whose documentation and source this adapter was written against.
pub const CHECKED_VERSION: [u32; 3] = [0, 174, 0];

const STDIN_MAX: u64 = 8 * 1024 * 1024;
/// A shadow transcript past this size is rewritten at the next turn (see `Shadow::rotate`).
const SHADOW_MAX: u64 = 2 * 1024 * 1024;
/// Past this a transcript is not read back to be rewritten (it starts again): only a hook that failed to rotate it
/// for a long time gets there.
const SHADOW_READ_MAX: u64 = 64 * 1024 * 1024;
/// Answered consults of the session a rewritten transcript keeps (the core counts them).
const SHADOW_KEEP_CONSULTS: usize = 256;
/// What the indicator reads back (the core reads its own tail, 4 MB).
const SHADOW_TAIL: u64 = 4 * 1024 * 1024;
const SHADOW_DAYS: u64 = 14;
const LOG_MAX: u64 = 256 * 1024;
const LOG_NAME: &str = "hook.log";
const STAMP_NAME: &str = "last-run.json";
const DOCTOR_EVENT: &str = "doctor";

// ───────────────────────────── capabilities ─────────────────────────────

/// What Orchestra can do in a Codex pane: the Codex line of the agent descriptor (src/lib/agentkinds.json), the one
/// source for the interface and the backend. `verified` stays "docs-only" until scripts/e2e-si-codex.mjs passes
/// against an installed Codex CLI.
pub fn caps() -> crate::agent_kinds::Caps {
    crate::agent_kinds::caps(KIND)
}

// ───────────────────────────── the hook command ─────────────────────────────

/// A full Windows path (a relative one would be looked up in the session's folder, which the agent writes).
fn absolute(p: &str) -> bool {
    let b = p.as_bytes();
    let drive = b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' && !p[2..].contains(':');
    let unc = p.starts_with("\\\\") && !p.contains(':');
    (drive || unc) && !p.ends_with('\\')
}

/// Only these travel unquoted through cmd.exe and PowerShell alike.
fn is_plain(p: &str) -> bool {
    absolute(p) && p.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'\\' | b':' | b'.' | b'_' | b'-' | b'~'))
}

/// Can go between double quotes through both shells: the plain characters, any other letter or digit, and the space.
/// The list is short on purpose. PowerShell hands a quoted word to cmd.exe WITHOUT its quotes when the word has no
/// space, so cmd.exe must read every character bare as well (`&`, `(`, `,`, `;`, `=` would split the command there);
/// `%` and `^` change between cmd's quotes; `$`, the backtick and the typographic quotes change between PowerShell's.
fn quotable(p: &str) -> bool {
    absolute(p) && p.chars().all(|c| c.is_alphanumeric() || matches!(c, '\\' | ':' | '.' | '_' | '-' | '~' | ' '))
}

/// Backslashes, no verbatim prefix (`\\?\C:\…` is `C:\…`, `\\?\UNC\srv\share` is `\\srv\share`), no trailing separator.
fn clean_path(p: &str) -> String {
    let p = p.replace('/', "\\");
    let p = match p.strip_prefix("\\\\?\\UNC\\") {
        Some(share) => format!("\\\\{share}"),
        None => p.strip_prefix("\\\\?\\").unwrap_or(&p).to_string(),
    };
    let keep = if p.len() == 3 && p.as_bytes()[1] == b':' { p.as_str() } else { p.trim_end_matches('\\') };
    keep.to_string()
}

/// The 8.3 name of an existing path (`C:\PROGRA~1\…`): no spaces, so it needs no quotes. `None` when the volume has
/// no short names.
#[cfg(windows)]
fn short_path(p: &str) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetShortPathNameW(long: *const u16, short: *mut u16, len: u32) -> u32;
    }
    let wide: Vec<u16> = std::ffi::OsStr::new(p).encode_wide().chain(Some(0)).collect();
    let mut buf = vec![0u16; 1024];
    // SAFETY: `wide` is NUL-terminated and `buf` is as long as the length passed.
    let n = unsafe { GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..n]))
}

#[cfg(not(windows))]
fn short_path(_p: &str) -> Option<String> {
    None
}

/// The command Codex runs for `event`. Codex hands it to the session's shell: PowerShell (`-Command`) by default on
/// Windows, `cmd.exe /C` when it knows no shell (codex-rs/hooks/src/engine/command_runner.rs `build_command`,
/// core/src/session/mod.rs `build_hooks_config`). So the text must mean the same in both:
/// - plain paths go bare: `C:\…\orchestra.exe --agent-hook codex Stop C:\…\data`;
/// - paths with spaces use their 8.3 names when the volume has them, else `cmd /c call "<exe>" … "<data>"` (a line
///   that starts with a quoted path is an expression in PowerShell, and `& "<exe>"` is an error in cmd.exe).
///
/// `None` = this install's paths cannot be written for both shells (the UI says so; the hooks are not registered).
/// The pane is NOT part of the command (it comes from `ORCHESTRA_PANE`): the text is the same for every pane and
/// every launch, so the user reviews it once.
pub fn hook_command(exe: &str, data: &str, event: &str) -> Option<String> {
    if !EVENTS.contains(&event) {
        return None;
    }
    let pick = |p: &str| {
        let p = clean_path(p);
        if is_plain(&p) {
            return p;
        }
        short_path(&p).map(|s| clean_path(&s)).filter(|s| is_plain(s)).unwrap_or(p)
    };
    command_for(&pick(exe), &pick(data), event)
}

/// [`hook_command`] for paths already chosen (cleaned, short names tried).
fn command_for(exe: &str, data: &str, event: &str) -> Option<String> {
    if is_plain(exe) && is_plain(data) {
        return Some(format!("{exe} --agent-hook {KIND} {event} {data}"));
    }
    if quotable(exe) && quotable(data) {
        return Some(format!("cmd /c call \"{exe}\" --agent-hook {KIND} {event} \"{data}\""));
    }
    None
}

// ───────────────────────────── the hook process ─────────────────────────────

/// The part of the hook process environment that matters (tests build it by hand).
#[derive(Debug, Clone, Default)]
pub struct HookEnv {
    pub pane: Option<String>,
}

impl HookEnv {
    pub fn from_process() -> HookEnv {
        HookEnv { pane: std::env::var(si_mode::PANE_ENV).ok() }
    }

    /// The pane this hook speaks for. `None` = Codex did not pass Orchestra's variable on (a shared daemon would
    /// not): the guard rules still apply, the mode cannot.
    pub fn pane(&self) -> Option<&str> {
        self.pane.as_deref().filter(|p| si_mode::valid_pane_id(p))
    }
}

/// The two decision cores: a Claude-Code-shaped hook input and a folder in, the Claude-Code-shaped answer out.
pub struct Cores<'a> {
    /// `si_mode::hook_decide` (folder = `<data>/si`).
    pub si: &'a dyn Fn(&Value, &Path) -> Option<Value>,
    /// `guard_hook::hook_decide` (folder = `<data>`).
    pub guard: &'a dyn Fn(&Value, &Path) -> Option<Value>,
}

/// Entry point from `agent_hook::run`. Always exit code 0.
pub fn run(event: &str, data: &Path) -> i32 {
    std::panic::set_hook(Box::new(|_| {}));
    let _ = std::panic::catch_unwind(|| {
        let mut o = std::io::stdout();
        if event == DOCTOR_EVENT {
            let d = doctor(&gather_facts(data));
            let _ = o.write_all(ascii_json(&serde_json::to_value(&d).unwrap_or(Value::Null)).as_bytes());
            let _ = o.flush();
            return;
        }
        let mut input = String::new();
        if std::io::stdin().take(STDIN_MAX).read_to_string(&mut input).is_err() {
            return;
        }
        let cores = Cores { si: &si_mode::hook_decide, guard: &crate::guard_hook::hook_decide };
        if let Some(out) = handle(event, &input, data, &HookEnv::from_process(), &cores) {
            let _ = o.write_all(out.as_bytes());
            let _ = o.flush();
        }
    });
    0
}

/// Session ids are UUIDs made by Codex; they name files here, so only letters, digits, `-` and `_` pass.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Where the adapter keeps its own files (shadow transcripts, which session a pane is in, the last-run stamp).
pub fn state_dir(data: &Path) -> PathBuf {
    data.join("agent-hooks").join(KIND)
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// JSON for a stdout that crosses PowerShell or cmd.exe: ASCII only, whatever the console code page is.
fn ascii_json(v: &Value) -> String {
    let s = v.to_string();
    if s.is_ascii() {
        return s;
    }
    let mut out = String::with_capacity(s.len() + 32);
    for c in s.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut b = [0u16; 2];
            for u in c.encode_utf16(&mut b) {
                out.push_str(&format!("\\u{u:04x}"));
            }
        }
    }
    out
}

/// What one hook call answers.
struct Answer {
    out: Option<String>,
    /// A guard rule decided: "deny" | "warn", for the hook log. What the mode decides is logged by its own core.
    rule: Option<&'static str>,
}

impl Answer {
    fn quiet() -> Answer {
        Answer { out: None, rule: None }
    }
    fn says(out: String) -> Answer {
        Answer { out: Some(out), rule: None }
    }
}

struct Cx<'a> {
    v: &'a Value,
    data: &'a Path,
    si_dir: PathBuf,
    pane: Option<&'a str>,
    session: &'a str,
    turn: &'a str,
    cwd: &'a str,
    /// An event of a subagent (`agent_id`): the guard rules apply, the mode does not look inside.
    agent: &'a str,
    /// The pane is in the mode and this is its own event: the turn is recorded and the mode decides.
    shadow: Option<Shadow<'a>>,
    cores: &'a Cores<'a>,
}

/// One hook call: Codex's payload in, the text for stdout out (`None` = print nothing).
pub fn handle(event: &str, payload: &str, data: &Path, env: &HookEnv, cores: &Cores) -> Option<String> {
    let started = Instant::now();
    if !EVENTS.contains(&event) {
        return None;
    }
    let v: Value = serde_json::from_str(payload.trim_start_matches('\u{feff}')).ok()?;
    if !v.is_object() || v["hook_event_name"].as_str().is_some_and(|e| e != event) {
        return None;
    }
    let pane = env.pane();
    let dir = state_dir(data);
    stamp(&dir, event, pane.is_some());
    let si_dir = data.join("si");
    let level = pane.map(|p| si_mode::read_config(&si_dir).level_of(p)).unwrap_or(Level::Off);
    let session = v["session_id"].as_str().filter(|s| valid_id(s)).unwrap_or("");
    let agent = v["agent_id"].as_str().unwrap_or("");
    let shadow = match pane {
        Some(pane) if level != Level::Off && !session.is_empty() && agent.is_empty() => Some(Shadow { dir, session, pane }),
        _ => None,
    };
    let cx = Cx { v: &v, data, si_dir, pane, session, turn: v["turn_id"].as_str().unwrap_or(""), cwd: v["cwd"].as_str().unwrap_or(""), agent, shadow, cores };
    let a = match event {
        "UserPromptSubmit" => cx.user_prompt(),
        "PreToolUse" => cx.pre_tool(),
        "PostToolUse" => cx.post_tool(),
        "Stop" => cx.stop(),
        "PreModelRequest" => cx.model_request(),
        _ => return None,
    };
    if let Some(decision) = a.rule {
        let tool: String = v["tool_name"].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(80).collect();
        log(&cx.si_dir, &json!({ "t": now_secs(), "pane": pane, "agent": KIND, "level": level.as_str(), "event": event, "decision": decision, "by": "guard", "tool": tool, "ms": started.elapsed().as_millis() as u64 }));
    }
    a.out
}

impl Cx<'_> {
    /// The Claude-shaped input of a core: the common fields plus the event's own.
    fn core_input(&self, event: &str, extra: Value) -> Value {
        let mut m = Map::new();
        m.insert("hook_event_name".into(), json!(event));
        m.insert("session_id".into(), json!(self.session));
        m.insert("transcript_path".into(), self.shadow.as_ref().map(|s| json!(s.file().to_string_lossy())).unwrap_or(Value::Null));
        m.insert("cwd".into(), json!(self.cwd));
        // The core takes the pane from here when given, else from ORCHESTRA_PANE (the same value).
        m.insert("orchestra_pane".into(), json!(self.pane));
        if !self.agent.is_empty() {
            m.insert("agent_id".into(), json!(self.agent));
        }
        if let Value::Object(e) = extra {
            m.extend(e);
        }
        Value::Object(m)
    }

    fn user_prompt(&self) -> Answer {
        if let Some(sh) = &self.shadow {
            let made;
            let turn = if self.turn.is_empty() {
                made = format!("t{}", SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0));
                made.as_str()
            } else {
                self.turn
            };
            sh.begin_turn(turn);
        }
        // Asked whether the pane is in the mode or not: the core decides what a prompt means to it. What it says goes
        // to the model only where the mode can work (a pane in the mode, a session to record).
        let out = (self.cores.si)(&self.core_input("UserPromptSubmit", json!({ "prompt": self.v["prompt"].as_str().unwrap_or("") })), &self.si_dir);
        match out.as_ref().and_then(|o| o["hookSpecificOutput"]["additionalContext"].as_str()).filter(|t| !t.trim().is_empty() && self.shadow.is_some()) {
            Some(text) => Answer::says(context("UserPromptSubmit", text)),
            None => Answer::quiet(),
        }
    }

    /// A model request of the turn starts: the tool calls that follow, until the next one, are ONE response of the
    /// model (Codex starts them while that response still streams, so their order says nothing about it). Prints
    /// nothing: Codex only logs what this event's hooks say.
    fn model_request(&self) -> Answer {
        let Some(sh) = &self.shadow else { return Answer::quiet() };
        // Compactions are model requests too, without tool calls of the turn.
        if self.v["kind"].as_str().is_some_and(|k| k != "sampling") || self.turn.is_empty() {
            return Answer::quiet();
        }
        if let Some(request) = self.v["request_id"].as_str().filter(|r| valid_message_id(r)) {
            sh.ensure_turn(self.turn);
            sh.set_message(self.turn, request);
        }
        Answer::quiet()
    }

    fn pre_tool(&self) -> Answer {
        let name = self.v["tool_name"].as_str().unwrap_or("");
        if name.is_empty() {
            return Answer::quiet();
        }
        let id = self.v["tool_use_id"].as_str().unwrap_or("");
        let mapped = map_tool(name, &self.v["tool_input"], self.cwd);
        if let Some(sh) = &self.shadow {
            sh.ensure_turn(self.turn);
            sh.append(&tool_use_line(&mapped, id, sh.message(self.turn).as_deref()));
        }
        // 1. The user's guard rules (they also hold inside subagents). One Codex call can be several Claude-shaped
        //    ones (a patch over three files): the first refusal wins, the notes add up.
        let mut notes: Vec<String> = Vec::new();
        for m in &mapped {
            let input = self.core_input("PreToolUse", json!({ "tool_name": m.tool, "tool_input": m.input, "tool_use_id": id }));
            let Some(out) = (self.cores.guard)(&input, self.data) else { continue };
            let h = &out["hookSpecificOutput"];
            if h["permissionDecision"].as_str() == Some("deny") {
                let reason = h["permissionDecisionReason"].as_str().filter(|r| !r.trim().is_empty()).unwrap_or("Blocked by an Orchestra guard rule set by the user.");
                self.record_denied(&mapped, id, reason);
                return Answer { out: Some(deny(reason)), rule: Some("deny") };
            }
            add_note(&mut notes, h);
        }
        let rule = (!notes.is_empty()).then_some("warn");
        // 2. The mode's core gets every write, shell command and work launch, in or out of the mode and inside
        //    subagents too: it refuses a launch before the plan is consulted, and it is where a barrier around
        //    Orchestra's own folders is decided. It answers nothing when it has nothing to say. A refusal wins.
        for m in mapped.iter().filter(|m| for_the_mode(m)) {
            let input = self.core_input("PreToolUse", json!({ "tool_name": m.tool, "tool_input": m.input, "tool_use_id": id }));
            let Some(out) = (self.cores.si)(&input, &self.si_dir) else { continue };
            let h = &out["hookSpecificOutput"];
            if let Some(reason) = Some(h).filter(|h| h["permissionDecision"].as_str() == Some("deny")).and_then(|h| h["permissionDecisionReason"].as_str()).filter(|r| !r.trim().is_empty()) {
                self.record_denied(&mapped, id, reason);
                return Answer::says(deny(reason));
            }
            add_note(&mut notes, h);
        }
        if !notes.is_empty() {
            return Answer { out: Some(context("PreToolUse", &notes.join("\n"))), rule };
        }
        Answer::quiet()
    }

    /// A refused call never reaches PostToolUse: its error result is written here, as Claude Code's transcript has it.
    fn record_denied(&self, mapped: &[Mapped], id: &str, reason: &str) {
        if let Some(sh) = &self.shadow {
            sh.append(&tool_result_line(&ids_of(mapped, id), true, reason));
        }
    }

    fn post_tool(&self) -> Answer {
        let name = self.v["tool_name"].as_str().unwrap_or("");
        if name.is_empty() {
            return Answer::quiet();
        }
        let id = self.v["tool_use_id"].as_str().unwrap_or("");
        let mapped = map_tool(name, &self.v["tool_input"], self.cwd);
        let resp = &self.v["tool_response"];
        let consults: Vec<&Mapped> = mapped.iter().filter(|m| si_mode::consult_of(&m.tool, &m.input).is_some()).collect();
        if let Some(sh) = &self.shadow {
            let failed = result_failed(mapped.iter().any(|m| m.tool == "Bash"), resp);
            // Only an advisor's answer is read by the mode, and only its first line.
            let text = if consults.is_empty() { String::new() } else { consult_head(&response_text(resp)) };
            sh.ensure_turn(self.turn);
            sh.append(&tool_result_line(&ids_of(&mapped, id), failed, &text));
        }
        // Second Opinion's answers go to the mode's core as they came (in memory only), in or out of the mode: what
        // it adds there reaches the model.
        let mut notes: Vec<String> = Vec::new();
        for m in consults {
            let input = self.core_input("PostToolUse", json!({ "tool_name": m.tool, "tool_input": m.input, "tool_response": resp, "tool_use_id": id }));
            if let Some(out) = (self.cores.si)(&input, &self.si_dir) {
                add_note(&mut notes, &out["hookSpecificOutput"]);
            }
        }
        if notes.is_empty() {
            return Answer::quiet();
        }
        Answer::says(context("PostToolUse", &notes.join("\n")))
    }

    fn stop(&self) -> Answer {
        let Some(sh) = &self.shadow else { return Answer::quiet() };
        sh.ensure_turn(self.turn);
        let out = (self.cores.si)(&self.core_input("Stop", json!({ "stop_hook_active": self.v["stop_hook_active"].as_bool() == Some(true) })), &self.si_dir);
        let reason = out.as_ref().filter(|o| o["decision"].as_str() == Some("block")).and_then(|o| o["reason"].as_str()).filter(|r| !r.trim().is_empty());
        match reason {
            Some(reason) => {
                // Codex continues the same turn with the reason as a prompt; the core must see it asked already.
                sh.append(&json!({ "type": "user", "isMeta": true, "message": { "role": "user", "content": format!("Stop hook feedback:\n{reason}") } }));
                Answer::says(ascii_json(&json!({ "decision": "block", "reason": reason })))
            }
            None => Answer::quiet(),
        }
    }
}

// ───────────────────────────── what Codex accepts back ─────────────────────────────
// Built key by key: Codex's output schemas have `additionalProperties: false`, and it reports an unknown key (and
// `permissionDecision: "allow" | "ask"`, `continue`, `stopReason`, `suppressOutput`) as a failed hook.

fn deny(reason: &str) -> String {
    ascii_json(&json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": reason } }))
}

fn context(event: &str, text: &str) -> String {
    ascii_json(&json!({ "hookSpecificOutput": { "hookEventName": event, "additionalContext": text } }))
}

/// A core's `additionalContext`, once.
fn add_note(notes: &mut Vec<String>, h: &Value) {
    if let Some(n) = h["additionalContext"].as_str().filter(|n| !n.trim().is_empty()) {
        if !notes.iter().any(|x| x == n) {
            notes.push(n.to_string());
        }
    }
}

/// The Claude-shaped calls the mode's core is asked about on PreToolUse: writes, shell commands, work launches.
/// Tools that only read are not (the core has nothing to refuse there).
fn for_the_mode(m: &Mapped) -> bool {
    matches!(m.tool.as_str(), "Bash" | "PowerShell" | "Write" | "Edit" | "MultiEdit" | "NotebookEdit") || si_mode::is_work_launch(&m.tool, &m.input)
}

/// A request id Codex made, as it may go into a file and a transcript line.
fn valid_message_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\')
}

// ───────────────────────────── the shadow transcript ─────────────────────────────

struct Shadow<'a> {
    dir: PathBuf,
    session: &'a str,
    pane: &'a str,
}

impl Shadow<'_> {
    fn file(&self) -> PathBuf {
        self.dir.join(format!("{}.jsonl", self.session))
    }
    fn turn_file(&self) -> PathBuf {
        self.dir.join(format!("{}.turn", self.session))
    }

    /// One line, one write: several hooks of one turn can run at once. Every line says when it was written, as the
    /// lines of Claude Code's transcript do.
    fn append(&self, line: &Value) {
        let _ = std::fs::create_dir_all(&self.dir);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.file()) {
            let mut line = line.clone();
            line["timestamp"] = json!(crate::mcp::rfc3339_utc(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)));
            let mut s = line.to_string();
            s.push('\n');
            let _ = f.write_all(s.as_bytes());
        }
    }

    /// A prompt: the turn starts here.
    fn begin_turn(&self, turn: &str) {
        let f = self.file();
        match std::fs::metadata(&f) {
            Ok(m) if m.len() > SHADOW_MAX => self.rotate(m.len()),
            Ok(_) => {}
            Err(_) => prune(&self.dir),
        }
        self.append(&json!({ "type": "user", "promptId": turn, "message": { "role": "user", "content": "" } }));
        let _ = std::fs::write(self.turn_file(), turn);
        let _ = std::fs::write(self.dir.join(format!("pane-{}.json", self.pane)), json!({ "session": self.session, "t": now_secs() }).to_string());
    }

    /// A transcript past its cap, at the start of a turn: rewritten with what the session still needs, never deleted.
    /// Kept: the consults that answered in the part that goes (their call and result lines, the last
    /// [`SHADOW_KEEP_CONSULTS`]: the core counts the session's consults and when the last one answered from them) and
    /// everything from the last prompt on (the turn that just ended). The rest goes. Written beside it, then renamed.
    fn rotate(&self, len: u64) {
        let f = self.file();
        let text = if len <= SHADOW_READ_MAX { std::fs::read_to_string(&f).unwrap_or_default() } else { String::new() };
        let lines: Vec<&str> = text.lines().collect();
        let parsed: Vec<Option<Value>> = lines.iter().map(|l| serde_json::from_str(l).ok()).collect();
        let last_prompt = parsed.iter().rposition(|v| v.as_ref().is_some_and(|v| v["type"] == "user" && v["promptId"].is_string())).unwrap_or(lines.len());
        // Consult calls of the part that goes, by tool_use id -> line; then the results that answered them.
        let mut calls: HashMap<String, usize> = HashMap::new();
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        for (i, v) in parsed[..last_prompt].iter().enumerate() {
            let Some(v) = v else { continue };
            for it in v["message"]["content"].as_array().into_iter().flatten() {
                match it["type"].as_str() {
                    Some("tool_use") if si_mode::consult_of(it["name"].as_str().unwrap_or(""), &it["input"]).is_some() => {
                        calls.insert(it["id"].as_str().unwrap_or("").to_string(), i);
                    }
                    Some("tool_result") => {
                        if let Some(call) = calls.remove(it["tool_use_id"].as_str().unwrap_or("")) {
                            pairs.push((call, i));
                        }
                    }
                    _ => {}
                }
            }
        }
        let skip = pairs.len().saturating_sub(SHADOW_KEEP_CONSULTS);
        let mut keep: Vec<usize> = pairs[skip..].iter().flat_map(|(a, b)| [*a, *b]).collect();
        keep.sort_unstable();
        keep.dedup();
        let mut out = String::new();
        for i in keep.into_iter().chain(last_prompt..lines.len()) {
            out.push_str(lines[i]);
            out.push('\n');
        }
        let tmp = self.dir.join(format!("{}.jsonl.tmp", self.session));
        if std::fs::write(&tmp, out).is_err() || std::fs::rename(&tmp, &f).is_err() {
            let _ = std::fs::remove_file(&tmp);
            let _ = std::fs::remove_file(&f);
        }
    }

    /// The model request the next tool calls of `turn` belong to (see [`Cx::model_request`]).
    fn set_message(&self, turn: &str, request: &str) {
        let _ = std::fs::write(self.message_file(), json!({ "turn": turn, "request": request }).to_string());
    }

    /// The model request of `turn` the calls belong to; `None` when none was seen in this turn (each call is then its
    /// own message, as before this was known).
    fn message(&self, turn: &str) -> Option<String> {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(self.message_file()).ok()?).ok()?;
        if turn.is_empty() || v["turn"].as_str() != Some(turn) {
            return None;
        }
        v["request"].as_str().filter(|r| valid_message_id(r)).map(str::to_string)
    }

    fn message_file(&self) -> PathBuf {
        self.dir.join(format!("{}.msg", self.session))
    }

    /// Any other event: a turn whose prompt was never seen (the hooks were trusted after it, a turn something else
    /// started) starts now.
    fn ensure_turn(&self, turn: &str) {
        if turn.is_empty() {
            return;
        }
        if std::fs::read_to_string(self.turn_file()).map(|t| t.trim() != turn).unwrap_or(true) {
            self.begin_turn(turn);
        }
    }
}

/// Old sessions go: their files are only of use while the session runs.
fn prune(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let limit = Duration::from_secs(SHADOW_DAYS * 86_400);
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !(name.ends_with(".jsonl") || name.ends_with(".turn") || name.ends_with(".msg") || name.starts_with("pane-")) {
            continue;
        }
        let old = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age > limit);
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The ids the shadow gives to the Claude-shaped calls of one Codex call: `id`, `id#1`, `id#2`…
fn ids_of(mapped: &[Mapped], id: &str) -> Vec<String> {
    (0..mapped.len().max(1)).map(|i| if i == 0 || id.is_empty() { id.to_string() } else { format!("{id}#{i}") }).collect()
}

/// `message` = the model request the call belongs to: Claude Code's lines of one message share `message.id`, and the
/// core takes the calls of one message as made together.
fn tool_use_line(mapped: &[Mapped], id: &str, message: Option<&str>) -> Value {
    let ids = ids_of(mapped, id);
    let content: Vec<Value> = mapped.iter().zip(&ids).map(|(m, id)| json!({ "type": "tool_use", "id": id, "name": m.shadow_tool, "input": m.shadow_input })).collect();
    let mut line = json!({ "type": "assistant", "message": { "role": "assistant", "content": content } });
    if let Some(m) = message {
        line["message"]["id"] = json!(m);
    }
    line
}

fn tool_result_line(ids: &[String], failed: bool, text: &str) -> Value {
    let content: Vec<Value> = ids.iter().map(|id| json!({ "type": "tool_result", "tool_use_id": id, "is_error": failed, "content": text })).collect();
    json!({ "type": "user", "message": { "role": "user", "content": content } })
}

/// The hook log of the mode (`<data>/si/hook.log`), one JSON line per decision; lines of this adapter say `agent`.
fn log(si_dir: &Path, line: &Value) {
    let f = si_dir.join(LOG_NAME);
    if std::fs::metadata(&f).map(|m| m.len() > LOG_MAX).unwrap_or(false) {
        let _ = std::fs::remove_file(&f);
    }
    let _ = std::fs::create_dir_all(si_dir);
    if let Ok(mut h) = std::fs::OpenOptions::new().create(true).append(true).open(&f) {
        let _ = h.write_all(format!("{line}\n").as_bytes());
    }
}

/// Proof that Codex runs Orchestra's hooks (they were loaded and the user trusted them): the doctor reads it.
fn stamp(dir: &Path, event: &str, pane: bool) {
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join(STAMP_NAME), json!({ "t": now_secs(), "event": event, "pane": pane }).to_string());
}

// ───────────────────────────── Codex tools as Claude Code tools ─────────────────────────────

/// One Claude-shaped view of a Codex tool call.
#[derive(Debug, Clone, PartialEq)]
pub struct Mapped {
    /// The tool name guard rules and the mode are written for.
    pub tool: String,
    /// Its Claude-shaped input, for the decision cores (kept in memory only).
    pub input: Value,
    /// What the shadow transcript keeps: the name the mode's turn reader sees and the least input it needs.
    pub shadow_tool: String,
    pub shadow_input: Value,
}

impl Mapped {
    fn plain(tool: &str, input: Value, shadow_tool: &str) -> Mapped {
        Mapped { tool: tool.to_string(), input, shadow_tool: shadow_tool.to_string(), shadow_input: json!({}) }
    }
}

/// Function tools of Codex that only read or wait, as the reading tool the mode already ignores.
const QUIET_TOOLS: &[(&str, &str)] = &[
    ("update_plan", "TodoWrite"),
    ("view_image", "Read"),
    ("tool_search", "ToolSearch"),
    ("list_mcp_resources", "Read"),
    ("list_mcp_resource_templates", "Read"),
    ("read_mcp_resource", "Read"),
    ("wait", "TaskOutput"),
    ("wait_agent", "TaskOutput"),
    ("list_agents", "TaskOutput"),
    ("wait_for_environment", "TaskOutput"),
    ("sleep", "TaskOutput"),
    ("current_time", "TaskOutput"),
    ("get_context_remaining", "TaskOutput"),
    ("request_user_input", "TaskOutput"),
];

/// A Codex tool call as the Claude Code call(s) it amounts to.
/// - `Bash` (every shell path of Codex): `Bash {command}`; for the mode, a command that only reads is a reading tool
///   (Codex reads files with the shell: counting each `cat` as work would make every turn "long work").
/// - `apply_patch`: one `Write`/`Edit` per file of the patch, with absolute paths.
/// - MCP tools keep their name (`mcp__second-opinion__ask` is a consult for the mode as it is).
/// - `spawn_agent`: `Agent`. Every role launches work: Codex's built-in `explorer` role has no read-only sandbox
///   (core/assets/agent/builtins/explorer.toml is empty at rust-v0.174.0).
/// - Anything else keeps its name: a rule can still match it, and the mode counts it as work.
pub fn map_tool(name: &str, input: &Value, cwd: &str) -> Vec<Mapped> {
    if name.starts_with("mcp__") {
        let shadow_input = if si_mode::consult_of(name, input).is_some() || input["dry_run"].as_bool() == Some(true) { consult_keys(input) } else { json!({}) };
        return vec![Mapped { tool: name.to_string(), input: input.clone(), shadow_tool: name.to_string(), shadow_input }];
    }
    // Namespaced function tools arrive flattened: the last part is the tool.
    let leaf = name.rsplit("__").next().unwrap_or(name);
    match leaf {
        "Bash" | "shell" | "local_shell" | "exec_command" | "shell_command" => {
            let cmd = match &input["command"] {
                Value::String(s) => s.clone(),
                Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "),
                _ => input["cmd"].as_str().unwrap_or("").to_string(),
            };
            // A read only when the write detector the guard rules and the receipts use sees no target either.
            let shadow_tool = if read_only_shell(&cmd) && crate::receipt::command_write_targets(&cmd).is_empty() { "Read" } else { "Bash" };
            let kept = shadow_command(&cmd);
            vec![Mapped { tool: "Bash".into(), input: json!({ "command": cmd }), shadow_tool: shadow_tool.into(), shadow_input: json!({ "command": kept }) }]
        }
        "apply_patch" => {
            let text = match &input["command"] {
                Value::String(s) => s.as_str(),
                Value::Array(a) => a.last().and_then(Value::as_str).unwrap_or(""),
                _ => input["patch"].as_str().or_else(|| input["input"].as_str()).unwrap_or(""),
            };
            let ops = parse_patch(text);
            if ops.is_empty() {
                // Not a patch this reader knows: the call stays whole (a rule on the tool still sees it, and it is work).
                return vec![Mapped::plain("apply_patch", input.clone(), "apply_patch")];
            }
            ops.iter().flat_map(|op| patch_calls(op, cwd)).collect()
        }
        "spawn_agent" => {
            let kind = input["agent_type"].as_str().filter(|s| !s.trim().is_empty()).unwrap_or("default");
            let prompt = input["message"].as_str().or_else(|| input["prompt"].as_str()).unwrap_or("");
            vec![Mapped { tool: "Agent".into(), input: json!({ "subagent_type": kind, "prompt": prompt }), shadow_tool: "Agent".into(), shadow_input: json!({ "subagent_type": kind }) }]
        }
        _ => match QUIET_TOOLS.iter().find(|(n, _)| *n == leaf) {
            Some((_, quiet)) => vec![Mapped::plain(name, input.clone(), quiet)],
            None => vec![Mapped::plain(name, input.clone(), name)],
        },
    }
}

/// What the shadow transcript keeps of a shell command: one scrubbed line, cut at 600 characters. The mode looks in
/// it for the files the command writes (the same detector the receipts use). A file that the cut or the joining of
/// the lines hides is put back as a plain redirection, so a long script that ends in `| Set-Content src\x.rs` is
/// still a change to the code.
fn shadow_command(cmd: &str) -> String {
    let ctx = crate::receipt::machine_ctx();
    let targets = crate::receipt::command_write_targets;
    let kept = crate::receipt::scrub(cmd, &ctx, 600);
    let seen = targets(&kept);
    let hidden: Vec<String> = targets(cmd)
        .into_iter()
        .map(|t| crate::receipt::scrub(&t, &ctx, 200).replace(['"', '\''], ""))
        .filter(|t| !t.trim().is_empty() && !seen.iter().any(|s| s.eq_ignore_ascii_case(t)))
        .take(8)
        .collect();
    if hidden.is_empty() {
        return kept;
    }
    let tail: String = hidden.iter().map(|t| format!(" > \"{t}\"")).collect();
    // The cut can leave a quote open, and what follows an open quote is text: it is closed first. Which one was open
    // is asked of the detector itself.
    for close in ["", "'", "\"", " '", " \""] {
        let whole = format!("{kept}{close}{tail}");
        let read = targets(&whole);
        if hidden.iter().all(|t| read.iter().any(|r| r.eq_ignore_ascii_case(t))) {
            return whole;
        }
    }
    tail.trim_start().to_string()
}

/// What the mode reads of a Second Opinion call (never the question): the flags as they are, and for `follow_up`,
/// `model` and `models` only THAT the agent gave them.
fn consult_keys(input: &Value) -> Value {
    let mut m = Map::new();
    if let Some(v) = input.get("dry_run").filter(|v| v.is_boolean()) {
        m.insert("dry_run".into(), v.clone());
    }
    if let Some(v) = input.get("cross").filter(|v| v.is_boolean()) {
        m.insert("cross".into(), v.clone());
    }
    if let Some(v) = input.get("rounds").filter(|v| v.is_u64()) {
        m.insert("rounds".into(), v.clone());
    }
    if let Some(c) = input["context"].as_str().filter(|c| matches!(*c, "blind" | "fresh" | "continue")) {
        m.insert("context".into(), json!(c));
    }
    let given = |s: &Value| s.as_str().is_some_and(|s| !s.trim().is_empty());
    let named = |v: &Value| given(v) || v.as_array().is_some_and(|a| a.iter().any(given));
    if given(&input["follow_up"]) {
        m.insert("follow_up".into(), json!("1"));
    }
    if named(&input["model"]) {
        m.insert("model".into(), json!("1"));
    }
    if named(&input["models"]) {
        m.insert("models".into(), json!(["1"]));
    }
    Value::Object(m)
}

/// A string with `n` lines and nothing in them (the mode counts lines; the shadow keeps no file content).
fn blank_lines(n: u32) -> String {
    "\n".repeat(n.min(100_000) as usize)
}

fn patch_calls(op: &PatchOp, cwd: &str) -> Vec<Mapped> {
    let edit = |path: &str, old: &str, new: &str, removed: u32, added: u32| Mapped {
        tool: "Edit".into(),
        input: json!({ "file_path": abs_path(path, cwd), "old_string": old, "new_string": new }),
        shadow_tool: "Edit".into(),
        shadow_input: json!({ "file_path": abs_path(path, cwd), "old_string": blank_lines(removed), "new_string": blank_lines(added) }),
    };
    match op {
        PatchOp::Add { path, content } => vec![Mapped {
            tool: "Write".into(),
            input: json!({ "file_path": abs_path(path, cwd), "content": content }),
            shadow_tool: "Write".into(),
            shadow_input: json!({ "file_path": abs_path(path, cwd), "content": blank_lines(content.lines().count() as u32) }),
        }],
        PatchOp::Delete { path } => vec![edit(path, "", "", 0, 0)],
        PatchOp::Update { path, move_to, old, new, removed, added } => match move_to {
            // A move changes two paths: the new one takes the edit, the old one stops existing.
            Some(to) => vec![edit(to, old, new, *removed, *added), edit(path, "", "", 0, 0)],
            None => vec![edit(path, old, new, *removed, *added)],
        },
    }
}

/// A path of a patch as Claude Code gives paths: absolute. Patches are relative to the session's folder.
fn abs_path(p: &str, cwd: &str) -> String {
    let b = p.as_bytes();
    let absolute = p.starts_with('/') || p.starts_with('\\') || p.starts_with('~') || (b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':');
    if absolute || cwd.is_empty() {
        return p.to_string();
    }
    let sep = if cwd.contains('\\') { '\\' } else { '/' };
    let mut parts: Vec<&str> = cwd.split(['/', '\\']).collect();
    while parts.len() > 1 && parts.last().is_some_and(|s| s.is_empty()) {
        parts.pop();
    }
    for seg in p.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            // Never past the root: what is left of the path stays under it.
            ".." => {
                if parts.len() > 1 {
                    parts.pop();
                }
            }
            s => parts.push(s),
        }
    }
    parts.join(&sep.to_string())
}

// ───────────────────────────── apply_patch ─────────────────────────────

/// One file operation of a Codex patch.
#[derive(Debug, Clone, PartialEq)]
pub enum PatchOp {
    Add { path: String, content: String },
    Delete { path: String },
    /// `old`/`new`: the lines the hunks replace and their replacement (context included, as an `Edit` would carry);
    /// `removed`/`added`: the `-` and `+` lines alone.
    Update { path: String, move_to: Option<String>, old: String, new: String, removed: u32, added: u32 },
}

/// The file operations of an `apply_patch` call. Same line rules as Codex's parser
/// (codex-rs/apply-patch/src/streaming_parser.rs at rust-v0.174.0): hunk headers are trimmed, except inside an update,
/// where only the end is (a context line may itself look like a header after its leading space). What is not a patch
/// gives no operations.
pub fn parse_patch(text: &str) -> Vec<PatchOp> {
    #[derive(PartialEq, Clone, Copy)]
    enum Mode {
        Out,
        Add,
        Update,
    }
    let mut ops: Vec<PatchOp> = Vec::new();
    let mut mode = Mode::Out;
    let mut started = false;
    for line in text.lines() {
        let head = if mode == Mode::Update { line.trim_end() } else { line.trim() };
        if !started {
            started = head == "*** Begin Patch";
            continue;
        }
        if head == "*** End Patch" {
            break;
        }
        if let Some(p) = head.strip_prefix("*** Add File: ") {
            ops.push(PatchOp::Add { path: p.trim().to_string(), content: String::new() });
            mode = Mode::Add;
            continue;
        }
        if let Some(p) = head.strip_prefix("*** Delete File: ") {
            ops.push(PatchOp::Delete { path: p.trim().to_string() });
            mode = Mode::Out;
            continue;
        }
        if let Some(p) = head.strip_prefix("*** Update File: ") {
            ops.push(PatchOp::Update { path: p.trim().to_string(), move_to: None, old: String::new(), new: String::new(), removed: 0, added: 0 });
            mode = Mode::Update;
            continue;
        }
        match (mode, ops.last_mut()) {
            (Mode::Add, Some(PatchOp::Add { content, .. })) => {
                if let Some(l) = line.strip_prefix('+') {
                    content.push_str(l);
                    content.push('\n');
                }
            }
            (Mode::Update, Some(PatchOp::Update { move_to, old, new, removed, added, .. })) => {
                if let Some(p) = head.strip_prefix("*** Move to: ") {
                    if move_to.is_none() && old.is_empty() && new.is_empty() {
                        *move_to = Some(p.trim().to_string());
                    }
                } else if head == "@@" || head.starts_with("@@ ") || head == "*** End of File" {
                } else if let Some(l) = line.strip_prefix('+') {
                    new.push_str(l);
                    new.push('\n');
                    *added += 1;
                } else if let Some(l) = line.strip_prefix('-') {
                    old.push_str(l);
                    old.push('\n');
                    *removed += 1;
                } else {
                    // A context line (its leading space is optional on an empty one).
                    let l = line.strip_prefix(' ').unwrap_or(line);
                    old.push_str(l);
                    old.push('\n');
                    new.push_str(l);
                    new.push('\n');
                }
            }
            _ => {}
        }
    }
    ops
}

// ───────────────────────────── shell commands that only read ─────────────────────────────

/// Programs that only print: no option of theirs writes a file or runs another program.
const READ_COMMANDS: &[&str] = &[
    // POSIX (Git Bash, WSL)
    "cat", "head", "tail", "ls", "ll", "grep", "egrep", "fgrep", "wc", "pwd", "nl", "stat", "file", "which", "whereis", "echo", "printf", "printenv", "true", "cd", "pushd", "popd",
    "dirname", "basename", "realpath", "readlink", "du", "df", "whoami", "uname", "id", "diff", "cmp", "cut", "tr", "column", "tac", "rev", "fold", "jq", "md5sum", "sha1sum",
    "sha256sum", "cksum", "test",
    // cmd.exe
    "type", "dir", "where", "findstr", "more", "ver",
    // PowerShell
    "get-content", "gc", "get-childitem", "gci", "select-string", "sls", "get-location", "gl", "test-path", "get-item", "gi", "get-itemproperty", "gp", "measure-object", "measure",
    "select-object", "select", "sort-object", "where-object", "format-table", "ft", "format-list", "fl", "out-string", "out-host", "out-null", "get-command", "gcm", "resolve-path",
    "rvpa", "split-path", "join-path", "get-date", "write-output", "write-host", "get-filehash", "convertfrom-json", "convertto-json", "get-unique", "group-object", "group",
    "compare-object",
];

/// Output thrown away is not a write.
const DISCARDS: &[&str] = &["2>&1", ">&2", "1>&2", "2>/dev/null", ">/dev/null", "1>/dev/null", "2>$null", ">$null", "1>$null", "*>$null", "2>nul", ">nul", "1>nul"];

/// One word of a shell command.
#[derive(Debug, Default)]
struct Word {
    /// Its text without the quotes.
    text: String,
    /// An unquoted `>` is in it.
    redirect: bool,
    /// The whole word is one quoted string (a script handed to another shell looks like this).
    quoted: bool,
}

#[derive(Default)]
struct Lexer {
    segs: Vec<Vec<Word>>,
    cur: String,
    open: bool,
    redirect: bool,
    quotes: u32,
    bare: bool,
}

impl Lexer {
    fn end_word(&mut self) {
        if self.open {
            let w = Word { text: std::mem::take(&mut self.cur), redirect: self.redirect, quoted: self.quotes == 1 && !self.bare };
            if let Some(seg) = self.segs.last_mut() {
                seg.push(w);
            }
        }
        (self.open, self.redirect, self.quotes, self.bare) = (false, false, 0, false);
    }
    fn end_segment(&mut self) {
        self.end_word();
        self.segs.push(Vec::new());
    }
    fn bare(&mut self, c: char) {
        self.cur.push(c);
        (self.open, self.bare) = (true, true);
    }
}

/// A shell line cut into commands (at unquoted `;`, `|`, `&&`, `||` and line ends) and each command into words.
/// `None` = something this reader will not judge: a substitution, a block, a background job, a here-document, or an
/// escape or quoting that bash and PowerShell do not read alike (`\"`, `''`, `""`, a backslash before a space or an
/// operator, a line continuation). cmd.exe's own quoting is not modelled.
fn shell_words(cmd: &str) -> Option<Vec<Vec<Word>>> {
    let mut lx = Lexer { segs: vec![Vec::new()], ..Default::default() };
    let mut quote: Option<char> = None;
    let mut it = cmd.chars().peekable();
    while let Some(c) = it.next() {
        if let Some(q) = quote {
            if c == q {
                if it.peek() == Some(&q) {
                    return None;
                }
                quote = None;
            } else if (q == '"' && (c == '`' || (c == '$' && it.peek() == Some(&'('))))
                || (c == '\\' && matches!(it.peek(), Some('"') | Some('\n') | Some('\r')))
            {
                // A substitution inside double quotes runs a command; a backslash before a quote or a line end is
                // read differently by bash and PowerShell. Neither may be called a read.
                return None;
            } else {
                lx.cur.push(c);
            }
            continue;
        }
        match c {
            '\'' | '"' => {
                quote = Some(c);
                lx.open = true;
                lx.quotes += 1;
            }
            '`' | '(' | ')' | '{' | '}' | '^' => return None,
            // An escape in bash, a path separator in PowerShell: only where both leave an ordinary character.
            '\\' => {
                if !it.peek().is_some_and(|n| n.is_alphanumeric() || "._-~*?$%:@+,=#[]!".contains(*n)) {
                    return None;
                }
                lx.bare(c);
            }
            '\n' | ';' => lx.end_segment(),
            '|' => {
                if matches!(it.peek(), Some('|') | Some('&')) {
                    it.next();
                }
                lx.end_segment();
            }
            '&' => {
                if it.peek() == Some(&'&') {
                    it.next();
                    lx.end_segment();
                } else if lx.open && lx.redirect && lx.cur.ends_with('>') {
                    lx.cur.push(c); // `2>&1`
                } else {
                    return None; // a background job, PowerShell's call operator, `&>file`
                }
            }
            '<' => {
                if it.peek() == Some(&'<') {
                    return None;
                }
                lx.bare(c);
            }
            '>' => {
                lx.bare(c);
                lx.redirect = true;
            }
            ' ' | '\t' | '\r' => lx.end_word(),
            c if c.is_whitespace() || c.is_control() => return None,
            _ => lx.bare(c),
        }
    }
    if quote.is_some() {
        return None;
    }
    lx.end_word();
    Some(lx.segs)
}

/// Does this shell command only read? Decided by exclusion: anything this does not know for sure is work.
/// It never asks whether a command is safe to run (the guard rules do that, on the whole command); it only keeps the
/// mode from counting a turn of `cat` and `rg` as long work.
pub fn read_only_shell(cmd: &str) -> bool {
    cmd.len() <= 4000 && read_only_script(cmd, 0)
}

fn read_only_script(script: &str, depth: u8) -> bool {
    let Some(segs) = shell_words(script) else { return false };
    let mut any = false;
    for seg in segs.iter().filter(|s| !s.is_empty()) {
        if !read_only_command(seg, depth) {
            return false;
        }
        any = true;
    }
    any
}

fn read_only_command(words: &[Word], depth: u8) -> bool {
    let mut kept: Vec<&Word> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let w = &words[i];
        if w.redirect {
            let t = w.text.to_lowercase();
            let null_next = words.get(i + 1).is_some_and(|n| !n.redirect && matches!(n.text.to_lowercase().as_str(), "/dev/null" | "$null" | "nul"));
            if DISCARDS.contains(&t.as_str()) {
                i += 1;
            } else if matches!(t.as_str(), ">" | "1>" | "2>") && null_next {
                i += 2;
            } else {
                return false;
            }
            continue;
        }
        kept.push(w);
        i += 1;
    }
    let Some(first) = kept.first() else { return false };
    let name = first.text.to_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    let raw: Vec<&str> = kept[1..].iter().map(|w| w.text.as_str()).collect();
    let low: Vec<String> = raw.iter().map(|w| w.to_lowercase()).collect();
    let has = |f: &dyn Fn(&str) -> bool| low.iter().any(|w| f(w));
    // `-abc`: a cluster of one-letter options with this letter in it.
    let short = |letter: char| low.iter().any(|w| w.starts_with('-') && !w.starts_with("--") && w.contains(letter));
    // `bash -lc '<script>'`, `powershell -Command '<script>'`: the script is judged in the wrapper's place.
    let script = || kept.last().filter(|w| w.quoted && kept.len() > 2 && depth < 2).map(|w| w.text.as_str());
    let flags = &low[..low.len().saturating_sub(1)];
    match name {
        "bash" | "sh" | "zsh" | "dash" => flags.iter().all(|f| matches!(f.as_str(), "-c" | "-lc" | "-cl" | "-l")) && flags.iter().any(|f| f != "-l") && script().is_some_and(|s| read_only_script(s, depth + 1)),
        "powershell" | "pwsh" => {
            flags.iter().all(|f| matches!(f.as_str(), "-noprofile" | "-nop" | "-nologo" | "-noninteractive" | "-command" | "-c"))
                && flags.last().is_some_and(|f| f == "-command" || f == "-c")
                && script().is_some_and(|s| read_only_script(s, depth + 1))
        }
        "git" => read_only_git(&raw),
        // Only `sed -n '<lines>p' file`: any other script can write (`w file`) or run (`e`), and `-i` edits in place.
        "sed" => {
            let print_only = low.iter().find(|w| !w.starts_with('-')).is_some_and(|s| s.strip_suffix('p').is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit() || b == b',' || b == b'$')));
            low.iter().filter(|w| w.starts_with('-')).all(|w| w == "-n") && low.iter().any(|w| w == "-n") && print_only
        }
        "find" => !has(&|w| matches!(w, "-delete" | "-exec" | "-execdir" | "-ok" | "-okdir" | "-fls") || w.starts_with("-fprint")),
        "rg" => !has(&|w| w.starts_with("--pre") || w.starts_with("--hostname-bin")),
        "fd" => !(short('x') || has(&|w| w.starts_with("--exec"))),
        "sort" => !(short('o') || has(&|w| w.starts_with("--output") || w.starts_with("--compress-program") || w.starts_with("/o"))),
        "tree" => !short('o'),
        "date" => !(short('s') || has(&|w| w.starts_with("--set"))),
        // `uniq in out` writes its second file.
        "uniq" => low.iter().filter(|w| !w.starts_with('-')).count() <= 1,
        w => READ_COMMANDS.contains(&w),
    }
}

fn read_only_git(rest: &[&str]) -> bool {
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "--no-pager" | "-P" | "-p" | "--paginate" | "--no-optional-locks" => i += 1,
            "-C" => i += 2,
            _ => break,
        }
    }
    let Some(sub) = rest.get(i) else { return false };
    let args = &rest[(i + 1).min(rest.len())..];
    match *sub {
        "status" | "diff" | "log" | "show" | "rev-parse" | "ls-files" | "ls-tree" | "blame" | "grep" | "describe" | "cat-file" | "merge-base" | "shortlog" | "rev-list" | "name-rev"
        | "show-ref" | "diff-tree" | "for-each-ref" => !args.iter().any(|a| a.starts_with("--output") || a.starts_with("-O") || a.starts_with("--open-files-in-pager")),
        "branch" => args.iter().all(|a| matches!(*a, "-a" | "-r" | "-v" | "-vv" | "--all" | "--remotes" | "--show-current" | "--list" | "-l")),
        "remote" => args.is_empty() || matches!(args[0], "-v" | "show" | "get-url"),
        "tag" => args.iter().all(|a| matches!(*a, "-l" | "--list")),
        "stash" | "worktree" => args == ["list"],
        "config" => args.first().is_some_and(|a| matches!(*a, "--get" | "--get-all" | "--list" | "-l" | "get" | "list")),
        _ => false,
    }
}

// ───────────────────────────── tool results ─────────────────────────────

/// Did the tool call fail, as far as the SHAPE of its hook payload says? At rust-v0.174.0 a shell command's
/// `tool_response` is its output text alone (no exit code: core/src/tools/context.rs `post_tool_use_response` of
/// `ExecCommandToolOutput`), so for the shell [`result_failed`] also reads the output.
pub fn response_failed(resp: &Value) -> bool {
    match resp {
        Value::String(s) => text_failed(s),
        Value::Object(o) => {
            if o.get("isError").and_then(Value::as_bool) == Some(true) || o.get("is_error").and_then(Value::as_bool) == Some(true) || o.get("success").and_then(Value::as_bool) == Some(false) {
                return true;
            }
            let code = o.get("exit_code").or_else(|| o.get("exitCode")).or_else(|| o.get("metadata").and_then(|m| m.get("exit_code")));
            match code.and_then(Value::as_i64) {
                Some(c) => c != 0,
                None => o.get("output").and_then(Value::as_str).is_some_and(text_failed),
            }
        }
        _ => false,
    }
}

/// [`response_failed`], and for a shell command (whose result is its output alone) what the output shows: read the
/// way the receipts read a run whose exit code is hidden (receipt_evidence.rs `shows_failure`, the same source).
pub fn result_failed(shell: bool, resp: &Value) -> bool {
    response_failed(resp) || (shell && evidence::shows_failure(&response_text(resp)))
}

/// `Exit code: N` / `Process exited with code N` on the first line (how Codex heads some tool outputs).
fn text_failed(s: &str) -> bool {
    let first = s.trim_start().lines().next().unwrap_or("");
    ["Exit code: ", "Process exited with code "].iter().find_map(|p| first.strip_prefix(p)).and_then(|rest| rest.split_whitespace().next()?.parse::<i64>().ok()).is_some_and(|c| c != 0)
}

/// The text of a tool result: a string as it is, MCP content as its text parts.
pub fn response_text(resp: &Value) -> String {
    match resp {
        Value::String(s) => s.clone(),
        Value::Object(o) => match o.get("content") {
            Some(Value::Array(a)) => a.iter().filter_map(|it| it["text"].as_str()).collect::<Vec<_>>().join("\n"),
            Some(Value::String(s)) => s.clone(),
            _ => o.get("output").and_then(Value::as_str).unwrap_or("").to_string(),
        },
        Value::Array(a) => a.iter().filter_map(|it| it["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// What the shadow transcript keeps of an advisor's answer, and nothing else of it: the FIRST line exactly as it came
/// when it carries Second Opinion's tag (`[context_used=… by=…] families=<n> answered=<n> failed=<n> …`: the mode's
/// own reader takes the tag and its counters from that line, so not a character of it is rewritten here), and whether
/// the answer asks the agent for something. The advisor's own text never reaches the shadow transcript.
pub fn consult_head(text: &str) -> String {
    const TAG: &str = "[context_used=";
    const NEEDS: &str = "What I need from the agent";
    // As far as the mode reads into that line.
    let first: String = text.lines().next().unwrap_or("").chars().take(2000).collect();
    let mut head = if first.contains(TAG) { first } else { String::new() };
    if text.contains(NEEDS) {
        head.push('\n');
        head.push_str(NEEDS);
    }
    head
}

// ───────────────────────────── the indicator ─────────────────────────────

fn read_tail(path: &Path, max: u64) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(max);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::with_capacity((len - start) as usize);
    f.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

type TurnCache = HashMap<PathBuf, (u64, Option<SystemTime>, si_mode::Turn)>;
static TURNS: LazyLock<Mutex<TurnCache>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The turn a shadow transcript describes, parsed again only when the file changed (the agent scan asks every 2 s).
fn turn_of(file: &Path) -> si_mode::Turn {
    let Ok(meta) = std::fs::metadata(file) else { return si_mode::Turn::default() };
    let key = (meta.len(), meta.modified().ok());
    let mut cache = TURNS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((len, modified, turn)) = cache.get(file) {
        if (*len, *modified) == key {
            return turn.clone();
        }
    }
    let mut turn = si_mode::Turn::default();
    if let Some(text) = read_tail(file, SHADOW_TAIL) {
        turn.feed_text(&text);
    }
    if cache.len() > 64 {
        cache.clear();
    }
    cache.insert(file.to_path_buf(), (key.0, key.1, turn.clone()));
    turn
}

/// For the agent scan: the mode line of a Codex pane, or `None` when the pane is not in the mode. `started` = when
/// the pane's Codex process started (seconds): a session an earlier Codex of this pane left behind is not this one's.
pub fn pane_info(base: &Path, pane: &str, started: Option<u64>) -> Option<si_mode::SiInfo> {
    if !si_mode::valid_pane_id(pane) || si_mode::read_config(&base.join("si")).level_of(pane) == Level::Off {
        return None;
    }
    let dir = state_dir(base);
    let session = std::fs::read_to_string(dir.join(format!("pane-{pane}.json")))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(|v| started.is_none_or(|s| v["t"].as_u64().is_some_and(|t| t + 2 >= s)))
        .and_then(|v| v["session"].as_str().filter(|s| valid_id(s)).map(str::to_string));
    let turn = session.as_ref().map(|s| turn_of(&dir.join(format!("{s}.jsonl")))).unwrap_or_default();
    si_mode::pane_info(base, pane, session.as_deref(), &turn)
}

// ───────────────────────────── doctor ─────────────────────────────

/// What the doctor found on this machine (gathered by [`gather_facts`]; tests build it by hand).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DoctorFacts {
    /// The Codex CLI found on PATH (or in its installer's folder).
    pub cli: Option<String>,
    /// Output of `codex --version`.
    pub version_text: Option<String>,
    /// Output of `codex features list`.
    pub features_text: Option<String>,
    /// The last time Codex ran one of Orchestra's hooks: seconds ago, and whether the hook knew its pane.
    pub last_hook: Option<(u64, bool)>,
}

/// What is in place for Orchestra's hooks in Codex and what is missing. Codes, not sentences: the UI and the
/// verification script word them.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Doctor {
    /// The first thing missing, or "ran":
    /// - "no-cli": Codex CLI is not installed (not on PATH);
    /// - "old": it is older than the release this adapter was written against;
    /// - "hooks-off": its `hooks` feature is turned off;
    /// - "never-ran": Codex never ran one of Orchestra's hooks (not launched with them yet, or not trusted);
    /// - "no-pane": the hooks run but do not know their pane (the mode cannot work; the rules do);
    /// - "ran": Codex has run Orchestra's hooks.
    pub state: &'static str,
    pub cli: Option<String>,
    pub version: Option<String>,
    pub checked_version: String,
    pub hooks_feature: Option<bool>,
    pub last_hook_secs: Option<u64>,
    /// Always "docs-only" until a live run is recorded: `ran` proves the wiring, not the behaviour.
    pub verified: &'static str,
}

/// `0.174.0` out of `codex-cli 0.174.0` (or any text with three dotted numbers).
pub fn parse_version(text: &str) -> Option<[u32; 3]> {
    text.split(|c: char| !(c.is_ascii_digit() || c == '.')).find_map(|w| {
        let mut it = w.split('.').filter(|p| !p.is_empty());
        let v = [it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?];
        Some(v)
    })
}

/// The state of the `hooks` feature in the output of `codex features list` (one feature per line: name, stage,
/// state). `None` = the line is not there or does not end in true/false.
pub fn parse_hooks_feature(text: &str) -> Option<bool> {
    text.lines().find_map(|l| {
        let mut words = l.split_whitespace();
        if !matches!(words.next()?, "hooks" | "codex_hooks") {
            return None;
        }
        match words.last()? {
            "true" | "enabled" | "on" => Some(true),
            "false" | "disabled" | "off" => Some(false),
            _ => None,
        }
    })
}

pub fn doctor(f: &DoctorFacts) -> Doctor {
    let version = f.version_text.as_deref().and_then(parse_version);
    let hooks_feature = f.features_text.as_deref().and_then(parse_hooks_feature);
    let state = if f.cli.is_none() {
        "no-cli"
    } else if version.is_some_and(|v| v < CHECKED_VERSION) {
        "old"
    } else if hooks_feature == Some(false) {
        "hooks-off"
    } else {
        match f.last_hook {
            None => "never-ran",
            Some((_, false)) => "no-pane",
            Some((_, true)) => "ran",
        }
    };
    let dotted = |v: [u32; 3]| format!("{}.{}.{}", v[0], v[1], v[2]);
    Doctor { state, cli: f.cli.clone(), version: version.map(dotted), checked_version: dotted(CHECKED_VERSION), hooks_feature, last_hook_secs: f.last_hook.map(|(age, _)| age), verified: caps().verified }
}

/// Looks at this machine: the CLI on PATH, its version and features (asked to the CLI itself), and the stamp the
/// adapter leaves when Codex runs it. Never reads Codex's own configuration.
pub fn gather_facts(data: &Path) -> DoctorFacts {
    let path = std::env::var_os("PATH");
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let cli = crate::second_opinion::find_codex(path.as_deref(), local.as_deref());
    let ask = |args: &[&str]| -> Option<String> {
        let cli = cli.as_ref()?;
        let wait = Duration::from_secs(10);
        let out = if cli.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
            crate::providers::run_capture_exe(cli, args, &[], &[], wait)
        } else {
            crate::providers::run_capture(&cli.to_string_lossy(), args, &[], wait)
        };
        out.map(|(_, text)| text)
    };
    let version_text = ask(&["--version"]);
    // An older CLI may not know the subcommand: it is only asked when the version is the checked one or newer.
    let features_text = if version_text.as_deref().and_then(parse_version).is_some_and(|v| v >= CHECKED_VERSION) { ask(&["features", "list"]) } else { None };
    DoctorFacts { cli: cli.map(|c| c.to_string_lossy().into_owned()), version_text, features_text, last_hook: last_hook(data) }
}

/// The stamp the adapter leaves on every call: how long ago Codex last ran one of Orchestra's hooks, and whether
/// that hook knew its pane.
pub fn last_hook(data: &Path) -> Option<(u64, bool)> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(state_dir(data).join(STAMP_NAME)).ok()?).ok()?;
    Some((now_secs().saturating_sub(v["t"].as_u64()?), v["pane"].as_bool().unwrap_or(false)))
}

// ───────────────────────────── what the UI asks ─────────────────────────────

/// What the launch needs to register the hooks: the command per event (in [`EVENTS`] order) or why there is none.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HooksInfo {
    /// `[event, command]` pairs; empty when the paths of this install cannot be written for Codex's shells.
    pub commands: Vec<(String, String)>,
    pub timeout: u32,
    /// Why there is no command, as a code for the UI (no path in it): `cx-path-chars` = a path has characters neither
    /// form can carry and no short name; `cx-path-form` = a path that is not a full local or share path.
    pub problem: Option<&'static str>,
}

pub fn hooks_info(exe: &Path, data: &Path) -> HooksInfo {
    let (exe, data) = (exe.to_string_lossy(), data.to_string_lossy());
    let commands: Option<Vec<(String, String)>> = EVENTS.iter().map(|e| hook_command(&exe, &data, e).map(|c| (e.to_string(), c))).collect();
    let problem = match &commands {
        Some(_) => None,
        None if [&exe, &data].iter().all(|p| absolute(&clean_path(p))) => Some("cx-path-chars"),
        None => Some("cx-path-form"),
    };
    HooksInfo { commands: commands.unwrap_or_default(), timeout: TIMEOUT_SECS, problem }
}

/// The hook commands of this Orchestra, for the launch of Codex panes.
#[tauri::command]
pub fn codex_hooks_info(app: tauri::AppHandle) -> Result<HooksInfo, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let data = crate::store::base_dir(&app)?;
    // The folder must exist for its short name to be asked.
    let _ = std::fs::create_dir_all(&data);
    Ok(hooks_info(&exe, &data))
}

/// What is in place and what is missing for the hooks in Codex (it runs `codex --version`: off the UI thread).
#[tauri::command]
pub async fn codex_hooks_doctor(app: tauri::AppHandle) -> Result<Doctor, String> {
    let data = crate::store::base_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || doctor(&gather_facts(&data))).await.map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "hooks_codex_tests.rs"]
mod tests;
