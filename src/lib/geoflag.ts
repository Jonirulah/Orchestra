// Country flag (+ network in the tooltip) next to each SSH host in the sidebar. Pure module (no Svelte or Tauri):
// tested with node --test. The lookup is done by src-tauri/src/geoip.rs (`ssh -G` for the route, system resolver,
// embedded DB-IP Lite databases); this decides WHICH target is asked for, how the returned address is classified, what
// is shown and when an entry is due again. The cache itself: geocache.ts. See docs/SECURITY.md.
import type { Host } from './model.ts';
import { validHost, type CfgEntry } from './latency.ts';
import { tk } from './i18n.ts';

// ---------- which name ----------

const cfgOf = (name: string, cfg: readonly CfgEntry[]) => cfg.find((c) => c.alias.toLowerCase() === name.toLowerCase());
const viaProxy = (c?: Pick<CfgEntry, 'proxyJump' | 'proxyCommand'>) =>
  [c?.proxyJump, c?.proxyCommand].some((v) => !!v?.trim() && v.trim().toLowerCase() !== 'none');

/**
 * Target to ask the backend about for a saved host: what Orchestra passes to ssh when connecting (`user@host` or
 * `host`, the host AS TYPED: an address, a host name or a ~/.ssh/config alias). The case is kept, because ssh's Host
 * patterns are case-sensitive. The backend asks `ssh -G` how ssh would reach it. `null` when the saved host has its own
 * ProxyJump, when its alias has a ProxyJump / ProxyCommand (the local resolver says nothing about the real destination)
 * or when it is not a valid host. Also the cache key.
 */
export function geoTargetOfHost(h: Pick<Host, 'host' | 'proxyJump'> & Partial<Pick<Host, 'user'>>, cfg: readonly CfgEntry[]): string | null {
  if (h.proxyJump?.trim()) return null;
  const host = h.host.trim();
  const user = h.user?.trim() ?? '';
  if (!validHost(host) || viaProxy(cfgOf(host.replace(/^\[(.*)\]$/, '$1'), cfg))) return null;
  if (user && (user.startsWith('-') || /[\s\u0000-\u001f\u007f]/.test(user))) return null;
  return user ? `${user}@${host}` : host;
}

/** Same for an alias of the "From ~/.ssh/config" list. */
export function geoTargetOfCfg(c: Pick<CfgEntry, 'alias'>, cfg: readonly CfgEntry[]): string | null {
  return geoTargetOfHost({ host: c.alias }, cfg);
}

/** A name the sidebar wants, with `rev` = what it comes from (the saved host and its ~/.ssh/config entry). When `rev`
 *  changes (the host or its alias was edited) a failed name is retried at once instead of waiting for its backoff. */
export interface GeoWant { name: string | null; rev: string }

export function geoWantOfHost(h: Host, cfg: readonly CfgEntry[]): GeoWant {
  const name = geoTargetOfHost(h, cfg);
  return { name, rev: name === null ? '' : JSON.stringify([h, cfgOf(h.host.trim(), cfg) ?? null]) };
}

export function geoWantOfCfg(c: CfgEntry, cfg: readonly CfgEntry[]): GeoWant {
  const name = geoTargetOfCfg(c, cfg);
  return { name, rev: name === null ? '' : JSON.stringify(c) };
}

/** The host rows the sidebar's SSH section paints right now (Sidebar.svelte), each list already trimmed by the filter. */
export interface SidebarHostRows {
  /** Unsaved quick connections (quickhost.ts). */
  quick: readonly Host[];
  /** The folder view (hostview.ts `buildHostView`): a folded folder's hosts are not painted; folders under a folded one are
   *  not in it at all. */
  folders: readonly { hosts: readonly Host[]; collapsed: boolean }[];
  /** The "From ~/.ssh/config" rows. */
  cfgRows: readonly CfgEntry[];
}

/**
 * What the sidebar wants looked up: one entry per painted host row (saved and quick hosts by id, config aliases by alias),
 * none for a row that isn't painted. `rows` null = nothing painted (setting off, SSH section hidden or folded).
 */
export function sidebarGeoWants(rows: SidebarHostRows | null, cfg: readonly CfgEntry[]): { hosts: Map<string, GeoWant>; cfg: Map<string, GeoWant> } {
  const hosts = new Map<string, GeoWant>();
  const aliases = new Map<string, GeoWant>();
  if (!rows) return { hosts, cfg: aliases };
  for (const h of rows.quick) hosts.set(h.id, geoWantOfHost(h, cfg));
  for (const f of rows.folders) if (!f.collapsed) for (const h of f.hosts) hosts.set(h.id, geoWantOfHost(h, cfg));
  for (const c of rows.cfgRows) aliases.set(c.alias, geoWantOfCfg(c, cfg));
  return { hosts, cfg: aliases };
}

// ---------- address classes ----------

