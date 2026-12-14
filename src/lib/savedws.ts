// Saved workspaces ("saved tabs"): named copies of a tab so it can be reopened, and the closed-tabs list. Pure module (no Svelte
// or Tauri): tested with `node --test`.
//
// What is saved: the grid (columns, rows and their sizes) and, per pane, its place, kind, title, icon, folder, command, the
// reference to the host or account, its account tag and Super Intelligence level, and, for a Claude pane, its conversation
// (`session` for a local one; the remote pane's own `remote` with its conversation id, folder, name, `claude` arguments and
// kept-alive tmux session, plus `dest`, the host's destination when it was saved). What is NOT: pane ids (they belong to live
// PTYs), the terminal output, a conversation the user ended, the host-reported account of a kept-alive session, nor anything that
// looks like a secret in the environment. Opening it creates a tab with new ids; Duplicate starts NEW conversations (the
// original is still open). A remote pane is rebuilt from its saved host and account at launch (store `refreshSshSpec`), and only
// if the host still has the destination it was saved with: nothing saved can point a token at another server.
//
// Saved tabs travel in backups. Read from a FILE (`normalizeSaved(raw)` without `full`), only the plain fields are taken: no
// remote pane, conversation, tag or level (a remote pane comes back as a plain SSH pane of its host). Only this computer's
// state.json and a trusted encrypted restore read them `full`.
import { cleanSleep } from './lifecycle.ts';
import { cleanUserName } from './panename.ts';
import { isSessionId, restorableSpec, stripResume, uid } from './model.ts';
import type { GridMode, Pane, PaneKind, PaneSpec, Workspace } from './model.ts';
import { cleanMode } from './gridlayout.ts';
import { cleanOverride } from './statusbar.ts';
import type { ItemId } from './statusbar.ts';
import { cleanRemote } from './remotelaunch.ts';
import type { RemoteClaudePane } from './remotelaunch.ts';
import { cleanLevel } from './simode.ts';

/** A remote pane as saved: what the live pane remembers (without the host-reported `liveAccountId`) and the destination of its
 *  host when it was saved (hostgrants.ts `destinationKey`). */
export type SavedRemote = Omit<RemoteClaudePane, 'liveAccountId'> & { dest?: string };

/** Saved pane: what `Pane` has minus the live id, the live session record, the runtime flags and the live `remote`. */
export type SavedPane = Omit<Pane, 'id' | 'lastSession' | 'siHooked' | 'held' | 'remote'> & {
  remote?: SavedRemote;
  /** Local agent pane: the conversation it was in (resumed at launch if its transcript is still there). */
  session?: string;
};

export interface SavedWorkspace {
  /** The saved entry's own id (`sw-…`), not any tab's. */
  id: string;
  name: string;
  /** Milliseconds since 1970 of the last time it was saved or overwritten. */
  savedAt: number;
  cols: number[];
  rows: number[];
  panes: SavedPane[];
  statusBarItems?: ItemId[];
  /** Automatic or "1+2" (gridlayout.ts); absent = the plain grid. */
  layout?: GridMode;
}

/** A tab in the closed-tabs list: its snapshot, when it was closed and the saved tab it was linked to. */
export interface ClosedTab extends SavedWorkspace { closedAt: number; savedId?: string }

export const SAVED_LIMITS = { count: 100, name: 60, panes: 64, tracks: 8, closed: 20 } as const;

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v);
// eslint-disable-next-line no-control-regex
const CTRL = /[\u0000-\u001f\u007f-\u009f]/g;

/** Clean single-line name; '' if nothing is left. */
export function cleanName(v: unknown): string {
  return typeof v === 'string' ? v.replace(CTRL, '').trim().slice(0, SAVED_LIMITS.name) : '';
}

/** Name comparison ignoring case and extra spaces (for name clashes). */
const nameKey = (s: string): string => cleanName(s).toLocaleLowerCase();

/** Environment that isn't saved: the vault entry name (regenerated from the host) and any secret-looking key. */
const SECRETISH = /pass(word|phrase)?|secret|token|credential|api_?key|auth/i;
const ASKPASS_ENV = 'ORCHESTRA_ASKPASS_KEY';
/** The askpass variables Orchestra sets itself (the entry name, and the in-app login channel of background calls, which a
 *  pane never has): never saved, never taken from a file. */
