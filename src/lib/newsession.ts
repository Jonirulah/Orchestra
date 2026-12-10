// "New session" (+ Session, Ctrl+Shift+N): where (this PC or a saved host), what (Claude Code, another agent, a shell), the
// folder, the name, the conversation, the account, keep alive and the arguments, in one dialog (NewSessionDialog.svelte). Also
// what "Open Claude here → Folder, name and arguments…" opens, with the host preset. Ported from Whip's NewSessionDialog.
// Pure module (no Svelte or Tauri): tested with node --test. It only decides; the store launches through the paths that
// already exist (`open`, `openAuto`, `launchRemoteClaude` (the body of `openRemoteClaude`), `openRemoteAgent`), so every rule about who may send a token stays
// where it was.

import { folderName, cleanUserName } from './panename.ts';
import { isRemoteSessionId, validRemoteDir } from './remotelaunch.ts';
import type { RemoteAgentKind } from './remotelaunch.ts';
import { isTmuxName } from './tmuxaccount.ts';
import type { ClaudeTarget } from './hostclaude.ts';

/** A place: this PC (`LOCAL`) or a saved host's id. `@` can't start a host id (backup.ts `goodId`), so the two never meet. */
export type Place = string;
export const LOCAL: Place = '@local';

/**
 * What runs in the pane.
 * - `claude`: Claude Code (here: an account, a tag or automatic; on a host: the remote launch with its rules).
 * - `kind:<provider>`: here, another agent kind with its own accounts (Codex, opencode, Antigravity…; agentkinds.ts).
 * - `codex`: here, the plain `codex` with the user's own login, when no Codex account is the default one.
 * - `codex@` / `opencode@`: on a host, that CLI with its own login on the server (plan F6.2).
 * - `shell:<profile id>`: here, a shell profile (PowerShell, cmd, WSL…). `shell`: on a host, the plain SSH shell.
 */
export type What = string;

/** A choice of a select: `why` set = shown but disabled, with the reason. */
export interface Choice { value: string; label: string; hint?: string; why?: string }

// ---------- what ----------

export interface LocalKindsCtx {
  /** Local Claude accounts (folder accounts). */
  claudeAccounts: number;
  /** The other local agent accounts, by provider id, with that provider's label. */
  otherKinds: readonly { provider: string; label: string; accounts: number }[];
  /** A Codex account is the user's default one (then plain `codex` is that account, as in the palette). */
  hasDefaultCodex: boolean;
  shells: readonly { id: string; name: string }[];
  /** Texts (i18n), so this module stays testable in any language. */
  text: { claude: string; codex: string; shell: (name: string) => string; noClaude: string };
}

/** What this PC offers: Claude Code (disabled with the reason when there is no Claude account), each other agent kind that has an
 *  account, plain Codex when no Codex account is the default one, and each shell. */
export function localWhats(c: LocalKindsCtx): Choice[] {
  const out: Choice[] = [{ value: 'claude', label: c.text.claude, ...(c.claudeAccounts ? {} : { why: c.text.noClaude }) }];
  for (const k of c.otherKinds) if (k.accounts > 0) out.push({ value: `kind:${k.provider}`, label: k.label });
  if (!c.hasDefaultCodex) out.push({ value: 'codex', label: c.text.codex });
  for (const s of c.shells) out.push({ value: `shell:${s.id}`, label: c.text.shell(s.name) });
  return out;
}

export interface RemoteKindsCtx {
  /** Settings → Agents → *Run Claude on SSH hosts*: Claude, Codex and opencode on a host all go through it. */
  remoteClaude: boolean;
  text: { claude: string; codex: string; opencode: string; shell: string; remoteOff: string };
}

/** What a saved host offers: Claude, Codex and opencode (disabled, saying why, with remote Claude off) and the plain shell. */
export function remoteWhats(c: RemoteKindsCtx): Choice[] {
  const off = c.remoteClaude ? {} : { why: c.text.remoteOff };
  return [
    { value: 'claude', label: c.text.claude, ...off },
    { value: 'codex@', label: c.text.codex, ...off },
    { value: 'opencode@', label: c.text.opencode, ...off },
    { value: 'shell', label: c.text.shell },
  ];
}

