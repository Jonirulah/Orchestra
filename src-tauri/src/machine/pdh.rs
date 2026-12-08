//! Windows performance counters (PDH) for the GPU and the commit charge, plus the adapter list from DXGI.
//! No admin rights needed. English counter names (`PdhAddEnglishCounterW`) so it works on any Windows language.
//! A single query stays open: «Utilization Percentage» is a rate and needs two collections; the first one after opening
//! (and any new instance) comes back invalid and is skipped.

use super::gpu::{self, Adapter, GpuSnap};

/// What one collection gives.
#[derive(Clone, Debug, Default)]
pub struct PdhSample {
    pub gpu: Option<GpuSnap>,
    pub commit_used: Option<u64>,
    pub commit_limit: Option<u64>,
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};
    use windows::Win32::System::Performance::*;

    const PDH_FMT_NOCAP100: u32 = 0x0000_8000;

    pub struct Pdh {
        query: PDH_HQUERY,
        proc_mem: Option<PDH_HCOUNTER>,
        adapter_mem: Option<PDH_HCOUNTER>,
        engines: Option<PDH_HCOUNTER>,
        commit: Option<PDH_HCOUNTER>,
        limit: Option<PDH_HCOUNTER>,
        adapters: Vec<Adapter>,
    }

    // The handles are only used behind the sampler's Mutex, one thread at a time.
    unsafe impl Send for Pdh {}

    impl Drop for Pdh {
        fn drop(&mut self) {
            unsafe {
                let _ = PdhCloseQuery(self.query);
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn add(q: PDH_HQUERY, path: &str) -> Option<PDH_HCOUNTER> {
        let w = wide(path);
        let mut c = PDH_HCOUNTER::default();
        let st = unsafe { PdhAddEnglishCounterW(q, PCWSTR(w.as_ptr()), 0, &mut c) };
        (st == 0).then_some(c)
    }

    /// Physical adapters (software ones and those without dedicated memory left out).
    pub fn dxgi_adapters() -> Vec<Adapter> {
        let mut out = Vec::new();
        let Ok(f) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else { return out };
        for i in 0..16u32 {
            let Ok(a) = (unsafe { f.EnumAdapters1(i) }) else { break };
            let Ok(d) = (unsafe { a.GetDesc1() }) else { continue };
            if d.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 || d.DedicatedVideoMemory == 0 {
                continue;
            }
            let end = d.Description.iter().position(|c| *c == 0).unwrap_or(d.Description.len());
            let name = String::from_utf16_lossy(&d.Description[..end]).trim().to_string();
            let luid = gpu::luid_key(d.AdapterLuid.HighPart, d.AdapterLuid.LowPart);
            if !out.iter().any(|x: &Adapter| x.luid == luid) {
                out.push(Adapter { luid, name, vram_total: d.DedicatedVideoMemory as u64 });
            }
        }
        out
    }

    /// Every valid item of a wildcard counter (two-call pattern: size first, then the data).
    fn array<T>(c: PDH_HCOUNTER, fmt: u32, read: impl Fn(&PDH_FMT_COUNTERVALUE) -> T) -> Vec<(String, T)> {
        let mut size = 0u32;
        let mut count = 0u32;
        let st = unsafe { PdhGetFormattedCounterArrayW(c, PDH_FMT(fmt), &mut size, &mut count, None) };
        if st != PDH_MORE_DATA || size == 0 {
            return vec![];
        }
        // Buffer of u64 for alignment; the names live inside it too.
        let mut buf: Vec<u64> = vec![0; (size as usize).div_ceil(8) + 1];
        let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        let st = unsafe { PdhGetFormattedCounterArrayW(c, PDH_FMT(fmt), &mut size, &mut count, Some(items)) };
        if st != 0 {
            return vec![];
        }
        let mut out = Vec::with_capacity(count as usize);
        for i in 0..count as usize {
            let it = unsafe { &*items.add(i) };
            if it.FmtValue.CStatus != PDH_CSTATUS_VALID_DATA && it.FmtValue.CStatus != PDH_CSTATUS_NEW_DATA {
                continue;
            }
            let name = unsafe { it.szName.to_string() }.unwrap_or_default();
            out.push((name, read(&it.FmtValue)));
        }
        out
    }

    fn single(c: PDH_HCOUNTER) -> Option<u64> {
        let mut v = PDH_FMT_COUNTERVALUE::default();
        let st = unsafe { PdhGetFormattedCounterValue(c, PDH_FMT_LARGE, None, &mut v) };
        if st != 0 || (v.CStatus != PDH_CSTATUS_VALID_DATA && v.CStatus != PDH_CSTATUS_NEW_DATA) {
            return None;
        }
        let n = unsafe { v.Anonymous.largeValue };
        (n >= 0).then_some(n as u64)
    }

    impl Pdh {
        pub fn open() -> Option<Pdh> {
            let mut q = PDH_HQUERY::default();
            if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut q) } != 0 {
                return None;
            }
            Some(Pdh {
                proc_mem: add(q, "\\GPU Process Memory(*)\\Dedicated Usage"),
                adapter_mem: add(q, "\\GPU Adapter Memory(*)\\Dedicated Usage"),
                engines: add(q, "\\GPU Engine(*)\\Utilization Percentage"),
                commit: add(q, "\\Memory\\Committed Bytes"),
                limit: add(q, "\\Memory\\Commit Limit"),
                query: q,
                adapters: dxgi_adapters(),
            })
        }

        pub fn sample(&mut self) -> PdhSample {
            if unsafe { PdhCollectQueryData(self.query) } != 0 {
                return PdhSample::default();
            }
            let large = |v: &PDH_FMT_COUNTERVALUE| unsafe { v.Anonymous.largeValue }.max(0) as u64;
            let dbl = |v: &PDH_FMT_COUNTERVALUE| unsafe { v.Anonymous.doubleValue };
            let am = self.adapter_mem.map(|c| array(c, PDH_FMT_LARGE.0, large)).unwrap_or_default();
            let pm = self.proc_mem.map(|c| array(c, PDH_FMT_LARGE.0, large)).unwrap_or_default();
            let en = self.engines.map(|c| array(c, PDH_FMT_DOUBLE.0 | PDH_FMT_NOCAP100, dbl)).unwrap_or_default();
            let gpu = if self.adapter_mem.is_none() && self.proc_mem.is_none() {
                None // no GPU counters on this system (old Windows, server without a GPU)
            } else {
                let s = gpu::build(&self.adapters, &am, &pm, &en);
                (!s.adapters.is_empty()).then_some(s)
            };
            PdhSample {
                gpu,
                commit_used: self.commit.and_then(single),
                commit_limit: self.limit.and_then(single),
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub struct Pdh;
    impl Pdh {
        pub fn open() -> Option<Pdh> {
            None
        }
        pub fn sample(&mut self) -> PdhSample {
            PdhSample::default()
        }
    }
    #[allow(dead_code)]
    pub fn dxgi_adapters() -> Vec<Adapter> {
        vec![]
    }
}

pub use imp::Pdh;

#[cfg(test)]
mod tests {
    use super::*;

    /// Real reading on this PC: `cargo test --bin orchestra pdh_real -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn pdh_real() {
        let t = std::time::Instant::now();
        let mut p = Pdh::open().expect("PDH");
        let _ = p.sample();
        std::thread::sleep(std::time::Duration::from_millis(500));
        let t1 = std::time::Instant::now();
        let s = p.sample();
        println!("open+first {:?}, second collect {:?}", t1 - t, t1.elapsed());
        let g = s.gpu.expect("gpu");
        for a in &g.adapters {
            println!("{} util {:.1}% vram {} MB / {:?} MB", a.name, a.util, a.vram_used >> 20, a.vram_total.map(|v| v >> 20));
        }
        let mut v: Vec<_> = g.procs.iter().collect();
        v.sort_by_key(|(_, p)| std::cmp::Reverse(p.vram));
        for (pid, p) in v.iter().take(8) {
            println!("pid {pid}: {} MB, {:.1}%", p.vram >> 20, p.util);
        }
        println!("commit {:?} / {:?}", s.commit_used.map(|v| v >> 20), s.commit_limit.map(|v| v >> 20));
    }
}
