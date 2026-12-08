// Session state of Codex, opencode and Antigravity accounts. Pure module (no Svelte or Tauri): tested with node --test.
//
// Only a verdict is kept (signed in / signed out / unknown) and, at most, the method or a count; for Antigravity,
// also its quota bars (group, window, remaining fraction, reset).
// The backend already discards the output of `codex login status` / `opencode auth list` / `agy usage --json`; here whatever
// arrives is filtered again (allowlist) so nothing secret-looking can stay in memory or in the state.
import { t } from './i18n.ts';
import type { Account, Provider } from './model.ts';
import { providerOf } from './model.ts';
import { AGENT_KINDS, kindOf, shownKinds } from './agentkinds.ts';
import type { KindDetect } from './agentkinds.ts';
import { fmtWhen, usageLevel, windowView } from './policy.ts';
import type { WindowView } from './policy.ts';

export type LoginStatus = 'signedIn' | 'notSignedIn' | 'unknown';
const STATUSES: readonly LoginStatus[] = ['signedIn', 'notSignedIn', 'unknown'];
const METHODS = ['chatgpt', 'apikey', 'other'] as const;

/** An Antigravity quota bar (`agy usage --json`, already filtered by the backend). */
export interface AgyBucket {
  /** "Gemini Models", "Claude and GPT models"… */
  group: string;
  window: '5h' | 'weekly';
  /** 0..1 */
  remaining: number;
  /** Epoch seconds; 0 = no open window (agy gives 1970 if there's no usage). */
  resetsAt: number;
}

export interface ProviderEntry {
  status: LoginStatus;
  method?: (typeof METHODS)[number];
  count?: number;
  /** Antigravity with a session only. */
  buckets?: AgyBucket[];
  /** When it was checked (ms). */
  at: number;
}

/** Minimum between two checks of the same account if not requested by hand. */
export const STATUS_MIN_GAP_MS = 30_000;
/** Antigravity: `agy usage` goes to the network; never more than one automatic query per minute and account. */
export const AGY_MIN_GAP_MS = 60_000;
export const MAX_AGY_BUCKETS = 8;

/** Whatever arrives as bars -> valid bars (known fields, values in range, capped). */
export function cleanBuckets(raw: unknown): AgyBucket[] | undefined {
  if (!Array.isArray(raw)) return undefined;
  const out: AgyBucket[] = [];
  for (const b of raw) {
    if (out.length >= MAX_AGY_BUCKETS) break;
    if (!b || typeof b !== 'object') continue;
    const o = b as Record<string, unknown>;
    if (typeof o.group !== 'string' || (o.window !== '5h' && o.window !== 'weekly')) continue;
    if (typeof o.remaining !== 'number' || !Number.isFinite(o.remaining)) continue;
    const group = o.group.replace(/[^A-Za-z0-9 ._+/&-]/g, '').trim().slice(0, 40);
    if (!group) continue;
    const resetsAt = typeof o.resetsAt === 'number' && Number.isFinite(o.resetsAt) && o.resetsAt > 0 ? Math.floor(o.resetsAt) : 0;
    out.push({ group, window: o.window, remaining: Math.min(1, Math.max(0, o.remaining)), resetsAt });
  }
  return out;
}

/** "Gemini Models" -> "Gemini"; "Claude and GPT models" -> "Claude/GPT". */
export function shortGroup(name: string): string {
  return name.replace(/\s+models?$/i, '').replace(/\s+and\s+/gi, '/').trim() || name;
}

export interface AgyBarRow { key: string; label: string; v: WindowView }

/**
 * Bar rows of an Antigravity account: per group, 5 h and then weekly. The USED part is painted (1 − remaining), like
 * Claude's. Without a reset time (agy gives 1970 when there's no open window) the bar shows no countdown; with the
 * reset already past, at 0 % (renewed window), same as `windowView`.
 */
export function agyBarRows(e: ProviderEntry | undefined, now: number): AgyBarRow[] {
  if (!e || e.status !== 'signedIn' || !e.buckets?.length) return [];
  const order = (w: AgyBucket['window']) => (w === '5h' ? 0 : 1);
  const groups = [...new Set(e.buckets.map((b) => b.group))];
  const rows: AgyBarRow[] = [];
  for (const g of groups) {
    for (const b of e.buckets.filter((x) => x.group === g).sort((x, y) => order(x.window) - order(y.window))) {
      const used = Math.round((1 - b.remaining) * 1000) / 10;
      const label = `${shortGroup(g)} ${b.window === '5h' ? '5h' : '7d'}`;
      const v: WindowView | null = b.resetsAt > 0
        ? windowView({ used, resetsAt: b.resetsAt }, now)
        : { pct: used, level: usageLevel(used), left: '', expired: false, tip: t('providers.agy.tipNoWindow', { pct: Math.round(used) }) };
      if (v) rows.push({ key: `${g}:${b.window}`, label, v: { ...v, tip: `${g} · ${v.tip}` } });
    }
  }
  return rows;
}

