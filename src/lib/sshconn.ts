// What happens around an SSH session: the latency badge and automatic reconnection.
// Plain TS (no runes or Tauri): the store passes it reactive containers and a "context" with what it needs;
// so it can be tested with node --test, with fake timers. The pure decisions live in latency.ts and reconnect.ts.
import { dedupeTargets, latencyOptsOf, latencyTarget, levelOf, pushSample, statsOf, targetId } from './latency.ts';
import type { CfgEntry, Level, PingTarget, Sample, Stats } from './latency.ts';
import { decide, isAuthFailure, reconnectOptsOf } from './reconnect.ts';
import { dropCause } from './sshdrop.ts';
import type { DownView, GaveUpView } from './sshdrop.ts';
import type { ReconnectCodes } from './reconnect.ts';
import type { Host, Pane } from './model.ts';

/** The settings it uses (a subset of Settings). */
export interface ConnSettings {
  sshAutoReconnect: boolean; sshReconnectMaxAttempts: number; sshReconnectFirstDelaySec: number; sshReconnectFactor: number;
  sshReconnectMaxDelaySec: number; sshReconnectMinUpSec: number; sshReconnectCodes: ReconnectCodes; sshReconnectFlash: boolean;
  latencyBadge: boolean; latencyIntervalSec: number; latencyTimeoutSec: number; latencyWarnMs: number; latencyBadMs: number;
  latencySamples: number; latencyFailsBad: number; latencyShowUnit: boolean;
}
export interface PingRes { id: string; ms: number | null; error: string | null }
export interface LiveLike { state: 'starting' | 'running' | 'exited'; startedAt?: number; firstOutputAt?: number }

export interface ConnCtx {
  settings(): ConnSettings;
  hosts(): Host[];
  sshConfig(): CfgEntry[];
  /** The pane, and whether it is visible (active workspace and not parked). undefined = it no longer exists. */
  pane(id: string): { pane: Pane; visible: boolean } | undefined;
  /** The panes visible now. */
  visiblePanes(): Pane[];
  live(id: string): LiveLike | undefined;
  /** The SAME path as the "Restart" button (fingerprint, vault, refreshSshSpec). `attempt` = automatic attempt (for the terminal caption). */
  restart(id: string, attempt?: number): void;
  /** The return after a drop was confirmed (to write the separator in the terminal). */
  reconnected?(id: string, at: number, downMs: number): void;
  toast(msg: string): void;
  /** Text of the terminal's last lines (how ssh ended). */
  tailText(id: string): Promise<string>;
  ping(targets: PingTarget[], timeoutSec: number): Promise<PingRes[]>;
  pageVisible(): boolean;
  now(): number;
  /** Texts (i18n) it needs for notices. */
  gaveUpText(name: string, n: number): string;
}

export interface ReconnectView {
  /** Being decided (a few milliseconds): no bar is shown. */
  pending?: boolean;
  attempt: number;
  /** 0 = no limit. */
  max: number;
  delaySec: number;
  /** When the attempt is launched (ms). */
  at: number;
}

export interface ConnState {
  latency: Record<string, Sample[]>;
  reconnecting: Record<string, ReconnectView>;
  /** Header flashing after reconnecting (id → instant). */
  flash: Record<string, number>;
  /** Drop streak in progress (from the first drop until the return is confirmed or it gives up). */
  down: Record<string, DownView>;
  /** Gave up: readable reason for the red strip (until the user restarts or closes). */
  gaveUp: Record<string, GaveUpView>;
}

/** After the first output of a retry, how long the process must stay alive to count as reconnected (ms):
 *  a network failure also writes a line ("Connection timed out") and exits right away. */
export const CONFIRM_MS = 1500;

export type BadgeView =
  | { mode: 'none' }
  | { mode: 'jump' }
  | { mode: 'idle' }
  | { mode: 'live'; stats: Stats; level: Level; n: number };

export class SshConn {
  private timers = new Map<string, ReturnType<typeof setTimeout>>();
  private streak = new Map<string, number>();
  private stopped = new Set<string>();
  private flashTimers = new Map<string, ReturnType<typeof setTimeout>>();
  private confirmTimers = new Map<string, ReturnType<typeof setTimeout>>();
  private shutting = false;
  private tickTimer: ReturnType<typeof setInterval> | undefined;
  private busy = false;
  private tickN = 0;

  private ctx: ConnCtx;
  st: ConnState;

  constructor(ctx: ConnCtx, st: ConnState) {
    this.ctx = ctx;
    this.st = st;
  }

  // ---------- reconnection ----------

