#!/usr/bin/env node
// Downloads the DB-IP Lite IP-to-Country and IP-to-ASN databases (MaxMind DB format, CC BY 4.0) into src-tauri/geoip/.
// The build embeds them in the executable (build.rs), so the country flags of the SSH sidebar work offline and no host
// address ever leaves the PC. The .mmdb files are NOT committed (≈18 MB, refreshed monthly): release.mjs runs this script.
//
// Usage: node scripts/geoip-update.mjs [--month YYYY-MM] [--dir <folder>] [--keep-current]
//   --month      month of the release to fetch (default: the current UTC month, falling back to the previous one;
//                DB-IP publishes the new month during its first days)
//   --dir        where to write (default <repo>/src-tauri/geoip)
//   --keep-current  do nothing when the databases in --dir are already the current month's (release.mjs uses it)
//
// Attribution required by the licence: "IP Geolocation by DB-IP" with a link to https://db-ip.com (shown in Settings → SSH
// and in THIRD_PARTY_NOTICES.md).

import { existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { gunzipSync } from 'node:zlib';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(fileURLToPath(new URL('.', import.meta.url)), '..');
export const FILES = /** @type {const} */ ([
  { kind: 'country', remote: 'dbip-country-lite', local: 'dbip-country-lite.mmdb', type: 'DBIP-Country-Lite' },
  { kind: 'asn', remote: 'dbip-asn-lite', local: 'dbip-asn-lite.mmdb', type: 'DBIP-ASN-Lite' },
]);
const METADATA_MARKER = Buffer.from([0xab, 0xcd, 0xef, ...Buffer.from('MaxMind.com')]);

/** "2026-12" for a date (UTC). */
export function monthOf(d) {
  return `${d.getUTCFullYear()}-${String(d.getUTCMonth() + 1).padStart(2, '0')}`;
}
/** The month before "YYYY-MM". */
export function prevMonth(m) {
  const [y, mo] = m.split('-').map(Number);
  return mo === 1 ? `${y - 1}-12` : `${y}-${String(mo - 1).padStart(2, '0')}`;
}
export const urlOf = (remote, month) => `https://download.db-ip.com/free/${remote}-${month}.mmdb.gz`;

/**
 * Checks that a buffer is a MaxMind DB of the expected type: it must have the metadata marker near the end and the
 * database_type string must appear in the metadata. Throws otherwise.
 */
export function checkMmdb(buf, type) {
  const at = buf.lastIndexOf(METADATA_MARKER);
  if (at < 0 || buf.length - at > 128 * 1024) throw new Error('not a MaxMind DB (no metadata marker)');
  const meta = buf.subarray(at);
  if (!meta.includes(Buffer.from(type))) throw new Error(`unexpected database type (wanted ${type})`);
  if (buf.length < 1024 * 1024) throw new Error(`suspiciously small database (${buf.length} bytes)`);
}

/**
 * Which of the databases are NOT embedded in a built executable: each must appear byte for byte (build.rs embeds the
 * files with include_bytes!, uncompressed). Only counting the "MaxMind.com" metadata marker would not do: the maxminddb
 * crate carries that marker as a constant, so an exe without the data has it once.
 */
export function missingFromExe(exe, dbs) {
  return Object.entries(dbs).filter(([, db]) => db.length === 0 || exe.indexOf(db) < 0).map(([name]) => name);
}


async function fetchGz(url) {
  const r = await fetch(url, { redirect: 'follow' });
  if (!r.ok) {
    const e = new Error(`HTTP ${r.status} for ${url}`);
    e.status = r.status;
    throw e;
  }
  return gunzipSync(Buffer.from(await r.arrayBuffer()));
}

async function main() {
  const argv = process.argv.slice(2);
  const opt = (name, d) => { const i = argv.indexOf(`--${name}`); return i >= 0 ? argv[i + 1] : d; };
  const dir = opt('dir', join(ROOT, 'src-tauri', 'geoip'));
  const sourcePath = join(dir, 'SOURCE.json');
  if (argv.includes('--keep-current') && existsSync(sourcePath) && FILES.every((f) => existsSync(join(dir, f.local)))) {
    const src = JSON.parse(readFileSync(sourcePath, 'utf8'));
    if (src.month === monthOf(new Date())) {
      console.log(`GeoIP databases are current (DB-IP Lite ${src.month}); nothing to do.`);
      return;
    }
  }
  const asked = opt('month');
  if (asked && !/^\d{4}-\d{2}$/.test(asked)) throw new Error('--month must be YYYY-MM');
  const months = asked ? [asked] : [monthOf(new Date()), prevMonth(monthOf(new Date()))];

  let lastErr;
  for (const month of months) {
    try {
      const bufs = [];
      for (const f of FILES) {
        const url = urlOf(f.remote, month);
        console.log(`> ${url}`);
        const buf = await fetchGz(url);
        checkMmdb(buf, f.type);
        bufs.push(buf);
      }
      mkdirSync(dir, { recursive: true });
      const files = {};
      FILES.forEach((f, i) => {
        const tmp = join(dir, `${f.local}.tmp`);
        writeFileSync(tmp, bufs[i]);
        renameSync(tmp, join(dir, f.local));
        files[f.local] = { bytes: bufs[i].length, sha256: createHash('sha256').update(bufs[i]).digest('hex') };
      });
      const source = { provider: 'DB-IP Lite (https://db-ip.com)', licence: 'CC BY 4.0', month, files };
      writeFileSync(sourcePath, `${JSON.stringify(source, null, 2)}\n`, 'utf8');
      console.log(`GeoIP databases: DB-IP Lite ${month} in ${dir}`);
      for (const [n, v] of Object.entries(files)) console.log(`  ${n}  ${(v.bytes / 1048576).toFixed(1)} MB  sha256 ${v.sha256}`);
      return;
    } catch (e) {
      lastErr = e;
      if (e.status !== 404) break; // only "not published yet" falls back to the previous month
      console.log(`  not published yet (${month})`);
    }
  }
  throw lastErr;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  main().catch((e) => { console.error(`ERROR: ${e.message}`); process.exit(1); });
}
