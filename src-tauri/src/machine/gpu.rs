//! GPU numbers from the Windows «GPU *» performance counters, as Task Manager computes them. Pure: no I/O.
//!
//! Instance names look like `pid_1234_luid_0x00000000_0x000133E5_phys_0[_eng_3_engtype_3D]` (process counters) or
//! `luid_0x00000000_0x000133E5_phys_0` (adapter counters). One process has one instance per adapter (memory) or per
//! engine (utilisation): memory is SUMMED per pid; utilisation follows Task Manager: per engine, the sum over processes;
//! the GPU % is the busiest engine (never the sum of all engines, that goes over 100 %); a process's % is its busiest engine.

use std::collections::HashMap;

/// A parsed counter instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inst {
    pub pid: Option<u32>,
    /// `0x00000000_0x000133e5` (lowercase): identifies the adapter.
    pub luid: String,
    pub phys: u32,
    pub eng: Option<u32>,
    pub engtype: Option<String>,
}

fn hex_part(s: &str) -> Option<&str> {
    let h = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))?;
    (!h.is_empty() && h.len() <= 8 && h.bytes().all(|b| b.is_ascii_hexdigit())).then_some(h)
}

/// Parses an instance name. Anything that doesn't follow the format: `None` (it is ignored, never guessed).
pub fn parse_instance(name: &str) -> Option<Inst> {
    let mut rest = name.trim();
    let mut pid = None;
    if let Some(r) = rest.strip_prefix("pid_") {
        let (n, r) = r.split_once('_')?;
        pid = Some(n.parse::<u32>().ok()?);
        rest = r;
    }
    let r = rest.strip_prefix("luid_")?;
    let mut it = r.splitn(3, '_');
    let hi = hex_part(it.next()?)?;
    let lo = hex_part(it.next()?)?;
    let r = it.next()?;
    let r = r.strip_prefix("phys_")?;
    let (phys_s, r) = match r.split_once('_') {
        Some((p, r)) => (p, Some(r)),
        None => (r, None),
    };
    let phys = phys_s.parse::<u32>().ok()?;
    let (mut eng, mut engtype) = (None, None);
    if let Some(r) = r {
        let r = r.strip_prefix("eng_")?;
        let (e, r) = r.split_once('_')?;
        eng = Some(e.parse::<u32>().ok()?);
        let t = r.strip_prefix("engtype_")?;
        engtype = Some(t.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == ' ').take(40).collect());
    }
    Some(Inst { pid, luid: luid_key_hex(hi, lo), phys, eng, engtype })
}

fn luid_key_hex(hi: &str, lo: &str) -> String {
    format!("0x{:0>8}_0x{:0>8}", hi.to_ascii_lowercase(), lo.to_ascii_lowercase())
}

/// Adapter key from a DXGI LUID (same text as in the counter names).
pub fn luid_key(high: i32, low: u32) -> String {
    format!("0x{:08x}_0x{:08x}", high as u32, low)
}

/// A physical adapter as DXGI reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct Adapter {
    pub luid: String,
    pub name: String,
    pub vram_total: u64,
}

/// One adapter in the result.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdapterUse {
    pub name: String,
    pub luid: String,
    /// Busiest engine, 0-100.
    pub util: f64,
    pub vram_used: u64,
    /// `None` = unknown (DXGI unavailable).
    pub vram_total: Option<u64>,
}

/// Per-process GPU use (all counted adapters together).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProcGpu {
    pub vram: u64,
    /// Busiest engine of the process, 0-100.
    pub util: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuSnap {
    pub adapters: Vec<AdapterUse>,
    pub procs: HashMap<u32, ProcGpu>,
}

impl GpuSnap {
    /// The adapter shown as «the GPU»: the one with the most dedicated memory.
    pub fn primary(&self) -> Option<&AdapterUse> {
        self.adapters.iter().max_by_key(|a| (a.vram_total.unwrap_or(0), a.vram_used))
    }
}

