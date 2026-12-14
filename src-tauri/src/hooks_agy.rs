//! Antigravity CLI (`agy`) adapter: this exe run as an agy hook, `orchestra.exe --agent-hook agy <event> <data dir>`.
//!
//! agy's hooks (bundled docs `agy-customizations/docs/hooks.md`, re-checked against agy 1.5.26 in a live run) speak
//! their own protocol. This module translates it to the Claude-Code-shaped input of the two decision cores
//! (`si_mode::hook_decide`, `guard_hook::hook_decide`) and their answer back:
//!
//! | agy event | what happens here | agy answer |
//! | --- | --- | --- |
//! | `PreInvocation` (`invocationNum` 0 = a new turn) | the mode's one line of context; queued guard notes | `{"injectSteps":[{"systemMessage":{"systemMessage":…}}]}` |
//! | `PreToolUse` | guard rules (block / warn), "consult the plan before launching work" | `{"decision":"deny","reason":…}` or nothing |
//! | `PostToolUse` | only bookkeeping, from the `result` agy hands over (did the call fail, what an advisor answered) | nothing |
//! | `Stop` | Super Intelligence mode: hold the turn once when it shows risk and nobody was consulted | `{"decision":"continue","reason":…}` or nothing |
//!
//! Three things differ from Claude Code and are handled here:
//!
//! - **No transcript the cores can read.** agy's transcript has another shape, so the adapter keeps its own journal per
//!   conversation in Claude Code's JSONL shape (`<data>/agent-hooks/agy/<conversation>.jsonl`), written from the hook
//!   events, and hands its path to the cores as `transcript_path`. It keeps no file content and no command output:
//!   only paths, line counts, commands, and of a Second Opinion call its flags and the answer. agy's own transcript is
//!   never read (a step reaches it only after its hooks have run).
//! - **`PreToolUse` cannot add context** (its output is `decision`/`reason` only), so a `warn` rule's note is queued and
//!   delivered by the next `PreInvocation`, which fires before every model call: the model reads it right after the tool
//!   result, as in Claude Code. The adapter NEVER answers `allow`: in agy that would approve the call for the user.
//! - **The hooks are installed for the whole config home**, not per pane. They stay inert unless Orchestra opened the
//!   terminal: Orchestra sets [`MARKER_ENV`] only on its own Antigravity panes and agy passes its environment on to
//!   the hook processes (verified live). A Second Opinion advisor started from such a pane is not the pane's agent
//!   (`SECOND_OPINION_DEPTH` is set there): inert as well.
//!
//! Fail OPEN everywhere: odd input, an unknown event, a missing folder or a panic print nothing and exit 0.
//! The second half of the file is the opt-in plugin (`src-tauri/agy-plugin/`): install, remove, status.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{json, Value};

use crate::si_mode::{self, Level};

/// The `<kind>` of `--agent-hook <kind> <event> <dir>`.
pub const KIND: &str = "agy";
/// Set to [`KIND`] by Orchestra on the Antigravity panes it opens, with the two below. Without it the plugin is inert.
pub const MARKER_ENV: &str = "ORCHESTRA_AGENT_HOOKS";
/// Which Orchestra answers the hooks of this pane: its exe and its data folder (read by the plugin's `hook.cmd`).
pub const EXE_ENV: &str = "ORCHESTRA_AGENT_HOOK_EXE";
pub const DIR_ENV: &str = "ORCHESTRA_AGENT_HOOK_DIR";
/// Everything [`pane_env`] sets. Never inherited by a pane (pty.rs removes them before applying the pane's own).
pub const PANE_VARS: [&str; 3] = [MARKER_ENV, EXE_ENV, DIR_ENV];
/// Second Opinion sets it on the advisors it launches: an `agy` advisor is not the pane's agent.
const ADVISOR_ENV: &str = "SECOND_OPINION_DEPTH";

const STDIN_MAX: u64 = 8 * 1024 * 1024;
/// What is read back from a journal.
const TAIL_BYTES: u64 = 2 * 1024 * 1024;
/// A journal past this size starts again at the next turn.
const JOURNAL_MAX: u64 = 8 * 1024 * 1024;
const JOURNAL_DAYS: u64 = 14;
const NOTES_MAX: usize = 20;
/// How Second Opinion's tools are reached in agy (its tool list has `call_mcp_tool`, not the MCP tools themselves).
/// The argument is named: in the live run, told only the tool, the agent first sent `prompt` and got an MCP error.
const AGY_MCP_HINT: &str = "(In Antigravity, `ask` and `ask_panel` are tools of the MCP server `second-opinion`: call them through `call_mcp_tool` with ServerName `second-opinion`, ToolName `ask` or `ask_panel`, and the tool's own arguments in Arguments, for example {\"question\": \"...\"}.)";
const NOTE_CHARS: usize = 2000;
/// How much of an advisor's answer the journal keeps (the core reads its first line and looks for one heading).
const ANSWER_CHARS: usize = 16_000;
/// How long after this hook asked agy to go on a model call still counts as that continuation.
const HELD_SECS: u64 = 30;
const LOG_MAX: u64 = 256 * 1024;

// ───────────────────────────── capabilities ─────────────────────────────

/// What Orchestra can do in an Antigravity pane, for the Settings card: the flags of the agent descriptor
/// (`agent_kinds`, src/lib/agentkinds.json: the one source) and which parts of them no live run has shown.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Caps {
    /// "claude" | "codex" | "agy-plugin" | "none"
    pub hooks: &'static str,
    pub si_mode: bool,
    pub guard_rules: bool,
    pub receipts: bool,
    /// "live" = proven with the installed CLI (scripts/e2e-si-agy.mjs) | "docs-only".
    pub verified: &'static str,
    /// Parts that rest on the docs alone even when `verified` is "live": the UI shows them as "experimental (not
    /// verified live)". With "docs-only" every part is.
    pub experimental: &'static [&'static str],
}

/// The descriptor's id of this agent.
pub const AGENT: &str = "antigravity";
/// Every part the card lists (`FEATURES` in src/lib/agyhooks.ts).
const PARTS: &[&str] = &["hold", "deny", "context", "consult", "launch", "subagent", "failures"];
/// The parts scripts/e2e-si-agy.mjs does not exercise: they stay experimental after a live run.
const NOT_IN_THE_LIVE_RUN: &[&str] = &["launch", "subagent", "failures"];

pub fn caps() -> Caps {
    let k = crate::agent_kinds::caps(AGENT);
    let experimental = if k.verified == "live" { NOT_IN_THE_LIVE_RUN } else { PARTS };
    Caps { hooks: k.hooks, si_mode: k.si_mode, guard_rules: k.guard_rules, receipts: k.receipts, verified: k.verified, experimental }
}

// ───────────────────────────── the hook process ─────────────────────────────

/// The part of the hook process environment that matters (tests build it by hand).
#[derive(Debug, Clone, Default)]
pub struct HookEnv {
    pub marker: Option<String>,
    pub pane: Option<String>,
    pub advisor: bool,
}

