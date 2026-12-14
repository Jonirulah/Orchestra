//! Machine resources for agents and for the status bar: CPU, RAM, commit charge, GPU utilisation and VRAM (total and per
//! process), the top processes and which Orchestra pane / agent session owns each one.
//!
//! - `gpu`, `procs`, `wait`: pure logic (tested with fixtures).
//! - `pdh`: Windows performance counters + DXGI (GPU, commit). No admin rights.
//! - Here: two cached samplers — `light` (totals, ~1.5 s cache; used by the bar, the history and `wait_for_resources`)
//!   and `snapshot` (every process, ~2 s cache; used by `machine_status` and the per-pane line) — and the MCP tools.
//!
//! Privacy: command lines are read only to tell ComfyUI from other Python processes and are never returned. Paths go out
//! with the home folder as `~`. Pane titles, workspaces, cwd and session ids of LOCAL panes only go out when the user
//! exposes local terminals to agents (same rule as `list_terminals`); kind and numbers always go out.

pub mod gpu;
mod pdh;
pub mod procs;
pub mod wait;

use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use gpu::{AdapterUse, GpuSnap};

const LIGHT_TTL: Duration = Duration::from_millis(1500);
const SNAP_TTL: Duration = Duration::from_secs(2);
/// Before a first (or very old) reading, a second one after this pause: CPU and GPU % are rates.
const PRIME: Duration = Duration::from_millis(300);
const STALE: Duration = Duration::from_secs(10);
pub const TOP_DEFAULT: usize = 8;
pub const TOP_MAX: usize = 25;
const MB: f64 = (1u64 << 20) as f64;

// =====================================================================================
// Who owns what: pane roots (from the PTYs) and agent sessions (from agent_scan)
// =====================================================================================

static APP: OnceLock<tauri::AppHandle> = OnceLock::new();

/// Wires the PTY manager (pane root processes). Called once at startup.
pub fn init(app: &tauri::AppHandle) {
    let _ = APP.set(app.clone());
}

/// Agent of a pane, as the last `agent_scan` saw it.
#[derive(Clone, Debug, Default)]
pub struct AgentNote {
    pub agent: String,
    pub session_id: Option<String>,
    pub cwd: Option<String>,
}

static AGENTS: Mutex<Option<HashMap<String, AgentNote>>> = Mutex::new(None);

/// Called by `agent_scan` (every ~2 s while the window is open) with what it found.
pub fn note_agents(found: &[crate::agents::AgentInfo]) {
    let m = found
        .iter()
        .map(|a| (a.pane_id.clone(), AgentNote { agent: a.agent.clone(), session_id: a.session_id.clone(), cwd: a.cwd.clone() }))
        .collect();
    *AGENTS.lock() = Some(m);
}

fn agents() -> HashMap<String, AgentNote> {
    AGENTS.lock().clone().unwrap_or_default()
}

/// (pane id, root pid) of every live PTY.
fn pane_roots() -> Vec<(String, u32)> {
    use tauri::Manager;
    let Some(app) = APP.get() else { return vec![] };
    let ptys = app.state::<crate::pty::PtyManager>();
    ptys.ids().into_iter().filter_map(|id| ptys.get(&id).and_then(|s| s.pid).map(|p| (id, p))).collect()
}

// =====================================================================================
// Light sampler: totals
// =====================================================================================

#[derive(Clone, Debug, Default)]
pub struct Light {
    pub cpu: f64,
    pub cores: usize,
    pub core_avg: f64,
    pub core_max: f64,
    pub cores_busy: usize,
    pub ram_used: u64,
    pub ram_total: u64,
    pub commit_used: Option<u64>,
    pub commit_limit: Option<u64>,
    pub gpu: Option<GpuSnap>,
    pub at: Option<Instant>,
}

impl Light {
    pub fn ram_pct(&self) -> f64 {
        pct(self.ram_used, self.ram_total)
    }
    pub fn commit_pct(&self) -> Option<f64> {
        match (self.commit_used, self.commit_limit) {
            (Some(u), Some(l)) if l > 0 => Some(pct(u, l)),
            _ => None,
        }
    }
    pub fn primary(&self) -> Option<&AdapterUse> {
        self.gpu.as_ref().and_then(|g| g.primary())
    }
    pub fn reading(&self) -> wait::Reading {
        let p = self.primary();
        wait::Reading {
            cpu_pct: self.cpu,
            ram_pct: self.ram_pct(),
            commit_pct: self.commit_pct(),
            vram_free: p.and_then(|a| a.vram_total.map(|t| t.saturating_sub(a.vram_used))),
            vram_pct: p.and_then(|a| a.vram_total.map(|t| pct(a.vram_used, t))),
        }
    }
}

