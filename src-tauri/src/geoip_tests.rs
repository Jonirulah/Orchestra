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
/// Resolver that never touches the network: literals as usual, a few fixed names, the rest unresolved.
fn fake_resolver(name: &str) -> Result<IpAddr, &'static str> {
    if !crate::net::valid_host(name) {
        return Err("invalid");
    }
    if let Some(a) = parse_ip_literal(name) {
        return Ok(a);
    }
    match name {
        "dual.test" => pick([ip("2a00:1450::5"), ip("8.8.8.8"), ip("1.1.1.1")]).ok_or("unresolved"),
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
    let r = lookup_all(&none, vec!["1.1.1.1".into()], DEADLINE, fake_resolver).unwrap();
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
fn pick_is_first_ipv4_else_first_ipv6() {
    assert_eq!(pick([ip("2001:db8::1"), ip("1.1.1.1"), ip("8.8.8.8")]), Some(ip("1.1.1.1")));
    assert_eq!(pick([ip("2001:db8::2"), ip("2001:db8::1")]), Some(ip("2001:db8::2")));
    assert_eq!(pick([ip("::ffff:9.9.9.9"), ip("1.1.1.1")]), Some(ip("9.9.9.9")), "mapped counts as IPv4");
    assert_eq!(pick(Vec::<IpAddr>::new()), None);
}

#[test]
fn batch_keeps_order_and_reports_generic_errors() {
    let d = fixture();
    let names = vec!["1.1.1.1", "nope.invalid", "a b", "[2a00:1450::1]", "dual.test", "user@host", "x:y"];
    let r = lookup_all(&d, names.iter().map(|s| s.to_string()).collect(), DEADLINE, fake_resolver).unwrap();
    assert_eq!(r.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), names);
    assert_eq!(r[0].country.as_deref(), Some("AU"));
    assert_eq!(r[1].error, Some("unresolved"));
    assert_eq!(r[1].ip, None);
    assert_eq!(r[2].error, Some("invalid"));
    assert_eq!(r[3].ip.as_deref(), Some("2a00:1450::1"));
    assert_eq!(r[3].country.as_deref(), Some("IE"));
    assert_eq!(r[4].ip.as_deref(), Some("8.8.8.8"), "first IPv4 of several records");
    assert_eq!(r[5].error, Some("invalid"));
    assert_eq!(r[6].error, Some("unresolved"), "fake resolver: not a literal");
}

#[test]
fn real_resolver_rejects_non_names_without_dns() {
    assert_eq!(resolve("a:b"), Err("invalid"));
    assert_eq!(resolve("[x]"), Err("invalid"));
    assert_eq!(resolve(""), Err("invalid"));
    assert_eq!(resolve("1.1.1.1"), Ok(ip("1.1.1.1")));
    // localhost comes from the hosts file, not the network: first IPv4.
    assert_eq!(resolve("localhost"), Ok(IpAddr::V4(Ipv4Addr::LOCALHOST)));
    assert_eq!(resolve("::1"), Ok(IpAddr::V6(Ipv6Addr::LOCALHOST)));
}

#[test]
fn a_hung_resolution_times_out_without_holding_the_rest() {
    let d = fixture();
    let t0 = Instant::now();
    let r = lookup_all(&d, vec!["slow.test".into(), "8.8.8.8".into()], Duration::from_millis(500), fake_resolver).unwrap();
    assert!(t0.elapsed() < Duration::from_millis(2500), "took {:?}", t0.elapsed());
    assert_eq!(r[0].error, Some("timeout"));
    assert_eq!(r[1].country.as_deref(), Some("US"));
}

#[test]
fn caps_and_empty() {
    let d = fixture();
    assert!(lookup_all(&d, vec![], DEADLINE, fake_resolver).unwrap().is_empty());
    let many: Vec<String> = (0..=MAX_NAMES).map(|i| format!("10.0.0.{}", i % 250)).collect();
    assert!(lookup_all(&d, many, DEADLINE, fake_resolver).is_err());
    let ok: Vec<String> = (0..MAX_NAMES).map(|i| format!("10.0.0.{i}")).collect();
    assert_eq!(lookup_all(&d, ok, DEADLINE, fake_resolver).unwrap().len(), MAX_NAMES);
    // Long names are cut (and rejected) instead of echoed whole.
    let r = lookup_all(&d, vec!["x".repeat(400)], DEADLINE, fake_resolver).unwrap();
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
    let (c, asn, org) = lookup_ip(d, ip("1.1.1.1"));
    assert_eq!(asn, Some(13335));
    assert!(org.unwrap().contains("Cloudflare"));
    assert!(c.is_some_and(|c| valid_iso(&c)));
    let (c, asn, org) = lookup_ip(d, ip("8.8.8.8"));
    assert_eq!(c.as_deref(), Some("US"));
    assert_eq!(asn, Some(15169));
    assert!(org.unwrap().contains("Google"));
    let (_, asn, _) = lookup_ip(d, ip("2606:4700:4700::1111"));
    assert_eq!(asn, Some(13335), "IPv6 lookups work too");
    // Private space has no country.
    assert_eq!(lookup_ip(d, ip("192.168.1.10")).0, None);
    assert!(status(d).built.is_some());
}