impl HookEnv {
    pub fn from_process() -> HookEnv {
        HookEnv {
            marker: std::env::var(MARKER_ENV).ok(),
            pane: std::env::var(si_mode::PANE_ENV).ok(),
            advisor: std::env::var_os(ADVISOR_ENV).is_some_and(|v| !v.is_empty()),
        }
    }

    /// The pane this hook speaks for. `None` = this is not the agent of an Antigravity pane opened by Orchestra: the
    /// hook stays inert (no output, no file touched).
    pub fn pane(&self) -> Option<&str> {
        if self.marker.as_deref() != Some(KIND) || self.advisor {
            return None;
        }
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
        let env = HookEnv::from_process();
        if env.pane().is_none() {
            return;
        }
        let mut input = String::new();
        if std::io::stdin().take(STDIN_MAX).read_to_string(&mut input).is_err() {
            return;
        }
        let cores = Cores { si: &si_mode::hook_decide, guard: &crate::guard_hook::hook_decide };
        if let Some(out) = handle(event, &input, data, &env, &cores) {
            let mut o = std::io::stdout();
            let _ = o.write_all(out.as_bytes());
            let _ = o.flush();
        }
    });
    0
}

/// Conversation ids are UUIDs made by agy; they name files here, so only letters, digits, `-` and `_` pass.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Where the adapter keeps its own files (journals, queued notes, which conversation a pane is in).
pub fn state_dir(data: &Path) -> PathBuf {
    data.join("agent-hooks").join(KIND)
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn clip(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

struct Cx<'a> {
    pane: &'a str,
    /// This conversation and the one it hangs from (the same unless it is a subagent's).
    conv: &'a str,
    root: &'a str,
    data: &'a Path,
    si_dir: PathBuf,
    dir: PathBuf,
    level: Level,
    v: &'a Value,
    cores: &'a Cores<'a>,
}

/// What an event handler returns: the text for stdout and, for what the adapter decided WITHOUT the Super Intelligence
/// core, the fields of its line in the hook log (`decision` and why). The core writes its own line for every call it
/// is asked about, so those get none here.
type Answer = (Option<String>, Option<Value>);

/// Epoch seconds -> "2026-12-08T07:50:00Z" (what `agents::iso_to_epoch` reads back). No dependencies.
fn iso_of(t: u64) -> String {
    let (days, rem) = ((t / 86_400) as i64, t % 86_400);
    // civil-from-days (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// One hook call: agy's payload in, the text for stdout out (`None` = print nothing).
pub fn handle(event: &str, payload: &str, data: &Path, env: &HookEnv, cores: &Cores) -> Option<String> {
    let started = Instant::now();
    let pane = env.pane()?;
    let v: Value = serde_json::from_str(payload.trim_start_matches('\u{feff}')).ok()?;
    if v["hookEventName"].as_str().is_some_and(|e| e != event) {
        return None;
    }
    let conv = v["conversationId"].as_str().filter(|c| valid_id(c))?;
    let root = v["rootConversationId"].as_str().filter(|c| valid_id(c)).unwrap_or(conv);
    let si_dir = data.join("si");
    let level = si_mode::read_config(&si_dir).level_of(pane);
    let cx = Cx { pane, conv, root, data, si_dir, dir: state_dir(data), level, v: &v, cores };
    let (out, word) = match event {
        "PreInvocation" => cx.pre_invocation(),
        "PreToolUse" => cx.pre_tool_use(),
        "PostToolUse" => cx.post_tool_use(),
        "Stop" => cx.stop(),
        _ => return None,
    };
    if let Some(Value::Object(own)) = word {
        let mut line = json!({ "t": now_secs(), "pane": pane, "level": level.as_str(), "event": event, "ms": started.elapsed().as_millis() as u64, "agent": KIND });
        for (k, v) in own {
            line[k] = v;
        }
        log_line(&cx.si_dir, &line.to_string());
    }
    out
}

impl Cx<'_> {
    fn sub(&self) -> bool {
        self.root != self.conv
    }

    fn journal(&self) -> PathBuf {
        self.dir.join(format!("{}.jsonl", self.conv))
    }

    fn notes(&self) -> PathBuf {
        self.dir.join(format!("{}.notes", self.conv))
    }

    fn call_file(&self) -> PathBuf {
        self.dir.join(format!("{}.call.json", self.conv))
    }

    /// Present from the moment this hook asks agy to go on at a Stop until agy's next model call (or next Stop).
    fn held_file(&self) -> PathBuf {
        self.dir.join(format!("{}.held", self.conv))
    }

    /// Was the model call that starts now asked for by this hook's own "continue"? Then it belongs to the turn that
    /// was held, whatever number agy gives it. Asking consumes the answer.
    fn take_continuation(&self) -> bool {
        let f = self.held_file();
        let fresh = std::fs::read_to_string(&f).ok().and_then(|s| s.trim().parse::<u64>().ok()).is_some_and(|t| now_secs().saturating_sub(t) <= HELD_SECS);
        let _ = std::fs::remove_file(&f);
        fresh
    }

    /// The Claude-Code-shaped input every event starts from. It is built field by field: nothing of agy's payload
    /// gets in under a name of its own choosing.
    fn base(&self, event: &str) -> Value {
        let mut o = json!({
            "hook_event_name": event,
            "session_id": self.root,
            "transcript_path": self.journal().to_string_lossy(),
            "cwd": self.v["cwd"].as_str().unwrap_or(""),
            // The pane of this hook process's own environment (`HookEnv`): the core takes it from here.
            "orchestra_pane": self.pane,
        });
        if self.sub() {
            // Inside a subagent the mode enforces nothing (its work is not the pane's turn); guard rules still apply.
            o["agent_id"] = json!(self.conv);
        }
        o
    }

    fn journaling(&self) -> bool {
        self.level != Level::Off && !self.sub()
    }

    /// One more line of the journal, with the time it was written (the core measures "answered after …" on it).
    fn append(&self, line: &Value) {
        if std::fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        let mut line = line.clone();
        line["timestamp"] = json!(iso_of(now_secs()));
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.journal()) {
            let _ = writeln!(f, "{line}");
        }
    }

    // ---------- PreInvocation ----------

    fn pre_invocation(&self) -> Answer {
        let n = self.v["invocationNum"].as_u64().unwrap_or(0);
        let mut messages: Vec<String> = Vec::new();
        if !self.sub() {
            self.point_pane();
        }
        if self.journaling() {
            let continued = self.take_continuation();
            if n == 0 && !continued {
                self.new_turn();
                let mut input = self.base("UserPromptSubmit");
                input["prompt"] = json!(self.v["lastUserInput"].as_str().unwrap_or(""));
                messages.extend((self.cores.si)(&input, &self.si_dir).and_then(|o| o["hookSpecificOutput"]["additionalContext"].as_str().map(in_agy_words)));
            }
            // Which model call the tool calls that follow belong to: calls of one answer are one message for the core.
            let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
            let _ = std::fs::create_dir_all(&self.dir);
            let _ = std::fs::write(self.call_file(), json!({ "id": format!("m{ms}-{n}") }).to_string());
        }
        messages.extend(self.take_notes());
        if messages.is_empty() {
            return (None, None);
        }
        // Exactly this shape: an unknown top-level key makes agy drop the whole answer (hooks.md, "PreInvocation").
        let steps: Vec<Value> = messages.iter().map(|m| json!({ "systemMessage": { "systemMessage": m } })).collect();
        (Some(json!({ "injectSteps": steps }).to_string()), None)
    }

    /// The model call the current tool calls belong to (written by the last `PreInvocation`).
    fn model_call(&self) -> Option<String> {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(self.call_file()).ok()?).ok()?;
        v["id"].as_str().filter(|s| !s.is_empty() && s.len() <= 40).map(str::to_string)
    }

    /// A new user turn: the journal gets a prompt line (it resets the turn for the core) and old files are cleared.
    fn new_turn(&self) {
        prune(&self.dir);
        let j = self.journal();
        if std::fs::metadata(&j).map(|m| m.len() > JOURNAL_MAX).unwrap_or(false) {
            let _ = std::fs::remove_file(&j);
        }
        let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        self.append(&json!({ "type": "user", "promptId": format!("t{ms}"), "message": { "role": "user", "content": "" } }));
    }

    /// Remembers which conversation this pane is in (the agent scan reads it for the indicator).
    fn point_pane(&self) {
        let f = self.dir.join(format!("pane-{}.json", self.pane));
        let same = std::fs::read_to_string(&f).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).is_some_and(|p| p["conversation"].as_str() == Some(self.conv));
        if same || std::fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        let _ = std::fs::write(&f, json!({ "conversation": self.conv, "t": now_secs() }).to_string());
    }

    fn queue_note(&self, note: &str) {
        if std::fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.notes()) {
            let _ = writeln!(f, "{}", Value::String(clip(note, NOTE_CHARS)));
        }
    }

    fn take_notes(&self) -> Vec<String> {
        let f = self.notes();
        let Ok(text) = std::fs::read_to_string(&f) else { return Vec::new() };
        let _ = std::fs::remove_file(&f);
        text.lines().filter_map(|l| serde_json::from_str::<String>(l).ok()).filter(|s| !s.trim().is_empty()).take(NOTES_MAX).collect()
    }

    // ---------- PreToolUse ----------

    fn pre_tool_use(&self) -> Answer {
        let call = &self.v["toolCall"];
        let Some(name) = call["name"].as_str().filter(|n| !n.is_empty()) else { return (None, None) };
        let mapped = map_tool(name, &call["args"]);
        let mut input = self.base("PreToolUse");
        input["tool_name"] = json!(mapped.tool);
        input["tool_input"] = mapped.input.clone();
        if let Some(cwd) = &mapped.cwd {
            input["cwd"] = json!(cwd);
        }

        let id = call_id(self.v);
        input["tool_use_id"] = json!(id);

        let mut deny: Option<String> = None;
        let mut word = None;
        if let Some(g) = (self.cores.guard)(&input, self.data) {
            let h = &g["hookSpecificOutput"];
            if h["permissionDecision"].as_str() == Some("deny") {
                deny = Some(h["permissionDecisionReason"].as_str().unwrap_or("Blocked by an Orchestra guard rule.").to_string());
                word = Some(json!({ "decision": "deny", "by": "guard" }));
            } else if let Some(note) = h["additionalContext"].as_str().filter(|n| !n.trim().is_empty()) {
                // agy's PreToolUse has no way to add context: the note goes with the next model call.
                self.queue_note(note);
                word = Some(json!({ "decision": "context", "by": "guard" }));
            }
        }
        // The mode's write barrier (Orchestra's own folders: the mode, its programs, the guard rules) holds at every
        // level and inside subagents, as in Claude Code terminals. The core decides from the call alone and logs it.
        if deny.is_none() && matches!(mapped.tool.as_str(), "Bash" | "PowerShell" | "Write" | "Edit" | "MultiEdit" | "NotebookEdit") {
            if let Some(s) = (self.cores.si)(&input, &self.si_dir) {
                let h = &s["hookSpecificOutput"];
                if h["permissionDecision"].as_str() == Some("deny") {
                    deny = h["permissionDecisionReason"].as_str().map(str::to_string);
                }
            }
        }
        // The advisor's question: the core keeps the work tree as it is now (what the advisor could see) under the
        // journal's id of the call. It says nothing back.
        if deny.is_none() && self.journaling() && si_mode::consult_of(&mapped.tool, &mapped.input).is_some() {
            let _ = (self.cores.si)(&input, &self.si_dir);
        }
        if self.journaling() {
            // Written before the core is asked, as Claude Code writes the assistant message before its hooks run:
            // the core finds the call it is asked about. Calls of one model answer share the message id.
            let mut message = json!({ "role": "assistant", "content": [{ "type": "tool_use", "id": id, "name": mapped.tool, "input": slim(&mapped.tool, &mapped.input) }] });
            if let Some(call) = self.model_call() {
                message["id"] = json!(call);
            }
            self.append(&json!({ "type": "assistant", "message": message }));
            // The mode has a say on launching work only (the plan must have been consulted); the core logs its answer.
            if deny.is_none() && si_mode::is_work_launch(&mapped.tool, &mapped.input) {
                if let Some(s) = (self.cores.si)(&input, &self.si_dir) {
                    let h = &s["hookSpecificOutput"];
                    if h["permissionDecision"].as_str() == Some("deny") {
                        deny = Some(in_agy_words(h["permissionDecisionReason"].as_str().unwrap_or(si_mode::MARKER)));
                    }
                }
            }
            if let Some(r) = &deny {
                // The refused call never runs: its result is the refusal (the core tells its own denial by it).
                self.append(&tool_result(&id, true, r));
            }
        }
        // Never "allow": that would approve the call in the user's place. Saying nothing leaves agy's own flow alone.
        (deny.map(|r| json!({ "decision": "deny", "reason": r }).to_string()), word)
    }

    // ---------- PostToolUse ----------

    fn post_tool_use(&self) -> Answer {
        if !self.journaling() {
            return (None, None);
        }
        let call = &self.v["toolCall"];
        let Some(name) = call["name"].as_str().filter(|n| !n.is_empty()) else { return (None, None) };
        let mapped = map_tool(name, &call["args"]);
        let error = self.v["error"].as_str().filter(|e| !e.trim().is_empty());
        // agy hands over the tool's own result (seen live with 1.5.26; hooks.md says it does not, and the step reaches
        // its transcript only after this hook has run). Two things in it matter to the mode: whether a shell command
        // failed, and what an advisor answered. Nothing else of it is kept.
        let result = self.v["result"].as_str().filter(|r| !r.trim().is_empty());
        let consult = si_mode::consult_of(&mapped.tool, &mapped.input).is_some();
        let shell = matches!(mapped.tool.as_str(), "Bash" | "PowerShell");
        let line = match (error, consult, result) {
            (Some(e), _, _) => Some((true, clip(e, NOTE_CHARS))),
            // A Second Opinion answer says on its first line what the advisor was given. Text without it is the
            // server's own refusal, shown as a result: no consult.
            (None, true, Some(r)) => Some((!is_advisor_answer(r), clip(r, ANSWER_CHARS))),
            // No result at all: nothing is known about the answer, so nothing is said about it (to the core, a call
            // without a result is not a consult).
            (None, true, None) => None,
            (None, false, r) => Some((shell && r.is_some_and(command_failed), String::new())),
        };
        let id = call_id(self.v);
        // A call this hook refused already has its result (the refusal); agy sends no PostToolUse for it anyway.
        if let Some((failed, content)) = line.filter(|_| !self.answered(&id)) {
            self.append(&tool_result(&id, failed, &content));
        }
        (None, None)
    }

    /// Whether the journal already holds the result of call `id` (looked up among its newest lines).
    fn answered(&self, id: &str) -> bool {
        read_tail(&self.journal(), TAIL_BYTES).is_some_and(|text| {
            text.lines().rev().take(60).filter(|l| l.contains("tool_result")).filter_map(|l| serde_json::from_str::<Value>(l).ok()).any(|v| {
                v["message"]["content"].as_array().into_iter().flatten().any(|b| b["type"] == "tool_result" && b["tool_use_id"].as_str() == Some(id))
            })
        })
    }

    // ---------- Stop ----------

    fn stop(&self) -> Answer {
        if self.sub() || self.level == Level::Off {
            return (None, None);
        }
        // Only a turn that ended by itself is held: an error (quota, network) or the user's Esc must stay stopped.
        // Verified live: asked to continue after an ERROR stop, agy re-enters the loop and fails again.
        let reason = self.v["terminationReason"].as_str().unwrap_or("");
        let normal = matches!(reason, "" | "NO_TOOL_CALL" | "TERMINAL_STEP_TYPE") && self.v["error"].as_str().is_none_or(|e| e.trim().is_empty());
        let _ = std::fs::remove_file(self.held_file());
        if !normal {
            // The core is not asked: this line is the only trace of the stop.
            return (None, Some(json!({ "decision": "allow", "termination": clip(reason, 40) })));
        }
        let mut input = self.base("Stop");
        input["stop_hook_active"] = json!(self.v["continuationActive"].as_bool() == Some(true));
        let held = (self.cores.si)(&input, &self.si_dir).filter(|o| o["decision"].as_str() == Some("block")).and_then(|o| o["reason"].as_str().map(in_agy_words));
        let Some(reason) = held else { return (None, None) };
        // The core's "once per turn" memory: Claude Code writes this line itself, agy does not (and the live run
        // showed `continuationActive` false on the second Stop).
        self.append(&json!({ "type": "user", "isMeta": true, "message": { "role": "user", "content": format!("Stop hook feedback:\n{reason}") } }));
        let _ = std::fs::write(self.held_file(), now_secs().to_string());
        (Some(json!({ "decision": "continue", "reason": reason }).to_string()), None)
    }
}

