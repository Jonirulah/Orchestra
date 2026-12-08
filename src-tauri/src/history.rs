//! Short metrics history (last hour) for the charts panel of the status bar.
//!
//! A ring of points pruned by TIME (older than `MAX_AGE_SECS` goes) and by COUNT (`MAX_POINTS`), with a minimum
//! gap between points (`MIN_GAP_SECS`) so faster sampling does not fill the cap before the hour is up.
//! Used by the local sampler (metrics.rs) and by each remote monitor (remote_metrics.rs). All in memory: nothing is saved.

use serde::Serialize;
use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

/// History window: one hour.
pub const MAX_AGE_SECS: u64 = 3600;
/// Minimum gap between two stored points (s). With samples every 5 s all are kept; every 2-3 s, one in two.
pub const MIN_GAP_SECS: u64 = 4;
/// Point cap: one hour at one point every `MIN_GAP_SECS`.
pub const MAX_POINTS: usize = (MAX_AGE_SECS / MIN_GAP_SECS) as usize;

/// One history point. `swap*` and `disk*` are `None` when the source does not provide them (no swap, no disk data):
/// the chart skips them instead of drawing fake zeros.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Point {
    /// Unix seconds.
    pub t: u64,
    pub cpu: f64,
    pub ram_used: u64,
    pub ram_total: u64,
    pub swap_used: Option<u64>,
    pub swap_total: Option<u64>,
    pub net_in: f64,
    pub net_out: f64,
    pub disk_read: Option<f64>,
    pub disk_write: Option<f64>,
    /// Main GPU utilisation (%) and dedicated VRAM; `None` without GPU data.
    pub gpu: Option<f64>,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
}

/// Unix seconds now (0 if the clock is before 1970).
pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[derive(Default, Debug)]
pub struct Ring {
    pts: VecDeque<Point>,
}

impl Ring {
    pub const fn new() -> Self {
        Ring { pts: VecDeque::new() }
    }

    /// Adds a point (if it respects the minimum gap) and prunes old points relative to its timestamp.
    /// Returns `true` if it was stored. A clock going backwards drops the points "from the future".
    pub fn push(&mut self, p: Point) -> bool {
        while self.pts.back().map(|b| b.t > p.t).unwrap_or(false) {
            self.pts.pop_back();
        }
        if let Some(b) = self.pts.back() {
            if p.t < b.t + MIN_GAP_SECS {
                return false;
            }
        }
        let now = p.t;
        self.pts.push_back(p);
        self.prune(now);
        while self.pts.len() > MAX_POINTS {
            self.pts.pop_front();
        }
        true
    }

    /// Removes points older than one hour relative to `now`.
    pub fn prune(&mut self, now: u64) {
        while self.pts.front().map(|f| f.t.saturating_add(MAX_AGE_SECS) < now).unwrap_or(false) {
            self.pts.pop_front();
        }
    }

    pub fn clear(&mut self) {
        self.pts.clear();
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.pts.len()
    }

    /// Copy of the points from the last hour relative to `now`, oldest to newest.
    pub fn snapshot(&self, now: u64) -> Vec<Point> {
        self.pts.iter().filter(|p| p.t.saturating_add(MAX_AGE_SECS) >= now).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(t: u64) -> Point {
        Point { t, cpu: 1.0, ..Default::default() }
    }

    #[test]
    fn prunes_by_time() {
        let mut r = Ring::new();
        for i in 0..10 {
            assert!(r.push(pt(1000 + i * 600))); // one every 10 min: 0..90 min
        }
        // the last one is at 1000+5400; only the last hour remains (>= 1000+1800)
        let s = r.snapshot(1000 + 5400);
        assert_eq!(s.first().unwrap().t, 1000 + 1800);
        assert_eq!(s.len(), 7);
        assert_eq!(r.len(), 7);
        // viewed later, with no new points: the snapshot also filters
        assert_eq!(r.snapshot(1000 + 5400 + 3600 + 1).len(), 0);
    }

    #[test]
    fn point_cap_and_minimum_gap() {
        let mut r = Ring::new();
        assert!(r.push(pt(100)));
        assert!(!r.push(pt(101)), "too soon");
        assert!(!r.push(pt(103)));
        assert!(r.push(pt(104)));
        let mut t = 104;
        for _ in 0..(MAX_POINTS * 2) {
            t += MIN_GAP_SECS;
            r.push(pt(t));
        }
        assert!(r.len() <= MAX_POINTS);
        assert_eq!(r.len(), MAX_POINTS);
        assert_eq!(r.snapshot(t).last().unwrap().t, t);
    }

    #[test]
    fn clock_going_backwards_leaves_no_future_points() {
        let mut r = Ring::new();
        r.push(pt(1000));
        r.push(pt(1005));
        r.push(pt(1010));
        assert!(r.push(pt(1004)));
        let ts: Vec<u64> = r.snapshot(1004).iter().map(|p| p.t).collect();
        assert_eq!(ts, vec![1000, 1004]);
    }

    #[test]
    fn clear_empties() {
        let mut r = Ring::new();
        r.push(pt(10));
        r.push(pt(20));
        r.clear();
        assert_eq!(r.len(), 0);
        assert!(r.snapshot(20).is_empty());
        assert!(r.push(pt(21)), "after clearing there is no minimum gap to respect");
    }

    #[test]
    fn serializes_camel_case_and_none_as_null() {
        let p = Point { t: 5, swap_used: None, disk_read: Some(2.0), ..Default::default() };
        let j = serde_json::to_string(&p).unwrap();
        assert!(j.contains("\"ramUsed\":0") && j.contains("\"swapUsed\":null") && j.contains("\"diskRead\":2.0"), "{j}");
    }
}