/** `public` = may have a country; the rest never get a flag. `cgnat` = 100.64.0.0/10 (Tailscale's IPv4 range). */
export type IpClass = 'public' | 'lan' | 'cgnat' | 'tailscale' | 'loopback' | 'linklocal' | 'reserved';
export const NET_CLASSES: readonly Exclude<IpClass, 'public'>[] = ['lan', 'cgnat', 'tailscale', 'loopback', 'linklocal', 'reserved'];

function parseV4(s: string): number | null {
  const m = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(s);
  if (!m) return null;
  const o = m.slice(1).map(Number);
  if (o.some((x) => x > 255)) return null;
  return ((o[0] << 24) >>> 0) + (o[1] << 16) + (o[2] << 8) + o[3];
}

function parseV6(s: string): bigint | null {
  s = s.replace(/^\[(.*)\]$/, '$1').replace(/%.*$/, '');
  if (!/^[0-9a-fA-F:.]+$/.test(s) || !s.includes(':')) return null;
  // Embedded IPv4 at the end (::ffff:1.2.3.4).
  let tailV4: number | null = null;
  const lastColon = s.lastIndexOf(':');
  if (s.slice(lastColon + 1).includes('.')) {
    tailV4 = parseV4(s.slice(lastColon + 1));
    if (tailV4 === null) return null;
    s = `${s.slice(0, lastColon + 1)}${(tailV4 >>> 16).toString(16)}:${(tailV4 & 0xffff).toString(16)}`;
  }
  const parts = s.split('::');
  if (parts.length > 2) return null;
  const head = parts[0] ? parts[0].split(':') : [];
  const tail = parts.length === 2 && parts[1] ? parts[1].split(':') : [];
  const fill = parts.length === 2 ? 8 - head.length - tail.length : 0;
  if (fill < (parts.length === 2 ? 1 : 0) || (parts.length === 1 && head.length !== 8)) return null;
  const groups = [...head, ...Array(fill).fill('0'), ...tail];
  if (groups.length !== 8 || groups.some((g) => !/^[0-9a-fA-F]{1,4}$/.test(g))) return null;
  return groups.reduce((acc, g) => (acc << 16n) | BigInt(parseInt(g, 16)), 0n);
}

const v4in = (n: number, base: string, bits: number) => {
  const b = parseV4(base)!;
  return bits === 0 || (n >>> (32 - bits)) === (b >>> (32 - bits));
};
const v6in = (n: bigint, base: string, bits: number) => {
  const b = parseV6(base)!;
  const sh = BigInt(128 - bits);
  return (n >> sh) === (b >> sh);
};

function classifyV4(n: number): IpClass {
  if (v4in(n, '127.0.0.0', 8)) return 'loopback';
  if (v4in(n, '10.0.0.0', 8) || v4in(n, '172.16.0.0', 12) || v4in(n, '192.168.0.0', 16)) return 'lan';
  if (v4in(n, '100.64.0.0', 10)) return 'cgnat';
  if (v4in(n, '169.254.0.0', 16)) return 'linklocal';
  if (
    v4in(n, '0.0.0.0', 8) || v4in(n, '192.0.0.0', 24) || v4in(n, '192.0.2.0', 24) || v4in(n, '198.18.0.0', 15)
    || v4in(n, '198.51.100.0', 24) || v4in(n, '203.0.113.0', 24) || v4in(n, '224.0.0.0', 4) || v4in(n, '240.0.0.0', 4)
  ) return 'reserved';
  return 'public';
}

/** Class of an address as returned by the backend (IPv4, IPv6, bracketed or with a zone). Unparseable = reserved. */
export function classifyIp(ip: string): IpClass {
  const v4 = parseV4(ip.trim());
  if (v4 !== null) return classifyV4(v4);
  const n = parseV6(ip.trim());
  if (n === null) return 'reserved';
  if (n === 1n) return 'loopback';
  if (n === 0n) return 'reserved';
  // IPv4-mapped (::ffff:0:0/96) and NAT64 (64:ff9b::/96): the class of the embedded IPv4.
  if (v6in(n, '::ffff:0:0', 96) || v6in(n, '64:ff9b::', 96)) return classifyV4(Number(n & 0xffffffffn));
  if (v6in(n, 'fd7a:115c:a1e0::', 48)) return 'tailscale';
  if (v6in(n, 'fc00::', 7) || v6in(n, 'fec0::', 10)) return 'lan';
  if (v6in(n, 'fe80::', 10)) return 'linklocal';
  if (v6in(n, '2001:db8::', 32) || v6in(n, 'ff00::', 8) || v6in(n, '100::', 64) || v6in(n, '::', 96)) return 'reserved';
  return 'public';
}

// ---------- cache ----------

/** What the backend says about a name (geoip.rs `GeoResult`). */
export interface GeoResult { name: string; ip: string | null; country: string | null; asn: number | null; org: string | null; error: string | null }