const isAskpassEnv = (k: string): boolean => k === ASKPASS_ENV || k.startsWith('ORCHESTRA_ASKPASS_');

/** An agent's command without resuming anything: `--resume <id>` and `--continue` removed. */
export function freshAgentSpec(spec: PaneSpec): PaneSpec {
  const s = stripResume(spec);
  const args = s.args ?? [];
  const last = args[args.length - 1] ?? '';
  const next = last.replace(/ --continue(?= |$)/, '');
  return next === last ? s : { ...s, args: [...args.slice(0, -1), next] };
}

function savedSpec(kind: PaneKind, spec: PaneSpec, cwd: string | undefined): PaneSpec {
  let s = restorableSpec(spec);
  if (kind === 'agent') s = freshAgentSpec(s);
  const out: PaneSpec = { program: s.program, args: [...(s.args ?? [])] };
  const dir = cwd || s.cwd;
  if (dir) out.cwd = dir;
  if (s.env && kind !== 'ssh') { // SSH: the environment is only the vault one, rebuilt from the host on open
    const env = Object.fromEntries(Object.entries(s.env).filter(([k]) => !isAskpassEnv(k) && !SECRETISH.test(k)));
    if (Object.keys(env).length) out.env = env;
  }
  return out;
}

const ID = /^[A-Za-z0-9][A-Za-z0-9_.:-]{0,79}$/;

export interface ToSavedOpts {
  name: string;
  id?: string;
  now?: number;
  /** Each pane's current folder according to the terminal (if known, it wins over the startup one). */
  liveCwd?: Record<string, string | undefined>;
  /** Keep each Claude pane's conversation (Save, autosave, the closed-tabs list). Duplicate leaves it out. */
  sessions?: boolean;
  /** Destination key of a saved host (hostgrants.ts `destinationKey`), stored with its remote panes. */
  dest?: (hostId: string) => string | undefined;
}

/** A live remote pane as saved. */
function savedRemote(r: unknown, dest: string | undefined): SavedRemote | undefined {
  const c = cleanRemote(r);
  if (!c) return undefined;
  const { liveAccountId: _l, ...rest } = c;
  const out: SavedRemote = { ...rest };
  if (dest) out.dest = dest;
  return out;
}

/** From tab to saved entry. Doesn't mutate `ws`. */
export function toSaved(ws: Workspace, opts: ToSavedOpts): SavedWorkspace {
  const panes: SavedPane[] = ws.panes.slice(0, SAVED_LIMITS.panes).map((p) => {
    const sp: SavedPane = {
      col: p.col, row: p.row, colSpan: p.colSpan, rowSpan: p.rowSpan, parked: p.parked,
      kind: p.kind, icon: p.icon, title: p.title,
      spec: savedSpec(p.kind, p.spec, p.kind === 'ssh' ? undefined : opts.liveCwd?.[p.id]),
    };
    if (p.ref) sp.ref = p.ref;
    if (p.tagId && ID.test(p.tagId)) sp.tagId = p.tagId;
    const si = cleanLevel(p.si);
    if (si) sp.si = si;
    if (p.kind === 'ssh' && p.ref && p.remote) {
      const r = savedRemote(p.remote, opts.dest?.(p.ref));
      if (r) sp.remote = r;
    }
    const ls = p.lastSession;
    if (opts.sessions && p.kind === 'agent' && ls && !ls.ended && isSessionId(ls.id)) sp.session = ls.id;
    // Hibernated or detached (lifecycle.ts): reopened the same way, never launched by itself. This computer only.
    const sleep = cleanSleep(p.sleep);
    if (sleep) sp.sleep = sleep;
    // The pane's own name (panename.ts) and the title it goes back to; Claude's name for the conversation only with it.
    const name = cleanUserName(p.name);
    if (name) { sp.name = name; if (typeof p.baseTitle === 'string') sp.baseTitle = p.baseTitle.replace(CTRL, '').slice(0, 200); }
    const auto = cleanUserName(p.autoName);
    if (auto && opts.sessions) sp.autoName = auto;
    return sp;
  });
  const sw: SavedWorkspace = {
    id: opts.id ?? uid('sw'), name: cleanName(opts.name) || cleanName(ws.name) || 'Workspace', savedAt: opts.now ?? Date.now(),
    cols: [...ws.cols], rows: [...ws.rows], panes,
  };
  const sbi = cleanOverride(ws.statusBarItems);
  if (sbi) sw.statusBarItems = sbi;
  const mode = cleanMode(ws.layout);
  if (mode) sw.layout = mode;
  return sw;
}

