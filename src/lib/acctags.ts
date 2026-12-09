// Account tags (groups of Claude accounts with their own queue and policy). Pure module (tested with node --test).
//
// An account can be in several tags. Each tag has its own QUEUE (the manual order of its accounts; each tag its own, even when
// an account is in several) and its own POLICY, used when a pane is opened "with a tag". The queue breaks ties in every policy.
// The global account policy (policy.ts) stays the behaviour when no tag is chosen.
//
// Tags are Claude-only: only Claude accounts have quota windows, and the automatic choice was already Claude-only
// (`pickAccount`). An account of another provider in a tag would never be picked, so it is never kept in one.
import { providerOf } from './model.ts';
import type { Account } from './model.ts';
import { kindOf } from './agentkinds.ts';
import { exhausted, fmtDuration, nextReset, pressure } from './policy.ts';
import type { Candidate, Pick, PolicyAccount, Quota, Window } from './policy.ts';
import { t } from './i18n.ts';

/** `in-order` exists only for tags: the global list has no user-controlled order, a tag's queue does. */
export type TagPolicy = 'most-free' | 'in-order' | 'round-robin' | 'reset-soonest';
export const TAG_POLICY_IDS: readonly TagPolicy[] = ['most-free', 'in-order', 'round-robin', 'reset-soonest'];
export const DEFAULT_TAG_POLICY: TagPolicy = 'most-free';

export interface AccountTag {
  id: string;
  name: string;
  /** The queue: member account ids in the tag's own order. */
  accounts: string[];
  policy: TagPolicy;
  /** "Rotate on usage limit" for panes opened with this tag. Absent = on; only `false` is saved. The global switch
   *  (`autoRotateOnLimit`) still has to be on: it is the master switch for every pane. */
  rotate?: false;
  /** Last account opened through this tag (round-robin and tie rotation). Local only: never exported in a backup. */
  last?: string;
}

export const TAG_LIMITS = { tags: 30, name: 40, members: 100 } as const;

/** A tag policy's title in the current language (call when painting, not at module level). */
export function tagPolicyLabel(id: TagPolicy): string {
  switch (id) {
    case 'most-free': return t('policy.mostFreeLabel');
    case 'in-order': return t('policy.inOrderLabel');
    case 'round-robin': return t('policy.roundRobinLabel');
    case 'reset-soonest': return t('policy.resetSoonestLabel');
  }
}

/** A tag policy's short explanation in the current language. */
export function tagPolicyHint(id: TagPolicy): string {
  switch (id) {
    case 'most-free': return t('policy.tagMostFreeHint');
    case 'in-order': return t('policy.inOrderHint');
    case 'round-robin': return t('policy.tagRoundRobinHint');
    case 'reset-soonest': return t('policy.tagResetSoonestHint');
  }
}

// ---------- validation (saved state and backups are untrusted) ----------

// eslint-disable-next-line no-control-regex
const CTRL = /[\u0000-\u001f\u007f-\u009f​-‏‪-‮⁦-⁩]/g;
const goodId = (v: unknown): v is string => typeof v === 'string' && /^[A-Za-z0-9][A-Za-z0-9_.:-]{0,79}$/.test(v);
const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v);

/** A tag name: single line, no control or invisible characters, trimmed, capped. Empty = invalid. */
export function cleanTagName(v: unknown): string {
  if (typeof v !== 'string') return '';
  return v.replace(CTRL, '').replace(/\s+/g, ' ').trim().slice(0, TAG_LIMITS.name).trim();
}

/** Case-insensitive name comparison that doesn't depend on the machine's locale. */
export const tagNameKey = (n: string): string => n.normalize('NFKC').toLowerCase();
const nameKey = tagNameKey;

function newTagId(taken: ReadonlySet<string>): string {
  let id: string;
  do id = `tag-${Math.random().toString(36).slice(2, 10)}`; while (taken.has(id));
  return id;
}

/**
 * Raw (saved state or backup) -> valid tags. Drops anything that isn't a tag with a name; names unique (case-insensitive, first
 * wins); ids valid and unique; members valid ids, deduplicated, capped; an unknown policy becomes the default.
 * More than `TAG_LIMITS.tags` entries: only the first ones are kept (the backup parser rejects such a file before getting here).
 * `keepLast: false` (backups) drops `last`.
 */