/** Time of the next reset among the bars (for the row title); null if there is none. */
export function agyNextReset(e: ProviderEntry | undefined, now: number): string | null {
  const next = Math.min(...(e?.buckets ?? []).map((b) => b.resetsAt).filter((r) => r > now));
  return Number.isFinite(next) ? fmtWhen(next) : null;
}

/** What the backend returns -> safe entry. Unknown fields and values are discarded. */
export function toProviderEntry(raw: unknown, now: number): ProviderEntry {
  const r = (raw && typeof raw === 'object' ? raw : {}) as Record<string, unknown>;
  const status = STATUSES.includes(r.status as LoginStatus) ? (r.status as LoginStatus) : 'unknown';
  const e: ProviderEntry = { status, at: now };
  if (METHODS.includes(r.method as never)) e.method = r.method as ProviderEntry['method'];
  if (typeof r.count === 'number' && Number.isInteger(r.count) && r.count >= 0 && r.count < 1000) e.count = r.count;
  if (status === 'signedIn') { const b = cleanBuckets(r.buckets); if (b) e.buckets = b; }
  return e;
}

/** Time to ask again? No previous entry or the minimum has passed; `force` = by hand. */
export function shouldRefresh(e: ProviderEntry | undefined, now: number, force = false, gapMs = STATUS_MIN_GAP_MS): boolean {
  return force || !e || now - e.at >= gapMs;
}

/** Accounts whose session can be checked with the provider's command: the kinds whose descriptor has a `sessionStatus`
 *  (all the non-Claude ones Orchestra has always had; a kind without that command is never asked). */
export function checkable(accounts: readonly Account[]): Account[] {
  return accounts.filter((a) => !!kindOf(providerOf(a)).sessionStatus);
}

/** Status text (`checking` = a query is in progress). */
export function statusLabel(e: ProviderEntry | undefined, checking = false): string {
  if (checking) return t('providers.status.checking');
  if (!e) return t('providers.status.unknown');
  if (e.status === 'notSignedIn') return t('providers.status.notSignedIn');
  if (e.status === 'unknown') return t('providers.status.unknown');
  if (e.method === 'chatgpt') return t('providers.status.signedInChatgpt');
  if (e.method === 'apikey') return t('providers.status.signedInApikey');
  if (e.count !== undefined) return t('providers.status.signedInN', { n: e.count });
  return t('providers.status.signedIn');
}

export function statusTone(e: ProviderEntry | undefined): 'ok' | 'warn' | 'muted' {
  return e?.status === 'signedIn' ? 'ok' : e?.status === 'notSignedIn' ? 'warn' : 'muted';
}

// kinds: what can be added comes from the descriptors (agentkinds.json), in the order of the file.
/** Providers that can always be added as a new account, in the selector's order: the stable kinds. */
export const ADDABLE: readonly Provider[] = AGENT_KINDS.filter((k) => k.status === 'stable').map((k) => k.id);

/** Providers offered when adding an account on THIS machine: the stable ones plus each experimental kind whose program
 *  was found on PATH (or that already has an account). `detect` = `ProviderDetect.kinds`. */
export function addable(detect: Readonly<Record<string, KindDetect>> | null | undefined, accounts: readonly Account[] = []): Provider[] {
  return shownKinds(detect, accounts).map((k) => k.id);
}

/** An Antigravity account found on disk that is not in the list yet. */
export interface AgyFound { dir: string; isDefault: boolean; name: string }

/**
 * Antigravity accounts to add by themselves (like the ~/.claude* scan): the default one (`~/.gemini` with antigravity-cli)
 * and each `~/.antigravity-<name>` the backend found. Skips folders already in the list (any provider) and the ones the
 * user removed (`ignored`). A default is only added if there is no default Antigravity account yet.
 */
export function agyAccountsToAdd(
  accounts: readonly Account[], ignored: readonly string[], found: { defaultDir?: string; dirs?: readonly string[] }, defaultName: string,
): AgyFound[] {
  const norm = (p: string) => p.replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();
  const taken = new Set([...accounts.map((a) => norm(a.dir)), ...ignored.map(norm)]);
  const out: AgyFound[] = [];
  const agy = kindOf('antigravity');
  const hasDefault = accounts.some((a) => providerOf(a) === agy.id && a.isDefault);
  if (found.defaultDir && !hasDefault && !taken.has(norm(found.defaultDir))) {
    out.push({ dir: found.defaultDir, isDefault: true, name: defaultName });
    taken.add(norm(found.defaultDir));
  }
  for (const dir of found.dirs ?? []) {
    if (taken.has(norm(dir))) continue;
    const base = dir.replace(/[\\/]+$/, '').split(/[\\/]/).pop() ?? '';
    const name = base.toLowerCase().startsWith(agy.account.dirPrefix) ? base.slice(agy.account.dirPrefix.length) : base;
    if (!name) continue;
    out.push({ dir, isDefault: false, name });
    taken.add(norm(dir));
  }
  return out;
}