/** From saved entry to a new tab: new tab and pane ids. Doesn't mutate `sw`. */
export function fromSaved(sw: SavedWorkspace, name?: string): Workspace {
  const ws: Workspace = {
    id: uid('ws'), name: cleanName(name) || sw.name, cols: [...sw.cols], rows: [...sw.rows],
    panes: sw.panes.map(paneFromSaved),
  };
  if (sw.statusBarItems) ws.statusBarItems = [...sw.statusBarItems];
  const mode = cleanMode(sw.layout);
  if (mode) ws.layout = mode;
  return ws;
}

/** Copy of an open tab (Duplicate): same layout, new panes without a Claude session. */
export function duplicateWorkspace(ws: Workspace, name: string, liveCwd?: Record<string, string | undefined>): Workspace {
  return fromSaved(toSaved(ws, { name, liveCwd }), name);
}

/** The pane of a saved entry as a live pane (new id). The conversation and the saved destination stay out: the store turns
 *  `session` into `lastSession` with the account folder of THIS computer and checks `dest` against the host before launching. */
export function paneFromSaved(p: SavedPane): Pane {
  const { remote, session: _s, ...rest } = JSON.parse(JSON.stringify(p)) as SavedPane;
  const pane: Pane = { ...rest, id: uid('t') };
  if (remote) { const { dest: _d, ...r } = remote; pane.remote = r; }
  return pane;
}

export function findByName(list: readonly SavedWorkspace[], name: string, exceptId?: string): SavedWorkspace | undefined {
  const k = nameKey(name);
  return k ? list.find((s) => s.id !== exceptId && nameKey(s.name) === k) : undefined;
}

export type SaveResult =
  | { ok: true; list: SavedWorkspace[]; saved: SavedWorkspace; replaced: boolean }
  | { ok: false; reason: 'empty' | 'conflict' | 'full'; existing?: SavedWorkspace };

/**
 * Adds `sw`. If there is already one with that name: without `overwrite`, `conflict` (the UI asks); with it, replaces it keeping
 * its id and its place in the list. Doesn't mutate `list`.
 */
export function upsertSaved(list: readonly SavedWorkspace[], sw: SavedWorkspace, overwrite = false): SaveResult {
  const name = cleanName(sw.name);
  if (!name) return { ok: false, reason: 'empty' };
  const existing = findByName(list, name);
  if (existing) {
    if (!overwrite) return { ok: false, reason: 'conflict', existing };
    const saved = { ...sw, id: existing.id, name: existing.name }; // THAT one is overwritten: keeps its id and its name
    return { ok: true, list: list.map((s) => (s.id === existing.id ? saved : s)), saved, replaced: true };
  }
  if (list.length >= SAVED_LIMITS.count) return { ok: false, reason: 'full' };
  const saved = { ...sw, name };
  return { ok: true, list: [...list, saved], saved, replaced: false };
}

/** Overwrites saved entry `id` with the content of `sw` (same name and id). */
export function overwriteSaved(list: readonly SavedWorkspace[], id: string, sw: SavedWorkspace): SavedWorkspace[] {
  return list.map((s) => (s.id === id ? { ...sw, id: s.id, name: s.name } : s));
}

export type RenameResult = { ok: true; list: SavedWorkspace[] } | { ok: false; reason: 'empty' | 'conflict' | 'missing' };

export function renameSaved(list: readonly SavedWorkspace[], id: string, name: string): RenameResult {
  const n = cleanName(name);
  if (!n) return { ok: false, reason: 'empty' };
  if (!list.some((s) => s.id === id)) return { ok: false, reason: 'missing' };
  if (findByName(list, n, id)) return { ok: false, reason: 'conflict' };
  return { ok: true, list: list.map((s) => (s.id === id ? { ...s, name: n } : s)) };
}

