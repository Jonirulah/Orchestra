import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  NET_CLASSES, TTL_FAIL_MS, TTL_OK_MS, asnLine, classifyIp, countryName, entryOf, flagView, geoTargetOfCfg, geoTargetOfHost,
  flagFile, isStale, namesToLookup, type GeoEntry, type GeoResult,
} from './geoflag.ts';
import { setLocale } from './i18n.ts';
import type { CfgEntry } from './latency.ts';

const cfg: CfgEntry[] = [
  { alias: 'prod', hostname: '203.0.113.7' },
  { alias: 'inner', hostname: '10.0.0.5', proxyJump: 'bastion' },
  { alias: 'viaprox', hostname: '10.1.1.1', proxyCommand: 'nc -x proxy:1080 %h %p' },
  { alias: 'noname' },
  { alias: 'Web', hostname: 'Web.Example.COM' },
];

test('geoTargetOfHost: plain address, alias -> HostName, ProxyJump -> nothing, lowercased', () => {
  assert.equal(geoTargetOfHost({ host: '1.1.1.1' }, cfg), '1.1.1.1');
  assert.equal(geoTargetOfHost({ host: 'GitHub.com' }, cfg), 'github.com');
  assert.equal(geoTargetOfHost({ host: '[2001:db8::1]' }, cfg), '2001:db8::1');
  assert.equal(geoTargetOfHost({ host: 'prod' }, cfg), '203.0.113.7', 'a vault host whose address is a ~/.ssh/config alias');
  assert.equal(geoTargetOfHost({ host: 'web' }, cfg), 'web.example.com', 'alias match is case-insensitive');
  assert.equal(geoTargetOfHost({ host: 'noname' }, cfg), 'noname', 'alias without HostName: the alias itself');
  assert.equal(geoTargetOfHost({ host: 'x.example.com', proxyJump: 'bastion' }, cfg), null);
  assert.equal(geoTargetOfHost({ host: 'x.example.com', proxyJump: '  ' }, cfg), 'x.example.com', 'blank ProxyJump = none');
  assert.equal(geoTargetOfHost({ host: 'inner' }, cfg), null, 'alias with ProxyJump');
  assert.equal(geoTargetOfHost({ host: 'viaprox' }, cfg), null, 'alias with ProxyCommand');
  assert.equal(geoTargetOfHost({ host: '' }, cfg), null);
  assert.equal(geoTargetOfHost({ host: 'a b' }, cfg), null);
});

test('geoTargetOfCfg: the "From ~/.ssh/config" list', () => {
  assert.equal(geoTargetOfCfg({ alias: 'prod' }, cfg), '203.0.113.7');
  assert.equal(geoTargetOfCfg({ alias: 'inner' }, cfg), null);
  assert.equal(geoTargetOfCfg({ alias: 'viaprox' }, cfg), null);
});

test('classifyIp: IPv4 ranges', () => {
  const cases: [string, string][] = [
    ['1.1.1.1', 'public'], ['8.8.8.8', 'public'], ['100.63.255.255', 'public'], ['100.128.0.0', 'public'], ['172.32.0.1', 'public'],
    ['11.0.0.1', 'public'], ['192.169.0.1', 'public'], ['223.255.255.255', 'public'],
    ['10.0.0.1', 'lan'], ['172.16.0.1', 'lan'], ['172.31.255.255', 'lan'], ['192.168.1.10', 'lan'],
    ['100.64.0.1', 'cgnat'], ['100.101.102.103', 'cgnat'], ['100.127.255.255', 'cgnat'],
    ['127.0.0.1', 'loopback'], ['127.255.0.9', 'loopback'],
    ['169.254.10.1', 'linklocal'],
    ['0.0.0.0', 'reserved'], ['0.1.2.3', 'reserved'], ['192.0.2.1', 'reserved'], ['198.51.100.9', 'reserved'], ['203.0.113.7', 'reserved'],
    ['198.18.0.1', 'reserved'], ['198.19.255.255', 'reserved'], ['224.0.0.1', 'reserved'], ['239.1.1.1', 'reserved'],
    ['240.0.0.1', 'reserved'], ['255.255.255.255', 'reserved'], ['192.0.0.8', 'reserved'],
  ];
  for (const [ip, cls] of cases) assert.equal(classifyIp(ip), cls, ip);
});