/// Builds the snapshot from the three counter arrays (already formatted values; invalid items left out).
/// `known`: physical adapters from DXGI (software adapters and those without dedicated memory already removed). Empty =
/// DXGI unavailable: every adapter with dedicated usage > 0 counts, without a total.
pub fn build(known: &[Adapter], adapter_mem: &[(String, u64)], proc_mem: &[(String, u64)], engines: &[(String, f64)]) -> GpuSnap {
    let mut used: HashMap<String, u64> = HashMap::new();
    for (n, v) in adapter_mem {
        if let Some(i) = parse_instance(n) {
            if i.pid.is_none() {
                *used.entry(i.luid).or_default() += v;
            }
        }
    }
    let counts = |luid: &str| -> bool {
        if known.is_empty() {
            used.get(luid).copied().unwrap_or(0) > 0
        } else {
            known.iter().any(|a| a.luid == luid)
        }
    };
    let mut procs: HashMap<u32, ProcGpu> = HashMap::new();
    for (n, v) in proc_mem {
        let Some(i) = parse_instance(n) else { continue };
        let (Some(pid), true) = (i.pid, counts(&i.luid)) else { continue };
        procs.entry(pid).or_default().vram += v;
    }
    // Engines: (luid, phys, eng) -> sum over processes; process -> its busiest engine.
    let mut eng_sum: HashMap<(String, u32, u32), f64> = HashMap::new();
    let mut per_proc_eng: HashMap<(u32, String, u32, u32), f64> = HashMap::new();
    for (n, v) in engines {
        let Some(i) = parse_instance(n) else { continue };
        let (Some(pid), Some(eng)) = (i.pid, i.eng) else { continue };
        if !counts(&i.luid) || !v.is_finite() || *v < 0.0 {
            continue;
        }
        *eng_sum.entry((i.luid.clone(), i.phys, eng)).or_default() += v;
        *per_proc_eng.entry((pid, i.luid, i.phys, eng)).or_default() += v;
    }
    for ((pid, ..), v) in per_proc_eng {
        let p = procs.entry(pid).or_default();
        p.util = p.util.max(v.min(100.0));
    }
    let mut adapters: Vec<AdapterUse> = Vec::new();
    let mut luids: Vec<String> = if known.is_empty() {
        used.iter().filter(|(_, v)| **v > 0).map(|(k, _)| k.clone()).collect()
    } else {
        known.iter().map(|a| a.luid.clone()).collect()
    };
    luids.sort();
    luids.dedup();
    for l in luids {
        let k = known.iter().find(|a| a.luid == l);
        let util = eng_sum.iter().filter(|((el, ..), _)| *el == l).map(|(_, v)| *v).fold(0.0_f64, f64::max).clamp(0.0, 100.0);
        adapters.push(AdapterUse {
            name: k.map(|a| a.name.clone()).unwrap_or_else(|| "GPU".into()),
            luid: l.clone(),
            util,
            vram_used: used.get(&l).copied().unwrap_or(0),
            vram_total: k.map(|a| a.vram_total),
        });
    }
    // Processes with nothing on the GPU are of no interest.
    procs.retain(|_, p| p.vram > 0 || p.util > 0.0);
    GpuSnap { adapters, procs }
}

#[cfg(test)]
mod tests {
    use super::*;

    const L: &str = "0x00000000_0x000133e5";

    #[test]
    fn parses_process_adapter_and_engine_names() {
        let i = parse_instance("pid_63304_luid_0x00000000_0x000133E5_phys_0").unwrap();
        assert_eq!((i.pid, i.luid.as_str(), i.phys, i.eng), (Some(63304), L, 0, None));
        let a = parse_instance("luid_0x00000000_0x000133e5_phys_0").unwrap();
        assert_eq!((a.pid, a.luid.as_str()), (None, L));
        let e = parse_instance("pid_10780_luid_0x00000000_0x000133e5_phys_0_eng_11_engtype_copy").unwrap();
        assert_eq!((e.pid, e.eng, e.engtype.as_deref()), (Some(10780), Some(11), Some("copy")));
        let e = parse_instance("pid_4_luid_0x00000000_0x0000D1B5_phys_0_eng_0_engtype_3D").unwrap();
        assert_eq!(e.luid, "0x00000000_0x0000d1b5");
    }

