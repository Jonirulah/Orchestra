#!/usr/bin/env node
// Downloads the DB-IP Lite IP-to-Country and IP-to-ASN databases (MaxMind DB format, CC BY 4.0) into src-tauri/geoip/.
// The build embeds them in the executable (build.rs), so the country flags of the SSH sidebar work offline and no host
// address ever leaves the PC. The .mmdb files are NOT committed (≈18 MB, refreshed monthly): release.mjs runs this script.
//
// Usage: node scripts/geoip-update.mjs [--month YYYY-MM] [--dir <folder>] [--keep-current] [--soft]
//   --month      month of the release to fetch (default: the current UTC month, falling back to the previous one;
//                DB-IP publishes the new month during its first days)
//   --dir        where to write (default <repo>/src-tauri/geoip)
//   --keep-current  do nothing when the databases in --dir are already the current month's (release.mjs uses it)
//   --soft       for local builds (`npm run tauri …` runs it first, package.json `pretauri`): no network at all while the
//                databases in --dir are this month's or last month's and match SOURCE.json; otherwise it tries to fetch
//                them, and if that fails (offline, a bad file) it prints one warning and exits 0, so a build never breaks
//                for it (build.rs then builds without flags). release.mjs never uses it.
//   --base-url   where the files are (tests only; default https://download.db-ip.com/free)
//
// Attribution required by the licence: "IP Geolocation by DB-IP" with a link to https://db-ip.com (shown in Settings → SSH
// and in THIRD_PARTY_NOTICES.md).

