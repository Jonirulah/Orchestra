// Machine load in each pane's footer (setting `paneMetrics`): which machine each pane runs on, which machines must be read now
// and what the footer shows. Pure (tested with node --test); the polling lives in PaneMetricsHost.svelte.
//
// Rules:
// - Local panes (shell, agent) show THIS computer; SSH panes of a saved host with `remoteMetrics` on show that server (the same
//   monitor as the status bar: remote_metrics.rs, one SSH link per destination); any other SSH pane shows a hint, never local numbers.
// - Each distinct machine is read ONCE however many panes show it, and only while at least one of its panes is visible (active
//   tab, not parked, the maximized one alone, no MCP/Usage view over the grid). Exited panes don't count. With the window hidden
//   nothing is polled, and the server links follow the status bar's rule (released after 60 s hidden: remote_metrics.rs).
// - A server stops being read LINGER_MS after its last pane leaves the screen, so flipping tabs doesn't reconnect each time; at
//   once when it has no live pane left (closed, host deleted or its metrics turned off).
// - A server whose monitor FAILED is never released while any live pane of that host exists (in any tab): releasing it and
//   asking again later would be a new SSH attempt per tab switch (a wrong password repeated = a lockout). It is retried only
//   when the host's panes all close and a new one opens, as in the status bar.
import { hostOfPane, rmKey, rmReq } from './remotemetrics.ts';
import type { RmBackend, RmReq } from './remotemetrics.ts';
import type { Host, Pane } from './model.ts';
import { fmtBytes, fmtPct, levelFor, pctOf } from './statusbar.ts';
import type { Level, Metrics, RemoteSnap } from './statusbar.ts';

export type PaneLike = Pick<Pane, 'id' | 'kind' | 'ref' | 'parked'>;
export interface WsLike { panes: readonly PaneLike[]; maximizedId?: string }

/** Why an SSH pane has no server reading: the host has it off, a ~/.ssh/config alias, a quick connection (no saved host), or its saved host is gone. */
export type OffWhy = 'hostOff' | 'sshConfig' | 'quick' | 'noHost';

export type PaneMachine =
  | { kind: 'local' }
  | { kind: 'remote'; key: string; req: RmReq }
  | { kind: 'off'; why: OffWhy };

/** The machine a pane runs on. `interval` = `remoteMetricsInterval` (s). */
export function paneMachine(p: Pick<Pane, 'kind' | 'ref'>, hosts: readonly Host[], interval: number): PaneMachine {
  if (p.kind !== 'ssh') return { kind: 'local' };
  if (!p.ref) return { kind: 'off', why: 'quick' };
  if (p.ref.startsWith('cfg:')) return { kind: 'off', why: 'sshConfig' };
  const h = hostOfPane(p, hosts);
  if (!h) return { kind: 'off', why: 'noHost' };
  const req = rmReq(h, interval);
  return req ? { kind: 'remote', key: rmKey(req), req } : { kind: 'off', why: 'hostOff' };
}

/** Panes the grid shows (exactly Grid.svelte's rule): not parked; with a maximized pane, that one alone. */
export function visiblePanes<P extends PaneLike>(ws: { panes: readonly P[]; maximizedId?: string } | null | undefined): P[] {
  if (!ws) return [];
  const max = ws.maximizedId;
  return ws.panes.filter((p) => !p.parked && (!max || p.id === max));
}

export interface DemandOpts {
  /** The `paneMetrics` setting. */
  enabled: boolean;
  /** Something covers the grid (MCP or Usage view). */
  covered: boolean;
}

/** What must be read now: this computer (any visible live local pane) and one request per distinct server. */
export interface Demand { local: boolean; remote: Map<string, RmReq> }

export function footerDemand(
  ws: WsLike | null | undefined,
  hosts: readonly Host[],
  live: Readonly<Record<string, { state: string } | undefined>>,
  interval: number,
  o: DemandOpts,
): Demand {
  const out: Demand = { local: false, remote: new Map() };
  if (!o.enabled || o.covered) return out;
  for (const p of visiblePanes(ws)) {
    if (live[p.id]?.state === 'exited') continue;
    const m = paneMachine(p, hosts, interval);
    if (m.kind === 'local') out.local = true;
    else if (m.kind === 'remote') out.remote.set(m.key, m.req);
  }
  return out;
}

// ---------- what the footer shows ----------

export interface Cell {
  id: 'cpu' | 'ram' | 'gpu' | 'vram';
  /** Short label ("CPU"); the caller translates it. */
  text: string;
  level: Level | null;
  /** Values for the tooltip (the caller builds the text). */
  pct: number;
  used?: number;
  total?: number;
  name?: string;
}

/** CPU, RAM and, only with GPU data, GPU and VRAM. No data = no cells (the caller shows a dash or a hint). */
export function footerCells(x: Pick<Metrics, 'cpu' | 'ramUsed' | 'ramTotal' | 'gpu'> | null | undefined): Cell[] {
  if (!x) return [];
  const cpu = Number.isFinite(x.cpu) ? x.cpu : 0;
  const ramPct = pctOf(x.ramUsed, x.ramTotal);
  const out: Cell[] = [
    { id: 'cpu', text: fmtPct(cpu), level: levelFor(cpu), pct: cpu },
    { id: 'ram', text: `${fmtBytes(x.ramUsed)} ${fmtPct(ramPct)}`, level: levelFor(ramPct), pct: ramPct, used: x.ramUsed, total: x.ramTotal },
  ];
  const g = x.gpu;
  if (g) {
    out.push({ id: 'gpu', text: fmtPct(g.util), level: levelFor(g.util), pct: g.util, name: g.name });
    const total = g.vramTotal ?? 0;
    const vp = pctOf(g.vramUsed, total);
    out.push({
      id: 'vram', text: total > 0 ? `${fmtBytes(g.vramUsed)} ${fmtPct(vp)}` : fmtBytes(g.vramUsed), level: total > 0 ? levelFor(vp) : null,
      pct: vp, used: g.vramUsed, ...(total > 0 ? { total } : {}), name: g.name,
    });
  }
  return out;
}

