//! Antigravity panes without hooks: which conversation the `agy` of a pane has open, its model and how much it has read,
//! taken from what agy writes on its own. Nothing is asked to a model and nothing is written.
//!
//! - `<home>/log/cli-YYYYMMDD_HHMMSS.log`: one per launch. Its first line names the process
//!   (`Starting language server process with pid N`); `Created conversation <uuid>` and `Streaming conversation <uuid>`
//!   name the conversation on screen. The LAST one counts: a resumed or a new conversation writes another line.
//! - `<home>/brain/<uuid>/.system_generated/logs/transcript_full.jsonl`: one step per line. A `PLANNER_RESPONSE` step has
//!   `model`, `input_tokens` (what that request added) and `cache_read_tokens` (what was already cached): their sum is what
//!   the model read for that answer. The model's window is NOT in the file, so there is no percentage to give.
//! - `<home>/conversations/<uuid>.db`: the conversation itself (what `agy --conversation <uuid>` opens).
//!
//! `<home>` hangs from the account folder as the descriptor's marker says (`.gemini/antigravity-cli`): an account with its
//! own folder runs agy with USERPROFILE = that folder; the usual account's folder is `~/.gemini` itself.
//!
//! Everything read here is untrusted text: only a UUID, a short model name and numbers leave this module.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::agents::{is_session_id, AgentInfo};

/// `launch.sessions` of the descriptors this module serves.
pub(crate) const SOURCE: &str = "agy-log";
/// A conversation's transcript, under `<home>/brain/<uuid>/`.
pub(crate) const TRANSCRIPT_REL: &str = ".system_generated/logs/transcript_full.jsonl";
const PID_LINE: &str = "Starting language server process with pid ";
const MARKS: [&str; 2] = ["Created conversation ", "Streaming conversation "];
/// The line that names the process is the first of the log.
const HEAD_BYTES: u64 = 2048;
/// Bytes read again before the part of a log not seen yet (a line can be half written when it is read).
const OVERLAP: u64 = 128;
const LOG_STEP: u64 = 4 * 1024 * 1024;
/// Of a transcript only the end is read: its last answer. Grown up to `MAX_TAIL` when a step is larger.
const TAIL_BYTES: u64 = 512 * 1024;
const MAX_TAIL: u64 = 8 * 1024 * 1024;
/// A process whose log was not found is looked for again after this long, not at every poll of the UI (~2 s).
const RETRY_SECS: u64 = 10;
const MAX_SLOTS: usize = 256;
const MODEL_CHARS: usize = 80;

/// What the last answer of a conversation says.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Facts {
    pub model: Option<String>,
    pub ctx_tokens: u64,
    pub last_request_at: Option<u64>,
}

/// What an agy process says about itself: the account folder it runs in, its conversation and that conversation's facts.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Seen {
    pub dir: PathBuf,
    pub conversation: Option<String>,
    pub facts: Facts,
}

#[derive(Debug, Default)]
struct Tail {
    /// Account folder (as the UI gave it) and the agy data folder inside it where the log is.
    dir: PathBuf,
    home: PathBuf,
    log: PathBuf,
    /// How far the log has been read.
    offset: u64,
    conversation: Option<String>,
    /// Transcript the facts come from: (conversation, length, modified). Read again only when it changes.
    read: Option<(String, u64, u64)>,
    facts: Facts,
}

enum Slot {
    Found(Box<Tail>),
    /// Not found when looked for at this time (epoch s).
    Missing(u64),
}

/// One entry per agy process seen in a pane: (pid, start time).
static SLOTS: LazyLock<Mutex<HashMap<(u32, u64), Slot>>> = LazyLock::new(Default::default);

fn mtime_secs(md: &std::fs::Metadata) -> Option<u64> {
    md.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs())
}

/// The agy data folders an account folder can hold, per the descriptor's marker (`.gemini/antigravity-cli`).
pub(crate) fn homes_of(account_dir: &Path, marker: &str) -> Vec<PathBuf> {
    let parts: Vec<&str> = marker.split('/').filter(|s| !s.is_empty()).collect();
    let under = |parts: &[&str]| parts.iter().fold(account_dir.to_path_buf(), |p, s| p.join(s));
    let mut out = vec![under(&parts)];
    // The usual account's folder IS the first part of the marker (`~/.gemini`).
    if parts.len() > 1 && account_dir.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(parts[0])) {
        out.push(under(&parts[1..]));
    }
    out
}

