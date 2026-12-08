// Pure logic of the status bar's chart panel (history of the last hour): scales, SVG paths with gaps,
// statistics and value under the cursor. No Svelte or Tauri: tested with node --test.

/** A history point as it arrives from Rust (history.rs). `null` = the source doesn't give that value (omitted, never zero). */
export interface HistPoint {
  t: number;
  cpu: number;
  ramUsed: number;
  ramTotal: number;
  swapUsed: number | null;
  swapTotal: number | null;
  netIn: number;
  netOut: number;
  diskRead: number | null;
  diskWrite: number | null;
  /** Main GPU utilisation (%) and dedicated VRAM (bytes); absent/`null` without GPU data (the chart is left out). */
  gpu?: number | null;
  vramUsed?: number | null;
  vramTotal?: number | null;
}

/** Where the panel's history comes from: this machine or the server of the focused SSH pane (monitor key). */
export type HistSource = { kind: 'local' } | { kind: 'remote'; key: string; host: string };

/** Panel window: one hour. */
export const WINDOW_SEC = 3600;
/** Nominal sampling interval (s): what is assumed if there are no points to measure it. */
export const STEP_SEC = 5;
/** How often the open panel refreshes (ms). */
export const REFRESH_MS = 5000;

/** Typical interval between points: the median of the positive differences (resists gaps). No data: `STEP_SEC`. */
export function stepOf(pts: readonly { t: number }[]): number {
  const d: number[] = [];
  for (let i = 1; i < pts.length; i++) { const x = pts[i].t - pts[i - 1].t; if (x > 0) d.push(x); }
  if (!d.length) return STEP_SEC;
  d.sort((a, b) => a - b);
  return d[Math.floor(d.length / 2)];
}

/** Jump beyond which the line breaks (no interpolation): more than 3 intervals without samples. */
export const gapOf = (step: number): number => 3 * Math.max(1, step);

/** Time domain of the X axis: the last hour up to the last point, or from the first one if there's less. */
export function timeDomain(pts: readonly { t: number }[]): { t0: number; t1: number } {
  if (!pts.length) return { t0: 0, t1: 1 };
  const t1 = pts[pts.length - 1].t;
  const t0 = Math.max(pts[0].t, t1 - WINDOW_SEC);
  return { t0, t1: t1 > t0 ? t1 : t0 + 1 };
}

/** Minutes the domain covers, rounded (at least 1): for the "-N min" label. */
export const spanMinutes = (d: { t0: number; t1: number }): number => Math.max(1, Math.round((d.t1 - d.t0) / 60));

/**
 * "Nice" ceiling for an automatic scale: 1, 2, 2.5 or 5 per power of 10, above `v`.
 * `floor` keeps an almost flat series (e.g. 3 B/s) from being drawn as mountains.
 */
export function niceMax(v: number, floor = 1): number {
  const x = Number.isFinite(v) && v > floor ? v : floor;
  const p = Math.pow(10, Math.floor(Math.log10(x)));
  for (const m of [1, 2, 2.5, 5, 10]) if (m * p >= x - 1e-9) return m * p;
  return 10 * p;
}

/** "Nice" ceiling for bytes/s in binary units (KB, MB… of 1024), so the label comes out round. Minimum 1 KB/s. */
export function niceBytes(v: number): number {
  const x = Number.isFinite(v) && v > 1024 ? v : 1024;
  let u = 1;
  while (x / u >= 1024) u *= 1024;
  const m = niceMax(x / u);
  return m >= 1000 ? 1024 * u : m * u;
}

export interface Box { w: number; h: number; t0: number; t1: number; yMax: number; pad?: number }

export function xOf(t: number, b: Box): number {
  const span = b.t1 - b.t0 || 1;
  return ((t - b.t0) / span) * b.w;
}
export function yOf(v: number, b: Box): number {
  const pad = b.pad ?? 1;
  const r = b.yMax > 0 ? Math.min(1, Math.max(0, v / b.yMax)) : 0;
  return pad + (1 - r) * (b.h - 2 * pad);
}

/** Continuous runs of a series: broken where the value is missing (`null`/not finite) or the jump exceeds `gap` seconds. */
export function segments(pts: readonly { t: number }[], get: (i: number) => number | null, gap: number): { t: number; v: number }[][] {
  const out: { t: number; v: number }[][] = [];
  let cur: { t: number; v: number }[] = [];
  let lastT = -Infinity;
  for (let i = 0; i < pts.length; i++) {
    const v = get(i);
    const t = pts[i].t;
    if (v === null || !Number.isFinite(v)) { if (cur.length) out.push(cur); cur = []; lastT = -Infinity; continue; }
    if (cur.length && t - lastT > gap) { out.push(cur); cur = []; }
    cur.push({ t, v });
    lastT = t;
  }
  if (cur.length) out.push(cur);
  return out;
}

const f = (n: number): string => (Math.round(n * 10) / 10).toString();

/**
 * SVG paths of a series: `line` (stroke) and `area` (fill down to the base), one subpath per run.
 * A single-point run is drawn as a minimal stroke (with round caps it looks like a dot).
 */