    #[test]
    fn rejects_malformed_names() {
        for n in ["", "_Total", "pid_x_luid_0x0_0x1_phys_0", "pid_1_luid_0x0_phys_0", "luid_0xZZ_0x1_phys_0",
            "pid_1_luid_0x0_0x1_phys_a", "pid_1_luid_0x0_0x1_phys_0_eng_x_engtype_3D", "pid_1_luid_0x0_0x1_phys_0_junk",
            "pid_1_luid_0x123456789_0x1_phys_0"] {
            assert_eq!(parse_instance(n), None, "{n}");
        }
    }

    #[test]
    fn luid_key_matches_counter_text() {
        assert_eq!(luid_key(0, 0x133e5), L);
        assert_eq!(parse_instance("luid_0x0_0x133E5_phys_0").unwrap().luid, L);
    }

    fn known() -> Vec<Adapter> {
        vec![Adapter { luid: L.into(), name: "RTX 3060".into(), vram_total: 12 << 30 }]
    }

    #[test]
    fn memory_is_summed_per_pid_and_other_adapters_ignored() {
        let pm = vec![
            (format!("pid_7_luid_{L}_phys_0"), 100),
            (format!("pid_7_luid_{L}_phys_1"), 50),
            ("pid_7_luid_0x00000000_0x00017d8a_phys_0".to_string(), 999), // another (software) adapter: not counted
            (format!("pid_8_luid_{L}_phys_0"), 0),
        ];
        let am = vec![(format!("luid_{L}_phys_0"), 3_000), ("luid_0x00000000_0x00017dd5_phys_0".to_string(), 7)];
        let s = build(&known(), &am, &pm, &[]);
        assert_eq!(s.procs.get(&7).unwrap().vram, 150);
        assert!(!s.procs.contains_key(&8), "nothing on the GPU: left out");
        assert_eq!(s.adapters.len(), 1);
        assert_eq!(s.adapters[0].vram_used, 3_000);
        assert_eq!(s.adapters[0].vram_total, Some(12 << 30));
    }

    /// Task Manager's rule: per engine the sum over processes, GPU = busiest engine (not the total sum).
    #[test]
    fn utilisation_is_the_busiest_engine() {
        let e = |pid: u32, eng: u32, t: &str, v: f64| (format!("pid_{pid}_luid_{L}_phys_0_eng_{eng}_engtype_{t}"), v);
        let eng = vec![e(1, 0, "3D", 30.0), e(2, 0, "3D", 25.0), e(1, 5, "Copy", 40.0), e(3, 8, "VideoDecode", 10.0), e(3, 0, "3D", f64::NAN)];
        let s = build(&known(), &[], &[], &eng);
        assert_eq!(s.adapters[0].util, 55.0, "3D engine: 30 + 25");
        assert_eq!(s.procs[&1].util, 40.0, "its busiest engine");
        assert_eq!(s.procs[&2].util, 25.0);
        assert_eq!(s.procs[&3].util, 10.0, "NaN skipped");
        // Sums over 100 are capped.
        let s = build(&known(), &[], &[], &[e(1, 0, "3D", 80.0), e(2, 0, "3D", 70.0)]);
        assert_eq!(s.adapters[0].util, 100.0);
    }

    #[test]
    fn without_dxgi_adapters_with_memory_count_without_total() {
        let am = vec![(format!("luid_{L}_phys_0"), 3_000), ("luid_0x00000000_0x00017d8a_phys_0".to_string(), 0)];
        let pm = vec![(format!("pid_7_luid_{L}_phys_0"), 10), ("pid_7_luid_0x00000000_0x00017d8a_phys_0".to_string(), 5)];
        let s = build(&[], &am, &pm, &[]);
        assert_eq!(s.adapters.len(), 1);
        assert_eq!(s.adapters[0].vram_total, None);
        assert_eq!(s.procs[&7].vram, 10);
        assert_eq!(s.primary().unwrap().luid, L);
    }

    #[test]
    fn primary_is_the_biggest_adapter() {
        let k = vec![
            Adapter { luid: "0x00000000_0x00000001".into(), name: "iGPU".into(), vram_total: 128 << 20 },
            Adapter { luid: L.into(), name: "dGPU".into(), vram_total: 12 << 30 },
        ];
        let s = build(&k, &[], &[], &[]);
        assert_eq!(s.primary().unwrap().name, "dGPU");
        assert!(build(&[], &[], &[], &[]).primary().is_none());
    }
}
