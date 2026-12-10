//! `geo_lookup`: country and network (ASN) of the SSH hosts in the sidebar, for the flag next to each one.
//!
//! Fully local. The name is resolved with the system resolver (what `ssh` itself does when connecting) and the address is
//! looked up in the DB-IP Lite databases embedded in the executable at build time (build.rs, scripts/geoip-update.mjs;
//! CC BY 4.0). No address is ever sent to a geolocation service. Nothing is connected to, and no host is logged.
//!
//! Errors are generic ('invalid' | 'unresolved' | 'timeout'), never the OS text. Whether an address is private, loopback,
//! Tailscale… is decided by the UI (src/lib/geoflag.ts): this only reports what the address is and what the databases say.

use std::collections::VecDeque;
use std::net::{IpAddr, ToSocketAddrs};
use std::sync::{mpsc, Arc, OnceLock};
use std::time::{Duration, Instant};

use maxminddb::{path, Reader};
use parking_lot::Mutex;
use serde::Serialize;

/// Max names per call (more = the whole call is rejected; the UI sends batches).
pub const MAX_NAMES: usize = 64;
/// Parallel DNS resolutions.
const MAX_THREADS: usize = 8;
/// Time cap for a whole call: a hung DNS lookup comes out as 'timeout' and doesn't hold up the others.
pub const DEADLINE: Duration = Duration::from_secs(6);
/// Longest organisation name passed to the UI.
const MAX_ORG: usize = 120;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeoResult {
    /// The name as asked (first 255 chars), so the UI can match it.
    pub name: String,
    /// Address used (first IPv4, else first IPv6), in canonical text form.
    pub ip: Option<String>,
    /// ISO 3166-1 alpha-2 code, uppercase. None for reserved space ("ZZ") or when the database has no entry.
    pub country: Option<String>,
    pub asn: Option<u32>,
    pub org: Option<String>,
    pub error: Option<&'static str>,
}

/// What the build carries, for the settings hint.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeoStatus {
    pub country: bool,
    pub asn: bool,
    /// Build date of the country database ("2026-12-01"), if present.
    pub built: Option<String>,
}

pub struct Dbs<S: AsRef<[u8]>> {
    pub country: Option<Reader<S>>,
    pub asn: Option<Reader<S>>,
}

#[cfg(geoip_country)]
static COUNTRY_DB: Option<&[u8]> = Some(include_bytes!(env!("ORCHESTRA_GEOIP_COUNTRY")));
#[cfg(not(geoip_country))]
static COUNTRY_DB: Option<&[u8]> = None;
#[cfg(geoip_asn)]
static ASN_DB: Option<&[u8]> = Some(include_bytes!(env!("ORCHESTRA_GEOIP_ASN")));
#[cfg(not(geoip_asn))]
static ASN_DB: Option<&[u8]> = None;

/// The embedded databases, opened once on first use (the bytes are part of the executable image: nothing is copied).
pub fn embedded() -> &'static Dbs<&'static [u8]> {
    static DBS: OnceLock<Dbs<&'static [u8]>> = OnceLock::new();
    DBS.get_or_init(|| Dbs {
        country: COUNTRY_DB.and_then(|b| Reader::from_source(b).ok()),
        asn: ASN_DB.and_then(|b| Reader::from_source(b).ok()),
    })
}

/// An IP literal as typed in a host field: `1.2.3.4`, `2001:db8::1`, `[2001:db8::1]`, `fe80::1%eth0` (zone dropped).
pub fn parse_ip_literal(s: &str) -> Option<IpAddr> {
    let s = s.trim();
    let s = s.strip_prefix('[').and_then(|x| x.strip_suffix(']')).unwrap_or(s);
    let s = if s.contains(':') { s.split('%').next().unwrap_or(s) } else { s };
    s.parse::<IpAddr>().ok().map(|ip| ip.to_canonical())
}

/// Several A/AAAA records: the first IPv4, else the first IPv6 (deterministic: the resolver's order).
pub fn pick(addrs: impl IntoIterator<Item = IpAddr>) -> Option<IpAddr> {
    let all: Vec<IpAddr> = addrs.into_iter().map(|a| a.to_canonical()).collect();
    all.iter().find(|a| a.is_ipv4()).or_else(|| all.first()).copied()
}

fn resolve(name: &str) -> Result<IpAddr, &'static str> {
    if !crate::net::valid_host(name) {
        return Err("invalid");
    }
    if let Some(ip) = parse_ip_literal(name) {
        return Ok(ip);
    }
    // A name with ':' that isn't an IP (or a bracketed thing) can't be a DNS name.
    if name.contains([':', '[', ']', '%']) {
        return Err("invalid");
    }
    let addrs = (name, 0u16).to_socket_addrs().map_err(|_| "unresolved")?;
    pick(addrs.map(|a| a.ip())).ok_or("unresolved")
}