test('classifyIp: IPv6 ranges, mapped IPv4 and odd forms', () => {
  const cases: [string, string][] = [
    ['2606:4700:4700::1111', 'public'], ['2a00:1450:4003:80e::200e', 'public'], ['2001:4860:4860::8888', 'public'],
    ['::1', 'loopback'], ['::', 'reserved'],
    ['fe80::1', 'linklocal'], ['fe80::1%12', 'linklocal'], ['[fe80::abcd]', 'linklocal'], ['febf::1', 'linklocal'],
    ['fc00::1', 'lan'], ['fd12:3456::1', 'lan'], ['fec0::1', 'lan'],
    ['fd7a:115c:a1e0::1', 'tailscale'], ['fd7a:115c:a1e0:ab12:4843:cd96:6258:b240', 'tailscale'],
    ['fd7a:115c:a1e1::1', 'lan', ], // next /48: still ULA, not Tailscale
    ['2001:db8::1', 'reserved'], ['ff02::1', 'reserved'], ['100::1', 'reserved'],
    ['::ffff:192.168.1.10', 'lan'], ['::ffff:1.1.1.1', 'public'], ['::ffff:100.64.1.1', 'cgnat'], ['::ffff:7f00:1', 'loopback'],
    ['64:ff9b::808:808', 'public'], ['64:ff9b::a00:1', 'lan'],
    ['1:2:3:4:5:6:7:8', 'public'], ['2001:4860::', 'public'],
  ];
  for (const [ip, cls] of cases) assert.equal(classifyIp(ip), cls, ip);
  // Garbage is never "public" (never a flag).
  for (const bad of ['', 'x', '1.2.3', '256.1.1.1', '1::2::3', '12345::1', 'g::1', '1:2:3:4:5:6:7:8:9', '::ffff:1.2.3.999']) {
    assert.equal(classifyIp(bad), 'reserved', bad);
  }
});

const res = (p: Partial<GeoResult>): GeoResult => ({ name: 'n', ip: null, country: null, asn: null, org: null, error: null, ...p });

test('entryOf: keeps only well-formed fields; errors become a failure', () => {
  assert.deepEqual(entryOf(res({ ip: '1.1.1.1', country: 'AU', asn: 13335, org: 'Cloudflare, Inc.' }), 5),
    { at: 5, ip: '1.1.1.1', country: 'AU', asn: 13335, org: 'Cloudflare, Inc.' });
  assert.deepEqual(entryOf(res({ ip: '1.1.1.1', country: 'zz1', asn: 0 }), 5), { at: 5, ip: '1.1.1.1' });
  assert.deepEqual(entryOf(res({ error: 'unresolved' }), 7), { at: 7, failed: true });
  assert.deepEqual(entryOf(res({ ip: '1.1.1.1', error: 'timeout' }), 7), { at: 7, failed: true });
});

test('isStale: a day for found addresses, 10 minutes for failures, clock going back = stale', () => {
  const now = 1_000_000_000;
  assert.equal(isStale(undefined, now), true);
  assert.equal(isStale({ at: now - TTL_OK_MS + 1, ip: '1.1.1.1' }, now), false);
  assert.equal(isStale({ at: now - TTL_OK_MS, ip: '1.1.1.1' }, now), true);
  assert.equal(isStale({ at: now - TTL_FAIL_MS + 1, failed: true }, now), false);
  assert.equal(isStale({ at: now - TTL_FAIL_MS, failed: true }, now), true);
  assert.equal(isStale({ at: now + 60_000, ip: '1.1.1.1' }, now), true);
});

test('namesToLookup: unique, skips fresh and in-flight ones, nulls ignored, batched', () => {
  const now = 10 * TTL_OK_MS;
  const cache: Record<string, GeoEntry> = { fresh: { at: now - 1000, ip: '1.1.1.1' }, old: { at: 0, ip: '1.1.1.1' } };
  assert.deepEqual(namesToLookup(['a', null, 'a', 'fresh', 'old', 'busy', 'b'], cache, new Set(['busy']), now), [['a', 'old', 'b']]);
  assert.deepEqual(namesToLookup([], cache, new Set(), now), []);
  const many = Array.from({ length: 130 }, (_, i) => `h${i}`);
  const b = namesToLookup(many, {}, new Set(), now);
  assert.deepEqual(b.map((x) => x.length), [64, 64, 2]);
  assert.equal(b.flat().join(), many.join());
});