/// The log of the agy process `pid` started at `started` (epoch s): the one whose first line names that pid and that was
/// written after the process started (pids are reused: an older process with the same number stopped writing before).
pub(crate) fn find_log(home: &Path, pid: u32, started: u64) -> Option<PathBuf> {
    let needle = format!("{PID_LINE}{pid}");
    let mut best: Option<(u64, PathBuf)> = None;
    for e in std::fs::read_dir(home.join("log")).ok()?.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with("cli-") && name.ends_with(".log")) {
            continue;
        }
        let Some(mtime) = e.metadata().ok().as_ref().and_then(mtime_secs) else { continue };
        if mtime + 2 < started {
            continue;
        }
        let path = e.path();
        let mut head = Vec::new();
        let Ok(f) = std::fs::File::open(&path) else { continue };
        if f.take(HEAD_BYTES).read_to_end(&mut head).is_err() {
            continue;
        }
        let head = String::from_utf8_lossy(&head);
        let Some(at) = head.find(&needle) else { continue };
        // "pid 123" is not "pid 1234".
        if head.as_bytes().get(at + needle.len()).is_some_and(u8::is_ascii_digit) {
            continue;
        }
        if best.as_ref().is_none_or(|(m, _)| mtime > *m) {
            best = Some((mtime, path));
        }
    }
    best.map(|(_, p)| p)
}

/// The last conversation named in a piece of a log, if any.
pub(crate) fn last_conversation(text: &str) -> Option<String> {
    let mut best: Option<(usize, &str)> = None;
    for mark in MARKS {
        let mut from = 0;
        while let Some(i) = text[from..].find(mark) {
            let at = from + i + mark.len();
            if let Some(id) = text.get(at..at + 36).filter(|s| is_session_id(s)) {
                if best.is_none_or(|(b, _)| at > b) {
                    best = Some((at, id));
                }
            }
            from = at;
        }
    }
    best.map(|(_, id)| id.to_string())
}

/// Reads what the log has grown since the last time and keeps the last conversation it names.
fn advance(tail: &mut Tail) {
    let Ok(mut f) = std::fs::File::open(&tail.log) else { return };
    let Ok(len) = f.metadata().map(|m| m.len()) else { return };
    if len < tail.offset {
        // Not the file that was being read.
        tail.offset = 0;
        tail.conversation = None;
    }
    while tail.offset < len {
        let from = tail.offset.saturating_sub(OVERLAP);
        let want = (len - from).min(LOG_STEP);
        let mut buf = vec![0u8; want as usize];
        if f.seek(SeekFrom::Start(from)).is_err() || f.read_exact(&mut buf).is_err() {
            return;
        }
        if let Some(id) = last_conversation(&String::from_utf8_lossy(&buf)) {
            tail.conversation = Some(id);
        }
        tail.offset = from + want;
    }
}

/// Model, context and time of the last answer of a transcript (`None`: no transcript, or no answer in it yet).
pub(crate) fn transcript_facts(path: &Path) -> Option<Facts> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut want = TAIL_BYTES;
    loop {
        let from = len.saturating_sub(want);
        let mut buf = Vec::new();
        f.seek(SeekFrom::Start(from)).ok()?;
        f.by_ref().take(len - from).read_to_end(&mut buf).ok()?;
        let text = String::from_utf8_lossy(&buf);
        for line in text.lines().rev() {
            if !line.contains("\"PLANNER_RESPONSE\"") {
                continue;
            }
            // One step per line; the first line of a tail can be cut: it does not parse and is skipped.
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            if v["type"].as_str() != Some("PLANNER_RESPONSE") {
                continue;
            }
            return Some(Facts {
                model: v["model"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(|s| s.chars().take(MODEL_CHARS).collect()),
                ctx_tokens: v["input_tokens"].as_u64().unwrap_or(0).saturating_add(v["cache_read_tokens"].as_u64().unwrap_or(0)),
                last_request_at: v["created_at"].as_str().and_then(crate::agents::iso_to_epoch),
            });
        }
        if from == 0 || want >= MAX_TAIL {
            return None;
        }
        want *= 4;
    }
}

fn refresh_facts(tail: &mut Tail) {
    let key = tail.conversation.as_ref().and_then(|id| {
        let md = std::fs::metadata(tail.home.join("brain").join(id).join(TRANSCRIPT_REL)).ok()?;
        Some((id.clone(), md.len(), mtime_secs(&md).unwrap_or(0)))
    });
    if key.is_some() && key == tail.read {
        return;
    }
    tail.facts = key.as_ref().and_then(|(id, _, _)| transcript_facts(&tail.home.join("brain").join(id).join(TRANSCRIPT_REL))).unwrap_or_default();
    tail.read = key;
}

