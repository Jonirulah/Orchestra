//! Read-only viewer of a subagent's transcript (`<session>/subagents/agent-<id>.jsonl`).
//!
//! - The UI only sends ids (pane + subagent id); this module derives the path from the agent that `agents.rs`
//!   is already tracking (`track`), validates the ids and checks with `canonicalize` that the file stays inside `projects/`.
//! - It is read incrementally by byte offset (never the whole file): the first call returns only
//!   the tail (~100 events) and later ones what was appended since `next_offset`. A half-written line is left for the
//!   next call (the offset never moves past the last complete line).
//! - Raw JSON lines are never returned: only `SubEvent` (type, trimmed text, tool, summary, date).

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;

/// Max bytes read per call.
pub const CHUNK_BYTES: u64 = 256 * 1024;
/// Max events per incremental call.
pub const MAX_EVENTS: usize = 200;
/// Events returned by the first call (the end of the conversation).
pub const FIRST_EVENTS: usize = 100;
const TEXT_MAX: usize = 2000;
const PROMPT_MAX: usize = 4000;
const SUMMARY_MAX: usize = 120;
const HEAD_BYTES: u64 = 64 * 1024;
/// Same as `agents::SUB_ACTIVE_SECS`: with no writes during this time, the subagent is considered finished.
const DONE_AFTER_SECS: u64 = 25;

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SubEvent {
    /// "prompt" | "text" | "tool" | "result"
    pub kind: String,
    pub text: String,
    pub tool: Option<String>,
    pub summary: Option<String>,
    pub ts: Option<String>,
    /// `tool_use.id` in calls and `tool_use_id` in results (to pair them).
    pub id: Option<String>,
    pub error: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Chunk {
    pub events: Vec<SubEvent>,
    pub next_offset: u64,
    pub done: bool,
    /// Bytes read from disk in this call (to check that reading is incremental).
    #[serde(skip)]
    pub bytes_read: u64,
}

// ---------- ids and paths ----------

/// `[A-Za-z0-9_-]{1,64}`
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub(crate) fn valid_session_id(id: &str) -> bool {
    valid_session(id)
}

fn valid_session(id: &str) -> bool {
    id.len() == 36 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b) || b == b'-')
}

/// Path of the subagent's transcript derived from the tracked session. `Err` if any id is invalid or if the file
/// (when it exists) falls outside `projects/` after resolving symlinks.
pub fn resolve_sub_file(transcript: &Path, session_id: &str, sub_id: &str) -> Result<PathBuf, String> {
    if !valid_id(sub_id) || !valid_session(session_id) {
        return Err("invalid id".into());
    }
    let proj_dir = transcript.parent().ok_or("invalid transcript")?;
    let projects = proj_dir.parent().ok_or("invalid transcript")?;
    let file = proj_dir.join(session_id).join("subagents").join(format!("agent-{sub_id}.jsonl"));
    match std::fs::canonicalize(&file) {
        Ok(real) => {
            let root = std::fs::canonicalize(projects).map_err(|e| e.to_string())?;
            if !real.starts_with(&root) {
                return Err("path outside the projects folder".into());
            }
            Ok(real)
        }
        // Doesn't exist yet (the subagent just started): the path was built only from validated ids.
        Err(_) => Ok(file),
    }
}

// ---------- tracking the agents `agent_scan` sees ----------

static TRACKED: OnceLock<Mutex<HashMap<String, (PathBuf, String)>>> = OnceLock::new();

fn tracked() -> &'static Mutex<HashMap<String, (PathBuf, String)>> {
    TRACKED.get_or_init(Default::default)
}

/// `agents.rs` records here the main transcript of each pane with a Claude agent.
pub(crate) fn track(pane_id: &str, transcript: &Path, session_id: &str) {
    tracked().lock().insert(pane_id.to_string(), (transcript.to_path_buf(), session_id.to_string()));
}

/// (main transcript, session id) of the agent in `pane_id`, if tracked.
pub(crate) fn tracked_pane(pane_id: &str) -> Option<(PathBuf, String)> {
    tracked().lock().get(pane_id).cloned()
}

