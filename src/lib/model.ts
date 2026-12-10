// Pure model (no Svelte or Tauri) so it can be tested with `node --test`.
// Erasable TS syntax only: no enums or namespaces.
import { cleanSameAs } from './subgroups.ts';
import { cleanFolderPath } from './folderpath.ts';
import { t } from './i18n.ts';
import type { ItemId } from './statusbar.ts';
import { cleanEnvRows } from './agentenv.ts';
import type { EnvRow } from './agentenv.ts';
import type { SiLevel } from './simode.ts';
import type { Sleep } from './lifecycle.ts';
import type { HostClaude, RemoteClaudePane, RemoteClaudeSpawn } from './remotelaunch.ts';
import { cleanClaudeLogins, cleanHostClaude, validRemoteDir } from './remotelaunch.ts';
import { cleanClaudeArgs } from './claudeargs.ts';
import { KIND_IDS, commandHead, expandEnv, isLoginCommand, joinWin, kindOf, plainCommand, resumePattern, resumeSuffix } from './agentkinds.ts';

export type PaneKind = 'shell' | 'ssh' | 'agent';

export interface PaneSpec {
  program: string;
  args: string[];
  cwd?: string;
  env?: Record<string, string>;
  /** Remote Claude pane: Rust appends the remote command and delivers the account token (only its vault entry NAME is here).
   *  Rebuilt from the saved host and account at every launch (see remotelaunch.ts); never saved in a backup, a saved or a closed tab. */
  remoteClaude?: RemoteClaudeSpawn;
}

export interface Pane {
  id: string;
  /** Cell in the grid. `parked` = alive but without a visible slot. */
  col: number;
  row: number;
  colSpan: number;
  rowSpan: number;
  parked: boolean;
  kind: PaneKind;
  icon: string;
  title: string;
  /** Reference to the source profile (host, shell, agent) for restarting or display. */
  ref?: string;
  spec: PaneSpec;
  /** Last Claude session hosted by this pane (seen by the agent scan). Used to resume it on reopen. */
  lastSession?: LastSession;
  /** Super Intelligence level chosen for this pane (absent = the account's or the global default). See simode.ts. */
  si?: SiLevel;
  /** The pane's process was launched with the Super Intelligence hooks (a level set later applies without a restart). */
  siHooked?: boolean;
  /** SSH pane that runs Claude Code on its host with an account token (see remotelaunch.ts). */
  remote?: RemoteClaudePane;
  /** The account tag this pane was opened with (acctags.ts), local or remote: rotation on a usage limit and "Next account in
   *  tag" stay inside it. Dropped when the tag is deleted or the user switches to an account outside it. */
  tagId?: string;
  /** A pane kept in its tab but not launched (see `HeldReason`): restored from a saved tab, the closed-tabs list or a
   *  backup, it could not open as it was (its host or account is gone, its conversation is open in another pane) or it came
   *  from an imported file and waits for a click. It keeps its data, so a saved tab never loses it; the grid shows a
   *  placeholder with what to do. Never launched while set. */
  held?: HeldReason;
  /** No process on purpose (lifecycle.ts): `hibernated` = Claude was closed, a click resumes the same conversation;
   *  `detached` = a kept-alive pane let go of its tmux session, which keeps running on the server. Never relaunched by itself. */
  sleep?: Sleep;
  /** The name the user gave this pane (double-click on its title; panename.ts). A remote Claude pane keeps it in `remote.name`. */
  name?: string;
  /** The name Claude Code gave the conversation (its terminal title, without the status glyph). Claude panes only. */
  autoName?: string;
  /** A pane that is not Claude: its title before the user renamed it, given back when the name is cleared. */
  baseTitle?: string;
}

/** Why a pane is held: `host` its saved host is gone; `account` its account is gone; `elsewhere` its conversation (or kept-alive
 *  session) is open in another pane; `imported` it came from an imported backup and starts only on a click. */
export type HeldReason = 'host' | 'account' | 'elsewhere' | 'imported';
export const HELD_REASONS: readonly HeldReason[] = ['host', 'account', 'elsewhere', 'imported'];

/** `id` = session UUID; `dir` = folder of the account where its transcript lives; `ended` = the user closed it (/exit);
 *  `since` = when (ms) Orchestra first saw that session in this pane (breaks ties between two panes with the same one). */
export interface LastSession { id: string; dir: string; ended?: boolean; since?: number }

export interface Workspace {
  id: string;
  name: string;
  cols: number[]; // fractions, they add up to 1
  rows: number[];
  panes: Pane[];
  focusId?: string;
  maximizedId?: string;
  /** This tab's own status bar items (absent = the global list). See statusbar.ts. */
  statusBarItems?: ItemId[];
  /** Layout mode (gridlayout.ts). Absent = the plain `cols` × `rows` grid. 'auto' follows the pane count and grows instead of
   *  sending a pane to the background; '1+2' is one big pane on the left and two stacked on the right. */
  layout?: GridMode;
  /** The saved tab this tab is linked to (savedws.ts): opened from it or saved as it. With «Keep saved tabs up to date» on,
   *  the saved tab follows this one; opening it again goes back to this tab. */
  savedId?: string;
}

export type GridMode = 'auto' | '1+2';
export const GRID_MODES: readonly GridMode[] = ['auto', '1+2'];

/** Permission given to agents (Claude, Codex...) to use this host via MCP. */
export type AgentAccess = 'none' | 'read' | 'ask' | 'full';

export type AuthMethod = 'agent' | 'key' | 'password';
export const AUTH_METHODS: AuthMethod[] = ['agent', 'key', 'password'];

/** What to do with the server fingerprint on hosts with a saved secret (askpass can't answer "yes/no").
 *  'confirm' = Orchestra shows the fingerprint and asks before trusting; 'accept-new' = trust the first time. */
export type HostKeyPolicy = 'confirm' | 'accept-new';
export const HOST_KEY_POLICIES: readonly HostKeyPolicy[] = ['confirm', 'accept-new'];
/** Per-host value: 'default' = follow the global setting. */
export type HostKeyChoice = 'default' | HostKeyPolicy;
export const HOST_KEY_CHOICES: readonly HostKeyChoice[] = ['default', 'confirm', 'accept-new'];

