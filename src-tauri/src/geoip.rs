//! `geo_lookup`: country and network (ASN) of the SSH hosts in the sidebar, for the flag next to each one.
//!
//! Each target (`host` or `user@host`, as Orchestra passes it to ssh) is first given to ssh itself: `ssh -G <target>`
//! (sshroute.rs) prints the configuration ssh would use and exits without connecting. A target that ssh reaches through
//! `ProxyJump` / `ProxyCommand`, whose `ssh -G` fails or times out, or any target at all while the config has `Match exec`,
//! `CanonicalizeHostname` or an Include that can't be followed safely, is not resolved. Otherwise the `hostname` ssh
//! printed is resolved with the system resolver, as ssh does when it connects (so the name does go to the DNS server, like
//! every ssh connection), except single-label and local-only names (.local, .lan, .home.arpa, .internal, .localdomain),
//! which would be broadcast on the LAN (LLMNR / mDNS). The address is looked up in the DB-IP Lite databases embedded in
//! the executable at build time (build.rs, scripts/geoip-update.mjs; CC BY 4.0): no address is sent to a geolocation
//! service. Nothing is connected to, and no host is logged.
//!
//! Errors are generic ('invalid' | 'jump' | 'skipped' | 'unresolved' | 'timeout'), never the OS text. Whether an address
//! is private, loopback, Tailscale… is decided by the UI (src/lib/geoflag.ts): this reports the address and what the
//! databases say about it.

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
    /// Address used (the first the resolver returns, of the AddressFamily if set), in canonical text form.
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

/// `AddressFamily` of the ssh config: which addresses ssh would try.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Family {
    Any,
    V4,
    V6,
}

/// Several A/AAAA records: the first one in the resolver's order (the one ssh tries first), of the family ssh is limited
/// to if the config says so.
pub fn pick(addrs: impl IntoIterator<Item = IpAddr>, family: Family) -> Option<IpAddr> {
    addrs.into_iter().map(|a| a.to_canonical()).find(|a| match family {
        Family::Any => true,
        Family::V4 => a.is_ipv4(),
        Family::V6 => a.is_ipv6(),
    })
}

/// Names that only exist on the local network: resolving them broadcasts the name (LLMNR / mDNS), so they are skipped.
pub fn local_only(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    !h.contains('.')
        || ["local", "lan", "home.arpa", "internal", "localdomain"]
            .iter()
            .any(|s| h == *s || h.ends_with(&format!(".{s}")))
}

/// What to resolve for a target, from what `ssh -G` said about it: the host name and the address family, or why not
/// ('invalid' | 'jump' | 'skipped'). `typed_host` is the host part of the target, used if ssh printed no HostName.
pub fn plan(g: &crate::sshroute::SshG, typed_host: &str) -> Result<(String, Family), &'static str> {
    if g.via_proxy() {
        return Err("jump");
    }
    let host = g.hostname.as_deref().unwrap_or(typed_host).trim().to_ascii_lowercase();
    if parse_ip_literal(&host).is_none() {
        if host.is_empty() || !crate::net::valid_host(&host) || host.contains([':', '[', ']', '%']) {
            return Err("invalid");
        }
        if local_only(&host) {
            return Err("skipped");
        }
    }
    let family = match g.address_family.as_deref().map(str::to_ascii_lowercase).as_deref() {
        Some("inet") => Family::V4,
        Some("inet6") => Family::V6,
        _ => Family::Any,
    };
    Ok((host, family))
}

/// Host part of a target as Orchestra passes it to ssh (`user@host` splits at the last '@', as ssh does).
pub fn target_host(target: &str) -> &str {
    target.rsplit_once('@').map_or(target, |(_, h)| h)
}

/// The system resolver (getaddrinfo, the one ssh uses). `host` comes from `plan`.
fn resolve(host: &str, family: Family) -> Result<IpAddr, &'static str> {
    if let Some(ip) = parse_ip_literal(host) {
        return pick([ip], family).ok_or("unresolved");
    }
    let addrs = (host, 0u16).to_socket_addrs().map_err(|_| "unresolved")?;
    pick(addrs.map(|a| a.ip()), family).ok_or("unresolved")
}

/// NAT64 (64:ff9b::/96): the address is an IPv4 one behind a translator; the databases know the IPv4.
fn geo_address(ip: IpAddr) -> IpAddr {
    if let IpAddr::V6(v6) = ip {
        let o = v6.octets();
        if o[..12] == [0x00, 0x64, 0xff, 0x9b, 0, 0, 0, 0, 0, 0, 0, 0] {
            return IpAddr::V4(std::net::Ipv4Addr::new(o[12], o[13], o[14], o[15]));
        }
    }
    ip
}

