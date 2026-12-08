//! Detached jobs on saved hosts: `job_start`, `job_status`, `job_tail`, `job_stop`, `job_list`.
//!
//! The state lives ON THE HOST, one folder per job under the jobs folder (default `~/.orchestra-jobs`, set with `jobsDir`
//! in `<data>/mcp/host-ops.json`):
//!
//! ```text
//! <jobs>/<id>/cmd       the agent's command, exactly as approved (written from base64: never interpolated into a shell)
//!             name      optional label
//!             run       fixed wrapper: records pid/start, runs `$SHELL cmd`, records end and exit code
//!             pid       process id = process group id (the wrapper is started with `setsid`)
//!             start/end epoch seconds
//!             out.log   stdout + stderr
//!             exit      exit code (written atomically when the command ends)
//!             stopped   epoch seconds, written by job_stop before signalling
//! ```
//!
//! Every remote script here is built from fixed text plus values that are validated (job id, jobs folder) or travel
//! base64-encoded (command, name, cwd), so nothing an agent sends is ever parsed by the remote shell except the command
//! itself, which the user approved (`ask`) or allowed (`full`). The wrapper exports `ORCHESTRA_JOB=<id>`; status and stop
//! check it in `/proc/<pid>/environ` so a reused pid is never taken for the job (and never signalled).
//!
//! Locally only a small index is kept (`<data>/mcp/jobs.json`: id → host, name, start) so `job_status {job}` knows
//! which host to ask. Jobs survive Orchestra restarts; `job_list {host}` rebuilds the index from the host.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Data returned per `job_tail` call (the whole ssh stdout is capped at 64 KB; this leaves room for the header).
pub const TAIL_MAX_BYTES: u64 = 60_000;
pub const TAIL_DEFAULT_LINES: u64 = 100;
pub const TAIL_MAX_LINES: u64 = 5_000;
pub const MAX_NAME: usize = 64;
pub const DEFAULT_JOBS_DIR: &str = "~/.orchestra-jobs";
pub const MAX_INDEX: usize = 500;

// ---------- ids, names and folders ----------

/// `j-YYYYMMDD-HHMMSS-xxxxxx` (UTC + 24 random bits).
pub fn new_id(now_ms: u128, rand: u32) -> String {
    let ts = super::super::rfc3339_utc(now_ms); // 2026-12-08T10:11:12Z
    let digits: String = ts.chars().filter(|c| c.is_ascii_digit()).take(14).collect();
    format!("j-{}-{}-{:06x}", &digits[..8], &digits[8..14], rand & 0xff_ffff)
}

pub fn valid_id(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 24
        && s.starts_with("j-")
        && b[2..10].iter().all(u8::is_ascii_digit)
        && b[10] == b'-'
        && b[11..17].iter().all(u8::is_ascii_digit)
        && b[17] == b'-'
        && b[18..24].iter().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
}

pub fn valid_name(s: &str) -> bool {
    !s.trim().is_empty() && s.chars().count() <= MAX_NAME && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-' | ':'))
}

/// Shell expression for the jobs folder (`~/x` → `"$HOME"/'x'`, `/x` → `'/x'`). Conservative charset, no `..`.
pub fn base_expr(dir: &str) -> Result<String, String> {
    let ok_chars = dir.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | '~'));
    let rest = if let Some(r) = dir.strip_prefix("~/") {
        r
    } else if let Some(r) = dir.strip_prefix('/') {
        r
    } else {
        return Err("jobsDir must start with / or ~/".into());
    };
    if !ok_chars || rest.contains('~') || rest.split('/').any(|p| p == ".." || p == ".") || rest.trim_matches('/').is_empty() || dir.len() > 200 {
        return Err("jobsDir has characters or parts that are not allowed".into());
    }
    let rest = rest.trim_end_matches('/');
    Ok(if dir.starts_with('~') { format!("\"$HOME\"/{}", sq(rest)) } else { sq(&format!("/{rest}")) })
}

/// Remote working folder for the command, same rules as the jobs folder but any printable path (it travels base64).
pub fn valid_cwd(s: &str) -> bool {
    !s.is_empty() && s.len() <= 1024 && (s.starts_with('/') || s.starts_with("~/") || s == "~") && !s.chars().any(|c| c.is_control())
}