export function deleteSaved(list: readonly SavedWorkspace[], id: string): SavedWorkspace[] {
  return list.filter((s) => s.id !== id);
}

/** Search in the list: by name and by the titles of its panes; with no text, all. Most recent first. */
export function filterSaved(list: readonly SavedWorkspace[], query: string): SavedWorkspace[] {
  const q = query.trim().toLocaleLowerCase();
  const hit = (s: SavedWorkspace) => !q || s.name.toLocaleLowerCase().includes(q) || s.panes.some((p) => p.title.toLocaleLowerCase().includes(q));
  return list.filter(hit).sort((a, b) => b.savedAt - a.savedAt);
}

/** "Base", "Base 2", "Base 3"… the first one that doesn't clash with `taken`. */
export function uniqueName(base: string, taken: readonly string[]): string {
  const b = cleanName(base) || 'Workspace';
  const used = new Set(taken.map(nameKey));
  if (!used.has(nameKey(b))) return b;
  for (let i = 2; ; i++) {
    const n = `${b.slice(0, SAVED_LIMITS.name - 4)} ${i}`;
    if (!used.has(nameKey(n))) return n;
  }
}

// ---------- reading what was saved (state on disk or backup) ----------

const PANE_KINDS: readonly PaneKind[] = ['shell', 'ssh', 'agent'];
const int = (v: unknown, min: number, max: number, dflt: number): number =>
  typeof v === 'number' && Number.isFinite(v) ? Math.min(max, Math.max(min, Math.trunc(v))) : dflt;

function tracks(v: unknown): number[] | null {
  if (!Array.isArray(v) || v.length < 1 || v.length > SAVED_LIMITS.tracks) return null;
  if (!v.every((n) => typeof n === 'number' && Number.isFinite(n) && n > 0)) return null;
  const sum = (v as number[]).reduce((a, b) => a + b, 0);
  return (v as number[]).map((n) => n / sum);
}

function specOf(raw: unknown): PaneSpec | null {
  if (!isObj(raw) || typeof raw.program !== 'string' || !raw.program.trim() || raw.program.length > 1000) return null;
  if (!Array.isArray(raw.args) || raw.args.length > 64 || !raw.args.every((a) => typeof a === 'string' && a.length <= 8000 && !a.includes('\u0000'))) return null;
  const spec: PaneSpec = { program: raw.program.trim(), args: [...(raw.args as string[])] };
  if (typeof raw.cwd === 'string' && raw.cwd && raw.cwd.length <= 1000 && !raw.cwd.includes('\u0000')) spec.cwd = raw.cwd;
  if (isObj(raw.env)) {
    const env: Record<string, string> = {};
    for (const [k, v] of Object.entries(raw.env).slice(0, 64)) {
      if (typeof v !== 'string' || v.length > 4000 || v.includes('\u0000') || !/^[A-Za-z_][A-Za-z0-9_]{0,99}$/.test(k)) continue;
      if (isAskpassEnv(k) || SECRETISH.test(k)) continue;
      env[k] = v;
    }
    if (Object.keys(env).length) spec.env = env;
  }
  return spec;
}

/** How saved tabs are read. `full`: this computer's state.json (or a trusted encrypted restore): remote panes, conversations,
 *  tags and levels are kept. Without it (anything read from or written to a file): only the plain fields. */
export interface ReadOpts { full?: boolean }

