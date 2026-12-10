// geoip.rs tests. The lookups run against two tiny made-up databases (src/fixtures/geoip-*-test.mmdb, written by
// scripts/geoip-fixture.mjs). `real_databases_*` check the embedded DB-IP Lite files when the build carries them, and
// `real_ssh_*` run the real OpenSSH `ssh -G` on small temp configs.
use super::*;
use crate::sshroute::{parse_ssh_g, SshG};
use std::net::{Ipv4Addr, Ipv6Addr};

static COUNTRY_FIX: &[u8] = include_bytes!("fixtures/geoip-country-test.mmdb");
static ASN_FIX: &[u8] = include_bytes!("fixtures/geoip-asn-test.mmdb");

fn fixture() -> Dbs<&'static [u8]> {
    Dbs { country: Some(Reader::from_source(COUNTRY_FIX).unwrap()), asn: Some(Reader::from_source(ASN_FIX).unwrap()) }
}
fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}
fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}
/// Resolver that never touches the network: literals as usual, a few fixed names, the rest unresolved.
fn fake_resolve(name: &str, family: Family) -> Result<IpAddr, &'static str> {
    if let Some(a) = parse_ip_literal(name) {
        return pick([a], family).ok_or("unresolved");
    }
    match name {
        "dual.test" => pick([ip("2a00:1450::5"), ip("8.8.8.8"), ip("1.1.1.1")], family).ok_or("unresolved"),
        "corp.example" => Ok(ip("8.8.8.8")),
        "slow.test" => {
            std::thread::sleep(Duration::from_secs(3));
            Ok(ip("1.1.1.1"))
        }
        _ => Err("unresolved"),
    }
}
fn fake_resolver() -> Resolver {
    Arc::new(fake_resolve)
}
/// A resolver that records every name it is asked for (and answers like `fake_resolve`).
fn recording_resolver() -> (Resolver, Arc<Mutex<Vec<String>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    let r: Resolver = Arc::new(move |h: &str, f: Family| {
        s.lock().push(h.to_string());
        fake_resolve(h, f)
    });
    (r, seen)
}
/// What a config-less `ssh -G` prints for a target: its host part, lowercased.
fn plain_ssh_g(target: &str) -> SshG {
    parse_ssh_g(&format!("user x\nhostname {}\nport 22\naddressfamily any\n", target_host(target).to_ascii_lowercase()))
}
/// `ssh -G` with no config at all.
fn no_cfg() -> Router {
    Arc::new(|t: &str| Ok(plain_ssh_g(t)))
}
/// `ssh -G` answering from a table of (target, output); other targets as with no config; "broken" fails.
fn fake_ssh(table: &'static [(&'static str, &'static str)]) -> Router {
    Arc::new(move |t: &str| {
        if t == "broken" {
            return Err(());
        }
        Ok(table.iter().find(|(k, _)| *k == t).map(|(_, out)| parse_ssh_g(out)).unwrap_or_else(|| plain_ssh_g(t)))
    })
}

#[test]
fn fixture_lookups_give_country_asn_and_org() {
    let d = fixture();
    assert_eq!(lookup_ip(&d, ip("1.1.1.1")), (Some("AU".into()), Some(13335), Some("Cloudflare, Inc.".into())));
    assert_eq!(lookup_ip(&d, ip("8.8.8.8")), (Some("US".into()), Some(15169), Some("Google LLC".into())));
    assert_eq!(lookup_ip(&d, ip("2a00:1450::200e")), (Some("IE".into()), Some(15169), Some("Google LLC".into())));
    // Country without ASN entry, and nothing at all.
    assert_eq!(lookup_ip(&d, ip("81.2.3.4")), (Some("ES".into()), None, None));
    assert_eq!(lookup_ip(&d, ip("9.9.9.9")), (None, None, None));
    assert_eq!(lookup_ip(&d, ip("2001:db8::1")), (None, None, None));
}

#[test]
fn reserved_and_malformed_country_codes_are_dropped() {
    let d = fixture();
    assert_eq!(lookup_ip(&d, ip("10.1.2.3")).0, None, "ZZ = reserved space, never a flag");
    assert_eq!(lookup_ip(&d, ip("5.5.5.5")).0, None, "a malformed code is ignored");
}