/// Single-quoted shell word.
pub fn sq(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::with_capacity(data.len().div_ceil(3) * 4);
    for ch in data.chunks(3) {
        let n = match ch.len() {
            3 => (ch[0] as u32) << 16 | (ch[1] as u32) << 8 | ch[2] as u32,
            2 => (ch[0] as u32) << 16 | (ch[1] as u32) << 8,
            _ => (ch[0] as u32) << 16,
        };
        o.push(T[(n >> 18) as usize & 63] as char);
        o.push(T[(n >> 12) as usize & 63] as char);
        o.push(if ch.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        o.push(if ch.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    o
}

// ---------- remote scripts ----------

/// Shell functions shared by every script: `orch_alive <dir>` and `orch_st <dir>` (key=value lines).
const FUNCS: &str = r#"orch_alive() {
  p=$(cat "$1/pid" 2>/dev/null)
  [ -n "$p" ] || return 1
  kill -0 "$p" 2>/dev/null || return 1
  if [ -r "/proc/$p/environ" ]; then
    tr '\000' '\n' < "/proc/$p/environ" 2>/dev/null | grep -qx "ORCHESTRA_JOB=${1##*/}" || return 1
  fi
  return 0
}
orch_st() {
  if orch_alive "$1"; then a=1; else a=0; fi
  printf 'id=%s\n' "${1##*/}"
  printf 'pid=%s\n' "$(cat "$1/pid" 2>/dev/null)"
  printf 'alive=%s\n' "$a"
  printf 'start=%s\n' "$(cat "$1/start" 2>/dev/null)"
  printf 'end=%s\n' "$(cat "$1/end" 2>/dev/null)"
  printf 'exit=%s\n' "$(cat "$1/exit" 2>/dev/null)"
  printf 'stopped=%s\n' "$(cat "$1/stopped" 2>/dev/null)"
  printf 'size=%s\n' "$(wc -c < "$1/out.log" 2>/dev/null | tr -d ' ')"
  printf 'name=%s\n' "$(head -c 200 "$1/name" 2>/dev/null | tr -d '\n\r')"
  printf 'now=%s\n' "$(date +%s)"
}
"#;

/// Wrapper run detached on the host. `$1` = job folder.
const RUN: &str = r#"d=$1
echo $$ > "$d/pid.tmp" && mv "$d/pid.tmp" "$d/pid"
date +%s > "$d/start"
"${SHELL:-/bin/sh}" "$d/cmd" < /dev/null >> "$d/out.log" 2>&1
c=$?
date +%s > "$d/end"
echo "$c" > "$d/exit.tmp" && mv "$d/exit.tmp" "$d/exit"
"#;

fn head(base: &str, id: &str) -> String {
    format!("b={base}\nd=\"$b\"/{id}\n{FUNCS}")
}

/// Starts the job and prints `ORCH_OK` + its status, or `ORCH_ERR <why>`. Also prunes finished jobs older than `keep_days`.
pub fn start_script(base: &str, id: &str, cmd: &str, name: Option<&str>, cwd: Option<&str>, keep_days: u32) -> String {
    let mut s = head(base, id);
    s.push_str("umask 077\n");
    s.push_str("command -v setsid >/dev/null 2>&1 || { echo 'ORCH_ERR setsid is not installed on this host'; exit 3; }\n");
    s.push_str("command -v base64 >/dev/null 2>&1 || { echo 'ORCH_ERR base64 is not installed on this host'; exit 3; }\n");
    s.push_str("mkdir -p \"$b\" && mkdir \"$d\" || { echo 'ORCH_ERR could not create the job folder'; exit 3; }\n");
    s.push_str(&format!("printf '%s' '{}' | base64 -d > \"$d/cmd\" || {{ rm -rf \"$d\"; echo 'ORCH_ERR could not write the command'; exit 3; }}\n", b64(cmd.as_bytes())));
    if let Some(n) = name {
        s.push_str(&format!("printf '%s' '{}' | base64 -d > \"$d/name\"\n", b64(n.as_bytes())));
    }
    s.push_str(&format!("cat > \"$d/run\" <<'ORCH_RUN_EOF'\n{RUN}ORCH_RUN_EOF\n"));
    s.push_str(": > \"$d/out.log\"\n");
    match cwd {
        Some(c) => {
            let expr = match c.strip_prefix("~/") {
                Some(rest) => format!("\"$HOME\"/\"$(printf '%s' '{}' | base64 -d)\"", b64(rest.as_bytes())),
                None if c == "~" => "\"$HOME\"".to_string(),
                None => format!("\"$(printf '%s' '{}' | base64 -d)\"", b64(c.as_bytes())),
            };
            s.push_str(&format!("cd {expr} 2>/dev/null || {{ rm -rf \"$d\"; echo 'ORCH_ERR the working folder (cwd) does not exist on the host'; exit 3; }}\n"));
        }
        None => s.push_str("cd \"$HOME\" 2>/dev/null || cd /\n"),
    }
    s.push_str(&format!("ORCHESTRA_JOB={id} setsid nohup sh \"$d/run\" \"$d\" < /dev/null > /dev/null 2>&1 &\n"));
    s.push_str("i=0; while [ ! -s \"$d/pid\" ] && [ $i -lt 40 ]; do sleep 0.1 2>/dev/null || sleep 1; i=$((i+1)); done\n");
    // Pruning: only `j-*` folders directly under the jobs folder, older than N days, and not running.
    s.push_str(&format!(
        "find \"$b\" -mindepth 1 -maxdepth 1 -type d -name 'j-*' -mtime +{keep_days} 2>/dev/null | while read -r x; do \
         orch_alive \"$x\" || rm -rf -- \"$x\"; done\n"
    ));
    s.push_str("echo ORCH_OK\norch_st \"$d\"\n");
    s
}

pub fn status_script(base: &str, id: &str) -> String {
    format!("{}[ -d \"$d\" ] || {{ echo ORCH_NOJOB; exit 0; }}\norch_st \"$d\"\n", head(base, id))
}

/// Tail: from `offset` (raw bytes) up to `max` bytes, or the last `lines` lines (capped at `max` bytes) of a snapshot.
pub fn tail_script(base: &str, id: &str, offset: Option<u64>, lines: u64, max: u64) -> String {
    let mut s = status_script(base, id);
    match offset {
        Some(off) => s.push_str(&format!("echo ORCH_DATA\ntail -c +{} \"$d/out.log\" 2>/dev/null | head -c {max}\n", off + 1)),
        None => s.push_str(&format!(
            "n=$(wc -c < \"$d/out.log\" 2>/dev/null | tr -d ' '); echo \"snap=${{n:-0}}\"\necho ORCH_DATA\n\
             head -c \"${{n:-0}}\" \"$d/out.log\" 2>/dev/null | tail -n {lines} | tail -c {max}\n"
        )),
    }
    s
}

pub fn stop_script(base: &str, id: &str) -> String {
    let mut s = head(base, id);
    s.push_str("[ -d \"$d\" ] || { echo ORCH_NOJOB; exit 0; }\n");
    s.push_str(
        r#"if orch_alive "$d"; then
  p=$(cat "$d/pid")
  date +%s > "$d/stopped"
  kill -TERM -- "-$p" 2>/dev/null || kill -TERM "$p" 2>/dev/null
  i=0; while kill -0 -- "-$p" 2>/dev/null && [ $i -lt 50 ]; do sleep 0.1 2>/dev/null || sleep 1; i=$((i+1)); done
  if kill -0 -- "-$p" 2>/dev/null; then kill -KILL -- "-$p" 2>/dev/null; echo ORCH_KILLED; else echo ORCH_STOPPED; fi
else
  echo ORCH_NOTRUNNING
fi
orch_st "$d"
"#,
    );
    s
}

pub fn list_script(base: &str) -> String {
    format!(
        "b={base}\n{FUNCS}for x in \"$b\"/j-*; do [ -d \"$x\" ] || continue; orch_st \"$x\"; echo ORCH_END; done\necho ORCH_LIST_DONE\n"
    )
}

// ---------- parsing ----------

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteState {
    pub id: String,
    pub pid: Option<u32>,
    pub alive: bool,
    pub start: Option<u64>,
    pub end: Option<u64>,
    pub exit: Option<i32>,
    pub stopped: Option<u64>,
    pub size: u64,
    pub name: Option<String>,
    pub now: Option<u64>,
}

impl RemoteState {
    /// `running` | `exited` | `stopped` | `starting` | `lost` (died without recording an exit code, e.g. a reboot).
    pub fn state(&self) -> &'static str {
        if self.exit.is_some() {
            "exited"
        } else if self.stopped.is_some() && !self.alive {
            "stopped"
        } else if self.alive {
            "running"
        } else if self.pid.is_none() && matches!((self.now, self.start), (Some(_), None)) {
            "starting"
        } else {
            "lost"
        }
    }
    pub fn elapsed_secs(&self) -> Option<u64> {
        let s = self.start?;
        let e = self.end.or(if self.alive { self.now } else { self.stopped.or(self.now) })?;
        Some(e.saturating_sub(s))
    }
}

/// key=value lines → state. Unknown keys and bad numbers are ignored (remote data).
pub fn parse_state(text: &str) -> RemoteState {
    let mut st = RemoteState::default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim();
        let num = || v.parse::<u64>().ok();
        match k {
            "id" => st.id = v.chars().take(40).collect(),
            "pid" => st.pid = v.parse().ok(),
            "alive" => st.alive = v == "1",
            "start" => st.start = num(),
            "end" => st.end = num(),
            "exit" => st.exit = v.parse().ok(),
            "stopped" => st.stopped = num(),
            "size" => st.size = num().unwrap_or(0),
            "name" => st.name = (!v.is_empty()).then(|| v.chars().take(MAX_NAME).collect()),
            "now" => st.now = num(),
            _ => {}
        }
    }
    st
}