/** State of a pane's footer. `data` carries the sample to show; the others carry no numbers (never local ones for a server). */
export type FooterView =
  | { kind: 'data'; source: 'local' | 'remote'; cells: Cell[]; host?: string }
  | { kind: 'wait' }
  | { kind: 'fail'; failKind: string; reason: string }
  | { kind: 'stale' }
  | { kind: 'off'; why: OffWhy }
  | { kind: 'exited' };

export function footerView(
  m: PaneMachine,
  exited: boolean,
  local: Pick<Metrics, 'ready' | 'cpu' | 'ramUsed' | 'ramTotal' | 'gpu'> | null | undefined,
  snap: RemoteSnap | null | undefined,
): FooterView {
  if (exited) return { kind: 'exited' };
  if (m.kind === 'off') return { kind: 'off', why: m.why };
  // `ready: false` = first reading after a (re)start: its CPU has nothing to compare with and would read 0 %.
  if (m.kind === 'local') return local?.ready ? { kind: 'data', source: 'local', cells: footerCells(local) } : { kind: 'wait' };
  if (snap?.state === 'ok' && snap.sample?.ready) return { kind: 'data', source: 'remote', cells: footerCells(snap.sample), host: snap.sample.hostname };
  if (snap?.state === 'stale') return { kind: 'stale' };
  if (snap?.state === 'unavailable') return { kind: 'fail', failKind: typeof snap.kind === 'string' ? snap.kind : 'other', reason: snap.reason ?? '' };
  return { kind: 'wait' };
}

// ---------- server monitors held by the footers ----------

/** How long a server stays read after its last pane leaves the screen (same as the window-hidden drop in remote_metrics.rs). */
export const LINGER_MS = 60_000;

interface Held { req: RmReq; until: number | null }

/**
 * The footers' own references on the server monitors (remote_metrics.rs counts references, so these and the status bar's
 * add up). Differences with `RmController`: a linger before releasing, failed keys kept while the host has live panes, and
 * start/stop of one key always reach the backend in order (a stop overtaking its start would leak a reference and its `ssh`).
 */
export class FooterMonitors {
  private held = new Map<string, Held>();
  private chain = new Map<string, Promise<unknown>>();
  private errs = new Map<string, string>();
  /** References this class really holds in Rust per key (successful starts minus stops): a stop is only sent against one. */
  private refs = new Map<string, number>();
  private be: RmBackend;
  private linger: number;
  constructor(be: RmBackend, linger = LINGER_MS) { this.be = be; this.linger = linger; }

  /** Keys with a reference now (wanted or lingering): the ones whose snapshot is polled. */
  keys(): string[] { return [...this.held.keys()]; }
  /** Why `rmetrics_start` refused this key (invalid destination), if it did. */
  startError(key: string): string | undefined { return this.errs.get(key); }

  private run(key: string, f: () => unknown): void {
    const next = (this.chain.get(key) ?? Promise.resolve()).then(f).catch(() => {});
    this.chain.set(key, next);
    void next.then(() => { if (this.chain.get(key) === next) this.chain.delete(key); });
  }
  private start(key: string, r: RmReq): void {
    this.run(key, () => this.be.start(r).then(
      () => { this.errs.delete(key); this.refs.set(key, (this.refs.get(key) ?? 0) + 1); },
      (e: unknown) => { this.errs.set(key, e instanceof Error ? e.message : String(e)); },
    ));
  }
  /** Never sent for a start Rust refused: it would take away a reference that belongs to the status bar. */
  private stop(key: string): void {
    this.run(key, () => {
      const n = this.refs.get(key) ?? 0;
      if (n <= 0) return;
      if (n === 1) this.refs.delete(key); else this.refs.set(key, n - 1);
      return this.be.stop(key);
    });
  }

  /**
   * `want` = servers with a visible pane now; `live` = servers with a live pane in any tab; `failed(key)` = its last snapshot
   * says unavailable. Returns what changed (for tests).
   */
  sync(now: number, want: ReadonlyMap<string, RmReq>, live: ReadonlySet<string>, failed: (key: string) => boolean): { started: string[]; stopped: string[] } {
    const started: string[] = [], stopped: string[] = [];
    for (const [k, r] of want) {
      const cur = this.held.get(k);
      if (!cur) { this.held.set(k, { req: r, until: null }); this.start(k, r); started.push(k); continue; }
      cur.until = null;
      if (cur.req.interval !== r.interval) { this.start(k, r); this.stop(k); }
      cur.req = r;
    }
    for (const [k, h] of [...this.held]) {
      if (want.has(k)) continue;
      if (failed(k) && live.has(k)) { h.until = null; continue; }
      // No live pane of that host left: released at once (so a reopened pane gets Rust's fresh attempt, and an opt-out is immediate).
      if (!live.has(k)) h.until = now;
      else if (h.until === null) h.until = now + this.linger;
      if (now >= h.until) { this.held.delete(k); this.errs.delete(k); this.stop(k); stopped.push(k); }
    }
    return { started, stopped };
  }

  /** Setting turned off or app leaving: every reference goes (Rust still waits its 10 s grace). */
  stopAll(): void {
    for (const k of [...this.held.keys()]) { this.held.delete(k); this.stop(k); }
    this.errs.clear();
  }
}