function paneOf(raw: unknown, cols: number, rows: number, opts: ReadOpts = {}): SavedPane | null {
  if (!isObj(raw)) return null;
  const kind = PANE_KINDS.includes(raw.kind as PaneKind) ? (raw.kind as PaneKind) : null;
  const spec = specOf(raw.spec);
  if (!kind || !spec) return null;
  if (kind === 'ssh') delete spec.env;
  const col = int(raw.col, 0, cols - 1, 0);
  const row = int(raw.row, 0, rows - 1, 0);
  const p: SavedPane = {
    col, row, colSpan: int(raw.colSpan, 1, cols - col, 1), rowSpan: int(raw.rowSpan, 1, rows - row, 1), parked: raw.parked === true,
    kind, icon: cleanName(raw.icon).slice(0, 40) || 'terminal', title: typeof raw.title === 'string' ? raw.title.replace(CTRL, '').slice(0, 200) : '',
    spec: kind === 'agent' ? freshAgentSpec(spec) : spec,
  };
  const ref = cleanName(raw.ref);
  if (ref) p.ref = ref.slice(0, 200);
  const name = cleanUserName(raw.name);
  if (name) { p.name = name; if (typeof raw.baseTitle === 'string') p.baseTitle = raw.baseTitle.replace(CTRL, '').slice(0, 200); }
  if (opts.full) {
    if (typeof raw.tagId === 'string' && ID.test(raw.tagId)) p.tagId = raw.tagId;
    const si = cleanLevel(raw.si);
    if (si) p.si = si;
    if (kind === 'ssh' && p.ref && isObj(raw.remote)) {
      const dest = typeof raw.remote.dest === 'string' && raw.remote.dest.length <= 600 ? raw.remote.dest : undefined;
      const r = savedRemote(raw.remote, dest);
      if (r) p.remote = r;
    }
    if (kind === 'agent' && isSessionId(raw.session)) p.session = raw.session;
    const sleep = cleanSleep(raw.sleep);
    if (sleep) p.sleep = sleep;
    const auto = cleanUserName(raw.autoName);
    if (auto) p.autoName = auto;
  }
  return p;
}

/** A plain copy of a saved pane (what a plain backup carries): no remote pane, conversation, tag or level. */
export function plainSavedPane(p: SavedPane): SavedPane {
  const { remote: _r, session: _s, tagId: _t, si: _i, sleep: _z, autoName: _a, ...rest } = p;
  return rest;
}

/**
 * Saved list read from disk or from a backup: anything that isn't a list gives `[]` (states from before this feature), broken
 * entries are dropped, repeated ids are rebuilt, repeated names are numbered and it's trimmed to the cap.
 */
export function normalizeSaved(raw: unknown, opts: ReadOpts = {}): SavedWorkspace[] {
  if (!Array.isArray(raw)) return [];
  const out: SavedWorkspace[] = [];
  const ids = new Set<string>();
  for (const r of raw) {
    if (out.length >= SAVED_LIMITS.count) break;
    const sw = entryOf(r, ids, opts);
    if (!sw) continue;
    sw.name = uniqueName(sw.name, out.map((s) => s.name));
    out.push(sw);
  }
  return out;
}

/** One saved entry (or closed tab) read from disk or a file; null if broken. Takes a new id if it repeats one in `ids`. */
function entryOf(r: unknown, ids: Set<string>, opts: ReadOpts): SavedWorkspace | null {
  if (!isObj(r)) return null;
  const cols = tracks(r.cols);
  const rows = tracks(r.rows);
  const name = cleanName(r.name);
  if (!cols || !rows || !name || !Array.isArray(r.panes)) return null;
  const panes = r.panes.slice(0, SAVED_LIMITS.panes).map((p) => paneOf(p, cols.length, rows.length, opts)).filter((p): p is SavedPane => !!p);
  let id = typeof r.id === 'string' && ID.test(r.id) ? r.id : uid('sw');
  while (ids.has(id)) id = uid('sw');
  ids.add(id);
  const sw: SavedWorkspace = {
    id, name,
    savedAt: typeof r.savedAt === 'number' && Number.isFinite(r.savedAt) && r.savedAt > 0 ? r.savedAt : 0,
    cols, rows, panes,
  };
  const sbi = cleanOverride(r.statusBarItems);
  if (sbi) sw.statusBarItems = sbi;
  const mode = cleanMode(r.layout);
  if (mode) sw.layout = mode;
  return sw;
}

/** A saved list as a plain backup carries it (see `plainSavedPane`). */
export function plainSaved(list: readonly SavedWorkspace[]): SavedWorkspace[] {
  return list.map((s) => ({ ...s, panes: s.panes.map(plainSavedPane) }));
}

// ---------- closed tabs ----------