/// Every tracked (main transcript, session id).
pub(crate) fn tracked_sessions() -> Vec<(PathBuf, String)> {
    tracked().lock().values().cloned().collect()
}

/// Forgets the panes that no longer have an agent.
pub(crate) fn retain_tracked(live: &[String]) {
    tracked().lock().retain(|k, _| live.iter().any(|l| l == k));
}

// ---------- parsing (pure) ----------

/// Trims to `n` characters (with «…»).
pub fn clip(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        format!("{}…", s.chars().take(n).collect::<String>())
    } else {
        s.to_string()
    }
}

fn one_line(s: &str, n: usize) -> String {
    clip(&s.split_whitespace().collect::<Vec<_>>().join(" "), n)
}

fn tool_summary(name: &str, input: &Value) -> String {
    let s = |k: &str| input[k].as_str().unwrap_or("");
    let raw = match name {
        "Bash" | "PowerShell" => s("command").to_string(),
        "Read" | "Write" | "Edit" | "NotebookEdit" | "MultiEdit" => s("file_path").to_string(),
        "Grep" | "Glob" => {
            let p = s("path");
            if p.is_empty() { s("pattern").to_string() } else { format!("{} ({})", s("pattern"), p) }
        }
        "Agent" | "Task" => s("description").to_string(),
        "WebFetch" => s("url").to_string(),
        "WebSearch" => s("query").to_string(),
        _ => input
            .as_object()
            .and_then(|o| o.values().find_map(|v| v.as_str().map(str::to_string)))
            .unwrap_or_default(),
    };
    one_line(&raw, SUMMARY_MAX)
}