pub fn pct(used: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        (used as f64 / total as f64 * 100.0).clamp(0.0, 100.0)
    }
}

struct LightSampler {
    sys: System,
    pdh: Option<pdh::Pdh>,
    last: Option<Light>,
}

impl LightSampler {
    fn new() -> Self {
        LightSampler { sys: System::new(), pdh: pdh::Pdh::open(), last: None }
    }
    fn read(&mut self) -> Light {
        let fresh = self.last.as_ref().and_then(|l| l.at).is_some_and(|t| t.elapsed() < STALE);
        if !fresh {
            // CPU and GPU % are rates: prime both and wait a moment.
            self.sys.refresh_cpu_usage();
            if let Some(p) = &mut self.pdh {
                let _ = p.sample();
            }
            std::thread::sleep(PRIME);
        }
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        let s = self.pdh.as_mut().map(|p| p.sample()).unwrap_or_default();
        let cores: Vec<f64> = self.sys.cpus().iter().map(|c| c.cpu_usage().clamp(0.0, 100.0) as f64).collect();
        let n = cores.len().max(1);
        let l = Light {
            cpu: (self.sys.global_cpu_usage() as f64).clamp(0.0, 100.0),
            cores: cores.len(),
            core_avg: cores.iter().sum::<f64>() / n as f64,
            core_max: cores.iter().copied().fold(0.0, f64::max),
            cores_busy: cores.iter().filter(|c| **c >= 90.0).count(),
            ram_used: self.sys.used_memory(),
            ram_total: self.sys.total_memory(),
            commit_used: s.commit_used,
            commit_limit: s.commit_limit,
            gpu: s.gpu,
            at: Some(Instant::now()),
        };
        self.last = Some(l.clone());
        l
    }
}

static LIGHT: Mutex<Option<LightSampler>> = Mutex::new(None);

/// Totals (cached ~1.5 s, one sampler for everybody).
pub fn light() -> Light {
    let mut g = LIGHT.lock();
    let s = g.get_or_insert_with(LightSampler::new);
    if let Some(l) = &s.last {
        if l.at.is_some_and(|t| t.elapsed() < LIGHT_TTL) {
            return l.clone();
        }
    }
    s.read()
}

// =====================================================================================
// Full snapshot: every process
// =====================================================================================

