// Subscription groups: Claude accounts linked as "the same subscription" (`sameAs`), e.g. a folder account and a token-only
// account made from the same plan. Pure module (no Svelte or Tauri), tested with node --test.
//
// The links are read as undirected groups (A -> B and C -> B are one group of three). Members of a group share their quota
// and their limit mark (one plan has one quota), and rotation on a usage limit never moves a pane from one member to another
// (it would hit the same limit). Ported from Whip (`quotaGroup`, `shareUsage`).
import type { Quota } from './policy.ts';

/** What a link needs of an account. Folder Claude accounts and token-only ones both fit. */
export interface Linkable { id: string; sameAs?: string }

/** Same id rule as account ids (`isAccountId` in sshonly.ts). */
const isId = (v: unknown): v is string => typeof v === 'string' && /^[A-Za-z0-9][A-Za-z0-9_.-]{0,79}$/.test(v);

/** Saved or imported value -> a valid link (an account id other than `self`), or undefined. */
export function cleanSameAs(v: unknown, self: string): string | undefined {
  return isId(v) && v !== self ? v : undefined;
}

/**
 * The ids that share a subscription with `id`, itself included, in the order of `accounts`. A link to an account that is not
 * in `accounts` is ignored. An `id` that is in no group gives `[id]`.
 */
export function quotaGroup(accounts: readonly Linkable[], id: string): string[] {
  const known = new Set(accounts.map((a) => a.id));
  const group = new Set([id]);
  for (let grew = true; grew;) {
    grew = false;
    for (const a of accounts) {
      if (!a.sameAs || a.sameAs === a.id || !known.has(a.sameAs) || group.has(a.id) === group.has(a.sameAs)) continue;
      group.add(a.id).add(a.sameAs);
      grew = true;
    }
  }
  return group.size === 1 ? [id] : accounts.filter((a) => group.has(a.id)).map((a) => a.id);
}

/** Every group of more than one account. */
export function quotaGroups(accounts: readonly Linkable[]): string[][] {
  const seen = new Set<string>();
  const out: string[][] = [];
  for (const a of accounts) {
    if (seen.has(a.id)) continue;
    const g = quotaGroup(accounts, a.id);
    g.forEach((x) => seen.add(x));
    if (g.length > 1) out.push(g);
  }
  return out;
}

/** The OTHER members of `id`'s group (empty when it is in none). */
export function sameSubscription(accounts: readonly Linkable[], id: string): string[] {
  return quotaGroup(accounts, id).filter((x) => x !== id);
}

/**
 * Drops the links that point nowhere: to itself or to an id not in `ids` (the Claude accounts, folder and token-only, that
 * exist). Returns the same object for an entry that does not change.
 */
export function pruneSameAs<A extends Linkable>(list: readonly A[], ids: Iterable<string>): A[] {
  const known = new Set(ids);
  return list.map((a) => {
    if (a.sameAs === undefined) return a;
    if (cleanSameAs(a.sameAs, a.id) && known.has(a.sameAs)) return a;
    const out = { ...a };
    delete out.sameAs;
    return out;
  });
}

/**
 * Backups: a link names the FILE's account ids. It is mapped through `accMap` (file id -> the id that account has here after
 * the import), exactly like tag members; a link whose target the file does not own (not in the map) is dropped, so a file can
 * never link one of its accounts to an unrelated account here that happens to have that id.
 */
export function remapSameAs<A extends Linkable>(a: A, accMap: ReadonlyMap<string, string>): A {
  if (a.sameAs === undefined) return a;
  const to = accMap.get(a.sameAs);
  const out = { ...a };
  if (to && to !== a.id) out.sameAs = to; else delete out.sameAs;
  return out;
}

/**
 * One quota per group: every member gets the freshest quota any member has (by its `at`; a quota without `at` counts as the
 * oldest). Accounts in no group, and groups where nobody has data, are left as they are. Never mutates `quota`.
 */
export function shareQuota(quota: Readonly<Record<string, Quota>>, groups: readonly (readonly string[])[]): Record<string, Quota> {
  const out: Record<string, Quota> = { ...quota };
  for (const g of groups) {
    let best: Quota | undefined;
    for (const id of g) {
      const q = quota[id];
      if (q && (!best || (q.at ?? 0) > (best.at ?? 0))) best = q;
    }
    if (best) for (const id of g) out[id] = best;
  }
  return out;
}

/** One limit mark per group: every member gets the latest mark (epoch s) of any member. Never mutates `marks`. */
export function shareMarks(marks: Readonly<Record<string, number>>, groups: readonly (readonly string[])[]): Record<string, number> {
  const out: Record<string, number> = { ...marks };
  for (const g of groups) {
    const until = Math.max(...g.map((id) => marks[id] ?? -Infinity));
    if (Number.isFinite(until)) for (const id of g) out[id] = until;
  }
  return out;
}

/**
 * Before removing account `id`: the links that point at it, re-pointed so the rest of its group stays one group (A -> B -> C
 * without B is A -> C). Returns account id -> its new link (undefined = no link). Accounts not listed keep theirs.
 */
export function relinkWithout(list: readonly Linkable[], id: string): Map<string, string | undefined> {
  const out = new Map<string, string | undefined>();
  const rest = quotaGroup(list, id).filter((x) => x !== id);
  const own = list.find((a) => a.id === id)?.sameAs;
  const anchor = own && rest.includes(own) ? own : rest[0];
  for (const a of list) {
    if (a.id === id || a.sameAs !== id) continue;
    out.set(a.id, a.id === anchor ? undefined : anchor);
  }
  return out;
}
