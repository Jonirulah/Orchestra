// Pane lifetimes and launch operations (audit P-09: TERM-02, TERM-10, TERM-11). Pure: terminals.ts drives it with the real
// IPC, the tests with controlled promises.
//
// Identities (one counter per page for all of them, so none is ever reused):
// - a pane's LIFE: taken when its terminal is created (`open`), gone when it is disposed (`close`). The same pane id opened
//   again (a held pane released, a restore) gets a new life, and nothing started for the old life acts on it.
// - a LAUNCH (`LaunchId`): one per `launch`/`restart` attempt (`begin`). It is shared with Rust: `pty_spawn` refuses one that
//   is not newer than the pane's floor, `pty_attach` only attaches to that launch's process, `pty_kill`/`pty_close` carry a
//   floor, and the `pty-exit` event names the launch whose process ended.
//
// Per pane the registry keeps two launches apart:
// - `op`: the newest attempt (it may still be preparing, spawning or attaching);
// - `proc`: the launch whose process Rust holds, as far as the window knows (set when a spawn resolves), with its exit once
//   seen. While a restart is in flight these differ: the old process still runs and its exit still counts.
//
// The rule every attempt follows: after each await it goes on only while it still owns the pane (it is `op`, not stopped, same
// life). Every attempt ends in one outcome, and the pane's state is settled for each, except when another owner settles it.

/** One launch attempt. `page` is made once per page load (a webview reload is a new page); `seq` is monotonic in the page. */
export interface LaunchId { page: string; seq: number }

export const sameLaunch = (a: LaunchId | null | undefined, b: LaunchId | null | undefined): boolean =>
  !!a && !!b && a.page === b.page && a.seq === b.seq;

/** The pane's previous process, as Rust saw it when it refused a launch (nothing was touched). */
export type Previous =
  | { kind: 'none' }
  | { kind: 'running'; launch: LaunchId | null }
  | { kind: 'exited'; code: number };

/** Why a launch did not happen, as `pty_spawn` reports it (`SpawnError` in commands.rs). */
export type SpawnFailure =
  /** A newer launch, a close or a kill of this pane reached Rust first: nothing was changed. */
  | { kind: 'obsolete'; message: string }
  /** Checked before anything was touched (e.g. a remote launch without its token): the previous process is as it was. */
  | { kind: 'refused'; message: string; previous: Previous }
  /** The previous process was already replaced when the new one failed to start: nothing runs in the pane. */
  | { kind: 'failed'; message: string };

/** What a pane is left with after a failed launch (`fallback`). */
export type Settle = { kind: 'running' } | { kind: 'exited'; code: number };

export type CancelReason =
  /** The pane was closed (or never had a terminal, or was opened again as a new life). */
  | 'closed'
  /** A newer launch of the same pane took over. */
  | 'superseded'
  /** The pane was stopped (put to sleep, or its process killed on purpose) while this launch was pending. */
  | 'stopped'
  /** The caller's `proceed` check said no right before the new process would replace the old one: nothing was changed, the
   *  old process stays (e.g. a rotation that found new work started in the pane). */
  | 'declined';

export type LaunchOutcome =
  | { kind: 'running'; launch: LaunchId }
  /** The process was already gone when it was attached (a short-lived command): never reported as running (TERM-10). */
  | { kind: 'exited'; launch: LaunchId; code: number }
  /** Nothing of this launch runs; `settle` is what the pane shows now (the previous process may still be running). */
  | { kind: 'failed'; launch: LaunchId; error: string; settle: Settle }
  | { kind: 'cancelled'; launch: LaunchId | null; reason: CancelReason };

/** What a pane is doing, for callers that sequence work around it (Group K's close and exit). */
export type Phase =
  /** No terminal. */
  | 'closed'
  /** An attempt is in flight (preparing, spawning or attaching). */
  | 'launching'
  /** A process the window knows of is running. */
  | 'live'
  /** Nothing runs (never launched, exited, stopped). */
  | 'idle';

/** What an exit event does (`onExit`). */
export type ExitEffect =
  /** It is the pane's process: show it and settle the pane as exited. */
  | 'apply'
  /** It is the old process of a pane whose restart is in flight: remembered (a refused restart falls back to it), not shown. */
  | 'record'
  /** A replaced process, another life or another page: dropped. */
  | 'ignore';