#[test]
fn ipv4_mapped_ipv6_is_looked_up_as_ipv4() {
    let d = fixture();
    let mapped = parse_ip_literal("::ffff:1.1.1.1").unwrap();
    assert_eq!(mapped, IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)));
    assert_eq!(lookup_ip(&d, mapped).0.as_deref(), Some("AU"));
}

#[test]
fn missing_databases_give_nothing_but_do_not_fail() {
    let none: Dbs<&[u8]> = Dbs { country: None, asn: None };
    assert_eq!(lookup_ip(&none, ip("1.1.1.1")), (None, None, None));
    let r = lookup_all(&none, false, no_cfg(), strings(&["1.1.1.1"]), DEADLINE, fake_resolver()).unwrap();
    assert_eq!(r[0].ip.as_deref(), Some("1.1.1.1"));
    assert_eq!(r[0].country, None);
    assert_eq!(r[0].error, None);
    assert_eq!(status(&none), GeoStatus { country: false, asn: false, built: None });
}

#[test]
fn ip_literals_in_every_form() {
    assert_eq!(parse_ip_literal("1.2.3.4"), Some(ip("1.2.3.4")));
    assert_eq!(parse_ip_literal(" 2001:db8::1 "), Some(ip("2001:db8::1")));
    assert_eq!(parse_ip_literal("[2001:db8::1]"), Some(ip("2001:db8::1")));
    assert_eq!(parse_ip_literal("fe80::1%eth0"), Some(ip("fe80::1")));
    assert_eq!(parse_ip_literal("[fe80::1%12]"), Some(ip("fe80::1")));
    assert_eq!(parse_ip_literal("example.com"), None);
    assert_eq!(parse_ip_literal("1.2.3"), None);
    assert_eq!(parse_ip_literal("1.2.3.4%x"), None);
}

#[test]
fn pick_follows_the_resolver_order_unless_address_family_says_otherwise() {
    let both = [ip("2001:db8::1"), ip("1.1.1.1"), ip("8.8.8.8")];
    assert_eq!(pick(both, Family::Any), Some(ip("2001:db8::1")), "ssh tries the first address getaddrinfo gives");
    assert_eq!(pick(both, Family::V4), Some(ip("1.1.1.1")), "AddressFamily inet");
    assert_eq!(pick([ip("1.1.1.1"), ip("2001:db8::2")], Family::V6), Some(ip("2001:db8::2")), "AddressFamily inet6");
    assert_eq!(pick([ip("1.1.1.1")], Family::V6), None);
    assert_eq!(pick([ip("::ffff:9.9.9.9"), ip("1.1.1.1")], Family::V4), Some(ip("9.9.9.9")), "mapped counts as IPv4");
    assert_eq!(pick(Vec::<IpAddr>::new(), Family::Any), None);
}

#[test]
fn nat64_addresses_are_looked_up_as_their_ipv4() {
    let d = fixture();
    let (c, asn, _) = lookup_ip(&d, ip("64:ff9b::808:808"));
    assert_eq!((c.as_deref(), asn), (Some("US"), Some(15169)), "64:ff9b::8.8.8.8");
    let r = lookup_all(&d, false, no_cfg(), strings(&["64:ff9b::101:101"]), DEADLINE, fake_resolver()).unwrap();
    assert_eq!(r[0].ip.as_deref(), Some("64:ff9b::101:101"), "the address shown is the one ssh would use");
    assert_eq!(r[0].country.as_deref(), Some("AU"));
}

#[test]
fn what_ssh_g_says_decides_what_is_resolved() {
    let d = fixture();
    static SSH: &[(&str, &str)] = &[
        ("db1.corp", "hostname db1.corp\nproxyjump bastion\n"),
        ("old", "hostname old.example\nproxycommand nc -X connect %h %p\n"),
        ("direct", "hostname direct.example\nproxyjump none\nproxycommand none\n"),
        ("web", "hostname corp.example\naddressfamily inet\n"),
        ("admin@web", "hostname corp.example\naddressfamily inet\n"),
        ("nas", "hostname nas\n"),
        ("odd", "hostname a:b\n"),
    ];
    let (res, seen) = recording_resolver();
    let names = strings(&["db1.corp", "old", "direct", "web", "admin@web", "nas", "odd", "broken", "1.1.1.1"]);
    let r = lookup_all(&d, false, fake_ssh(SSH), names, DEADLINE, res).unwrap();
    let errs: Vec<_> = r.iter().map(|x| x.error).collect();
    assert_eq!(errs, [Some("jump"), Some("jump"), Some("unresolved"), None, None, Some("skipped"), Some("invalid"), Some("skipped"), None]);
    assert_eq!(r[3].ip.as_deref(), Some("8.8.8.8"), "alias -> the HostName ssh -G printed");
    assert_eq!(r[4].name, "admin@web", "the target is echoed as asked");
    assert_eq!(r[8].country.as_deref(), Some("AU"));
    let mut seen = seen.lock().clone();
    seen.sort();
    assert_eq!(seen, ["1.1.1.1", "corp.example", "corp.example", "direct.example"], "nothing else reaches the resolver");
}