#[derive(Clone, Debug, Default, Serialize)]
pub struct ProcRow {
    pub pid: u32,
    pub name: String,
    pub kind: &'static str,
    /// % of the WHOLE machine (100 = every core busy).
    pub cpu: f64,
    /// Working set (bytes).
    pub ram: u64,
    pub vram: u64,
    pub gpu: f64,
    pub pane: Option<String>,
    pub cwd: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaneUse {
    pub pane_id: String,
    pub cpu: f64,
    pub ram: u64,
    pub vram: u64,
    pub procs: usize,
    /// CPU time the tree's processes have used so far (ms, summed): two readings tell how much the tree worked in between,
    /// which a 300 ms CPU sample of a bursty build can miss. A process that ended makes it go down.
    pub cpu_ms: u64,
    /// Processes of the tree started well after its root ([`procs::started_late`]): what runs in the pane started them later
    /// (a build, a dev server, a test watcher), whatever CPU they use now.
    pub late: usize,
    /// Start time (epoch s) of the tree's newest process: a change between two readings means a process alive at the second
    /// one was started in between (a build forking compilers). A child that starts and ends entirely between two readings is
    /// not seen here, and its CPU time leaves `cpu_ms` with it.
    pub newest: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub light: Light,
    pub procs: Vec<ProcRow>,
    pub panes: Vec<PaneUse>,
    pub at: Option<Instant>,
    pub took_ms: u64,
}

struct SnapSampler {
    sys: System,
    last_refresh: Option<Instant>,
    last: Option<Snapshot>,
}

static SNAP: Mutex<Option<SnapSampler>> = Mutex::new(None);

fn proc_kind() -> ProcessRefreshKind {
    ProcessRefreshKind::nothing().with_cpu().with_memory()
}

impl SnapSampler {
    fn take(&mut self, top_for_details: usize) -> Snapshot {
        let t0 = Instant::now();
        let fresh = self.last_refresh.is_some_and(|t| t.elapsed() < STALE);
        if !fresh {
            // sysinfo (Windows) only starts measuring a process on its SECOND refresh at least 200 ms after the first
            // (the first one doesn't store the reference times): without this, the third reading would be the average
            // since the process started.
            self.sys.refresh_processes_specifics(ProcessesToUpdate::All, true, proc_kind());
            std::thread::sleep(Duration::from_millis(250));
            self.sys.refresh_processes_specifics(ProcessesToUpdate::All, true, proc_kind());
            std::thread::sleep(PRIME);
        }
        self.sys.refresh_processes_specifics(ProcessesToUpdate::All, true, proc_kind());
        self.last_refresh = Some(Instant::now());
        let light = light();
        let ncpu = light.cores.max(1) as f64;
        let roots = pane_roots();
        let nodes: HashMap<u32, procs::Node> = self
            .sys
            .processes()
            .iter()
            .map(|(pid, p)| (pid.as_u32(), procs::Node { parent: p.parent().map(|x| x.as_u32()), start: p.start_time() }))
            .collect();
        let root_pids: Vec<u32> = roots.iter().map(|(_, p)| *p).collect();
        let owner = procs::owners(&nodes, &root_pids);
        let empty = HashMap::new();
        let gprocs = light.gpu.as_ref().map(|g| &g.procs).unwrap_or(&empty);
        let mut rows: Vec<ProcRow> = self
            .sys
            .processes()
            .iter()
            .map(|(pid, p)| {
                let pid = pid.as_u32();
                let g = gprocs.get(&pid).copied().unwrap_or_default();
                ProcRow {
                    pid,
                    name: crate::mcp::clean_text(&p.name().to_string_lossy(), 80),
                    kind: "other",
                    cpu: (p.cpu_usage() as f64 / ncpu).clamp(0.0, 100.0),
                    ram: p.memory(),
                    vram: g.vram,
                    gpu: g.util,
                    pane: owner.get(&pid).map(|i| roots[*i].0.clone()),
                    cwd: None,
                }
            })
            .collect();
        // Per-pane totals (before cutting anything).
        let root_start: HashMap<&str, u64> = roots.iter().filter_map(|(id, pid)| nodes.get(pid).map(|n| (id.as_str(), n.start))).collect();
        let mut by_pane: HashMap<String, PaneUse> = HashMap::new();
        for r in &rows {
            if let Some(p) = &r.pane {
                let e = by_pane.entry(p.clone()).or_insert_with(|| PaneUse { pane_id: p.clone(), ..Default::default() });
                e.cpu += r.cpu;
                e.ram += r.ram;
                e.vram += r.vram;
                e.procs += 1;
                e.cpu_ms = e.cpu_ms.saturating_add(self.sys.process(Pid::from_u32(r.pid)).map_or(0, |x| x.accumulated_cpu_time()));
                if let Some(n) = nodes.get(&r.pid) {
                    e.newest = e.newest.max(n.start);
                }
                if let (Some(n), Some(&rs)) = (nodes.get(&r.pid), root_start.get(p.as_str())) {
                    if procs::started_late(n.start, rs) {
                        e.late += 1;
                    }
                }
            }
        }
        // Details (kind needing the command line, cwd) only for the processes that can make a top list.
        let mut want: Vec<u32> = Vec::new();
        for key in 0..3 {
            let mut v: Vec<&ProcRow> = rows.iter().collect();
            v.sort_by(|a, b| match key {
                0 => b.cpu.total_cmp(&a.cpu),
                1 => b.ram.cmp(&a.ram),
                _ => b.vram.cmp(&a.vram),
            });
            want.extend(v.iter().take(top_for_details).map(|r| r.pid));
        }
        want.sort_unstable();
        want.dedup();
        let pids: Vec<Pid> = want.iter().map(|p| Pid::from_u32(*p)).collect();
        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&pids),
            false,
            ProcessRefreshKind::nothing().with_cwd(UpdateKind::OnlyIfNotSet).with_cmd(UpdateKind::OnlyIfNotSet),
        );
        let home = std::env::var("USERPROFILE").ok().or_else(|| std::env::var("HOME").ok());
        for r in rows.iter_mut() {
            let detailed = want.binary_search(&r.pid).is_ok();
            let p = self.sys.process(Pid::from_u32(r.pid));
            let cwd = if detailed { p.and_then(|p| p.cwd()).map(|c| c.to_string_lossy().into_owned()) } else { None };
            let comfy = detailed
                && procs::needs_cmd(&r.name)
                && (p.is_some_and(|p| p.cmd().iter().any(|a| procs::looks_comfy(&a.to_string_lossy()))) || cwd.as_deref().is_some_and(procs::looks_comfy));
            r.kind = procs::kind_of(&r.name, comfy);
            r.cwd = cwd.filter(|c| !c.is_empty()).map(|c| procs::tidy_path(&c, home.as_deref()));
        }
        let mut panes: Vec<PaneUse> = by_pane.into_values().collect();
        panes.sort_by(|a, b| a.pane_id.cmp(&b.pane_id));
        Snapshot { light, procs: rows, panes, at: Some(Instant::now()), took_ms: t0.elapsed().as_millis() as u64 }
    }
}

