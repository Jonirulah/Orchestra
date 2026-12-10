// Automatic account rotation when a Claude pane hits its usage limit. Pure module (tested with node --test).
//
// Three parts:
// - Detector: the limit notices Claude Code prints, and the reset time they carry. The patterns and the time parsing are
//   ported from Agentrium (MIT, see THIRD_PARTY_NOTICES.md).
// - Choice: which account to continue on (`nextAccountOnLimit`), the account policy of `policy.ts` without the exhausted ones.
// - Trigger: a per-pane state machine (`watch*`) that decides WHEN a notice on screen is a new one, so a notice that is
//   only scrollback (the old screen after a relaunch, the conversation `--resume` draws again, the replay when re-attaching)
//   never switches the account.
import { exhausted, pickAccount } from './policy.ts';
import { chooseForTag } from './acctags.ts';
import type { AccountTag } from './acctags.ts';
import type { AccountPolicy, Candidate, PolicyAccount, Quota } from './policy.ts';
import type { Account } from './model.ts';

// ---------- detector ----------

/**
 * The limit notices Claude Code prints, with the box glyphs that may precede them, anchored at the start of the line so a
 * conversation that merely talks about limits does not count:
 *   "Claude usage limit reached. Your limit will reset at 5pm" (older: "Claude AI usage limit reached|1767225600")
 *   "5-hour limit reached ∙ resets 3pm", "Weekly limit reached ∙ resets Oct 20, 3pm"
 *   "You've hit your limit · resets 3pm (Europe/Madrid)"
 */
