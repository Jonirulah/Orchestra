// Status bar: pure helpers (formatting, item order and validation, levels, cutting by width).
// No Svelte or Tauri: tested with node --test. Doesn't import settings.ts (settings.ts imports this module).

/** Items that follow the focused pane of the active tab (they don't measure the machine). */
export const CONTEXT_IDS = ['pane', 'target', 'branch', 'latency', 'account', 'agentState'] as const;
export const ITEM_IDS = ['hostname', 'cpu', 'ram', 'gpu', 'vram', 'disk', 'net', 'uptime', 'agents', 'usage', ...CONTEXT_IDS] as const;
/** LOCAL machine metrics: with a focused SSH pane they aren't the server's (the help says so). */
export const LOCAL_METRIC_IDS = ['cpu', 'ram', 'gpu', 'vram', 'disk', 'net', 'uptime'] as const;
/** Need GPU data: hidden (no empty slot) on a machine without a GPU or a server without `nvidia-smi`. */
export const GPU_IDS = ['gpu', 'vram'] as const;
export type ItemId = (typeof ITEM_IDS)[number];
export const DEFAULT_ITEMS: readonly ItemId[] = ['hostname', 'cpu', 'ram', 'vram', 'net', 'uptime'];
/** Seconds between samples. */
export const INTERVAL_LIMITS = [1, 10] as const;
export const DEFAULT_INTERVAL = 2;
/** Seconds between lines of the SERVER metrics (separate SSH connection): 2–10, default 3. */
export const RM_INTERVAL_LIMITS = [2, 10] as const;
export const DEFAULT_RM_INTERVAL = 3;

/** What `metrics_sample` (Rust) returns. Rates in bytes/s; sizes in bytes. */
export interface Metrics {
  ready: boolean;
  cpu: number;
  ramUsed: number; ramTotal: number;
  swapUsed: number; swapTotal: number;
  diskRead: number; diskWrite: number;
  netIn: number; netOut: number;
  uptime: number;
  hostname: string;
  /** Main GPU; `null`/absent = no GPU data (GPU and VRAM items are hidden). */
  gpu?: GpuInfo | null;
}

/** GPU of the bar (`machine.rs` BarGpu / remote `nvidia-smi`). Bytes; `util` 0–100. `top`: processes using the most VRAM (local only). */
export interface GpuInfo {
  name: string;
  util: number;
  vramUsed: number;
  vramTotal?: number | null;
  top: { name: string; vram: number }[];
}

export const isContextItem = (id: ItemId): boolean => (CONTEXT_IDS as readonly string[]).includes(id);

export const isItemId = (v: unknown): v is ItemId => typeof v === 'string' && (ITEM_IDS as readonly string[]).includes(v);

/**
 * Valid item list: unknown and repeated ones are removed (the first one wins) and the order is kept.
 * Something that isn't a list falls back to the defaults; an empty list is valid (the user turned them all off).
 */
export function cleanItems(v: unknown): ItemId[] {
  if (!Array.isArray(v)) return [...DEFAULT_ITEMS];
  const out: ItemId[] = [];
  for (const x of v) if (isItemId(x) && !out.includes(x)) out.push(x);
  return out;
}

export function cleanInterval(v: unknown): number {
  if (typeof v !== 'number' || !Number.isFinite(v)) return DEFAULT_INTERVAL;
  return Math.min(INTERVAL_LIMITS[1], Math.max(INTERVAL_LIMITS[0], Math.round(v)));
}

export function cleanRmInterval(v: unknown): number {
  if (typeof v !== 'number' || !Number.isFinite(v)) return DEFAULT_RM_INTERVAL;
  return Math.min(RM_INTERVAL_LIMITS[1], Math.max(RM_INTERVAL_LIMITS[0], Math.round(v)));
}

/** Moves `id` one position (−1 = earlier, +1 = later). Out of range or absent: unchanged. */
export function moveItem(list: readonly ItemId[], id: ItemId, dir: -1 | 1): ItemId[] {
  const i = list.indexOf(id);
  const j = i + dir;
  const out = [...list];
  if (i < 0 || j < 0 || j >= out.length) return out;
  [out[i], out[j]] = [out[j], out[i]];
  return out;
}

/** Turns an item on (at the end) or off. */
export function toggleItem(list: readonly ItemId[], id: ItemId, on: boolean): ItemId[] {
  const has = list.includes(id);
  if (on) return has ? [...list] : [...list, id];
  return list.filter((x) => x !== id);
}

// ---------- formatting ----------

const UNITS = ['B', 'KB', 'MB', 'GB', 'TB'] as const;

/** "1.5 GB". Sizes (RAM). */
export function fmtBytes(n: number): string {
  if (!Number.isFinite(n) || n < 0) n = 0;
  let u = 0;
  while (n >= 1024 && u < UNITS.length - 1) { n /= 1024; u++; }
  return `${u === 0 ? Math.round(n) : n >= 100 ? Math.round(n) : n.toFixed(1)} ${UNITS[u]}`;
}

