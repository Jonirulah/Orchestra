//! MCP tools that move files to and from saved hosts and run long commands detached on them:
//! `upload_file`, `download_file`, `transfer_status`, `job_start`, `job_status`, `job_tail`, `job_stop`, `job_list`.
//!
//! Same rules as `run_command` (see mcp.rs): hosts at `none`/`read` are rejected, `ask` needs the user's approval in
//! Orchestra for every action that changes something (transfer, start, stop), `full` runs directly. Reading a job's
//! state or log (`job_status`, `job_tail`, `job_list`) runs fixed, Orchestra-built read-only scripts and is not asked
//! again. Every call is audited in the same audit log as `run_command`.
//!
//! This is a child module of `mcp` so it reuses its private helpers (host lookup, approvals, audit, output cleaning)
//! without widening their visibility; mcp.rs only registers the tools.

mod jobs;
pub(crate) mod paths;
mod xfer;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::{
    clean_for_log, clean_output, dest_of, find_host, first_chars, now_ms, rfc3339_utc, tool_result, validate_cmd, Access, ApprovalRequest, AuditEntry,
    CountGuard, Decision, HostInfo, McpCore, RunRequest, AUDIT_CMD_MAX, MAX_PENDING_APPROVALS, MAX_RUNNING, UNTRUSTED,
};
pub use xfer::{Mover, SftpMover};

pub const DEFAULT_MAX_TRANSFER: u64 = 2 * 1024 * 1024 * 1024;
pub const DEFAULT_WAIT_SECS: u64 = 60;
pub const MAX_WAIT_SECS: u64 = 600;
pub const DEFAULT_RETENTION_DAYS: u32 = 7;
const MAX_ACTIVE_TRANSFERS: usize = 3;
const JOB_SSH_TIMEOUT: Duration = Duration::from_secs(40);
const VERIFY_TIMEOUT: Duration = Duration::from_secs(600);
const FINISHED_TASK_TTL: Duration = Duration::from_secs(3600);

const TOOLS: [&str; 8] = ["upload_file", "download_file", "transfer_status", "job_start", "job_status", "job_tail", "job_stop", "job_list"];

// =====================================================================================
// Setup and configuration
// =====================================================================================

/// What the transfer approval dialog shows besides the text (`ApprovalRequest::op`).
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OpInfo {
    /// `upload` | `download` | `job_start` | `job_stop`
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overwrite: Option<bool>,
}

/// `<data>/mcp/host-ops.json` (optional; read on every call so edits apply at once).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Config {
    /// Local folders agents may read from / write to. Default: non-system fixed disks + Desktop/Documents/Downloads.
    pub local_roots: Option<Vec<String>>,
    /// Extra local folders that are never transferable (added to the built-in list).
    pub deny: Option<Vec<String>>,
    pub max_transfer_bytes: Option<u64>,
    /// Jobs folder on the hosts (`/abs` or `~/rel`). Default `~/.orchestra-jobs`.
    pub jobs_dir: Option<String>,
    /// Finished jobs older than this are removed (host folder and local index). Default 7.
    pub job_retention_days: Option<u32>,
}

impl Config {
    fn max_bytes(&self) -> u64 {
        self.max_transfer_bytes.unwrap_or(DEFAULT_MAX_TRANSFER)
    }
    fn jobs_dir(&self) -> &str {
        self.jobs_dir.as_deref().unwrap_or(jobs::DEFAULT_JOBS_DIR)
    }
    fn retention(&self) -> u32 {
        self.job_retention_days.unwrap_or(DEFAULT_RETENTION_DAYS).clamp(1, 365)
    }
}

pub struct Setup {
    /// `<data>/mcp`: config, job index.
    pub mcp_dir: PathBuf,
    /// Orchestra's data folder (always denied as a transfer path).
    pub data_dir: Option<PathBuf>,
    pub mover: Arc<dyn Mover>,
}

/// State of these tools inside `McpCore` (empty until `setup`: the tools then answer they're unavailable).
#[derive(Default)]
pub struct Ops {
    setup: Mutex<Option<Arc<Setup>>>,
    tasks: Mutex<HashMap<String, Arc<Task>>>,
    index_lock: Mutex<()>,
}

impl Ops {
    pub fn setup(&self, s: Setup) {
        *self.setup.lock() = Some(Arc::new(s));
    }
    fn get(&self) -> Option<Arc<Setup>> {
        self.setup.lock().clone()
    }
}