export interface Host {
  id: string;
  name: string;
  group?: string;
  tags: string[];
  color?: string;
  host: string;
  user?: string;
  port?: number;
  /** 'agent' = ssh-agent / ~/.ssh/config / whatever the terminal asks for (classic behavior). */
  authMethod: AuthMethod;
  identityFile?: string;
  /** Flags only: the secret lives in Windows Credential Manager, never here. */
  hasPassword?: boolean;
  hasPassphrase?: boolean;
  /** Fingerprint of a server with a saved secret. Absent or 'default' = the global setting. */
  hostKeyPolicy?: HostKeyChoice;
  proxyJump?: string;
  /** Remote command on connect (e.g. `cd /srv/app && bash -l`). */
  command?: string;
  /** Resumes/creates a persistent tmux session on the remote. */
  tmux?: boolean;
  /** Opens a second small (non-interactive) SSH connection to show the server's CPU/RAM/disk/network in the status bar and, with
   *  `paneMetrics`, in its panes' footers (panemetrics.ts). Off by default. */
  remoteMetrics?: boolean;
  /** Claude status from this host: answer Claude Code's status probe and read its OSC 7501/7502 in this host's SSH panes
   *  (remoteclaude.ts). Off by default. Installing the status line on the server is a separate, confirmed action. */
  claudeStatus?: boolean;
  /** Remote ports forwarded automatically on connect (`ssh -L` tunnel to 127.0.0.1; see portdetect.ts / portfwd.rs). */
  forwards?: SavedForward[];
  /** Folder where "Open Claude here" starts Claude Code on this host (`~` when absent). */
  claudeDir?: string;
  /** Which account "Open Claude here" and a click on the host use: a tag or an account, by id (absent = automatic). */
  claudeAccount?: HostClaude;
  /** "All Claude panes on this host share one account": a new remote Claude pane takes the account of one already open there,
   *  and switching or rotating one moves all of them (store `switchRemote`). Off (absent) by default. */
  claudeShared?: boolean;
  /** Default extra `claude` arguments of Claude panes opened on this host ("skip permissions" is its flag in the list; see
   *  claudeargs.ts). Set on this computer only: never in a plain backup or *Export hosts*; the encrypted backup carries them for its
   *  explicit trust restore (trustrestore.ts). */
  claudeArgs?: string[];
  /** Accounts (by id) that run on this host with their own login there, kept by Claude in `~/.orchestra/claude-accounts/<id>`
   *  on the server (plan F6.1; remotelaunch.ts `signInOf`). An explicit choice per account and host: its credentials then live
   *  on that server's disk. Set on this computer only, like `claudeArgs`: never in a plain backup or *Export hosts*; the
   *  encrypted backup carries it for its explicit trust restore (trustrestore.ts). */
  claudeLogins?: string[];
  /** The `claudeLogins` accounts Orchestra has seen working on this host (a status line with usage from a pane that ran with
   *  that login): only those are picked by Automatic, a tag or a rotation (a fresh folder would stop at Claude's sign-in).
   *  This computer only: never in any backup or export; cleared with the login and when the destination changes. */
  claudeLoginsReady?: string[];
  notes?: string;
  agentAccess: AgentAccess;
}

/** Forward saved on a host: remote port and, if wanted, a different preferred local one. */
export interface SavedForward { remote: number; local?: number }

export const MIN_TRACK_PX = 140;

export interface LayoutPreset {
  id: string;
  label: string;
  cols: number;
  rows: number;
}

export const PRESETS: LayoutPreset[] = [
  { id: '1x1', label: '1 × 1', cols: 1, rows: 1 },
  // `label` as a getter: translated on READ (not when the module is imported).
  { id: '2x1', get label() { return t('model.preset.twoColumns'); }, cols: 2, rows: 1 },
  { id: '1x2', get label() { return t('model.preset.twoRows'); }, cols: 1, rows: 2 },
  { id: '2x2', label: '2 × 2', cols: 2, rows: 2 },
  { id: '3x1', label: '3 × 1', cols: 3, rows: 1 },
  { id: '3x2', label: '3 × 2', cols: 3, rows: 2 },
  { id: '3x3', label: '3 × 3', cols: 3, rows: 3 },
  { id: '4x2', label: '4 × 2', cols: 4, rows: 2 },
  { id: '4x4', label: '4 × 4', cols: 4, rows: 4 },
];

/** Default name saved in the state (in English; see `displayName`). */
export const DEFAULT_MAIN_NAME = 'Main';
export const defaultWorkspaceName = (n: number): string => `Workspace ${n}`;

/** Text to DISPLAY a workspace or account name: default names ("Main",
 *  "Workspace N"), always saved in English, show in the current language; any other name, as is. */
export function displayName(name: string): string {
  if (name === DEFAULT_MAIN_NAME) return t('model.defaultName.main');
  const m = /^Workspace (\d+)$/.exec(name);
  return m ? t('model.defaultName.workspace', { n: m[1] }) : name;
}

/** Name given to the account of a detected ~/.claude* folder ("Main" for the usual one; ~/.claude-b → "b"). */
export function claudeAccountName(dir: string, isDefault: boolean): string {
  const base = dir.replace(/\\/g, '/').split('/').pop() ?? 'claude';
  return isDefault ? DEFAULT_MAIN_NAME : base.replace(/^\.claude-?/, '') || base;
}

export function equalTracks(n: number): number[] {
  const k = Math.max(1, Math.floor(n));
  return Array.from({ length: k }, () => 1 / k);
}

export function uid(prefix = 'p'): string {
  return `${prefix}-${Math.random().toString(36).slice(2, 8)}${Date.now().toString(36).slice(-4)}`;
}

export function newWorkspace(name: string, cols = 2, rows = 2): Workspace {
  return { id: uid('ws'), name, cols: equalTracks(cols), rows: equalTracks(rows), panes: [] };
}

/** Map cell -> pane id, taking spans into account. Visible panes only. */
export function occupancy(ws: Workspace): Map<string, string> {
  const m = new Map<string, string>();
  for (const p of ws.panes) {
    if (p.parked) continue;
    for (let r = p.row; r < p.row + p.rowSpan; r++)
      for (let c = p.col; c < p.col + p.colSpan; c++) m.set(`${c},${r}`, p.id);
  }
  return m;
}

/** A place for one pane: its top-left cell and how many tracks it takes. */
export interface Slot { col: number; row: number; colSpan: number; rowSpan: number }

/** The "1+2" slots: the big one on the left (two rows), then top right and bottom right. */
export const ONE_TWO_SLOTS: readonly Slot[] = [
  { col: 0, row: 0, colSpan: 1, rowSpan: 2 },
  { col: 1, row: 0, colSpan: 1, rowSpan: 1 },
  { col: 1, row: 1, colSpan: 1, rowSpan: 1 },
];

/** This tab is in the "1+2" layout (and its grid still has that shape). */
export function isOneTwo(ws: Workspace): boolean {
  return ws.layout === '1+2' && ws.cols.length === 2 && ws.rows.length === 2;
}

/** The places a pane can take, in order: the three "1+2" slots, or every cell of the grid row by row. */
export function slotsOf(ws: Workspace): Slot[] {
  if (isOneTwo(ws)) return ONE_TWO_SLOTS.map((s) => ({ ...s }));
  const out: Slot[] = [];
  for (let r = 0; r < ws.rows.length; r++) for (let c = 0; c < ws.cols.length; c++) out.push({ col: c, row: r, colSpan: 1, rowSpan: 1 });
  return out;
}

