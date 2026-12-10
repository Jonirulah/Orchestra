fn main() {
    geoip();
    tauri_build::build()
}

/// DB-IP Lite databases (scripts/geoip-update.mjs, not committed): when present they are embedded in the executable
/// (geoip.rs, `include_bytes!`), so the installed app and the portable exe both carry them. Without them the build still
/// works and the SSH sidebar simply shows no flags.
fn geoip() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("geoip");
    println!("cargo:rustc-check-cfg=cfg(geoip_country)");
    println!("cargo:rustc-check-cfg=cfg(geoip_asn)");
    // The folder (committed: README.md) is watched as a whole, so adding a database later re-runs this. A missing file
    // is never named: cargo would treat it as changed on every build.
    println!("cargo:rerun-if-changed={}", dir.display());
    for (cfg, env, file) in [
        ("geoip_country", "ORCHESTRA_GEOIP_COUNTRY", "dbip-country-lite.mmdb"),
        ("geoip_asn", "ORCHESTRA_GEOIP_ASN", "dbip-asn-lite.mmdb"),
    ] {
        let p = dir.join(file);
        if p.is_file() {
            println!("cargo:rerun-if-changed={}", p.display());
            println!("cargo:rustc-cfg={cfg}");
            println!("cargo:rustc-env={env}={}", p.display());
        } else {
            println!(
                "cargo:warning=GeoIP database {file} missing: SSH country flags disabled in this build (`npm run tauri …` fetches it \
                 unless offline; or run `node scripts/geoip-update.mjs`)"
            );
        }
    }
}
