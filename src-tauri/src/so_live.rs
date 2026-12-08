//! Read-only viewer of a Second Opinion consult while it runs.
//!
//! The addon's server appends one JSON line per event to `<data>/live/<session id | pid-N>/<callMs>-<alias>.jsonl`
//! (`addons/second-opinion/live.mjs`). This module lists those files for one calling session and reads one of them
//! incrementally by byte offset, like `subtranscript.rs` does for subagents.
//! - The UI sends a session id (UUID) or `pid-<n>` and a bare file name; both are validated and the file must stay inside
//!   `<data>/live/<id>/` after resolving links. Nothing else can be read.
//! - Raw lines are never returned: only `LiveEvent` with known keys and clipped strings.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

/// Max bytes read per call.
const CHUNK_BYTES: u64 = 256 * 1024;
/// Bytes from the end of a file looked at to know if it already has its `end` event.
const TAIL_BYTES: u64 = 4096;
/// A file without its `end` event and without writes for this long is taken as finished (the server was killed).
pub const STALE_SECS: u64 = 15 * 60;
/// Files listed per session (the newest ones).
const MAX_FILES: usize = 40;
const TEXT_MAX: usize = 4000;
const ANSWER_MAX: usize = 200_000;

// ---------- ids and paths ----------

/// A Claude session UUID or `pid-<1..10 digits>`.
pub fn valid_key(id: &str) -> bool {
    crate::agents::is_session_id(id) || id.strip_prefix("pid-").is_some_and(|n| !n.is_empty() && n.len() <= 10 && n.bytes().all(|b| b.is_ascii_digit()))
}

/// `<callMs>-<alias>.jsonl` with alias `[A-Za-z0-9_.-]{1,60}`. Returns (callMs, alias).
pub fn parse_file_name(name: &str) -> Option<(u64, String)> {
    let stem = name.strip_suffix(".jsonl")?;
    let (ms, alias) = stem.split_once('-')?;
    if ms.is_empty() || ms.len() > 16 || !ms.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let first_ok = alias.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_');
    if !first_ok || alias.len() > 60 || !alias.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'-') {
        return None;
    }
    Some((ms.parse().ok()?, alias.to_string()))
}

/// Folder of the live files of one session. `Err` for an invalid id.
pub fn live_dir(live_root: &Path, id: &str) -> Result<PathBuf, String> {
    if !valid_key(id) {
        return Err("invalid session id".into());
    }
    Ok(live_root.join(id))
}

/// Path of one live file: valid id, valid name and, after resolving links, still inside `<live_root>/<id>/`.
pub fn live_path(live_root: &Path, id: &str, file: &str) -> Result<PathBuf, String> {
    let dir = live_dir(live_root, id)?;
    if parse_file_name(file).is_none() {
        return Err("invalid file name".into());
    }
    let p = dir.join(file);
    let real = std::fs::canonicalize(&p).map_err(|_| "no such consult".to_string())?;
    // The root is resolved, the session folder is not: a session folder that is itself a link out does not pass.
    let root = std::fs::canonicalize(live_root).map_err(|e| e.to_string())?.join(id);
    if !real.starts_with(&root) || !real.is_file() {
        return Err("path outside the live folder".into());
    }
    Ok(real)
}