  /** A pane process ended. Decides within a few milliseconds (it has to wait for xterm to paint the end of the output). */
  async onExit(id: string, code: number | undefined): Promise<void> {
    const found = this.ctx.pane(id);
    if (!found || found.pane.kind !== 'ssh') return;
    delete this.st.latency[id];
    const s = this.ctx.settings();
    // "Safe" exits don't wait or flash.
    if (!s.sshAutoReconnect || code === undefined || code === 0) { this.streak.delete(id); delete this.st.down[id]; return; }
    this.clearTimer(id);
    this.st.reconnecting[id] = { pending: true, attempt: 0, max: 0, delaySec: 0, at: 0 };
    const tail = await this.ctx.tailText(id).catch(() => '');
    const now = this.ctx.now();
    const again = this.ctx.pane(id);
    const live = this.ctx.live(id);
    // The user restarted or closed it meanwhile: nothing to do (their action already cleared the state).
    if (!again || live?.state !== 'exited' || !this.st.reconnecting[id]?.pending) { delete this.st.reconnecting[id]; return; }
    const o = reconnectOptsOf(s);
    // Remote Claude: only a lost connection (255) is a drop; its script's own failures (no claude: 127, no token: 1) are not.
    if (again.pane.remote) o.codes = '255';
    const firstOut = live.firstOutputAt;
    const d = decide({
      kind: again.pane.kind, code, upSec: firstOut ? Math.max(0, (now - firstOut) / 1000) : 0,
      // Cancelled, parked, in another workspace or the app is closing: same as if the user had stopped it.
      userInitiated: this.stopped.has(id) || !again.visible || this.shutting,
      enabled: s.sshAutoReconnect, attempt: this.streak.get(id) ?? 0, authFailed: isAuthFailure(tail),
    }, o);
    if (!d.reconnect) {
      delete this.st.reconnecting[id];
      const down = this.st.down[id];
      // A drop streak gives up (or attempts run out): red strip with the reason. A failure at startup isn't a drop.
      if ((down || d.reason === 'max-attempts') && !this.shutting) {
        const why = d.reason === 'user' ? 'paused' : d.reason;
        this.st.gaveUp[id] = { cause: dropCause(tail, why), attempt: Math.max(1, d.attempt), at: now, since: down?.since ?? now };
      }
      delete this.st.down[id];
      if (d.reason === 'max-attempts') this.ctx.toast(this.ctx.gaveUpText(again.pane.title, d.attempt));
      this.streak.delete(id);
      return;
    }
    this.st.down[id] = { since: this.st.down[id]?.since ?? now, attempt: d.attempt };
    this.streak.set(id, d.attempt);
    this.st.reconnecting[id] = { attempt: d.attempt, max: o.maxAttempts, delaySec: d.delaySec, at: now + d.delaySec * 1000 };
    this.timers.set(id, setTimeout(() => this.fire(id), d.delaySec * 1000));
  }

  /** "Reconnect now": skips the wait (counts as the attempt already announced). */
  reconnectNow(id: string): void {
    if (!this.st.reconnecting[id] || this.st.reconnecting[id].pending) return;
    this.clearTimer(id);
    this.fire(id);
  }

  /** "Cancel": no more retries in this pane until the user restarts it. */
  cancel(id: string): void {
    this.clearTimer(id);
    delete this.st.reconnecting[id];
    delete this.st.down[id];
    this.streak.delete(id);
    this.stopped.add(id);
  }

  /** A relaunch this reconnection asked for could not start (Rust refused it, it failed, or the pane no longer wanted it):
   *  the drop streak ends with a reason instead of hanging with nothing pending (audit TERM-11). */
  launchFailed(id: string): void {
    const down = this.st.down[id];
    this.clearTimer(id);
    delete this.st.reconnecting[id];
    if (down && !this.shutting) this.st.gaveUp[id] = { cause: 'paused', attempt: this.streak.get(id) ?? 1, at: this.ctx.now(), since: down.since };
    delete this.st.down[id];
    this.streak.delete(id);
  }

  /** The user restarts the pane (Restart button): everything is forgotten, including the "Cancel". */
  userRestarted(id: string): void {
    this.forget(id);
    this.stopped.delete(id);
    delete this.st.latency[id];
  }

  /** The pane closes (or its workspace): no state or timers. */
  closed(id: string): void {
    this.forget(id);
    this.stopped.delete(id);
    delete this.st.latency[id];
  }

  shutdown(): void {
    this.shutting = true;
    for (const id of [...this.timers.keys()]) this.clearTimer(id);
    for (const t of this.confirmTimers.values()) clearTimeout(t);
    this.confirmTimers.clear();
    this.st.reconnecting = {};
    this.disarm();
  }

  private forget(id: string): void {
    this.clearTimer(id);
    clearTimeout(this.confirmTimers.get(id));
    this.confirmTimers.delete(id);
    delete this.st.reconnecting[id];
    delete this.st.down[id];
    delete this.st.gaveUp[id];
    this.streak.delete(id);
  }

  private clearTimer(id: string): void {
    const t = this.timers.get(id);
    if (t !== undefined) clearTimeout(t);
    this.timers.delete(id);
  }