/// Every process (cached ~2 s).
pub fn snapshot() -> Snapshot {
    let mut g = SNAP.lock();
    let s = g.get_or_insert_with(|| {
        // sysinfo needs the CPU list to compute per-process CPU (otherwise every process reads 0 %).
        let mut sys = System::new();
        sys.refresh_cpu_list(sysinfo::CpuRefreshKind::nothing());
        SnapSampler { sys, last_refresh: None, last: None }
    });
    if let Some(l) = &s.last {
        if l.at.is_some_and(|t| t.elapsed() < SNAP_TTL) {
            return l.clone();
        }
    }
    let snap = s.take(TOP_MAX);
    s.last = Some(snap.clone());
    snap
}

// =====================================================================================
// For the UI
// =====================================================================================

/// GPU line of the status bar: the main adapter and the top processes by VRAM (name, bytes).
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BarGpu {
    pub name: String,
    pub util: f64,
    pub vram_used: u64,
    pub vram_total: Option<u64>,
    pub top: Vec<TopVram>,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct TopVram {
    pub name: String,
    pub vram: u64,
}

static NAMES: Mutex<Option<System>> = Mutex::new(None);

/// GPU for the bar (from the light sampler) with the names of the 5 processes using the most VRAM.
pub fn bar_gpu() -> Option<BarGpu> {
    let l = light();
    let g = l.gpu.as_ref()?;
    let a = g.primary()?;
    let mut top: Vec<(u32, u64)> = g.procs.iter().map(|(p, u)| (*p, u.vram)).filter(|(_, v)| *v > 0).collect();
    top.sort_by(|a, b| b.1.cmp(&a.1));
    top.truncate(5);
    let pids: Vec<Pid> = top.iter().map(|(p, _)| Pid::from_u32(*p)).collect();
    let mut ng = NAMES.lock();
    let sys = ng.get_or_insert_with(System::new);
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), true, ProcessRefreshKind::nothing());
    let top = top
        .into_iter()
        .map(|(pid, vram)| TopVram {
            name: sys.process(Pid::from_u32(pid)).map(|p| crate::mcp::clean_text(&p.name().to_string_lossy(), 60)).unwrap_or_else(|| format!("pid {pid}")),
            vram,
        })
        .collect();
    Some(BarGpu { name: a.name.clone(), util: a.util, vram_used: a.vram_used, vram_total: a.vram_total, top })
}

/// Resource use of each pane's process tree (the pane line shows it when it is significant).
#[tauri::command(async)]
pub fn machine_panes() -> Vec<PaneUse> {
    snapshot().panes
}

// =====================================================================================
// MCP tools
// =====================================================================================

/// What `mcp.rs` knows about a pane. `visible` = its title, workspace, cwd and session may go to agents.
#[derive(Clone, Debug, Default)]
pub struct PaneMeta {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub workspace: String,
    pub visible: bool,
}

fn r1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}
fn gbv(b: u64) -> f64 {
    (b as f64 / (1u64 << 30) as f64 * 100.0).round() / 100.0
}
fn mbv(b: u64) -> u64 {
    (b as f64 / MB).round() as u64
}

fn gpu_json(l: &Light) -> Value {
    match &l.gpu {
        None => Value::Null,
        Some(g) => {
            let main = g.primary().map(|a| a.luid.clone());
            Value::Array(
                g.adapters
                    .iter()
                    .map(|a| {
                        json!({
                            "name": crate::mcp::clean_text(&a.name, 80),
                            "main": Some(&a.luid) == main.as_ref(),
                            "util_pct": r1(a.util),
                            "vram_used_gb": gbv(a.vram_used),
                            "vram_total_gb": a.vram_total.map(gbv),
                            "vram_free_gb": a.vram_total.map(|t| gbv(t.saturating_sub(a.vram_used))),
                            "vram_pct": a.vram_total.map(|t| r1(pct(a.vram_used, t))),
                        })
                    })
                    .collect(),
            )
        }
    }
}

fn totals_json(l: &Light) -> Value {
    json!({
        "cpu": {"total_pct": r1(l.cpu), "cores": l.cores, "core_avg_pct": r1(l.core_avg), "core_max_pct": r1(l.core_max), "cores_over_90pct": l.cores_busy},
        "ram": {"used_gb": gbv(l.ram_used), "total_gb": gbv(l.ram_total), "pct": r1(l.ram_pct())},
        "commit": match (l.commit_used, l.commit_limit) {
            (Some(u), Some(t)) => json!({"used_gb": gbv(u), "limit_gb": gbv(t), "pct": r1(pct(u, t))}),
            _ => Value::Null,
        },
        "gpu": gpu_json(l),
    })
}