/// The core names Second Opinion's tools as Claude Code shows them. agy reaches MCP tools through one tool of its own:
/// said once, after the core's text (which still starts with the marker the core looks for).
fn in_agy_words(text: &str) -> String {
    format!("{text} {AGY_MCP_HINT}")
}

fn call_id(v: &Value) -> String {
    match v["toolCall"]["id"].as_str().filter(|s| !s.is_empty()) {
        Some(id) => clip(id, 80),
        None => format!("step-{}", v["stepIdx"].as_u64().unwrap_or(0)),
    }
}

fn tool_result(id: &str, is_error: bool, content: &str) -> Value {
    json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "is_error": is_error, "content": content }] } })
}

fn log_line(si_dir: &Path, line: &str) {
    let f = si_dir.join("hook.log");
    if std::fs::metadata(&f).map(|m| m.len() > LOG_MAX).unwrap_or(false) {
        let _ = std::fs::remove_file(&f);
    }
    if let Ok(mut h) = std::fs::OpenOptions::new().create(true).append(true).open(&f) {
        let _ = writeln!(h, "{line}");
    }
}

/// Journals and note queues nobody wrote to for two weeks go away (conversations end without telling the hooks).
fn prune(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let old = Duration::from_secs(JOURNAL_DAYS * 24 * 3600);
    for e in rd.flatten().take(5000) {
        let p = e.path();
        let ours = p.extension().and_then(|x| x.to_str()).is_some_and(|x| matches!(x, "jsonl" | "notes" | "json" | "held"));
        let stale = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age > old);
        if ours && stale {
            let _ = std::fs::remove_file(&p);
        }
    }
}

