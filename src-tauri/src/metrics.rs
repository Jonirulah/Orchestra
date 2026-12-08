//! Local metrics for the status bar (CPU, RAM, disk, network, uptime, host).
//!
//! Everything is read from the OS with `sysinfo`; nothing leaves the machine. A single `System`/`Networks`/`Disks`
//! lives behind a Mutex and only what is needed gets refreshed. Rates (bytes/s) come from the difference between
//! two readings of the cumulative counters and the REAL elapsed time, not the configured interval.
//! The first sample returns `ready: false` and zero rates (nothing to compare with).

use parking_lot::Mutex;
use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use sysinfo::{DiskRefreshKind, Disks, Networks, System};

use crate::history::{now_secs, Point, Ring};

/// Cumulative disk and network counters (sum of all devices that count).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub disk_read: u64,
    pub disk_write: u64,
    pub net_in: u64,
    pub net_out: u64,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Metrics {
    /// `false` on the first sample: rates and CPU have no reference yet.
    pub ready: bool,
    pub cpu: f32,
    pub ram_used: u64,
    pub ram_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    pub disk_read: f64,
    pub disk_write: f64,
    pub net_in: f64,
    pub net_out: f64,
    pub uptime: u64,
    pub hostname: String,
    /// Main GPU (utilisation, VRAM and the processes using the most). `None` = no GPU data (the bar hides those items).
    pub gpu: Option<crate::machine::BarGpu>,
}

/// Bytes per second between two readings of a cumulative counter.
/// Non-positive time or a counter that goes down (wraparound, interface that disappears) = 0, never a huge or negative number.
pub fn rate_per_sec(prev: u64, cur: u64, elapsed_secs: f64) -> f64 {
    if !(elapsed_secs > 0.0) || !elapsed_secs.is_finite() || cur < prev {
        return 0.0;
    }
    (cur - prev) as f64 / elapsed_secs
}

/// Does this network interface count? The loopback is excluded: it isn't network traffic.
pub fn counts_iface(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    if n.contains("loopback") || n == "lo" {
        return false;
    }
    // lo0, lo1…
    if let Some(rest) = n.strip_prefix("lo") {
        if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
    }
    true
}

/// Rates between two readings.
pub fn rates(prev: &Counters, cur: &Counters, elapsed_secs: f64) -> (f64, f64, f64, f64) {
    (
        rate_per_sec(prev.disk_read, cur.disk_read, elapsed_secs),
        rate_per_sec(prev.disk_write, cur.disk_write, elapsed_secs),
        rate_per_sec(prev.net_in, cur.net_in, elapsed_secs),
        rate_per_sec(prev.net_out, cur.net_out, elapsed_secs),
    )
}

struct Sampler {
    sys: System,
    nets: Networks,
    disks: Disks,
    last: Option<(Instant, Counters)>,
    hostname: String,
}

impl Sampler {
    fn new() -> Self {
        Sampler {
            sys: System::new(),
            nets: Networks::new_with_refreshed_list(),
            disks: Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing().with_io_usage()),
            last: None,
            hostname: System::host_name().unwrap_or_default(),
        }
    }

    fn sample(&mut self) -> Metrics {
        let now = Instant::now();
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        self.nets.refresh(true);
        self.disks.refresh_specifics(true, DiskRefreshKind::nothing().with_io_usage());

        let mut cur = Counters::default();
        for (name, data) in self.nets.iter() {
            if counts_iface(name) {
                cur.net_in = cur.net_in.saturating_add(data.total_received());
                cur.net_out = cur.net_out.saturating_add(data.total_transmitted());
            }
        }
        for d in self.disks.list() {
            let u = d.usage();
            cur.disk_read = cur.disk_read.saturating_add(u.total_read_bytes);
            cur.disk_write = cur.disk_write.saturating_add(u.total_written_bytes);
        }

        let mut m = Metrics {
            ready: false,
            cpu: self.sys.global_cpu_usage().clamp(0.0, 100.0),
            ram_used: self.sys.used_memory(),
            ram_total: self.sys.total_memory(),
            swap_used: self.sys.used_swap(),
            swap_total: self.sys.total_swap(),
            uptime: System::uptime(),
            hostname: self.hostname.clone(),
            gpu: crate::machine::bar_gpu(),
            ..Default::default()
        };
        if let Some((t0, prev)) = self.last {
            let (dr, dw, ni, no) = rates(&prev, &cur, now.duration_since(t0).as_secs_f64());
            m.ready = true;
            m.disk_read = dr;
            m.disk_write = dw;
            m.net_in = ni;
            m.net_out = no;
        }
        self.last = Some((now, cur));
        m
    }
}