#[test]
fn an_unsure_config_means_no_lookup_at_all() {
    let (res, seen) = recording_resolver();
    let ran = Arc::new(Mutex::new(0usize));
    let r2 = ran.clone();
    let router: Router = Arc::new(move |t: &str| {
        *r2.lock() += 1;
        Ok(plain_ssh_g(t))
    });
    let r = lookup_all(&fixture(), true, router, strings(&["1.1.1.1", "example.com", "a b"]), DEADLINE, res).unwrap();
    assert_eq!(r.iter().map(|x| x.error).collect::<Vec<_>>(), [Some("skipped"), Some("skipped"), Some("invalid")]);
    assert!(seen.lock().is_empty(), "no DNS");
    assert_eq!(*ran.lock(), 0, "and no ssh -G");
}

#[test]
fn local_only_names_are_not_resolved() {
    let g = |h: &str| parse_ssh_g(&format!("hostname {h}\n"));
    for n in ["nas", "NAS.", "printer.local", "box.lan", "x.home.arpa", "svc.internal", "pc.localdomain", "localhost"] {
        assert_eq!(plan(&g(n), n), Err("skipped"), "{n}");
    }
    assert_eq!(plan(&g("example.com"), "example.com"), Ok(("example.com".into(), Family::Any)));
    assert_eq!(plan(&g("localhost.example.com"), "x").map(|x| x.0), Ok("localhost.example.com".into()));
    assert_eq!(plan(&g("192.168.1.10"), "x").map(|x| x.0), Ok("192.168.1.10".into()), "addresses need no DNS");
    assert_eq!(plan(&SshG::default(), "Typed.Example").map(|x| x.0), Ok("typed.example".into()), "no hostname line");
    let v6 = parse_ssh_g("hostname example.com\naddressfamily inet6\n");
    assert_eq!(plan(&v6, "x"), Ok(("example.com".into(), Family::V6)));
}

#[test]
fn batch_keeps_order_and_reports_generic_errors() {
    let d = fixture();
    let names = strings(&["1.1.1.1", "nope.invalid", "a b", "2a00:1450::1", "dual.test", "-oProxyCommand=x", "x:y", "user@"]);
    let r = lookup_all(&d, false, no_cfg(), names.clone(), DEADLINE, fake_resolver()).unwrap();
    assert_eq!(r.iter().map(|x| x.name.clone()).collect::<Vec<_>>(), names);
    assert_eq!(r[0].country.as_deref(), Some("AU"));
    assert_eq!(r[1].error, Some("unresolved"));
    assert_eq!(r[1].ip, None);
    assert_eq!(r[2].error, Some("invalid"));
    assert_eq!(r[3].ip.as_deref(), Some("2a00:1450::1"));
    assert_eq!(r[3].country.as_deref(), Some("IE"));
    assert_eq!(r[4].ip.as_deref(), Some("2a00:1450::5"), "the first record, as ssh would try it");
    assert_eq!(r[5].error, Some("invalid"), "never handed to ssh as an option");
    assert_eq!(r[6].error, Some("invalid"), "':' in something that is not an address");
    assert_eq!(r[7].error, Some("invalid"));
}

#[test]
fn non_names_are_rejected_without_dns() {
    let g = |h: &str| parse_ssh_g(&format!("hostname {h}\n"));
    assert_eq!(plan(&g("a:b"), "x"), Err("invalid"));
    assert_eq!(plan(&g("[x]"), "x"), Err("invalid"));
    assert_eq!(plan(&SshG::default(), ""), Err("invalid"));
    assert_eq!(resolve("1.1.1.1", Family::Any), Ok(ip("1.1.1.1")));
    assert_eq!(resolve("::1", Family::Any), Ok(IpAddr::V6(Ipv6Addr::LOCALHOST)));
    assert_eq!(resolve("::1", Family::V4), Err("unresolved"));
    // The hosts file, not the network (the real resolver, but no query leaves the PC).
    assert!(resolve("localhost", Family::V4).is_ok_and(|a| a == IpAddr::V4(Ipv4Addr::LOCALHOST)));
}