export const isShell = (w: What): boolean => w === 'shell' || w.startsWith('shell:');
export const remoteAgentOf = (w: What): RemoteAgentKind | null => (w === 'codex@' ? 'codex' : w === 'opencode@' ? 'opencode' : null);
/** A choice that can be picked (exists and is not disabled). */
export const pickable = (list: readonly Choice[], v: string | undefined): v is string => !!v && list.some((c) => c.value === v && !c.why);
/** The first choice that can be picked. */
export const firstPickable = (list: readonly Choice[]): string | undefined => list.find((c) => !c.why)?.value;

// ---------- account ----------

/** A Claude account choice: `default` (the host's own default), `auto` (the policy), `tag:<id>`, `acc:<id>`, `server`. For another
 *  local agent kind: `acc:<id>` of that kind. */
export type AccountPick = string;

/** The select's value as a launch target (null = the host's default); undefined for anything that isn't one of the forms. */
export function targetOfPick(v: AccountPick): ClaudeTarget | null | undefined {
  if (v === 'default') return null;
  if (v === 'auto') return { kind: 'auto' };
  if (v === 'server') return { kind: 'server' };
  if (v.startsWith('tag:') && v.length > 4) return { kind: 'tag', id: v.slice(4) };
  if (v.startsWith('acc:') && v.length > 4) return { kind: 'account', id: v.slice(4) };
  return undefined;
}

export interface LocalAccountsCtx {
  accounts: readonly { id: string; name: string; limit?: string }[];
  /** Tags with at least one of those accounts. */
  tags: readonly { id: string; name: string }[];
  /** The account policy is not manual. */
  auto: boolean;
  text: { auto: string; tag: (name: string) => string };
}

/** Accounts for Claude on this PC: automatic (the policy), each tag, each account. */
export function localAccountChoices(c: LocalAccountsCtx): Choice[] {
  return [
    ...(c.auto && c.accounts.length ? [{ value: 'auto', label: c.text.auto }] : []),
    ...c.tags.map((tg) => ({ value: `tag:${tg.id}`, label: c.text.tag(tg.name) })),
    ...c.accounts.map((a) => ({ value: `acc:${a.id}`, label: a.name, ...(a.limit ? { hint: a.limit } : {}) })),
  ];
}

export interface RemoteAccountsCtx {
  /** What "Open Claude here" offers on that host (ctxitems.ts `RemoteClaudeMenu`): the same accounts, tags and default. */
  accounts: readonly { id: string; name: string; limit?: string; login?: boolean; sshOnly?: boolean }[];
  tags: readonly { id: string; name: string }[];
  auto: boolean;
  hostDefault?: string;
  text: { hostDefault: (name: string) => string; auto: string; tag: (name: string) => string; server: string; login: string; sshOnly: string };
}

/** Accounts for Claude on a host: exactly the choices of "Open Claude here" (the host's default, automatic, tags, accounts that
 *  hold a token or sign in there with their own login, the server's own login). */
export function remoteAccountChoices(c: RemoteAccountsCtx): Choice[] {
  return [
    ...(c.hostDefault ? [{ value: 'default', label: c.text.hostDefault(c.hostDefault) }] : []),
    ...(c.auto && c.accounts.length ? [{ value: 'auto', label: c.text.auto }] : []),
    ...c.tags.map((tg) => ({ value: `tag:${tg.id}`, label: c.text.tag(tg.name) })),
    ...c.accounts.map((a) => {
      const hint = [a.limit, a.login ? c.text.login : a.sshOnly ? c.text.sshOnly : undefined].filter(Boolean).join(' · ');
      return { value: `acc:${a.id}`, label: a.name, ...(hint ? { hint } : {}) };
    }),
    { value: 'server', label: c.text.server },
  ];
}

/** The local account whose conversations "Resume one…" lists: only one picked by hand (automatic or a tag pick the account at
 *  launch, so the conversation might not be there). undefined = none. */