export function normalizeTags(raw: unknown, opts: { keepLast?: boolean } = {}): AccountTag[] {
  if (!Array.isArray(raw)) return [];
  const out: AccountTag[] = [];
  const names = new Set<string>();
  const ids = new Set<string>();
  for (const r of raw) {
    if (out.length >= TAG_LIMITS.tags) break;
    if (!isObj(r)) continue;
    const name = cleanTagName(r.name);
    if (!name || names.has(nameKey(name))) continue;
    const id = goodId(r.id) && !ids.has(r.id) ? r.id : newTagId(ids);
    const accounts: string[] = [];
    if (Array.isArray(r.accounts)) {
      for (const a of r.accounts) {
        if (accounts.length >= TAG_LIMITS.members) break;
        if (goodId(a) && !accounts.includes(a)) accounts.push(a);
      }
    }
    const policy = (TAG_POLICY_IDS as readonly unknown[]).includes(r.policy) ? (r.policy as TagPolicy) : DEFAULT_TAG_POLICY;
    const tag: AccountTag = { id, name, accounts, policy };
    if (r.rotate === false) tag.rotate = false;
    if (opts.keepLast !== false && goodId(r.last)) tag.last = r.last;
    names.add(nameKey(name));
    ids.add(id);
    out.push(tag);
  }
  return out;
}

const isClaude = (a: PolicyAccount): boolean => kindOf(providerOf(a)).usage === 'claude';

/** Members that are existing Claude accounts only: folder ones and token-only ones (`sshOnly`, always Claude). A `last` that is
 *  no longer a member is cleared. Returns new objects. */
export function pruneTags(tags: readonly AccountTag[], accounts: readonly Account[], sshOnly: readonly { id: string }[]): AccountTag[] {
  const claude = new Set([...accounts.filter(isClaude).map((a) => a.id), ...sshOnly.map((a) => a.id)]);
  return tags.map((tg) => {
    const out: AccountTag = { ...tg, accounts: tg.accounts.filter((id) => claude.has(id)) };
    if (!out.last || !out.accounts.includes(out.last)) delete out.last;
    return out;
  });
}

// ---------- editing (the store persists the result) ----------

export type TagError = 'empty' | 'duplicate' | 'tooMany' | 'missing';
export type TagResult = { ok: true; tags: AccountTag[]; id: string } | { ok: false; error: TagError };

export function addTag(tags: readonly AccountTag[], rawName: unknown, accounts: string[] = []): TagResult {
  const name = cleanTagName(rawName);
  if (!name) return { ok: false, error: 'empty' };
  if (tags.length >= TAG_LIMITS.tags) return { ok: false, error: 'tooMany' };
  if (tags.some((x) => nameKey(x.name) === nameKey(name))) return { ok: false, error: 'duplicate' };
  const id = newTagId(new Set(tags.map((x) => x.id)));
  const members = [...new Set(accounts.filter(goodId))].slice(0, TAG_LIMITS.members);
  return { ok: true, id, tags: [...tags, { id, name, accounts: members, policy: DEFAULT_TAG_POLICY }] };
}

export function renameTag(tags: readonly AccountTag[], id: string, rawName: unknown): TagResult {
  const name = cleanTagName(rawName);
  if (!name) return { ok: false, error: 'empty' };
  if (!tags.some((x) => x.id === id)) return { ok: false, error: 'missing' };
  if (tags.some((x) => x.id !== id && nameKey(x.name) === nameKey(name))) return { ok: false, error: 'duplicate' };
  return { ok: true, id, tags: tags.map((x) => (x.id === id ? { ...x, name } : x)) };
}

export function removeTag(tags: readonly AccountTag[], id: string): AccountTag[] {
  return tags.filter((x) => x.id !== id);
}

export function setTagPolicy(tags: readonly AccountTag[], id: string, policy: TagPolicy): AccountTag[] {
  if (!TAG_POLICY_IDS.includes(policy)) return [...tags];
  return tags.map((x) => (x.id === id ? { ...x, policy } : x));
}