fn read_tail(path: &Path, max: u64) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(max);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::with_capacity((len - start) as usize);
    f.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

// ───────────────────────────── the result agy gives ─────────────────────────────

/// The result of a shell command whose exit code was not zero. agy says it on the first line ("Command exited with
/// code 1."); what follows is the command's own output, which can say anything.
fn command_failed(result: &str) -> bool {
    let head = result.lines().next().unwrap_or("").to_ascii_lowercase();
    ["exited with code", "exit code"].iter().any(|says| {
        head.find(says).is_some_and(|at| {
            let rest = head[at + says.len()..].trim_start_matches([':', ' ', '=']);
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '-').collect();
            digits.parse::<i64>().is_ok_and(|n| n != 0)
        })
    })
}

/// A Second Opinion answer: its first line carries the tag the core reads (`[context_used=fresh by=default]`).
fn is_advisor_answer(result: &str) -> bool {
    si_mode::answer_head(result).0.is_some()
}

// ───────────────────────────── tool names and arguments ─────────────────────────────

/// An agy tool call in Claude Code's words: what the cores (and the user's guard rules) know how to read.
#[derive(Debug, Clone, PartialEq)]
pub struct Mapped {
    pub tool: String,
    pub input: Value,
    /// A shell call that names its own working folder: rules about `cwd` look at that one.
    pub cwd: Option<String>,
}

fn key_norm(k: &str) -> String {
    k.chars().filter(|c| *c != '_' && *c != '-').flat_map(char::to_lowercase).collect()
}

/// An argument by any of its spellings (`TargetFile`, `target_file`, `targetFile`).
fn arg<'a>(args: &'a Value, names: &[&str]) -> Option<&'a Value> {
    let o = args.as_object()?;
    names.iter().find_map(|n| {
        let want = key_norm(n);
        o.iter().find(|(k, v)| key_norm(k) == want && !v.is_null()).map(|(_, v)| v)
    })
}

/// agy writes string arguments JSON-quoted in its compact transcript (seen live, and its bundled transcript reader,
/// swarm_board/main.mjs, unquotes them the same way). The hook payloads of the live run carried plain values; should a
/// build quote them too, a value that is a whole JSON string is read as the string it quotes. Anything else
/// (`"C:\Program Files\x.exe" --go`) stays as it is.
fn unquote(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        if let Ok(inner) = serde_json::from_str::<String>(t) {
            return inner;
        }
    }
    s.to_string()
}

