// How an SSH pane that drops, reconnects or gives up looks. Pure module (no Svelte or Tauri): tested with node --test.
// sshconn.ts keeps the state (drop in progress, countdown, giving up); here we only decide what to paint and with what text.
import { t, type Key } from './i18n.ts';
import type { Reason } from './reconnect.ts';

/** Drop streak in progress: from the first drop until the return is confirmed (or it gives up). */
export interface DownView {
  /** When it dropped (ms). */
  since: number;
  /** Attempt in progress or announced (1 = first). */
  attempt?: number;
}

/** Why it gave up, already classified for display. */
export type DropCause = 'auth' | 'hostkey' | 'dns' | 'refused' | 'timeout' | 'unreachable' | 'closed' | 'max' | 'paused';

export interface GaveUpView {
  cause: DropCause;
  /** Attempts made. */
  attempt: number;
  /** When it gave up (ms). */
  at: number;
  /** When the drop started (ms). */
  since: number;
}

/** Visual state of an SSH pane. */
export type SshLook =
  | 'none'          // not SSH
  | 'up'            // running (or starting for the first time)
  | 'deciding'      // just exited; deciding within a few milliseconds whether to retry
  | 'waiting'       // down, counting down to the next attempt
  | 'retrying'      // down, attempt launched, not confirmed yet
  | 'gaveup'        // gave up: red strip with the reason
  | 'exited';       // ended without reconnection (normal exit, wrong password at startup…)

export interface LookIn {
  kind: string;
  state: 'starting' | 'running' | 'exited' | undefined;
  /** Countdown (from sshconn): pending = deciding. */
  reconnecting?: { pending?: boolean } | undefined;
  down?: DownView | undefined;
  gaveUp?: GaveUpView | undefined;
}

export function sshLook(i: LookIn): SshLook {
  if (i.kind !== 'ssh') return 'none';
  if (i.gaveUp) return 'gaveup';
  if (i.reconnecting) return i.reconnecting.pending ? 'deciding' : 'waiting';
  if (i.down) return i.state === 'exited' ? 'deciding' : 'retrying';
  return i.state === 'exited' ? 'exited' : 'up';
}

/** Does the veil go over the terminal? (any drop state; "deciding" only if it was already down, so a normal exit doesn't flash). */
export function veiled(look: SshLook, wasDown: boolean): boolean {
  return look === 'waiting' || look === 'retrying' || look === 'gaveup' || (look === 'deciding' && wasDown);
}

/** Color of the warning dot: amber while trying, red if it gave up; null = no dot. */
export function dotOf(look: SshLook, wasDown: boolean): 'amber' | 'red' | null {
  if (look === 'gaveup') return 'red';
  if (look === 'waiting' || look === 'retrying' || (look === 'deciding' && wasDown)) return 'amber';
  return null;
}

/** The worst of several panes (for the tab and the host row): red beats amber. */
export function worstDot(dots: ('amber' | 'red' | null)[]): 'amber' | 'red' | null {
  return dots.includes('red') ? 'red' : dots.includes('amber') ? 'amber' : null;
}

/** Fraction of the wait already elapsed (0..1) for the thin countdown bar. */
export function countdownFrac(rc: { delaySec: number; at: number }, now: number): number {
  const total = rc.delaySec * 1000;
  if (!(total > 0)) return 1;
  const left = rc.at - now;
  return Math.min(1, Math.max(0, 1 - left / total));
}

/** Short, readable duration: "38 s", "2 min 5 s", "1 h 3 min". */
export function fmtDowntime(ms: number): string {
  const s = Math.max(0, Math.round((Number.isFinite(ms) ? ms : 0) / 1000));
  if (s < 60) return `${s} s`;
  const m = Math.floor(s / 60);
  if (m < 60) { const r = s % 60; return r ? `${m} min ${r} s` : `${m} min`; }
  const h = Math.floor(m / 60);
  const rm = m % 60;
  return rm ? `${h} h ${rm} min` : `${h} h`;
}

/** Local time "17:42". */
export function fmtClock(at: number): string {
  const d = new Date(at);
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
}

/** Text of the separator written to the terminal on return: "── reconnected 17:42 · down 38 s ──". */
export function separatorText(at: number, downMs: number): string {
  return t('attention.ssh.separator', { time: fmtClock(at), dur: fmtDowntime(downMs) });
}

/** Classifies the end of ssh's output (and the reason for the decision) into a readable motive. */
export function dropCause(tail: string, reason: Reason | 'paused'): DropCause {
  if (reason === 'paused') return 'paused';
  if (/Host key verification failed|REMOTE HOST IDENTIFICATION HAS CHANGED/i.test(tail)) return 'hostkey';
  if (/Permission denied|Too many authentication failures|No more authentication methods/i.test(tail) || reason === 'auth-failed') return 'auth';
  if (/Could not resolve hostname|Name or service not known|nodename nor servname|No such host/i.test(tail)) return 'dns';
  if (/Connection refused/i.test(tail)) return 'refused';
  if (/timed out/i.test(tail)) return 'timeout';
  if (/Network is unreachable|No route to host|Host is unreachable/i.test(tail)) return 'unreachable';
  if (/Connection (closed|reset)|Broken pipe|kex_exchange_identification/i.test(tail)) return 'closed';
  return 'max';
}

const CAUSE_KEY: Record<Exclude<DropCause, 'paused'>, Key> = {
  auth: 'attention.ssh.cause.auth',
  hostkey: 'attention.ssh.cause.hostkey',
  dns: 'attention.ssh.cause.dns',
  refused: 'attention.ssh.cause.refused',
  timeout: 'attention.ssh.cause.timeout',
  unreachable: 'attention.ssh.cause.unreachable',
  closed: 'attention.ssh.cause.closed',
  max: 'attention.ssh.cause.max',
};

/** Red strip text: "Reconnection abandoned after 3 attempts: the network doesn't answer (timed out)". */
export function gaveUpText(g: GaveUpView): string {
  if (g.cause === 'paused') return t('attention.ssh.paused');
  const why = t(CAUSE_KEY[g.cause]);
  return g.attempt === 1 ? t('attention.ssh.gaveUpOne', { why }) : t('attention.ssh.gaveUp', { n: g.attempt, why });
}
