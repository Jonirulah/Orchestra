import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { checkMmdb, isMain, missingFromExe, monthOf, prevMonth, sourceProblem, testOnlyIn, urlOf } from './geoip-update.mjs';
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
