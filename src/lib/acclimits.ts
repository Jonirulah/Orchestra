// Limit marks and remote usage per account, kept across restarts. Pure module (tested with node --test).
//
// Two maps, saved in `state.json` under `accountLimits` (no secret: account ids, percentages and times):
// - `limitedUntil`: an account whose usage-limit notice was seen on screen counts as limited until this time (epoch s), so
//   the rotation and the account menus still skip / mark it after Orchestra restarts.
// - `remoteQuota`: the 5 h / 7 d windows a Claude on an SSH host reported for its account (OSC 7502). Token-only accounts
//   have no quota file, so without this their bars would start empty after every restart. The quota files still win when
//   they are newer (`mergeQuota`).
// The file is local state, so it is validated like any saved state: only known account ids, finite numbers in range, nothing
// expired or stale, and a cap on the number of entries.
import { exhausted, fmtWhen } from './policy.ts';
import { t } from './i18n.ts';
import type { Quota } from './policy.ts';
import { freesAt, withLimitNotice } from './autorotate.ts';
import type { RemoteQuota } from './remoteclaudehub.ts';
import type { QuotaWindow } from './remoteclaude.ts';

export interface AccountLimits {
  /** Account id -> epoch s until which it counts as limited (a limit notice was seen). */
  limitedUntil: Record<string, number>;
  /** Account id -> the windows its remote Claude reported, and when (`at`, epoch s). */
  remoteQuota: Record<string, RemoteQuota>;
}

/** At most this many entries per map (more accounts than that is not a real setup). */
export const LIMITS_CAP = 200;
/** A limit mark further away than this is not a usage limit (the weekly window is the longest). */
export const MAX_LIMIT_AHEAD_SEC = 8 * 86_400;
/** A remote report older than this says nothing useful any more (every window has renewed since). */
export const MAX_QUOTA_AGE_SEC = 8 * 86_400;

const goodId = (v: unknown): v is string => typeof v === 'string' && /^[A-Za-z0-9][A-Za-z0-9_.-]{0,79}$/.test(v);
const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v);
const finite = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);

/** A saved window: `used` clamped to 0..100, `resetsAt` no earlier than 2001 and at most 8 days after the report (`at`): the
 *  weekly window is the longest, so a report that says otherwise (a host can print anything) is not kept. */
function window(v: unknown, at: number): QuotaWindow | undefined {
  if (!isObj(v) || !finite(v.used) || !finite(v.resetsAt)) return undefined;
  if (v.resetsAt < 1e9 || v.resetsAt > at + MAX_LIMIT_AHEAD_SEC) return undefined;
  return { used: Math.max(0, Math.min(100, v.used)), resetsAt: Math.floor(v.resetsAt) };
}

/** One saved remote report -> a valid one, or undefined (no window, no time, from the future or too old). */
export function cleanRemoteQuota(v: unknown, nowSec: number): RemoteQuota | undefined {
  if (!isObj(v) || !finite(v.at)) return undefined;
  const at = Math.floor(v.at);
  if (at > nowSec + 86_400 || at < nowSec - MAX_QUOTA_AGE_SEC) return undefined;
  const fiveHour = window(v.fiveHour, at);
  const sevenDay = window(v.sevenDay, at);
  if (!fiveHour && !sevenDay) return undefined;
  return { ...(fiveHour ? { fiveHour } : {}), ...(sevenDay ? { sevenDay } : {}), at };
}

/**
 * Saved `accountLimits` -> valid maps. Only ids in `knownIds` (folder Claude accounts and token-only ones) are kept; a limit mark
 * must still be ahead and at most `MAX_LIMIT_AHEAD_SEC` away; a remote report must pass `cleanRemoteQuota`. Older states have
 * no key: empty maps.
 */
export function normalizeLimits(raw: unknown, knownIds: Iterable<string>, nowSec: number): AccountLimits {
  const known = new Set(knownIds);
  const out: AccountLimits = { limitedUntil: {}, remoteQuota: {} };
  if (!isObj(raw)) return out;
  if (isObj(raw.limitedUntil)) {
    for (const [id, until] of Object.entries(raw.limitedUntil)) {
      if (Object.keys(out.limitedUntil).length >= LIMITS_CAP) break;
      if (!goodId(id) || !known.has(id) || !finite(until)) continue;
      if (until > nowSec && until <= nowSec + MAX_LIMIT_AHEAD_SEC) out.limitedUntil[id] = Math.floor(until);
    }
  }
  if (isObj(raw.remoteQuota)) {
    for (const [id, q] of Object.entries(raw.remoteQuota)) {
      if (Object.keys(out.remoteQuota).length >= LIMITS_CAP) break;
      if (!goodId(id) || !known.has(id)) continue;
      const c = cleanRemoteQuota(q, nowSec);
      if (c) out.remoteQuota[id] = c;
    }
  }
  return out;
}

/** What an account menu shows about an account's limit: limited (by its quota or a notice seen) and when it frees up
 *  (epoch s; null = unknown). */
export interface LimitState { limited: boolean; freesAt: number | null }

export function limitState(q: Quota | undefined, limitedUntil: number | undefined, nowSec: number): LimitState {
  const marked = withLimitNotice(q, limitedUntil, nowSec);
  if (!exhausted(marked, nowSec)) return { limited: false, freesAt: null };
  const at = freesAt(marked, nowSec);
  return { limited: true, freesAt: Number.isFinite(at) ? at : null };
}

/** The note an account menu shows for an account ("limited until Mon 14:30", "limited"), or undefined when it is free. */
export function limitText(st: LimitState): string | undefined {
  if (!st.limited) return undefined;
  return st.freesAt !== null ? t('ctx.limit.until', { time: fmtWhen(st.freesAt) }) : t('ctx.limit.limited');
}