fn arg_str(args: &Value, names: &[&str]) -> String {
    arg(args, names).and_then(Value::as_str).map(unquote).unwrap_or_default()
}

const PATH_ARGS: &[&str] = &["TargetFile", "AbsolutePath", "FilePath", "Path", "File", "Uri", "NotebookPath", "DirectoryPath", "SearchPath", "SearchDirectory"];

/// agy tool call -> Claude Code tool call. The live run (agy 1.5.26, a Gemini model) used `write_file` {Path, Content},
/// `read_file` {Path}, `edit_file` {Path, Target, Replacement}, `run_command` {CommandLine} and `call_mcp_tool`
/// {ServerName, ToolName, Arguments}. The other names and arguments are the ones of the tool schemas inside the agy
/// binary (`write_to_file`, `replace_file_content`, `TargetFile`, `Cwd`, `Subagents`, …) and of hooks.md (the
/// lowercased step type); all are accepted.
pub fn map_tool(name: &str, args: &Value) -> Mapped {
    let n = name.to_ascii_lowercase();
    let path = arg_str(args, PATH_ARGS);
    let plain = |tool: &str, input: Value| Mapped { tool: tool.to_string(), input, cwd: None };
    let shell = if cfg!(windows) { "PowerShell" } else { "Bash" };
    match n.as_str() {
        "run_command" | "shell_exec" | "run_terminal_command" => {
            let cwd = arg_str(args, &["Cwd", "WorkingDirectory", "Directory"]);
            Mapped { tool: shell.to_string(), input: json!({ "command": arg_str(args, &["CommandLine", "Command", "Cmd"]) }), cwd: (!cwd.is_empty()).then_some(cwd) }
        }
        // Text typed into a command that is already running is a command, too (a rule about `git push` must see it).
        "send_command_input" | "manage_task" => {
            let typed = arg_str(args, &["Input"]);
            if typed.trim().is_empty() {
                plain("TaskOutput", json!({}))
            } else {
                plain(shell, json!({ "command": typed }))
            }
        }
        "write_to_file" | "write_file" | "create_file" => plain("Write", json!({ "file_path": path, "content": arg_str(args, &["CodeContent", "Content", "Text"]) })),
        // Line-addressed sed expressions plus named blocks of text (`19r new` appends the block "new" after line 19).
        "sed_file" => {
            let blocks = match arg(args, &["FileContent"]) {
                Some(Value::String(s)) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
                Some(v) => v.clone(),
                None => Value::Null,
            };
            let mut written: Vec<String> = blocks.as_object().into_iter().flatten().map(|(_, v)| v.as_str().map(unquote).unwrap_or_default()).collect();
            written.extend(arg(args, &["Expressions"]).and_then(Value::as_array).into_iter().flatten().filter_map(|e| e.as_str().map(unquote)));
            plain("Edit", json!({ "file_path": path, "old_string": "", "new_string": written.join("\n") }))
        }
        "replace_file_content" | "multi_replace_file_content" | "edit_file" | "code_action" | "file_change" => {
            let chunks: Vec<Value> = arg(args, &["ReplacementChunks", "Chunks", "Edits"])
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|c| json!({ "old_string": arg_str(c, &["TargetContent", "OldString", "Old"]), "new_string": arg_str(c, &["ReplacementContent", "NewString", "New"]) }))
                .collect();
            if !chunks.is_empty() {
                plain("MultiEdit", json!({ "file_path": path, "edits": chunks }))
            } else if arg(args, &["CodeContent"]).is_some() {
                plain("Write", json!({ "file_path": path, "content": arg_str(args, &["CodeContent"]) }))
            } else {
                plain("Edit", json!({ "file_path": path, "old_string": arg_str(args, &["TargetContent", "Target", "OldString", "Pattern", "Old"]), "new_string": arg_str(args, &["ReplacementContent", "NewString", "Replacement", "New"]) }))
            }
        }
        "notebook_edit" | "edit_notebook" => plain("NotebookEdit", json!({ "notebook_path": path, "new_source": arg_str(args, &["NewSource", "Source", "Content", "CodeContent"]) })),
        "view_file" | "read_file" | "view_file_outline" | "view_code_item" => plain("Read", json!({ "file_path": path })),
        "list_dir" | "list_directory" => plain("LS", json!({ "path": path })),
        "grep_search" => plain("Grep", json!({ "path": path, "pattern": arg_str(args, &["Query", "Pattern"]) })),
        "find_by_name" | "find" => plain("Glob", json!({ "path": path, "pattern": arg_str(args, &["Pattern", "Query"]) })),
        "read_url_content" => plain("WebFetch", json!({ "url": arg_str(args, &["Url"]) })),
        "search_web" => plain("WebSearch", json!({ "query": arg_str(args, &["Query"]) })),
        "command_status" | "wait" | "wait_5_seconds" | "list_resources" | "read_resource" | "list_permissions" | "ask_question" | "ask_permission" | "ask_custom_permission" | "finish" => {
            plain("TaskOutput", json!({}))
        }
        "call_mcp_tool" | "mcp_tool" => {
            let server = arg_str(args, &["ServerName", "Server"]);
            let tool = arg_str(args, &["ToolName", "Tool", "Name"]);
            // The tool's own arguments: an object, or its JSON text (possibly quoted once more).
            let mut input = arg(args, &["Arguments", "Args", "Input", "ToolArguments", "ArgumentsJson"]).cloned().unwrap_or_else(|| json!({}));
            for _ in 0..2 {
                if let Value::String(s) = &input {
                    input = serde_json::from_str(s).unwrap_or_else(|_| json!({}));
                }
            }
            plain(&format!("mcp__{server}__{tool}"), input)
        }
        "invoke_subagent" | "browser_subagent" | "run_workflow" => {
            // `Subagents`: one entry per subagent launched at once. Without the list, the call names one itself.
            let list: Vec<&Value> = arg(args, &["Subagents"]).and_then(Value::as_array).into_iter().flatten().collect();
            let kind = arg_str(list.first().copied().unwrap_or(args), &["TypeName", "SubagentName", "Name", "Agent", "Workflow"]);
            let prompt = if list.is_empty() { arg_str(args, &["Prompt", "Task", "Message", "Instructions"]) } else { list.iter().map(|s| arg_str(s, &["Prompt", "Task"])).collect::<Vec<_>>().join("\n") };
            plain("Agent", json!({ "subagent_type": kind, "prompt": clip(&prompt, 300) }))
        }
        _ => plain(name, args.clone()),
    }
}

fn lines_only(s: &str) -> String {
    "~\n".repeat(s.lines().count().min(100_000))
}

