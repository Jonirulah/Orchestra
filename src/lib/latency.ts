// Latency badge of SSH panes. Pure module (no Svelte or Tauri): tested with node --test.
// It measures the TCP CONNECT TIME to the SSH port (network latency), not the typing delay. See docs/SECURITY.md.
import type { Host, Pane } from './model.ts';

/** Default values (the same as `DEFAULTS` in settings.ts; a test watches it). The functions receive the settings as a parameter. */
export interface LatencyOpts {
  /** Samples kept per pane. */
  samples: number;
  /** Below, green; from here, amber (ms). */
  warnMs: number;
  /** Above, red (ms). */
  badMs: number;
  /** Consecutive failures to turn red. */
  failsBad: number;
  /** "42 ms" or just "42". */
  showUnit: boolean;
}
export const DEFAULT_LATENCY: LatencyOpts = { samples: 30, warnMs: 80, badMs: 200, failsBad: 3, showUnit: true };
export const MAX_TARGETS = 32;
export const INTERVAL_RANGE = [2, 60] as const;
export const DEFAULT_INTERVAL = 5;

/** Extracts the options from the settings. */
export function latencyOptsOf(s: {
  latencySamples: number; latencyWarnMs: number; latencyBadMs: number; latencyFailsBad: number; latencyShowUnit: boolean;
}): LatencyOpts {
  return { samples: s.latencySamples, warnMs: s.latencyWarnMs, badMs: s.latencyBadMs, failsBad: s.latencyFailsBad, showUnit: s.latencyShowUnit };
}

/** `null` = the measurement failed (timeout / unreachable). */
export type Sample = number | null;
export type Level = 'none' | 'ok' | 'warn' | 'bad';

export interface Stats {
  n: number;
  last: number | null;
  min: number | null;
  avg: number | null;
  max: number | null;
  /** % of failed samples in the window (0..100, integer). */
  lossPct: number;
  /** Consecutive failures at the end of the window. */
  consecFail: number;
}

/** Seconds between measurements: 2..60, integers; anything invalid falls back to 5. */
export function clampLatencyInterval(v: unknown): number {
  if (typeof v !== 'number' || !Number.isFinite(v)) return DEFAULT_INTERVAL;
  return Math.min(INTERVAL_RANGE[1], Math.max(INTERVAL_RANGE[0], Math.round(v)));
}

/** Returns a new ring with the sample added (max `cap`). A non-finite or negative value counts as a failure. */
export function pushSample(buf: readonly Sample[], ms: unknown, cap = DEFAULT_LATENCY.samples): Sample[] {
  const s: Sample = typeof ms === 'number' && Number.isFinite(ms) && ms >= 0 ? ms : null;
  const out = [...buf, s];
  return out.length > cap ? out.slice(out.length - cap) : out;
}

export function statsOf(buf: readonly Sample[], window = Infinity): Stats {
  if (buf.length > window) buf = buf.slice(buf.length - Math.max(1, Math.floor(window)));
  const n = buf.length;
  const ok = buf.filter((x): x is number => x !== null);
  let consecFail = 0;
  for (let i = n - 1; i >= 0 && buf[i] === null; i--) consecFail++;
  return {
    n,
    last: n ? buf[n - 1] : null,
    min: ok.length ? Math.min(...ok) : null,
    avg: ok.length ? ok.reduce((a, b) => a + b, 0) / ok.length : null,
    max: ok.length ? Math.max(...ok) : null,
    lossPct: n ? Math.round(((n - ok.length) / n) * 100) : 0,
    consecFail,
  };
}

/** Badge color: green below `warnMs`, amber up to `badMs`, red above or with `failsBad` consecutive failures. A single failure = amber. `badMs <= warnMs` is corrected to warn + 1. */
export function levelOf(st: Pick<Stats, 'n' | 'last' | 'consecFail'>, o: Pick<LatencyOpts, 'warnMs' | 'badMs' | 'failsBad'> = DEFAULT_LATENCY): Level {
  if (!st.n) return 'none';
  if (st.consecFail >= Math.max(1, o.failsBad)) return 'bad';
  if (st.last === null) return 'warn';
  const bad = o.badMs > o.warnMs ? o.badMs : o.warnMs + 1;
  if (st.last < o.warnMs) return 'ok';
  return st.last <= bad ? 'warn' : 'bad';
}

