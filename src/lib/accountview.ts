// View of the account list (sidebar and Settings → Accounts): filter by provider, group and sort.
// Pure module (no Svelte or Tauri): tested with node --test. Never mutates the list it receives (`app.accounts` stays as is).
import { PROVIDERS, accountTitle, providerOf } from './model.ts';
import type { Account, Provider } from './model.ts';
import { nextReset, pressure } from './policy.ts';
import type { Quota } from './policy.ts';
import { tk } from './i18n.ts';
import type { Key } from './i18n.ts';
import { kindOf } from './agentkinds.ts';

/** Which provider is shown: all or one. */
export type AccountsFilter = 'all' | Provider;
/** Order within each group (or the flat list). `free` and `reset` only make sense for Claude (the only one with quota). */
export type AccountsSort = 'manual' | 'name' | 'free' | 'reset';

// kinds: one filter, one group and one counter per agent kind of the descriptors (agentkinds.json), in the order of the file.
export const ACCOUNTS_FILTERS: readonly AccountsFilter[] = ['all', ...PROVIDERS];
export const ACCOUNTS_SORTS: readonly AccountsSort[] = ['manual', 'name', 'free', 'reset'];

/** Loose rows that aren't an account: `auto` = "Claude · auto"; `codex` = the "Codex (ChatGPT)" launcher (only without a Default Codex account). */
export type SpecialRow = 'auto' | 'codex';

export interface ViewOpts { filter: AccountsFilter; sort: AccountsSort; group: boolean }

export interface ViewCtx {
  quota: Record<string, Quota | undefined>;
  /** Epoch seconds. */
  now: number;
  /** Text of the bar's global filter (already trimmed; compared in lowercase). Empty = no filter. */
  text?: string;
  /** Email of the account's profile, if any (the text filter looks at it too). */
  emailOf?: (a: Account) => string | undefined;
  /** There is a "Default" Codex account: then the loose launcher is redundant. */
  hasDefaultCodex: boolean;
  /** Show the loose rows (the sidebar has them; Settings doesn't). Yes by default. */
  specialRows?: boolean;
}

export interface Section {
  /** `null` = flat list (grouping off). */
  provider: Provider | null;
  /** Key of the group title (`null` in the flat list). A kind without a string of its own has no such key: paint `label`. */
  labelKey: Key | null;
  /** Group title, ready to paint (`null` in the flat list). */
  label: string | null;
  /** Is the heading painted? Only with effective grouping: ≥ 2 providers with accounts and more than one visible section. */
  heading: boolean;
  accounts: Account[];
  specialRows: SpecialRow[];
}

/** Key of a group title (`sidebar.accounts.group.<kind>`). A kind added to the descriptors has no such string: paint
 *  `providerGroupLabel`, which falls back to its product name. */
export const providerGroupKey = (p: Provider): Key => `sidebar.accounts.group.${kindOf(p).id}` as Key;

/** Title of a provider's group: its string of the locales ("ChatGPT (Codex)") or, without one, its product name. */
export const providerGroupLabel = (p: Provider): string => {
  const k = kindOf(p);
  return tk(`sidebar.accounts.group.${k.id}`, undefined, k.name);
};

/** Short name of a provider on its filter chip ("ChatGPT"), or its product name. */
export const providerChipLabel = (p: Provider): string => {
  const k = kindOf(p);
  return tk(`sidebar.accounts.chip.${k.id}`, undefined, k.name);
};

/** How many accounts each provider has (no filters of any kind). */
export function providerCounts(accounts: readonly Account[]): Record<Provider, number> {
  const n: Record<Provider, number> = Object.fromEntries(PROVIDERS.map((p) => [p, 0]));
  for (const a of accounts) n[providerOf(a)]++;
  return n;
}

/** The saved filter, or `all` if that provider no longer has any account (or the value isn't valid). */
export function effectiveFilter(filter: AccountsFilter, accounts: readonly Account[]): AccountsFilter {
  if (filter === 'all' || !PROVIDERS.includes(filter)) return 'all';
  return providerCounts(accounts)[filter] > 0 ? filter : 'all';
}

/** The bar's text filter: name, email or provider contain the text (case-insensitive). */
export function matchesText(a: Account, text: string, email?: string): boolean {
  const q = text.trim().toLowerCase();
  if (!q) return true;
  return [a.name, email, providerOf(a), kindOf(providerOf(a)).name].some((x) => x?.toLowerCase().includes(q));
}

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

/** Sorts a COPY. Stable: ties (and whatever has no data) keep the input order. */
export function sortAccounts(list: readonly Account[], sort: AccountsSort, ctx: Pick<ViewCtx, 'quota' | 'now'>): Account[] {
  const idx = new Map(list.map((a, i) => [a, i] as const));
  const byIdx = (a: Account, b: Account) => idx.get(a)! - idx.get(b)!;
  const out = [...list];
  if (sort === 'manual') return out;
  if (sort === 'name') return out.sort((a, b) => collator.compare(accountTitle(a), accountTitle(b)) || byIdx(a, b));
  // free / reset: only Claude with data takes part in the order; the rest (other providers or no data) goes last as it was.
  const key = (a: Account): number => {
    if (kindOf(providerOf(a)).usage !== 'claude') return Infinity;
    const q = ctx.quota[a.id];
    return sort === 'free' ? pressure(q, ctx.now) : nextReset(q, ctx.now);
  };
  const k = new Map(list.map((a) => [a, key(a)] as const));
  return out.sort((a, b) => {
    const ka = k.get(a)!, kb = k.get(b)!;
    if (ka === kb) return byIdx(a, b); // includes Infinity === Infinity
    return ka < kb ? -1 : 1;
  });
}

/** Sections to paint. Accounts arrive in their saved order and are NOT modified. */
export function buildAccountView(accounts: readonly Account[], opts: ViewOpts, ctx: ViewCtx): Section[] {
  const filter = effectiveFilter(opts.filter, accounts);
  const text = ctx.text ?? '';
  const withRows = ctx.specialRows !== false;
  const shown = accounts.filter((a) =>
    (filter === 'all' || providerOf(a) === filter) && matchesText(a, text, ctx.emailOf?.(a)));
  const rowsFor = (p: Provider): SpecialRow[] => {
    if (!withRows || (filter !== 'all' && filter !== p)) return [];
    if (p === 'claude') return ['auto'];
    if (p === 'codex' && !ctx.hasDefaultCodex) return ['codex'];
    return [];
  };

  if (!opts.group) {
    const rows = PROVIDERS.flatMap(rowsFor);
    return [{ provider: null, labelKey: null, label: null, heading: false, accounts: sortAccounts(shown, opts.sort, ctx), specialRows: rows }];
  }

  const sections: Section[] = [];
  for (const p of PROVIDERS) {
    const mine = shown.filter((a) => providerOf(a) === p);
    const rows = rowsFor(p);
    if (!mine.length && !rows.length) continue; // nothing to show: no empty group
    sections.push({ provider: p, labelKey: providerGroupKey(p), label: providerGroupLabel(p), heading: false, accounts: sortAccounts(mine, opts.sort, ctx), specialRows: rows });
  }
  // Headings only if there really are several providers with accounts and several groups are shown (with only one they're redundant).
  const providersWithAccounts = PROVIDERS.filter((p) => providerCounts(accounts)[p] > 0).length;
  if (providersWithAccounts >= 2 && sections.length >= 2) for (const s of sections) s.heading = true;
  return sections;
}