/** The slot that holds cell (col, row), or a 1×1 slot there when no slot does. */
export function slotAt(ws: Workspace, col: number, row: number): Slot {
  return slotsOf(ws).find((s) => col >= s.col && col < s.col + s.colSpan && row >= s.row && row < s.row + s.rowSpan)
    ?? { col, row, colSpan: 1, rowSpan: 1 };
}

/** Free slots (none of their cells taken by a visible pane). In "1+2" the big one stays one slot, not two cells. */
export function emptyCells(ws: Workspace): Slot[] {
  const occ = occupancy(ws);
  return slotsOf(ws).filter((s) => {
    for (let r = s.row; r < s.row + s.rowSpan; r++) for (let c = s.col; c < s.col + s.colSpan; c++) if (occ.has(`${c},${r}`)) return false;
    return true;
  });
}

export function freeCell(ws: Workspace): Slot | null {
  return emptyCells(ws)[0] ?? null;
}

const setPlace = (p: Pane, s: Slot): void => {
  p.col = s.col;
  p.row = s.row;
  p.colSpan = s.colSpan;
  p.rowSpan = s.rowSpan;
  p.parked = false;
};
const park = (p: Pane): void => {
  p.parked = true;
  p.col = -1;
  p.row = -1;
  p.colSpan = 1;
  p.rowSpan = 1;
};

/** Changes the grid size keeping the panes: they are re-placed in order
 *  (row, column); those that don't fit go to the background WITHOUT being killed. Those
 *  that were in the background come back if there is room. */
export function reflow(ws: Workspace, cols: number, rows: number): void {
  const visible = ws.panes
    .filter((p) => !p.parked)
    .sort((a, b) => a.row - b.row || a.col - b.col);
  const parked = ws.panes.filter((p) => p.parked);
  const ordered = [...visible, ...parked];
  ws.cols = equalTracks(cols);
  ws.rows = equalTracks(rows);
  const cap = ws.cols.length * ws.rows.length;
  ordered.forEach((p, i) => {
    p.colSpan = 1;
    p.rowSpan = 1;
    if (i < cap) {
      p.parked = false;
      p.col = i % ws.cols.length;
      p.row = Math.floor(i / ws.cols.length);
    } else {
      p.parked = true;
      p.col = -1;
      p.row = -1;
    }
  });
  if (ws.maximizedId && ws.panes.find((p) => p.id === ws.maximizedId)?.parked) ws.maximizedId = undefined;
  keepFocusVisible(ws);
}

/** After a re-layout: the focus never stays on a pane that went to the background (no ring, arrows dead), it moves to the
 *  first visible one. */
export function keepFocusVisible(ws: Workspace): void {
  if (ws.focusId && ws.panes.find((p) => p.id === ws.focusId)?.parked) ws.focusId = ws.panes.find((p) => !p.parked)?.id;
}

export function swapPanes(ws: Workspace, aId: string, bId: string): void {
  const a = ws.panes.find((p) => p.id === aId);
  const b = ws.panes.find((p) => p.id === bId);
  if (!a || !b || a === b) return;
  const pa = { col: a.col, row: a.row, colSpan: a.colSpan, rowSpan: a.rowSpan, parked: a.parked };
  const pb = { col: b.col, row: b.row, colSpan: b.colSpan, rowSpan: b.rowSpan, parked: b.parked };
  Object.assign(a, pb);
  Object.assign(b, pa);
}

/** Moves a pane to a cell; if another one occupies it, they swap. */
export function movePaneToCell(ws: Workspace, paneId: string, col: number, row: number): void {
  const p = ws.panes.find((x) => x.id === paneId);
  if (!p) return;
  const other = occupancy(ws).get(`${col},${row}`);
  if (other && other !== paneId) {
    swapPanes(ws, paneId, other);
    return;
  }
  setPlace(p, slotAt(ws, col, row));
}

/** Inserts a new pane. Order of preference: requested cell, first free slot, or (if
 *  full) it replaces the focused one, which goes to the background. Returns the displaced pane.
 *  The new pane takes the whole slot (the big one of "1+2" stays big). */
export function placePane(
  ws: Workspace,
  pane: Pane,
  target?: { col: number; row: number },
): Pane | null {
  let displaced: Pane | null = null;
  let slot: Slot | null = target ? slotAt(ws, target.col, target.row) : freeCell(ws);
  if (target) {
    const occ = occupancy(ws).get(`${target.col},${target.row}`);
    if (occ) displaced = ws.panes.find((p) => p.id === occ) ?? null;
  } else if (!slot) {
    displaced =
      ws.panes.find((p) => p.id === ws.focusId && !p.parked) ?? ws.panes.find((p) => !p.parked) ?? null;
    if (displaced) slot = { col: displaced.col, row: displaced.row, colSpan: displaced.colSpan, rowSpan: displaced.rowSpan };
  }
  if (displaced) {
    // The displaced pane's own place wins over the target slot (a 1×1 pane in a grid that had no slot there).
    if (target) slot = { col: displaced.col, row: displaced.row, colSpan: displaced.colSpan, rowSpan: displaced.rowSpan };
    park(displaced);
  }
  setPlace(pane, slot ?? { col: 0, row: 0, colSpan: 1, rowSpan: 1 });
  ws.panes.push(pane);
  ws.focusId = pane.id;
  return displaced;
}

export function removePane(ws: Workspace, id: string): void {
  ws.panes = ws.panes.filter((p) => p.id !== id);
  if (ws.focusId === id) ws.focusId = ws.panes.find((p) => !p.parked)?.id;
  if (ws.maximizedId === id) ws.maximizedId = undefined;
}

/** Splits `delta` (fraction) between tracks i and i+1 respecting a minimum. */
export function resizeTracks(tracks: number[], i: number, delta: number, minFrac: number): number[] {
  const out = [...tracks];
  const a = out[i];
  const b = out[i + 1];
  if (a === undefined || b === undefined) return out;
  const d = Math.max(minFrac - a, Math.min(b - minFrac, delta));
  out[i] = a + d;
  out[i + 1] = b - d;
  return out;
}

export type Dir = 'left' | 'right' | 'up' | 'down';

/** Gap between the inclusive track ranges [a0, a1] and [b0, b1]: 0 when they overlap. */
const rangeGap = (a0: number, a1: number, b0: number, b1: number): number => Math.max(0, b0 - a1, a0 - b1);

/**
 * Neighbor pane in a direction, by what is on screen: spans count, so in "1+2" left of either small pane is the big one, right
 * of the big one is the top small one, and below the big one is nothing. Candidates lie wholly beyond the edge in that
 * direction. One that lines up (shares a row for left/right, a column for up/down) wins over one that doesn't, then the
 * nearest, then the top / left-most. `aligned` (swapping with Alt+Shift+arrows) only takes one that lines up; moving the focus
 * (Alt+arrows) may fall back to a diagonal one.
 */