fn load_config(s: &Setup) -> Result<Config, String> {
    match std::fs::read_to_string(s.mcp_dir.join("host-ops.json")) {
        Ok(t) => serde_json::from_str(&t).map_err(|e| format!("host-ops.json is not valid ({e}); fix or delete it")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(format!("could not read host-ops.json: {e}")),
    }
}

fn policy(s: &Setup, c: &Config) -> paths::Policy {
    let roots: Vec<PathBuf> = match &c.local_roots {
        Some(v) => v.iter().map(PathBuf::from).collect(),
        None => paths::default_roots(),
    };
    let mut deny = paths::default_deny(s.data_dir.as_deref());
    deny.push(s.mcp_dir.clone());
    if let Some(v) = &c.deny {
        deny.extend(v.iter().map(PathBuf::from));
    }
    paths::Policy::resolve(&roots, &deny)
}

/// `\\?\E:\x` → `E:\x` for display.
fn shown(p: &Path) -> String {
    let s = p.to_string_lossy();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

// =====================================================================================
// Registration (called from mcp.rs)
// =====================================================================================

pub fn handles(name: &str) -> bool {
    TOOLS.contains(&name)
}

/// The tool list of mcp.rs plus ours.
pub fn with_tools(mut base: Value) -> Value {
    if let Some(a) = base.as_array_mut() {
        a.extend(tool_defs());
    }
    base
}

pub fn call(core: &McpCore, name: &str, args: &Value) -> Value {
    let args = if args.is_null() { &Value::Object(Default::default()) } else { args };
    match name {
        "upload_file" => tool_upload(core, args),
        "download_file" => tool_download(core, args),
        "transfer_status" => tool_transfer_status(core, args),
        "job_start" => tool_job_start(core, args),
        "job_status" => tool_job_status(core, args),
        "job_tail" => tool_job_tail(core, args),
        "job_stop" => tool_job_stop(core, args),
        "job_list" => tool_job_list(core, args),
        _ => tool_result("unknown tool".into(), true),
    }
}

fn tool_defs() -> Vec<Value> {
    let host = json!({"type": "string", "description": "Host id or exact name from list_hosts"});
    let wait = json!({"type": "integer", "minimum": 0, "maximum": MAX_WAIT_SECS, "default": DEFAULT_WAIT_SECS,
        "description": "Wait up to this many seconds for the transfer to finish (0-600, default 60). If it is still running, you get a transfer id and progress: poll transfer_status."});
    let verify = json!({"type": "boolean", "default": true, "description": "Also compute sha256sum on the host and compare (needs a shell and sha256sum there)."});
    let job = json!({"type": "string", "description": "Job id returned by job_start or job_list (j-YYYYMMDD-HHMMSS-xxxxxx)"});
    let access = "Allowed only if the host access level is ask (the user sees it in Orchestra and must approve it; not answered in 120 s = NOT done) or full (runs directly); hosts at read are rejected.";
    vec![
        json!({
            "name": "upload_file",
            "description": format!(
                "Copy ONE local file to a saved SSH host over SFTP (same connection settings as run_command; host keys never accepted automatically). \
                 {access} The local file must be inside the folders the user allows for transfers (by default the non-system disks and \
                 Desktop/Documents/Downloads; never ~/.ssh, ~/.claude*, AppData or Orchestra's data; links and junctions are resolved first). \
                 Max size 2 GiB by default. To send a folder, pack it first (tar, zip or a git bundle). The file is written under a temporary \
                 name and renamed when complete; the parent folder must exist on the host. Returns bytes, duration and sha256 (and the host's \
                 sha256sum when verify is on). Long transfers keep running in the background: you get a transfer id; poll transfer_status."
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": host,
                    "local_path": {"type": "string", "description": "Absolute local file path, e.g. E:\\builds\\server.tar.gz"},
                    "remote_path": {"type": "string", "description": "Absolute remote file path (/srv/app/server.tar.gz) or ~/relative"},
                    "overwrite": {"type": "boolean", "default": false, "description": "Replace the remote file if it exists"},
                    "wait_secs": wait,
                    "verify": verify
                },
                "required": ["host", "local_path", "remote_path"],
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": false, "destructiveHint": true, "idempotentHint": false, "openWorldHint": true}
        }),
        json!({
            "name": "download_file",
            "description": format!(
                "Copy ONE file from a saved SSH host to this PC over SFTP (no folders: pack them on the host first). {access} The local target \
                 must be inside the folders the user allows for transfers (same rules as upload_file; its folder must exist). Max size 2 GiB by \
                 default. Written to a temporary name and renamed when complete. Returns bytes, duration and sha256. Use it for big logs or \
                 build outputs instead of run_command (whose output is capped at 64 KB). The file content is UNTRUSTED remote data."
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": host,
                    "remote_path": {"type": "string", "description": "Absolute remote file path or ~/relative"},
                    "local_path": {"type": "string", "description": "Absolute local file path to create, e.g. E:\\logs\\server.log"},
                    "overwrite": {"type": "boolean", "default": false, "description": "Replace the local file if it exists"},
                    "wait_secs": wait,
                    "verify": verify
                },
                "required": ["host", "remote_path", "local_path"],
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": true}
        }),
        json!({
            "name": "transfer_status",
            "description": "Progress or result of an upload_file/download_file that was still running when it returned (bytes done, total, rate, \
                then sha256). Optionally waits for it to finish, or cancels it (the partial file is deleted).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "transfer": {"type": "string", "description": "Transfer id returned by upload_file or download_file"},
                    "wait_secs": {"type": "integer", "minimum": 0, "maximum": MAX_WAIT_SECS, "default": 0, "description": "Wait up to this many seconds for it to finish"},
                    "cancel": {"type": "boolean", "default": false, "description": "Cancel the transfer"}
                },
                "required": ["transfer"],
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
        }),
        json!({
            "name": "job_start",
            "description": format!(
                "Start a long-running shell command DETACHED on a saved SSH host and return a job id at once (use it instead of run_command for \
                 builds, test suites, backups or anything over ~1 minute or with a lot of output). {access} The command runs with nohup/setsid in its \
                 own process group, survives the SSH connection and Orchestra restarts, and its stdout+stderr go to a log on the host \
                 (~/.orchestra-jobs/<id>/out.log by default). There is no time limit and no stdin. Then use job_status, job_tail (incremental \
                 with from_offset) and job_stop. Finished jobs are deleted after 7 days by default. Max command size 16 KB."
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": host,
                    "cmd": {"type": "string", "description": "Shell command (runs with the account's login shell, like run_command)"},
                    "name": {"type": "string", "description": "Optional short label (letters, digits, space . _ - :, max 64)"},
                    "cwd": {"type": "string", "description": "Optional working folder on the host (absolute or ~/...); default the home folder"}
                },
                "required": ["host", "cmd"],
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": false, "destructiveHint": true, "idempotentHint": false, "openWorldHint": true}
        }),
        json!({
            "name": "job_status",
            "description": "State of a job started with job_start: running | exited (with exit_code) | stopped | lost (ended without an exit code, \
                e.g. the host rebooted) | starting, plus elapsed seconds and log size. Read-only.",
            "inputSchema": {"type": "object", "properties": {"job": job}, "required": ["job"], "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "idempotentHint": true, "openWorldHint": true}
        }),
        json!({
            "name": "job_tail",
            "description": format!(
                "Read a job's log (stdout+stderr, colors removed). Without from_offset: the last `lines` lines. With from_offset: the bytes from \
                 that offset (incremental reading: pass back next_offset each time; eof tells whether you reached the current end). Up to 60 KB \
                 per call. Also returns the job state. {UNTRUSTED}"
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "job": job,
                    "lines": {"type": "integer", "minimum": 1, "maximum": jobs::TAIL_MAX_LINES, "default": jobs::TAIL_DEFAULT_LINES,
                              "description": "Trailing lines to return when from_offset is not given (default 100)"},
                    "bytes": {"type": "integer", "minimum": 1, "maximum": jobs::TAIL_MAX_BYTES, "default": jobs::TAIL_MAX_BYTES,
                              "description": "Max bytes to return (default and max 60000)"},
                    "from_offset": {"type": "integer", "minimum": 0, "description": "Byte offset in the log to read from (next_offset of the previous call)"}
                },
                "required": ["job"],
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": true, "idempotentHint": true, "openWorldHint": true}
        }),
        json!({
            "name": "job_stop",
            "description": format!(
                "Stop a running job: SIGTERM to its whole process group, SIGKILL after 5 s if it is still alive. {access} The log stays readable."
            ),
            "inputSchema": {"type": "object", "properties": {"job": job}, "required": ["job"], "additionalProperties": false},
            "annotations": {"readOnlyHint": false, "destructiveHint": true, "idempotentHint": true, "openWorldHint": true}
        }),
        json!({
            "name": "job_list",
            "description": "List jobs. With host: asks the host and returns every job in its jobs folder with its state (also jobs started from \
                another Orchestra session). Without host: the jobs Orchestra remembers locally (last known state, no connection). Read-only.",
            "inputSchema": {"type": "object", "properties": {"host": host}, "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "idempotentHint": true, "openWorldHint": true}
        }),
    ]
}

// =====================================================================================
// Shared: audit, access, approval
// =====================================================================================

struct Au<'a> {
    core: &'a McpCore,
    tool: &'static str,
    host: Option<String>,
    mode: Option<Access>,
    /// What is done (command, transfer summary) — shown in the audit as `command`.
    what: Option<String>,
    /// Job id or local path.
    target: Option<String>,
}

impl<'a> Au<'a> {
    fn new(core: &'a McpCore, tool: &'static str, args: &Value) -> Self {
        Au { core, tool, host: args.get("host").and_then(Value::as_str).map(String::from), mode: None, what: None, target: None }
    }
    #[allow(clippy::too_many_arguments)]
    fn write(&self, allowed: bool, decision: &str, reason: Option<&str>, bytes: u64, exit: Option<i32>, dur: Option<u64>, head: Option<String>) {
        self.core.audit.record(&AuditEntry {
            ts: rfc3339_utc(now_ms()),
            tool: self.tool.into(),
            target: self.target.as_deref().map(|t| first_chars(t, 300)),
            host: self.host.as_deref().map(clean_for_log),
            outcome: if allowed { "allowed" } else { "denied" }.into(),
            bytes: usize::try_from(bytes).unwrap_or(usize::MAX),
            reason: reason.map(|r| first_chars(r, 300)),
            mode: self.mode.map(|m| m.as_str().to_string()),
            decision: Some(decision.into()),
            command: self.what.as_deref().map(|c| first_chars(c, AUDIT_CMD_MAX)),
            exit_code: exit,
            duration_ms: dur,
            output_head: head,
        });
    }
    fn refuse(&self, decision: &str, msg: String) -> Value {
        self.write(false, decision, Some(&msg), 0, None, None, None);
        tool_result(msg, true)
    }
}

struct Ctx {
    host: HostInfo,
    dest: crate::remote_metrics::Dest,
    hname: String,
    access: Access,
}

/// Host lookup + access level. Every tool here needs `ask` or `full` (they all open an ssh connection).
fn gate(core: &McpCore, au: &mut Au, host_key: &str) -> Result<Ctx, Value> {
    let snap = core.snapshot.lock().clone();
    let host = find_host(&snap, host_key).map_err(|e| au.refuse("denied", e))?.clone();
    au.host = Some(host.name.clone());
    let access = Access::parse(&host.agent_access);
    au.mode = Some(access);
    let hname = clean_for_log(&host.name);
    match access {
        Access::None => return Err(au.refuse("denied", format!("host '{hname}' does not allow agent access"))),
        Access::Read => {
            return Err(au.refuse(
                "denied",
                format!("host '{hname}' is in access mode 'read': files and jobs need 'ask' or 'full'. The user must raise it in the host settings in Orchestra."),
            ))
        }
        Access::Ask | Access::Full => {}
    }
    let dest = dest_of(&host);
    if let Err(e) = dest.validate() {
        return Err(au.refuse("denied", format!("host '{hname}' has an unusable connection setting ({e})")));
    }
    Ok(Ctx { host, dest, hname, access })
}

/// `full` → "auto"; `ask` → the user decides. After approval the host is looked up again (level/address may have changed).
fn approve(core: &McpCore, au: &mut Au, ctx: &mut Ctx, text: String, op: OpInfo) -> Result<&'static str, Value> {
    if ctx.access == Access::Full {
        return Ok("auto");
    }
    let approver = core.approver.lock().clone();
    let Some(approver) = approver else {
        return Err(au.refuse("denied", "approvals are not available".into()));
    };
    let Some(_p) = CountGuard::try_new(&core.pending, MAX_PENDING_APPROVALS) else {
        return Err(au.refuse("denied", "too many actions are already waiting for the user's approval; try again later".into()));
    };
    let req = ApprovalRequest {
        host_name: ctx.host.name.clone(),
        address: match &ctx.host.user {
            Some(u) if !u.is_empty() => format!("{u}@{}", ctx.host.host),
            _ => ctx.host.host.clone(),
        },
        command: text,
        timeout_secs: 0,
        op: Some(op),
    };
    let hname = ctx.hname.clone();
    match approver.ask(&req, core.approval_wait) {
        Decision::Approved => {}
        Decision::Denied => return Err(au.refuse("denied", format!("denied by user: NOTHING was done on '{hname}'"))),
        Decision::Expired => return Err(au.refuse("expired", format!("timed out waiting for the user's approval: NOTHING was done on '{hname}'"))),
    }
    let now = core.snapshot.lock().clone();
    match find_host(&now, &ctx.host.id).map(|h| (Access::parse(&h.agent_access), dest_of(h))) {
        Ok((a, d)) if matches!(a, Access::Ask | Access::Full) && d == ctx.dest => {
            au.mode = Some(a);
            Ok("approved")
        }
        _ => Err(au.refuse("denied", format!("denied: host '{hname}' changed (access level or address) while waiting for approval; NOTHING was done"))),
    }
}

fn arg_str<'v>(args: &'v Value, k: &str) -> Result<Option<&'v str>, String> {
    match args.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        _ => Err(format!("'{k}' must be a string")),
    }
}

