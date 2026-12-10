import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  BACKOFF_MS, NET_CLASSES, TTL_OK_MS, asnLine, classifyIp, countryName, flagView, geoTargetOfCfg, geoTargetOfHost, geoWantOfCfg,
  geoWantOfHost, flagFile, isStale, namesToLookup, nextEntry, sidebarGeoWants, type GeoEntry, type GeoResult,
} from './geoflag.ts';
import { buildHostView, hostMatches } from './hostview.ts';
import { quickHostFor } from './quickhost.ts';
import type { Host } from './model.ts';
import { setLocale } from './i18n.ts';
import type { CfgEntry } from './latency.ts';

const cfg: CfgEntry[] = [
  { alias: 'prod', hostname: '203.0.113.7' },
  { alias: 'inner', hostname: '10.0.0.5', proxyJump: 'bastion' },
  { alias: 'viaprox', hostname: '10.1.1.1', proxyCommand: 'nc -x proxy:1080 %h %p' },
  { alias: 'noname' },
  { alias: 'Web', hostname: 'Web.Example.COM' },
];

test('geoTargetOfHost: what ssh is given (the backend asks ssh -G), case kept, ProxyJump -> nothing', () => {
  assert.equal(geoTargetOfHost({ host: '1.1.1.1' }, cfg), '1.1.1.1');
  assert.equal(geoTargetOfHost({ host: 'GitHub.com' }, cfg), 'GitHub.com', 'ssh Host patterns are case-sensitive');
  assert.equal(geoTargetOfHost({ host: ' [2001:db8::1] ' }, cfg), '[2001:db8::1]', 'as ssh gets it');
  assert.equal(geoTargetOfHost({ host: 'prod' }, cfg), 'prod', 'an alias goes as is: Host patterns match the typed name');
  assert.equal(geoTargetOfHost({ host: 'Web' }, cfg), 'Web');
  assert.equal(geoTargetOfHost({ host: 'srv.example', user: 'admin' }, cfg), 'admin@srv.example', 'user@host, as when connecting');
  assert.equal(geoTargetOfHost({ host: 'srv.example', user: ' ' }, cfg), 'srv.example');
  assert.equal(geoTargetOfHost({ host: 'srv.example', user: '-oProxyCommand=x' }, cfg), null);
  assert.equal(geoTargetOfHost({ host: 'srv.example', user: 'a b' }, cfg), null);
  assert.equal(geoTargetOfHost({ host: 'WEB' }, [{ alias: 'web', proxyJump: 'b' }]), null, 'the alias pre-filter ignores case (it only ever skips)');
  assert.equal(geoTargetOfHost({ host: 'noname' }, cfg), 'noname');
  assert.equal(geoTargetOfHost({ host: 'x.example.com', proxyJump: 'none' }, cfg), null, 'the vault ProxyJump field: any value');
  assert.equal(geoTargetOfHost({ host: 'nojump' }, [{ alias: 'nojump', proxyJump: 'none' }]), 'nojump', 'ssh_config "none" = no jump');
  assert.equal(geoTargetOfHost({ host: 'x.example.com', proxyJump: 'bastion' }, cfg), null);
  assert.equal(geoTargetOfHost({ host: 'x.example.com', proxyJump: '  ' }, cfg), 'x.example.com', 'blank ProxyJump = none');
  assert.equal(geoTargetOfHost({ host: 'inner' }, cfg), null, 'alias with ProxyJump');
  assert.equal(geoTargetOfHost({ host: 'viaprox' }, cfg), null, 'alias with ProxyCommand');
  assert.equal(geoTargetOfHost({ host: '' }, cfg), null);
  assert.equal(geoTargetOfHost({ host: 'a b' }, cfg), null);
});