/** Closed-tabs list read from disk or a trusted restore: like `normalizeSaved`, plus when it was closed and its link (names may
 *  repeat: two closed copies of one tab are two entries). Newest first, capped. */
export function normalizeClosed(raw: unknown, opts: ReadOpts = {}): ClosedTab[] {
  if (!Array.isArray(raw)) return [];
  const out: ClosedTab[] = [];
  const ids = new Set<string>();
  for (const r of raw) {
    if (out.length >= SAVED_LIMITS.closed) break;
    const sw = entryOf(r, ids, opts);
    if (!sw || !sw.panes.length) continue;
    const rr = r as Record<string, unknown>;
    const c: ClosedTab = { ...sw, closedAt: typeof rr.closedAt === 'number' && Number.isFinite(rr.closedAt) && rr.closedAt > 0 ? rr.closedAt : 0 };
    if (opts.full && typeof rr.savedId === 'string' && ID.test(rr.savedId)) c.savedId = rr.savedId;
    out.push(c);
  }
  return out.sort((a, b) => b.closedAt - a.closedAt);
}

/** Puts a closed tab first. A tab without panes is not kept. Returns the list and the entries pushed out by the cap (their
 *  kept-alive sessions are named to the user: nothing can reattach them any more). */
export function pushClosed(list: readonly ClosedTab[], tab: ClosedTab): { list: ClosedTab[]; evicted: ClosedTab[] } {
  if (!tab.panes.length) return { list: [...list], evicted: [] };
  const all = [tab, ...list.filter((c) => c.id !== tab.id)];
  return { list: all.slice(0, SAVED_LIMITS.closed), evicted: all.slice(SAVED_LIMITS.closed) };
}

/** Kept-alive tmux sessions named by these entries (`<title> (orch-…)`), for a notice. */
export function keptSessions(list: readonly SavedWorkspace[]): string[] {
  return list.flatMap((s) => s.panes.filter((p) => p.remote?.tmux).map((p) => `${p.title} (${p.remote!.tmux})`));
}

// ---------- autosave ----------

/** What decides whether a linked saved tab must be rewritten (not its time or id). */
export function savedSig(s: Pick<SavedWorkspace, 'cols' | 'rows' | 'panes' | 'layout' | 'statusBarItems'>): string {
  return JSON.stringify([s.cols, s.rows, s.panes, s.layout ?? null, s.statusBarItems ?? null]);
}

/**
 * After a restore (UI-12): the restored tabs (`restored`) whose content is not their saved entry's lose their link, so that with
 * autosave on the first save never writes a tab the import changed over the restored saved tab. Returns the tab ids to unlink.
 * `snapOf`: the tab as autosave would save it (null when it can't be taken).
 */
export function staleRestoredLinks(tabs: readonly { id: string; savedId?: string }[], saved: readonly SavedWorkspace[], restored: ReadonlySet<string>,
  snapOf: (tabId: string, name: string) => SavedWorkspace | null, autosave: boolean): string[] {
  if (!autosave) return [];
  return tabs.filter((w) => {
    if (!w.savedId || !restored.has(w.id)) return false;
    const cur = saved.find((x) => x.id === w.savedId);
    const snap = cur ? snapOf(w.id, cur.name) : null;
    return !cur || !snap || !sameContent(cur, snap);
  }).map((w) => w.id);
}

/** Same content for autosave (a linked tab whose snapshot is this would rewrite nothing). */
export const sameContent = (a: SavedWorkspace, b: SavedWorkspace): boolean => savedSig(a) === savedSig(b);

/**
 * Autosave of a linked tab: the saved entry `id` takes the tab's content when it changed (keeping its id and name). A tab
 * with no panes never blanks it. Returns the same list when nothing changes (nothing to persist).
 */
export function autosaveInto(list: SavedWorkspace[], id: string, snap: SavedWorkspace): SavedWorkspace[] {
  const cur = list.find((s) => s.id === id);
  if (!cur || !snap.panes.length || savedSig(cur) === savedSig(snap)) return list;
  return list.map((s) => (s.id === id ? { ...snap, id: s.id, name: s.name } : s));
}