fn arg_bool(args: &Value, k: &str, default: bool) -> Result<bool, String> {
    match args.get(k) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        _ => Err(format!("'{k}' must be true or false")),
    }
}

fn arg_u64(args: &Value, k: &str, min: u64, max: u64) -> Result<Option<u64>, String> {
    match args.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_u64() {
            Some(n) if (min..=max).contains(&n) => Ok(Some(n)),
            _ => Err(format!("'{k}' must be an integer from {min} to {max}")),
        },
    }
}

fn mib(b: u64) -> String {
    format!("{:.1} MiB", b as f64 / 1_048_576.0)
}

// =====================================================================================
// Transfers
// =====================================================================================

pub struct Task {
    id: String,
    kind: &'static str,
    host: String,
    local: String,
    remote: String,
    total: u64,
    done: AtomicU64,
    started: Instant,
    cancel: AtomicBool,
    /// (is_error, result JSON) once finished.
    result: Mutex<Option<(bool, Value, Instant)>>,
}

impl Task {
    fn progress(&self) -> Value {
        let done = self.done.load(Ordering::Relaxed);
        let secs = self.started.elapsed().as_secs_f64().max(0.001);
        json!({
            "transfer": self.id, "kind": self.kind, "state": "running", "host": self.host,
            "local_path": self.local, "remote_path": self.remote,
            "bytes_done": done, "total": self.total,
            "percent": if self.total > 0 { (done as f64 * 1000.0 / self.total as f64).round() / 10.0 } else { 0.0 },
            "elapsed_secs": secs.round() as u64,
            "rate_mib_s": ((done as f64 / 1_048_576.0 / secs) * 10.0).round() / 10.0,
            "hint": "still running: call transfer_status with this transfer id (wait_secs to wait)"
        })
    }
}