/// Splits the output of `job_list`: one block per job, ended by `ORCH_END`. Only blocks with a valid id are kept.
pub fn parse_list(text: &str) -> Vec<RemoteState> {
    text.split("ORCH_END").map(parse_state).filter(|s| valid_id(&s.id)).collect()
}

/// Output of `tail_script`: (header, raw data). `None` if the marker is missing.
pub fn split_tail(out: &[u8]) -> Option<(String, &[u8])> {
    let marker = b"ORCH_DATA\n";
    let pos = out.windows(marker.len()).position(|w| w == marker)?;
    Some((String::from_utf8_lossy(&out[..pos]).into_owned(), &out[pos + marker.len()..]))
}

/// How many bytes of `data` to hand out so the next read does not start in the middle of a UTF-8 character. Only a
/// trailing INCOMPLETE sequence (≤ 3 bytes) is held back; invalid bytes elsewhere are passed through (shown lossy).
pub fn utf8_safe_len(data: &[u8]) -> usize {
    match std::str::from_utf8(data) {
        Ok(_) => data.len(),
        Err(e) if e.error_len().is_none() && data.len() - e.valid_up_to() <= 3 => e.valid_up_to(),
        Err(_) => {
            // Invalid byte somewhere; still avoid cutting a final multi-byte character.
            let tail_start = data.len().saturating_sub(3);
            for i in (tail_start..data.len()).rev() {
                let b = data[i];
                if b & 0xC0 == 0x80 {
                    continue;
                }
                let need = if b >= 0xF0 { 4 } else if b >= 0xE0 { 3 } else if b >= 0xC0 { 2 } else { 1 };
                return if data.len() - i < need { i } else { data.len() };
            }
            data.len()
        }
    }
}

