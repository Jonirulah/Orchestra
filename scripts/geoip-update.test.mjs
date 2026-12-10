import { test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { checkMmdb, isMain, missingFromExe, monthOf, prevMonth, run, sourceProblem, testOnlyIn, urlOf } from './geoip-update.mjs';
import { FIXTURES } from './geoip-fixture.mjs';

const ROOT = join(fileURLToPath(new URL('.', import.meta.url)), '..');

test('months: current and previous, across the year boundary', () => {
  assert.equal(monthOf(new Date(Date.UTC(2026, 11, 10))), '2026-12');
  assert.equal(monthOf(new Date(Date.UTC(2027, 0, 1))), '2027-01');
  assert.equal(prevMonth('2027-01'), '2026-12');
  assert.equal(prevMonth('2026-12'), '2026-11');
  assert.equal(prevMonth('2026-10'), '2026-09');
  assert.equal(urlOf('dbip-asn-lite', '2026-12'), 'https://download.db-ip.com/free/dbip-asn-lite-2026-12.mmdb.gz');
});

test('checkMmdb: accepts a database of the right type, rejects the rest', () => {
  const country = FIXTURES['geoip-country-test.mmdb'];
  const big = Buffer.concat([Buffer.alloc(1024 * 1024), country]); // the real files are megabytes
  assert.doesNotThrow(() => checkMmdb(big, 'DBIP-Country-Lite'));
  assert.throws(() => checkMmdb(big, 'DBIP-ASN-Lite'), /unexpected database type/);
  assert.throws(() => checkMmdb(country, 'DBIP-Country-Lite'), /suspiciously small/);
  assert.throws(() => checkMmdb(Buffer.from('<html>404</html>'), 'DBIP-Country-Lite'), /not a MaxMind DB/);
});

test('the committed Rust test fixtures are what geoip-fixture.mjs writes', () => {
  for (const [name, buf] of Object.entries(FIXTURES)) {
    assert.ok(readFileSync(join(ROOT, 'src-tauri', 'src', 'fixtures', name)).equals(buf), `${name}: run node scripts/geoip-fixture.mjs`);
  }
});

test('missingFromExe: each database must be inside the exe byte for byte; the crate\'s own marker does not count', () => {
  const country = FIXTURES['geoip-country-test.mmdb'];
  const asn = FIXTURES['geoip-asn-test.mmdb'];
  const marker = Buffer.from([0xab, 0xcd, 0xef, ...Buffer.from('MaxMind.com')]);
  const code = Buffer.concat([Buffer.alloc(4096, 0x90), marker, Buffer.alloc(4096, 0x90)]); // an exe without data
  const dbs = { 'country.mmdb': country, 'asn.mmdb': asn };
  assert.deepEqual(missingFromExe(code, dbs), ['country.mmdb', 'asn.mmdb']);
  assert.deepEqual(missingFromExe(Buffer.concat([code, country, marker]), dbs), ['asn.mmdb'], 'two markers, one database');
  assert.deepEqual(missingFromExe(Buffer.concat([code, country, code, asn, code]), dbs), []);
  assert.deepEqual(missingFromExe(Buffer.concat([code, country.subarray(0, country.length - 1), asn]), dbs), ['country.mmdb'], 'truncated');
  assert.deepEqual(missingFromExe(code, { 'empty.mmdb': Buffer.alloc(0) }), ['empty.mmdb']);
});

test('isMain: the same file through a junction, another case or a relative path; not another file', () => {
  const dir = mkdtempSync(join(tmpdir(), 'orchestra-ismain-'));
  try {
    mkdirSync(join(dir, 'real'));
    const file = join(dir, 'real', 'x.mjs');
    writeFileSync(file, '');
    writeFileSync(join(dir, 'real', 'y.mjs'), '');
    symlinkSync(join(dir, 'real'), join(dir, 'link'), 'junction');
    const url = pathToFileURL(file).href;
    assert.equal(isMain(url, file), true);
    assert.equal(isMain(url, join(dir, 'link', 'x.mjs')), true, 'started through a junction / symlink');
    assert.equal(isMain(url, file.toUpperCase(), 'win32'), true, 'Windows paths ignore case');
    assert.equal(isMain(url, join(dir, 'real', '..', 'real', 'x.mjs')), true);
    assert.equal(isMain(url, join(dir, 'real', 'y.mjs')), false);
    assert.equal(isMain(url, undefined), false, 'node -e / REPL');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('sourceProblem: the update must have run and written this month (or the last) with these exact files', () => {
  const now = new Date(Date.UTC(2026, 11, 10));
  const db = { 'a.mmdb': Buffer.from('aaa'), 'b.mmdb': Buffer.from('bbb') };
  const sha = (b) => createHash('sha256').update(b).digest('hex');
  const files = { 'a.mmdb': { sha256: sha(db['a.mmdb']) }, 'b.mmdb': { sha256: sha(db['b.mmdb']) } };
  assert.equal(sourceProblem({ month: '2026-12', files }, db, now), null);
  assert.equal(sourceProblem({ month: '2026-11', files }, db, now), null, 'DB-IP has not published December yet');
  assert.match(sourceProblem({ month: '2026-10', files }, db, now), /from 2026-10/);
  assert.match(sourceProblem(null, db, now), /did not run/);
  assert.match(sourceProblem({ month: '2026-12', files: { 'a.mmdb': files['a.mmdb'] } }, db, now), /does not list b\.mmdb/);
  assert.match(sourceProblem({ month: '2026-12', files }, { ...db, 'b.mmdb': Buffer.from('old') }, now), /b\.mmdb is not the file/);
});

test('testOnlyIn: a release exe must not carry the test-only ssh config switches', () => {
  assert.deepEqual(testOnlyIn(Buffer.from('....MZ code ORCHESTRA_DATA_DIR ....')), []);
  assert.deepEqual(testOnlyIn(Buffer.from('xx ORCHESTRA_SSH_CONFIG yy ORCHESTRA_SSH_SYSTEM_CONFIG')), ['ORCHESTRA_SSH_CONFIG', 'ORCHESTRA_SSH_SYSTEM_CONFIG']);
});

// ---------- --soft (local builds: package.json `pretauri`) ----------
const fakeDb = (type) => Buffer.concat([Buffer.alloc(1100 * 1024, 1), Buffer.from([0xab, 0xcd, 0xef]), Buffer.from(`MaxMind.com ${type}`)]);
const DEC = new Date(Date.UTC(2026, 11, 10));
function softRig(files) {
  const dir = mkdtempSync(join(tmpdir(), 'orchestra-geoip-soft-'));
  for (const [n, b] of Object.entries(files ?? {})) writeFileSync(join(dir, n), b);
  const calls = [], logs = [], warns = [];
  const deps = (get) => ({ now: () => DEC, log: (m) => logs.push(m), warn: (m) => warns.push(m), fetchGz: async (url) => { calls.push(url); return get(url); } });
  return { dir, calls, logs, warns, deps, done: () => rmSync(dir, { recursive: true, force: true }) };
}
const goodGet = (url) => fakeDb(url.includes('asn') ? 'DBIP-ASN-Lite' : 'DBIP-Country-Lite');
function sourceFor(month, bufs) {
  return JSON.stringify({ month, files: Object.fromEntries(Object.entries(bufs).map(([n, b]) => [n, { sha256: createHash('sha256').update(b).digest('hex') }])) });
}

test('--soft: recent databases that match SOURCE.json are kept without a single request', async () => {
  for (const month of ['2026-12', '2026-11']) {
    const bufs = { 'dbip-country-lite.mmdb': fakeDb('DBIP-Country-Lite'), 'dbip-asn-lite.mmdb': fakeDb('DBIP-ASN-Lite') };
    const r = softRig({ ...bufs, 'SOURCE.json': sourceFor(month, bufs) });
    try {
      assert.equal(await run(['--soft', '--dir', r.dir], r.deps(goodGet)), 0);
      assert.deepEqual(r.calls, [], `no request with ${month}'s files`);
      assert.deepEqual(r.warns, []);
    } finally { r.done(); }
  }
});

test('--soft: missing, old or altered databases are fetched', async () => {
  const bufs = { 'dbip-country-lite.mmdb': fakeDb('DBIP-Country-Lite'), 'dbip-asn-lite.mmdb': fakeDb('DBIP-ASN-Lite') };
  for (const [what, files] of [
    ['missing', {}],
    ['old', { ...bufs, 'SOURCE.json': sourceFor('2026-09', bufs) }],
    ['altered', { ...bufs, 'SOURCE.json': sourceFor('2026-12', { ...bufs, 'dbip-asn-lite.mmdb': Buffer.from('other') }) }],
  ]) {
    const r = softRig(files);
    try {
      assert.equal(await run(['--soft', '--dir', r.dir], r.deps(goodGet)), 0, what);
      assert.equal(r.calls.length, 2, what);
      assert.equal(JSON.parse(readFileSync(join(r.dir, 'SOURCE.json'), 'utf8')).month, '2026-12', what);
      assert.deepEqual(r.warns, [], what);
    } finally { r.done(); }
  }
});

test('--soft: offline or a bad file is one warning and exit 0, and nothing is written; without --soft it fails', async () => {
  const offline = () => { throw new TypeError('fetch failed'); };
  const bad = () => Buffer.from('<html>error page</html>');
  for (const get of [offline, bad]) {
    const r = softRig({});
    try {
      assert.equal(await run(['--soft', '--dir', r.dir], r.deps(get)), 0);
      assert.equal(r.warns.length, 1);
      assert.match(r.warns[0], /^WARNING: GeoIP databases not updated .*no SSH country flags/);
      assert.equal(existsSync(join(r.dir, 'SOURCE.json')), false);
      await assert.rejects(run(['--dir', r.dir], r.deps(get)));
    } finally { r.done(); }
  }
});

test('--soft as a process: an unreachable server ends in exit 0 with one warning line', () => {
  const dir = mkdtempSync(join(tmpdir(), 'orchestra-geoip-soft-'));
  try {
    const script = fileURLToPath(new URL('./geoip-update.mjs', import.meta.url));
    const r = spawnSync(process.execPath, [script, '--soft', '--dir', dir, '--base-url', 'http://127.0.0.1:9'], { encoding: 'utf8' });
    assert.equal(r.status, 0, r.stderr);
    assert.deepEqual(r.stderr.trim().split('\n').filter(Boolean).length, 1, r.stderr);
    assert.match(r.stderr, /WARNING: GeoIP databases not updated/);
    const strict = spawnSync(process.execPath, [script, '--dir', dir, '--base-url', 'http://127.0.0.1:9'], { encoding: 'utf8' });
    assert.equal(strict.status, 1);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