export interface GeoEntry {
  /** When the data in it was looked up (ms). */
  at: number;
  /** When it is looked up again (ms). */
  due: number;
  ip?: string;
  country?: string;
  asn?: number;
  org?: string;
  /** No address (unresolvable, behind a jump, skipped…): shown as nothing. */
  failed?: boolean;
  /** Failed lookups in a row (backoff); a good entry whose refresh failed keeps its data and counts them too. */
  fails?: number;
}

/** A found address is good for a day. */
export const TTL_OK_MS = 24 * 3600_000;
/** Failed lookups wait longer each time: a name that doesn't resolve is not sent to the DNS server every few minutes. */
export const BACKOFF_MS = [15 * 60_000, 3600_000, 6 * 3600_000, 24 * 3600_000] as const;
/** Errors decided by the ssh config or the name itself, not the network (geoip.rs): re-checked at a fixed pace (no DNS). */
const LOCAL_ERRORS = new Set(['jump', 'skipped', 'invalid']);

export function backoffMs(fails: number): number {
  return BACKOFF_MS[Math.min(Math.max(fails, 1), BACKOFF_MS.length) - 1];
}

/**
 * The entry after a lookup. `r` = the backend's answer for the name, or null when the call failed or left it out.
 * A network failure (timeout, unresolved, call error) on a name that had an address keeps that address and only
 * brings the next try forward; a name now behind a jump or skipped by the config drops it.
 */
export function nextEntry(prev: GeoEntry | undefined, r: GeoResult | null, now: number): GeoEntry {
  if (r && r.ip && !r.error) {
    const e: GeoEntry = { at: now, due: now + TTL_OK_MS, ip: r.ip };
    if (r.country && /^[A-Z]{2}$/.test(r.country)) e.country = r.country;
    if (typeof r.asn === 'number' && r.asn > 0) e.asn = r.asn;
    if (r.org) e.org = r.org;
    return e;
  }
  if (r?.error && LOCAL_ERRORS.has(r.error)) return { at: now, due: now + BACKOFF_MS[0], failed: true };
  const fails = (prev?.fails ?? 0) + 1;
  const due = now + backoffMs(fails);
  if (prev?.ip && !prev.failed) return { ...prev, due, fails };
  return { at: now, due, failed: true, fails };
}

/** Whether a name must be (re)looked up now. A clock that went back (`at` in the future) counts as due. */
export function isStale(e: GeoEntry | undefined, now: number): boolean {
  return !e || now >= e.due || e.at > now;
}

/** Names to ask the backend for: unique and due; in batches of `batch` (geoip.rs MAX_NAMES). */
export function namesToLookup(
  wanted: Iterable<string | null>, get: (name: string) => GeoEntry | undefined, now: number, batch = 64,
): string[][] {
  const out: string[] = [];
  const seen = new Set<string>();
  for (const n of wanted) {
    if (!n || seen.has(n)) continue;
    seen.add(n);
    if (isStale(get(n), now)) out.push(n);
  }
  const batches: string[][] = [];
  for (let i = 0; i < out.length; i += batch) batches.push(out.slice(i, i + batch));
  return batches;
}

// ---------- what is shown ----------

/** File of a country's flag in country-flag-icons/3x2 ("ES.svg"); null for anything that isn't an ISO code ("ZZ" = reserved). */
export function flagFile(code: string): string | null {
  return /^[A-Z]{2}$/.test(code) && code !== 'ZZ' ? `${code}.svg` : null;
}

export type FlagView =
  | { kind: 'flag'; code: string; tip: string }
  | { kind: 'net'; cls: Exclude<IpClass, 'public'>; tip: string };

/** Localised country name ("España" for ES in Spanish); the code itself if the runtime has no name for it. */
export function countryName(code: string, locale: string): string {
  try {
    return new Intl.DisplayNames([locale], { type: 'region' }).of(code) ?? code;
  } catch {
    return code;
  }
}

/** "AS13335 · Cloudflare, Inc." (or just "AS13335"); '' without ASN. */
export function asnLine(e: Pick<GeoEntry, 'asn' | 'org'>): string {
  if (!e.asn) return '';
  return e.org ? `AS${e.asn} · ${e.org}` : `AS${e.asn}`;
}

/**
 * Flag, neutral network mark or nothing. Private / Tailscale / loopback / link-local / reserved addresses never get a
 * flag, whatever the database says. A public address without a country (not in the database) shows nothing.
 */
export function flagView(e: GeoEntry | undefined, locale: string): FlagView | null {
  if (!e || e.failed || !e.ip) return null;
  const cls = classifyIp(e.ip);
  if (cls !== 'public') return { kind: 'net', cls, tip: [tk(`sidebar.ssh.geo.net.${cls}`), e.ip].join('\n') };
  if (!e.country) return null;
  const lines = [countryName(e.country, locale), asnLine(e), e.ip].filter(Boolean);
  return { kind: 'flag', code: e.country, tip: lines.join('\n') };
}