/** The tag's "rotate on usage limit" switch (on = the field is absent). */
export function setTagRotate(tags: readonly AccountTag[], id: string, on: boolean): AccountTag[] {
  return tags.map((x) => {
    if (x.id !== id) return x;
    const out: AccountTag = { ...x };
    if (on) delete out.rotate; else out.rotate = false;
    return out;
  });
}

/** Does a pane of this tag rotate on its own when it hits a usage limit? Both switches must be on. */
export const tagRotates = (tag: { rotate?: false }, globalOn: boolean): boolean => globalOn && tag.rotate !== false;

/** Adds the account at the END of the queue, or removes it. */
export function setMember(tags: readonly AccountTag[], id: string, accountId: string, on: boolean): AccountTag[] {
  return tags.map((x) => {
    if (x.id !== id) return x;
    const rest = x.accounts.filter((a) => a !== accountId);
    if (!on) {
      const out: AccountTag = { ...x, accounts: rest };
      if (out.last === accountId) delete out.last;
      return out;
    }
    if (!goodId(accountId) || rest.length >= TAG_LIMITS.members) return x;
    return { ...x, accounts: [...rest, accountId] };
  });
}

/** Moves `id` to position `to` of the list (clamped). Unknown id: unchanged copy. */
export function moveInQueue(ids: readonly string[], id: string, to: number): string[] {
  const from = ids.indexOf(id);
  if (from < 0) return [...ids];
  const out = ids.filter((x) => x !== id);
  out.splice(Math.max(0, Math.min(out.length, Math.trunc(to))), 0, id);
  return out;
}

/** Moves a member one place up (-1) or down (+1) in that tag's queue. */
export function shiftMember(tags: readonly AccountTag[], id: string, accountId: string, delta: -1 | 1): AccountTag[] {
  return tags.map((x) => {
    if (x.id !== id) return x;
    const i = x.accounts.indexOf(accountId);
    return i < 0 ? x : { ...x, accounts: moveInQueue(x.accounts, accountId, i + delta) };
  });
}

/** A pane's tag after the user picks an account by hand: kept when the account is a member of that tag (rotation goes on inside
 *  it), dropped otherwise, so rotation never brings the pane back to the tag the user left on purpose. */
export function tagAfterSwitch(tags: readonly AccountTag[], tagId: string | undefined, accountId: string): string | undefined {
  if (!tagId) return undefined;
  return tags.find((x) => x.id === tagId)?.accounts.includes(accountId) ? tagId : undefined;
}

/** Records the account opened through the tag (for round-robin and tie rotation). */
export function markUsed(tags: readonly AccountTag[], id: string, accountId: string): AccountTag[] {
  return tags.map((x) => (x.id === id && x.accounts.includes(accountId) ? { ...x, last: accountId } : x));
}

// ---------- choice ----------

/** When an exhausted account is usable again: the LATEST reset among its windows at the limit (not the earliest of any window,
 *  which may be a window that isn't the bottleneck). Not exhausted: `now`. No data: Infinity. */
export function freesAt(q: Quota | undefined, now: number): number {
  const ws = [q?.fiveHour, q?.sevenDay, ...(q?.limits ?? []).filter((l) => l.active).map((l) => ({ used: l.percent, resetsAt: l.resetsAt }))];
  const blocking = ws.filter((w): w is Window => !!w && w.used >= 99 && w.resetsAt > now).map((w) => w.resetsAt);
  if (blocking.length) return Math.max(...blocking);
  return exhausted(q, now) ? Infinity : now;
}

export interface TagPick<A extends PolicyAccount = Account> extends Pick<A> {
  /** Every free member was exhausted: this is the one that frees up first. */
  exhausted: boolean;
}

export interface ChooseOpts {
  /** Account ids never chosen (e.g. the one that just hit its limit, when rotating). */
  exclude?: readonly string[];
  /** Count the round-robin turn (and tie rotation) from this account instead of `tag.last` (e.g. the exhausted one). */
  after?: string;
}

