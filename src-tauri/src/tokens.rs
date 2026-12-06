//! Tokens spent per session, summed incrementally.
//!
//! A transcript is a JSONL that only grows: we remember up to which byte it was read and on each
//! scan only the new part is processed. Each model response can appear on several lines
//! (one per content block) with the same `message.id`, so it is deduplicated by id
//! keeping the maximum of each field (the output fills in over time).

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Tokens {
    /// New input (not cached).
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    /// Tokens written to the cache (they cost more than normal input).
    pub cache_create: u64,
    /// Of `output`, the ones spent on reasoning.
    pub thinking: u64,
    pub requests: u64,
}

impl Tokens {
    fn max_with(&mut self, o: &Tokens) {
        self.input = self.input.max(o.input);
        self.output = self.output.max(o.output);
        self.cache_read = self.cache_read.max(o.cache_read);
        self.cache_create = self.cache_create.max(o.cache_create);
        self.thinking = self.thinking.max(o.thinking);
    }
    pub fn add(&mut self, o: &Tokens) {
        self.input += o.input;
        self.output += o.output;
        self.cache_read += o.cache_read;
        self.cache_create += o.cache_create;
        self.thinking += o.thinking;
        self.requests += o.requests;
    }
}

#[derive(Default)]
struct Inc {
    offset: u64,
    carry: Vec<u8>,
    by_msg: HashMap<String, Tokens>,
}

static INC: OnceLock<Mutex<HashMap<PathBuf, Inc>>> = OnceLock::new();

fn usage_of(v: &Value) -> Tokens {
    let u = &v["message"]["usage"];
    let g = |k: &str| u[k].as_u64().unwrap_or(0);
    Tokens {
        input: g("input_tokens"),
        output: g("output_tokens"),
        cache_read: g("cache_read_input_tokens"),
        cache_create: g("cache_creation_input_tokens"),
        thinking: u["output_tokens_details"]["thinking_tokens"].as_u64().unwrap_or(0),
        requests: 1,
    }
}

fn feed(inc: &mut Inc, text: &str, skip_sidechain: bool) {
    for line in text.lines() {
        if !line.contains(r#""usage""#) || line.starts_with(r#"{"type":"api-"#) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if v["type"] != "assistant" || (skip_sidechain && v["isSidechain"].as_bool() == Some(true)) {
            continue;
        }
        let id = v["message"]["id"]
            .as_str()
            .or_else(|| v["requestId"].as_str())
            .or_else(|| v["uuid"].as_str());
        let Some(id) = id else { continue };
        let u = usage_of(&v);
        inc.by_msg
            .entry(id.to_string())
            .and_modify(|t| t.max_with(&u))
            .or_insert(u);
    }
}

fn total(inc: &Inc) -> Tokens {
    let mut t = Tokens::default();
    for u in inc.by_msg.values() {
        t.add(u);
    }
    t
}

/// Total of the session at `path`. The first call reads the whole file; later ones, only what was appended.
/// `skip_sidechain`: ignores subagent lines (in the main transcript they are counted separately).
pub fn session_tokens(path: &Path, skip_sidechain: bool) -> Tokens {
    let Ok(md) = std::fs::metadata(path) else { return Tokens::default() };
    let len = md.len();
    let map = INC.get_or_init(Default::default);
    let mut guard = map.lock();
    let inc = guard.entry(path.to_path_buf()).or_default();
    if len < inc.offset {
        *inc = Inc::default(); // the file was rewritten
    }
    if len > inc.offset {
        if let Ok(mut f) = File::open(path) {
            if f.seek(SeekFrom::Start(inc.offset)).is_ok() {
                let mut buf = std::mem::take(&mut inc.carry);
                let mut fresh = Vec::new();
                if f.take(len - inc.offset).read_to_end(&mut fresh).is_ok() {
                    buf.extend_from_slice(&fresh);
                    inc.offset += fresh.len() as u64;
                    // Only complete lines are consumed; the rest is left for next time.
                    let cut = buf.iter().rposition(|&b| b == b'\n').map(|i| i + 1).unwrap_or(0);
                    let text = String::from_utf8_lossy(&buf[..cut]).into_owned();
                    inc.carry = buf[cut..].to_vec();
                    feed(inc, &text, skip_sidechain);
                }
            }
        }
    }
    total(inc)
}

/// Sum of all subagents of a session (`<session>/subagents/agent-*.jsonl`).
pub fn subagents_tokens(dir: &Path) -> Tokens {
    let mut t = Tokens::default();
    let Ok(rd) = std::fs::read_dir(dir) else { return t };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "jsonl") {
            t.add(&session_tokens(&p, false));
        }
    }
    t
}

type SubCache = Mutex<HashMap<PathBuf, (Tokens, bool)>>;
static SUBS: OnceLock<SubCache> = OnceLock::new();