export function neighbor(ws: Workspace, fromId: string, dir: Dir, opts: { aligned?: boolean } = {}): string | null {
  const from = ws.panes.find((p) => p.id === fromId && !p.parked);
  if (!from) return null;
  const horiz = dir === 'left' || dir === 'right';
  let best: { id: string; score: number; at: number } | null = null;
  for (const p of ws.panes) {
    if (p.parked || p.id === fromId) continue;
    const along =
      dir === 'right' ? p.col - (from.col + from.colSpan)
      : dir === 'left' ? from.col - (p.col + p.colSpan)
      : dir === 'down' ? p.row - (from.row + from.rowSpan)
      : from.row - (p.row + p.rowSpan);
    if (along < 0) continue;
    const across = horiz
      ? rangeGap(from.row, from.row + from.rowSpan - 1, p.row, p.row + p.rowSpan - 1)
      : rangeGap(from.col, from.col + from.colSpan - 1, p.col, p.col + p.colSpan - 1);
    if (opts.aligned && across > 0) continue;
    const score = across * 1000 + along;
    const at = horiz ? p.row * 100 + p.col : p.col * 100 + p.row;
    if (!best || score < best.score || (score === best.score && at < best.at)) best = { id: p.id, score, at };
  }
  return best?.id ?? null;
}

// ---------- SSH ----------

const KEEPALIVE = ['-o', 'ServerAliveInterval=30', '-o', 'ServerAliveCountMax=4'];

export function sshTarget(h: Pick<Host, 'host' | 'user'>): string {
  return h.user ? `${h.user}@${h.host}` : h.host;
}

/** Name of a host's vault entry (Credential Manager). */
export function hostSecretKey(hostId: string, kind: 'password' | 'passphrase'): string {
  return `host:${hostId}:${kind}`;
}

/** Should ssh offer ONLY the host's key file? Always for the "key" method with a file; and for any method when the file is a
 *  `.pub`: that is how a key that lives in an agent (1Password, Windows ssh-agent) is chosen. ssh then offers just the agent
 *  key matching that public key instead of every key the agent has (servers drop the connection after ~6 failed offers). */
export function identitiesOnly(h: Pick<Host, 'authMethod' | 'identityFile'>): boolean {
  const f = h.identityFile?.trim();
  if (!f) return false;
  return h.authMethod === 'key' || /\.pub$/i.test(f);
}

/** The host id a background call carries so a login dialog can name the host and offer to save its password (Rust's
 *  `Dest.host_id`, sshprompt.rs). Only an id Rust accepts: any other (an imported oddity) is left out rather than failing
 *  the call. */
export function loginHostId(h: Pick<Host, 'id'>): string | undefined {
  return typeof h.id === 'string' && /^[A-Za-z0-9_-]{1,64}$/.test(h.id) ? h.id : undefined;
}

/** Saved secret that ssh must receive without typing (or null: classic behavior). */
export function activeSecretKey(h: Host): string | null {
  if (h.authMethod === 'password' && h.hasPassword) return hostSecretKey(h.id, 'password');
  if (h.authMethod === 'key' && h.hasPassphrase) return hostSecretKey(h.id, 'passphrase');
  return null;
}

/** Effective policy of a host: its own if not 'default'; otherwise the global one. */
export function effectiveHostKeyPolicy(h: Pick<Host, 'hostKeyPolicy'>, global: HostKeyPolicy): HostKeyPolicy {
  return h.hostKeyPolicy === 'confirm' || h.hostKeyPolicy === 'accept-new' ? h.hostKeyPolicy : global;
}

/** Is it reached through a jump (ProxyJump)? There `ssh-keyscan` can't see the fingerprint. */
export function hostKeyViaJump(h: Pick<Host, 'proxyJump'>): boolean {
  return !!h.proxyJump?.trim();
}

/** Result of the pre-check done by Rust (`hostkey_probe`). */
export type ProbeStatus = 'known' | 'unknown' | 'jump' | 'alias';
export type HostKeyAction = 'spawn' | 'probe' | 'ask' | 'blocked-jump' | 'blocked-alias';

/**
 * What has to be done before opening an SSH pane for this host.
 * - No saved secret, or 'accept-new' policy: 'spawn' (nothing beforehand; ssh asks itself / trusts the first time).
 * - 'confirm' and not checked yet: 'probe'. With the result: known -> 'spawn' (with `yes`),
 *   unknown -> 'ask' (dialog with the fingerprint), via jump/alias -> blocked with a message.
 */
export function hostKeyAction(h: Host, global: HostKeyPolicy, probe?: ProbeStatus): HostKeyAction {
  if (!activeSecretKey(h) || effectiveHostKeyPolicy(h, global) !== 'confirm') return 'spawn';
  if (!probe) return 'probe';
  if (probe === 'known') return 'spawn';
  if (probe === 'unknown') return 'ask';
  return probe === 'jump' ? 'blocked-jump' : 'blocked-alias';
}

/** Block text in the current language (the dialog shows it; the constants below are the English reference version, the one the test pins). */
export function hostKeyBlockedMsg(kind: 'jump' | 'alias'): string {
  return kind === 'jump' ? t('model.hostKey.jump') : t('model.hostKey.alias');
}

export const HOSTKEY_JUMP_MSG =
  "This host is reached through a jump host, so its key can't be checked in advance. Set this host to 'Trust on first use' in its settings, or connect once without a saved password.";
export const HOSTKEY_ALIAS_MSG =
  "This host uses a HostKeyAlias in your SSH config, so its key can't be checked in advance. Set this host to 'Trust on first use' in its settings, or connect once without a saved password.";

/** `policy`: the GLOBAL policy (the host may bring its own). Defaults to the safe one. */
export function sshArgs(h: Host, policy: HostKeyPolicy = 'confirm'): string[] {
  const args = [...KEEPALIVE];
  if (h.port) args.push('-p', String(h.port));
  if (h.identityFile) args.push('-i', h.identityFile);
  if (identitiesOnly(h)) args.push('-o', 'IdentitiesOnly=yes');
  if (activeSecretKey(h)) {
    // A single attempt (doesn't lock the account). askpass can't answer the fingerprint "yes/no":
    // 'accept-new' trusts the first time (a CHANGED fingerprint is still rejected); 'confirm' requires
    // the fingerprint to already be in known_hosts (Orchestra checks/trusts it BEFORE opening the pane).
    const strict = effectiveHostKeyPolicy(h, policy) === 'accept-new' ? 'accept-new' : 'yes';
    args.push('-o', 'NumberOfPasswordPrompts=1', '-o', `StrictHostKeyChecking=${strict}`);
  }
  if (h.proxyJump) args.push('-J', h.proxyJump);
  const remote = h.tmux
    ? `tmux new-session -A -s orchestra${h.command ? ` '${h.command.replace(/'/g, `'\\''`)}'` : ''}`
    : h.command;
  if (remote) args.push('-t');
  args.push(sshTarget(h));
  if (remote) args.push(remote);
  return args;
}