export function resumeAccount(pick: AccountPick): string | undefined {
  return pick.startsWith('acc:') && pick.length > 4 ? pick.slice(4) : undefined;
}

// ---------- name ----------

/** `base`, or the first free `base 2`, `base 3`… when one with that name is open (case ignored). */
export function dedupeName(base: string, taken: Iterable<string>): string {
  const set = new Set(Array.from(taken, (s) => s.toLocaleLowerCase()));
  if (!set.has(base.toLocaleLowerCase())) return base;
  for (let n = 2; n < 1000; n++) {
    const c = `${base} ${n}`;
    if (!set.has(c.toLocaleLowerCase())) return c;
  }
  return base;
}

/** Every name an open pane goes by, to number a new one against: its own name, the name Claude gave it, its folder's name and
 *  its title (the title alone would rarely collide: it carries the host, or Claude's own title). */
export function paneNames(p: { title?: string; name?: string; autoName?: string; remote?: { name?: string; cwd?: string }; spec?: { cwd?: string } }, home?: string): string[] {
  return [p.remote?.name, p.name, p.autoName, folderName(p.remote ? p.remote.cwd : p.spec?.cwd, home) ?? undefined, p.title]
    .filter((x): x is string => !!x);
}

/** The suggested name: a picked conversation's title, else the folder's name (none for a remote shell: it has no folder), else
 *  what runs; numbered when one with that name is open. */
export function suggestName(s: { cwd: string; fallback: string; taken: Iterable<string>; home?: string; title?: string; noFolder?: boolean }): { name: string; numbered: boolean } {
  const base = cleanUserName(s.title) ?? (s.noFolder ? null : folderName(s.cwd, s.home)) ?? s.fallback;
  const name = dedupeName(base, s.taken);
  return { name, numbered: name !== base };
}

/** The name the pane gets. Typed by hand: its own name (as a double-click would give it). Untouched and numbered: an automatic
 *  name, so two panes never share one, yet the title Claude gives the conversation still replaces it. Untouched otherwise:
 *  nothing, and the pane is named as usual. */
export function nameToSend(typed: string | null, suggestion: { name: string; numbered: boolean }): { name: string; auto: boolean } | undefined {
  const v = typed === null ? undefined : cleanUserName(typed);
  if (v && v !== suggestion.name) return { name: v, auto: false };
  return suggestion.numbered ? { name: suggestion.name, auto: true } : undefined;
}

// ---------- the remembered choice ----------

/** What the dialog remembers for one place: what ran, the folder, the account for each "what", keep alive. */
export interface PlaceMemory { what?: What; cwd?: string; accounts?: Record<What, AccountPick>; keep?: boolean }
/** The last choice: the place, and per place what it remembers. Internal: never in a backup nor taken from one. */
export interface NewSessionMemory { place: Place; per: Record<Place, PlaceMemory> }

export const MEMORY_LIMITS = { places: 50, whats: 20, id: 100, cwd: 1024 } as const;
// eslint-disable-next-line no-control-regex
const CTRL = /[\u0000-\u001f\u007f-\u009f]/;
const PROTO = new Set(['__proto__', 'constructor', 'prototype']);
const cleanId = (v: unknown): string | undefined =>
  typeof v === 'string' && v && v.length <= MEMORY_LIMITS.id && !CTRL.test(v) && !PROTO.has(v) ? v : undefined;
const cleanCwd = (v: unknown): string | undefined =>
  typeof v === 'string' && v.trim() && v.length <= MEMORY_LIMITS.cwd && !CTRL.test(v) ? v : undefined;
const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v);