import { existsSync, mkdirSync, readFileSync, realpathSync, renameSync, writeFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { gunzipSync } from 'node:zlib';
import { join, resolve } from 'node:path';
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
export const BASE_URL = 'https://download.db-ip.com/free';
export const urlOf = (remote, month, base = BASE_URL) => `${base}/${remote}-${month}.mmdb.gz`;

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

/**
 * Whether the databases in a folder are the ones the update script fetched: SOURCE.json (written last, after both
 * files) names this month or the previous one (the script falls back to it while DB-IP has not published yet), and
 * each file's sha256 is the one recorded there. Returns what is wrong, or null. release.mjs runs it after the update.
 */
export function sourceProblem(source, dbs, now = new Date()) {
  if (!source || typeof source.month !== 'string') return 'no SOURCE.json (the update did not run)';
  const ok = [monthOf(now), prevMonth(monthOf(now))];
  if (!ok.includes(source.month)) return `the databases are from ${source.month}, not ${ok.join(' or ')}`;
  for (const [name, buf] of Object.entries(dbs)) {
    const want = source.files?.[name]?.sha256;
    if (!want) return `SOURCE.json does not list ${name}`;
    if (createHash('sha256').update(buf).digest('hex') !== want) return `${name} is not the file SOURCE.json describes`;
  }
  return null;
}

/** Names that only test builds carry (src-tauri feature e2e-ssh-config, or a debug build): a release exe must not. */
export const TEST_ONLY_MARKERS = ['ORCHESTRA_SSH_CONFIG', 'ORCHESTRA_SSH_SYSTEM_CONFIG'];
export function testOnlyIn(exe) {
  return TEST_ONLY_MARKERS.filter((m) => exe.indexOf(Buffer.from(m)) >= 0);
}

/**
 * Whether a module is the script node was started with. Compares real paths (symlinks, junctions, `..` resolved), and
 * on Windows without regard to case, so `node e:\repo\scripts\x.mjs` or a path through a junction still counts.
 */
export function isMain(metaUrl, argv1 = process.argv[1], platform = process.platform) {
  if (!argv1) return false;
  const real = (p) => {
    try {
      return realpathSync.native(p);
    } catch {
      return resolve(p);
    }
  };
  const a = real(fileURLToPath(metaUrl));
  const b = real(resolve(argv1));
  return platform === 'win32' ? a.toLowerCase() === b.toLowerCase() : a === b;
}

/** Per file: the country database is ≈ 8 MB gzipped. Without a cap a stalled connection would hold up a build. */
const FETCH_MS = 120_000;

async function fetchGz(url) {
  const r = await fetch(url, { redirect: 'follow', signal: AbortSignal.timeout(FETCH_MS) });
  if (!r.ok) {
    const e = new Error(`HTTP ${r.status} for ${url}`);
    e.status = r.status;
    throw e;
  }
  return gunzipSync(Buffer.from(await r.arrayBuffer()));
}

/** SOURCE.json of a folder, or null. */
function readSource(dir) {
  try {
    return JSON.parse(readFileSync(join(dir, 'SOURCE.json'), 'utf8'));
  } catch {
    return null;
  }
}

/**
 * The script itself: 0 = done (or, with --soft, given up with a warning), 1 = failed. `deps` lets the tests run it without
 * the network (fetchGz) and at a fixed date (now).
 */
export async function run(argv, deps = {}) {
  const { fetchGz: get = fetchGz, now = () => new Date(), log = console.log, warn = console.warn } = deps;
  const opt = (name, d) => { const i = argv.indexOf(`--${name}`); return i >= 0 ? argv[i + 1] : d; };
  const soft = argv.includes('--soft');
  const dir = opt('dir', join(ROOT, 'src-tauri', 'geoip'));
  const base = opt('base-url', BASE_URL);
  const sourcePath = join(dir, 'SOURCE.json');
  const present = FILES.every((f) => existsSync(join(dir, f.local)));
  if (soft && present) {
    // This month's or last month's files, untouched since they were fetched: nothing to do, no request.
    const problem = sourceProblem(readSource(dir), Object.fromEntries(FILES.map((f) => [f.local, readFileSync(join(dir, f.local))])), now());
    if (!problem) {
      log(`GeoIP databases are recent enough for a local build (DB-IP Lite ${readSource(dir).month}).`);
      return 0;
    }
  }
  if (argv.includes('--keep-current') && present) {
    const src = readSource(dir);
    if (src?.month === monthOf(now())) {
      log(`GeoIP databases are current (DB-IP Lite ${src.month}); nothing to do.`);
      return 0;
    }
  }
  try {
    await fetchAll(opt('month'), dir, base, get, now, soft ? () => {} : log);
    return 0;
  } catch (e) {
    if (!soft) throw e;
    warn(`WARNING: GeoIP databases not updated (${e.message}): ${present ? 'keeping the ones in ' + dir : 'this build will have no SSH country flags'}.`);
    return 0;
  }
}

async function fetchAll(asked, dir, base, get, now, log) {
  if (asked && !/^\d{4}-\d{2}$/.test(asked)) throw new Error('--month must be YYYY-MM');
  const months = asked ? [asked] : [monthOf(now()), prevMonth(monthOf(now()))];
  let lastErr;
  for (const month of months) {
    try {
      const bufs = [];
      for (const f of FILES) {
        const url = urlOf(f.remote, month, base);
        log(`> ${url}`);
        const buf = await get(url);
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
      writeFileSync(join(dir, 'SOURCE.json'), `${JSON.stringify(source, null, 2)}\n`, 'utf8');
      console.log(`GeoIP databases: DB-IP Lite ${month} in ${dir}`);
      for (const [n, v] of Object.entries(files)) console.log(`  ${n}  ${(v.bytes / 1048576).toFixed(1)} MB  sha256 ${v.sha256}`);
      return;
    } catch (e) {
      lastErr = e;
      if (e.status !== 404) break; // only "not published yet" falls back to the previous month
      log(`  not published yet (${month})`);
    }
  }
  throw lastErr;
}

if (isMain(import.meta.url)) {
  run(process.argv.slice(2)).then((code) => process.exit(code), (e) => { console.error(`ERROR: ${e.message}`); process.exit(1); });
}