fn valid_iso(c: &str) -> bool {
    c.len() == 2 && c.bytes().all(|b| b.is_ascii_uppercase()) && c != "ZZ"
}

/// Country code, ASN and organisation of an address, from whichever databases are present.
pub fn lookup_ip<S: AsRef<[u8]>>(dbs: &Dbs<S>, ip: IpAddr) -> (Option<String>, Option<u32>, Option<String>) {
    let country = dbs
        .country
        .as_ref()
        .and_then(|r| r.lookup(ip).ok())
        .and_then(|res| res.decode_path::<String>(&path!["country", "iso_code"]).ok().flatten())
        .filter(|c| valid_iso(c));
    let (asn, org) = match dbs.asn.as_ref().and_then(|r| r.lookup(ip).ok()) {
        Some(res) => (
            res.decode_path::<u32>(&path!["autonomous_system_number"]).ok().flatten().filter(|n| *n > 0),
            res.decode_path::<String>(&path!["autonomous_system_organization"])
                .ok()
                .flatten()
                .map(|o| o.chars().filter(|c| !c.is_control()).take(MAX_ORG).collect::<String>().trim().to_string())
                .filter(|o| !o.is_empty()),
        ),
        None => (None, None),
    };
    (country, asn, org)
}

fn one<S: AsRef<[u8]>>(dbs: &Dbs<S>, name: String, resolved: Result<IpAddr, &'static str>) -> GeoResult {
    match resolved {
        Ok(ip) => {
            let (country, asn, org) = lookup_ip(dbs, ip);
            GeoResult { name, ip: Some(ip.to_string()), country, asn, org, error: None }
        }
        Err(e) => GeoResult { name, ip: None, country: None, asn: None, org: None, error: Some(e) },
    }
}

/// All names, resolved in parallel (≤ 8 threads) within `deadline`; same order as the input.
pub fn lookup_all<S: AsRef<[u8]> + Sync>(
    dbs: &Dbs<S>,
    names: Vec<String>,
    deadline: Duration,
    resolver: fn(&str) -> Result<IpAddr, &'static str>,
) -> Result<Vec<GeoResult>, String> {
    if names.len() > MAX_NAMES {
        return Err("too many names".into());
    }
    let n = names.len();
    if n == 0 {
        return Ok(vec![]);
    }
    let names: Vec<String> = names.into_iter().map(|s| s.chars().take(255).collect()).collect();
    let queue: Arc<Mutex<VecDeque<(usize, String)>>> = Arc::new(Mutex::new(names.iter().cloned().enumerate().collect()));
    let (tx, rx) = mpsc::channel::<(usize, Result<IpAddr, &'static str>)>();
    for _ in 0..n.min(MAX_THREADS) {
        let (q, tx) = (queue.clone(), tx.clone());
        std::thread::spawn(move || loop {
            let job = q.lock().pop_front();
            let Some((i, name)) = job else { break };
            if tx.send((i, resolver(&name))).is_err() {
                break; // the call already gave up waiting
            }
        });
    }
    drop(tx);
    let end = Instant::now() + deadline;
    let mut out: Vec<Option<Result<IpAddr, &'static str>>> = vec![None; n];
    while out.iter().any(|r| r.is_none()) {
        match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok((i, r)) => out[i] = Some(r),
            Err(_) => break,
        }
    }
    Ok(out.into_iter().zip(names).map(|(r, name)| one(dbs, name, r.unwrap_or(Err("timeout")))).collect())
}

pub fn status<S: AsRef<[u8]>>(dbs: &Dbs<S>) -> GeoStatus {
    let built = dbs.country.as_ref().map(|r| r.metadata().build_epoch).and_then(epoch_date);
    GeoStatus { country: dbs.country.is_some(), asn: dbs.asn.is_some(), built }
}

/// "YYYY-MM-DD" (UTC) of a Unix time; civil-from-days (H. Hinnant).
fn epoch_date(secs: u64) -> Option<String> {
    let days = i64::try_from(secs / 86_400).ok()?;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

#[tauri::command]
pub async fn geo_lookup(names: Vec<String>) -> Result<Vec<GeoResult>, String> {
    tauri::async_runtime::spawn_blocking(move || lookup_all(embedded(), names, DEADLINE, resolve))
        .await
        .map_err(|_| "lookup failed".to_string())?
}

#[tauri::command]
pub fn geo_status() -> GeoStatus {
    status(embedded())
}

#[cfg(test)]
#[path = "geoip_tests.rs"]
mod tests;