/**
 * A linked tab is being closed: with autosave on, its saved entry takes the tab's last snapshot (the one Recently closed gets
 * too), since the next save no longer finds the tab. Same rules as `autosaveInto` (never blanked by a tab without panes).
 * Returns a copy of `snap` inside the list, never the object itself (Recently closed keeps its own).
 */
export function closeIntoSaved(list: SavedWorkspace[], id: string, snap: SavedWorkspace, autosave: boolean): SavedWorkspace[] {
  if (!autosave) return list;
  return autosaveInto(list, id, JSON.parse(JSON.stringify(snap)) as SavedWorkspace);
}

// ---------- the same conversation in two panes ----------

/** What identifies a pane's conversation: a local one (`l|account|id`), a remote one (`r|destination|id`) and a kept-alive
 *  session (`t|destination|tmux`). Remote ones go by the host's destination, not its id (a restore may re-id hosts). */
export interface ConvLike { kind: PaneKind; ref?: string; session?: string; remoteSession?: string; agentSession?: string; tmux?: string; dest?: string }

export function convKeys(c: ConvLike): string[] {
  const out: string[] = [];
  if (c.kind === 'agent' && c.ref && isSessionId(c.session)) out.push(`l|${c.ref}|${c.session}`);
  if (c.kind === 'ssh' && c.dest) {
    if (c.remoteSession) out.push(`r|${c.dest}|${c.remoteSession}`);
    if (c.agentSession) out.push(`a|${c.dest}|${c.agentSession}`); // a Codex / opencode conversation (plan F6.2)
    if (c.tmux) out.push(`t|${c.dest}|${c.tmux}`);
  }
  return out;
}

/** Which of `want` (index -> its conversation) is already open in `open` (pane id + tab id -> its conversation): index -> where. */
export function openConflicts(want: readonly ConvLike[], open: readonly (ConvLike & { paneId: string; wsId: string })[]): Map<number, { paneId: string; wsId: string }> {
  const at = new Map<string, { paneId: string; wsId: string }>();
  for (const o of open) for (const k of convKeys(o)) if (!at.has(k)) at.set(k, { paneId: o.paneId, wsId: o.wsId });
  const out = new Map<number, { paneId: string; wsId: string }>();
  want.forEach((w, i) => { for (const k of convKeys(w)) { const hit = at.get(k); if (hit) { out.set(i, hit); break; } } });
  return out;
}

/** Every pane of the entry is already open, all in ONE tab: that tab (open it instead of a copy); otherwise null. */
export function wholeTabOpenIn(count: number, conflicts: Map<number, { wsId: string }>): string | null {
  if (!count || conflicts.size !== count) return null;
  const tabs = new Set([...conflicts.values()].map((c) => c.wsId));
  return tabs.size === 1 ? [...tabs][0] : null;
}

/**
 * Merges a backup's saved entries with the current ones: one already there (same id, or same name and same content) is skipped; if the
 * name clashes with a different one, it comes in with a numbered name. Returns the new list and how many came in / were skipped.
 */
export function mergeSaved(cur: readonly SavedWorkspace[], incoming: readonly SavedWorkspace[]): { list: SavedWorkspace[]; added: number; skipped: number; addedIds: Map<string, string> } {
  const list = [...cur];
  let added = 0;
  let skipped = 0;
  /** Incoming id -> its id in `list`, for the entries this merge ADDED only (a link to a skipped one is never followed:
   *  that entry is one already here, and a file must not tie its tab to it). */
  const addedIds = new Map<string, string>();
  const sig = (s: SavedWorkspace) => JSON.stringify([s.cols, s.rows, s.panes, s.layout ?? null]);
  for (const s of incoming) {
    const same = list.find((x) => x.id === s.id) ?? findByName(list, s.name);
    if (same && (same.id === s.id || sig(same) === sig(s))) { skipped++; continue; }
    if (list.length >= SAVED_LIMITS.count) { skipped++; continue; }
    const ids = new Set(list.map((x) => x.id));
    let id = s.id;
    while (ids.has(id)) id = uid('sw');
    list.push({ ...s, id, name: uniqueName(s.name, list.map((x) => x.name)) });
    if (!addedIds.has(s.id)) addedIds.set(s.id, id);
    added++;
  }
  return { list, added, skipped, addedIds };
}