test('geoTargetOfCfg: the "From ~/.ssh/config" list', () => {
  assert.equal(geoTargetOfCfg({ alias: 'prod' }, cfg), 'prod');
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

test('geoWantOf*: rev changes when the host or its ~/.ssh/config entry is edited', () => {
  const h = { id: '1', name: 'p', tags: [], host: 'prod', authMethod: 'agent', agentAccess: 'none' } as unknown as Host;
  const a = geoWantOfHost(h, cfg);
  assert.equal(a.name, 'prod');
  assert.equal(geoWantOfHost({ ...h }, cfg).rev, a.rev);
  assert.notEqual(geoWantOfHost({ ...h, user: 'root' }, cfg).rev, a.rev);
  assert.notEqual(geoWantOfHost(h, [{ alias: 'prod', hostname: '198.51.100.1' }]).rev, a.rev, 'alias edited');
  assert.deepEqual(geoWantOfHost({ ...h, proxyJump: 'b' }, cfg), { name: null, rev: '' });
  assert.equal(geoWantOfCfg({ alias: 'prod' }, cfg).name, 'prod');
});

// ---------- which rows want a lookup (the sidebar's SSH section) ----------

const H = (id: string, host: string, group?: string, extra: Partial<Host> = {}): Host =>
  ({ id, name: id, tags: [], host, authMethod: 'agent', agentAccess: 'none', ...(group ? { group } : {}), ...extra });
const SAVED = [H('top', '1.1.1.1'), H('lab', '1.0.0.1', 'lab'), H('deep', '9.9.9.9', 'lab/deep'), H('deeper', '8.8.8.8', 'lab/deep/x'),
  H('jumpy', '8.8.4.4', 'lab', { proxyJump: 'bastion' })];
/** The rows Sidebar.svelte paints with these folders folded and this filter text (the same calls it makes). */
const rowsOf = (collapsed: string[], q = '', quick: Host[] = []) => ({
  quick: quick.filter((h) => hostMatches(h, q)),
  folders: buildHostView(SAVED, { sort: 'manual', folders: [], collapsed, text: q }),
  cfgRows: cfg.filter((c) => !q || c.alias.toLowerCase().includes(q)),
});
const wanted = (r: ReturnType<typeof sidebarGeoWants>) => [...r.hosts].filter(([, w]) => w.name).map(([id]) => id).sort();

test('sidebarGeoWants: every painted host row, nothing for a folded folder at any depth', () => {
  assert.deepEqual(wanted(sidebarGeoWants(rowsOf([]), cfg)), ['deep', 'deeper', 'lab', 'top']);
  assert.equal(sidebarGeoWants(rowsOf([]), cfg).hosts.get('jumpy')?.name, null, 'painted, but its own ProxyJump: no name');
  assert.deepEqual(wanted(sidebarGeoWants(rowsOf(['lab/deep']), cfg)), ['lab', 'top'], 'nested folder folded: it and its subfolders');
  assert.deepEqual(wanted(sidebarGeoWants(rowsOf(['lab/deep/x']), cfg)), ['deep', 'lab', 'top'], 'deepest folder folded');
  assert.deepEqual(wanted(sidebarGeoWants(rowsOf(['lab']), cfg)), ['top'], 'top folder folded: everything under it');
  assert.ok(!sidebarGeoWants(rowsOf(['lab']), cfg).hosts.has('deep'), 'not even an entry for a row that is not painted');
  // The filter opens every folder (its results are shown): a match inside a folded folder is painted, the rest is not.
  assert.deepEqual(wanted(sidebarGeoWants(rowsOf(['lab'], '9.9.9'), cfg)), ['deep']);
});

test('sidebarGeoWants: quick connections follow the saved-host rules; config rows by alias; null = nothing', () => {
  const qa = quickHostFor('root@1.2.3.4:2222', [], () => 'q-a')!.host;
  const qj = quickHostFor('inner', [], () => 'q-j')!.host; // an alias whose config entry has a ProxyJump
  const all = sidebarGeoWants(rowsOf([], '', [qa, qj]), cfg);
  assert.equal(all.hosts.get('q-a')?.name, 'root@1.2.3.4', 'what ssh is given, as for a saved host (the port plays no part)');
  assert.equal(all.hosts.get('q-j')?.name, null, 'behind its alias\'s ProxyJump: no lookup');
  assert.equal(sidebarGeoWants(rowsOf([], '', [{ ...qa, proxyJump: 'b' }]), cfg).hosts.get('q-a')?.name, null, 'its own ProxyJump');
  assert.ok(!sidebarGeoWants(rowsOf([], '9.9.9', [qa]), cfg).hosts.has('q-a'), 'hidden by the filter');
  assert.deepEqual([...all.cfg.keys()], cfg.map((c) => c.alias));
  assert.equal(all.cfg.get('inner')?.name, null);
  assert.equal(all.cfg.get('prod')?.name, 'prod');
  const off = sidebarGeoWants(null, cfg);
  assert.equal(off.hosts.size + off.cfg.size, 0, 'setting off or section not open: nothing at all');
});

const res = (p: Partial<GeoResult>): GeoResult => ({ name: 'n', ip: null, country: null, asn: null, org: null, error: null, ...p });

const MIN = 60_000;

test('nextEntry: keeps only well-formed fields; a day for an address', () => {
  assert.deepEqual(nextEntry(undefined, res({ ip: '1.1.1.1', country: 'AU', asn: 13335, org: 'Cloudflare, Inc.' }), 5),
    { at: 5, due: 5 + TTL_OK_MS, ip: '1.1.1.1', country: 'AU', asn: 13335, org: 'Cloudflare, Inc.' });
  assert.deepEqual(nextEntry(undefined, res({ ip: '1.1.1.1', country: 'zz1', asn: 0 }), 5), { at: 5, due: 5 + TTL_OK_MS, ip: '1.1.1.1' });
  assert.deepEqual(nextEntry(undefined, res({ ip: '1.1.1.1', error: 'timeout' }), 7), { at: 7, due: 7 + 15 * MIN, failed: true, fails: 1 });
});

test('nextEntry: failures back off 15 min, 1 h, 6 h, then a day at most', () => {
  assert.deepEqual(BACKOFF_MS, [15 * MIN, 60 * MIN, 360 * MIN, 1440 * MIN]);
  let e: GeoEntry | undefined;
  const waits: number[] = [];
  for (let i = 0, now = 0; i < 6; i++) {
    e = nextEntry(e, res({ error: 'unresolved' }), now);
    waits.push((e.due - now) / MIN);
    now = e.due;
  }
  assert.deepEqual(waits, [15, 60, 360, 1440, 1440, 1440]);
  assert.equal(e!.failed, true);
  // A success resets it.
  e = nextEntry(e, res({ ip: '1.1.1.1' }), 0);
  assert.equal(e.fails, undefined);
  assert.equal(nextEntry(e, null, 0).due, 15 * MIN);
});

test('nextEntry: a transient failure on refresh keeps the good entry and only brings the retry forward', () => {
  const good = nextEntry(undefined, res({ ip: '8.8.8.8', country: 'US', asn: 15169 }), 0);
  const now = TTL_OK_MS;
  for (const r of [null, res({ error: 'timeout' }), res({ error: 'unresolved' })]) {
    const e = nextEntry(good, r, now);
    assert.equal(e.ip, '8.8.8.8');
    assert.equal(e.country, 'US');
    assert.equal(e.failed, undefined);
    assert.equal(e.due, now + 15 * MIN, 'retried sooner than a day');
    assert.equal(flagView(e, 'en')?.kind, 'flag', 'still shown');
    assert.equal(nextEntry(e, r, e.due).due, e.due + 60 * MIN, 'and backs off');
  }
  // Behind a jump / skipped now (the config changed): the old address is not the destination any more.
  for (const err of ['jump', 'skipped', 'invalid']) {
    const e = nextEntry(good, res({ error: err }), now);
    assert.equal(e.failed, true, err);
    assert.equal(e.ip, undefined, err);
    assert.equal(e.due, now + 15 * MIN, `${err}: no DNS involved, re-checked at a fixed pace`);
    assert.equal(nextEntry(e, res({ error: err }), e.due).due, e.due + 15 * MIN, err);
  }
});

test('isStale: due time, clock going back = stale', () => {
  const now = 1_000_000_000;
  assert.equal(isStale(undefined, now), true);
  assert.equal(isStale({ at: now - 5, due: now + 1, ip: '1.1.1.1' }, now), false);
  assert.equal(isStale({ at: now - 5, due: now, ip: '1.1.1.1' }, now), true);
  assert.equal(isStale({ at: now + 60_000, due: now + TTL_OK_MS, ip: '1.1.1.1' }, now), true);
});

test('namesToLookup: unique, skips fresh ones, nulls ignored, batched', () => {
  const now = 10 * TTL_OK_MS;
  const cache = new Map<string, GeoEntry>([['fresh', { at: now - 1000, due: now + 1000, ip: '1.1.1.1' }], ['old', { at: 0, due: 0, ip: '1.1.1.1' }]]);
  const get = (n: string) => cache.get(n);
  assert.deepEqual(namesToLookup(['a', null, 'a', 'fresh', 'old', 'b'], get, now), [['a', 'old', 'b']]);
  assert.deepEqual(namesToLookup([], get, now), []);
  const many = Array.from({ length: 130 }, (_, i) => `h${i}`);
  const b = namesToLookup(many, () => undefined, now);
  assert.deepEqual(b.map((x) => x.length), [64, 64, 2]);
  assert.equal(b.flat().join(), many.join());
});

test('flagView: flag with localised country, ASN line and IP', () => {
  setLocale('en');
  const v = flagView({ at: 0, due: 0, ip: '1.1.1.1', country: 'AU', asn: 13335, org: 'Cloudflare, Inc.' }, 'en');
  assert.deepEqual(v, { kind: 'flag', code: 'AU', tip: 'Australia\nAS13335 · Cloudflare, Inc.\n1.1.1.1' });
  const es = flagView({ at: 0, due: 0, ip: '81.2.3.4', country: 'ES' }, 'es');
  assert.deepEqual(es, { kind: 'flag', code: 'ES', tip: 'España\n81.2.3.4' }, 'no ASN line without ASN');
  assert.equal(flagView({ at: 0, due: 0, ip: '8.8.8.8', country: 'US', asn: 15169 }, 'en')?.tip, 'United States\nAS15169\n8.8.8.8');
});

test('flagView: private / Tailscale / loopback never get a flag, even if the database had a country', () => {
  setLocale('en');
  for (const [ip, cls] of [['192.168.1.10', 'lan'], ['100.101.102.103', 'cgnat'], ['fd7a:115c:a1e0::1', 'tailscale'], ['127.0.0.1', 'loopback'],
    ['fe80::1', 'linklocal'], ['192.0.2.1', 'reserved']] as const) {
    const v = flagView({ at: 0, due: 0, ip, country: 'US', asn: 1 }, 'en');
    assert.equal(v?.kind, 'net', ip);
    assert.equal(v?.kind === 'net' && v.cls, cls, ip);
    assert.ok(v?.tip.endsWith(`\n${ip}`), v?.tip);
    assert.ok(!v?.tip.startsWith('sidebar.'), `translated: ${v?.tip}`);
  }
  assert.match(flagView({ at: 0, due: 0, ip: '100.64.0.1' }, 'en')!.tip, /Tailscale/);
});

test('flagView: nothing for failures, missing entries and public addresses without country', () => {
  assert.equal(flagView(undefined, 'en'), null);
  assert.equal(flagView({ at: 0, due: 0, failed: true }, 'en'), null);
  assert.equal(flagView({ at: 0, due: 0, ip: '9.9.9.9' }, 'en'), null);
  assert.equal(flagView({ at: 0, due: 0, ip: '9.9.9.9', asn: 19281, org: 'Quad9' }, 'en'), null);
});

test('every network class has its text in both languages', () => {
  for (const loc of ['en', 'es'] as const) {
    setLocale(loc);
    for (const cls of NET_CLASSES) {
      const ip = { lan: '10.0.0.1', cgnat: '100.64.0.1', tailscale: 'fd7a:115c:a1e0::1', loopback: '127.0.0.1', linklocal: '169.254.0.1', reserved: '192.0.2.1' }[cls];
      const v = flagView({ at: 0, due: 0, ip }, loc);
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