/// Same as `subagents_tokens`, but non-blocking: returns what is already summed (zeros the first time) and
/// refreshes on a separate thread. A long session's subagents can be thousands of files.
pub fn subagents_tokens_cached(dir: &Path) -> Tokens {
    let m = SUBS.get_or_init(Default::default);
    let mut g = m.lock();
    let e = g.entry(dir.to_path_buf()).or_insert((Tokens::default(), false));
    let out = e.0.clone();
    if !e.1 {
        e.1 = true;
        let d = dir.to_path_buf();
        std::thread::spawn(move || {
            let t = subagents_tokens(&d);
            if let Some(m) = SUBS.get() {
                if let Some(e) = m.lock().get_mut(&d) {
                    *e = (t, false);
                }
            }
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn jsonl_line(id: &str, out: u64, sidechain: bool) -> String {
        serde_json::json!({"type":"assistant","isSidechain":sidechain,"message":{"id":id,"usage":{
            "input_tokens":2,"output_tokens":out,"cache_read_input_tokens":1000,"cache_creation_input_tokens":50,
            "output_tokens_details":{"thinking_tokens":out/2}}}})
        .to_string()
    }

    /// `cargo test real_tokens -- --ignored --nocapture` (compare with the Python measurement: 919 req., 229.6M read, 4.6M create)
    #[test]
    #[ignore]
    fn real_tokens() {
        let home = std::env::var("USERPROFILE").unwrap();
        let root = Path::new(&home).join(".claude").join("projects");
        let f = std::fs::read_dir(&root)
            .unwrap()
            .flatten()
            .map(|d| d.path().join("a06f8c4a-9182-487f-aed9-5dd0c4b329e2.jsonl"))
            .find(|p| p.is_file())
            .expect("the reference session is missing");
        let t0 = std::time::Instant::now();
        let t = session_tokens(&f, true);
        let first = t0.elapsed();
        let t1 = std::time::Instant::now();
        let _ = session_tokens(&f, true);
        let second = t1.elapsed();
        let subs = subagents_tokens(&f.parent().unwrap().join("a06f8c4a-9182-487f-aed9-5dd0c4b329e2").join("subagents"));
        eprintln!("main: {t:?}");
        eprintln!("  -> read {:.1}M create {:.2}M output {:.2}M reasoning {:.0}%", t.cache_read as f64 / 1e6, t.cache_create as f64 / 1e6, t.output as f64 / 1e6, 100.0 * t.thinking as f64 / t.output.max(1) as f64);
        eprintln!("subagents: {} requests, output {:.2}M, read {:.1}M", subs.requests, subs.output as f64 / 1e6, subs.cache_read as f64 / 1e6);
        eprintln!("time: first read {first:?}, next {second:?}");
    }

    #[test]
    fn dedup_per_message_and_incremental() {
        let p = std::env::temp_dir().join(format!("orch-tok-{}.jsonl", std::process::id()));
        let mut f = File::create(&p).unwrap();
        // The same message on two lines (partial and complete output) + another message + one from a subagent.
        writeln!(f, "{}", jsonl_line("m1", 10, false)).unwrap();
        writeln!(f, "{}", jsonl_line("m1", 40, false)).unwrap();
        writeln!(f, "{}", jsonl_line("m2", 5, false)).unwrap();
        writeln!(f, "{}", jsonl_line("s1", 999, true)).unwrap();
        f.flush().unwrap();
        let t = session_tokens(&p, true);
        assert_eq!((t.requests, t.output, t.input, t.cache_read, t.cache_create), (2, 45, 4, 2000, 100));
        assert_eq!(t.thinking, 22); // 20 + 2

        // Append a COMPLETE line and half a line: the half doesn't count until it is completed.
        let new_line = jsonl_line("m3", 7, false);
        let (a, b) = new_line.split_at(30);
        write!(f, "{}\n{}", new_line, a).unwrap();
        f.flush().unwrap();
        let t = session_tokens(&p, true);
        assert_eq!((t.requests, t.output), (3, 52));
        write!(f, "{}\n", b).unwrap(); // completes the cut line: it's m3 again, deduplicated
        f.flush().unwrap();
        let t = session_tokens(&p, true);
        assert_eq!((t.requests, t.output), (3, 52));
        // For a subagent file (everything is sidechain) skip_sidechain = false is used.
        let q = std::env::temp_dir().join(format!("orch-sub-{}.jsonl", std::process::id()));
        std::fs::write(&q, format!("{}\n{}\n", jsonl_line("s1", 100, true), jsonl_line("s2", 50, true))).unwrap();
        assert_eq!(session_tokens(&q, false).output, 150);
        std::fs::remove_file(&p).ok();
        std::fs::remove_file(&q).ok();
    }
}