fn pane_json(id: &str, panes: &[PaneMeta], ag: &HashMap<String, AgentNote>, home: Option<&str>) -> Value {
    let Some(m) = panes.iter().find(|p| p.id == id) else {
        return json!({"pane_id": id});
    };
    let mut v = json!({"pane_id": m.id, "kind": m.kind});
    if m.visible {
        v["title"] = json!(m.title);
        v["workspace"] = json!(m.workspace);
        if let Some(a) = ag.get(id) {
            v["agent"] = json!(crate::mcp::clean_text(&a.agent, 20));
            if let Some(s) = a.session_id.as_deref().filter(|s| crate::agents::is_session_id(s)) {
                v["session_id"] = json!(s);
            }
            if let Some(c) = &a.cwd {
                v["cwd"] = json!(procs::tidy_path(c, home));
            }
        }
    }
    v
}

fn proc_json(r: &ProcRow, panes: &[PaneMeta], ag: &HashMap<String, AgentNote>, home: Option<&str>) -> Value {
    let mut v = json!({
        "pid": r.pid, "name": r.name, "kind": r.kind,
        "cpu_pct": r1(r.cpu), "ram_mb": mbv(r.ram), "vram_mb": mbv(r.vram), "gpu_pct": r1(r.gpu),
    });
    // The folder only goes out for processes of panes the agents may see: that is what maps a job to its pane. Other programs
    // of the user (games, browsers…) keep their folders to themselves; name and kind say enough.
    let visible = match &r.pane {
        None => false,
        Some(p) => panes.iter().any(|m| m.id == *p && m.visible),
    };
    if let Some(p) = &r.pane {
        v["pane"] = pane_json(p, panes, ag, home);
    }
    if visible {
        if let Some(c) = &r.cwd {
            v["cwd"] = json!(c);
        }
    }
    v
}

fn arg_top(args: &Value) -> Result<usize, String> {
    match args.get("top") {
        None | Some(Value::Null) => Ok(TOP_DEFAULT),
        Some(v) => match v.as_u64() {
            Some(n) if (1..=TOP_MAX as u64).contains(&n) => Ok(n as usize),
            _ => Err(format!("'top' must be an integer 1-{TOP_MAX}")),
        },
    }
}

/// `machine_status`: the JSON text for the agent.
pub fn tool_machine_status(panes: &[PaneMeta], args: &Value) -> Result<String, String> {
    if let Some(o) = args.as_object() {
        if let Some(k) = o.keys().find(|k| *k != "top") {
            return Err(format!("unknown argument '{}'", crate::mcp::clean_text(k, 40)));
        }
    }
    let top = arg_top(args)?;
    let s = snapshot();
    let ag = agents();
    let home = std::env::var("USERPROFILE").ok().or_else(|| std::env::var("HOME").ok());
    let h = home.as_deref();
    let list = |key: u8| -> Vec<Value> {
        let mut v: Vec<&ProcRow> = s.procs.iter().filter(|r| r.pid != 0).collect();
        match key {
            0 => v.sort_by(|a, b| b.cpu.total_cmp(&a.cpu)),
            1 => v.sort_by(|a, b| b.ram.cmp(&a.ram)),
            _ => {
                v.retain(|r| r.vram > 0);
                v.sort_by(|a, b| b.vram.cmp(&a.vram))
            }
        }
        v.into_iter().take(top).map(|r| proc_json(r, panes, &ag, h)).collect()
    };
    let pane_list: Vec<Value> = s
        .panes
        .iter()
        .map(|p| {
            let mut v = pane_json(&p.pane_id, panes, &ag, h);
            v["cpu_pct"] = json!(r1(p.cpu));
            v["ram_mb"] = json!(mbv(p.ram));
            v["vram_mb"] = json!(mbv(p.vram));
            v["processes"] = json!(p.procs);
            v
        })
        .collect();
    let mut out = totals_json(&s.light);
    out["notice"] = json!(crate::mcp::DATA_NOTICE);
    out["age_ms"] = json!(s.at.map(|t| t.elapsed().as_millis() as u64).unwrap_or(0));
    out["sample_ms"] = json!(s.took_ms);
    out["top_cpu"] = json!(list(0));
    out["top_ram"] = json!(list(1));
    out["top_vram"] = json!(list(2));
    out["panes"] = json!(pane_list);
    out["notes"] = json!("cpu_pct of a process = share of the WHOLE machine. ram_mb = working set. vram_mb = dedicated GPU memory \
        (Task Manager's number); shared allocations count in every process using them, so the per-process sum can exceed the \
        adapter's used total. pane = the Orchestra pane whose process tree contains it.");
    Ok(out.to_string())
}

