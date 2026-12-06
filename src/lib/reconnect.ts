// Automatic reconnection of SSH panes. Pure module (no Svelte or Tauri): tested with node --test.
// It only decides; the store schedules the timer and reuses the "Restart" path (fingerprint, vault, refreshSshSpec).

/** Which exit codes trigger reconnection: any ≠ 0, or only 255 (ssh connection errors). */
export const RECONNECT_CODES = ['nonzero', '255'] as const;
export type ReconnectCodes = (typeof RECONNECT_CODES)[number];

/** Everything that can be adjusted (Settings → SSH). The functions below have no constants of their own: they receive this. */
export interface ReconnectOpts {
  /** Maximum attempts per streak; 0 = no limit. */
  maxAttempts: number;
  /** Wait before the first attempt (s). */
  firstDelaySec: number;
  /** Each wait is "factor" times the previous one (1 = fixed). */
  factor: number;
  /** Wait cap (s). */
  maxDelaySec: number;
  /** Seconds the session must have lasted (since its first output) for its drop to count as "it dropped". */
  minUpSec: number;
  codes: ReconnectCodes;
}

/** Default values (the same as `DEFAULTS` in settings.ts; a test watches it): waits 2, 4, 8, 16, 30, 30, 30, 30. */
export const DEFAULT_RECONNECT: ReconnectOpts = { maxAttempts: 8, firstDelaySec: 2, factor: 2, maxDelaySec: 30, minUpSec: 10, codes: 'nonzero' };

/** Extracts the options from the settings. */
export function reconnectOptsOf(s: {
  sshReconnectMaxAttempts: number; sshReconnectFirstDelaySec: number; sshReconnectFactor: number;
  sshReconnectMaxDelaySec: number; sshReconnectMinUpSec: number; sshReconnectCodes: ReconnectCodes;
}): ReconnectOpts {
  return {
    maxAttempts: s.sshReconnectMaxAttempts, firstDelaySec: s.sshReconnectFirstDelaySec, factor: s.sshReconnectFactor,
    maxDelaySec: s.sshReconnectMaxDelaySec, minUpSec: s.sshReconnectMinUpSec, codes: s.sshReconnectCodes,
  };
}

/** Wait (s) before attempt `attempt` (1 = first): first × factor^(n−1), capped. Always ≥ 1 s. */
export function backoff(attempt: number, o: ReconnectOpts = DEFAULT_RECONNECT): number {
  const n = Number.isFinite(attempt) ? Math.max(1, Math.floor(attempt)) : 1;
  const raw = o.firstDelaySec * Math.pow(o.factor, n - 1);
  return Math.max(1, Math.round(Math.min(o.maxDelaySec, raw)));
}

export type Reason =
  | 'ok'
  | 'not-ssh'
  | 'disabled'
  | 'user'
  | 'clean-exit'
  | 'other-code'
  | 'short-session'
  | 'auth-failed'
  | 'max-attempts';

export interface DecideIn {
  kind: string;
  /** Process exit code (undefined = unknown). */
  code: number | undefined;
  /** Seconds the session lasted since its first output (or since launch if there was none). */
  upSec: number;
  /** The user asked for it (close, Restart, account change, Cancel). */
  userInitiated: boolean;
  enabled: boolean;
  /** Retries already made in this streak (0 = the first drop). */
  attempt: number;
  /** The end of ssh's output says "Permission denied", changed fingerprint, etc.: retrying is useless. */
  authFailed?: boolean;
}

export interface Decision {
  reconnect: boolean;
  delaySec: number;
  reason: Reason;
  /** Number of this attempt (1..maxAttempts) if it reconnects; otherwise, the counter that came in. */
  attempt: number;
}

/**
 * Should it reconnect?
 * - SSH only, with the setting on, with code ≠ 0 (an `exit` typed by the user exits with 0; with `codes: '255'` only 255) and without the user asking for it.
 * - The first drop requires the session to have been up ≥ `minUpSec`: wrong password, unknown host or refused connection exit right away and aren't repeated.
 * - Within a streak (already retrying) a quick failure is normal (the network is still down): the backoff continues up to the cap.
 * - A session that lasts ≥ `minUpSec` again closes the streak: the counter goes back to 0.
 * - Cap of `maxAttempts` attempts (0 = no cap); after that the pane stays in the usual "ended" state.
 */
export function decide(i: DecideIn, o: ReconnectOpts = DEFAULT_RECONNECT): Decision {
  const stop = (reason: Reason, attempt = i.attempt): Decision => ({ reconnect: false, delaySec: 0, reason, attempt });
  if (i.kind !== 'ssh') return stop('not-ssh');
  if (!i.enabled) return stop('disabled');
  if (i.userInitiated) return stop('user');
  if (i.code === undefined || i.code === 0) return stop('clean-exit');
  if (o.codes === '255' && i.code !== 255) return stop('other-code');
  const sessionWasUp = i.upSec >= o.minUpSec;
  const attempt = sessionWasUp ? 0 : Math.max(0, Math.floor(i.attempt) || 0);
  if (i.authFailed) return stop('auth-failed', attempt);
  if (attempt === 0 && !sessionWasUp) return stop('short-session', 0);
  if (o.maxAttempts > 0 && attempt >= o.maxAttempts) return stop('max-attempts', attempt);
  return { reconnect: true, delaySec: backoff(attempt + 1, o), reason: 'ok', attempt: attempt + 1 };
}

/** ssh output endings for which retrying is useless (or dangerous: locking the account). */
const FATAL = /Permission denied|Host key verification failed|REMOTE HOST IDENTIFICATION HAS CHANGED|Too many authentication failures|No more authentication methods/i;

/** Are the terminal's last lines an authentication / fingerprint failure? */
export function isAuthFailure(tail: string): boolean {
  return FATAL.test(tail);
}