/** The remembered choice as read from the state file: untrusted, checked field by field (anything odd is dropped). */
export function cleanMemory(raw: unknown): NewSessionMemory | undefined {
  if (!isObj(raw)) return undefined;
  const place = cleanId(raw.place);
  if (!place) return undefined;
  const per: Record<Place, PlaceMemory> = {};
  for (const [k, v] of Object.entries(isObj(raw.per) ? raw.per : {})) {
    if (Object.keys(per).length >= MEMORY_LIMITS.places) break;
    if (!cleanId(k) || !isObj(v)) continue;
    const m: PlaceMemory = {};
    const what = cleanId(v.what); if (what) m.what = what;
    const cwd = cleanCwd(v.cwd); if (cwd) m.cwd = cwd;
    if (isObj(v.accounts)) {
      const acc: Record<What, AccountPick> = {};
      for (const [w, a] of Object.entries(v.accounts)) {
        if (Object.keys(acc).length >= MEMORY_LIMITS.whats) break;
        const ww = cleanId(w), aa = cleanId(a);
        if (ww && aa) acc[ww] = aa;
      }
      if (Object.keys(acc).length) m.accounts = acc;
    }
    if (typeof v.keep === 'boolean') m.keep = v.keep;
    per[k] = m;
  }
  return { place, per };
}

/** The memory after opening a session: the place first, its fields merged (the account kept per "what"), the oldest places
 *  dropped past the cap. Returns `mem` unchanged when `place` can't be remembered. */
export function remember(mem: NewSessionMemory | undefined, place: Place, m: PlaceMemory): NewSessionMemory | undefined {
  const old = mem?.per[place] ?? {};
  const merged: PlaceMemory = { ...old, ...m, ...(old.accounts || m.accounts ? { accounts: { ...(old.accounts ?? {}), ...(m.accounts ?? {}) } } : {}) };
  const per: Record<Place, PlaceMemory> = { [place]: merged };
  for (const [k, v] of Object.entries(mem?.per ?? {})) if (k !== place) per[k] = v;
  return cleanMemory({ place, per }) ?? mem;
}

/** What is remembered after a launch. The account only when it was the user's pick (not one a shared host imposed). */
export function memoryOf(d: Draft, accountChosen = true): PlaceMemory {
  return {
    what: d.what, ...(d.cwd.trim() ? { cwd: d.cwd.trim() } : {}),
    ...(d.account && accountChosen ? { accounts: { [d.what]: d.account } } : {}), keep: d.keep,
  };
}

// ---------- the starting draft ----------

/** Where the dialog was opened from: "+ Session" (nothing preset) or a host's "Folder, name and arguments…". */
export interface Preset { place?: Place; what?: What; keep?: boolean }

export interface DraftCtx {
  /** Places that exist now: `LOCAL` and the saved hosts' ids. */
  places: ReadonlySet<Place>;
  whatsFor(place: Place): Choice[];
  accountsFor(place: Place, what: What): Choice[];
  /** A host's own Claude folder (Host dialog / "Use as host defaults"), if it has one. */
  hostCwd(place: Place): string | undefined;
  /** The folder when nothing else says: `~` on a host, here the agents' folder setting or the home folder. */
  defaultCwd(place: Place): string;
  memory?: NewSessionMemory;
}

export interface Draft { place: Place; what: What; cwd: string; account: AccountPick; keep: boolean }

/** The first choices the dialog shows: the preset place, else the remembered one, else this PC; then `draftFor` that place. */
export function initialDraft(preset: Preset, c: DraftCtx): Draft {
  const place = [preset.place, c.memory?.place, LOCAL].find((p): p is Place => !!p && c.places.has(p)) ?? LOCAL;
  return draftFor(place, c, preset);
}

/**
 * The choices for `place` (also when the user changes Where). A host's own defaults come first and the remembered choice fills
 * what they leave open (the host default is the rule "Open Claude here" follows; SECURITY.md): what = the preset, else the
 * remembered one, when it can be picked; folder = the host's own, else the remembered one, else the default; account = the
 * host's default, else the remembered one for that "what", else automatic, else the first; keep alive = the preset, else the
 * remembered one.
 */