/** ~/.ssh/config alias: ssh resolves the rest by itself. */
export function sshAliasArgs(alias: string): string[] {
  return [...KEEPALIVE, alias];
}

/** Pane environment: only the secret's NAME. Rust adds SSH_ASKPASS at launch. */
export function sshEnv(h: Host): Record<string, string> | undefined {
  const k = activeSecretKey(h);
  return k ? { ORCHESTRA_ASKPASS_KEY: k } : undefined;
}

export function sshSpec(h: Host, policy: HostKeyPolicy = 'confirm'): PaneSpec {
  const env = sshEnv(h);
  const args = sshArgs(h, policy);
  return env ? { program: 'ssh', args, env } : { program: 'ssh', args };
}

/** PowerShell single-quoted literal. PowerShell also treats U+2018..U+201B as a single quote
 *  (‘ ’ ‚ ‛): a path with "O’Brien" closed the string. All of them are doubled. */
export const psq = (s: string) => `'${s.replace(/['‘’‚‛]/g, (c) => c + c)}'`;

/** "ssh-copy-id" for Windows: PowerShell pipes the PUBLIC key to ssh, which appends it to
 *  authorized_keys on the remote (the CRs PowerShell adds are stripped). */
export function sshInstallKeySpec(h: Host, pubPath: string, policy: HostKeyPolicy = 'confirm'): PaneSpec {
  const args = sshArgs({ ...h, command: undefined, tmux: false }, policy);
  const remote = `umask 077; mkdir -p ~/.ssh && tr -d '\\r' >> ~/.ssh/authorized_keys && echo 'Key installed.'`;
  const cmd = `(Get-Content -Raw -LiteralPath ${psq(pubPath)}).Trim() | ssh ${[...args, remote].map(psq).join(' ')}`;
  const env = sshEnv(h);
  const spec: PaneSpec = { program: 'powershell.exe', args: ['-NoLogo', '-NoProfile', '-NoExit', '-Command', cmd] };
  if (env) spec.env = env;
  return spec;
}

export function emptyHost(): Host {
  return { id: uid('h'), name: '', tags: [], host: '', authMethod: 'agent', agentAccess: 'none' };
}

/** Valid port typed by the user (1–65535), or null. */
export function parsePort(v: unknown): number | null {
  const s = typeof v === 'number' ? String(v) : typeof v === 'string' ? v.trim() : '';
  if (!/^\d{1,5}$/.test(s)) return null;
  const n = Number(s);
  return n >= 1 && n <= 65535 ? n : null;
}

/** Forwards saved on a host (validated; no repeated remote; at most 20). `undefined` if none is left. */
export function cleanForwards(raw: unknown): SavedForward[] | undefined {
  if (!Array.isArray(raw)) return undefined;
  const out: SavedForward[] = [];
  for (const x of raw) {
    if (!x || typeof x !== 'object') continue;
    const r = parsePort((x as { remote?: unknown }).remote);
    if (r === null || out.some((f) => f.remote === r)) continue;
    const l = parsePort((x as { local?: unknown }).local);
    out.push(l !== null && l !== r ? { remote: r, local: l } : { remote: r });
    if (out.length >= 20) break;
  }
  return out.length ? out : undefined;
}

/** Hosts saved by older versions (no authMethod or flags) load with defaults.
 *  Flags only count if the method uses them; nothing resembling a secret is ever kept. */
export function normalizeHost(raw: Partial<Host> & { id: string }): Host {
  const r = raw as Record<string, unknown>;
  const method = AUTH_METHODS.includes(r.authMethod as AuthMethod) ? (r.authMethod as AuthMethod) : 'agent';
  const h: Host = {
    ...(raw as Host),
    authMethod: method,
    tags: Array.isArray(raw.tags) ? raw.tags : [],
    agentAccess: raw.agentAccess ?? 'none',
  };
  for (const k of ['password', 'passphrase', 'secret']) delete (h as unknown as Record<string, unknown>)[k];
  // Folder path (`a/b/c`), canonical (folderpath.ts): no empty segments or stray spaces.
  const group = cleanFolderPath(raw.group);
  if (group) h.group = group; else delete h.group;
  h.hasPassword = method === 'password' && raw.hasPassword === true ? true : undefined;
  h.hasPassphrase = method === 'key' && raw.hasPassphrase === true ? true : undefined;
  if (h.hasPassword === undefined) delete h.hasPassword;
  if (h.hasPassphrase === undefined) delete h.hasPassphrase;
  // Only a host-specific value is saved; 'default' (or any garbage) = follow the global setting.
  if (h.hostKeyPolicy !== 'confirm' && h.hostKeyPolicy !== 'accept-new') delete h.hostKeyPolicy;
  // Only `true` counts; anything else = off (field absent).
  if ((raw as { remoteMetrics?: unknown }).remoteMetrics === true) h.remoteMetrics = true; else delete h.remoteMetrics;
  if ((raw as { claudeStatus?: unknown }).claudeStatus === true) h.claudeStatus = true; else delete h.claudeStatus;
  if ((raw as { claudeShared?: unknown }).claudeShared === true) h.claudeShared = true; else delete h.claudeShared;
  const fw = cleanForwards((raw as { forwards?: unknown }).forwards);
  if (fw) h.forwards = fw; else delete h.forwards;
  // Same rule as the remote script (remotelaunch.ts `validRemoteDir`): anything else is dropped (= `~`).
  const cd = (raw as { claudeDir?: unknown }).claudeDir;
  if (typeof cd === 'string' && validRemoteDir(cd) && cd.trim() !== '~') h.claudeDir = cd.trim(); else delete h.claudeDir;
  const ca = cleanHostClaude((raw as { claudeAccount?: unknown }).claudeAccount);
  if (ca) h.claudeAccount = ca; else delete h.claudeAccount;
  const cargs = cleanClaudeArgs((raw as { claudeArgs?: unknown }).claudeArgs);
  if (cargs) h.claudeArgs = cargs; else delete h.claudeArgs;
  const logins = cleanClaudeLogins((raw as { claudeLogins?: unknown }).claudeLogins);
  if (logins) h.claudeLogins = logins; else delete h.claudeLogins;
  // Only accounts the host still lists.
  const ready = cleanClaudeLogins((raw as { claudeLoginsReady?: unknown }).claudeLoginsReady)?.filter((id) => logins?.includes(id));
  if (ready?.length) h.claudeLoginsReady = ready; else delete h.claudeLoginsReady;
  return h;
}