/// Definitions of the two tools (added to `tools/list` by mcp.rs).
pub fn mcp_tool_defs() -> Vec<Value> {
    vec![
        json!({
            "name": "machine_status",
            "description": "Read-only. Resources of the user's PC right now: CPU (total and per-core summary), RAM, commit charge, \
                GPU utilisation and VRAM used/total, and the top processes by CPU, RAM and VRAM, each with a coarse kind (godot, \
                cargo, node, python, comfyui, agy, claude, codex, other), its Orchestra pane (and, when local terminals are exposed, \
                the pane title, agent session id and working folder) plus a per-pane total. Many agents share this PC: call it \
                BEFORE launching something heavy (a Godot render, a cargo build, ComfyUI, a model) or when things are slow, to see \
                who is using what. Cached ~2 s, cheap to call. Never returns command lines or credentials.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "top": {"type": "integer", "minimum": 1, "maximum": TOP_MAX, "default": TOP_DEFAULT,
                            "description": "How many processes in each top list (1-25, default 8)"}
                },
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": true, "idempotentHint": true, "openWorldHint": false}
        }),
        json!({
            "name": "wait_for_resources",
            "description": "Read-only. Blocks until the PC has room, then returns; use it instead of polling machine_status before \
                launching something heavy (\"launch when there is room\"). The thresholds must hold for hold_secs in a row (RAM, \
                commit and VRAM in every reading; CPU as the average over that window). Several waiting agents are served oldest \
                first, and after one is let through the others ignore the next 10 s so its launch shows up in the numbers first. \
                Returns {met, waited_secs, failing, status} either way; met=false after timeout_secs (max 600 per call: call it \
                again to keep waiting). At most 8 agents can wait at once; a 9th gets the current status at once. A VRAM \
                threshold on a machine without GPU data is an error.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "cpu_max_pct": {"type": "number", "minimum": 1, "maximum": 100, "description": "Average CPU % must be at most this"},
                    "ram_max_pct": {"type": "number", "minimum": 1, "maximum": 100, "description": "RAM in use must be at most this %"},
                    "commit_max_pct": {"type": "number", "minimum": 1, "maximum": 100, "description": "Commit charge (RAM + page file) at most this %"},
                    "vram_free_min_gb": {"type": "number", "minimum": 0, "maximum": 1024, "description": "Free dedicated VRAM of the main GPU at least this many GB"},
                    "vram_max_pct": {"type": "number", "minimum": 1, "maximum": 100, "description": "VRAM in use of the main GPU at most this %"},
                    "hold_secs": {"type": "integer", "minimum": 0, "maximum": wait::MAX_HOLD_SECS, "default": wait::DEFAULT_HOLD_SECS,
                                  "description": "How long the thresholds must hold in a row (default 10 s)"},
                    "timeout_secs": {"type": "integer", "minimum": 1, "maximum": wait::MAX_TIMEOUT_SECS, "default": wait::DEFAULT_TIMEOUT_SECS,
                                     "description": "Give up after this many seconds (1-600, default 300)"}
                },
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": true, "idempotentHint": false, "openWorldHint": false}
        }),
    ]
}

// ---------- wait_for_resources ----------

static QUEUE: Mutex<Option<wait::Queue>> = Mutex::new(None);
/// Poll step while waiting.
const STEP: Duration = Duration::from_millis(1000);

fn num_arg(args: &Value, key: &str, lo: f64, hi: f64) -> Result<Option<f64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_f64() {
            Some(n) if n.is_finite() && (lo..=hi).contains(&n) => Ok(Some(n)),
            _ => Err(format!("'{key}' must be a number between {lo} and {hi}")),
        },
    }
}

pub const WAIT_KEYS: [&str; 7] = ["cpu_max_pct", "ram_max_pct", "commit_max_pct", "vram_free_min_gb", "vram_max_pct", "hold_secs", "timeout_secs"];