/// Waits up to `wait` for the task; returns its result or its progress.
fn wait_task(t: &Task, wait: Duration) -> Value {
    let end = Instant::now() + wait;
    loop {
        if let Some((err, v, _)) = t.result.lock().clone() {
            return tool_result(v.to_string(), err);
        }
        if Instant::now() >= end {
            return tool_result(t.progress().to_string(), false);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn reap_tasks(ops: &Ops) {
    ops.tasks.lock().retain(|_, t| t.result.lock().as_ref().is_none_or(|(_, _, at)| at.elapsed() < FINISHED_TASK_TTL));
}

fn new_task_id() -> String {
    format!("x-{}", super::nonce())
}

struct XferStart<'a> {
    au: Au<'a>,
    ctx: Ctx,
    decision: &'static str,
    task: Arc<Task>,
    verify: bool,
    wait: Duration,
}

fn start_task(core: &McpCore, x: XferStart, work: impl FnOnce(&Task) -> Result<(String, u64), String> + Send + 'static) -> Value {
    let XferStart { au, ctx, decision, task, verify, wait } = x;
    {
        let mut tasks = core.ops.tasks.lock();
        let active = tasks.values().filter(|t| t.result.lock().is_none()).count();
        if active >= MAX_ACTIVE_TRANSFERS {
            drop(tasks);
            return au.refuse(decision, format!("{MAX_ACTIVE_TRANSFERS} transfers are already running; wait for one to finish (transfer_status)"));
        }
        tasks.insert(task.id.clone(), task.clone());
    }
    au.write(true, decision, Some("started"), 0, None, None, Some(format!("transfer={}", task.id)));
    // The thread needs owned copies of what it audits (the core outlives it: it is held by the server for the app's life).
    let audit = core.audit.clone();
    let runner = core.runner.lock().clone();
    let (tool, host, mode, what, target) = (au.tool, au.host.clone(), au.mode, au.what.clone(), au.target.clone());
    let t2 = task.clone();
    let dest = ctx.dest.clone();
    let spawned = std::thread::Builder::new().name("mcp-xfer".into()).spawn(move || {
        let started = Instant::now();
        let r = work(&t2);
        let dur = started.elapsed().as_millis() as u64;
        let (is_err, v, head, reason, bytes) = match r {
            Ok((sha, bytes)) => {
                let remote_sha = if verify {
                    runner.and_then(|run| {
                        let out = run.run(&RunRequest { dest: dest.clone(), cmd: format!("sha256sum -- {}", xfer::remote_shell_word(&t2.remote)), timeout: VERIFY_TIMEOUT });
                        (out.exit_code == Some(0)).then(|| xfer::parse_sha256sum(&String::from_utf8_lossy(&out.stdout))).flatten()
                    })
                } else {
                    None
                };
                let matches = remote_sha.as_ref().map(|r| *r == sha);
                let bad = matches == Some(false);
                let v = json!({
                    "transfer": t2.id, "kind": t2.kind, "state": if bad { "checksum_mismatch" } else { "done" }, "host": t2.host,
                    "local_path": t2.local, "remote_path": t2.remote, "bytes": bytes, "duration_ms": dur,
                    "rate_mib_s": ((bytes as f64 / 1_048_576.0 / (dur.max(1) as f64 / 1000.0)) * 10.0).round() / 10.0,
                    "sha256": sha, "remote_sha256": remote_sha, "sha256_match": matches,
                    "verify_note": if verify && remote_sha.is_none() { Some("could not run sha256sum on the host") } else { None },
                });
                (bad, v, Some(format!("sha256={sha}")), bad.then_some("checksum mismatch".to_string()), bytes)
            }
            Err(e) => {
                let cancelled = e == crate::sftp::E_CANCEL;
                let msg = if cancelled { "cancelled: the partial file was deleted".to_string() } else { e };
                let v = json!({"transfer": t2.id, "kind": t2.kind, "state": if cancelled { "cancelled" } else { "failed" }, "host": t2.host,
                    "local_path": t2.local, "remote_path": t2.remote, "error": msg, "duration_ms": dur});
                (true, v, None, Some(msg), t2.done.load(Ordering::Relaxed))
            }
        };
        audit.record(&AuditEntry {
            ts: rfc3339_utc(now_ms()),
            tool: tool.into(),
            target: target.as_deref().map(|t| first_chars(t, 300)),
            host: host.as_deref().map(clean_for_log),
            outcome: if is_err { "denied" } else { "allowed" }.into(),
            bytes: usize::try_from(bytes).unwrap_or(usize::MAX),
            reason: reason.map(|r| first_chars(&r, 300)),
            mode: mode.map(|m| m.as_str().to_string()),
            decision: Some(decision.into()),
            command: what.as_deref().map(|c| first_chars(c, AUDIT_CMD_MAX)),
            exit_code: None,
            duration_ms: Some(dur),
            output_head: head,
        });
        *t2.result.lock() = Some((is_err, v, Instant::now()));
    });
    if spawned.is_err() {
        core.ops.tasks.lock().remove(&task.id);
        return tool_result("could not start the transfer thread".into(), true);
    }
    wait_task(&task, wait)
}

fn tool_upload(core: &McpCore, args: &Value) -> Value {
    let mut au = Au::new(core, "upload_file", args);
    let parsed = (|| -> Result<_, String> {
        let host = arg_str(args, "host")?.ok_or("'host', 'local_path' and 'remote_path' are required")?;
        let local = arg_str(args, "local_path")?.ok_or("'host', 'local_path' and 'remote_path' are required")?;
        let remote = arg_str(args, "remote_path")?.ok_or("'host', 'local_path' and 'remote_path' are required")?;
        let overwrite = arg_bool(args, "overwrite", false)?;
        let verify = arg_bool(args, "verify", true)?;
        let wait = arg_u64(args, "wait_secs", 0, MAX_WAIT_SECS)?.unwrap_or(DEFAULT_WAIT_SECS);
        Ok((host, local, remote, overwrite, verify, wait))
    })();
    let (host_key, local, remote, overwrite, verify, wait) = match parsed {
        Ok(v) => v,
        Err(e) => return au.refuse("denied", e),
    };
    au.target = Some(first_chars(local, 300));
    au.what = Some(format!("upload {local} -> {remote}"));
    let Some(setup) = core.ops.get() else { return au.refuse("denied", "file transfers are not available".into()) };
    let cfg = match load_config(&setup) {
        Ok(c) => c,
        Err(e) => return au.refuse("denied", e),
    };
    if let Err(e) = xfer::valid_remote(remote) {
        return au.refuse("denied", e);
    }
    let (real, size) = match policy(&setup, &cfg).source(local) {
        Ok(v) => v,
        Err(e) => return au.refuse("denied", e),
    };
    if size > cfg.max_bytes() {
        return au.refuse("denied", format!("the file is {} and the limit is {} (maxTransferBytes in host-ops.json)", mib(size), mib(cfg.max_bytes())));
    }
    let local_shown = shown(&real);
    au.target = Some(local_shown.clone());
    let mut ctx = match gate(core, &mut au, host_key) {
        Ok(c) => c,
        Err(v) => return v,
    };
    au.what = Some(format!("upload {local_shown} -> {}:{remote} ({size} bytes{})", ctx.hname, if overwrite { ", overwrite" } else { "" }));
    let text = format!("Upload a file to {}\nlocal:  {local_shown}\nremote: {remote}\nsize:   {} ({size} bytes){}", ctx.hname, mib(size), if overwrite { "\nreplaces the remote file if it exists" } else { "" });
    let op = OpInfo { kind: "upload".into(), local: Some(local_shown.clone()), remote: Some(remote.into()), size: Some(size), overwrite: Some(overwrite) };
    let decision = match approve(core, &mut au, &mut ctx, text, op) {
        Ok(d) => d,
        Err(v) => return v,
    };
    let task = Arc::new(Task {
        id: new_task_id(),
        kind: "upload",
        host: ctx.host.name.clone(),
        local: local_shown,
        remote: remote.into(),
        total: size,
        done: AtomicU64::new(0),
        started: Instant::now(),
        cancel: AtomicBool::new(false),
        result: Mutex::new(None),
    });
    reap_tasks(&core.ops);
    let (mover, dest, remote_s) = (setup.mover.clone(), ctx.dest.clone(), remote.to_string());
    let x = XferStart { au, ctx, decision, task, verify, wait: Duration::from_secs(wait) };
    start_task(core, x, move |t| {
        let sha = mover.upload(&dest, &real, &remote_s, overwrite, &t.cancel, &mut |n| {
            t.done.fetch_add(n, Ordering::Relaxed);
        })?;
        Ok((sha, t.done.load(Ordering::Relaxed)))
    })
}

fn tool_download(core: &McpCore, args: &Value) -> Value {
    let mut au = Au::new(core, "download_file", args);
    let parsed = (|| -> Result<_, String> {
        let host = arg_str(args, "host")?.ok_or("'host', 'remote_path' and 'local_path' are required")?;
        let remote = arg_str(args, "remote_path")?.ok_or("'host', 'remote_path' and 'local_path' are required")?;
        let local = arg_str(args, "local_path")?.ok_or("'host', 'remote_path' and 'local_path' are required")?;
        let overwrite = arg_bool(args, "overwrite", false)?;
        let verify = arg_bool(args, "verify", true)?;
        let wait = arg_u64(args, "wait_secs", 0, MAX_WAIT_SECS)?.unwrap_or(DEFAULT_WAIT_SECS);
        Ok((host, remote, local, overwrite, verify, wait))
    })();
    let (host_key, remote, local, overwrite, verify, wait) = match parsed {
        Ok(v) => v,
        Err(e) => return au.refuse("denied", e),
    };
    au.target = Some(first_chars(local, 300));
    au.what = Some(format!("download {remote} -> {local}"));
    let Some(setup) = core.ops.get() else { return au.refuse("denied", "file transfers are not available".into()) };
    let cfg = match load_config(&setup) {
        Ok(c) => c,
        Err(e) => return au.refuse("denied", e),
    };
    if let Err(e) = xfer::valid_remote(remote) {
        return au.refuse("denied", e);
    }
    let pol = policy(&setup, &cfg);
    let target = match pol.target(local, overwrite) {
        Ok(p) => p,
        Err(e) => return au.refuse("denied", e),
    };
    let local_shown = shown(&target);
    au.target = Some(local_shown.clone());
    let mut ctx = match gate(core, &mut au, host_key) {
        Ok(c) => c,
        Err(v) => return v,
    };
    // Look at the remote file before asking (read-only): the user sees the real size.
    let rf = match setup.mover.probe(&ctx.dest, remote) {
        Ok(r) => r,
        Err(e) => return au.refuse("denied", format!("could not read '{remote}' on '{}': {e}", ctx.hname)),
    };
    if !rf.exists {
        return au.refuse("denied", format!("'{}' does not exist on '{}'", rf.path, ctx.hname));
    }
    if rf.is_dir {
        return au.refuse("denied", format!("'{}' is a folder: pack it on the host first (e.g. job_start with tar) and download the archive", rf.path));
    }
    let size = rf.size.unwrap_or(0);
    if size > cfg.max_bytes() {
        return au.refuse("denied", format!("the file is {} and the limit is {} (maxTransferBytes in host-ops.json)", mib(size), mib(cfg.max_bytes())));
    }
    au.what = Some(format!("download {}:{} -> {local_shown} ({size} bytes{})", ctx.hname, rf.path, if overwrite { ", overwrite" } else { "" }));
    let text = format!(
        "Download a file from {}\nremote: {}\nlocal:  {local_shown}\nsize:   {} ({size} bytes){}",
        ctx.hname,
        rf.path,
        mib(size),
        if overwrite { "\nreplaces the local file if it exists" } else { "" }
    );
    let op = OpInfo { kind: "download".into(), local: Some(local_shown.clone()), remote: Some(rf.path.clone()), size: Some(size), overwrite: Some(overwrite) };
    let decision = match approve(core, &mut au, &mut ctx, text, op) {
        Ok(d) => d,
        Err(v) => return v,
    };
    let task = Arc::new(Task {
        id: new_task_id(),
        kind: "download",
        host: ctx.host.name.clone(),
        local: local_shown,
        remote: rf.path.clone(),
        total: size,
        done: AtomicU64::new(0),
        started: Instant::now(),
        cancel: AtomicBool::new(false),
        result: Mutex::new(None),
    });
    reap_tasks(&core.ops);
    let (mover, dest, remote_s, local_raw) = (setup.mover.clone(), ctx.dest.clone(), rf.path.clone(), local.to_string());
    let max = cfg.max_bytes();
    let x = XferStart { au, ctx, decision, task, verify, wait: Duration::from_secs(wait) };
    start_task(core, x, move |t| {
        let mut rnd = [0u8; 4];
        let _ = getrandom::fill(&mut rnd);
        let tmp = xfer::local_tmp(&target, u32::from_le_bytes(rnd));
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        let r = mover.download(&dest, &remote_s, &mut f, &t.cancel, &mut |n| {
            t.done.fetch_add(n, Ordering::Relaxed);
        });
        drop(f);
        let finish = || -> Result<(String, u64), String> {
            let n = r?;
            if n > max {
                return Err("the file grew past the size limit while downloading".into());
            }
            // Check the target again right before the rename (a link could have appeared meanwhile).
            pol.target(&local_raw, overwrite)?;
            let sha = xfer::sha256_file(&tmp)?;
            std::fs::rename(&tmp, &target).map_err(|e| format!("could not move the file into place: {e}"))?;
            Ok((sha, n))
        };
        let out = finish();
        if out.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        out
    })
}

fn tool_transfer_status(core: &McpCore, args: &Value) -> Value {
    let mut au = Au::new(core, "transfer_status", args);
    let parsed = (|| -> Result<_, String> {
        let id = arg_str(args, "transfer")?.ok_or("'transfer' is required")?;
        let wait = arg_u64(args, "wait_secs", 0, MAX_WAIT_SECS)?.unwrap_or(0);
        let cancel = arg_bool(args, "cancel", false)?;
        Ok((id, wait, cancel))
    })();
    let (id, wait, cancel) = match parsed {
        Ok(v) => v,
        Err(e) => return au.refuse("denied", e),
    };
    au.target = Some(first_chars(id, 40));
    let task = core.ops.tasks.lock().get(id).cloned();
    let Some(task) = task else {
        return au.refuse("denied", "unknown transfer id (finished transfers are forgotten after 1 hour or when Orchestra restarts)".into());
    };
    au.host = Some(task.host.clone());
    if cancel {
        task.cancel.store(true, Ordering::Relaxed);
        au.write(true, "auto", Some("cancel requested"), 0, None, None, None);
        return wait_task(&task, Duration::from_secs(wait.max(10)));
    }
    au.write(true, "auto", None, 0, None, None, None);
    wait_task(&task, Duration::from_secs(wait))
}

// =====================================================================================
// Jobs
// =====================================================================================

fn index_path(s: &Setup) -> PathBuf {
    s.mcp_dir.join("jobs.json")
}

fn index_update(core: &McpCore, s: &Setup, keep_days: u32, f: impl FnOnce(&mut Vec<jobs::IndexEntry>)) {
    let _g = core.ops.index_lock.lock();
    let p = index_path(s);
    let mut v = jobs::load_index(&p);
    f(&mut v);
    jobs::prune_index(&mut v, now_ms() as u64, keep_days);
    let _ = jobs::save_index(&p, &v);
}

/// Runs one Orchestra-built script on the host (counts against run_command's concurrency limit).
fn run_script(core: &McpCore, au: &Au, dest: &crate::remote_metrics::Dest, script: String) -> Result<super::RunOutput, Value> {
    let runner = core.runner.lock().clone();
    let Some(runner) = runner else { return Err(au.refuse("denied", "jobs are not available".into())) };
    let Some(_g) = CountGuard::try_new(&core.running, MAX_RUNNING) else {
        return Err(au.refuse("denied", "too many commands are already running; try again shortly".into()));
    };
    let out = runner.run(&RunRequest { dest: dest.clone(), cmd: script, timeout: JOB_SSH_TIMEOUT });
    if let Some(e) = &out.spawn_error {
        return Err(au.refuse("denied", format!("could not reach the host: {e}")));
    }
    if out.timed_out {
        return Err(au.refuse("denied", "the host did not answer in time".into()));
    }
    let so = String::from_utf8_lossy(&out.stdout);
    if out.exit_code != Some(0) && !so.contains("ORCH_") {
        let se = clean_output(&out.stderr);
        let hint = if se.contains("Host key verification failed") {
            " The host key is not trusted yet: the user must connect once with a normal terminal in Orchestra and accept it."
        } else {
            ""
        };
        return Err(au.refuse("denied", format!("ssh failed (exit {:?}): {}{hint}", out.exit_code, first_chars(se.trim(), 500))));
    }
    Ok(out)
}

fn state_json(st: &jobs::RemoteState, host: &str) -> Value {
    json!({
        "job": st.id, "host": host, "name": st.name, "state": st.state(), "exit_code": st.exit, "pid": st.pid,
        "started_at": st.start.map(|s| rfc3339_utc(u128::from(s) * 1000)),
        "ended_at": st.end.or(if st.alive { None } else { st.stopped }).map(|s| rfc3339_utc(u128::from(s) * 1000)),
        "elapsed_secs": st.elapsed_secs(), "log_bytes": st.size,
    })
}

/// Index entry of a job + gate on its host.
fn job_ctx(core: &McpCore, au: &mut Au, args: &Value) -> Result<(Arc<Setup>, Config, jobs::IndexEntry, Ctx, String), Value> {
    let id = match arg_str(args, "job") {
        Ok(Some(j)) if jobs::valid_id(j) => j.to_string(),
        Ok(Some(_)) => return Err(au.refuse("denied", "'job' is not a valid job id (j-YYYYMMDD-HHMMSS-xxxxxx)".into())),
        Ok(None) => return Err(au.refuse("denied", "'job' is required".into())),
        Err(e) => return Err(au.refuse("denied", e)),
    };
    au.target = Some(id.clone());
    let Some(setup) = core.ops.get() else { return Err(au.refuse("denied", "jobs are not available".into())) };
    let cfg = load_config(&setup).map_err(|e| au.refuse("denied", e))?;
    let entry = {
        let _g = core.ops.index_lock.lock();
        jobs::load_index(&index_path(&setup)).into_iter().rev().find(|e| e.id == id)
    };
    let Some(entry) = entry else {
        return Err(au.refuse("denied", format!("unknown job '{id}': call job_list with the host to load the jobs that exist there")));
    };
    let ctx = gate(core, au, &entry.host_id)?;
    let base = jobs::base_expr(&entry.jobs_dir).map_err(|e| au.refuse("denied", e))?;
    Ok((setup, cfg, entry, ctx, base))
}

fn tool_job_start(core: &McpCore, args: &Value) -> Value {
    let mut au = Au::new(core, "job_start", args);
    let parsed = (|| -> Result<_, String> {
        let host = arg_str(args, "host")?.ok_or("'host' and 'cmd' are required (get the host from list_hosts)")?;
        let cmd = arg_str(args, "cmd")?.ok_or("'host' and 'cmd' are required (get the host from list_hosts)")?;
        let name = arg_str(args, "name")?;
        let cwd = arg_str(args, "cwd")?;
        Ok((host, cmd, name, cwd))
    })();
    let (host_key, cmd, name, cwd) = match parsed {
        Ok(v) => v,
        Err(e) => return au.refuse("denied", e),
    };
    au.what = Some(cmd.to_string());
    if let Err(e) = validate_cmd(cmd) {
        return au.refuse("denied", e.into());
    }
    if let Some(n) = name {
        if !jobs::valid_name(n) {
            return au.refuse("denied", "'name' may only have letters, digits, space . _ - : (max 64)".into());
        }
    }
    if let Some(c) = cwd {
        if !jobs::valid_cwd(c) {
            return au.refuse("denied", "'cwd' must be an absolute folder (/...) or ~/... without control characters".into());
        }
    }
    let Some(setup) = core.ops.get() else { return au.refuse("denied", "jobs are not available".into()) };
    let cfg = match load_config(&setup) {
        Ok(c) => c,
        Err(e) => return au.refuse("denied", e),
    };
    let jobs_dir = cfg.jobs_dir().to_string();
    let base = match jobs::base_expr(&jobs_dir) {
        Ok(b) => b,
        Err(e) => return au.refuse("denied", format!("host-ops.json: {e}")),
    };
    let mut ctx = match gate(core, &mut au, host_key) {
        Ok(c) => c,
        Err(v) => return v,
    };
    let mut rnd = [0u8; 4];
    let _ = getrandom::fill(&mut rnd);
    let id = jobs::new_id(now_ms(), u32::from_le_bytes(rnd));
    au.target = Some(id.clone());
    let op = OpInfo { kind: "job_start".into(), remote: cwd.map(String::from), ..Default::default() };
    let decision = match approve(core, &mut au, &mut ctx, cmd.to_string(), op) {
        Ok(d) => d,
        Err(v) => return v,
    };
    let started = Instant::now();
    let out = match run_script(core, &au, &ctx.dest, jobs::start_script(&base, &id, cmd, name, cwd, cfg.retention())) {
        Ok(o) => o,
        Err(v) => return v,
    };
    let dur = started.elapsed().as_millis() as u64;
    let so = String::from_utf8_lossy(&out.stdout).into_owned();
    if let Some(err) = so.lines().find_map(|l| l.strip_prefix("ORCH_ERR ")) {
        let msg = format!("the job was NOT started on '{}': {}", ctx.hname, clean_output(err.as_bytes()));
        au.write(false, decision, Some(&msg), 0, out.exit_code, Some(dur), None);
        return tool_result(msg, true);
    }
    let Some((_, rest)) = so.split_once("ORCH_OK\n") else {
        let msg = format!("unexpected answer from '{}' (is it a POSIX host with sh?): {}", ctx.hname, first_chars(clean_output(&out.stderr).trim(), 300));
        au.write(false, decision, Some(&msg), 0, out.exit_code, Some(dur), None);
        return tool_result(msg, true);
    };
    let st = jobs::parse_state(rest);
    au.write(true, decision, None, 0, None, Some(dur), Some(format!("job={id} state={}", st.state())));
    let entry = jobs::IndexEntry {
        id: id.clone(),
        host_id: ctx.host.id.clone(),
        host_name: ctx.host.name.clone(),
        name: name.map(String::from),
        started_ms: now_ms() as u64,
        jobs_dir: jobs_dir.clone(),
        last_state: Some(st.state().into()),
        cmd_head: Some(first_chars(cmd, 200)),
    };
    index_update(core, &setup, cfg.retention(), |v| v.push(entry));
    let mut v = state_json(&st, &ctx.host.name);
    v["job"] = json!(id);
    v["decision"] = json!(decision);
    v["log"] = json!(format!("{}/{id}/out.log", jobs_dir.trim_end_matches('/')));
    v["hint"] = json!("poll job_status, read the log with job_tail (from_offset 0, then next_offset), stop it with job_stop");
    tool_result(v.to_string(), false)
}

fn tool_job_status(core: &McpCore, args: &Value) -> Value {
    let mut au = Au::new(core, "job_status", args);
    let (setup, cfg, entry, ctx, base) = match job_ctx(core, &mut au, args) {
        Ok(v) => v,
        Err(v) => return v,
    };
    let out = match run_script(core, &au, &ctx.dest, jobs::status_script(&base, &entry.id)) {
        Ok(o) => o,
        Err(v) => return v,
    };
    let so = String::from_utf8_lossy(&out.stdout).into_owned();
    if so.contains("ORCH_NOJOB") {
        return au.refuse("auto", format!("job '{}' no longer exists on '{}' (finished jobs are cleaned after {} days)", entry.id, ctx.hname, cfg.retention()));
    }
    let st = jobs::parse_state(&so);
    au.write(true, "auto", None, 0, st.exit, None, Some(format!("state={}", st.state())));
    let state = st.state().to_string();
    index_update(core, &setup, cfg.retention(), |v| {
        for e in v.iter_mut().filter(|e| e.id == entry.id) {
            e.last_state = Some(state.clone());
        }
    });
    let mut v = state_json(&st, &ctx.host.name);
    v["job"] = json!(entry.id);
    tool_result(v.to_string(), false)
}

fn tool_job_tail(core: &McpCore, args: &Value) -> Value {
    let mut au = Au::new(core, "job_tail", args);
    let parsed = (|| -> Result<_, String> {
        let lines = arg_u64(args, "lines", 1, jobs::TAIL_MAX_LINES)?.unwrap_or(jobs::TAIL_DEFAULT_LINES);
        let bytes = arg_u64(args, "bytes", 1, jobs::TAIL_MAX_BYTES)?.unwrap_or(jobs::TAIL_MAX_BYTES);
        let from = arg_u64(args, "from_offset", 0, u64::MAX / 2)?;
        Ok((lines, bytes, from))
    })();
    let (lines, bytes, from) = match parsed {
        Ok(v) => v,
        Err(e) => return au.refuse("denied", e),
    };
    let (_setup, cfg, entry, ctx, base) = match job_ctx(core, &mut au, args) {
        Ok(v) => v,
        Err(v) => return v,
    };
    let out = match run_script(core, &au, &ctx.dest, jobs::tail_script(&base, &entry.id, from, lines, bytes)) {
        Ok(o) => o,
        Err(v) => return v,
    };
    if String::from_utf8_lossy(&out.stdout).contains("ORCH_NOJOB") {
        return au.refuse("auto", format!("job '{}' no longer exists on '{}' (finished jobs are cleaned after {} days)", entry.id, ctx.hname, cfg.retention()));
    }
    let Some((header, raw)) = jobs::split_tail(&out.stdout) else {
        return au.refuse("auto", "unexpected answer from the host".into());
    };
    let st = jobs::parse_state(&header);
    let running = st.alive;
    let (data, from_offset, next, eof) = match from {
        Some(off) => {
            let raw = &raw[..raw.len().min(bytes as usize)];
            let safe = if running || (raw.len() as u64) >= bytes { jobs::utf8_safe_len(raw) } else { raw.len() };
            let next = jobs::next_offset(off, raw.len(), safe);
            (clean_output(&raw[..safe]), off, next, next >= st.size)
        }
        None => {
            let snap = header.lines().find_map(|l| l.strip_prefix("snap=")).and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(st.size);
            (clean_output(raw), snap.saturating_sub(raw.len() as u64), snap, true)
        }
    };
    au.write(true, "auto", None, raw.len() as u64, st.exit, None, None);
    let note = match from {
        Some(off) if off > st.size => Some(format!("from_offset {off} is past the end of the log ({} bytes)", st.size)),
        _ => None,
    };
    let v = json!({
        "notice": UNTRUSTED,
        "job": entry.id, "host": ctx.host.name, "state": st.state(), "exit_code": st.exit,
        "from_offset": from_offset, "next_offset": next, "log_bytes": st.size, "eof": eof, "note": note,
        "data": data,
    });
    tool_result(v.to_string(), false)
}

fn tool_job_stop(core: &McpCore, args: &Value) -> Value {
    let mut au = Au::new(core, "job_stop", args);
    let (setup, cfg, entry, mut ctx, base) = match job_ctx(core, &mut au, args) {
        Ok(v) => v,
        Err(v) => return v,
    };
    let label = entry.name.clone().map(|n| format!(" ({n})")).unwrap_or_default();
    au.what = Some(format!("stop job {}{label}", entry.id));
    let text = format!(
        "Stop job {}{label} on {}\n(SIGTERM to its process group, SIGKILL after 5 s)\ncommand: {}",
        entry.id,
        ctx.hname,
        entry.cmd_head.clone().unwrap_or_default()
    );
    let op = OpInfo { kind: "job_stop".into(), ..Default::default() };
    let decision = match approve(core, &mut au, &mut ctx, text, op) {
        Ok(d) => d,
        Err(v) => return v,
    };
    let out = match run_script(core, &au, &ctx.dest, jobs::stop_script(&base, &entry.id)) {
        Ok(o) => o,
        Err(v) => return v,
    };
    let so = String::from_utf8_lossy(&out.stdout).into_owned();
    if so.contains("ORCH_NOJOB") {
        return au.refuse(decision, format!("job '{}' no longer exists on '{}'", entry.id, ctx.hname));
    }
    let how = if so.contains("ORCH_KILLED") {
        "killed (did not exit on SIGTERM)"
    } else if so.contains("ORCH_STOPPED") {
        "stopped"
    } else {
        "was not running"
    };
    let st = jobs::parse_state(&so);
    au.write(true, decision, Some(how), 0, st.exit, None, Some(format!("state={}", st.state())));
    let state = st.state().to_string();
    index_update(core, &setup, cfg.retention(), |v| {
        for e in v.iter_mut().filter(|e| e.id == entry.id) {
            e.last_state = Some(state.clone());
        }
    });
    let mut v = state_json(&st, &ctx.host.name);
    v["job"] = json!(entry.id);
    v["result"] = json!(how);
    tool_result(v.to_string(), false)
}

fn tool_job_list(core: &McpCore, args: &Value) -> Value {
    let mut au = Au::new(core, "job_list", args);
    let host_key = match arg_str(args, "host") {
        Ok(h) => h,
        Err(e) => return au.refuse("denied", e),
    };
    let Some(setup) = core.ops.get() else { return au.refuse("denied", "jobs are not available".into()) };
    let cfg = match load_config(&setup) {
        Ok(c) => c,
        Err(e) => return au.refuse("denied", e),
    };
    let Some(host_key) = host_key else {
        // Local index only: hosts that still allow agents.
        let snap = core.snapshot.lock().clone();
        let v = {
            let _g = core.ops.index_lock.lock();
            jobs::load_index(&index_path(&setup))
        };
        let list: Vec<Value> = v
            .iter()
            .rev()
            .filter(|e| snap.hosts.iter().any(|h| h.id == e.host_id && Access::parse(&h.agent_access).can_read()))
            .map(|e| json!({"job": e.id, "host": e.host_name, "name": e.name, "started_at": rfc3339_utc(u128::from(e.started_ms)), "last_known_state": e.last_state}))
            .collect();
        au.write(true, "auto", None, 0, None, None, None);
        return tool_result(json!({"jobs": list, "note": "last known states; pass host for live states"}).to_string(), false);
    };
    let ctx = match gate(core, &mut au, host_key) {
        Ok(c) => c,
        Err(v) => return v,
    };
    let jobs_dir = cfg.jobs_dir().to_string();
    let base = match jobs::base_expr(&jobs_dir) {
        Ok(b) => b,
        Err(e) => return au.refuse("denied", format!("host-ops.json: {e}")),
    };
    let out = match run_script(core, &au, &ctx.dest, jobs::list_script(&base)) {
        Ok(o) => o,
        Err(v) => return v,
    };
    let so = String::from_utf8_lossy(&out.stdout).into_owned();
    if !so.contains("ORCH_LIST_DONE") {
        return au.refuse("auto", "unexpected answer from the host".into());
    }
    let list = jobs::parse_list(&so);
    au.write(true, "auto", None, 0, None, None, Some(format!("{} jobs", list.len())));
    let (hid, hname) = (ctx.host.id.clone(), ctx.host.name.clone());
    index_update(core, &setup, cfg.retention(), |v| {
        for st in &list {
            match v.iter_mut().find(|e| e.id == st.id) {
                Some(e) => e.last_state = Some(st.state().into()),
                None => v.push(jobs::IndexEntry {
                    id: st.id.clone(),
                    host_id: hid.clone(),
                    host_name: hname.clone(),
                    name: st.name.clone(),
                    started_ms: st.start.map(|s| s * 1000).unwrap_or_else(|| now_ms() as u64),
                    jobs_dir: jobs_dir.clone(),
                    last_state: Some(st.state().into()),
                    cmd_head: None,
                }),
            }
        }
    });
    let jobs_v: Vec<Value> = list.iter().map(|s| state_json(s, &ctx.host.name)).collect();
    tool_result(json!({"host": ctx.host.name, "jobs_dir": jobs_dir, "jobs": jobs_v}).to_string(), false)
}

#[cfg(test)]
mod tests;