/// Text of a `tool_result.content`: a string, or a list of `{type:"text", text}` blocks.
fn result_text(c: &Value) -> String {
    match c {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn ev(kind: &str, text: String, ts: &Option<String>) -> SubEvent {
    SubEvent { kind: kind.into(), text, ts: ts.clone(), ..Default::default() }
}

/// Events from ONE jsonl line. Unknown shapes or broken JSON → nothing.
pub fn parse_line(line: &str) -> Vec<SubEvent> {
    let line = line.trim();
    if line.is_empty() || line.len() as u64 > CHUNK_BYTES {
        return vec![];
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else { return vec![] };
    let ts = v["timestamp"].as_str().map(str::to_string);
    let content = &v["message"]["content"];
    let mut out = Vec::new();
    match v["type"].as_str() {
        Some("assistant") => match content {
            Value::String(s) if !s.trim().is_empty() => out.push(ev("text", clip(s, TEXT_MAX), &ts)),
            Value::Array(blocks) => {
                for b in blocks {
                    match b["type"].as_str() {
                        Some("text") => {
                            let t = b["text"].as_str().unwrap_or("");
                            if !t.trim().is_empty() {
                                out.push(ev("text", clip(t, TEXT_MAX), &ts));
                            }
                        }
                        Some("tool_use") => {
                            let name = b["name"].as_str().unwrap_or("tool");
                            out.push(SubEvent {
                                kind: "tool".into(),
                                tool: Some(clip(name, 64)),
                                summary: Some(tool_summary(name, &b["input"])),
                                id: b["id"].as_str().map(|s| clip(s, 64)),
                                ts: ts.clone(),
                                ..Default::default()
                            });
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        },
        Some("user") => match content {
            Value::String(s) if !s.trim().is_empty() => out.push(ev("prompt", clip(s, PROMPT_MAX), &ts)),
            Value::Array(blocks) => {
                for b in blocks {
                    match b["type"].as_str() {
                        Some("text") => {
                            let t = b["text"].as_str().unwrap_or("");
                            if !t.trim().is_empty() {
                                out.push(ev("prompt", clip(t, PROMPT_MAX), &ts));
                            }
                        }
                        Some("tool_result") => out.push(SubEvent {
                            kind: "result".into(),
                            text: clip(&result_text(&b["content"]), TEXT_MAX),
                            id: b["tool_use_id"].as_str().map(|s| clip(s, 64)),
                            error: b["is_error"].as_bool().unwrap_or(false),
                            ts: ts.clone(),
                            ..Default::default()
                        }),
                        _ => {}
                    }
                }
            }
            _ => {}
        },
        _ => {}
    }
    out
}

/// Events from several complete lines (CRLF tolerated).
pub fn parse_events(text: &str) -> Vec<SubEvent> {
    text.split('\n').flat_map(parse_line).collect()
}

// ---------- incremental reading ----------

fn read_range(f: &mut File, start: u64, len: u64) -> Option<Vec<u8>> {
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::with_capacity(len as usize);
    f.take(len).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// First user event of the file (the prompt the subagent started with), reading only its first line.
fn head_prompt(f: &mut File, file_len: u64, bytes_read: &mut u64) -> Vec<SubEvent> {
    let n = file_len.min(HEAD_BYTES);
    let Some(buf) = read_range(f, 0, n) else { return vec![] };
    *bytes_read += buf.len() as u64;
    let Some(end) = buf.iter().position(|&b| b == b'\n') else { return vec![] };
    parse_line(&String::from_utf8_lossy(&buf[..end]))
        .into_iter()
        .filter(|e| e.kind == "prompt")
        .collect()
}

/// Reads what's new in `path`. `after = None` (or an offset larger than the file, e.g. if it was rewritten): initial load
/// with the end of the file. `Some(off)`: only from `off`. Missing file → empty.
pub fn read_chunk(path: &Path, after: Option<u64>) -> Chunk {
    let mut chunk = Chunk { next_offset: after.unwrap_or(0), ..Default::default() };
    let Ok(mut f) = File::open(path) else { return chunk };
    let Ok(len) = f.metadata().map(|m| m.len()) else { return chunk };
    match after {
        Some(off) if off <= len => incremental(&mut f, off, len, &mut chunk),
        _ => tail_first(&mut f, len, &mut chunk),
    }
    chunk
}

fn tail_first(f: &mut File, len: u64, chunk: &mut Chunk) {
    chunk.next_offset = 0;
    if len == 0 {
        return;
    }
    let mut start = len.saturating_sub(CHUNK_BYTES);
    let Some(mut buf) = read_range(f, start, len - start) else { return };
    chunk.bytes_read += buf.len() as u64;
    if start > 0 {
        // The first line is cut: it's discarded.
        match buf.iter().position(|&b| b == b'\n') {
            Some(i) => {
                buf.drain(..=i);
                start += i as u64 + 1;
            }
            None => {
                chunk.next_offset = len; // a single gigantic line: skipped
                return;
            }
        }
    }
    let cut = buf.iter().rposition(|&b| b == b'\n').map(|i| i + 1).unwrap_or(0);
    chunk.next_offset = start + cut as u64;
    let mut events = parse_events(&String::from_utf8_lossy(&buf[..cut]));
    if events.len() > FIRST_EVENTS {
        events.drain(..events.len() - FIRST_EVENTS);
    }
    if start > 0 && events.first().map(|e| e.kind.as_str()) != Some("prompt") {
        let mut head = head_prompt(f, len, &mut chunk.bytes_read);
        head.append(&mut events);
        events = head;
    }
    chunk.events = events;
    chunk.done = false;
}

fn incremental(f: &mut File, off: u64, len: u64, chunk: &mut Chunk) {
    chunk.next_offset = off;
    if off == len {
        return;
    }
    let want = (len - off).min(CHUNK_BYTES);
    let Some(buf) = read_range(f, off, want) else { return };
    chunk.bytes_read += buf.len() as u64;
    let Some(last_nl) = buf.iter().rposition(|&b| b == b'\n') else {
        // No newline: half-written line (retried), unless it already fills the whole cap (skipped).
        if want == CHUNK_BYTES {
            chunk.next_offset = off + want;
        }
        return;
    };
    let mut pos = 0usize;
    while pos <= last_nl {
        let end = pos + buf[pos..].iter().position(|&b| b == b'\n').unwrap_or(0);
        chunk.events.extend(parse_line(&String::from_utf8_lossy(&buf[pos..end])));
        pos = end + 1;
        chunk.next_offset = off + pos as u64;
        if chunk.events.len() >= MAX_EVENTS {
            break;
        }
    }
}

// ---------- command ----------

fn age_secs(p: &Path) -> Option<u64> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(|e| e.as_secs())
}

fn transcript_for(pane_id: &str, sub_id: &str, after: Option<u64>) -> Result<Chunk, String> {
    let (tp, sid) = tracked().lock().get(pane_id).cloned().ok_or("no agent in that pane")?;
    let file = resolve_sub_file(&tp, &sid, sub_id)?;
    let mut chunk = read_chunk(&file, after);
    chunk.done = age_secs(&file).is_some_and(|a| a >= DONE_AFTER_SECS);
    Ok(chunk)
}

/// New events of subagent `subagent_id` of the agent running in `pane_id`. Read-only.
#[tauri::command]
pub async fn agent_transcript(pane_id: String, subagent_id: String, after_offset: Option<u64>) -> Result<Chunk, String> {
    tauri::async_runtime::spawn_blocking(move || transcript_for(&pane_id, &subagent_id, after_offset))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn l(v: Value) -> String {
        v.to_string()
    }
    fn asst(blocks: Value) -> String {
        l(json!({"type":"assistant","timestamp":"2026-01-01T00:00:00Z","message":{"role":"assistant","content":blocks}}))
    }
    fn user(c: Value) -> String {
        l(json!({"type":"user","message":{"role":"user","content":c}}))
    }
    const SID: &str = "0b1f6c1e-2a3d-4e5f-8a9b-0c1d2e3f4a5b";

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("orch-subtr-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn assistant_text_and_tools() {
        let e = parse_line(&asst(json!([
            {"type":"thinking","thinking":"x"},
            {"type":"text","text":"Let me look"},
            {"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cargo   test\n --release"}},
            {"type":"tool_use","id":"t2","name":"Read","input":{"file_path":"C:/a/b.rs"}},
            {"type":"tool_use","id":"t3","name":"Grep","input":{"pattern":"foo"}},
            {"type":"tool_use","id":"t4","name":"Odd","input":{"n":1,"q":"hello"}}
        ])));
        assert_eq!(e.len(), 5);
        assert_eq!(e[0].kind, "text");
        assert_eq!(e[1].tool.as_deref(), Some("Bash"));
        assert_eq!(e[1].summary.as_deref(), Some("cargo test --release"));
        assert_eq!(e[1].id.as_deref(), Some("t1"));
        assert_eq!(e[2].summary.as_deref(), Some("C:/a/b.rs"));
        assert_eq!(e[3].summary.as_deref(), Some("foo"));
        assert_eq!(e[4].summary.as_deref(), Some("hello"));
        assert_eq!(e[0].ts.as_deref(), Some("2026-01-01T00:00:00Z"));
    }

    #[test]
    fn results_as_string_and_as_list() {
        let a = parse_line(&user(json!([{"type":"tool_result","tool_use_id":"t1","content":"ok"}])));
        assert_eq!((a[0].kind.as_str(), a[0].text.as_str(), a[0].id.as_deref()), ("result", "ok", Some("t1")));
        let b = parse_line(&user(json!([{"type":"tool_result","tool_use_id":"t2","is_error":true,
            "content":[{"type":"text","text":"one"},{"type":"image"},{"type":"text","text":"two"}]}])));
        assert_eq!(b[0].text, "one\ntwo");
        assert!(b[0].error);
    }

    #[test]
    fn prompt_as_string_and_as_list() {
        assert_eq!(parse_line(&user(json!("do this")))[0].kind, "prompt");
        assert_eq!(parse_line(&user(json!([{"type":"text","text":"and this"}])))[0].text, "and this");
    }

    #[test]
    fn unknown_shapes_are_ignored() {
        for s in ["", "   ", "no es json", "{\"type\":\"summary\"}", "{\"type\":\"user\"}", "[1,2]",
                  &asst(json!(42)), &asst(json!([{"type":"image"}, 7, null])), &user(json!({"a":1}))] {
            assert!(parse_line(s).is_empty(), "{s}");
        }
    }

    #[test]
    fn huge_fields_are_trimmed() {
        let big = "x".repeat(50_000);
        let e = parse_line(&asst(json!([{"type":"text","text":big}])));
        assert!(e[0].text.chars().count() <= TEXT_MAX + 1 && e[0].text.ends_with('…'));
        let r = parse_line(&user(json!([{"type":"tool_result","tool_use_id":"t","content":"y".repeat(50_000)}])));
        assert!(r[0].text.chars().count() <= TEXT_MAX + 1);
        // A line larger than the read cap isn't parsed.
        let huge = asst(json!([{"type":"text","text":"z".repeat(CHUNK_BYTES as usize + 10)}]));
        assert!(parse_line(&huge).is_empty());
    }

    #[test]
    fn crlf_and_html_text_is_kept_as_text() {
        let t = format!("{}\r\n{}\r\n", asst(json!([{"type":"text","text":"<b>hello</b> **x**"}])), user(json!("p")));
        let e = parse_events(&t);
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].text, "<b>hello</b> **x**"); // untouched: the UI renders it as text
    }

    #[test]
    fn half_line_is_held_back_and_not_duplicated() {
        let d = tmp("partial");
        let p = d.join("a.jsonl");
        let l1 = user(json!("one"));
        let l2 = asst(json!([{"type":"text","text":"two"}]));
        // First line complete + half of the second.
        let half = &l2[..l2.len() / 2];
        std::fs::write(&p, format!("{l1}\n{half}")).unwrap();
        let c1 = read_chunk(&p, None);
        assert_eq!(c1.events.len(), 1);
        assert_eq!(c1.next_offset, l1.len() as u64 + 1);
        // Same situation in incremental mode: nothing new and the offset doesn't move.
        let c2 = read_chunk(&p, Some(c1.next_offset));
        assert!(c2.events.is_empty());
        assert_eq!(c2.next_offset, c1.next_offset);
        // The line gets completed.
        std::fs::write(&p, format!("{l1}\n{l2}\n")).unwrap();
        let c3 = read_chunk(&p, Some(c2.next_offset));
        assert_eq!(c3.events.len(), 1);
        assert_eq!(c3.events[0].text, "two");
        let c4 = read_chunk(&p, Some(c3.next_offset));
        assert!(c4.events.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn incremental_reads_only_what_was_appended() {
        let d = tmp("incr");
        let p = d.join("a.jsonl");
        let mut body = String::new();
        for i in 0..400 {
            body += &asst(json!([{"type":"text","text":format!("message {i} {}", "r".repeat(300))}]));
            body.push('\n');
        }
        std::fs::write(&p, &body).unwrap();
        let c1 = read_chunk(&p, None);
        assert_eq!(c1.events.len(), FIRST_EVENTS);
        assert!(c1.events.last().unwrap().text.starts_with("message 399"));
        assert!(c1.bytes_read <= CHUNK_BYTES + HEAD_BYTES);
        assert_eq!(c1.next_offset, body.len() as u64);
        let extra = format!("{}\n", asst(json!([{"type":"text","text":"new"}])));
        std::fs::write(&p, format!("{body}{extra}")).unwrap();
        let c2 = read_chunk(&p, Some(c1.next_offset));
        assert_eq!(c2.events.len(), 1);
        assert_eq!(c2.bytes_read, extra.len() as u64, "must not re-read what was already seen");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn event_and_byte_caps_per_call() {
        let d = tmp("cap");
        let p = d.join("a.jsonl");
        let mut body = String::new();
        for i in 0..500 {
            body += &asst(json!([{"type":"text","text":format!("m{i}")}]));
            body.push('\n');
        }
        std::fs::write(&p, &body).unwrap();
        let c = read_chunk(&p, Some(0));
        assert_eq!(c.events.len(), MAX_EVENTS);
        assert_eq!(c.events[199].text, "m199");
        let c2 = read_chunk(&p, Some(c.next_offset));
        assert_eq!(c2.events[0].text, "m200");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn initial_load_includes_the_opening_prompt() {
        let d = tmp("head");
        let p = d.join("a.jsonl");
        let mut body = format!("{}\n", user(json!("INITIAL PROMPT")));
        for i in 0..2000 {
            body += &asst(json!([{"type":"text","text":format!("m{i} {}", "q".repeat(200))}]));
            body.push('\n');
        }
        std::fs::write(&p, &body).unwrap();
        let c = read_chunk(&p, None);
        assert_eq!(c.events[0].text, "INITIAL PROMPT");
        assert_eq!(c.events.len(), FIRST_EVENTS + 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn missing_or_rewritten_file() {
        let d = tmp("none");
        let c = read_chunk(&d.join("missing.jsonl"), None);
        assert!(c.events.is_empty() && c.next_offset == 0);
        let p = d.join("a.jsonl");
        std::fs::write(&p, format!("{}\n", user(json!("hello")))).unwrap();
        // Offset larger than the file (it was rewritten): loads the tail again.
        let c = read_chunk(&p, Some(99_999));
        assert_eq!(c.events.len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn valid_ids_and_paths() {
        assert!(valid_id("a1b2C3_-x"));
        for bad in ["", "..", "../x", "a/b", "a\\b", "a b", "a.b", &"x".repeat(65), "é"] {
            assert!(!valid_id(bad), "{bad}");
        }
        let d = tmp("res");
        let proj = d.join("projects").join("C--demo");
        std::fs::create_dir_all(proj.join(SID).join("subagents")).unwrap();
        let tp = proj.join(format!("{SID}.jsonl"));
        std::fs::write(&tp, "").unwrap();
        // Doesn't exist yet: the path is built.
        assert!(resolve_sub_file(&tp, SID, "abc123").unwrap().ends_with("agent-abc123.jsonl"));
        assert!(resolve_sub_file(&tp, SID, "..").is_err());
        assert!(resolve_sub_file(&tp, SID, "../../x").is_err());
        assert!(resolve_sub_file(&tp, "..\\..", "abc").is_err());
        assert!(resolve_sub_file(&tp, SID, "a/b").is_err());
        // Exists: accepted.
        std::fs::write(proj.join(SID).join("subagents").join("agent-abc123.jsonl"), "x").unwrap();
        assert!(resolve_sub_file(&tp, SID, "abc123").is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_link_that_leaves_projects_is_rejected() {
        let d = tmp("link");
        let proj = d.join("projects").join("C--demo");
        std::fs::create_dir_all(proj.join(SID)).unwrap();
        let outside = d.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("agent-evil.jsonl"), "x").unwrap();
        let link = proj.join(SID).join("subagents");
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_dir(&outside, &link).or_else(|_| {
            // Without the symlink privilege: a «junction» needs no special permissions.
            std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&link)
                .arg(&outside)
                .output()
                .map(|_| ())
        });
        #[cfg(not(windows))]
        let made = std::os::unix::fs::symlink(&outside, &link);
        if made.is_err() || !link.exists() {
            eprintln!("SKIP: could not create the link");
            return;
        }
        let tp = proj.join(format!("{SID}.jsonl"));
        assert!(resolve_sub_file(&tp, SID, "evil").is_err(), "the link takes the file out of projects/");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_command_requires_a_tracked_agent() {
        assert!(transcript_for("does-not-exist", "abc", None).is_err());
        let d = tmp("cmd");
        let proj = d.join("projects").join("C--demo");
        let sub = proj.join(SID).join("subagents");
        std::fs::create_dir_all(&sub).unwrap();
        let tp = proj.join(format!("{SID}.jsonl"));
        std::fs::write(&tp, "").unwrap();
        track("pane-test", &tp, SID);
        let c = transcript_for("pane-test", "zz1", None).unwrap(); // doesn't exist yet
        assert!(c.events.is_empty() && !c.done);
        std::fs::write(sub.join("agent-zz1.jsonl"), format!("{}\n", user(json!("hello")))).unwrap();
        let c = transcript_for("pane-test", "zz1", None).unwrap();
        assert_eq!(c.events.len(), 1);
        assert!(transcript_for("pane-test", "../zz1", None).is_err());
        retain_tracked(&[]);
        assert!(transcript_for("pane-test", "zz1", None).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