/// Validated arguments: (conditions, hold s, timeout s).
pub fn parse_wait_args(args: &Value) -> Result<(wait::Conds, u64, u64), String> {
    if let Some(o) = args.as_object() {
        if let Some(k) = o.keys().find(|k| !WAIT_KEYS.contains(&k.as_str())) {
            return Err(format!("unknown argument '{}'", crate::mcp::clean_text(k, 40)));
        }
    } else if !args.is_null() {
        return Err("arguments must be an object".into());
    }
    let c = wait::Conds {
        cpu_max_pct: num_arg(args, "cpu_max_pct", 1.0, 100.0)?,
        ram_max_pct: num_arg(args, "ram_max_pct", 1.0, 100.0)?,
        commit_max_pct: num_arg(args, "commit_max_pct", 1.0, 100.0)?,
        vram_free_min: num_arg(args, "vram_free_min_gb", 0.0, 1024.0)?.map(|g| (g * (1u64 << 30) as f64) as u64),
        vram_max_pct: num_arg(args, "vram_max_pct", 1.0, 100.0)?,
    };
    if c.is_empty() {
        return Err("give at least one threshold: cpu_max_pct, ram_max_pct, commit_max_pct, vram_free_min_gb or vram_max_pct".into());
    }
    let hold = num_arg(args, "hold_secs", 0.0, wait::MAX_HOLD_SECS as f64)?.map(|h| h.round() as u64).unwrap_or(wait::DEFAULT_HOLD_SECS);
    let timeout = num_arg(args, "timeout_secs", 1.0, wait::MAX_TIMEOUT_SECS as f64)?.map(|h| h.round() as u64).unwrap_or(wait::DEFAULT_TIMEOUT_SECS);
    Ok((c, hold, timeout))
}

/// Result of a wait, for the audit and the answer.
pub struct WaitOutcome {
    pub text: String,
    pub is_error: bool,
    /// "met" | "timeout" | "busy" | "no-gpu" | "invalid"
    pub outcome: &'static str,
}

/// `wait_for_resources`: blocks (≤ 600 s) until the thresholds hold, and returns the totals either way.
pub fn tool_wait_for_resources(args: &Value) -> WaitOutcome {
    let (conds, hold, timeout) = match parse_wait_args(args) {
        Ok(x) => x,
        Err(e) => return WaitOutcome { text: e, is_error: true, outcome: "invalid" },
    };
    let t0 = Instant::now();
    let now = || t0.elapsed().as_secs_f64();
    let first = light();
    let answer = |met: bool, outcome: &'static str, l: &Light, why: Option<String>| {
        let mut v = json!({
            "met": met,
            "waited_secs": r1(now()),
            "failing": conds.failing(&l.reading()),
            "status": totals_json(l),
        });
        if let Some(w) = why {
            v["reason"] = json!(w);
        }
        WaitOutcome { text: v.to_string(), is_error: false, outcome }
    };
    if conds.wants_vram() && first.primary().and_then(|a| a.vram_total).is_none() {
        let mut o = answer(false, "no-gpu", &first, Some("no GPU memory data on this machine: VRAM thresholds can never be met".into()));
        o.is_error = true;
        return o;
    }
    let Some(ticket) = QUEUE.lock().get_or_insert_with(Default::default).join() else {
        return answer(false, "busy", &first, Some(format!("{} agents are already waiting; try again later", wait::MAX_WAITERS)));
    };
    // The queue is shared between threads and its clock is this process's monotonic time.
    let epoch = clock_secs();
    let mut w = wait::Waiter::new(conds, hold, epoch, timeout);
    let mut last = first;
    let result = loop {
        let t = clock_secs();
        let ignore = QUEUE.lock().as_ref().map(|q| q.ignore_before()).unwrap_or(f64::NEG_INFINITY);
        w.push(t, last.reading(), ignore);
        let ok = w.satisfied(t);
        let granted = QUEUE.lock().get_or_insert_with(Default::default).try_grant(ticket, ok, t);
        if granted {
            break answer(true, "met", &last, None);
        }
        if w.timed_out(t) {
            break answer(false, "timeout", &last, Some(format!("thresholds did not hold for {hold} s within {timeout} s")));
        }
        std::thread::sleep(STEP);
        last = light();
    };
    if let Some(q) = QUEUE.lock().as_mut() {
        q.leave(ticket);
    }
    result
}