/**
 * Rate in bytes/s with a compact unit and fixed precision (fits a fixed-width slot): "0 B/s", "12 KB/s", "3.4 MB/s".
 */
export function fmtRate(bps: number): string {
  if (!Number.isFinite(bps) || bps < 0) bps = 0;
  return `${fmtBytes(bps)}/s`;
}

/** "12m", "5h 03m", "2d 5h". */
export function fmtUptime(sec: number): string {
  if (!Number.isFinite(sec) || sec < 0) sec = 0;
  sec = Math.floor(sec);
  const d = Math.floor(sec / 86400);
  const h = Math.floor((sec % 86400) / 3600);
  const m = Math.floor((sec % 3600) / 60);
  if (d > 0) return `${d}d ${h}h`;
  if (h > 0) return `${h}h ${String(m).padStart(2, '0')}m`;
  return `${m}m`;
}

/** Integer percentage 0–100 ("7%"). */
export function fmtPct(p: number): string {
  if (!Number.isFinite(p)) p = 0;
  return `${Math.round(Math.min(100, Math.max(0, p)))}%`;
}

export function pctOf(used: number, total: number): number {
  if (!(total > 0) || !Number.isFinite(used)) return 0;
  return Math.min(100, Math.max(0, (used / total) * 100));
}

// ---------- levels ----------

export type Level = 'ok' | 'warn' | 'bad';
export const WARN_AT = 85;
export const BAD_AT = 95;

/** > 85 % warn, > 95 % bad (strictly above). */
export function levelFor(pct: number): Level {
  if (!Number.isFinite(pct)) return 'ok';
  if (pct > BAD_AT) return 'bad';
  if (pct > WARN_AT) return 'warn';
  return 'ok';
}

// ---------- width ----------

/** Fixed width (px) of each slot: the bar doesn't jump when the numbers change. */
export const SLOT_PX: Record<ItemId, number> = {
  hostname: 132, cpu: 82, ram: 128, gpu: 82, vram: 128, disk: 180, net: 180, uptime: 92, agents: 100, usage: 112,
  pane: 150, target: 220, branch: 230, latency: 84, account: 130, agentState: 150,
};
export const SEP_PX = 1 + 2 * 10;

/** Items that fit in `width` px: removed from the right. If not even the first fits, none. */
export function fitItems(items: readonly ItemId[], width: number): ItemId[] {
  const out: ItemId[] = [];
  let used = 0;
  for (const id of items) {
    const need = SLOT_PX[id] + (out.length ? SEP_PX : 0);
    if (used + need > width) break;
    used += need;
    out.push(id);
  }
  return out;
}

// ---------- Claude usage ----------

/** The larger of the two percentages (5 h / 7 d) already computed, and which one it is. `null` if there are none. */
export function topUsage(five: number | null | undefined, seven: number | null | undefined): { pct: number; window: '5h' | '7d' } | null {
  const f = typeof five === 'number' && Number.isFinite(five) ? five : null;
  const s = typeof seven === 'number' && Number.isFinite(seven) ? seven : null;
  if (f === null && s === null) return null;
  if (s === null || (f !== null && f >= s)) return { pct: f as number, window: '5h' };
  return { pct: s, window: '7d' };
}

/** Agent counters: working (busy) and waiting. */
export function countAgents(list: readonly { status: string }[]): { working: number; waiting: number } {
  let working = 0, waiting = 0;
  for (const a of list) { if (a.status === 'busy') working++; else if (a.status === 'waiting') waiting++; }
  return { working, waiting };
}

// ---------- per tab ----------

/** A tab's own list: `undefined` if there is none (absent or not a list); if there is, it's cleaned like the global one. */
export function cleanOverride(v: unknown): ItemId[] | undefined {
  return Array.isArray(v) ? cleanItems(v) : undefined;
}

/** What the focused pane says about itself: kind (null = none) and whether it's in a git repository. */
export interface FocusCtx { kind: 'shell' | 'ssh' | 'agent' | null; repo?: boolean }

export const ADAPT_SSH: readonly ItemId[] = ['target', 'latency', 'cpu', 'ram', 'net'];
export const ADAPT_REPO: readonly ItemId[] = ['branch', 'cpu', 'ram', 'net', 'uptime'];

/** "Smart" set depending on the pane: SSH → destination and latency; local with repo → branch. Otherwise: `null` (follows the global list). */
export function adaptedItems(ctx: FocusCtx | null | undefined): ItemId[] | null {
  if (!ctx) return null;
  if (ctx.kind === 'ssh') return [...ADAPT_SSH];
  if (ctx.kind && ctx.repo) return [...ADAPT_REPO];
  return null;
}

/**
 * Bar items for a tab: its own list if it has one; otherwise the one adapted to the pane (only with `statusBarAdapt`);
 * otherwise the global one. Always a copy: nothing received is mutated.
 */