/// What the agy process `pid` (started at `started`, epoch s) says about itself. `dirs` are the account folders to look in
/// and `marker` where agy keeps its data inside one.
pub(crate) fn describe(pid: u32, started: u64, dirs: &[PathBuf], marker: &str, now: u64) -> Option<Seen> {
    let mut slots = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    if slots.len() > MAX_SLOTS {
        slots.clear();
    }
    let key = (pid, started);
    match slots.get(&key) {
        Some(Slot::Found(_)) => {}
        Some(Slot::Missing(at)) if now < at.saturating_add(RETRY_SECS) => return None,
        _ => {
            let found = dirs.iter().find_map(|dir| {
                homes_of(dir, marker).into_iter().find_map(|home| {
                    find_log(&home, pid, started).map(|log| Tail { dir: dir.clone(), home, log, ..Default::default() })
                })
            });
            slots.insert(key, found.map_or(Slot::Missing(now), |t| Slot::Found(Box::new(t))));
        }
    }
    let Some(Slot::Found(tail)) = slots.get_mut(&key) else { return None };
    advance(tail);
    refresh_facts(tail);
    Some(Seen { dir: tail.dir.clone(), conversation: tail.conversation.clone(), facts: tail.facts.clone() })
}

/// Completes the "running" entry of a pane whose agent learns its conversation from the agy log (`launch.sessions` of
/// its descriptor): account folder, conversation, model, context and last answer. Any other agent is left as it is.
pub(crate) fn fill(info: &mut AgentInfo, tree: &[(u32, String)], sys: &sysinfo::System, dirs: &[PathBuf]) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    fill_with(info, tree, dirs, now, |pid| sys.process(sysinfo::Pid::from_u32(pid)).map(|p| p.start_time()));
}

pub(crate) fn fill_with(info: &mut AgentInfo, tree: &[(u32, String)], dirs: &[PathBuf], now: u64, started: impl Fn(u32) -> Option<u64>) {
    let Some(kind) = crate::agent_kinds::get(&info.agent) else { return };
    if kind.launch.sessions != SOURCE {
        return;
    }
    let Some(marker) = kind.account.own_dir_marker.as_deref() else { return };
    for (pid, name) in tree {
        if !kind.is_process(name) {
            continue;
        }
        let Some(at) = started(*pid) else { continue };
        let Some(seen) = describe(*pid, at, dirs, marker, now) else { continue };
        info.pid = *pid;
        info.started_at = Some(at);
        info.config_dir = Some(seen.dir.to_string_lossy().into_owned());
        info.session_id = seen.conversation;
        info.model = seen.facts.model;
        info.ctx_tokens = seen.facts.ctx_tokens;
        info.last_request_at = seen.facts.last_request_at;
        return;
    }
}

/// Is `<home>/conversations/<id>.db` there? `dir` must be the folder of an account in the saved state (`state_json`) and
/// `id` a conversation UUID; otherwise `false`. Only the existence of the file is checked (it is not read).
fn conversation_exists(state_json: &str, dir: &str, id: &str) -> bool {
    if !is_session_id(id) || !crate::store::is_account_dir(state_json, dir) {
        return false;
    }
    let Some(marker) = crate::agent_kinds::all().iter().find(|k| k.launch.sessions == SOURCE).and_then(|k| k.account.own_dir_marker.as_deref()) else {
        return false;
    };
    homes_of(Path::new(dir.trim()), marker).iter().any(|home| home.join("conversations").join(format!("{id}.db")).is_file())
}