export function draftFor(place: Place, c: DraftCtx, preset: Preset = {}): Draft {
  const mem = c.memory?.per[place] ?? {};
  const whats = c.whatsFor(place);
  const presetWhat = preset.place === place ? preset.what : undefined;
  const what = [presetWhat, mem.what].find((w) => pickable(whats, w)) ?? firstPickable(whats) ?? whats[0]?.value ?? 'claude';
  const cwd = (place === LOCAL ? undefined : c.hostCwd(place)) ?? mem.cwd ?? c.defaultCwd(place);
  const keep = preset.place === place && preset.keep !== undefined ? preset.keep : !!mem.keep;
  return { place, what, cwd, account: accountFor(place, what, c, mem.accounts?.[what]), keep };
}

/** The account for `what` at `place`: the host's default, else `want` (remembered), else automatic, else the first. */
export function accountFor(place: Place, what: What, c: Pick<DraftCtx, 'accountsFor'>, want?: AccountPick): AccountPick {
  const list = c.accountsFor(place, what);
  return ['default', want, 'auto'].find((v) => pickable(list, v)) ?? firstPickable(list) ?? '';
}

// ---------- checks and the launch ----------

/** A folder on this PC: empty (the default folder) or an absolute Windows path (`C:\…`, `\\server\share\…`) on one line. Whether
 *  it exists is asked to the backend when opening. */
export function validLocalDir(raw: string): boolean {
  const s = raw.trim();
  if (!s) return true;
  return s.length <= MEMORY_LIMITS.cwd && !CTRL.test(s) && /^(?:[A-Za-z]:[\\/]|\\\\[^\\/]+[\\/][^\\/]+)/.test(s);
}

/** What the folder field must hold: on a host a folder Orchestra can quote (remotelaunch.ts `validRemoteDir`; empty = `~`), here
 *  `validLocalDir`. A remote shell has no folder (a plain SSH pane starts in the home folder). */
export function cwdOk(place: Place, what: What, cwd: string): boolean {
  if (place === LOCAL) return validLocalDir(cwd);
  if (isShell(what)) return true;
  return validRemoteDir(cwd.trim() || '~');
}

export interface NameReq { name?: string; autoName?: boolean }

export type LaunchPlan =
  | ({ kind: 'local-claude'; target: ClaudeTarget; cwd?: string; resumeId?: string } & NameReq)
  | ({ kind: 'local-account'; accountId: string; cwd?: string } & NameReq)
  | ({ kind: 'local-codex'; cwd?: string } & NameReq)
  | ({ kind: 'local-shell'; shellId: string; cwd?: string } & NameReq)
  | ({ kind: 'remote-claude'; hostId: string; target: ClaudeTarget | null; keep: boolean; cwd: string; args: string[]; sessionId?: string; tmux?: string; saveDefaults: boolean } & NameReq)
  | ({ kind: 'remote-agent'; hostId: string; agent: RemoteAgentKind; keep: boolean; cwd: string; args: string[] } & NameReq)
  | ({ kind: 'remote-shell'; hostId: string } & NameReq);

export interface PlanInput extends Draft {
  /** The choices on screen: the plan only takes a "what" and an account that can be picked there. */
  whats: readonly Choice[];
  accounts: readonly Choice[];
  /** Arguments already parsed and free of issues (claudeargs.ts / agentargs.ts); ignored where there are none. */
  args: string[];
  /** A conversation picked to resume (Claude only), and the kept-alive session that holds it (a host: reattached). */
  resumeId?: string;
  attach?: string;
  name?: { name: string; auto: boolean };
  saveDefaults?: boolean;
  /** Keep alive can be offered (the browser demo has no server). */
  canKeep: boolean;
  /** On a host with "share one account" and a Claude pane open: the account is imposed, whatever the select says. */
  shared?: boolean;
}

/** The launch for what the dialog holds, or null when it can't open: a bad folder, a "what" or account that can't be picked, or
 *  a conversation that can't be resumed as asked (never silently a new one instead). */
