//! `wait_for_resources`: thresholds, the «holds for N seconds» window and the order between waiters. Pure: the clock
//! and the readings come from outside, so the tests don't sleep.
//!
//! Rules (also in the tool description and the user guide):
//! - A waiter is satisfied when, over its last `hold_secs`, every reading met the RAM / commit / VRAM thresholds and the
//!   AVERAGE CPU met the CPU threshold (CPU is spiky; one busy second should not restart the wait).
//! - Order: among waiters that are satisfied at the same moment, the oldest one goes first (a ticket number).
//! - After any grant, the others discard the readings of the next `SETTLE_SECS`: whatever the granted agent launches must
//!   show up in the numbers before the next one is let through (otherwise all would see the same free room at once).
//! - At most `MAX_WAITERS` at a time (each one holds an HTTP connection); the next gets the current status at once.

use std::collections::VecDeque;

pub const MAX_WAITERS: usize = 8;
pub const SETTLE_SECS: f64 = 10.0;
pub const MAX_TIMEOUT_SECS: u64 = 600;
pub const DEFAULT_TIMEOUT_SECS: u64 = 300;
pub const MAX_HOLD_SECS: u64 = 300;
pub const DEFAULT_HOLD_SECS: u64 = 10;

/// One reading of the totals (what the thresholds look at).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    pub cpu_pct: f64,
    pub ram_pct: f64,
    pub commit_pct: Option<f64>,
    /// Free dedicated memory of the main GPU (bytes) and its use in %. `None` = no GPU data.
    pub vram_free: Option<u64>,
    pub vram_pct: Option<f64>,
}

/// Thresholds asked for. At least one must be set.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Conds {
    pub cpu_max_pct: Option<f64>,
    pub ram_max_pct: Option<f64>,
    pub commit_max_pct: Option<f64>,
    pub vram_free_min: Option<u64>,
    pub vram_max_pct: Option<f64>,
}

impl Conds {
    pub fn is_empty(&self) -> bool {
        self.cpu_max_pct.is_none() && self.ram_max_pct.is_none() && self.commit_max_pct.is_none() && self.vram_free_min.is_none() && self.vram_max_pct.is_none()
    }
    pub fn wants_vram(&self) -> bool {
        self.vram_free_min.is_some() || self.vram_max_pct.is_some()
    }
    /// Thresholds that a single reading must meet (everything except CPU, which goes by the average).
    fn point_ok(&self, r: &Reading) -> bool {
        let le = |lim: Option<f64>, v: Option<f64>| match lim {
            None => true,
            Some(l) => v.is_some_and(|v| v <= l),
        };
        le(self.ram_max_pct, Some(r.ram_pct))
            && le(self.commit_max_pct, r.commit_pct)
            && le(self.vram_max_pct, r.vram_pct)
            && self.vram_free_min.is_none_or(|m| r.vram_free.is_some_and(|f| f >= m))
    }
    /// Which thresholds fail in this reading (for the answer: "ram 91% > 85%").
    pub fn failing(&self, r: &Reading) -> Vec<String> {
        let mut v = Vec::new();
        if let Some(l) = self.cpu_max_pct {
            if r.cpu_pct > l {
                v.push(format!("cpu {:.0}% > {l:.0}%", r.cpu_pct));
            }
        }
        if let Some(l) = self.ram_max_pct {
            if r.ram_pct > l {
                v.push(format!("ram {:.0}% > {l:.0}%", r.ram_pct));
            }
        }
        if let Some(l) = self.commit_max_pct {
            match r.commit_pct {
                Some(c) if c <= l => {}
                Some(c) => v.push(format!("commit {c:.0}% > {l:.0}%")),
                None => v.push("commit unknown".into()),
            }
        }
        if let Some(l) = self.vram_max_pct {
            match r.vram_pct {
                Some(c) if c <= l => {}
                Some(c) => v.push(format!("vram {c:.0}% > {l:.0}%")),
                None => v.push("vram unknown".into()),
            }
        }
        if let Some(m) = self.vram_free_min {
            match r.vram_free {
                Some(f) if f >= m => {}
                Some(f) => v.push(format!("vram free {:.1} GB < {:.1} GB", gb(f), gb(m))),
                None => v.push("vram unknown".into()),
            }
        }
        v
    }
}

pub fn gb(b: u64) -> f64 {
    b as f64 / (1u64 << 30) as f64
}

/// One waiter's window of readings.
#[derive(Debug)]
pub struct Waiter {
    pub conds: Conds,
    pub hold: f64,
    pub deadline: f64,
    window: VecDeque<(f64, Reading)>,
    /// Start of the current unbroken run of good readings.
    since: Option<f64>,
}