export function seriesPaths(segs: readonly { t: number; v: number }[][], b: Box): { line: string; area: string } {
  const line: string[] = [];
  const area: string[] = [];
  const base = f(b.h);
  for (const s of segs) {
    if (!s.length) continue;
    const xy = s.map((p) => [f(xOf(p.t, b)), f(yOf(p.v, b))] as const);
    if (xy.length === 1) {
      line.push(`M${xy[0][0]} ${xy[0][1]}h0.1`);
      continue;
    }
    const pts = xy.map(([x, y], i) => `${i ? 'L' : 'M'}${x} ${y}`).join('');
    line.push(pts);
    area.push(`${pts}L${xy[xy.length - 1][0]} ${base}L${xy[0][0]} ${base}Z`);
  }
  return { line: line.join(''), area: area.join('') };
}

/** Current (last present value), maximum and mean of a series; `null` if there's no value. */
export function stats(vals: readonly (number | null)[]): { cur: number; max: number; avg: number } | null {
  let n = 0, sum = 0, max = -Infinity, cur: number | null = null;
  for (const v of vals) {
    if (v === null || !Number.isFinite(v)) continue;
    n++; sum += v; if (v > max) max = v; cur = v;
  }
  return n && cur !== null ? { cur, max, avg: sum / n } : null;
}

/** Index of the point closest in time to `t` (binary search; points are sorted). -1 if there are no points. */
export function nearestIndex(pts: readonly { t: number }[], t: number): number {
  if (!pts.length) return -1;
  let lo = 0, hi = pts.length - 1;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (pts[mid].t < t) lo = mid + 1; else hi = mid;
  }
  if (lo > 0 && Math.abs(pts[lo - 1].t - t) <= Math.abs(pts[lo].t - t)) return lo - 1;
  return lo;
}

/** Time that corresponds to a mouse x within the chart. */
export function tAtX(x: number, b: Box): number {
  const r = b.w > 0 ? Math.min(1, Math.max(0, x / b.w)) : 0;
  return b.t0 + r * (b.t1 - b.t0);
}

/** Usage % (0-100) or `null` if the total isn't valid. */
export function pct(used: number | null, total: number | null): number | null {
  if (used === null || total === null || !(total > 0)) return null;
  return Math.min(100, Math.max(0, (used / total) * 100));
}

/** "N min ago" relative to the last point: 0 = now. */
export const minutesAgo = (t: number, t1: number): number => Math.max(0, Math.round((t1 - t) / 60));

/** Local time "HH:MM:SS" of a point (for the tooltip). */
export function clock(t: number): string {
  const d = new Date(t * 1000);
  const p = (n: number) => String(n).padStart(2, '0');
  return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}

/**
 * Sample data for the browser demo: `minutes` minutes every 5 s up to `now`, with a gap of ~2 min
 * (to see the broken line) and, if `swap` is false, no swap. Deterministic for the same rounded `now`.
 */
export function demoHistory(now: number, minutes: number, opts: { seed?: number; swap?: boolean; ramGB?: number; vramGB?: number } = {}): HistPoint[] {
  const GB = 1024 ** 3;
  const seed = opts.seed ?? 1;
  const ramTotal = (opts.ramGB ?? 32) * GB;
  const end = Math.floor(now / STEP_SEC) * STEP_SEC;
  const n = Math.floor((minutes * 60) / STEP_SEC);
  const out: HistPoint[] = [];
  for (let i = n; i >= 0; i--) {
    const t = end - i * STEP_SEC;
    const k = t / 60;
    if (i > n * 0.55 && i < n * 0.55 + 24) continue; // gap: the machine was "asleep"
    const burst = Math.max(0, Math.sin(k / 3.1 + seed)) ** 6;
    const noise = Math.sin(t * 0.37 + seed) * Math.sin(t * 0.11);
    out.push({
      t,
      cpu: Math.min(100, Math.max(1, 18 + 10 * Math.sin(k / 4 + seed) + 55 * burst + 6 * noise)),
      ramUsed: (0.52 + 0.08 * Math.sin(k / 11 + seed) + 0.1 * burst) * ramTotal,
      ramTotal,
      swapUsed: opts.swap === false ? null : (0.12 + 0.04 * Math.sin(k / 17)) * 8 * GB,
      swapTotal: opts.swap === false ? null : 8 * GB,
      netIn: Math.max(0, 4e5 + 3e5 * noise + 9e6 * burst * Math.abs(Math.sin(t / 7))),
      netOut: Math.max(0, 6e4 + 4e4 * noise + 1.2e6 * burst),
      diskRead: Math.max(0, 2e5 + 1.5e5 * noise + 4e7 * Math.max(0, Math.sin(k / 5.3 + seed)) ** 12),
      diskWrite: Math.max(0, 8e5 + 5e5 * Math.sin(t / 13) + 1.2e7 * burst),
      ...(opts.vramGB ? {
        gpu: Math.min(100, Math.max(0, 8 + 6 * Math.sin(k / 5 + seed) + 80 * burst)),
        vramUsed: (0.3 + 0.05 * Math.sin(k / 9) + 0.35 * burst) * opts.vramGB * GB,
        vramTotal: opts.vramGB * GB,
      } : {}),
    });
  }
  return out;
}