  private fire(id: string): void {
    this.timers.delete(id);
    delete this.st.reconnecting[id];
    const found = this.ctx.pane(id);
    // If it was stopped, moved or the app is closing while waiting, it isn't launched.
    if (!found || !found.visible || this.shutting || this.stopped.has(id) || this.ctx.live(id)?.state !== 'exited') {
      const down = this.st.down[id];
      // Hidden while waiting (another tab or the background): not launched, but the reason is given instead of staying silent.
      if (down && found && !this.shutting && !this.stopped.has(id) && this.ctx.live(id)?.state === 'exited') {
        this.st.gaveUp[id] = { cause: 'paused', attempt: this.streak.get(id) ?? 1, at: this.ctx.now(), since: down.since };
      }
      delete this.st.down[id];
      this.streak.delete(id);
      return;
    }
    this.ctx.restart(id, this.streak.get(id));
  }

  /**
   * The process's first output arrived. If it was a retry, the return is confirmed when the process is still alive
   * CONFIRM_MS later (a network failure also writes something and exits): separator in the terminal, end of the veil and flash.
   */
  outputSeen(id: string): void {
    if (!this.streak.get(id) || !this.st.down[id]) return;
    clearTimeout(this.confirmTimers.get(id));
    this.confirmTimers.set(id, setTimeout(() => {
      this.confirmTimers.delete(id);
      const down = this.st.down[id];
      if (!down || this.ctx.live(id)?.state === 'exited' || !this.ctx.pane(id)) return;
      const now = this.ctx.now();
      delete this.st.down[id];
      this.ctx.reconnected?.(id, now, now - down.since);
      if (!this.ctx.settings().sshReconnectFlash) return;
      this.st.flash[id] = now;
      clearTimeout(this.flashTimers.get(id));
      this.flashTimers.set(id, setTimeout(() => { delete this.st.flash[id]; this.flashTimers.delete(id); }, 1600));
    }, CONFIRM_MS));
  }

  // ---------- latency ----------

  /** Turns polling on or off according to the settings (call at startup and when `latencyBadge` / `latencyIntervalSec` change). */
  arm(): void {
    this.disarm();
    const s = this.ctx.settings();
    if (!s.latencyBadge) { this.st.latency = {}; return; }
    void this.tick();
    this.tickTimer = setInterval(() => void this.tick(), s.latencyIntervalSec * 1000);
  }

  disarm(): void {
    if (this.tickTimer !== undefined) clearInterval(this.tickTimer);
    this.tickTimer = undefined;
  }

  /** One pass: ONE call for all measurable panes (unique addresses). Never throws. */
  async tick(): Promise<void> {
    const s = this.ctx.settings();
    if (!s.latencyBadge || !this.ctx.pageVisible() || this.busy || this.shutting) return;
    const hosts = this.ctx.hosts();
    const cfg = this.ctx.sshConfig();
    const byAddr = new Map<string, string[]>(); // "host:port" -> pane ids
    const wanted: { host: string; port: number }[] = [];
    for (const p of this.ctx.visiblePanes()) {
      if (this.ctx.live(p.id)?.state !== 'running') continue;
      const t = latencyTarget(p, hosts, cfg);
      if (t.kind !== 'measure') continue;
      const key = targetId(t.host, t.port);
      byAddr.set(key, [...(byAddr.get(key) ?? []), p.id]);
      wanted.push(t);
    }
    const targets = dedupeTargets(wanted);
    if (!targets.length) return;
    this.busy = true;
    this.tickN++;
    try {
      const res = await this.ctx.ping(targets, s.latencyTimeoutSec);
      const cap = s.latencySamples;
      for (const r of res) {
        for (const id of byAddr.get(r.id) ?? []) {
          // If the pane stopped running in the meantime, the sample is discarded (it doesn't paint a badge over "—").
          if (this.ctx.live(id)?.state !== 'running') continue;
          this.st.latency[id] = pushSample(this.st.latency[id] ?? [], r.error ? null : r.ms, cap);
        }
      }
    } catch { /* no measurement: the badge stays as it was */ } finally {
      this.busy = false;
    }
  }

  /** How many network passes it has made (for the tests and the cadence measurement). */
  get ticks(): number { return this.tickN; }

  /** What a pane's badge shows. */
  view(pane: Pane): BadgeView {
    const s = this.ctx.settings();
    if (pane.kind !== 'ssh' || !s.latencyBadge) return { mode: 'none' };
    const t = latencyTarget(pane, this.ctx.hosts(), this.ctx.sshConfig());
    if (t.kind === 'none') return { mode: 'none' };
    if (t.kind === 'jump') return { mode: 'jump' };
    if (this.ctx.live(pane.id)?.state !== 'running') return { mode: 'idle' };
    const stats = statsOf(this.st.latency[pane.id] ?? [], s.latencySamples);
    return { mode: 'live', stats, level: levelOf(stats, latencyOptsOf(s)), n: stats.n };
  }
}
