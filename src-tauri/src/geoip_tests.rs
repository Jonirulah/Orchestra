// geoip.rs tests. The lookups run against two tiny made-up databases (src/fixtures/geoip-*-test.mmdb, written by
// scripts/geoip-fixture.mjs). `real_databases_*` check the embedded DB-IP Lite files when the build carries them.
use super::*;
use std::net::{Ipv4Addr, Ipv6Addr};

static COUNTRY_FIX: &[u8] = include_bytes!("fixtures/geoip-country-test.mmdb");
static ASN_FIX: &[u8] = include_bytes!("fixtures/geoip-asn-test.mmdb");

fn fixture() -> Dbs<&'static [u8]> {
    Dbs { country: Some(Reader::from_source(COUNTRY_FIX).unwrap()), asn: Some(Reader::from_source(ASN_FIX).unwrap()) }
}
fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}
/// No ~/.ssh/config.
const NO_CFG: &[crate::sshroute::Item] = &[];
fn cfg(text: &str) -> Vec<crate::sshroute::Item> {
    crate::sshroute::parse_with(text, 0, &|_, _| vec![])
}
/// Resolver that never touches the network: literals as usual, a few fixed names, the rest unresolved.
fn fake_resolver(name: &str, family: Family) -> Result<IpAddr, &'static str> {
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
    let r = lookup_all(&none, NO_CFG, vec!["1.1.1.1".into()], DEADLINE, fake_resolver).unwrap();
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
    let r = lookup_all(&d, NO_CFG, vec!["64:ff9b::101:101".into()], DEADLINE, fake_resolver).unwrap();
    assert_eq!(r[0].ip.as_deref(), Some("64:ff9b::101:101"), "the address shown is the one ssh would use");
    assert_eq!(r[0].country.as_deref(), Some("AU"));
}

#[test]
fn names_behind_a_jump_in_the_ssh_config_are_never_resolved() {
    let d = fixture();
    let c = cfg("Host *.corp !direct.corp\n    ProxyJump bastion\nHost prod\n    HostName db1.corp\nHost web\n    HostName corp.example\n    AddressFamily inet\n");
    let names = vec!["db1.corp", "direct.corp", "prod", "web", "1.1.1.1"];
    let r = lookup_all(&d, &c, names.iter().map(|s| s.to_string()).collect(), DEADLINE, fake_resolver).unwrap();
    assert_eq!(r[0].error, Some("jump"), "matched by the wildcard block");
    assert_eq!(r[1].error, Some("unresolved"), "negated out of the block: resolved as usual");
    assert_eq!(r[2].error, Some("unresolved"), "Host patterns match the typed name, not its HostName: resolved (here: unknown)");
    assert_eq!(r[3].ip.as_deref(), Some("8.8.8.8"), "alias -> HostName");
    assert_eq!(r[4].country.as_deref(), Some("AU"));
    // Unsure config (Match exec setting a jump) = not resolved at all.
    let c = cfg("Match exec \"test -f /tmp/x\"\n    ProxyJump b\n");
    assert_eq!(lookup_all(&d, &c, vec!["1.1.1.1".into()], DEADLINE, fake_resolver).unwrap()[0].error, Some("skipped"));
}

#[test]
fn local_only_names_are_not_resolved() {
    for n in ["nas", "NAS.", "printer.local", "box.lan", "x.home.arpa", "svc.internal", "pc.localdomain", "localhost"] {
        assert_eq!(plan(NO_CFG, n), Err("skipped"), "{n}");
    }
    assert_eq!(plan(NO_CFG, "example.com"), Ok(("example.com".into(), Family::Any)));
    assert_eq!(plan(NO_CFG, "localhost.example.com").map(|x| x.0), Ok("localhost.example.com".into()));
    assert_eq!(plan(NO_CFG, "192.168.1.10").map(|x| x.0), Ok("192.168.1.10".into()), "addresses need no DNS");
    // An alias whose HostName is a single label is skipped too; %h is expanded.
    assert_eq!(plan(&cfg("Host nas\n    HostName nas\n"), "nas"), Err("skipped"));
    assert_eq!(plan(&cfg("Host *\n    HostName %h.example.com\n"), "db"), Ok(("db.example.com".into(), Family::Any)));
    assert_eq!(plan(&cfg("Host *\n    HostName %r.example.com\n"), "db"), Err("skipped"), "unknown token");
}

#[test]
fn batch_keeps_order_and_reports_generic_errors() {
    let d = fixture();
    let names = vec!["1.1.1.1", "nope.invalid", "a b", "[2a00:1450::1]", "dual.test", "user@host", "x:y"];
    let r = lookup_all(&d, NO_CFG, names.iter().map(|s| s.to_string()).collect(), DEADLINE, fake_resolver).unwrap();
    assert_eq!(r.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), names);
    assert_eq!(r[0].country.as_deref(), Some("AU"));
    assert_eq!(r[1].error, Some("unresolved"));
    assert_eq!(r[1].ip, None);
    assert_eq!(r[2].error, Some("invalid"));
    assert_eq!(r[3].ip.as_deref(), Some("2a00:1450::1"));
    assert_eq!(r[3].country.as_deref(), Some("IE"));
    assert_eq!(r[4].ip.as_deref(), Some("2a00:1450::5"), "the first record, as ssh would try it");
    assert_eq!(r[5].error, Some("invalid"));
    assert_eq!(r[6].error, Some("invalid"), "':' in something that is not an address");
}

#[test]
fn non_names_are_rejected_without_dns() {
    assert_eq!(plan(NO_CFG, "a:b"), Err("invalid"));
    assert_eq!(plan(NO_CFG, "[x]"), Err("invalid"));
    assert_eq!(plan(NO_CFG, ""), Err("invalid"));
    assert_eq!(plan(NO_CFG, "a b"), Err("invalid"));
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
    let r = lookup_all(&d, NO_CFG, vec!["slow.test".into(), "8.8.8.8".into()], Duration::from_millis(500), fake_resolver).unwrap();
    assert!(t0.elapsed() < Duration::from_millis(2500), "took {:?}", t0.elapsed());
    assert_eq!(r[0].error, Some("timeout"));
    assert_eq!(r[1].country.as_deref(), Some("US"));
}

#[test]
fn caps_and_empty() {
    let d = fixture();
    assert!(lookup_all(&d, NO_CFG, vec![], DEADLINE, fake_resolver).unwrap().is_empty());
    let many: Vec<String> = (0..=MAX_NAMES).map(|i| format!("10.0.0.{}", i % 250)).collect();
    assert!(lookup_all(&d, NO_CFG, many, DEADLINE, fake_resolver).is_err());
    let ok: Vec<String> = (0..MAX_NAMES).map(|i| format!("10.0.0.{i}")).collect();
    assert_eq!(lookup_all(&d, NO_CFG, ok, DEADLINE, fake_resolver).unwrap().len(), MAX_NAMES);
    // Long names are cut (and rejected) instead of echoed whole.
    let r = lookup_all(&d, NO_CFG, vec!["x".repeat(400)], DEADLINE, fake_resolver).unwrap();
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