#[test]
fn a_hung_resolution_times_out_without_holding_the_rest() {
    let d = fixture();
    let t0 = Instant::now();
    let r = lookup_all(&d, false, no_cfg(), strings(&["slow.test", "8.8.8.8"]), Duration::from_millis(500), fake_resolver()).unwrap();
    assert!(t0.elapsed() < Duration::from_millis(2500), "took {:?}", t0.elapsed());
    assert_eq!(r[0].error, Some("timeout"));
    assert_eq!(r[1].country.as_deref(), Some("US"));
}

#[test]
fn workers_take_no_new_job_after_the_deadline() {
    // A call that has already given up (zero deadline): the workers start nothing, not even one ssh -G.
    let calls = Arc::new(Mutex::new(0usize));
    let c = calls.clone();
    let counting: Router = Arc::new(move |t: &str| {
        *c.lock() += 1;
        Ok(plain_ssh_g(t))
    });
    let names: Vec<String> = (0..16).map(|i| format!("10.0.0.{i}")).collect();
    let r = lookup_all(&fixture(), false, counting, names, Duration::ZERO, fake_resolver()).unwrap();
    assert!(r.iter().all(|x| x.error == Some("timeout")));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(*calls.lock(), 0, "no ssh -G after the deadline");
}

#[test]
fn no_dns_query_once_the_call_has_answered() {
    // 16 targets whose ssh -G takes 400 ms, and a 200 ms deadline: the 8 workers each finish one ssh -G after the call
    // answered 'timeout'; none of them may then resolve the name or start another target.
    let calls = Arc::new(Mutex::new(0usize));
    let c = calls.clone();
    let slow: Router = Arc::new(move |t: &str| {
        *c.lock() += 1;
        std::thread::sleep(Duration::from_millis(400));
        Ok(plain_ssh_g(t))
    });
    let (res, seen) = recording_resolver();
    let names: Vec<String> = (0..16).map(|i| format!("10.0.0.{i}")).collect();
    let r = lookup_all(&fixture(), false, slow, names, Duration::from_millis(200), res).unwrap();
    assert!(r.iter().all(|x| x.error == Some("timeout")));
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(*calls.lock(), MAX_THREADS, "one ssh -G per worker, no more");
    assert!(seen.lock().is_empty(), "resolved after the deadline: {:?}", seen.lock());
}

#[test]
fn caps_and_empty() {
    let d = fixture();
    assert!(lookup_all(&d, false, no_cfg(), vec![], DEADLINE, fake_resolver()).unwrap().is_empty());
    let many: Vec<String> = (0..=MAX_NAMES).map(|i| format!("10.0.0.{}", i % 250)).collect();
    assert!(lookup_all(&d, false, no_cfg(), many, DEADLINE, fake_resolver()).is_err());
    let ok: Vec<String> = (0..MAX_NAMES).map(|i| format!("10.0.0.{i}")).collect();
    assert_eq!(lookup_all(&d, false, no_cfg(), ok, DEADLINE, fake_resolver()).unwrap().len(), MAX_NAMES);
    // Long names are cut (and rejected) instead of echoed whole.
    let r = lookup_all(&d, false, no_cfg(), vec!["x".repeat(400)], DEADLINE, fake_resolver()).unwrap();
    assert_eq!(r[0].name.len(), 255);
}

#[test]
fn epoch_dates() {
    assert_eq!(epoch_date(0).as_deref(), Some("1970-01-01"));
    assert_eq!(epoch_date(1_764_547_200).as_deref(), Some("2025-12-01"));
    assert_eq!(epoch_date(951_782_400).as_deref(), Some("2000-02-29"));
    assert_eq!(status(&fixture()).built.as_deref(), Some("2025-12-01"));
}