/// Long strings cut, long lists shortened: what the journal keeps of an input it does not know.
fn clip_strings(v: &Value, depth: u32) -> Value {
    match v {
        Value::String(s) => Value::String(clip(s, 300)),
        Value::Array(a) if depth < 6 => Value::Array(a.iter().take(50).map(|x| clip_strings(x, depth + 1)).collect()),
        Value::Object(o) if depth < 6 => Value::Object(o.iter().take(100).map(|(k, x)| (clip(k, 80), clip_strings(x, depth + 1))).collect()),
        Value::Array(_) | Value::Object(_) => Value::Null,
        other => other.clone(),
    }
}

/// What the journal keeps of a tool input: enough for the turn's risk signals (paths, line counts, the command, the
/// flags of a consult), never the content written.
fn slim(tool: &str, input: &Value) -> Value {
    let lines = |k: &str| lines_only(input[k].as_str().unwrap_or(""));
    match tool {
        "Write" => json!({ "file_path": input["file_path"], "content": lines("content") }),
        "Edit" => json!({ "file_path": input["file_path"], "old_string": lines("old_string"), "new_string": lines("new_string") }),
        "MultiEdit" => {
            let edits: Vec<Value> = input["edits"]
                .as_array()
                .into_iter()
                .flatten()
                .take(500)
                .map(|e| json!({ "old_string": lines_only(e["old_string"].as_str().unwrap_or("")), "new_string": lines_only(e["new_string"].as_str().unwrap_or("")) }))
                .collect();
            json!({ "file_path": input["file_path"], "edits": edits })
        }
        "NotebookEdit" => json!({ "notebook_path": input["notebook_path"], "new_source": lines("new_source") }),
        "Bash" | "PowerShell" => json!({ "command": clip(input["command"].as_str().unwrap_or(""), NOTE_CHARS) }),
        _ => clip_strings(input, 0),
    }
}

// ───────────────────────────── for the agent scan (indicator) ─────────────────────────────

/// The mode line of an Antigravity pane, from the journal of the conversation it is in. `None` = the pane is not in
/// the mode. Before the first hook call the turn is empty (the line shows the level only).
pub fn pane_si(base: &Path, pane: &str) -> Option<si_mode::SiInfo> {
    if !si_mode::valid_pane_id(pane) {
        return None;
    }
    let dir = state_dir(base);
    let mut turn = si_mode::Turn::default();
    let conv = std::fs::read_to_string(dir.join(format!("pane-{pane}.json")))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|p| p["conversation"].as_str().filter(|c| valid_id(c)).map(str::to_string));
    if let Some(text) = conv.as_deref().and_then(|c| read_tail(&dir.join(format!("{c}.jsonl")), TAIL_BYTES)) {
        turn.feed_text(&text);
    }
    // The conversation is the session: what the hook let go in another one is not this one's state.
    si_mode::pane_info(base, pane, conv.as_deref(), &turn)
}

// ───────────────────────────── the plugin (opt-in, reversible) ─────────────────────────────

/// Folder name of the plugin inside `<config home>\.gemini\config\plugins\`.
pub const PLUGIN_NAME: &str = "orchestra";
/// Written next to the plugin's files: proof that Orchestra made the folder, which parent folders it had to create
/// (so that removing leaves the config exactly as it was) and, since version 2, the SHA-256 of every file it wrote (so
/// that an edit the user made is never overwritten or deleted without asking).
const RECORD: &str = ".orchestra-install.json";
const RECORD_VERSION: u64 = 2;
/// SHA-256 of the files of the one plugin version shipped before records had hashes (version 1, a654d89): a file of an
/// install with such a record is the user's edit only if it is none of these and not what this version writes. Keep
/// them when the plugin changes.
const SHIPPED_V1: &[(&str, &str)] = &[
    ("plugin.json", "646afb3c83e9c607a65392ac5a17735ba9d40c3cf6c335c1ae6370b9d79a8ee2"),
    ("hooks.json", "2d23cad6aea7786823d4e625bbd06ef5539e0c80419fa23b4d29c59f572235f0"),
    ("hook.cmd", "da4fcd29aa2f02a90466dc9a19954fe1463031c6a36f8632a017d685949f0d65"),
];
/// Suffix of the temporary copy a file is written to before it replaces the real one.
const TMP_SUFFIX: &str = ".orchestra-tmp";
/// A plugin file bigger than this is not read to compare it: it cannot be ours, so it counts as edited.
const FILE_MAX: u64 = 1024 * 1024;

const PLUGIN_JSON: &str = include_str!("../agy-plugin/plugin.json");
const HOOKS_JSON: &str = include_str!("../agy-plugin/hooks.json");
const HOOK_CMD: &str = include_str!("../agy-plugin/hook.cmd");

/// The plugin's files as they are written: (name, text). LF in the JSON files and CRLF in the batch file, whatever
/// line endings the checkout had.
pub fn plugin_files() -> Vec<(&'static str, String)> {
    let lf = |s: &str| s.replace("\r\n", "\n");
    vec![("plugin.json", lf(PLUGIN_JSON)), ("hooks.json", lf(HOOKS_JSON)), ("hook.cmd", lf(HOOK_CMD).replace('\n', "\r\n"))]
}

pub fn plugin_dir(gemini: &Path) -> PathBuf {
    gemini.join("config").join("plugins").join(PLUGIN_NAME)
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginStatus {
    /// "absent" | "current" | "outdated" (ours, untouched, but not what this version writes) | "modified" (ours, and
    /// the user edited some of its files: see `modified`) | "incomplete" (an install that was interrupted: only files
    /// byte-identical to ours, no record) | "foreign" (a folder with that name that Orchestra did not write: never
    /// touched) | "unavailable" (not an Antigravity config home yet).
    pub state: String,
    /// The plugin folder: where the files are, or would be, written.
    pub dir: String,
    /// The files an install writes there.
    pub files: Vec<String>,
    /// Plugin files the user changed after Orchestra wrote them. Update and Remove keep a copy of them first, and only
    /// when asked to (`confirm_edits`).
    pub modified: Vec<String>,
    /// Where the copies of the edited files went, when this answer comes from an update or removal that made them.
    pub backup: Option<String>,
}

fn is_real_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).map(|m| m.is_dir()).unwrap_or(false)
}

fn exists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn read_record(dir: &Path) -> Value {
    std::fs::read_to_string(dir.join(RECORD)).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or(Value::Null)
}

/// Plugin files the user edited: present, and neither what the install recorded (its hash) nor what this version
/// writes. A record without hashes (written before version 2) knows the files of the one version shipped before it
/// ([`SHIPPED_V1`]). A missing file holds nothing to lose; anything that is not a plain file, or is too big to be ours,
/// counts as edited (never overwritten or deleted without asking).
fn edited_files(dir: &Path) -> Vec<String> {
    edited_against(dir, &plugin_files(), SHIPPED_V1)
}

