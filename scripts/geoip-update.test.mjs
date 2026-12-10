import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { checkMmdb, missingFromExe, monthOf, prevMonth, urlOf } from './geoip-update.mjs';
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
