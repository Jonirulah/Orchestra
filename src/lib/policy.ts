// Automatic account choice when CREATING a terminal. Pure module (tested with node --test).
import { providerOf } from './model.ts';
import type { Account } from './model.ts';
import { kindOf } from './agentkinds.ts';
import { t, tk } from './i18n.ts';

/** Usage of a quota window: `used` in 0..100, `resetsAt` in epoch seconds. */
export interface Window { used: number; resetsAt: number }
/** Extra limit (e.g. a model's weekly one) only known through the optional Anthropic query. `percent` in 0..100. */
export interface QuotaLimit { kind: string; percent: number; resetsAt: number; scope?: string; active: boolean }
export interface Quota { fiveHour?: Window; sevenDay?: Window; at?: number; limits?: QuotaLimit[] }

export type AccountPolicy = 'manual' | 'round-robin' | 'reset-soonest' | 'most-free';

/** A policy's title in the current language (call when painting, not at module level). */
export function policyLabel(id: AccountPolicy): string {
  switch (id) {
    case 'manual': return t('policy.manualLabel');
    case 'round-robin': return t('policy.roundRobinLabel');
    case 'reset-soonest': return t('policy.resetSoonestLabel');
    case 'most-free': return t('policy.mostFreeLabel');
  }
}

/** A policy's short explanation in the current language. */
export function policyHint(id: AccountPolicy): string {
  switch (id) {
    case 'manual': return t('policy.manualHint');
    case 'round-robin': return t('policy.roundRobinHint');
    case 'reset-soonest': return t('policy.resetSoonestHint');
    case 'most-free': return t('policy.mostFreeHint');
  }
}

/** Same shape as always (`p.label`, `p.hint`), but the texts are resolved when READ (getters), not on import. */
const policyEntry = (id: AccountPolicy): { id: AccountPolicy; label: string; hint: string } => ({
  id,
  get label() { return policyLabel(id); },
  get hint() { return policyHint(id); },
});
export const POLICIES: { id: AccountPolicy; label: string; hint: string }[] =
  (['manual', 'round-robin', 'reset-soonest', 'most-free'] as const).map(policyEntry);

/** What a policy needs of an account. Local accounts (`Account`) and SSH-only ones (sshonly.ts, for "Open Claude here")
 *  both fit; the policy never reads a folder. */
export interface PolicyAccount { id: Account['id']; name: Account['name']; provider: Account['provider'] }
export interface Candidate<A extends PolicyAccount = Account> { acc: A; loggedIn: boolean; quota?: Quota }
export interface Pick<A extends PolicyAccount = Account> { acc: A; reason: string }

const EXHAUSTED = 99;

/** Windows that count for choosing an account: 5 h, 7 d and the ACTIVE extra limits (the bottleneck may be a model's). */
function windows(q?: Quota): Window[] {
  const extra = (q?.limits ?? []).filter((l) => l.active).map((l): Window => ({ used: l.percent, resetsAt: l.resetsAt }));
  return [q?.fiveHour, q?.sevenDay, ...extra].filter((w): w is Window => !!w);
}

/** Exhausted = some window at the limit that hasn't renewed yet. */
export function exhausted(q: Quota | undefined, now: number): boolean {
  return windows(q).some((w) => w.used >= EXHAUSTED && w.resetsAt > now);
}

/** Next renewal (the window that resets first). No data: Infinity. */
export function nextReset(q: Quota | undefined, now: number): number {
  const t = windows(q).map((w) => w.resetsAt).filter((r) => r > now);
  return t.length ? Math.min(...t) : Infinity;
}

/** Bottleneck usage (the most spent window). No data: Infinity.
 *  With `now`, a window already renewed (resetsAt in the past) counts as 0 %. */
export function pressure(q: Quota | undefined, now?: number): number {
  const u = windows(q).map((w) => (now !== undefined && w.resetsAt <= now ? 0 : w.used));
  return u.length ? Math.max(...u) : Infinity;
}

/** Remaining time as short text: "38m", "2h 10m", "4d 3h"; already past: "now". */
export function fmtDuration(sec: number): string {
  if (!Number.isFinite(sec) || sec <= 0) return t('policy.durationNow');
  const m = Math.ceil(sec / 60);
  if (m < 60) return `${m}m`;
  if (m < 1440) return `${Math.floor(m / 60)}h ${m % 60}m`;
  return `${Math.floor(m / 1440)}d ${Math.floor((m % 1440) / 60)}h`;
}

function fmtReset(sec: number, now: number): string {
  return fmtDuration(sec - now);
}

export type UsageLevel = 'ok' | 'warn' | 'bad';
const DAYS = ['sun', 'mon', 'tue', 'wed', 'thu', 'fri', 'sat'];

/** Green < 60 %, amber 60-85 %, red > 85 %. */
export function usageLevel(pct: number): UsageLevel {
  return pct > 85 ? 'bad' : pct >= 60 ? 'warn' : 'ok';
}