/** What is exported from a host: no internal id or vault flags, and never secrets. Nor `claudeStatus` or `agentAccess`: only
 *  the user turns them on, on this machine (one makes Orchestra answer that host's terminal output, the other lets agents use it).
 *  Nor `claudeAccount`, `claudeLogins` or `claudeLoginsReady`: they name this computer's account and tag ids, which mean
 *  nothing (or something else) elsewhere, and an account's own login on a server is chosen here only. */
export function exportHosts(hosts: Host[]): string {
  const out = hosts.map((h) => {
    const { id: _id, hasPassword: _p, hasPassphrase: _q, claudeStatus: _c, agentAccess: _a, claudeAccount: _ca, claudeShared: _cs, claudeArgs: _cg, claudeLogins: _cl, claudeLoginsReady: _cr, ...rest } = h;
    return rest;
  });
  return JSON.stringify({ orchestraHosts: 1, hosts: out }, null, 2);
}

/** Accepts `user@host:port` for a quick connect. */
export function parseQuickConnect(text: string): Partial<Host> | null {
  const m = /^\s*(?:([^@\s]+)@)?([^\s:@]+)(?::(\d{1,5}))?\s*$/.exec(text);
  if (!m) return null;
  return { user: m[1], host: m[2], port: m[3] ? Number(m[3]) : undefined };
}

// ---------- Agent accounts ----------

// kinds: everything that used to be a per-agent list or `if` below (names, folders, environment, commands, sign-in, resume)
// is read from the agent descriptors (agentkinds.json through agentkinds.ts). Adding an agent = one entry there.

/** Who the agent of an account is: the id of an agent kind (`claude`, `codex`, `opencode`, `antigravity`...; see
 *  agentkinds.json). Only Claude ones enter the automatic policy, usage and limits. */
export type Provider = string;
/** Every kind Orchestra knows, in the order of the file. What the UI OFFERS is `shownKinds` (agentkinds.ts): an
 *  experimental kind stays hidden until its program is found. */
export const PROVIDERS: readonly Provider[] = KIND_IDS;

/**
 * An agent account = an isolated folder per provider:
 *  - claude: CLAUDE_CONFIG_DIR (`~/.claude` or `~/.claude-*`);
 *  - codex: CODEX_HOME (`~/.codex` or `~/.codex-*`);
 *  - opencode: root folder `~/.opencode-*` with `data/` (XDG_DATA_HOME) and `state/` (XDG_STATE_HOME), or the shared data;
 *  - antigravity: `~/.antigravity-*` acts as `agy`'s USERPROFILE (session in a file inside), or `~/.gemini` (session in the keyring).
 * `isDefault` = the user's usual folder (no environment variable).
 */
export interface Account {
  id: string;
  name: string;
  dir: string;
  isDefault: boolean;
  color: string;
  /** Absent in old saved states = 'claude' (see `normalizeAccounts`). */
  provider: Provider;
  /** Environment variables of this account's terminals; they win over the global ones (see agentenv.ts). */
  env?: EnvRow[];
  /** Default Super Intelligence level of this account's terminals (absent = the global default). See simode.ts. */
  si?: SiLevel;
  /** Claude only: a `claude setup-token` token is saved in the vault (`claude-token:<id>`) for running Claude on SSH hosts.
   *  A flag only: the token never leaves the vault towards the frontend. */
  hasToken?: boolean;
  /** Claude only: "Same subscription as" another Claude account (folder or token-only), by id. Linked accounts share their quota
   *  and limit mark, and rotation never moves between them (subgroups.ts). */
  sameAs?: string;
}

/** Product name (not translated). */
export function providerLabel(p: Provider): string {
  return kindOf(p).name;
}

/** Provider of a saved account (in case something arrives unnormalized): anything that is not a known kind is Claude. */
export const providerOf = (a: { provider?: unknown } | undefined): Provider => kindOf(a?.provider).id;

/** Saved state -> valid accounts. Old ones (without `provider`) are Claude's and load as is. */
export function normalizeAccounts(raw: unknown): Account[] {
  if (!Array.isArray(raw)) return [];
  const out: Account[] = [];
  for (const a of raw) {
    if (!a || typeof a !== 'object') continue;
    const r = a as Record<string, unknown>;
    if (typeof r.id !== 'string' || typeof r.dir !== 'string') continue;
    // An account that exists only as a token (sshonly.ts) has no folder and lives in its own list: one that shows up here
    // (a hand-edited state) is never taken as a folder account.
    if (r.sshOnly === true || r.tokenOnly === true) continue;
    const acc: Account = { ...(r as unknown as Account), provider: providerOf(r) };
    const env = cleanEnvRows(r.env);
    if (env.length) acc.env = env; else delete acc.env;
    // Only `true`, and only for Claude: the flag says a token is in the vault (the token itself is never here).
    if (r.hasToken === true && kindOf(acc.provider).launch.adapter === 'claude') acc.hasToken = true; else delete acc.hasToken;
    // A simple id, Claude only; whether it names an account that exists is checked once both lists are loaded (pruneSameAs).
    const same = acc.provider === 'claude' ? cleanSameAs(r.sameAs, acc.id) : undefined;
    if (same) acc.sameAs = same; else delete acc.sameAs;
    out.push(acc);
  }
  return out;
}

/** "Claude · Work", "Codex · Work", "opencode · Work". */
export const accountTitle = (a: Pick<Account, 'name' | 'provider'>): string => `${providerLabel(providerOf(a))} · ${displayName(a.name)}`;

export const ACCOUNT_COLORS = ['#f5b942', '#6cb2ff', '#8fcf7a', '#c58af9', '#ef6b73', '#5fd4d4', '#ff9f6b', '#e08fd0'];

export function slug(name: string): string {
  return name.toLowerCase().normalize('NFD').replace(/[\u0300-\u036f]/g, '').replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '') || 'account';
}

/** Claude session UUID (`[0-9a-f-]{36}`): the only thing that may end up as an argument of `claude --resume`. */
export function isSessionId(v: unknown): v is string {
  return typeof v === 'string' && /^[0-9a-f-]{36}$/.test(v);
}

const normDir = (p: string): string => p.replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();

/** Session id this pane can resume, or null. Only the part that doesn't need to look at the disk. */
export function resumeCandidate(pane: Pick<Pane, 'kind' | 'lastSession'>, setting: boolean, account: Pick<Account, 'dir' | 'provider'> | undefined): string | null {
  // Only the agents whose conversation Orchestra learns (`launch.sessions` of their descriptor): today, Claude.
  if (!setting || pane.kind !== 'agent' || !account || kindOf(providerOf(account)).launch.sessions === 'none') return null;
  const ls = pane.lastSession;
  if (!ls || ls.ended || !isSessionId(ls.id) || typeof ls.dir !== 'string') return null;
  return normDir(ls.dir) === normDir(account.dir) ? ls.id : null;
}

