// Server metrics: which monitors must exist and how the backend is asked (Rust: remote_metrics.rs).
// Pure except the controller, which receives the backend as a parameter (tested with node --test).
//
// Rule: ONE monitor per destination (user@host:port + jump), shared by all the panes of that host. It exists while
// there's some live SSH pane of a host with `remoteMetrics` on, in any tab, visible or not. It doesn't depend on focus.
import { activeSecretKey } from './model.ts';
import type { Host, Pane } from './model.ts';

/** What `rmetrics_start` receives. Only the NAME of the vault secret, never the secret. */
export interface RmReq {
  user?: string; host: string; port: number; identity?: string; identitiesOnly: boolean; jump?: string; secretKey?: string; interval: number;
}

/** Same key as Rust's `Dest::key()`: "user@host:port|jump". */
export const rmKey = (r: Pick<RmReq, 'user' | 'host' | 'port' | 'jump'>): string => `${r.user ?? ''}@${r.host}:${r.port}|${r.jump ?? ''}`;

/** Request of a saved host (from the same fields `sshArgs` reads). `null` if it doesn't have metrics on. */
export function rmReq(h: Host, interval: number): RmReq | null {
  if (h.remoteMetrics !== true) return null;
  const jump = h.proxyJump?.trim();
  const sk = activeSecretKey(h);
  return {
    host: h.host, port: h.port ?? 22, interval,
    ...(h.user ? { user: h.user } : {}),
    ...(h.identityFile ? { identity: h.identityFile } : {}),
    identitiesOnly: h.authMethod === 'key' && !!h.identityFile,
    ...(jump ? { jump } : {}),
    ...(sk ? { secretKey: sk } : {}),
  };
}

export interface LivePane { state: 'starting' | 'running' | 'exited' }

/** Saved host of an SSH pane (~/.ssh/config aliases have no setting: no server metrics). */
export function hostOfPane(p: Pick<Pane, 'kind' | 'ref'>, hosts: readonly Host[]): Host | undefined {
  if (p.kind !== 'ssh' || !p.ref || p.ref.startsWith('cfg:')) return undefined;
  return hosts.find((h) => h.id === p.ref);
}

/**
 * Monitors that must exist now: one per distinct destination with some live (not ended) SSH pane and the host with metrics
 * on. Panes of ALL tabs count, parked ones too. Returns key -> request.
 */
export function desiredMonitors(
  workspaces: readonly { panes: readonly Pick<Pane, 'id' | 'kind' | 'ref'>[] }[],
  hosts: readonly Host[],
  live: Readonly<Record<string, LivePane | undefined>>,
  interval: number,
): Map<string, RmReq> {
  const out = new Map<string, RmReq>();
  for (const w of workspaces) {
    for (const p of w.panes) {
      const h = hostOfPane(p, hosts);
      if (!h || live[p.id]?.state === 'exited') continue;
      const r = rmReq(h, interval);
      if (r) out.set(rmKey(r), r);
    }
  }
  return out;
}

export interface RmBackend {
  start(r: RmReq): Promise<string>;
  stop(key: string): void;
}

/**
 * Brings the backend to the desired set: starts the missing ones, stops the extra ones and resends the ones whose interval changed
 * (Rust reconnects with the new one). Each key is started ONCE per controller (Rust's per-pane count isn't needed:
 * the frontend already groups by destination).
 */
export class RmController {
  private active = new Map<string, RmReq>();
  private be: RmBackend;
  constructor(be: RmBackend) { this.be = be; }
  keys(): string[] { return [...this.active.keys()]; }
  sync(want: ReadonlyMap<string, RmReq>): { started: string[]; stopped: string[] } {
    const started: string[] = [], stopped: string[] = [];
    for (const [k, r] of want) {
      const cur = this.active.get(k);
      if (!cur) { this.active.set(k, r); started.push(k); void this.be.start(r).catch(() => {}); }
      else if (cur.interval !== r.interval) { this.active.set(k, r); void this.be.start(r).then(() => this.be.stop(k)).catch(() => {}); }
    }
    for (const k of [...this.active.keys()]) {
      if (!want.has(k)) { this.active.delete(k); stopped.push(k); this.be.stop(k); }
    }
    return { started, stopped };
  }
  stopAll(): void { this.sync(new Map()); }
}