/** Local instant as text: "Thu 14:05". */
export function fmtWhen(sec: number): string {
  const d = new Date(sec * 1000);
  const p = (n: number) => String(n).padStart(2, '0');
  return `${tk(`policy.day.${DAYS[d.getDay()]}`)} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

/** What a bar paints: percentage, color, countdown and tooltip. */
export interface WindowView { pct: number; level: UsageLevel; left: string; tip: string; expired: boolean }

/** A renewed window (resetsAt already past) counts as 0 % used. */
export function windowView(w: Window | undefined, now: number): WindowView | null {
  if (!w) return null;
  const expired = w.resetsAt <= now;
  const pct = expired ? 0 : Math.min(100, Math.max(0, w.used));
  const shown = Math.round(pct);
  return {
    pct, expired, level: usageLevel(pct),
    left: expired ? t('policy.window.reset') : fmtDuration(w.resetsAt - now),
    tip: expired ? t('policy.window.tipExpired') : t('policy.window.tip', { pct: shown, when: fmtWhen(w.resetsAt) }),
  };
}

/** Extra row: a model's weekly limit (e.g. Fable). */
export interface ExtraView { label: string; view: WindowView }

/** At most this many model rows per account (the sidebar is narrow). */
export const MAX_EXTRA_ROWS = 2;

/**
 * Extra rows: the model limits (`scope`) not renewed yet, most spent first, one per model, max `MAX_EXTRA_ROWS`.
 * They ALWAYS show, even when below the general weekly one: `active` (Anthropic's `is_active`) only says which limit rules
 * right now (with the weekly one at 100 % Fable's shows `active: false` even if it is also at 100 %), not whether the model is used.
 */
export function extraViews(q: Quota | undefined, now: number): ExtraView[] {
  const seen = new Set<string>();
  const out: ExtraView[] = [];
  for (const l of [...(q?.limits ?? [])].sort((a, b) => b.percent - a.percent)) {
    if (!l.scope || l.resetsAt <= now || seen.has(l.scope)) continue;
    const view = windowView({ used: l.percent, resetsAt: l.resetsAt }, now);
    if (!view) continue;
    seen.add(l.scope);
    out.push({ label: l.scope, view });
    if (out.length >= MAX_EXTRA_ROWS) break;
  }
  return out;
}

/** What to show for an account: with no window or limit at all = `null` (the caller decides the empty text). */
export function usageViews(q: Quota | undefined, now: number): { five: WindowView | null; seven: WindowView | null; extras: ExtraView[] } | null {
  const five = windowView(q?.fiveHour, now);
  const seven = windowView(q?.sevenDay, now);
  const extras = extraViews(q, now);
  return five || seven || extras.length ? { five, seven, extras } : null;
}

/** Returns the account to use, or null in manual mode / if none has a session. */
export function pickAccount<A extends PolicyAccount = Account>(policy: AccountPolicy, cands: Candidate<A>[], lastId: string | undefined, now: number): Pick<A> | null {
  if (policy === 'manual') return null;
  // Claude accounts only: Codex and opencode have no quota or policy (they're never chosen automatically).
  cands = cands.filter((c) => kindOf(providerOf(c.acc)).usage === 'claude'); // kinds: the quota source of the descriptor
  const logged = cands.filter((c) => c.loggedIn);
  if (!logged.length) return null;
  const free = logged.filter((c) => !exhausted(c.quota, now));

  // All exhausted: the one that frees up first.
  if (!free.length) {
    const c = [...logged].sort((a, b) => nextReset(a.quota, now) - nextReset(b.quota, now))[0];
    const r = nextReset(c.quota, now);
    return { acc: c.acc, reason: isFinite(r)
      ? t('policy.reason.allExhaustedIn', { name: c.acc.name, time: fmtReset(r, now) })
      : t('policy.reason.allExhausted', { name: c.acc.name }) };
  }

  // Circular order starting from the last one used (also breaks ties for the other policies).
  const idx = cands.findIndex((c) => c.acc.id === lastId);
  const rotated = [...cands.slice(idx + 1), ...cands.slice(0, idx + 1)].filter((c) => free.includes(c));

  if (policy === 'reset-soonest') {
    const best = [...rotated].sort((a, b) => nextReset(a.quota, now) - nextReset(b.quota, now))[0];
    const r = nextReset(best.quota, now);
    if (isFinite(r)) return { acc: best.acc, reason: t('policy.reason.resetsSoonest', { time: fmtReset(r, now) }) };
  }
  if (policy === 'most-free') {
    const best = [...rotated].sort((a, b) => pressure(a.quota, now) - pressure(b.quota, now))[0];
    const p = pressure(best.quota, now);
    if (isFinite(p)) return { acc: best.acc, reason: t('policy.reason.mostFree', { pct: Math.round(p) }) };
  }
  // round-robin, or no quota data to decide.
  const noData = policy !== 'round-robin';
  return { acc: rotated[0].acc, reason: noData ? t('policy.reason.roundRobinNoData') : t('policy.reason.roundRobin') };
}

// ---------- quota warnings (80 % and 95 % of the 5 h window) ----------

/** State remembered per account: which window (by its `resetsAt`) and the highest threshold already warned. */
export interface AlertState { resetsAt: number; level: 0 | 80 | 95 }

export function alertLevel(used: number): 0 | 80 | 95 {
  return used >= 95 ? 95 : used >= 80 ? 80 : 0;
}

/** Decides whether to warn. The first time an account is seen it's only recorded (no warning at startup);
 *  after that it warns once per threshold and window. `resetsAt` can wobble by a few seconds: <10 min = same window. */
export function nextAlert(prev: AlertState | undefined, w: Window, now: number): { state: AlertState; fire: 80 | 95 | null } {
  if (w.resetsAt <= now) return { state: { resetsAt: w.resetsAt, level: 0 }, fire: null };
  const lvl = alertLevel(w.used);
  if (!prev) return { state: { resetsAt: w.resetsAt, level: lvl }, fire: null };
  if (Math.abs(prev.resetsAt - w.resetsAt) >= 600) return { state: { resetsAt: w.resetsAt, level: lvl }, fire: lvl || null };
  if (lvl > prev.level) return { state: { resetsAt: prev.resetsAt, level: lvl }, fire: lvl as 80 | 95 };
  return { state: prev, fire: null };
}