interface PaneRec {
  life: number;
  op?: LaunchId;
  /** `op` was stopped: its pending steps must not go on. */
  stopped: boolean;
  proc?: LaunchId;
  procExit?: number;
  /** How many attempts began and how many stops came, so far in this life (what a `LaunchTicket` is checked against). */
  begins: number;
  stops: number;
}

/**
 * A reservation for an attempt that may still decline (it has a `proceed` check): taken at entry WITHOUT superseding anything,
 * turned into a launch id only once its preparations are done and `proceed` said yes. Until then an attempt already in flight
 * keeps the pane (a rotation that declines must not have cancelled the user's Restart).
 */
export interface LaunchTicket { life: number; begins: number; stops: number }

/** Where `runLaunch` starts: an attempt already begun, or a reservation. */
export type LaunchStart = LaunchId | LaunchTicket;
const isTicket = (s: LaunchStart): s is LaunchTicket => !('seq' in s);

const randomPage = (): string => {
  const c = (globalThis as { crypto?: { randomUUID?: () => string } }).crypto;
  return c?.randomUUID ? c.randomUUID() : `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
};

export class PaneLaunches {
  readonly page: string;
  private seq = 0;
  private panes = new Map<string, PaneRec>();

  constructor(page: string = randomPage()) { this.page = page; }

  /** A fresh id: newer than everything issued so far, older than everything issued later. */
  private mint(): LaunchId { return { page: this.page, seq: ++this.seq }; }

  /** The pane's terminal was created: a new life. */
  open(id: string): number {
    const life = this.mint().seq;
    this.panes.set(id, { life, stopped: false, begins: 0, stops: 0 });
    return life;
  }

  /** The pane's terminal is disposed. Returns the floor for `pty_close`: no launch issued before it may spawn, and only
   *  processes of launches before it are closed. */
  close(id: string): LaunchId {
    this.panes.delete(id);
    return this.mint();
  }

  /** Stop (sleep, or a process killed on purpose): the pending steps of the current attempt end; the exit of the process being
   *  killed still counts (waking waits for it). Returns the floor for `pty_kill`. */
  stop(id: string): LaunchId {
    const r = this.panes.get(id);
    if (r) { r.stopped = true; r.stops++; }
    return this.mint();
  }

  isOpen(id: string): boolean { return this.panes.has(id); }
  life(id: string): number | undefined { return this.panes.get(id)?.life; }
  /** The pane's newest attempt (none before its first launch and after dispose). */
  current(id: string): LaunchId | undefined { return this.panes.get(id)?.op; }

  phase(id: string): Phase {
    const r = this.panes.get(id);
    if (!r) return 'closed';
    if (r.op && !r.stopped && !sameLaunch(r.op, r.proc)) return 'launching';
    return r.proc && r.procExit === undefined ? 'live' : 'idle';
  }

  /** Starts an attempt (it supersedes any pending one). `null` when the pane has no terminal, or `life` is given and the pane
   *  was disposed and opened again since. */
  begin(id: string, life?: number): LaunchId | null {
    const r = this.panes.get(id);
    if (!r || (life !== undefined && r.life !== life)) return null;
    r.op = this.mint();
    r.stopped = false;
    r.begins++;
    return r.op;
  }

  /** Reserves an attempt that may still decline (see `LaunchTicket`): nothing is superseded. `null` as in `begin`. */
  reserve(id: string, life?: number): LaunchTicket | null {
    const r = this.panes.get(id);
    if (!r || (life !== undefined && r.life !== life)) return null;
    return { life: r.life, begins: r.begins, stops: r.stops };
  }

  /** Why a reservation may not go on (`null` = it may): the pane closed or opened again, stopped, or another attempt began
   *  meanwhile (the newer one keeps the pane). */
  lostTicket(id: string, t: LaunchTicket): CancelReason | null {
    const r = this.panes.get(id);
    if (!r || r.life !== t.life) return 'closed';
    if (r.begins !== t.begins) return 'superseded'; // a newer attempt owns the pane (even if a stop came before it)
    return r.stops !== t.stops ? 'stopped' : null;
  }

  /** Why `op` may not go on (`null` = it may). Checked after every await. */
  lost(id: string, op: LaunchId): CancelReason | null {
    const r = this.panes.get(id);
    if (!r) return 'closed';
    if (!sameLaunch(r.op, op)) return 'superseded';
    return r.stopped ? 'stopped' : null;
  }

  /** `op`'s spawn resolved: Rust now holds its process and the previous one is gone (replaced without an exit event). Recorded
   *  even for an attempt that was superseded meanwhile: until its retire lands that is the pane's process, and its exit must
   *  count (otherwise a stopped pane waits for an exit that never comes). An exit already seen for it is kept. */
  spawned(id: string, op: LaunchId): void {
    const r = this.panes.get(id);
    if (!r || op.page !== this.page || op.seq < r.life || sameLaunch(r.proc, op)) return; // another life or page
    if (r.proc && r.proc.page === op.page && r.proc.seq > op.seq) return; // a newer spawn already replaced it
    r.proc = op;
    r.procExit = undefined;
  }

  /** `op`'s spawn failed after Rust had already removed the previous process (no exit event comes for it): nothing runs. */
  procGone(id: string, op: LaunchId): void {
    const r = this.panes.get(id);
    if (!r || !r.proc || r.procExit !== undefined) return;
    if (r.proc.page === op.page && r.proc.seq > op.seq) return; // a newer process came in meanwhile
    r.procExit = -1;
  }

  /** `pty_kill(upto)` found no live process for a stopped pane: the process the window counts, if it is older than `upto`, is
   *  gone. A newer one (a wake that spawned before the kill ran off the main thread) is left alone. Only while still stopped. */
  markGone(id: string, upto: LaunchId): boolean {
    const r = this.panes.get(id);
    if (!r?.stopped || !r.proc || r.procExit !== undefined) return false;
    if (r.proc.page === upto.page && r.proc.seq > upto.seq) return false;
    r.procExit = -1;
    return true;
  }

  /** An exit event. `launch` absent (the browser demo) means the pane's own process. */
  onExit(id: string, launch: LaunchId | null | undefined, code: number): ExitEffect {
    const r = this.panes.get(id);
    if (!r) return 'ignore';
    const target = launch ?? r.proc ?? r.op;
    if (sameLaunch(target, r.op)) {
      // The attempt's own process (the event can come before the spawn's answer): final for that launch.
      r.proc = r.op;
      r.procExit = code;
      return 'apply';
    }
    if (sameLaunch(target, r.proc)) {
      r.procExit = code;
      // A restart in flight settles the pane itself; a stopped one (or none) leaves it to this exit.
      return r.op && !r.stopped ? 'record' : 'apply';
    }
    return 'ignore';
  }

  /** The exit seen for `op`'s process, if any. */
  exitOf(id: string, op: LaunchId): number | undefined {
    const r = this.panes.get(id);
    return r && sameLaunch(r.proc, op) ? r.procExit : undefined;
  }

  /** Is `launch`'s output still the pane's (output of a replaced process, still queued in the window, is dropped)? */
  shows(id: string, launch: LaunchId): boolean {
    const r = this.panes.get(id);
    return !!r && sameLaunch(r.proc, launch);
  }

  /**
   * `op` failed (refused by Rust, or nothing could be started): the pane falls back to its previous process. What it shows
   * then: the exit already seen for that process, else Rust's view (still running: its output and exit keep counting), else
   * exited. Only while `op` is still the current attempt.
   */
  fallback(id: string, op: LaunchId, previous: Previous): Settle {
    const r = this.panes.get(id);
    if (!r || !sameLaunch(r.op, op)) return { kind: 'exited', code: -1 };
    if (sameLaunch(r.proc, op)) { r.op = r.proc; return { kind: 'exited', code: r.procExit ?? -1 }; } // its own process failed
    if (previous.kind === 'running' && previous.launch && previous.launch.page !== this.page) {
      // A process of an earlier page (before a reload): this page never attached to it and cannot show it, so the pane is not
      // reported as running on it.
      r.op = r.proc;
      return { kind: 'exited', code: -1 };
    }
    if (previous.kind === 'running' && previous.launch && !sameLaunch(previous.launch, r.proc)) {
      r.proc = previous.launch; // a process the window had lost track of
      r.procExit = undefined;
    }
    r.op = r.proc;
    if (r.proc && r.procExit !== undefined) return { kind: 'exited', code: r.procExit };
    if (previous.kind === 'running' && r.proc) return { kind: 'running' };
    return { kind: 'exited', code: previous.kind === 'exited' ? previous.code : r.procExit ?? -1 };
  }
}

/** A `pty_spawn` rejection, whatever its shape: the structured error of this version, or a plain message (the browser demo,
 *  a Tauri error), treated as a failure that left nothing running. */
export function spawnFailure(e: unknown): SpawnFailure {
  const o = e as { kind?: unknown; message?: unknown; previous?: unknown } | null;
  if (o && typeof o === 'object' && typeof o.message === 'string') {
    if (o.kind === 'obsolete') return { kind: 'obsolete', message: o.message };
    if (o.kind === 'refused') return { kind: 'refused', message: o.message, previous: previousOf(o.previous) };
    if (o.kind === 'failed') return { kind: 'failed', message: o.message };
  }
  return { kind: 'failed', message: e instanceof Error ? e.message : String(e) };
}

function previousOf(p: unknown): Previous {
  const o = p as { kind?: unknown; code?: unknown; launch?: unknown } | null;
  if (o && o.kind === 'running') {
    const l = o.launch as Partial<LaunchId> | null | undefined;
    return { kind: 'running', launch: l && typeof l.page === 'string' && typeof l.seq === 'number' ? { page: l.page, seq: l.seq } : null };
  }
  if (o && o.kind === 'exited' && typeof o.code === 'number') return { kind: 'exited', code: o.code };
  return { kind: 'none' };
}

/** The steps of one attempt, injected (terminals.ts passes the real IPC). */
export interface LaunchSteps {
  /** Launch preparations (`beforeSpawn`): never rejects. */
  prepare(): Promise<void>;
  /** Optional, synchronous, after every other wait and right before the new process replaces the old one: false = nothing is
   *  launched and the old process stays (`cancelled: declined`). */
  proceed?(): boolean;
  /** Synchronous: the pane shows "starting" (and the restart banner). An attempt begun at entry calls it before `prepare`; a
   *  reserved one (with `proceed`) only once it really goes ahead, after `prepare` and `proceed`. */
  starting(): void;
  /** `pty_spawn` for `op`; rejects with whatever Rust says (see `spawnFailure`). */
  spawn(op: LaunchId): Promise<void>;
  /** `pty_attach` for `op`: resolves with the exit code if the process already ended; rejects when the process there is
   *  another launch's. */
  attach(op: LaunchId): Promise<number | null | undefined>;
  /** Ends `op`'s own process if it is still there (conditional on its launch id: never a newer process). */
  retire(op: LaunchId): void;
  // Settling: each outcome calls at most one of these.
  running(): void;
  exited(code: number): void;
  /** Nothing of this attempt runs; `settle` is what the pane shows (see `PaneLaunches.fallback`). */
  failed(error: string, settle: Settle): void;
}

/**
 * Runs one attempt to its outcome. `from` is an attempt begun at entry (`L.begin`: it supersedes any pending one at once) or,
 * for an attempt that may still decline (`proceed`), a reservation (`L.reserve`): it begins only after its preparations and
 * `proceed`, so declining never cancels an attempt already in flight. The pane's state is settled for running, exited and
 * failed. A cancelled attempt settles nothing: a superseded one leaves the pane to the newer attempt, a closed one has no pane,
 * a stopped one was settled by whoever stopped it, and a declined or reserved one never touched the pane. A process the
 * attempt started and nobody will attach is retired.
 */
export async function runLaunch(L: PaneLaunches, id: string, from: LaunchStart, steps: LaunchSteps): Promise<LaunchOutcome> {
  let op: LaunchId;
  let why: CancelReason | null;
  if (isTicket(from)) {
    // May still decline: nothing is superseded and nothing is shown until the preparations and `proceed` pass.
    await steps.prepare();
    why = L.lostTicket(id, from);
    if (why) return { kind: 'cancelled', launch: null, reason: why };
    if (steps.proceed && !steps.proceed()) return { kind: 'cancelled', launch: null, reason: 'declined' };
    const begun = L.begin(id, from.life);
    if (!begun) return { kind: 'cancelled', launch: null, reason: 'closed' };
    op = begun;
    steps.starting(); // same tick as the begin and the spawn below
  } else {
    // Begun at entry: nothing can decline it (an attempt with `proceed` comes as a reservation).
    op = from;
    steps.starting(); // "starting" while it prepares (a first launch is shown as such)
    await steps.prepare();
    why = L.lost(id, op);
    if (why) return { kind: 'cancelled', launch: op, reason: why };
  }
  return runBegun(L, id, op, steps);
}

/** The rest of an attempt once it owns the pane: spawn, attach, outcome. */
async function runBegun(L: PaneLaunches, id: string, op: LaunchId, steps: LaunchSteps): Promise<LaunchOutcome> {
  const cancel = (reason: CancelReason, spawned: boolean): LaunchOutcome => {
    if (spawned && reason !== 'closed') steps.retire(op); // closed: `pty_close` already took it
    return { kind: 'cancelled', launch: op, reason };
  };
  const fail = (error: string, previous: Previous): LaunchOutcome => {
    const settle = L.fallback(id, op, previous);
    steps.failed(error, settle);
    return { kind: 'failed', launch: op, error, settle };
  };
  let why: CancelReason | null;
  try {
    await steps.spawn(op);
  } catch (e) {
    const f = spawnFailure(e);
    if (f.kind === 'failed') L.procGone(id, op); // Rust had already removed the previous process: no exit comes for it
    why = L.lost(id, op);
    if (why) {
      // Stopped while this spawn failed: nothing runs any more, and no exit will settle the pane.
      if (why === 'stopped' && f.kind === 'failed') steps.exited(-1);
      return cancel(why, false);
    }
    return fail(f.message, f.kind === 'refused' ? f.previous : { kind: 'none' });
  }
  L.spawned(id, op);
  why = L.lost(id, op);
  if (why) return cancel(why, true);
  let code: number | null | undefined;
  try {
    code = await steps.attach(op);
  } catch (e) {
    why = L.lost(id, op);
    if (why) return cancel(why, true);
    steps.retire(op); // a process nobody can show
    return fail(e instanceof Error ? e.message : String(e), { kind: 'none' });
  }
  why = L.lost(id, op);
  if (why) return cancel(why, true);
  const seen = L.exitOf(id, op);
  if (seen !== undefined) return { kind: 'exited', launch: op, code: seen }; // the exit event already settled it
  if (code !== null && code !== undefined) {
    L.onExit(id, op, code);
    steps.exited(code);
    return { kind: 'exited', launch: op, code };
  }
  steps.running();
  return { kind: 'running', launch: op };
}

// ---------- store decisions (pure, so they are tested) ----------

/** What the store saw of a pane right before an attempt reset it (`onOutput(id, false)`): kept until the attempt settles. */
export interface PreLaunch {
  output?: boolean;
  startedAt?: number;
  firstOutputAt?: number;
  /** The pane was asleep (hibernated or detached): the attempt is a wake. */
  sleep?: string;
}

/**
 * A failed attempt (audit TERM-11): what the pane goes back to. With its previous process still running, the live fields that
 * process had (its output already seen: an SSH pane must not stay on "connecting…"). With nothing running: exited with the
 * code, and a failed wake goes back to sleep (so the exit is not read as a drop, and the panel offers to wake it again).
 */
export function afterFailedLaunch(pre: PreLaunch | undefined, settle: Settle):
  { live: { state: 'running' | 'exited'; code?: number; output?: boolean; startedAt?: number; firstOutputAt?: number }; sleep?: string } {
  if (settle.kind === 'running') {
    return { live: { state: 'running', code: undefined, output: pre?.output ?? true, startedAt: pre?.startedAt, firstOutputAt: pre?.firstOutputAt } };
  }
  return { live: { state: 'exited', code: settle.code, output: pre?.output }, sleep: pre?.sleep };
}

/** The identity a store restart took when it was asked for (before a host-key dialog, a conversation lookup…). */
export interface RestartTicket { life: number | undefined; seq: number }

/**
 * Does a store restart still go ahead after its awaits? Not when the pane was closed or opened again (another life), restarted
 * again (a newer ticket), or put to sleep meanwhile (unless the restart is the wake itself). Was checked only for Codex and
 * opencode panes before (TERM-02).
 */
export function restartStillWanted(t: RestartTicket, now: { exists: boolean; life: number | undefined; seq: number; asleep: boolean; wake: boolean }): boolean {
  return now.exists && t.life !== undefined && now.life === t.life && now.seq === t.seq && (!now.asleep || now.wake);
}