export function itemsFor(
  ws: { statusBarItems?: unknown } | null | undefined,
  s: { statusBarItems: readonly ItemId[]; statusBarAdapt?: boolean },
  ctx?: FocusCtx | null,
): ItemId[] {
  const own = ws ? cleanOverride(ws.statusBarItems) : undefined;
  if (own) return own;
  if (s.statusBarAdapt) { const a = adaptedItems(ctx); if (a) return a; }
  return [...s.statusBarItems];
}

/** Check/uncheck an item: edits the tab's list if it has one, otherwise the global one. Returns where and the new list. */
export function toggleFor(
  ws: { statusBarItems?: unknown } | null | undefined, globalItems: readonly ItemId[], id: ItemId, on: boolean,
): { scope: 'tab' | 'global'; list: ItemId[] } {
  const own = ws ? cleanOverride(ws.statusBarItems) : undefined;
  return own ? { scope: 'tab', list: toggleItem(own, id, on) } : { scope: 'global', list: toggleItem(globalItems, id, on) };
}

/** Moves an item within the list in use (the tab's or the global one). */
export function moveFor(
  ws: { statusBarItems?: unknown } | null | undefined, globalItems: readonly ItemId[], id: ItemId, dir: -1 | 1,
): { scope: 'tab' | 'global'; list: ItemId[] } {
  const own = ws ? cleanOverride(ws.statusBarItems) : undefined;
  return own ? { scope: 'tab', list: moveItem(own, id, dir) } : { scope: 'global', list: moveItem(globalItems, id, dir) };
}

/** "Customize for this tab": copy of the list that was being shown. */
export const customizeList = (shown: readonly ItemId[]): ItemId[] => cleanItems([...shown]);

// ---------- SSH destination ----------

interface SshPaneLike { kind: string; ref?: string; spec: { program: string; args: string[] } }
interface SshHostLike { id: string; host: string; user?: string; port?: number }
interface SshCfgLike { alias: string; hostname?: string; port?: number }

/** "user@host:port" of an SSH pane, taken from what the app already knows (saved host, ~/.ssh/config alias or arguments). `null` if it isn't SSH. */
export function sshTarget(pane: SshPaneLike, hosts: readonly SshHostLike[], cfg: readonly SshCfgLike[]): string | null {
  if (pane.kind !== 'ssh') return null;
  const ref = pane.ref;
  if (ref?.startsWith('cfg:')) {
    const alias = ref.slice(4);
    const c = cfg.find((x) => x.alias === alias);
    return `${c?.hostname || alias}:${c?.port ?? 22}`;
  }
  if (ref) {
    const h = hosts.find((x) => x.id === ref);
    return h ? `${h.user ? `${h.user}@` : ''}${h.host}:${h.port ?? 22}` : null;
  }
  if (pane.spec.program !== 'ssh') return null;
  const a = pane.spec.args;
  const last = a[a.length - 1];
  if (!last || last.startsWith('-')) return null;
  const pi = a.indexOf('-p');
  const port = pi >= 0 && Number.isInteger(Number(a[pi + 1])) ? Number(a[pi + 1]) : 22;
  return `${last}:${port}`;
}

// ---------- server metrics (SSH) ----------

/** Server sample (`rmetrics_sample`, Rust): like `Metrics` plus cores and load. */
export interface RemoteSample extends Metrics { cores: number; load: number }
/** State of a host's monitor. `none` = there is no monitor. */
export type RemoteState = 'none' | 'connecting' | 'ok' | 'unavailable' | 'stale';
export type RemoteFailKind = 'hostkey' | 'auth' | 'unsupported' | 'network' | 'other';
export interface RemoteSnap { state: RemoteState; reason?: string | null; kind?: RemoteFailKind | string | null; sample?: RemoteSample | null; ageMs?: number | null }

/** Where the bar's CPU/RAM/disk/network/uptime/hostname come from. */
export type MetricSource =
  | { kind: 'local' }
  | { kind: 'remote'; sample: RemoteSample }
  | { kind: 'remote-pending'; state: RemoteState; failKind: string | null; reason: string | null };

/**
 * Metrics source: the server's only if the focused pane is SSH to a host with "server metrics" on.
 * With the monitor lacking data (connecting, down, stale) it does NOT fall back to the local machine —that would be misleading—: a placeholder is shown.
 * Mutates nothing it receives.
 */
export function metricSource(remoteOn: boolean, snap: RemoteSnap | null | undefined): MetricSource {
  if (!remoteOn) return { kind: 'local' };
  if (snap && snap.state === 'ok' && snap.sample) return { kind: 'remote', sample: snap.sample };
  const state = snap?.state ?? 'none';
  return { kind: 'remote-pending', state: state === 'ok' ? 'connecting' : state, failKind: typeof snap?.kind === 'string' ? snap.kind : null, reason: snap?.reason ?? null };
}

/** Metric items that change source with a focused SSH pane. */
export const REMOTE_CAPABLE: readonly ItemId[] = ['hostname', 'cpu', 'ram', 'gpu', 'vram', 'disk', 'net', 'uptime'];
/** Width (px) of the "ssh" mark preceding the first server item. */
export const SRV_PX = 30;