/// Offsets of one `job_tail` call: the data handed out and the next offset to ask for.
pub fn next_offset(from: u64, raw_len: usize, safe_len: usize) -> u64 {
    debug_assert!(safe_len <= raw_len);
    from + safe_len as u64
}

// ---------- local index ----------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct IndexEntry {
    pub id: String,
    pub host_id: String,
    pub host_name: String,
    #[serde(default)]
    pub name: Option<String>,
    pub started_ms: u64,
    /// Jobs folder used when it was started (the setting may change later).
    pub jobs_dir: String,
    #[serde(default)]
    pub last_state: Option<String>,
    #[serde(default)]
    pub cmd_head: Option<String>,
}

pub fn load_index(path: &Path) -> Vec<IndexEntry> {
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    let v: Vec<IndexEntry> = serde_json::from_str(&text).unwrap_or_default();
    v.into_iter().filter(|e| valid_id(&e.id)).collect()
}

/// Keeps entries newer than `keep_days`, or still running, newest last, at most `MAX_INDEX`.
pub fn prune_index(v: &mut Vec<IndexEntry>, now_ms: u64, keep_days: u32) {
    let limit = now_ms.saturating_sub(u64::from(keep_days) * 86_400_000);
    v.retain(|e| e.started_ms >= limit || e.last_state.as_deref() == Some("running"));
    let mut seen = BTreeMap::new();
    for (i, e) in v.iter().enumerate() {
        seen.insert(e.id.clone(), i);
    }
    let keep: Vec<usize> = seen.into_values().collect();
    let mut out: Vec<IndexEntry> = keep.into_iter().map(|i| v[i].clone()).collect();
    out.sort_by_key(|e| e.started_ms);
    if out.len() > MAX_INDEX {
        out.drain(..out.len() - MAX_INDEX);
    }
    *v = out;
}

