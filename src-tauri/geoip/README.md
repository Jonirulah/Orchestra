# IP databases for the SSH country flags

`node scripts/geoip-update.mjs` downloads here the free DB-IP Lite databases (MaxMind DB format):

- `dbip-country-lite.mmdb`: IP to country
- `dbip-asn-lite.mmdb`: IP to autonomous system (ASN and organisation)
- `SOURCE.json`: month, sizes and SHA-256 of what was downloaded

They are not committed (about 18 MB, a new release every month). `build.rs` embeds them in the executable when they are
present, so the installer and the portable exe both carry them; without them the app builds and works, with no flags.
`scripts/release.mjs` refreshes them before every release build, refuses to go on without them (also with `--skip-build`)
and checks that the built exe contains both files byte for byte.

Licence: [Creative Commons Attribution 4.0](https://creativecommons.org/licenses/by/4.0/).
[IP Geolocation by DB-IP](https://db-ip.com). See THIRD_PARTY_NOTICES.md.