static SAMPLER: Mutex<Option<Sampler>> = Mutex::new(None);

// ---------- last-hour history (charts panel) ----------

/// How often the history thread samples (s).
pub const HISTORY_STEP_SECS: u64 = 5;
static HISTORY: Mutex<Ring> = Mutex::new(Ring::new());
/// Generation of the history thread: 0 = stopped. `metrics_reset` bumps it and the live thread, seeing a different one, exits.
static HIST_GEN: AtomicU64 = AtomicU64::new(0);
static HIST_NEXT: AtomicU64 = AtomicU64::new(1);

/// History point from a local sample (no swap configured = `None`).
pub fn point_of(m: &Metrics, t: u64) -> Point {
    Point {
        t,
        cpu: m.cpu as f64,
        ram_used: m.ram_used,
        ram_total: m.ram_total,
        swap_used: (m.swap_total > 0).then_some(m.swap_used),
        swap_total: (m.swap_total > 0).then_some(m.swap_total),
        net_in: m.net_in,
        net_out: m.net_out,
        disk_read: Some(m.disk_read),
        disk_write: Some(m.disk_write),
        gpu: m.gpu.as_ref().map(|g| g.util),
        vram_used: m.gpu.as_ref().map(|g| g.vram_used),
        vram_total: m.gpu.as_ref().and_then(|g| g.vram_total),
    }
}