/** Session to remember after a scan: `null` if nothing changes (same id and folder, and it wasn't closed). */
export function trackSession(cur: LastSession | undefined, seen: { sessionId?: string; configDir?: string }, now: number = Date.now()): LastSession | null {
  if (!isSessionId(seen.sessionId) || !seen.configDir) return null;
  if (cur && cur.id === seen.sessionId && cur.dir === seen.configDir && !cur.ended) return null;
  return { id: seen.sessionId, dir: seen.configDir, since: now };
}

/**
 * Panes that must NOT resume their session because another pane remembers the same one: two `claude --resume <id>` would write
 * to the same `<id>.jsonl` at once. The pane that took it LATEST keeps it (`since`: the last place where the user deliberately
 * opened it, e.g. with `claude -r`); without `since` (older state), the first in tab order. The rest get a new Claude.
 * `cands` is in tab order; returns the ids of the panes that lose.
 */
export function duplicateResumeLosers(cands: { paneId: string; id: string; since?: number }[]): Set<string> {
  const best = new Map<string, { paneId: string; since: number }>();
  for (const c of cands) {
    const s = typeof c.since === 'number' && Number.isFinite(c.since) ? c.since : -Infinity;
    const cur = best.get(c.id);
    if (!cur || s > cur.since) best.set(c.id, { paneId: c.paneId, since: s });
  }
  return new Set(cands.filter((c) => best.get(c.id)?.paneId !== c.paneId).map((c) => c.paneId));
}

/** What is saved to disk: if the pane shows "finished" with code 0 (the user quit Claude and closed the shell), the session is closed. */
export function sessionForSave(ls: LastSession | undefined, live: { state?: string; code?: number } | undefined): LastSession | undefined {
  if (!ls) return undefined;
  return live?.state === 'exited' && live.code === 0 ? { ...ls, ended: true } : ls;
}

export type RestorePlan = { mode: 'fresh' } | { mode: 'resume'; id: string };

/**
 * How a pane is relaunched when Orchestra reopens. `exists` = the session transcript (projects, one folder per project, `<id>.jsonl`) is still on disk
 * (checked by the backend). It only resumes with the setting on, a Claude pane, a remembered session with a valid id,
 * from the pane's own account, not closed by the user, whose transcript exists and that doesn't belong to another pane (`taken`, see
 * `duplicateResumeLosers`); in any other case, a new Claude. Same for reopening Orchestra and for "Restart" on a pane.
 */
export function restoreSpecFor(
  pane: Pick<Pane, 'kind' | 'lastSession'>,
  ctx: { setting: boolean; account: Pick<Account, 'dir' | 'provider'> | undefined; exists: boolean; taken?: boolean },
): RestorePlan {
  const id = resumeCandidate(pane, ctx.setting, ctx.account);
  return id && ctx.exists && !ctx.taken ? { mode: 'resume', id } : { mode: 'fresh' };
}

/** Removes `--resume <id>` and `--continue` from a Claude pane's command (the pane restarts "fresh"). Without removing
 *  `--continue`, a pane that ever carried it (account switch without a known session) resumed "the folder's latest" on
 *  reopen, which with several panes in the same folder is another pane's. */
export function stripResume(spec: PaneSpec, provider: Provider = 'claude'): PaneSpec {
  const k = kindOf(provider);
  const args = spec.args ?? [];
  const last = args[args.length - 1] ?? '';
  const re = resumePattern(k);
  let next = re ? last.replace(re, '') : last;
  if (k.launch.adapter === 'claude') next = next.replace(/ --continue(?= |$)/g, '');
  return next === last ? spec : { ...spec, args: [...args.slice(0, -1), next] };
}

/** An agent pane's command resuming `id` (or new with `null`), leaving the rest untouched (`--settings`, `--mcp-config`,
 *  environment). The arguments are the ones of the kind's descriptor (`claude --resume <id>`). */
export function withResume(spec: PaneSpec, id: string | null, provider: Provider = 'claude'): PaneSpec {
  const k = kindOf(provider);
  const s = stripResume(spec, provider);
  if (!isSessionId(id) || !k.launch.resumeArgs) return s;
  const args = s.args ?? [];
  const last = args[args.length - 1] ?? '';
  const next = last.replace(commandHead(k), `$1${resumeSuffix(k, id)}`);
  return next === last ? s : { ...s, args: [...args.slice(0, -1), next] };
}

/** Launches Claude Code inside a PowerShell that stays alive after claude exits.
 *  `settingsPath`: Orchestra's own settings (`--settings`) to capture usage limits. */
export function claudeSpec(acc: Account, opts: { cwd?: string; resume?: boolean; resumeId?: string; settingsPath?: string; mcpConfig?: string } = {}): PaneSpec {
  const settings = opts.settingsPath ? ` --settings ${psq(opts.settingsPath)}` : '';
  // `mcpConfig`: Orchestra's file with its MCP server (doesn't touch the user's MCP configuration).
  const mcp = opts.mcpConfig ? ` --mcp-config ${psq(opts.mcpConfig)}` : '';
  // `resumeId` (a valid UUID) resumes THAT conversation; plain `resume` = `--continue` (the folder's latest).
  // `--resume <id>` goes before `--settings` and `--mcp-config`, which is variadic and swallows whatever follows: it goes last.
  const k = kindOf('claude');
  const again = isSessionId(opts.resumeId) ? resumeSuffix(k, opts.resumeId) : opts.resume ? ' --continue' : '';
  const cmd = `& ${k.launch.command}${again}${settings}${mcp}`;
  return {
    program: 'powershell.exe',
    args: ['-NoLogo', '-NoExit', '-Command', cmd],
    cwd: opts.cwd,
    env: { ...(acc.isDefault ? {} : expandEnv(k.account.env, acc.dir)), ORCHESTRA_ACCOUNT: acc.id },
  };
}

/** Codex without an account (the usual standalone launcher): uses the user's ~/.codex. */
export function codexSpec(opts: { cwd?: string } = {}): PaneSpec {
  return { program: 'powershell.exe', args: ['-NoLogo', '-NoExit', '-Command', plainCommand(kindOf('codex'))], cwd: opts.cwd };
}

/** Suggested folder of a new account: `~\.claude-x`, `~\.codex-x`, `~\.opencode-x`, `~\.antigravity-x` (the kind's prefix). */
export function accountDir(provider: Provider, home: string, name: string): string {
  return joinWin(home, `${kindOf(provider).account.dirPrefix}${slug(name)}`);
}

/**
 * Environment variables ONLY for that pane (never for Orchestra's process):
 *  - codex: `CODEX_HOME` = account folder (the "Default" one uses the usual ~/.codex, no variable);
 *  - opencode: `XDG_DATA_HOME` = `<root>\data` and `XDG_STATE_HOME` = `<root>\state` (auth.json and the database live in
 *    `<XDG_DATA_HOME>\opencode`); the configuration (`~/.config/opencode`) and the cache are shared. "Default" changes nothing.
 *  - antigravity: `HOME` = the user's real folder (the one containing `~\.antigravity-x`), explicit. USERPROFILE and
 *    AGY_CLI_FORCE_FILE_TOKEN_STORAGE do NOT go here, only around `agy` (see `agyEnv` and `providerSpec`).
 */