export function planOf(d: PlanInput): LaunchPlan | null {
  if (!cwdOk(d.place, d.what, d.cwd) || !pickable(d.whats, d.what)) return null;
  const nm: NameReq = d.name ? { name: d.name.name, ...(d.name.auto ? { autoName: true } : {}) } : {};
  const claude = d.what === 'claude';
  if (d.resumeId !== undefined && (!claude || !isRemoteSessionId(d.resumeId))) return null;
  if (d.attach !== undefined && (d.place === LOCAL || !claude || !d.resumeId || !isTmuxName(d.attach))) return null;
  if (d.place === LOCAL) {
    const cwd = d.cwd.trim() || undefined;
    const at = cwd ? { cwd } : {};
    if (claude) {
      const target = pickable(d.accounts, d.account) ? targetOfPick(d.account) : undefined;
      if (!target || target.kind === 'server') return null;
      // A conversation lives in one account's folder: resumed only with that account picked by hand.
      if (d.resumeId && target.kind !== 'account') return null;
      return { kind: 'local-claude', target, ...at, ...(d.resumeId ? { resumeId: d.resumeId } : {}), ...nm };
    }
    if (d.what.startsWith('kind:')) {
      const id = pickable(d.accounts, d.account) ? resumeAccount(d.account) : undefined;
      return id ? { kind: 'local-account', accountId: id, ...at, ...nm } : null;
    }
    if (d.what === 'codex') return { kind: 'local-codex', ...at, ...nm };
    if (d.what.startsWith('shell:')) return { kind: 'local-shell', shellId: d.what.slice(6), ...at, ...nm };
    return null;
  }
  const hostId = d.place;
  if (d.what === 'shell') return { kind: 'remote-shell', hostId, ...nm };
  const cwd = d.cwd.trim() || '~';
  // Reattaching a kept-alive session keeps it alive (the browser demo never has one).
  const keep = d.canKeep && (d.keep || d.attach !== undefined);
  const agent = remoteAgentOf(d.what);
  if (agent) return { kind: 'remote-agent', hostId, agent, keep, cwd, args: [...d.args], ...nm };
  if (!claude) return null;
  const target = d.shared ? null : pickable(d.accounts, d.account) ? targetOfPick(d.account) : undefined;
  if (target === undefined) return null;
  if (d.attach !== undefined && !keep) return null;
  return {
    kind: 'remote-claude', hostId, target, keep, cwd, args: [...d.args], saveDefaults: !!d.saveDefaults,
    ...(d.resumeId ? { sessionId: d.resumeId } : {}), ...(d.attach ? { tmux: d.attach } : {}), ...nm,
  };
}

/** How long after the dialog opens an Enter is ignored: keys typed ahead for the terminal (Ctrl+Shift+N, then Enter) must not
 *  launch anything (on a host it may send a token). */
export const ENTER_GRACE_MS = 400;

/** Enter in a field of the dialog opens the session only from a text field, with nothing else open on top of it (the
 *  conversation list, the folder browser, a host key or SSH prompt), not held down, and not typed ahead. */
export function enterOpens(e: { key: string; targetType?: string; isComposing?: boolean; repeat?: boolean }, s: { overlay: boolean; valid: boolean; sinceOpenMs: number }): boolean {
  return e.key === 'Enter' && !e.isComposing && !e.repeat && !s.overlay && s.valid && s.sinceOpenMs >= ENTER_GRACE_MS && e.targetType === 'text';
}

/** A folder the remote browser offers: its path, shown with `~` for the home folder, and whether it can be chosen (a folder
 *  Orchestra can quote). Server names are data: one line. */
export function browseRow(dir: string, home: string, name: string): { path: string; shown: string; ok: boolean } | null {
  // eslint-disable-next-line no-control-regex
  if (!name || name === '.' || name === '..' || /[\u0000-\u001f\u007f/]/.test(name)) return null;
  const path = `${dir.replace(/\/+$/, '')}/${name}`;
  const shown = homeRel(path, home);
  return { path, shown, ok: validRemoteDir(shown) };
}

/** `/home/me/x` -> `~/x` (and the home folder itself -> `~`); anything else as is. */
export function homeRel(path: string, home: string): string {
  const h = home.replace(/\/+$/, '');
  if (h && path === h) return '~';
  if (h && path.startsWith(`${h}/`)) return `~${path.slice(h.length)}`;
  return path;
}