/// Starts (only once) the thread that samples every `HISTORY_STEP_SECS` with the SAME sampler as the bar:
/// rates use the real time between readings, so interleaved calls don't skew them. Doesn't refresh processes.
fn ensure_history() {
    if HIST_GEN.load(Ordering::SeqCst) != 0 {
        return;
    }
    let gen = HIST_NEXT.fetch_add(1, Ordering::SeqCst);
    if HIST_GEN.compare_exchange(0, gen, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        return; // someone else got here first
    }
    let _ = std::thread::Builder::new().name("metrics-history".into()).spawn(move || {
        let alive = || HIST_GEN.load(Ordering::SeqCst) == gen;
        while alive() {
            let m = SAMPLER.lock().get_or_insert_with(Sampler::new).sample();
            if m.ready && alive() {
                HISTORY.lock().push(point_of(&m, now_secs()));
            }
            for _ in 0..(HISTORY_STEP_SECS * 4) {
                if !alive() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    });
}

/// One sample. `async` so Tauri runs it on its pool and not on the window thread.
#[tauri::command(async)]
pub fn metrics_sample() -> Metrics {
    ensure_history();
    SAMPLER.lock().get_or_insert_with(Sampler::new).sample()
}

/// Points of the last hour (oldest to newest). Starts the history if it wasn't running.
#[tauri::command(async)]
pub fn metrics_history() -> Vec<Point> {
    ensure_history();
    HISTORY.lock().snapshot(now_secs())
}

/// Releases the sampler (when the bar is turned off): the next sample starts over without a reference.
/// Also stops the history thread and clears it.
#[tauri::command(async)]
pub fn metrics_reset() {
    HIST_GEN.store(0, Ordering::SeqCst);
    HISTORY.lock().clear();
    *SAMPLER.lock() = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_uses_elapsed_time() {
        assert_eq!(rate_per_sec(1000, 3000, 2.0), 1000.0);
        assert_eq!(rate_per_sec(1000, 3000, 0.5), 4000.0);
    }

    #[test]
    fn rate_zero_or_bad_elapsed_is_zero() {
        assert_eq!(rate_per_sec(0, 100, 0.0), 0.0);
        assert_eq!(rate_per_sec(0, 100, -1.0), 0.0);
        assert_eq!(rate_per_sec(0, 100, f64::NAN), 0.0);
        assert_eq!(rate_per_sec(0, 100, f64::INFINITY), 0.0);
    }

    #[test]
    fn rate_counter_wrap_is_zero() {
        assert_eq!(rate_per_sec(u64::MAX - 5, 10, 1.0), 0.0);
        assert_eq!(rate_per_sec(500, 100, 1.0), 0.0);
        assert_eq!(rate_per_sec(7, 7, 1.0), 0.0);
    }

    #[test]
    fn loopback_is_excluded() {
        assert!(!counts_iface("Loopback Pseudo-Interface 1"));
        assert!(!counts_iface("lo"));
        assert!(!counts_iface("lo0"));
        assert!(counts_iface("Ethernet"));
        assert!(counts_iface("Wi-Fi"));
        assert!(counts_iface("eth0"));
        assert!(counts_iface("local-area")); // starts with «lo» but isn't loopback
    }

    #[test]
    fn rates_map_each_counter() {
        let a = Counters { disk_read: 0, disk_write: 100, net_in: 1000, net_out: 50 };
        let b = Counters { disk_read: 400, disk_write: 300, net_in: 3000, net_out: 50 };
        assert_eq!(rates(&a, &b, 2.0), (200.0, 100.0, 1000.0, 0.0));
    }

    #[test]
    fn point_without_swap_omits_it() {
        let m = Metrics { ready: true, cpu: 12.5, ram_used: 3, ram_total: 8, swap_used: 0, swap_total: 0, disk_read: 1.0, ..Default::default() };
        let p = point_of(&m, 77);
        assert_eq!((p.t, p.cpu, p.ram_used, p.ram_total), (77, 12.5, 3, 8));
        assert_eq!((p.swap_used, p.swap_total), (None, None));
        assert_eq!(p.disk_read, Some(1.0));
        assert_eq!((p.gpu, p.vram_used, p.vram_total), (None, None, None), "no GPU: left out of the chart");
        let g = crate::machine::BarGpu { util: 40.0, vram_used: 3, vram_total: Some(12), ..Default::default() };
        let pg = point_of(&Metrics { gpu: Some(g), ..m.clone() }, 79);
        assert_eq!((pg.gpu, pg.vram_used, pg.vram_total), (Some(40.0), Some(3), Some(12)));
        let p2 = point_of(&Metrics { swap_used: 1, swap_total: 4, ..m }, 78);
        assert_eq!((p2.swap_used, p2.swap_total), (Some(1), Some(4)));
    }

    /// The reset (bar turned off) stops the history thread and clears it; the next use starts it again.
    #[test]
    fn reset_stops_and_clears_the_history() {
        ensure_history();
        let g1 = HIST_GEN.load(Ordering::SeqCst);
        assert_ne!(g1, 0, "starts lazily");
        ensure_history();
        assert_eq!(HIST_GEN.load(Ordering::SeqCst), g1, "a single thread");
        HISTORY.lock().push(Point { t: now_secs(), ..Default::default() });
        assert_eq!(metrics_history().len(), 1);
        metrics_reset();
        assert_eq!(HIST_GEN.load(Ordering::SeqCst), 0);
        assert!(HISTORY.lock().snapshot(now_secs()).is_empty());
        std::thread::sleep(Duration::from_millis(400));
        assert!(HISTORY.lock().snapshot(now_secs()).is_empty(), "the old thread doesn't write again");
        let _ = metrics_history();
        let g2 = HIST_GEN.load(Ordering::SeqCst);
        assert!(g2 != 0 && g2 != g1, "new thread, different generation");
        metrics_reset();
    }

    /// Real reading twice, 1 s apart. `cargo test --bin orchestra real_sample -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_sample() {
        let mut s = Sampler::new();
        let first = s.sample();
        assert!(!first.ready);
        std::thread::sleep(std::time::Duration::from_millis(1000));
        let m = s.sample();
        println!("{m:#?}");
        assert!(m.ready);
        assert!((0.0..=100.0).contains(&m.cpu));
        assert!(m.ram_total > 0 && m.ram_used <= m.ram_total);
        assert!(m.swap_used <= m.swap_total);
        assert!(m.disk_read >= 0.0 && m.disk_write >= 0.0 && m.net_in >= 0.0 && m.net_out >= 0.0);
        assert!(m.uptime > 0);
        assert!(!m.hostname.is_empty());
    }
}