// ---------- events ----------

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LiveEvent {
    /// "start" | "step" | "rotate" | "answer" | "error" | "end"
    pub kind: String,
    /// Epoch ms.
    pub t: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// step: "tool" | "thinking" | "text" | "info" | "account" (trying `account`) | "resume" (`text` = what was denied)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// answer: pieces of the same model turn share it; `final` = the whole answer the caller got.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<u64>,
    #[serde(rename = "final", skip_serializing_if = "std::ops::Not::not")]
    pub is_final: bool,
    // start
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chars: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder_note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub images: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub images_note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    /// start of a follow-up: the thread it continues and the turn of this model in it (2 = first follow-up).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn: Option<u64>,
    // rotate / end
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    // end
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    /// thinking step without text (agy only says how many tokens it thought).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    /// end: input tokens of this turn read from the provider's cache (input_tokens is the uncached part).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

const KINDS: &[&str] = &["start", "step", "rotate", "answer", "error", "end"];

fn s(v: &Value, k: &str, max: usize) -> Option<String> {
    v[k].as_str().filter(|x| !x.is_empty()).map(|x| crate::subtranscript::clip(x, max))
}

/// One line of a live file → event (`None` for anything that is not a known event).
pub fn parse_live_line(line: &str) -> Option<LiveEvent> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    let kind = v["type"].as_str().filter(|k| KINDS.contains(k))?.to_string();
    let is_final = v["final"].as_bool() == Some(true);
    let text = match kind.as_str() {
        "answer" => s(&v, "text", ANSWER_MAX),
        "error" => s(&v, "msg", TEXT_MAX),
        _ => s(&v, "text", TEXT_MAX),
    };
    Some(LiveEvent {
        t: v["t"].as_u64().unwrap_or(0),
        text,
        step: if kind == "step" { s(&v, "kind", 20) } else { None },
        part: v["part"].as_u64(),
        is_final,
        model: s(&v, "model", 80),
        label: s(&v, "label", 120),
        model_id: s(&v, "id", 120),
        provider: s(&v, "provider", 40),
        effort: s(&v, "effort", 20),
        chars: v["chars"].as_u64(),
        folder: s(&v, "folder", 1000),
        folder_note: s(&v, "folder_note", TEXT_MAX),
        images: v["images"].as_u64(),
        images_note: s(&v, "images_note", TEXT_MAX),
        question: s(&v, "question", TEXT_MAX),
        thread: s(&v, "thread", 60),
        turn: v["turn"].as_u64(),
        account: s(&v, "account", 120),
        reason: s(&v, "reason", TEXT_MAX),
        ms: v["ms"].as_u64(),
        ok: v["ok"].as_bool(),
        tokens: v["tokens"].as_u64(),
        input_tokens: v["input_tokens"].as_u64(),
        output_tokens: v["output_tokens"].as_u64(),
        cached_tokens: v["cached_tokens"].as_u64(),
        note: s(&v, "note", TEXT_MAX),
        kind,
    })
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LiveChunk {
    pub events: Vec<LiveEvent>,
    pub next_offset: u64,
    /// The file has its `end` event or has not been written for `STALE_SECS`.
    pub done: bool,
}

fn read_range(f: &mut File, start: u64, len: u64) -> Option<Vec<u8>> {
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::with_capacity(len as usize);
    f.take(len).read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn age_secs(p: &Path) -> Option<u64> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(|e| e.as_secs())
}

/// Has the file got its `end` event (looked for in its last bytes), or has it gone stale?
pub fn file_done(p: &Path) -> bool {
    let ended = (|| {
        let mut f = File::open(p).ok()?;
        let len = f.metadata().ok()?.len();
        let start = len.saturating_sub(TAIL_BYTES);
        let buf = read_range(&mut f, start, len - start)?;
        let text = String::from_utf8_lossy(&buf);
        Some(text.lines().rev().filter_map(parse_live_line).any(|e| e.kind == "end"))
    })()
    .unwrap_or(false);
    ended || age_secs(p).is_some_and(|a| a >= STALE_SECS)
}

/// Events appended to `path` after byte `after` (0 = from the start). Only whole lines; a half-written one waits.
pub fn read_live(path: &Path, after: u64) -> LiveChunk {
    let mut chunk = LiveChunk { next_offset: after, ..Default::default() };
    let Ok(mut f) = File::open(path) else { return chunk };
    let Ok(len) = f.metadata().map(|m| m.len()) else { return chunk };
    let off = if after > len { 0 } else { after }; // rewritten file: start over
    chunk.next_offset = off;
    if off < len {
        let want = (len - off).min(CHUNK_BYTES);
        if let Some(buf) = read_range(&mut f, off, want) {
            match buf.iter().rposition(|&b| b == b'\n') {
                Some(last) => {
                    chunk.events = String::from_utf8_lossy(&buf[..last]).lines().filter_map(parse_live_line).collect();
                    chunk.next_offset = off + last as u64 + 1;
                }
                // A single line bigger than the cap is skipped; otherwise it is still being written.
                None if want == CHUNK_BYTES => chunk.next_offset = off + want,
                None => {}
            }
        }
    }
    chunk.done = chunk.events.iter().any(|e| e.kind == "end") || (chunk.next_offset >= len && file_done(path));
    chunk
}

// ---------- listing ----------

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LiveFile {
    /// Session folder it is in (the id the UI sent).
    pub key: String,
    pub file: String,
    /// Start of the tool call: every model of one ask_panel shares it.
    pub call_ms: u64,
    pub model: String,
    pub done: bool,
}

/// Live files of these sessions (invalid ids are skipped), newest call first, at most `MAX_FILES`.
pub fn list_live(live_root: &Path, keys: &[String]) -> Vec<LiveFile> {
    let mut out = Vec::new();
    for key in keys.iter().take(4) {
        let Ok(dir) = live_dir(live_root, key) else { continue };
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some((call_ms, model)) = parse_file_name(&name) else { continue };
            if !e.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            out.push((LiveFile { key: key.clone(), done: false, file: name, call_ms, model }, e.path()));
        }
    }
    out.sort_by(|(a, _), (b, _)| b.call_ms.cmp(&a.call_ms).then(a.model.cmp(&b.model)));
    out.truncate(MAX_FILES);
    // Only the files that are listed get their tail read (a day of consults may be in the folder).
    out.into_iter().map(|(mut f, p)| { f.done = file_done(&p); f }).collect()
}