impl Waiter {
    pub fn new(conds: Conds, hold_secs: u64, now: f64, timeout_secs: u64) -> Self {
        Waiter { conds, hold: hold_secs as f64, deadline: now + timeout_secs as f64, window: VecDeque::new(), since: None }
    }

    /// Adds a reading. Readings before `ignore_before` (settling after someone else's grant) are not counted.
    pub fn push(&mut self, now: f64, r: Reading, ignore_before: f64) {
        if now < ignore_before {
            self.window.clear();
            self.since = None;
            return;
        }
        if !self.conds.point_ok(&r) {
            self.window.clear();
            self.since = None;
            return;
        }
        if self.since.is_none() {
            self.since = Some(now);
        }
        self.window.push_back((now, r));
        // Keep only the hold window (plus the reading right at its start).
        while self.window.len() > 1 && self.window[1].0 <= now - self.hold {
            self.window.pop_front();
        }
    }

    /// Thresholds held long enough (and average CPU within its limit)?
    pub fn satisfied(&self, now: f64) -> bool {
        let Some(since) = self.since else { return false };
        if now - since + 1e-9 < self.hold || self.window.is_empty() {
            return false;
        }
        match self.conds.cpu_max_pct {
            None => true,
            Some(l) => {
                let avg = self.window.iter().map(|(_, r)| r.cpu_pct).sum::<f64>() / self.window.len() as f64;
                avg <= l
            }
        }
    }

    pub fn timed_out(&self, now: f64) -> bool {
        now >= self.deadline
    }
}

/// The shared queue: tickets in order, which are satisfied now, and the last grant.
#[derive(Debug, Default)]
pub struct Queue {
    next: u64,
    /// (ticket, satisfied at its last check)
    pub waiting: Vec<(u64, bool)>,
    pub last_grant: Option<f64>,
}