export const LIMIT_PATTERNS: readonly RegExp[] = [
  /^(?:[│|⎿■●•·✗✕!⚠]\s*)*Claude (?:AI )?usage limit reached\b/i,
  /^(?:[│|⎿■●•·✗✕!⚠]\s*)*(?:\d+-hour|weekly|opus weekly|sonnet weekly|session|daily)\s+limit reached\b/i,
  /^(?:[│|⎿■●•·✗✕!⚠]\s*)*You(?:'|’)ve hit your (?:usage |session |weekly |5-hour )?limit\b/i,
];

/** Longer lines are prose (or something else), never the notice. */
export const MAX_LINE = 240;

/** Is this one line a limit notice? */
export function isLimitLine(raw: string): boolean {
  const line = raw.trim();
  return line.length > 0 && line.length <= MAX_LINE && LIMIT_PATTERNS.some((re) => re.test(line));
}

/** All the limit notices in these lines, in order (trimmed). */
export function limitLines(lines: readonly string[]): string[] {
  return lines.filter(isLimitLine).map((l) => l.trim());
}

/** The last limit notice in these lines, or null. */
export function findUsageLimitLine(lines: readonly string[]): string | null {
  for (let i = lines.length - 1; i >= 0; i--) if (isLimitLine(lines[i] ?? '')) return lines[i].trim();
  return null;
}

/** When the time can't be read from the notice, the account counts as limited for this long (the 5-hour window). */
export const DEFAULT_LIMIT_MS = 5 * 60 * 60 * 1000;

/**
 * Reset time of a notice: "|1767225600" (epoch seconds, older Claude Code), "try again in 2 hours 5 minutes", "resets at 3:30 pm",
 * "resets 3pm" (local time, the next occurrence). `null` if there is none ("resets Oct 20, 3pm" is not read: no date parsing).
 */
export function parseResetTime(message: string, now: Date = new Date()): Date | null {
  const lower = message.toLowerCase();
  const epoch = /\|\s*(\d{10})\b/.exec(lower);
  if (epoch) {
    const at = Number(epoch[1]) * 1000;
    // A time in the past or more than 8 days away is not a usage reset (the weekly window is the longest).
    if (at > now.getTime() && at - now.getTime() <= 8 * 86_400_000) return new Date(at);
  }
  const rel = /\bin\s+(?:(\d+)\s*h(?:ours?|rs?)?)?\s*(?:(\d+)\s*m(?:in(?:ute)?s?)?)?/g;
  for (const c of lower.matchAll(rel)) {
    const h = Number(c[1] ?? 0);
    const m = Number(c[2] ?? 0);
    if ((h > 0 || m > 0) && h <= 24 * 8) return new Date(now.getTime() + (h * 60 + m) * 60_000);
  }
  const abs = /(?:resets?|again)\s+(?:at\s+)?(\d{1,2})(?::(\d{2}))?\s*(am|pm)?/.exec(lower);
  if (!abs) return null;
  let hour = Number(abs[1]);
  const minute = Number(abs[2] ?? 0);
  const ampm = abs[3];
  if (ampm === 'pm' && hour < 12) hour += 12;
  else if (ampm === 'am' && hour === 12) hour = 0;
  else if (!ampm && abs[2] === undefined) return null; // a bare number is not a time
  if (hour > 23 || minute > 59) return null;
  const at = new Date(now);
  at.setHours(hour, minute, 0, 0);
  if (at.getTime() <= now.getTime()) at.setDate(at.getDate() + 1);
  return at;
}

/** Until when an account counts as limited after this notice. */
export function limitUntil(message: string, now: Date = new Date()): Date {
  return parseResetTime(message, now) ?? new Date(now.getTime() + DEFAULT_LIMIT_MS);
}

/**
 * Until when (epoch s) an account counts as limited after this notice: the time it gives; for a weekly notice without a readable
 * time ("resets Oct 20, 3pm"), the end of the account's 7-day window when known; otherwise 5 h.
 */
export function limitUntilSec(message: string, sevenDayResetsAt: number | undefined, now: Date = new Date()): number {
  const nowSec = now.getTime() / 1000;
  const at = parseResetTime(message, now);
  if (at) return Math.floor(at.getTime() / 1000);
  if (/weekly/i.test(message) && sevenDayResetsAt !== undefined && sevenDayResetsAt > nowSec) return Math.floor(sevenDayResetsAt);
  return Math.floor((now.getTime() + DEFAULT_LIMIT_MS) / 1000);
}

// ---------- choice ----------

/** A quota with the limit seen on screen added as an active 100 % limit until `until` (epoch s), so `exhausted` and
 *  `nextReset` count it like any other window. Without a notice (or already past) the quota is returned as is. */
export function withLimitNotice(q: Quota | undefined, until: number | undefined, now: number): Quota | undefined {
  if (until === undefined || !(until > now)) return q;
  return { ...q, limits: [...(q?.limits ?? []), { kind: 'notice', percent: 100, resetsAt: until, active: true }] };
}

export type RotationChoice<A extends PolicyAccount = Account> =
  | { kind: 'switch'; acc: A; reason: string }
  /** No other account is free. `soonest` = the one that frees up first (it may be the exhausted one) and when (epoch s,
   *  Infinity if unknown); absent when no account has a session. */
  | { kind: 'none'; soonest?: { acc: A; at: number } };

/** When an exhausted quota frees up: the LAST reset among its exhausted windows (a free 5 h window that resets soon does not
 *  help while the weekly one is at 100 %). Not exhausted: `now`. No date: Infinity. */
export function freesAt(q: Quota | undefined, now: number): number {
  const ws = [q?.fiveHour, q?.sevenDay, ...(q?.limits ?? []).filter((l) => l.active).map((l) => ({ used: l.percent, resetsAt: l.resetsAt }))]
    .filter((w): w is { used: number; resetsAt: number } => !!w && w.used >= 99 && w.resetsAt > now);
  return ws.length ? Math.max(...ws.map((w) => w.resetsAt)) : exhausted(q, now) ? Infinity : now;
}

/**
 * Which account a pane continues on when `fromId` hits its limit: the account policy of `policy.ts` (manual counts as
 * round-robin, starting after `fromId`) among the signed-in Claude accounts, never `fromId` and never one that is exhausted by
 * its quota or by a limit notice seen earlier (`limitedUntil`: account id -> epoch s). If every other account is exhausted it
 * does NOT pick one of them (relaunching into an exhausted account only shows the notice again): it says which one frees up
 * first. Takes the candidate list as given, so a caller can narrow it (e.g. to a group of accounts). `sameSub` = the accounts of
 * the same subscription as `fromId` (subgroups.ts): they share its quota, so they are out like `fromId` even without a mark.
 */
export function nextAccountOnLimit<A extends PolicyAccount = Account>(
  policy: AccountPolicy, cands: readonly Candidate<A>[], fromId: string,
  limitedUntil: Readonly<Record<string, number>>, now: number, sameSub: readonly string[] = [],
): RotationChoice<A> {
  const out = new Set([fromId, ...sameSub]);
  const marked = cands.map((c): Candidate<A> => {
    // The exhausted account (and its subscription) is out even if no time was recorded for it.
    const until = out.has(c.acc.id) ? (limitedUntil[c.acc.id] ?? limitedUntil[fromId] ?? now + DEFAULT_LIMIT_MS / 1000) : limitedUntil[c.acc.id];
    return { ...c, quota: withLimitNotice(c.quota, until, now) };
  });
  const pick = pickAccount(policy === 'manual' ? 'round-robin' : policy, marked, fromId, now);
  if (!pick) return { kind: 'none' };
  const chosen = marked.find((c) => c.acc.id === pick.acc.id);
  if (!out.has(pick.acc.id) && chosen && !exhausted(chosen.quota, now)) return { kind: 'switch', acc: pick.acc, reason: pick.reason };
  const soonest = marked.filter((c) => c.loggedIn).map((c) => ({ acc: c.acc, at: freesAt(c.quota, now) })).sort((a, b) => a.at - b.at)[0];
  return { kind: 'none', soonest };
}

/**
 * Same as `nextAccountOnLimit`, but inside a tag: the tag's queue and policy (`chooseForTag`) among its members in `cands`,
 * never `fromId` nor anything in `exclude` (e.g. accounts without a copy of the conversation), and never an exhausted one
 * (by quota or by a notice in `limitedUntil`). The caller decides which accounts are candidates (local panes: folder accounts).
 * When no other member is free it says which of them frees up first (none: no other signed-in member).
 */
export function nextAccountInTag<A extends PolicyAccount = Account>(
  tag: AccountTag, cands: readonly Candidate<A>[], fromId: string,
  limitedUntil: Readonly<Record<string, number>>, now: number, exclude: readonly string[] = [], sameSub: readonly string[] = [],
): RotationChoice<A> {
  const out = new Set([fromId, ...sameSub]);
  const marked = cands.map((c): Candidate<A> => {
    const until = out.has(c.acc.id) ? (limitedUntil[c.acc.id] ?? limitedUntil[fromId] ?? now + DEFAULT_LIMIT_MS / 1000) : limitedUntil[c.acc.id];
    return { ...c, quota: withLimitNotice(c.quota, until, now) };
  });
  const pick = chooseForTag(tag, marked, now, { exclude: [...out, ...exclude], after: fromId });
  if (pick && !pick.exhausted) return { kind: 'switch', acc: pick.acc, reason: pick.reason };
  // Which OTHER member frees up first (the pane's own account, and its subscription, is the one that just hit its limit).
  const members = new Set(tag.accounts);
  const soonest = marked.filter((c) => c.loggedIn && members.has(c.acc.id) && !out.has(c.acc.id))
    .map((c) => ({ acc: c.acc, at: freesAt(c.quota, now) })).sort((a, b) => a.at - b.at)[0];
  return { kind: 'none', soonest };
}

/** Forgets the limits whose time has passed (the map only grows with notices; this keeps it small). */
export function pruneLimited(limitedUntil: Readonly<Record<string, number>>, now: number): Record<string, number> {
  return Object.fromEntries(Object.entries(limitedUntil).filter(([, until]) => until > now));
}

// ---------- trigger ----------

/**
 * Per-pane state of the trigger. Nothing is armed until the user sends a prompt in the pane (Enter), and only the rows
 * below the place where the prompt was sent are read (an xterm marker, see `terminals.ts`), so a notice that was already on
 * screen (scrollback, the conversation `--resume` draws again, the replay when re-attaching) never counts. The arming lasts
 * one turn: once Claude has been idle for a while without a new notice, it disarms until the next prompt.
 */
export interface LimitWatch {
  /** A prompt was sent since the process started (or since the last action): a NEW notice may come. */
  armed: boolean;
  /** When it was armed (ms). */
  armedAt: number;
  /** Scans in a row that found Claude idle without a new notice, after `ARM_SETTLE_MS`. */
  idleScans: number;
  /** Notices below the prompt's mark when it was sent. */
  baseline: number;
  /** A new notice still to act on (deferred while Claude is busy or the prompt has unsent text), and when it was seen (ms). */
  pending: { line: string; at: number } | null;
  /** No action before this instant (ms). */
  cooldownUntil: number;
}

/** After an action, no other one in the same pane for this long (ms). */
export const LIMIT_COOLDOWN_MS = 30_000;
/** The turn of a prompt is over (disarm) after this long and `IDLE_SCANS_TO_DISARM` idle scans without a new notice. */
export const ARM_SETTLE_MS = 10_000;
export const IDLE_SCANS_TO_DISARM = 3;
/** A deferred notice older than this is dropped: the user carried on in that pane. */
export const PENDING_MAX_MS = 10 * 60_000;

export const freshWatch = (cooldownUntil = 0): LimitWatch =>
  ({ armed: false, armedAt: 0, idleScans: 0, baseline: 0, pending: null, cooldownUntil });

/** The process (re)started: nothing on screen counts until the next prompt. A pending notice belonged to the old process. */
export function watchLaunch(w: LimitWatch | undefined): LimitWatch {
  return freshWatch(w?.cooldownUntil ?? 0);
}

/** The user sent a prompt; `count` = notices below its mark right now (normally 0). A pending notice stays: the account is
 *  still limited, so a prompt sent to it is not answered anyway. */
export function watchSubmit(w: LimitWatch | undefined, count: number, now: number): LimitWatch {
  return { ...(w ?? freshWatch()), armed: true, armedAt: now, idleScans: 0, baseline: count };
}

export interface WatchScan {
  /** Notices below the prompt's mark now, and the last one (null if none). `count: null` = the mark is gone (the screen was
   *  cleared or the rows scrolled out of the scrollback): nothing below it can be told apart any more, so it disarms. */
  count: number | null;
  line: string | null;
  /** Claude says it is idle (waiting for a prompt): the only time it acts, so a busy turn is never cut. */
  idle: boolean;
  /** The user has text typed and not sent in the prompt (a relaunch would lose it). */
  draft: boolean;
  /** ms */
  now: number;
}

/** A scan of the pane: the new state and, when it is time to act, the notice to act on and when it was seen (otherwise null). */
export function watchScan(w: LimitWatch | undefined, s: WatchScan): { state: LimitWatch; act: { line: string; at: number } | null } {
  const cur = w ?? freshWatch();
  if (!cur.armed && !cur.pending) return { state: cur, act: null };
  let { armed, pending, idleScans } = cur;
  if (s.count === null) armed = false;
  else if (armed && s.count > cur.baseline && s.line) { pending = { line: s.line, at: s.now }; armed = false; idleScans = 0; }
  else if (armed && s.idle && s.now - cur.armedAt >= ARM_SETTLE_MS) {
    idleScans++;
    if (idleScans >= IDLE_SCANS_TO_DISARM) armed = false; // the turn ended without a notice
  } else if (armed && !s.idle) idleScans = 0;
  if (pending && s.now - pending.at > PENDING_MAX_MS) pending = null;
  if (!pending || !s.idle || s.draft || s.now < cur.cooldownUntil) return { state: { ...cur, armed, idleScans, pending }, act: null };
  return { state: freshWatch(s.now + LIMIT_COOLDOWN_MS), act: pending };
}