// ---------- commands ----------

fn live_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    Ok(crate::second_opinion::paths(&crate::store::base_dir(app)?).data.join("live"))
}

/// Live consult files of a calling session: `keys` = its session id and/or `pid-<claude pid>`. Read-only.
#[tauri::command]
pub async fn so_live_list(app: tauri::AppHandle, keys: Vec<String>) -> Result<Vec<LiveFile>, String> {
    let root = live_root(&app)?;
    tauri::async_runtime::spawn_blocking(move || list_live(&root, &keys)).await.map_err(|e| e.to_string())
}

/// Events of one live consult file after `after_offset`. Read-only.
#[tauri::command]
pub async fn so_live_read(app: tauri::AppHandle, key: String, file: String, after_offset: Option<u64>) -> Result<LiveChunk, String> {
    let root = live_root(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let p = live_path(&root, &key, &file)?;
        Ok(read_live(&p, after_offset.unwrap_or(0)))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const SID: &str = "0b1f6c1e-2a3d-4e5f-8a9b-0c1d2e3f4a5b";

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("orch-solive-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn put(root: &Path, key: &str, name: &str, text: &str) -> PathBuf {
        let d = root.join(key);
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join(name);
        std::fs::write(&p, text).unwrap();
        p
    }

    #[test]
    fn keys_and_file_names() {
        assert!(valid_key(SID));
        assert!(valid_key("pid-1234"));
        for bad in ["", "pid-", "pid-12a", "pid-12345678901", "..", "../x", "0B1F6C1E-2A3D-4E5F-8A9B-0C1D2E3F4A5B", "x/../y", "C:\\Windows"] {
            assert!(!valid_key(bad), "{bad}");
        }
        assert_eq!(parse_file_name("1700000000000-neon.jsonl"), Some((1700000000000, "neon".into())));
        assert_eq!(parse_file_name("5-claude-sonnet.jsonl"), Some((5, "claude-sonnet".into())));
        for bad in ["neon.jsonl", "-neon.jsonl", "12-.jsonl", "12-neon.json", "12-../x.jsonl", "12-a/b.jsonl", "12-a\\b.jsonl", "x1-neon.jsonl", "12-..jsonl", "12-.x.jsonl"] {
            assert_eq!(parse_file_name(bad), None, "{bad}");
        }
    }

    #[test]
    fn rejects_bad_ids_and_paths() {
        let root = tmp("rej");
        put(&root, SID, "1-neon.jsonl", "{}\n");
        std::fs::write(root.join("secret.jsonl"), "x\n").unwrap();
        assert!(live_path(&root, SID, "1-neon.jsonl").is_ok());
        assert!(live_path(&root, "../x", "1-neon.jsonl").is_err());
        assert!(live_path(&root, SID, "../secret.jsonl").is_err());
        assert!(live_path(&root, SID, "1-..\\..\\secret.jsonl").is_err());
        assert!(live_path(&root, SID, "2-missing.jsonl").is_err());
        assert!(live_path(&root, "pid-9", "1-neon.jsonl").is_err(), "other session folder");
    }

    #[cfg(windows)]
    #[test]
    fn rejects_a_junction_out_of_the_live_folder() {
        let root = tmp("junc");
        let outside = tmp("junc-out");
        std::fs::write(outside.join("1-neon.jsonl"), "{\"type\":\"start\"}\n").unwrap();
        let st = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(root.join(SID)).arg(&outside).output();
        if !st.is_ok_and(|o| o.status.success()) {
            return; // no junctions here
        }
        assert!(live_path(&root, SID, "1-neon.jsonl").is_err());
    }

    #[test]
    fn parses_known_events_only_and_clips() {
        assert_eq!(parse_live_line("not json"), None);
        assert_eq!(parse_live_line(r#"{"type":"raw","text":"x"}"#), None);
        let e = parse_live_line(r#"{"t":5,"type":"step","kind":"tool","text":"read a.rs"}"#).unwrap();
        assert_eq!((e.kind.as_str(), e.step.as_deref(), e.text.as_deref(), e.t), ("step", Some("tool"), Some("read a.rs"), 5));
        let e = parse_live_line(r#"{"type":"start","model":"neon","label":"Gemini 4 Neon","id":"g4","provider":"agy","chars":900,"images":2,"question":"why?","extra":"dropped"}"#).unwrap();
        assert_eq!((e.model_id.as_deref(), e.chars, e.images, e.question.as_deref()), (Some("g4"), Some(900), Some(2), Some("why?")));
        assert_eq!((e.thread.as_deref(), e.turn), (None, None));
        // A follow-up says which thread and turn.
        let e = parse_live_line(r#"{"type":"start","model":"neon","thread":"panel-4f2a9c","turn":3}"#).unwrap();
        assert_eq!((e.thread.as_deref(), e.turn), (Some("panel-4f2a9c"), Some(3)));
        assert!(serde_json::to_string(&e).unwrap().contains(r#""thread":"panel-4f2a9c","turn":3"#));
        let end = parse_live_line(r#"{"type":"end","input_tokens":2500,"cached_tokens":30326,"output_tokens":113}"#).unwrap();
        assert_eq!((end.input_tokens, end.cached_tokens, end.output_tokens), (Some(2500), Some(30326), Some(113)));
        let e = parse_live_line(r#"{"type":"answer","text":"all","final":true}"#).unwrap();
        assert!(e.is_final);
        let e = parse_live_line(r#"{"type":"error","msg":"boom"}"#).unwrap();
        assert_eq!(e.text.as_deref(), Some("boom"));
        let long = "x".repeat(10_000);
        let e = parse_live_line(&format!(r#"{{"type":"step","kind":"text","text":"{long}"}}"#)).unwrap();
        assert!(e.text.unwrap().chars().count() <= TEXT_MAX + 1);
        let json = serde_json::to_string(&parse_live_line(r#"{"type":"end","ok":true,"ms":10}"#).unwrap()).unwrap();
        assert_eq!(json, r#"{"kind":"end","t":0,"ms":10,"ok":true}"#);
    }

    #[test]
    fn reads_incrementally_and_waits_for_whole_lines() {
        let root = tmp("inc");
        let p = put(&root, SID, "1-neon.jsonl", "{\"type\":\"start\",\"model\":\"neon\"}\n{\"type\":\"step\",\"kind\":\"tool\",\"text\":\"read a\"}\n{\"type\":\"answer\",\"te");
        let c = read_live(&p, 0);
        assert_eq!(c.events.len(), 2);
        assert!(!c.done);
        let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        f.write_all(b"xt\":\"hi\",\"part\":3}\n{\"type\":\"end\",\"ok\":true}\n").unwrap();
        let c2 = read_live(&p, c.next_offset);
        assert_eq!(c2.events.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(), ["answer", "end"]);
        assert_eq!(c2.events[0].part, Some(3));
        assert!(c2.done);
        let c3 = read_live(&p, c2.next_offset);
        assert!(c3.events.is_empty() && c3.done, "nothing new, still done");
        // An offset past the end (file rewritten) starts over.
        assert_eq!(read_live(&p, 1 << 40).events.len(), 4);
    }

    #[test]
    fn lists_newest_first_with_done_flags() {
        let root = tmp("list");
        put(&root, SID, "100-neon.jsonl", "{\"type\":\"start\"}\n{\"type\":\"end\",\"ok\":true}\n");
        put(&root, SID, "200-neon.jsonl", "{\"type\":\"start\"}\n");
        put(&root, SID, "200-argon.jsonl", "{\"type\":\"start\"}\n");
        put(&root, SID, "junk.txt", "x");
        put(&root, "pid-7", "150-qwen.jsonl", "{\"type\":\"start\"}\n");
        let l = list_live(&root, &[SID.to_string(), "pid-7".into(), "../etc".into()]);
        let got: Vec<(u64, &str, bool)> = l.iter().map(|f| (f.call_ms, f.model.as_str(), f.done)).collect();
        assert_eq!(got, [(200, "argon", false), (200, "neon", false), (150, "qwen", false), (100, "neon", true)]);
        assert_eq!(l[2].key, "pid-7");
        assert!(list_live(&root, &["..".into()]).is_empty());
    }

    /// Reads a real live file (path in SO_LIVE_FILE) and prints the events: used for the real-run check.
    #[test]
    #[ignore]
    fn print_real_live_file() {
        let p = PathBuf::from(std::env::var("SO_LIVE_FILE").expect("SO_LIVE_FILE"));
        let key = p.parent().and_then(|d| d.file_name()).unwrap().to_string_lossy().into_owned();
        let root = p.parent().and_then(|d| d.parent()).unwrap().to_path_buf();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let real = live_path(&root, &key, &name).expect("valid live path");
        println!("list: {:?}", list_live(&root, &[key]));
        let c = read_live(&real, 0);
        println!("done={} next_offset={} events={}", c.done, c.next_offset, c.events.len());
        for e in &c.events {
            println!("{}", serde_json::to_string(e).unwrap());
        }
    }
}