/// The databases the build embeds (scripts/geoip-update.mjs): known public addresses. Skipped (with a note) when the
/// build has none; release.mjs refuses to build without them.
#[test]
fn real_databases_know_well_known_addresses() {
    let d = embedded();
    if d.country.is_none() || d.asn.is_none() {
        eprintln!("real_databases_know_well_known_addresses: no embedded DB-IP databases in this build, skipped");
        return;
    }
    // Shape only: the data changes every month (exact values are checked on the committed fixtures above).
    for a in ["1.1.1.1", "8.8.8.8", "2606:4700:4700::1111"] {
        let (c, asn, org) = lookup_ip(d, ip(a));
        assert!(c.as_deref().is_some_and(valid_iso), "{a}: country {c:?}");
        assert!(asn.is_some_and(|n| n > 0), "{a}: asn {asn:?}");
        assert!(org.is_some_and(|o| !o.trim().is_empty()), "{a}: org");
    }
    // Private space has no country.
    assert_eq!(lookup_ip(d, ip("192.168.1.10")).0, None);
    assert!(status(d).built.is_some());
}

// ---------- the real ssh ----------

/// The OpenSSH client these tests run; None (and a note) when the machine has none.
fn real_ssh(test: &str) -> Option<std::path::PathBuf> {
    let p = if cfg!(windows) {
        std::path::PathBuf::from(r"C:\Windows\System32\OpenSSH\ssh.exe")
    } else {
        std::path::PathBuf::from("/usr/bin/ssh")
    };
    if p.is_file() {
        Some(p)
    } else {
        eprintln!("{test}: no OpenSSH client at {}, skipped", p.display());
        None
    }
}

/// A temp folder with `files` (name, bytes). On Windows only the current user may touch them: ssh refuses a config file
/// that others could write to.
fn temp_config(tag: &str, files: &[(&str, &[u8])]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("orchestra-sshg-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, body) in files {
        let f = dir.join(name);
        std::fs::write(&f, body).unwrap();
        #[cfg(windows)]
        {
            let user = std::env::var("USERNAME").unwrap();
            let ok = std::process::Command::new("icacls")
                .arg(&f)
                .args(["/inheritance:r", "/grant:r", &format!("{user}:F")])
                .output()
                .is_ok_and(|o| o.status.success());
            assert!(ok, "icacls on {}", f.display());
        }
    }
    dir
}

