#!/usr/bin/env node
// Writes the two tiny MaxMind DB files used by the Rust tests of geoip.rs (src-tauri/src/fixtures/geoip-*-test.mmdb),
// with the same record shape as DB-IP Lite: { country: { iso_code } } and
// { autonomous_system_number, autonomous_system_organization }. The data is made up (a few well-known prefixes), so the
// tests do not depend on the real databases, which are not committed.
//
// Usage: node scripts/geoip-fixture.mjs            (rewrites the fixtures)
//        node scripts/geoip-fixture.mjs --check    (exit 1 if the committed fixtures differ from what this script writes)

import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(fileURLToPath(new URL('.', import.meta.url)), '..');
const OUT = join(ROOT, 'src-tauri', 'src', 'fixtures');

// ---------- data section encoding (MaxMind DB format 2.0) ----------
function ctrl(type, size) {
  const out = [];
  let sizeBits;
  const ext = [];
  if (size < 29) sizeBits = size;
  else if (size < 285) { sizeBits = 29; ext.push(size - 29); }
  else if (size < 65821) { sizeBits = 30; const v = size - 285; ext.push(v >> 8, v & 0xff); }
  else { sizeBits = 31; const v = size - 65821; ext.push((v >> 16) & 0xff, (v >> 8) & 0xff, v & 0xff); }
  if (type <= 7) out.push((type << 5) | sizeBits);
  else out.push(sizeBits, type - 7);
  return [...out, ...ext];
}
function uintBytes(n) {
  const b = [];
  let v = BigInt(n);
  while (v > 0n) { b.unshift(Number(v & 0xffn)); v >>= 8n; }
  return b;
}
/** Encodes a JS value. Strings → utf8 string, {u16|u32|u64: n} → unsigned ints, arrays → array, objects → map. */
export function encode(v) {
  if (typeof v === 'string') { const b = [...Buffer.from(v, 'utf8')]; return [...ctrl(2, b.length), ...b]; }
  if (Array.isArray(v)) return [...ctrl(11, v.length), ...v.flatMap(encode)];
  if (v && typeof v === 'object' && 'u16' in v) { const b = uintBytes(v.u16); return [...ctrl(5, b.length), ...b]; }
  if (v && typeof v === 'object' && 'u32' in v) { const b = uintBytes(v.u32); return [...ctrl(6, b.length), ...b]; }
  if (v && typeof v === 'object' && 'u64' in v) { const b = uintBytes(v.u64); return [...ctrl(9, b.length), ...b]; }
  if (v && typeof v === 'object') {
    const keys = Object.keys(v);
    return [...ctrl(7, keys.length), ...keys.flatMap((k) => [...encode(k), ...encode(v[k])])];
  }
  throw new Error(`cannot encode ${v}`);
}

// ---------- search tree (IPv6 tree, IPv4 under ::/96, 24-bit records) ----------
function bitsOf(cidr) {
  const [addr, lenS] = cidr.split('/');
  const len = Number(lenS);
  let bits = [];
  if (addr.includes(':')) {
    const [h, t] = addr.split('::');
    const hp = h ? h.split(':') : [];
    const tp = t !== undefined && t ? t.split(':') : [];
    const groups = addr.includes('::') ? [...hp, ...Array(8 - hp.length - tp.length).fill('0'), ...tp] : hp;
    for (const g of groups) { const n = parseInt(g, 16); for (let i = 15; i >= 0; i--) bits.push((n >> i) & 1); }
    return bits.slice(0, len);
  }
  bits = Array(96).fill(0);
  for (const o of addr.split('.').map(Number)) for (let i = 7; i >= 0; i--) bits.push((o >> i) & 1);
  return bits.slice(0, 96 + len);
}

export function buildMmdb(entries, databaseType) {
  // Trie: node = [child0, child1]; child = null | { node } | { data: index into records }.
  const nodes = [[null, null]];
  const records = [];
  for (const [cidr, rec] of entries) {
    const bits = bitsOf(cidr);
    let n = 0;
    for (let i = 0; i < bits.length - 1; i++) {
      const b = bits[i];
      if (!nodes[n][b]) { nodes.push([null, null]); nodes[n][b] = { node: nodes.length - 1 }; }
      if (!('node' in nodes[n][b])) throw new Error(`overlapping network ${cidr}`);
      n = nodes[n][b].node;
    }
    records.push(rec);
    nodes[n][bits[bits.length - 1]] = { data: records.length - 1 };
  }
  const nodeCount = nodes.length;
  const data = [];
  const offsets = records.map((r) => { const o = data.length; data.push(...encode(r)); return o; });
  const tree = Buffer.alloc(nodeCount * 6);
  const val = (c) => (c === null ? nodeCount : 'node' in c ? c.node : nodeCount + 16 + offsets[c.data]);
  nodes.forEach((nd, i) => {
    for (const [side, c] of nd.entries()) tree.writeUIntBE(val(c), i * 6 + side * 3, 3);
  });
  const meta = encode({
    binary_format_major_version: { u16: 2 },
    binary_format_minor_version: { u16: 0 },
    build_epoch: { u64: 1764547200 }, // fixed (2025-12-01) so the output is reproducible
    database_type: databaseType,
    description: { en: 'Orchestra test fixture (made-up data)' },
    ip_version: { u16: 6 },
    languages: ['en'],
    node_count: { u32: nodeCount },
    record_size: { u16: 24 },
  });
  return Buffer.concat([
    tree, Buffer.alloc(16), Buffer.from(data),
    Buffer.from([0xab, 0xcd, 0xef]), Buffer.from('MaxMind.com'), Buffer.from(meta),
  ]);
}

const cc = (iso) => ({ country: { iso_code: iso } });
const as = (n, org) => ({ autonomous_system_number: { u32: n }, autonomous_system_organization: org });

export const FIXTURES = {
  'geoip-country-test.mmdb': buildMmdb([
    ['1.1.1.0/24', cc('AU')],
    ['8.8.8.0/24', cc('US')],
    ['81.0.0.0/8', cc('ES')],
    ['5.5.5.0/24', cc('xyz')], // malformed code: must be ignored
    ['10.0.0.0/8', cc('ZZ')], // DB-IP marks reserved space as ZZ
    ['2a00:1450::/32', cc('IE')],
  ], 'DBIP-Country-Lite'),
  'geoip-asn-test.mmdb': buildMmdb([
    ['1.1.1.0/24', as(13335, 'Cloudflare, Inc.')],
    ['8.8.8.0/24', as(15169, 'Google LLC')],
    ['2a00:1450::/32', as(15169, 'Google LLC')],
  ], 'DBIP-ASN-Lite'),
};

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const check = process.argv.includes('--check');
  let bad = 0;
  for (const [name, buf] of Object.entries(FIXTURES)) {
    const p = join(OUT, name);
    if (check) {
      let cur = null;
      try { cur = readFileSync(p); } catch { /* missing */ }
      if (!cur || !cur.equals(buf)) { console.error(`${name} is out of date: run node scripts/geoip-fixture.mjs`); bad++; }
    } else {
      writeFileSync(p, buf);
      console.log(`wrote ${p} (${buf.length} bytes)`);
    }
  }
  process.exit(bad ? 1 : 0);
}