export function providerEnv(acc: Pick<Account, 'id' | 'dir' | 'isDefault' | 'provider'>): Record<string, string> {
  const env: Record<string, string> = { ORCHESTRA_ACCOUNT: acc.id };
  if (acc.isDefault) return env;
  return Object.assign(env, expandEnv(kindOf(providerOf(acc)).account.env, acc.dir));
}

/** agy variable: the session goes to a file inside ITS USERPROFILE and not to the Windows keyring. */
export const AGY_FILE_TOKEN_ENV = 'AGY_CLI_FORCE_FILE_TOKEN_STORAGE';

/**
 * What isolates an Antigravity account, ONLY for the `agy` process: `USERPROFILE` = account folder and the session in a
 * file. It doesn't go into the pane environment: with another USERPROFILE, PowerShell 5.1 ends up without `$PROFILE` or Documents
 * (measured), and the user's profile wouldn't load. "Default" (keyring) carries nothing.
 */
export function agyEnv(acc: Pick<Account, 'dir' | 'isDefault' | 'provider'>): Record<string, string> {
  const k = kindOf(providerOf(acc));
  if (acc.isDefault || k.launch.adapter !== 'agy') return {};
  return expandEnv(k.account.processEnv, acc.dir); // USERPROFILE = the account folder, AGY_CLI_FORCE_FILE_TOKEN_STORAGE = 1
}

/** Marker of the Antigravity "Sign in" pane (plain `agy` is both agent and login): see `restorableSpec`. */
const AGY_LOGIN_MARK = '$__orchAgyLogin = 1; ';

/**
 * PowerShell command that launches `agy` (detected absolute path, or `agy` from PATH) with the account environment only during
 * agy: the pane's USERPROFILE is saved, the account's is set, and on exit (also with Ctrl+C) it is restored.
 */
export function agyCommand(acc: Pick<Account, 'dir' | 'isDefault' | 'provider'>, opts: { exe?: string; login?: boolean; resumeId?: string } = {}): string {
  // No detected path (e.g. when restoring before detection): `agy` from PATH or the per-user install.
  const run = opts.exe ? `& ${psq(opts.exe)}`
    : `& $(if (Get-Command agy -ErrorAction Ignore) { 'agy' } else { "$env:LOCALAPPDATA\\agy\\bin\\agy.exe" })`;
  // kinds: resuming a conversation = the resume arguments of the descriptor right after the program (`--conversation <id>`).
  const resume = !opts.login && isSessionId(opts.resumeId) ? resumeSuffix(kindOf(providerOf(acc)), opts.resumeId) : '';
  const env = agyEnv(acc);
  const body = env.USERPROFILE
    ? `$__orchUp = $env:USERPROFILE; $env:USERPROFILE = ${psq(env.USERPROFILE)}; $env:${AGY_FILE_TOKEN_ENV} = '1'; ` +
      `try { ${run}${resume} } finally { $env:USERPROFILE = $__orchUp; Remove-Item Env:${AGY_FILE_TOKEN_ENV} -ErrorAction Ignore }`
    : run + resume;
  return (opts.login ? AGY_LOGIN_MARK : '') + body;
}

/**
 * Pane of a Codex or opencode account. `login` = instead of the agent, that provider's sign-in
 * (`codex login` / `opencode auth login`) with the account environment, to finish it in the browser from Orchestra.
 * opencode v2 shares a background service between processes: with another data folder it does NOT isolate, which is why custom
 * accounts launch `--standalone` (private server). "Default" uses the usual service.
 */
export function providerSpec(acc: Account, opts: { cwd?: string; login?: boolean; agyExe?: string; resumeId?: string } = {}): PaneSpec {
  const k = kindOf(providerOf(acc));
  if (k.launch.adapter === 'claude') return claudeSpec(acc, { cwd: opts.cwd });
  if (k.launch.adapter === 'agy') {
    // Antigravity: plain `agy` is the agent and, without a session, opens the sign-in in the browser.
    // kinds: `resumeId` = the conversation to reopen (only for a kind whose conversation Orchestra learns: `launch.sessions`).
    const resumeId = k.launch.sessions === 'none' ? undefined : opts.resumeId;
    return { program: 'powershell.exe', args: ['-NoLogo', '-NoExit', '-Command', agyCommand(acc, { exe: opts.agyExe, login: opts.login, resumeId })], cwd: opts.cwd, env: providerEnv(acc) };
  }
  // `& codex [login]`, `& opencode [auth login] [--standalone]`: command, sign-in and isolation arguments of the descriptor.
  // A kind without a sign-in subcommand signs in inside the agent: "Sign in" opens the agent itself.
  const cmd = plainCommand(k, { login: opts.login, isolated: !acc.isDefault });
  return { program: 'powershell.exe', args: ['-NoLogo', '-NoExit', '-Command', cmd], cwd: opts.cwd, env: providerEnv(acc) };
}

/**
 * What is saved from a pane to relaunch it after a restart. A "Sign in" pane (`codex login`,
 * `opencode auth login`) must not repeat the sign-in (it would open the browser again): it comes back as a
 * normal PowerShell with that account's environment. The other panes stay the same.
 */
export function restorableSpec(spec: PaneSpec): PaneSpec {
  const last = spec.args?.[spec.args.length - 1] ?? '';
  if (spec.program === 'powershell.exe' && (isLoginCommand(last) || last.startsWith(AGY_LOGIN_MARK))) {
    return { ...spec, args: ['-NoLogo'] };
  }
  return spec;
}

/**
 * Sign-in of ONE MCP server (OAuth) with the account environment: `codex mcp login <x>`, `opencode mcp auth <x>`;
 * Claude Code has no command: `claude` is opened with the hint to use `/mcp` (`hint`, already translated).
 * Without an account (`acc` null: the usual "Codex" launcher) it uses the usual configuration.
 */
export function mcpLoginSpec(provider: Provider, acc: Pick<Account, 'id' | 'dir' | 'isDefault' | 'provider'> | null, name: string, opts: { cwd?: string; hint?: string } = {}): PaneSpec {
  const k = kindOf(provider);
  const cmd = k.mcp.loginArgs
    ? plainCommand(k, { extra: [...k.mcp.loginArgs, psq(name)], isolated: !!acc && !acc.isDefault })
    : `Write-Host ${psq(opts.hint ?? `/mcp → ${name} → Authenticate`)} -ForegroundColor Yellow; & ${kindOf('claude').launch.command}`;
  return { program: 'powershell.exe', args: ['-NoLogo', '-NoExit', '-Command', cmd], cwd: opts.cwd, env: acc ? providerEnv(acc) : undefined };
}