enum Want {
    /// ssh would jump: no lookup at all.
    Jump,
    /// ssh would connect straight to this host: it, and only it, is resolved.
    Resolve(&'static str),
}

/// The whole path of the `geo_lookup` command on one temp config: scan, the real `ssh -G -F`, plan, resolver.
fn through_real_ssh(ssh: &std::path::Path, tag: &str, config: &[u8], target: &str, want: Want) {
    let dir = temp_config(tag, &[("config", config)]);
    let paths = crate::sshroute::paths_for(dir.clone(), Some(dir.join("config")), dir.join("no-system-config"));
    let scan = crate::sshroute::scan(&paths);
    assert_eq!(scan.unsure, None, "{tag}: the scan finds nothing to fear");
    let (ssh, file) = (ssh.to_path_buf(), dir.join("config"));
    let router: Router = Arc::new(move |t: &str| crate::sshroute::ssh_g(&ssh, Some(&file), t));
    let (res, seen) = recording_resolver();
    let r = lookup_all(&fixture(), false, router, strings(&[target]), DEADLINE, res).unwrap();
    let seen = seen.lock().clone();
    match want {
        Want::Jump => {
            assert_eq!(r[0].error, Some("jump"), "{tag} {target}: {:?}", r[0]);
            assert!(seen.is_empty(), "{tag} {target}: resolved {seen:?}");
        }
        Want::Resolve(h) => assert_eq!(seen, [h], "{tag} {target}: {:?}", r[0]),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn real_ssh_g_decides_jump_or_lookup() {
    let Some(ssh) = real_ssh("real_ssh_g_decides_jump_or_lookup") else { return };
    // `Match final`: ssh reads the config again with the HostName, so `Host *.corp.invalid` applies to it.
    let t20 = b"Host a.invalid\n    HostName db1.corp.invalid\nHost *.corp.invalid\n    ProxyJump b.invalid\nMatch final\n";
    through_real_ssh(&ssh, "t20", t20, "a.invalid", Want::Jump);
    let t20_no_final = b"Host a.invalid\n    HostName db1.corp.invalid\nHost *.corp.invalid\n    ProxyJump b.invalid\n";
    through_real_ssh(&ssh, "t20b", t20_no_final, "a.invalid", Want::Resolve("db1.corp.invalid"));
    // `%h` in HostName, then `Match host` on the expanded name.
    let t13 = b"Host db\n    HostName %h.corp.invalid\nMatch host db.*\n    ProxyJump bastion.invalid\n";
    through_real_ssh(&ssh, "t13", t13, "db", Want::Jump);
    through_real_ssh(&ssh, "t13b", t13, "web.example", Want::Resolve("web.example"));
    // Host patterns are case-sensitive: the negation only spares the name typed in capitals.
    let t25 = b"Host *.corp.invalid !DIRECT.corp.invalid\n    ProxyJump b.invalid\n";
    through_real_ssh(&ssh, "t25", t25, "direct.corp.invalid", Want::Jump);
    through_real_ssh(&ssh, "t25b", t25, "DIRECT.corp.invalid", Want::Resolve("direct.corp.invalid"));
    // A UTF-8 BOM before the first line.
    let t27 = b"\xef\xbb\xbfHost x.invalid\n    HostName 192.0.2.8\n";
    through_real_ssh(&ssh, "t27", t27, "x.invalid", Want::Resolve("192.0.2.8"));
    let t28 = b"\xef\xbb\xbfHost direct.invalid\n    ProxyJump none\nHost *.corp.invalid\n    ProxyJump b.invalid\n";
    through_real_ssh(&ssh, "t28", t28, "x.corp.invalid", Want::Jump);
    through_real_ssh(&ssh, "t28b", t28, "direct.invalid", Want::Resolve("direct.invalid"));
    // ProxyCommand and ProxyJump share one slot: the first one set wins, "none" included.
    let t15 = b"Host x.invalid\n    ProxyCommand none\n    ProxyJump b.invalid\n";
    through_real_ssh(&ssh, "t15", t15, "x.invalid", Want::Resolve("x.invalid"));
    // `ProxyJump none` holding the slot against a later ProxyCommand depends on the OpenSSH version (9.5p2: it does;
    // the client on the GitHub Windows runners: it doesn't). Whatever this ssh says is what Orchestra must follow.
    let t16 = b"Host x.invalid\n    ProxyJump none\nHost *\n    ProxyCommand nc %h %p\n";
    let t16_dir = temp_config("t16probe", &[("config", t16)]);
    let t16_jumps = crate::sshroute::ssh_g(&ssh, Some(&t16_dir.join("config")), "x.invalid").unwrap().via_proxy();
    let _ = std::fs::remove_dir_all(&t16_dir);
    through_real_ssh(&ssh, "t16", t16, "x.invalid", if t16_jumps { Want::Jump } else { Want::Resolve("x.invalid") });
    let t15_jump = b"Host x.invalid\n    ProxyJump b.invalid\n    ProxyCommand none\n";
    through_real_ssh(&ssh, "t15b", t15_jump, "x.invalid", Want::Jump);
    // `Match user` sees the user of `user@host`, as when Orchestra connects.
    let user = b"Match user admin\n    ProxyJump b.invalid\n";
    through_real_ssh(&ssh, "user", user, "admin@x.invalid", Want::Jump);
    through_real_ssh(&ssh, "userb", user, "other@x.invalid", Want::Resolve("x.invalid"));
}

#[test]
fn real_ssh_g_failure_means_no_lookup() {
    let Some(ssh) = real_ssh("real_ssh_g_failure_means_no_lookup") else { return };
    // A config ssh rejects (unknown keyword): ssh -G exits non-zero, so the name is not looked up.
    let dir = temp_config("bad", &[("config", b"NoSuchKeyword yes\n")]);
    let file = dir.join("config");
    assert_eq!(crate::sshroute::ssh_g(&ssh, Some(&file), "x.invalid"), Err(()));
    let (s2, f2) = (ssh.clone(), file.clone());
    let router: Router = Arc::new(move |t: &str| crate::sshroute::ssh_g(&s2, Some(&f2), t));
    let (res, seen) = recording_resolver();
    let r = lookup_all(&fixture(), false, router, strings(&["x.invalid"]), DEADLINE, res).unwrap();
    assert_eq!(r[0].error, Some("skipped"));
    assert!(seen.lock().is_empty());
    // No ssh at all: the same.
    assert_eq!(crate::sshroute::ssh_g(&dir.join("no-ssh.exe"), None, "x.invalid"), Err(()));
    let _ = std::fs::remove_dir_all(&dir);
}