test('flagView: flag with localised country, ASN line and IP', () => {
  setLocale('en');
  const v = flagView({ at: 0, ip: '1.1.1.1', country: 'AU', asn: 13335, org: 'Cloudflare, Inc.' }, 'en');
  assert.deepEqual(v, { kind: 'flag', code: 'AU', tip: 'Australia\nAS13335 · Cloudflare, Inc.\n1.1.1.1' });
  const es = flagView({ at: 0, ip: '81.2.3.4', country: 'ES' }, 'es');
  assert.deepEqual(es, { kind: 'flag', code: 'ES', tip: 'España\n81.2.3.4' }, 'no ASN line without ASN');
  assert.equal(flagView({ at: 0, ip: '8.8.8.8', country: 'US', asn: 15169 }, 'en')?.tip, 'United States\nAS15169\n8.8.8.8');
});

test('flagView: private / Tailscale / loopback never get a flag, even if the database had a country', () => {
  setLocale('en');
  for (const [ip, cls] of [['192.168.1.10', 'lan'], ['100.101.102.103', 'cgnat'], ['fd7a:115c:a1e0::1', 'tailscale'], ['127.0.0.1', 'loopback'],
    ['fe80::1', 'linklocal'], ['192.0.2.1', 'reserved']] as const) {
    const v = flagView({ at: 0, ip, country: 'US', asn: 1 }, 'en');
    assert.equal(v?.kind, 'net', ip);
    assert.equal(v?.kind === 'net' && v.cls, cls, ip);
    assert.ok(v?.tip.endsWith(`\n${ip}`), v?.tip);
    assert.ok(!v?.tip.startsWith('sidebar.'), `translated: ${v?.tip}`);
  }
  assert.match(flagView({ at: 0, ip: '100.64.0.1' }, 'en')!.tip, /Tailscale/);
});

test('flagView: nothing for failures, missing entries and public addresses without country', () => {
  assert.equal(flagView(undefined, 'en'), null);
  assert.equal(flagView({ at: 0, failed: true }, 'en'), null);
  assert.equal(flagView({ at: 0, ip: '9.9.9.9' }, 'en'), null);
  assert.equal(flagView({ at: 0, ip: '9.9.9.9', asn: 19281, org: 'Quad9' }, 'en'), null);
});

test('every network class has its text in both languages', () => {
  for (const loc of ['en', 'es'] as const) {
    setLocale(loc);
    for (const cls of NET_CLASSES) {
      const ip = { lan: '10.0.0.1', cgnat: '100.64.0.1', tailscale: 'fd7a:115c:a1e0::1', loopback: '127.0.0.1', linklocal: '169.254.0.1', reserved: '192.0.2.1' }[cls];
      const v = flagView({ at: 0, ip }, loc);
      assert.equal(v?.kind === 'net' && v.cls, cls);
      assert.ok(!v!.tip.includes('sidebar.ssh'), `${loc}/${cls}: ${v!.tip}`);
    }
  }
  setLocale('en');
});

test('countryName and asnLine', () => {
  assert.equal(countryName('DE', 'en'), 'Germany');
  assert.equal(countryName('DE', 'es'), 'Alemania');
  assert.equal(countryName('QQ', 'en'), 'QQ', 'unknown codes come back as is');
  assert.equal(asnLine({}), '');
  assert.equal(asnLine({ asn: 3352 }), 'AS3352');
  assert.equal(asnLine({ asn: 3352, org: 'Telefonica de Espana' }), 'AS3352 · Telefonica de Espana');
});

test('flagFile: only real two-letter codes map to a flag file', () => {
  assert.equal(flagFile('ES'), 'ES.svg');
  assert.equal(flagFile('es'), null);
  assert.equal(flagFile('ZZ'), null);
  assert.equal(flagFile('E'), null);
  assert.equal(flagFile('../x'), null);
  assert.equal(flagFile('ESP'), null);
});