fn valid_iso(c: &str) -> bool {
    c.len() == 2 && c.bytes().all(|b| b.is_ascii_uppercase()) && c != "ZZ"
}

/// Country code, ASN and organisation of an address, from whichever databases are present.
pub fn lookup_ip<S: AsRef<[u8]>>(dbs: &Dbs<S>, ip: IpAddr) -> (Option<String>, Option<u32>, Option<String>) {
    let ip = geo_address(ip);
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

/// Resolver used by `lookup_all`: the system one, or a fake in tests.
pub type Resolver = Arc<dyn Fn(&str, Family) -> Result<IpAddr, &'static str> + Send + Sync>;
/// What ssh would do with a target (`ssh -G`), or a fake in tests. Err = ssh could not tell (missing, failed, too slow).
pub type Router = Arc<dyn Fn(&str) -> Result<crate::sshroute::SshG, ()> + Send + Sync>;

/// All targets, each routed through `ssh -G` and resolved, in parallel (≤ 8 threads) within `deadline`; same order as
/// the input. `unsure`: the ssh config can't be handed to `ssh -G` safely (sshroute::scan), so nothing is looked up.
pub fn lookup_all<S: AsRef<[u8]> + Sync>(
    dbs: &Dbs<S>,
    unsure: bool,
    router: Router,
    names: Vec<String>,
    deadline: Duration,
    resolver: Resolver,
) -> Result<Vec<GeoResult>, String> {
    if names.len() > MAX_NAMES {
        return Err("too many names".into());
    }
    let n = names.len();
    if n == 0 {
        return Ok(vec![]);
    }
    let end = Instant::now() + deadline;
    let names: Vec<String> = names.into_iter().map(|s| s.chars().take(255).collect()).collect();
    let mut out: Vec<Option<Result<IpAddr, &'static str>>> = vec![None; n];
    let mut jobs = VecDeque::new();
    for (i, name) in names.iter().enumerate() {
        if !crate::sshroute::safe_target(name) || target_host(name).is_empty() {
            out[i] = Some(Err("invalid"));
        } else if unsure {
            out[i] = Some(Err("skipped"));
        } else {
            jobs.push_back((i, name.clone()));
        }
    }
    let workers = jobs.len().min(MAX_THREADS);
    let queue: Arc<Mutex<VecDeque<(usize, String)>>> = Arc::new(Mutex::new(jobs));
    let (tx, rx) = mpsc::channel::<(usize, Result<IpAddr, &'static str>)>();
    for _ in 0..workers {
        let (q, tx, router, resolver) = (queue.clone(), tx.clone(), router.clone(), resolver.clone());
        std::thread::spawn(move || loop {
            // Past the deadline the call has already answered 'timeout': no new ssh or DNS work.
            if Instant::now() >= end {
                break;
            }
            let job = q.lock().pop_front();
            let Some((i, target)) = job else { break };
            let r = match router(&target) {
                Err(()) => Err("skipped"),
                // ssh -G may have taken up to its own cap: no DNS query once the call has answered.
                Ok(_) if Instant::now() >= end => break,
                Ok(g) => plan(&g, target_host(&target)).and_then(|(host, family)| resolver(&host, family)),
            };
            if tx.send((i, r)).is_err() {
                break; // the call already gave up waiting
            }
        });
    }
    drop(tx);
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

/// The real router: `ssh -G` (the `ssh` on PATH, as for connecting) with the user's config, or the test file with `-F`.
fn ssh_router(config: Option<std::path::PathBuf>) -> Router {
    Arc::new(move |target: &str| crate::sshroute::ssh_g(std::path::Path::new("ssh"), config.as_deref(), target))
}

#[tauri::command]
pub async fn geo_lookup(names: Vec<String>) -> Result<Vec<GeoResult>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let paths = crate::sshroute::config_paths();
        let scan = paths.as_ref().map(crate::sshroute::scan_cached);
        let unsure = scan.as_ref().is_none_or(|s| s.unsure.is_some());
        let router = ssh_router(paths.as_ref().and_then(|p| p.ssh_f()).map(Into::into));
        lookup_all(embedded(), unsure, router, names, DEADLINE, Arc::new(resolve))
    })
    .await
    .map_err(|_| "lookup failed".to_string())?
}

/// Changes whenever one of the ssh config files does (sshroute::scan): the UI then looks every host up again.
#[tauri::command]
pub async fn geo_config_stamp() -> String {
    tauri::async_runtime::spawn_blocking(|| {
        crate::sshroute::config_paths().map(|p| crate::sshroute::scan_cached(&p).fingerprint.clone()).unwrap_or_default()
    })
    .await
    .unwrap_or_default()
}

#[tauri::command]
pub fn geo_status() -> GeoStatus {
    status(embedded())
}

#[cfg(test)]
#[path = "geoip_tests.rs"]
mod tests;