impl Queue {
    /// A ticket, or `None` if there are already `MAX_WAITERS`.
    pub fn join(&mut self) -> Option<u64> {
        if self.waiting.len() >= MAX_WAITERS {
            return None;
        }
        self.next += 1;
        self.waiting.push((self.next, false));
        Some(self.next)
    }
    pub fn leave(&mut self, ticket: u64) {
        self.waiting.retain(|(t, _)| *t != ticket);
    }
    /// Readings before this moment don't count (settling after the last grant).
    pub fn ignore_before(&self) -> f64 {
        self.last_grant.map(|t| t + SETTLE_SECS).unwrap_or(f64::NEG_INFINITY)
    }
    /// Records whether `ticket` is satisfied now and decides if it goes: only if no OLDER waiter is satisfied too.
    /// A grant removes the ticket and starts the settling time for the rest.
    pub fn try_grant(&mut self, ticket: u64, satisfied: bool, now: f64) -> bool {
        if let Some(e) = self.waiting.iter_mut().find(|(t, _)| *t == ticket) {
            e.1 = satisfied;
        }
        if !satisfied {
            return false;
        }
        let older_ready = self.waiting.iter().any(|(t, s)| *t < ticket && *s);
        if older_ready {
            return false;
        }
        self.leave(ticket);
        self.last_grant = Some(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(cpu: f64, ram: f64, vram_free_gb: f64) -> Reading {
        Reading { cpu_pct: cpu, ram_pct: ram, commit_pct: Some(50.0), vram_free: Some((vram_free_gb * (1u64 << 30) as f64) as u64), vram_pct: Some(50.0) }
    }

    fn conds() -> Conds {
        Conds { ram_max_pct: Some(70.0), cpu_max_pct: Some(85.0), vram_free_min: Some(4 << 30), ..Default::default() }
    }

    #[test]
    fn met_after_holding_for_the_window() {
        let mut w = Waiter::new(conds(), 5, 0.0, 60);
        for t in 0..5 {
            w.push(t as f64, r(20.0, 50.0, 6.0), f64::NEG_INFINITY);
            assert!(!w.satisfied(t as f64), "t={t}: not long enough yet");
        }
        w.push(5.0, r(20.0, 50.0, 6.0), f64::NEG_INFINITY);
        assert!(w.satisfied(5.0));
    }

    #[test]
    fn a_bad_ram_or_vram_reading_restarts_the_window() {
        let mut w = Waiter::new(conds(), 3, 0.0, 60);
        for t in 0..3 {
            w.push(t as f64, r(20.0, 50.0, 6.0), f64::NEG_INFINITY);
        }
        w.push(3.0, r(20.0, 75.0, 6.0), f64::NEG_INFINITY); // RAM over
        assert!(!w.satisfied(3.0));
        for t in 4..7 {
            w.push(t as f64, r(20.0, 50.0, 6.0), f64::NEG_INFINITY);
        }
        assert!(!w.satisfied(6.0), "only 2 s since the bad reading");
        w.push(7.0, r(20.0, 50.0, 6.0), f64::NEG_INFINITY);
        assert!(w.satisfied(7.0));
        w.push(8.0, r(20.0, 50.0, 3.0), f64::NEG_INFINITY); // VRAM free below 4 GB
        assert!(!w.satisfied(8.0));
    }

    #[test]
    fn cpu_goes_by_the_average() {
        let mut w = Waiter::new(conds(), 4, 0.0, 60);
        // One spike at 100 % among 60 %: average 68 % <= 85 %.
        for (t, c) in [(0, 60.0), (1, 60.0), (2, 100.0), (3, 60.0), (4, 60.0)] {
            w.push(t as f64, r(c, 50.0, 6.0), f64::NEG_INFINITY);
        }
        assert!(w.satisfied(4.0));
        // Sustained 95 %: not met.
        let mut w = Waiter::new(conds(), 4, 0.0, 60);
        for t in 0..10 {
            w.push(t as f64, r(95.0, 50.0, 6.0), f64::NEG_INFINITY);
        }
        assert!(!w.satisfied(9.0));
    }

    #[test]
    fn unknown_vram_never_meets_a_vram_threshold() {
        let mut w = Waiter::new(conds(), 0, 0.0, 60);
        w.push(0.0, Reading { cpu_pct: 1.0, ram_pct: 1.0, ..Default::default() }, f64::NEG_INFINITY);
        assert!(!w.satisfied(0.0));
        assert_eq!(conds().failing(&Reading::default()), vec!["vram unknown".to_string()]);
    }

    #[test]
    fn timeout() {
        let w = Waiter::new(conds(), 5, 100.0, 30);
        assert!(!w.timed_out(129.9));
        assert!(w.timed_out(130.0));
    }

    #[test]
    fn failing_lists_each_threshold() {
        let f = conds().failing(&r(90.0, 91.0, 2.0));
        assert_eq!(f, vec!["cpu 90% > 85%", "ram 91% > 70%", "vram free 2.0 GB < 4.0 GB"]);
        assert!(conds().failing(&r(10.0, 10.0, 8.0)).is_empty());
        assert!(Conds::default().is_empty() && !conds().is_empty() && conds().wants_vram());
    }

    #[test]
    fn oldest_satisfied_goes_first_then_the_rest_settle() {
        let mut q = Queue::default();
        let a = q.join().unwrap();
        let b = q.join().unwrap();
        q.try_grant(a, false, 0.0);
        assert!(q.try_grant(b, true, 1.0), "the older one is not ready: no head-of-line blocking");
        assert_eq!(q.ignore_before(), 1.0 + SETTLE_SECS);
        let mut q = Queue::default();
        let a = q.join().unwrap();
        let b = q.join().unwrap();
        // When a has flagged itself satisfied, b (younger) must wait for it.
        q.waiting[0].1 = true;
        assert!(!q.try_grant(b, true, 2.0));
        assert!(q.try_grant(a, true, 2.0));
        assert!(!q.waiting.iter().any(|(t, _)| *t == a), "granted: off the queue");
        assert!(q.try_grant(b, true, 3.0), "b is now the oldest");
    }

    #[test]
    fn settling_discards_readings_after_a_grant() {
        let mut w = Waiter::new(conds(), 2, 0.0, 60);
        for t in 0..3 {
            w.push(t as f64, r(10.0, 10.0, 8.0), f64::NEG_INFINITY);
        }
        assert!(w.satisfied(2.0));
        // Someone was granted at t=2: readings before t=12 don't count.
        w.push(3.0, r(10.0, 10.0, 8.0), 12.0);
        assert!(!w.satisfied(3.0));
        for t in 12..14 {
            w.push(t as f64, r(10.0, 10.0, 8.0), 12.0);
        }
        assert!(!w.satisfied(13.0), "only 1 s of good readings after settling");
        w.push(14.0, r(10.0, 10.0, 8.0), 12.0);
        assert!(w.satisfied(14.0));
    }

    #[test]
    fn at_most_max_waiters() {
        let mut q = Queue::default();
        for _ in 0..MAX_WAITERS {
            assert!(q.join().is_some());
        }
        assert!(q.join().is_none());
        q.leave(1);
        assert!(q.join().is_some());
    }
}