/// Is this Antigravity conversation still on disk? The UI asks before relaunching a pane with `agy --conversation <id>`.
#[tauri::command]
pub async fn agy_conversation_exists(app: tauri::AppHandle, dir: String, id: String) -> Result<bool, String> {
    let state = std::fs::read_to_string(crate::store::state_path(&app)?).unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || conversation_exists(&state, &dir, &id))
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    // Made-up ids: nothing here comes from a real conversation.
    const A: &str = "11111111-2222-4333-8444-555555555555";
    const B: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    const MARKER: &str = ".gemini/antigravity-cli";

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("orch-agy-pane-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn now() -> u64 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
    }

    fn log_line(what: &str) -> String {
        format!("I1208 08:07:10.578157       1 server.go:1292] {what}\n")
    }

    /// The agy data folder of the account folder `dir`, with a log of the process `pid`.
    fn home_with_log(dir: &Path, stamp: &str, pid: u32, lines: &[String]) -> (PathBuf, PathBuf) {
        let home = dir.join(".gemini").join("antigravity-cli");
        std::fs::create_dir_all(home.join("log")).unwrap();
        let log = home.join("log").join(format!("cli-{stamp}.log"));
        let mut text = log_line(&format!("{PID_LINE}{pid}"));
        for l in lines {
            text.push_str(&log_line(l));
        }
        std::fs::write(&log, text).unwrap();
        (home, log)
    }

    fn transcript(home: &Path, id: &str, steps: &[Value]) -> PathBuf {
        let p = home.join("brain").join(id).join(TRANSCRIPT_REL);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, steps.iter().map(|s| s.to_string() + "\n").collect::<String>()).unwrap();
        p
    }

    fn answer(model: &str, input: u64, cached: u64, at: &str) -> Value {
        json!({"step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE", "created_at": at, "model": model,
               "input_tokens": input, "cache_read_tokens": cached, "output_tokens": 7, "content": "ok"})
    }

    fn agy_pane() -> AgentInfo {
        AgentInfo { pane_id: "p".into(), agent: "antigravity".into(), status: "running".into(), ..Default::default() }
    }

    #[test]
    fn the_antigravity_descriptor_points_here() {
        let k = crate::agent_kinds::get("antigravity").unwrap();
        assert_eq!(k.launch.sessions, SOURCE);
        assert_eq!(k.launch.resume_args, Some(vec!["--conversation".to_string(), "{id}".to_string()]));
        assert_eq!(k.account.own_dir_marker.as_deref(), Some(MARKER));
        assert_eq!(k.transcripts.as_ref().unwrap().location, format!("{MARKER}/brain/<conversation>/{TRANSCRIPT_REL}"));
        // Nobody else learns its conversation this way.
        let users: Vec<&str> = crate::agent_kinds::all().iter().filter(|k| k.launch.sessions == SOURCE).map(|k| k.id.as_str()).collect();
        assert_eq!(users, ["antigravity"]);
    }

    #[test]
    fn an_account_folder_holds_agy_data_where_the_marker_says() {
        let own = Path::new("C:/Users/u/.antigravity-work");
        assert_eq!(homes_of(own, MARKER), [own.join(".gemini").join("antigravity-cli")]);
        // The usual account: its folder is `~/.gemini`, the first part of the marker.
        let usual = Path::new("C:/Users/u/.GEMINI");
        assert_eq!(homes_of(usual, MARKER), [usual.join(".gemini").join("antigravity-cli"), usual.join("antigravity-cli")]);
    }

    #[test]
    fn the_last_conversation_named_in_a_log_wins() {
        let text = [
            log_line(&format!("Created conversation {A} (backend=BACKEND_TYPE_UNSPECIFIED)")),
            log_line(&format!("GetConversationDetail: found conversation {B} (active=true)")),
            log_line(&format!("Streaming conversation {A}")),
            log_line("Stopping conversation stream"),
        ]
        .concat();
        assert_eq!(last_conversation(&text).as_deref(), Some(A));
        assert_eq!(last_conversation(&(text.clone() + &log_line(&format!("Streaming conversation {B}")))).as_deref(), Some(B));
        // Not an id: cut, upper case, or something else after the words.
        assert_eq!(last_conversation(&format!("Streaming conversation {}", &A[..30])), None);
        assert_eq!(last_conversation(&format!("Streaming conversation {}", A.replace('1', "G"))), None);
        assert_eq!(last_conversation("Created conversation ../../../../../../../../../etc/passwd"), None);
        assert_eq!(last_conversation(""), None);
    }

    #[test]
    fn the_log_of_a_process_is_the_one_that_names_its_pid_and_was_written_after_it_started() {
        let dir = scratch("log");
        let t = now();
        let (home, mine) = home_with_log(&dir, "20261208_080707", 777, &[]);
        home_with_log(&dir, "20261208_080708", 7771, &[]);
        home_with_log(&dir, "20261208_080709", 77, &[]);
        std::fs::write(home.join("log").join("notes.txt"), log_line(&format!("{PID_LINE}777"))).unwrap();
        assert_eq!(find_log(&home, 777, t - 5), Some(mine.clone()));
        assert_eq!(find_log(&home, 7, t - 5), None);
        // The same number belonged to an older process: its log was last written before this one started.
        let (_, old) = home_with_log(&dir, "20261201_000000", 777, &[]);
        std::fs::OpenOptions::new().write(true).open(&old).unwrap().set_modified(UNIX_EPOCH + std::time::Duration::from_secs(t - 1000)).unwrap();
        assert_eq!(find_log(&home, 777, t - 5), Some(mine));
        assert_eq!(find_log(&home, 777, t + 100), None, "no log written since that process started");
        assert_eq!(find_log(&dir.join("nowhere"), 777, t - 5), None);
    }

    #[test]
    fn the_facts_of_a_conversation_are_those_of_its_last_answer() {
        let dir = scratch("facts");
        let p = transcript(&dir, A, &[
            json!({"type": "USER_INPUT", "content": "what is a \"PLANNER_RESPONSE\"?"}),
            answer("model-one", 18456, 0, "2026-12-06T02:09:39Z"),
            answer("  model-two  ", 46163, 18457, "2026-12-06T02:10:00Z"),
            json!({"type": "USER_INPUT", "content": "more"}),
        ]);
        let f = transcript_facts(&p).unwrap();
        assert_eq!((f.model.as_deref(), f.ctx_tokens), (Some("model-two"), 46163 + 18457));
        assert_eq!(f.last_request_at, crate::agents::iso_to_epoch("2026-12-06T02:10:00Z"));
        assert!(f.last_request_at.is_some());
        // A step being written (half a line) does not hide the last whole one.
        let mut file = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        file.write_all(b"{\"type\": \"PLANNER_RESPONSE\", \"model\": \"half").unwrap();
        drop(file);
        assert_eq!(transcript_facts(&p).unwrap().model.as_deref(), Some("model-two"));
        // No answer yet, no transcript, or a model name that is not a short text.
        assert_eq!(transcript_facts(&transcript(&dir, B, &[json!({"type": "USER_INPUT", "content": "hi"})])), None);
        assert_eq!(transcript_facts(&dir.join("missing.jsonl")), None);
        let long = transcript(&dir, B, &[answer(&"m".repeat(500), 1, 2, "x")]);
        assert_eq!(transcript_facts(&long), Some(Facts { model: Some("m".repeat(MODEL_CHARS)), ctx_tokens: 3, last_request_at: None }));
    }

    #[test]
    fn a_pane_with_agy_says_its_conversation_its_model_and_what_it_has_read() {
        let dir = scratch("fill");
        let t0 = now() - 5;
        let (home, log) = home_with_log(&dir, "20261208_080707", 4242, &[
            "Starting new conversation (agent=false, agentView=false)".to_string(),
            format!("Created conversation {A} (backend=BACKEND_TYPE_UNSPECIFIED)"),
            format!("Streaming conversation {A}"),
        ]);
        transcript(&home, A, &[answer("model-one", 18456, 0, "2026-12-06T02:09:39Z"), answer("model-two", 46163, 18457, "2026-12-06T02:10:00Z")]);
        let tree = vec![(100, "powershell.exe".to_string()), (4242, "agy.exe".to_string())];
        let scan = |at: u64| {
            let mut info = agy_pane();
            fill_with(&mut info, &tree, &[scratch("fill-other"), dir.clone()], at, |pid| (pid == 4242).then_some(t0));
            info
        };
        let a = scan(now());
        assert_eq!(a.session_id.as_deref(), Some(A));
        assert_eq!(a.config_dir, Some(dir.to_string_lossy().into_owned()), "the account folder, as the UI knows it");
        assert_eq!((a.model.as_deref(), a.ctx_tokens), (Some("model-two"), 46163 + 18457));
        assert!(a.last_request_at.is_some());
        assert_eq!((a.pid, a.started_at, a.status.as_str()), (4242, Some(t0), "running"));
        // Another conversation is opened in the same agy: the log says so further down.
        let mut f = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
        f.write_all(log_line(&format!("Streaming conversation {B}")).as_bytes()).unwrap();
        drop(f);
        let b = scan(now());
        assert_eq!(b.session_id.as_deref(), Some(B));
        assert_eq!((b.model, b.ctx_tokens, b.last_request_at), (None, 0, None), "that conversation has no answer yet");
    }

    #[test]
    fn an_agy_whose_log_is_not_in_the_known_folders_stays_as_just_running() {
        let dir = scratch("miss");
        let t0 = now() - 5;
        let tree = vec![(4343, "agy.exe".to_string())];
        let scan = |at: u64| {
            let mut info = agy_pane();
            fill_with(&mut info, &tree, std::slice::from_ref(&dir), at, |_| Some(t0));
            info
        };
        let n = now();
        let none = scan(n);
        assert_eq!((none.session_id, none.config_dir, none.model, none.ctx_tokens, none.status.as_str()), (None, None, None, 0, "running"));
        // agy takes a moment to write its log: it is found at the next search, which is not at every poll.
        home_with_log(&dir, "20261208_090000", 4343, &[format!("Streaming conversation {A}")]);
        assert_eq!(scan(n + RETRY_SECS - 1).session_id, None);
        assert_eq!(scan(n + RETRY_SECS).session_id.as_deref(), Some(A));
        // A pane of another agent is not touched, whatever runs in it.
        let mut codex = AgentInfo { pane_id: "p".into(), agent: "codex".into(), status: "running".into(), ..Default::default() };
        fill_with(&mut codex, &tree, std::slice::from_ref(&dir), n + 100, |_| Some(t0));
        assert_eq!((codex.session_id, codex.config_dir), (None, None));
    }

    #[test]
    fn a_conversation_can_be_resumed_only_while_its_file_is_in_an_account_folder() {
        let dir = scratch("exists");
        let convs = dir.join(".gemini").join("antigravity-cli").join("conversations");
        std::fs::create_dir_all(&convs).unwrap();
        std::fs::write(convs.join(format!("{A}.db")), b"x").unwrap();
        let d = dir.to_string_lossy();
        let state = json!({ "accounts": [{ "id": "a1", "dir": d }] }).to_string();
        assert!(conversation_exists(&state, &d, A));
        assert!(!conversation_exists(&state, &d, B), "no file, nothing to resume");
        assert!(!conversation_exists(&state, &d, "..\\..\\..\\..\\..\\..\\..\\..\\..\\..\\.."), "only a conversation id");
        assert!(!conversation_exists("{}", &d, A), "a folder that is not an account's is not looked into");
    }

    /// Reads a REAL agy data folder, read-only, and prints counts only (no id, no text). Run by hand with
    /// `ORCH_AGY_REAL_HOME=<folder>/.gemini/antigravity-cli cargo test --bins -- --ignored real_agy_home --nocapture`.
    #[test]
    #[ignore]
    fn real_agy_home_is_read_like_the_fixtures() {
        let Some(home) = std::env::var_os("ORCH_AGY_REAL_HOME").map(PathBuf::from) else { return };
        let (mut logs, mut named, mut own, mut with_conv, mut with_db, mut with_file, mut with_ctx, mut with_model) = (0, 0, 0, 0, 0, 0, 0, 0);
        for e in std::fs::read_dir(home.join("log")).unwrap().flatten() {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("log") {
                continue;
            }
            logs += 1;
            let mut head = Vec::new();
            std::fs::File::open(&path).unwrap().take(HEAD_BYTES).read_to_end(&mut head).unwrap();
            let head = String::from_utf8_lossy(&head).into_owned();
            let Some(at) = head.find(PID_LINE) else { continue };
            named += 1;
            let pid: u32 = head[at + PID_LINE.len()..].chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap();
            // Asked as the scan asks: by pid and start time (a later process with the same pid owns a later log).
            if find_log(&home, pid, mtime_secs(&e.metadata().unwrap()).unwrap()) == Some(path.clone()) {
                own += 1;
            }
            let mut tail = Tail { home: home.clone(), log: path, ..Default::default() };
            advance(&mut tail);
            let Some(id) = tail.conversation.clone() else { continue };
            with_conv += 1;
            if home.join("conversations").join(format!("{id}.db")).is_file() {
                with_db += 1;
            }
            if !home.join("brain").join(&id).join(TRANSCRIPT_REL).is_file() {
                continue;
            }
            with_file += 1;
            refresh_facts(&mut tail);
            with_ctx += usize::from(tail.facts.ctx_tokens > 0);
            with_model += usize::from(tail.facts.model.is_some());
        }
        println!("REAL logs={logs} naming_a_pid={named} found_again_by_pid={own} with_conversation={with_conv} conversation_db={with_db} transcript={with_file} ctx_tokens={with_ctx} model={with_model}");
        assert!(named > 0 && with_conv > 0);
    }
}