/** "42 ms" (or "42" without unit), "<1 ms", "1.2 s" or "—" (no data). */
export function fmtMs(ms: number | null | undefined, unit = true): string {
  if (ms === null || ms === undefined || !Number.isFinite(ms) || ms < 0) return '—';
  if (ms < 1) return unit ? '<1 ms' : '<1';
  if (!unit) return String(Math.round(ms));
  if (ms >= 1000) return `${(ms / 1000).toFixed(1)} s`;
  return `${Math.round(ms)} ms`;
}

// ---------- which pane is measured and against which address ----------

export interface CfgEntry { alias: string; hostname?: string; port?: number; proxyJump?: string; proxyCommand?: string }
export type LatencyTarget =
  | { kind: 'measure'; host: string; port: number }
  /** Reached through ProxyJump / ProxyCommand: not measured (TCP to the first hop says nothing about the destination). */
  | { kind: 'jump' }
  | { kind: 'none' };

/** Same rules as `net::valid_host` in Rust. */
export function validHost(h: string): boolean {
  return h.length > 0 && h.length <= 255 && !/[\s\u0000-\u001f\u007f/@]/.test(h);
}

const NONE: LatencyTarget = { kind: 'none' };
const JUMP: LatencyTarget = { kind: 'jump' };
const via = (c?: CfgEntry) => !!(c?.proxyJump?.trim() || c?.proxyCommand?.trim());

/** Address behind a host name or ~/.ssh/config alias (HostName, Port; ProxyJump / ProxyCommand = jump). Also used by
 *  the sidebar's country flags (geoflag.ts), so both features agree on which address a host is. */
export function resolveSshTarget(name: string, explicitPort: number | undefined, cfg: readonly CfgEntry[]): LatencyTarget {
  return resolve(name, explicitPort, cfg);
}

function resolve(name: string, explicitPort: number | undefined, cfg: readonly CfgEntry[]): LatencyTarget {
  const key = name.replace(/^\[(.*)\]$/, '$1');
  const c = cfg.find((x) => x.alias.toLowerCase() === key.toLowerCase());
  if (via(c)) return JUMP;
  const host = (c?.hostname || key).replace(/^\[(.*)\]$/, '$1');
  const port = explicitPort ?? c?.port ?? 22;
  if (!validHost(host) || !Number.isInteger(port) || port < 1 || port > 65535) return NONE;
  return { kind: 'measure', host, port };
}

/**
 * Address measured for a pane. It comes from what the app already knows: the saved host (`pane.ref`), the
 * ~/.ssh/config alias (`cfg:alias`) or, in quick connect, the ssh arguments. Nothing is ever read from the terminal.
 */
export function latencyTarget(pane: Pick<Pane, 'kind' | 'ref' | 'spec'>, hosts: readonly Host[], cfg: readonly CfgEntry[]): LatencyTarget {
  if (pane.kind !== 'ssh') return NONE;
  const ref = pane.ref;
  if (ref?.startsWith('cfg:')) return resolve(ref.slice(4), undefined, cfg);
  if (ref) {
    const h = hosts.find((x) => x.id === ref);
    if (!h) return NONE;
    if (h.proxyJump?.trim()) return JUMP;
    return resolve(h.host, h.port, cfg);
  }
  // Quick connect (no ref): `ssh … [-p N] [-J x] user@host`. The others (e.g. "install key") aren't ssh.exe.
  if (pane.spec.program !== 'ssh') return NONE;
  const a = pane.spec.args;
  if (a.includes('-J')) return JUMP;
  const pi = a.indexOf('-p');
  const port = pi >= 0 ? Number(a[pi + 1]) : undefined;
  const last = a[a.length - 1];
  if (!last || last.startsWith('-')) return NONE;
  return resolve(last.slice(last.lastIndexOf('@') + 1), port, cfg);
}

export interface PingTarget { id: string; host: string; port: number }

/** An address once even if several panes point at it (`id` = "host:port"). MAX_TARGETS cap per call. */
export function dedupeTargets(list: readonly { host: string; port: number }[]): PingTarget[] {
  const seen = new Map<string, PingTarget>();
  for (const t of list) {
    const id = `${t.host.toLowerCase()}:${t.port}`;
    if (!seen.has(id) && seen.size < MAX_TARGETS) seen.set(id, { id, host: t.host, port: t.port });
  }
  return [...seen.values()];
}

export const targetId = (host: string, port: number) => `${host.toLowerCase()}:${port}`;