pub fn save_index(path: &Path, v: &[IndexEntry]) -> Result<(), String> {
    let text = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_well_formed_and_validated() {
        let id = new_id(1_765_188_672_000, 0xabcdef12);
        assert!(valid_id(&id), "{id}");
        assert_eq!(id, "j-20251208-101112-cdef12");
        for bad in ["", "j-20251208-101112-cdef1", "j-20251208-101112-CDEF12", "j-2025120x-101112-cdef12", "j-20251208_101112-cdef12", "x-20251208-101112-cdef12", "j-20251208-101112-cdef12/..", "j-20251208-101112-cdef12 ;rm"] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn names_cwd_and_jobs_dir_are_validated() {
        assert!(valid_name("build 1.2_x-y"));
        for bad in ["", "   ", "a;b", "a\nb", "$(x)", &"x".repeat(65)] {
            assert!(!valid_name(bad), "{bad}");
        }
        assert_eq!(base_expr("~/.orchestra-jobs").unwrap(), "\"$HOME\"/'.orchestra-jobs'");
        assert_eq!(base_expr("/srv/orchestra-jobs-test/jobs/").unwrap(), "'/srv/orchestra-jobs-test/jobs'");
        for bad in ["", "rel/dir", "/", "~/", "/a/../b", "/a b", "/a;rm", "/a/$(x)", "~/a/~b", "/a/'b"] {
            assert!(base_expr(bad).is_err(), "{bad}");
        }
        assert!(valid_cwd("/srv/x y"));
        assert!(valid_cwd("~/proj"));
        assert!(!valid_cwd("rel"));
        assert!(!valid_cwd("/a\nb"));
    }

    #[test]
    fn b64_matches_reference() {
        assert_eq!(b64(b""), "");
        assert_eq!(b64(b"f"), "Zg==");
        assert_eq!(b64(b"fo"), "Zm8=");
        assert_eq!(b64(b"foo"), "Zm9v");
        assert_eq!(b64(b"echo 'a b'; rm -rf \"$X\"\n"), "ZWNobyAnYSBiJzsgcm0gLXJmICIkWCIK");
    }

    #[test]
    fn scripts_never_carry_the_raw_command_or_name() {
        let cmd = "echo 'EVIL' ; $(touch /tmp/pwn) `id` \"q\"";
        let s = start_script("'/srv/j'", "j-20251208-101112-cdef12", cmd, Some("my job"), Some("/srv/x y"), 7);
        assert!(!s.contains("EVIL") && !s.contains("touch") && !s.contains("my job") && !s.contains("x y"));
        assert!(s.contains(&b64(cmd.as_bytes())));
        assert!(s.contains("ORCHESTRA_JOB=j-20251208-101112-cdef12 setsid nohup sh"));
        assert!(s.contains("< /dev/null > /dev/null 2>&1 &"), "detached from the ssh session");
        assert!(s.contains("-name 'j-*' -mtime +7"));
        // Every script starts from the same validated folder and id.
        for s in [status_script("'/srv/j'", "j-20251208-101112-cdef12"), stop_script("'/srv/j'", "j-20251208-101112-cdef12"), tail_script("'/srv/j'", "j-20251208-101112-cdef12", Some(10), 50, 100)] {
            assert!(s.starts_with("b='/srv/j'\nd=\"$b\"/j-20251208-101112-cdef12\n"));
        }
        assert!(tail_script("'/srv/j'", "j-20251208-101112-cdef12", Some(10), 50, 100).contains("tail -c +11 \"$d/out.log\" 2>/dev/null | head -c 100"));
        assert!(tail_script("'/srv/j'", "j-20251208-101112-cdef12", None, 50, 100).contains("| tail -n 50 | tail -c 100"));
        assert!(stop_script("'/srv/j'", "j-20251208-101112-cdef12").contains("kill -TERM -- \"-$p\""));
    }

    #[test]
    fn state_parsing_and_classification() {
        let running = parse_state("id=j-20251208-101112-cdef12\npid=4242\nalive=1\nstart=100\nend=\nexit=\nstopped=\nsize=77\nname=build\nnow=160\n");
        assert_eq!(running.state(), "running");
        assert_eq!(running.pid, Some(4242));
        assert_eq!(running.size, 77);
        assert_eq!(running.name.as_deref(), Some("build"));
        assert_eq!(running.elapsed_secs(), Some(60));
        let exited = parse_state("pid=1\nalive=0\nstart=100\nend=130\nexit=2\nsize=5\nnow=999");
        assert_eq!(exited.state(), "exited");
        assert_eq!(exited.exit, Some(2));
        assert_eq!(exited.elapsed_secs(), Some(30));
        let stopped = parse_state("pid=1\nalive=0\nstart=100\nstopped=140\nnow=999");
        assert_eq!(stopped.state(), "stopped");
        assert_eq!(stopped.elapsed_secs(), Some(40));
        let lost = parse_state("pid=1\nalive=0\nstart=100\nnow=999");
        assert_eq!(lost.state(), "lost");
        let starting = parse_state("pid=\nalive=0\nstart=\nnow=5");
        assert_eq!(starting.state(), "starting");
        // A stop that raced with the end: the exit code wins.
        assert_eq!(parse_state("alive=0\nexit=0\nstopped=5").state(), "exited");
        // Garbage is ignored, not trusted.
        let g = parse_state("pid=abc\nalive=yes\nsize=-3\nexit=x\nevil line\n=\n");
        assert_eq!(g, RemoteState { ..Default::default() });
        let list = parse_list("id=j-20251208-101112-cdef12\nalive=1\nORCH_END\nid=bogus\nORCH_END\nid=j-20251208-101113-000001\nexit=0\nORCH_END\nORCH_LIST_DONE\n");
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].state(), "exited");
    }

    #[test]
    fn tail_offsets_hold_back_partial_utf8() {
        let (h, data) = split_tail(b"id=x\nsize=10\nORCH_DATA\nab\xc3").unwrap();
        assert!(h.contains("size=10"));
        assert_eq!(data, b"ab\xc3");
        // "é" = C3 A9 cut in the middle: hand out 2 bytes, next read starts at the C3.
        assert_eq!(utf8_safe_len(data), 2);
        assert_eq!(next_offset(100, data.len(), utf8_safe_len(data)), 102);
        assert_eq!(utf8_safe_len("añ€😀".as_bytes()), "añ€😀".len());
        let e = "x😀".as_bytes();
        for cut in 2..e.len() {
            assert_eq!(utf8_safe_len(&e[..cut]), 1, "cut {cut}");
        }
        // Invalid byte in the middle plus a partial char at the end: still never split the last char.
        assert_eq!(utf8_safe_len(b"a\xffb\xe2\x82"), 3);
        assert_eq!(utf8_safe_len(b"a\xffb"), 3);
        assert_eq!(utf8_safe_len(b""), 0);
        assert!(split_tail(b"no marker").is_none());
        // Data containing the marker text later is kept whole (only the first marker splits).
        let (_, d) = split_tail(b"h=1\nORCH_DATA\nline ORCH_DATA\nmore").unwrap();
        assert_eq!(d, b"line ORCH_DATA\nmore");
    }

    #[test]
    fn index_prunes_old_finished_jobs_and_dedups() {
        let e = |id: &str, ms: u64, st: &str| IndexEntry {
            id: id.into(),
            host_id: "h".into(),
            host_name: "H".into(),
            name: None,
            started_ms: ms,
            jobs_dir: DEFAULT_JOBS_DIR.into(),
            last_state: Some(st.into()),
            cmd_head: None,
        };
        let day = 86_400_000u64;
        let now = 100 * day;
        let mut v = vec![
            e("j-20251208-101112-000001", now - 10 * day, "exited"),
            e("j-20251208-101112-000002", now - 10 * day, "running"),
            e("j-20251208-101112-000003", now - day, "exited"),
            e("j-20251208-101112-000003", now - day, "stopped"),
        ];
        prune_index(&mut v, now, 7);
        let ids: Vec<&str> = v.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["j-20251208-101112-000002", "j-20251208-101112-000003"]);
        assert_eq!(v[1].last_state.as_deref(), Some("stopped"), "the latest record of an id wins");
    }
}