/// [`edited_files`] against a given bundle and version-1 table (tests use another bundle).
fn edited_against(dir: &Path, bundle: &[(&'static str, String)], shipped_v1: &[(&str, &str)]) -> Vec<String> {
    let record = read_record(dir);
    let hashes = record["files"].as_object();
    bundle
        .iter()
        .map(|(name, text)| (*name, text))
        .filter_map(|(name, text)| {
            let f = dir.join(name);
            let meta = std::fs::symlink_metadata(&f).ok()?;
            if !meta.is_file() || meta.len() > FILE_MAX {
                return Some(name.to_string());
            }
            let bytes = std::fs::read(&f).ok()?;
            if bytes == text.as_bytes() {
                return None;
            }
            let hash = sha256_hex(&bytes);
            let recorded = match hashes {
                Some(h) => h.get(name).and_then(Value::as_str) == Some(hash.as_str()),
                None => shipped_v1.iter().any(|(n, h)| *n == name && *h == hash),
            };
            (!recorded).then(|| name.to_string())
        })
        .collect()
}

/// A folder without a record that holds only plugin files byte-identical to this version's, temporary copies of ours,
/// or nothing at all: an install interrupted before its record was in place (by this Orchestra right after it made the
/// folder, or by an older one that wrote the record last). Nothing in it can be the user's.
fn interrupted_install(dir: &Path) -> bool {
    let files = plugin_files();
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        // A temporary copy of ours that an interruption left behind.
        if name.strip_suffix(TMP_SUFFIX).is_some_and(|n| n == RECORD || files.iter().any(|(f, _)| *f == n)) {
            continue;
        }
        let Some((_, text)) = files.iter().find(|(n, _)| *n == name) else { return false };
        if !e.file_type().is_ok_and(|t| t.is_file()) || std::fs::read(e.path()).ok().as_deref() != Some(text.as_bytes()) {
            return false;
        }
    }
    true
}

fn state_of(gemini: &Path) -> (&'static str, Vec<String>) {
    if !gemini.join("antigravity-cli").is_dir() {
        return ("unavailable", vec![]);
    }
    let config = gemini.join("config");
    let plugins = config.join("plugins");
    // A link in the way would make us write somewhere else: left alone.
    if (exists(&config) && !is_real_dir(&config)) || (exists(&plugins) && !is_real_dir(&plugins)) {
        return ("foreign", vec![]);
    }
    let dir = plugin_dir(gemini);
    if !exists(&dir) {
        return ("absent", vec![]);
    }
    if !is_real_dir(&dir) {
        return ("foreign", vec![]);
    }
    if !dir.join(RECORD).is_file() {
        return (if interrupted_install(&dir) { "incomplete" } else { "foreign" }, vec![]);
    }
    let edited = edited_files(&dir);
    if !edited.is_empty() {
        return ("modified", edited);
    }
    // Recorded, but a file is missing (an install interrupted after its record): agy would not load it as it is.
    if plugin_files().iter().any(|(name, _)| !exists(&dir.join(name))) {
        return ("incomplete", vec![]);
    }
    let same = plugin_files().iter().all(|(name, text)| std::fs::read(dir.join(name)).is_ok_and(|b| b == text.as_bytes()));
    (if same { "current" } else { "outdated" }, vec![])
}

/// `gemini` = the `.gemini` folder of the account.
pub fn status(gemini: &Path) -> PluginStatus {
    let mut files: Vec<String> = plugin_files().iter().map(|(n, _)| n.to_string()).collect();
    files.push(RECORD.to_string());
    let (state, modified) = state_of(gemini);
    PluginStatus { state: state.to_string(), dir: plugin_dir(gemini).to_string_lossy().into_owned(), files, modified, backup: None }
}

fn recorded_dirs(dir: &Path) -> Vec<String> {
    read_record(dir)["created"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

const ERR_UNAVAILABLE: &str = "Antigravity has not been opened with this account yet";
const ERR_FOREIGN: &str = "There is already a plugin folder named \"orchestra\" that Orchestra did not write; it was left alone";
const ERR_EDITED: &str = "These plugin files were edited after Orchestra wrote them, and nothing was changed";

/// Copies the edited files to a new folder under `backups` (Orchestra's data folder, never agy's plugins folder, where
/// a copy could load as a second plugin). Returns that folder.
fn back_up(dir: &Path, edited: &[String], backups: &Path) -> Result<PathBuf, String> {
    let stamp: String = iso_of(now_secs()).chars().filter(char::is_ascii_digit).collect();
    let mut dest = backups.join(&stamp);
    let mut n = 2;
    while exists(&dest) {
        dest = backups.join(format!("{stamp}-{n}"));
        n += 1;
    }
    std::fs::create_dir_all(&dest).map_err(|e| format!("could not keep a copy of your edits: {e}"))?;
    for name in edited {
        std::fs::copy(dir.join(name), dest.join(name)).map_err(|e| format!("could not keep a copy of {name}: {e}"))?;
    }
    Ok(dest)
}

/// Refuses to touch edited files unless asked to; when asked, copies them first.
fn guard_edits(dir: &Path, edited: &[String], backups: &Path, confirm_edits: bool) -> Result<Option<PathBuf>, String> {
    if edited.is_empty() {
        return Ok(None);
    }
    if !confirm_edits {
        return Err(format!("{ERR_EDITED}: {}", edited.join(", ")));
    }
    // Only a file can be copied (and replaced): anything else in its place is for the user to move.
    if let Some(odd) = edited.iter().find(|n| !std::fs::symlink_metadata(dir.join(n.as_str())).is_ok_and(|m| m.is_file())) {
        return Err(format!("{} is not a file; move it out of {} first", odd, dir.display()));
    }
    back_up(dir, edited, backups).map(Some)
}

fn record_json(created: &[String]) -> String {
    let files: serde_json::Map<String, Value> = plugin_files().into_iter().map(|(n, t)| (n.to_string(), Value::String(sha256_hex(t.as_bytes())))).collect();
    let record = json!({
        "by": "Orchestra",
        "note": "Written by Orchestra (Settings > Add-ons > Antigravity hooks). Remove the plugin there, or delete this folder.",
        "version": RECORD_VERSION,
        "created": created,
        "files": files,
    });
    format!("{record:#}\n")
}

/// Writes `bytes` next to `f` and renames it over `f`: a file is either the old one or the new one, never half.
fn write_replace(f: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = f.with_file_name(format!("{name}{TMP_SUFFIX}"));
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, f).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Temporary copies of our files that an interrupted write left in the plugin folder.
fn clear_tmp(dir: &Path) {
    for name in plugin_files().iter().map(|(n, _)| *n).chain([RECORD]) {
        let _ = std::fs::remove_file(dir.join(format!("{name}{TMP_SUFFIX}")));
    }
}

/// Writes the plugin folder (or brings an outdated one up to date). Nothing outside that folder is edited, except the
/// copies of edited files that go to `backups` (Orchestra's data folder). Files the user edited are only replaced with
/// `confirm_edits`, after a copy.
///
/// Order, so that an interruption at any point leaves a folder that is still ours and that the next install finishes:
/// a folder without a record gets its record first (with the hashes of what is about to be written); then the files,
/// one at a time, `plugin.json` (what makes agy load it) last; an existing record is replaced last, so that until then
/// a file is either the one it recorded or this version's, and neither counts as an edit.
pub fn install(gemini: &Path, backups: &Path, confirm_edits: bool) -> Result<PluginStatus, String> {
    let (state, edited) = state_of(gemini);
    match state {
        "unavailable" => return Err(ERR_UNAVAILABLE.into()),
        "foreign" => return Err(ERR_FOREIGN.into()),
        _ => {}
    }
    let dir = plugin_dir(gemini);
    let backup = guard_edits(&dir, &edited, backups, confirm_edits)?;
    let kept = |e: String| match &backup {
        Some(b) => format!("{e} (your edited files were copied to {} first)", b.display()),
        None => e,
    };
    let had_record = dir.join(RECORD).is_file();
    let mut created = recorded_dirs(&dir);
    for rel in ["config", "config/plugins"] {
        let p = gemini.join(rel);
        if !exists(&p) {
            std::fs::create_dir(&p).map_err(|e| e.to_string())?;
            created.push(rel.to_string());
        }
    }
    created.sort();
    created.dedup();
    let record = record_json(&created);
    if !exists(&dir) {
        std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    }
    clear_tmp(&dir);
    if !had_record {
        write_replace(&dir.join(RECORD), record.as_bytes()).map_err(kept)?;
    }
    let mut files = plugin_files();
    files.sort_by_key(|(n, _)| *n == "plugin.json");
    for (name, text) in files {
        write_replace(&dir.join(name), text.as_bytes()).map_err(kept)?;
    }
    if had_record {
        write_replace(&dir.join(RECORD), record.as_bytes()).map_err(kept)?;
    }
    Ok(PluginStatus { backup: backup.map(|b| b.to_string_lossy().into_owned()), ..status(gemini) })
}

/// Deletes what [`install`] wrote: the plugin's files, its folder, and the parent folders the install had to create
/// (only when they are empty). Anything else in the config is left as it is. Files the user edited are only deleted
/// with `confirm_edits`, after a copy to `backups`.
pub fn remove(gemini: &Path, backups: &Path, confirm_edits: bool) -> Result<PluginStatus, String> {
    let (state, edited) = state_of(gemini);
    match state {
        "foreign" => return Err(ERR_FOREIGN.into()),
        "absent" | "unavailable" => return Ok(status(gemini)),
        _ => {}
    }
    let dir = plugin_dir(gemini);
    let backup = guard_edits(&dir, &edited, backups, confirm_edits)?;
    let created = recorded_dirs(&dir);
    clear_tmp(&dir);
    for name in plugin_files().iter().map(|(n, _)| *n).chain([RECORD]) {
        match std::fs::remove_file(dir.join(name)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(match &backup {
                    Some(b) => format!("{e} (your edited files were copied to {} first)", b.display()),
                    None => e.to_string(),
                })
            }
        }
    }
    // `remove_dir` only removes an empty folder: a file the user added keeps the folder.
    let _ = std::fs::remove_dir(&dir);
    for rel in ["config/plugins", "config"] {
        if created.iter().any(|c| c == rel) {
            let _ = std::fs::remove_dir(gemini.join(rel));
        }
    }
    // agy makes an (empty) data folder per plugin the first time it loads it.
    let _ = std::fs::remove_dir(gemini.join("antigravity-cli").join("plugin_data").join(PLUGIN_NAME));
    Ok(PluginStatus { backup: backup.map(|b| b.to_string_lossy().into_owned()), ..status(gemini) })
}

/// The `.gemini` folder of a saved Antigravity account, looked up in the saved state: the UI names an account, never
/// a path. Default account: its folder IS `~\.gemini`; the others are a whole user profile with `.gemini` inside.
pub(crate) fn gemini_dir_of(state_json: &str, account: &str) -> Option<PathBuf> {
    let v: Value = serde_json::from_str(state_json).ok()?;
    let a = v["accounts"].as_array()?.iter().find(|a| a["id"].as_str() == Some(account) && a["provider"].as_str() == Some("antigravity"))?;
    let dir = PathBuf::from(a["dir"].as_str()?.trim());
    if !dir.is_absolute() {
        return None;
    }
    Some(if a["isDefault"].as_bool() == Some(true) { dir } else { dir.join(".gemini") })
}

/// The variables Orchestra sets on an Antigravity pane so that the plugin answers there (and only there).
pub fn pane_env(exe: &Path, data: &Path) -> HashMap<String, String> {
    // A trailing backslash would escape the closing quote of `"%ORCHESTRA_AGENT_HOOK_DIR%"` in hook.cmd.
    let dir = data.to_string_lossy().trim_end_matches(['\\', '/']).to_string();
    HashMap::from([(MARKER_ENV.to_string(), KIND.to_string()), (EXE_ENV.to_string(), exe.to_string_lossy().into_owned()), (DIR_ENV.to_string(), dir)])
}

fn account_gemini(app: &tauri::AppHandle, account: &str) -> Result<PathBuf, String> {
    let state = std::fs::read_to_string(crate::store::state_path(app)?).map_err(|e| e.to_string())?;
    gemini_dir_of(&state, account).ok_or_else(|| "That is not a saved Antigravity account".to_string())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HooksInfo {
    /// Added to the environment of every Antigravity pane.
    pub env: HashMap<String, String>,
    pub caps: Caps,
}

/// What the UI needs once: the pane variables and what is supported.
#[tauri::command]
pub fn agy_hooks_info(app: tauri::AppHandle) -> Result<HooksInfo, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(HooksInfo { env: pane_env(&exe, &crate::store::base_dir(&app)?), caps: caps() })
}

#[tauri::command]
pub fn agy_hooks_status(app: tauri::AppHandle, account: String) -> Result<PluginStatus, String> {
    Ok(status(&account_gemini(&app, &account)?))
}

/// Where the copies of an account's edited plugin files go: `<data>\agy-plugin-backups\<account id>\<UTC stamp>\`.
fn backups_of(app: &tauri::AppHandle, account: &str) -> Result<PathBuf, String> {
    let safe: String = account.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).take(64).collect();
    Ok(crate::store::base_dir(app)?.join("agy-plugin-backups").join(if safe.is_empty() { "account".into() } else { safe }))
}

/// `confirm_edits`: the user agreed to replace the plugin files they edited (a copy is kept first).
#[tauri::command]
pub fn agy_hooks_install(app: tauri::AppHandle, account: String, confirm_edits: Option<bool>) -> Result<PluginStatus, String> {
    install(&account_gemini(&app, &account)?, &backups_of(&app, &account)?, confirm_edits.unwrap_or(false))
}

/// `confirm_edits`: the user agreed to delete the plugin files they edited (a copy is kept first).
#[tauri::command]
pub fn agy_hooks_remove(app: tauri::AppHandle, account: String, confirm_edits: Option<bool>) -> Result<PluginStatus, String> {
    remove(&account_gemini(&app, &account)?, &backups_of(&app, &account)?, confirm_edits.unwrap_or(false))
}

#[cfg(test)]
#[path = "hooks_agy_tests.rs"]
mod tests;