/**
 * The account a new pane of this tag opens with, among the tag's members in queue order that are Claude accounts, signed in and
 * not in `opts.exclude`. `null` if none is left. Exhausted ones are skipped; if all are, the one that frees up first
 * (`exhausted: true`). Then, by the tag's policy:
 *  - `in-order`: the first free one in the queue (priority; the ones below are a reserve).
 *  - `round-robin`: the next free one in the queue after `opts.after ?? tag.last`, wrapping around.
 *  - `most-free`: the lowest bottleneck usage (rounded %); an account WITHOUT quota data counts as 0 % so a new member gets used.
 *  - `reset-soonest`: the free one whose quota renews first; accounts without data go last.
 * Ties go to the queue order starting after the last one used (so a burst of opens before the quota refreshes spreads out).
 * If no member has quota data at all, `most-free` and `reset-soonest` fall back to round-robin.
 * Pure: the caller records the choice (`markUsed`). The rotation on a limit can call it with `exclude: [current]`.
 */
export function chooseForTag<A extends PolicyAccount = Account>(tag: AccountTag, cands: readonly Candidate<A>[], now: number, opts: ChooseOpts = {}): TagPick<A> | null {
  const order = [...new Set(tag.accounts)]; // the input may not be normalized
  const byId = new Map(cands.map((c) => [c.acc.id, c]));
  const skip = new Set(opts.exclude ?? []);
  const queue: Candidate<A>[] = [];
  for (const id of order) {
    const c = byId.get(id);
    if (c && c.loggedIn && isClaude(c.acc) && !skip.has(id) && !queue.includes(c)) queue.push(c);
  }
  if (!queue.length) return null;
  const pos = (c: Candidate<A>) => queue.indexOf(c);

  const free = queue.filter((c) => !exhausted(c.quota, now));
  if (!free.length) {
    const c = [...queue].sort((a, b) => freesAt(a.quota, now) - freesAt(b.quota, now) || pos(a) - pos(b))[0];
    const r = freesAt(c.quota, now);
    return { acc: c.acc, exhausted: true, reason: isFinite(r)
      ? t('policy.reason.allExhaustedIn', { name: c.acc.name, time: fmtDuration(r - now) })
      : t('policy.reason.allExhausted', { name: c.acc.name }) };
  }

  // Queue order rotated to start right after the reference account (the last used, or `after`).
  // `after` first; if it is no longer in the queue (e.g. removed from the tag), `tag.last`.
  const start = [opts.after, tag.last].map((id) => (id ? order.indexOf(id) : -1)).find((i) => i >= 0) ?? -1;
  const ring = start < 0 ? free : [...order.slice(start + 1), ...order.slice(0, start + 1)]
    .map((id) => free.find((c) => c.acc.id === id))
    .filter((c): c is Candidate<A> => !!c);
  const turn = (c: Candidate<A>) => ring.indexOf(c);
  const pick = (c: Candidate<A>, reason: string): TagPick<A> => ({ acc: c.acc, reason, exhausted: false });

  if (tag.policy === 'in-order') return pick(free[0], t('policy.reason.inOrder'));

  const hasData = (c: Candidate<A>) => isFinite(pressure(c.quota, now));
  if (tag.policy === 'most-free' && free.some(hasData)) {
    const p = (c: Candidate<A>) => (hasData(c) ? Math.round(pressure(c.quota, now)) : 0);
    const best = [...free].sort((a, b) => p(a) - p(b) || turn(a) - turn(b))[0];
    return pick(best, t('policy.reason.mostFree', { pct: p(best) }));
  }
  if (tag.policy === 'reset-soonest') {
    const best = [...free].sort((a, b) => nextReset(a.quota, now) - nextReset(b.quota, now) || turn(a) - turn(b))[0];
    const r = nextReset(best.quota, now);
    if (isFinite(r)) return pick(best, t('policy.reason.resetsSoonest', { time: fmtDuration(r - now) }));
  }
  const noData = tag.policy !== 'round-robin';
  return pick(ring[0], noData ? t('policy.reason.roundRobinNoData') : t('policy.reason.roundRobin'));
}