/// Monotonic seconds shared by all waiters (for the queue's settle time).
fn clock_secs() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_args_are_validated() {
        assert!(parse_wait_args(&json!({})).unwrap_err().contains("at least one threshold"));
        assert!(parse_wait_args(&json!({"ram_max_pct": 0})).is_err());
        assert!(parse_wait_args(&json!({"ram_max_pct": 101})).is_err());
        assert!(parse_wait_args(&json!({"ram_max_pct": "70"})).is_err());
        assert!(parse_wait_args(&json!({"ram_max_pct": 70, "timeout_secs": 601})).is_err());
        assert!(parse_wait_args(&json!({"ram_max_pct": 70, "rm": 1})).unwrap_err().contains("unknown argument"));
        assert!(parse_wait_args(&json!([1])).is_err());
        let (c, h, t) = parse_wait_args(&json!({"ram_max_pct": 70, "vram_free_min_gb": 4, "cpu_max_pct": 85})).unwrap();
        assert_eq!((c.ram_max_pct, c.cpu_max_pct, c.vram_free_min), (Some(70.0), Some(85.0), Some(4 << 30)));
        assert_eq!((h, t), (wait::DEFAULT_HOLD_SECS, wait::DEFAULT_TIMEOUT_SECS));
        let (_, h, t) = parse_wait_args(&json!({"vram_max_pct": 80, "hold_secs": 0, "timeout_secs": 1})).unwrap();
        assert_eq!((h, t), (0, 1));
    }

    #[test]
    fn invalid_wait_is_an_error_without_waiting() {
        let t = Instant::now();
        let o = tool_wait_for_resources(&json!({"hold_secs": 5}));
        assert!(o.is_error && o.outcome == "invalid");
        assert!(t.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn status_top_argument() {
        assert_eq!(arg_top(&json!({})).unwrap(), TOP_DEFAULT);
        assert_eq!(arg_top(&json!({"top": 3})).unwrap(), 3);
        assert!(arg_top(&json!({"top": 0})).is_err());
        assert!(arg_top(&json!({"top": 26})).is_err());
        assert!(arg_top(&json!({"top": "5"})).is_err());
        assert!(tool_machine_status(&[], &json!({"x": 1})).is_err());
    }

    /// Hidden local panes: only id and kind; visible ones: title, workspace, agent session and cwd.
    #[test]
    fn pane_details_follow_visibility() {
        let panes = vec![
            PaneMeta { id: "p1".into(), title: "build".into(), kind: "claude".into(), workspace: "W".into(), visible: true },
            PaneMeta { id: "p2".into(), title: "secret".into(), kind: "shell".into(), workspace: "W".into(), visible: false },
        ];
        let sid = "0123abcd-0123-0123-0123-0123456789ab";
        let ag = HashMap::from([
            ("p1".to_string(), AgentNote { agent: "claude".into(), session_id: Some(sid.into()), cwd: Some("C:\\Users\\U\\proj".into()) }),
            ("p2".to_string(), AgentNote { agent: "claude".into(), session_id: Some(sid.into()), cwd: Some("C:\\x".into()) }),
        ]);
        let v = pane_json("p1", &panes, &ag, Some("C:\\Users\\U"));
        assert_eq!((v["title"].as_str(), v["session_id"].as_str(), v["cwd"].as_str()), (Some("build"), Some(sid), Some("~\\proj")));
        let v = pane_json("p2", &panes, &ag, None);
        assert_eq!(v, json!({"pane_id": "p2", "kind": "shell"}));
        assert_eq!(pane_json("zz", &panes, &ag, None), json!({"pane_id": "zz"}));
        // A process inside a hidden pane does not give its cwd away either.
        let r = ProcRow { pid: 9, name: "godot.exe".into(), kind: "godot", pane: Some("p2".into()), cwd: Some("E:\\proj".into()), ..Default::default() };
        assert!(proc_json(&r, &panes, &ag, None).get("cwd").is_none());
        // Nor a process outside Orchestra (another program of the user).
        let r = ProcRow { pane: None, ..r };
        assert!(proc_json(&r, &panes, &ag, None).get("cwd").is_none());
        // A process of a visible pane does.
        let r = ProcRow { pane: Some("p1".into()), ..r };
        assert_eq!(proc_json(&r, &panes, &ag, None)["cwd"], "E:\\proj");
        // A bad session id is not passed on.
        let bad = HashMap::from([("p1".to_string(), AgentNote { session_id: Some("../../x".into()), ..Default::default() })]);
        assert!(pane_json("p1", &panes, &bad, None).get("session_id").is_none());
    }

    /// Real run: `cargo test --bin orchestra machine_real -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn machine_real() {
        let t = Instant::now();
        let s = tool_machine_status(&[], &json!({"top": 5})).unwrap();
        println!("first call {:?}", t.elapsed());
        let t = Instant::now();
        let _ = tool_machine_status(&[], &json!({})).unwrap();
        println!("cached call {:?}", t.elapsed());
        std::thread::sleep(Duration::from_millis(2100));
        let t = Instant::now();
        let _ = snapshot();
        println!("warm refresh {:?} (took_ms {})", t.elapsed(), snapshot().took_ms);
        let v: Value = serde_json::from_str(&s).unwrap();
        println!("{}", serde_json::to_string_pretty(&v).unwrap());
        println!("bar: {:?}", bar_gpu());
    }
}

