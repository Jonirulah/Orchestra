// "Super Intelligence" mode: enforced Second Opinion consults per pane (Claude Code hooks; see si_mode.rs).
// Pure module: tested with `node --test`.
//
// A pane's level = its own choice, else its account's default, else the global default (Settings → Addons). The levels
// and the trigger rules are written to `<data>/si/config.json` (backend `si_sync`), where the hooks read them on every
// call: changing a level applies at once. The hooks themselves travel in a settings file passed with `--settings` WHEN
// LAUNCHING (launchArgs), only while the mode is armed (`siHooks`): a pane launched before that needs a restart.

import type { MenuItem } from './ctxmenu.ts';
import { tk } from './i18n.ts';
import { agyHookedPane } from './agyhooks.ts'; // agents-x (agy-x): Antigravity panes whose account has Orchestra's plugin

export const SI_LEVELS = ['off', 'consult', 'debate', 'max'] as const;
export type SiLevel = (typeof SI_LEVELS)[number];
export const SI_TRIGGERS = ['risk', 'always'] as const;
export type SiTrigger = (typeof SI_TRIGGERS)[number];

/** Same defaults as si_mode.rs (DEFAULT_GLOBS, DEFAULT_MAX_LINES, DEFAULT_MAX_FILES). */
export const SI_DEFAULT_GLOBS = [
  '**/net/**', '**/network/**', '**/anticheat/**', '**/vault/**', '**/vault.*', '**/physics/**', '**/auth/**', '**/*auth*.*',
  '**/security/**', '**/migrations/**', '**/release*', '**/deploy*', '**/.github/workflows/**',
] as const;
export const SI_LIMITS = { globs: 64, glob: 200, lines: [1, 100000], files: [1, 10000] } as const;
export const SI_DEFAULT_LINES = 150;
export const SI_DEFAULT_FILES = 6;
/** Below this fraction of Google quota left the line warns. */
export const SI_QUOTA_LOW = 0.15;
/** Variable with the pane id that the hook process reads. */
export const PANE_ENV = 'ORCHESTRA_PANE';

export const isSiLevel = (v: unknown): v is SiLevel => typeof v === 'string' && (SI_LEVELS as readonly string[]).includes(v);
/** Saved value → level, or undefined ("no own choice"). */
export const cleanLevel = (v: unknown): SiLevel | undefined => (isSiLevel(v) ? v : undefined);
export const cleanTrigger = (v: unknown): SiTrigger => (v === 'always' ? 'always' : 'risk');

/** Saved value → valid globs (trimmed, no control characters, no repeats, capped). Not an array = the defaults. */
export function cleanGlobs(raw: unknown): string[] {
  if (!Array.isArray(raw)) return [...SI_DEFAULT_GLOBS];
  const out: string[] = [];
  for (const g of raw) {
    if (typeof g !== 'string') continue;
    const s = g.trim();
    if (!s || s.length > SI_LIMITS.glob || /[\u0000-\u001f\u007f]/.test(s) || (s.match(/\*/g)?.length ?? 0) > 8 || out.includes(s)) continue;
    out.push(s);
    if (out.length >= SI_LIMITS.globs) break;
  }
  return out;
}

/** Text of the Settings box (one glob per line) ↔ list. */
export const globsToText = (g: readonly string[]): string => g.join('\n');
export const textToGlobs = (text: string): string[] => cleanGlobs(text.split(/\r?\n/));

interface SiPane { id: string; kind: string; ref?: string; si?: unknown; spec: { args?: string[]; env?: Record<string, string> } }
interface SiAccount { id: string; si?: unknown }
export interface SiSettings { siDefault: SiLevel; siTrigger: SiTrigger; siGlobs: string[]; siMaxLines: number; siMaxFiles: number; siHooks: boolean }

/** The command of a Claude pane launched by Orchestra (`& claude …`). The mode exists only there: Codex, opencode and
 *  Antigravity have no verified hook that can hold a turn, so the mode is shown as unavailable instead of faked. */
const CLAUDE_CMD = /^&\s*claude(?= |$)/;
export function siAvailable(p: Pick<SiPane, 'kind' | 'spec'>): boolean {
  if (p.kind !== 'agent') return false;
  if (agyHookedPane(p)) return true; // agents-x (agy-x): the same cores answer there through the plugin's hooks
  const args = p.spec.args ?? [];
  return CLAUDE_CMD.test(args[args.length - 1] ?? '');
}

const accountOf = (p: SiPane, accounts: readonly SiAccount[]): SiAccount | undefined => {
  const id = p.spec.env?.ORCHESTRA_ACCOUNT ?? p.ref;
  return id ? accounts.find((a) => a.id === id) : undefined;
};

/** Where a pane's level comes from. */
export type SiSource = 'pane' | 'account' | 'default';
export function levelOf(p: SiPane, accounts: readonly SiAccount[], def: SiLevel): { level: SiLevel; source: SiSource } {
  if (!siAvailable(p)) return { level: 'off', source: 'default' };
  const own = cleanLevel(p.si);
  if (own) return { level: own, source: 'pane' };
  const acc = cleanLevel(accountOf(p, accounts)?.si);
  if (acc) return { level: acc, source: 'account' };
  return { level: def, source: 'default' };
}

/** Is the mode on anywhere? (then new Claudes are launched with the hooks, so a level can change without a restart). */
export function siInUse(panes: readonly SiPane[], accounts: readonly SiAccount[], def: SiLevel): boolean {
  return def !== 'off' || accounts.some((a) => (cleanLevel(a.si) ?? 'off') !== 'off') || panes.some((p) => siAvailable(p) && (cleanLevel(p.si) ?? 'off') !== 'off');
}

/** What `si_sync` writes for the hooks: the panes that are in the mode and the trigger rules. */
export function siConfig(panes: readonly SiPane[], accounts: readonly SiAccount[], s: SiSettings): { panes: Record<string, SiLevel>; trigger: SiTrigger; globs: string[]; maxLines: number; maxFiles: number } {
  const out: Record<string, SiLevel> = {};
  for (const p of panes) {
    const { level } = levelOf(p, accounts, s.siDefault);
    if (level !== 'off' && /^[A-Za-z0-9_-]{1,64}$/.test(p.id)) out[p.id] = level;
  }
  return { panes: out, trigger: s.siTrigger, globs: cleanGlobs(s.siGlobs), maxLines: s.siMaxLines, maxFiles: s.siMaxFiles };
}

// ---------- launch ----------

const psq = (s: string) => `'${s.replace(/['‘’‚‛]/g, (c) => c + c)}'`;
/** `--settings '<path>'` as claudeSpec writes it (PowerShell single quotes, doubled inside). */
const SETTINGS_ARG = / --settings '(?:[^'‘’‚‛]|['‘’‚‛]{2})*'/;

/**
 * A Claude pane's command with Orchestra's settings file swapped for the one that carries the hooks (or added, when the
 * pane had none: before `--mcp-config`, which is variadic and has to stay last). Not Claude or no path: the same command.
 */
export function withSiSettings(args: readonly string[], path: string): string[] {
  const last = args[args.length - 1] ?? '';
  if (!path || !CLAUDE_CMD.test(last)) return [...args];
  const arg = ` --settings ${psq(path)}`;
  let next: string;
  if (SETTINGS_ARG.test(last)) next = last.replace(SETTINGS_ARG, () => arg);
  else {
    const at = last.indexOf(' --mcp-config ');
    next = at < 0 ? last + arg : last.slice(0, at) + arg + last.slice(at);
  }
  return [...args.slice(0, -1), next];
}

// ---------- indicator ----------

/** What the agent scan reports for a pane in the mode (si_mode.rs → SiInfo). */
export interface SiInfo {
  level: string; turn: number; session: number;
  state: 'idle' | 'due' | 'blocked' | 'pending' | 'ok' | string;
  reason?: string | null; reasonDetail?: string | null;
}

export interface SiLineView {
  /** "SI · debate" */
  badge: string;
  /** "risk: large diff" (why a consult is required in this turn), if anything. */
  reason: string | null;
  /** "1 this turn · 4 in session" */
  counts: string;
  /** "consult due", "objections pending", "consulted"… (null when there is nothing to say). */
  state: string | null;
  /** Visual tone of the state. */
  tone: 'idle' | 'warn' | 'ok';
  /** "Google quota low (8 %)" */
  quota: string | null;
  /** The pane's session was launched without the hooks: the level applies after a restart. */
  restart: boolean;
  /** Everything in one line (title, agent tree row, statusline). */
  text: string;
  /** Longer explanation for the tooltip. */
  title: string;
}

const REASONS = ['path', 'diff', 'failures', 'agents', 'long', 'edits'];
const STATES = ['due', 'blocked', 'pending', 'ok'];

/**
 * The mode line of a pane. `info` = what the scan saw (absent: no session yet, or the scan has not run). `quota` =
 * fraction of Google quota left (null = unknown). `hooked` = the session was launched with the hooks.
 */
export function siLine(level: SiLevel, info: SiInfo | undefined | null, opts: { quota?: number | null; hooked?: boolean; trigger?: SiTrigger } = {}): SiLineView | null {
  if (level === 'off') return null;
  const badge = tk('simode.badge', { level: tk(`simode.level.${level}`) });
  const restart = opts.hooked === false;
  const code = info?.reason && REASONS.includes(info.reason) ? info.reason : null;
  const always = code === 'edits';
  const why = code ? tk(`simode.reason.${code}`) : '';
  const reason = !code ? null : always ? tk('simode.reason.always', { why }) : tk('simode.reason.risk', { why });
  const counts = tk('simode.counts', { turn: info?.turn ?? 0, session: info?.session ?? 0 });
  const st = info && STATES.includes(info.state) ? info.state : null;
  const state = restart ? tk('simode.state.restart') : st ? tk(`simode.state.${st}`) : null;
  const tone: SiLineView['tone'] = restart || st === 'due' || st === 'blocked' || st === 'pending' ? 'warn' : st === 'ok' ? 'ok' : 'idle';
  const q = opts.quota;
  const quota = typeof q === 'number' && q >= 0 && q < SI_QUOTA_LOW ? tk('simode.quotaLow', { pct: Math.round(q * 100) }) : null;
  const text = [badge, reason, counts, state, quota].filter(Boolean).join(' · ');
  const title = [
    tk(`simode.levelHint.${level}`),
    opts.trigger === 'always' ? tk('simode.triggerHint.always') : tk('simode.triggerHint.risk'),
    code && info?.reasonDetail ? tk('simode.reasonDetail', { why, detail: info.reasonDetail }) : null,
    restart ? tk('simode.restartHint') : null,
    quota ? tk('simode.quotaHint') : null,
    tk('simode.changeHint'),
  ].filter(Boolean).join('\n');
  return { badge, reason, counts, state, tone, quota, restart, text, title };
}

// ---------- menu ----------

export interface SiMenuCtx {
  /** The level in force and where it comes from. */
  level: SiLevel;
  source: SiSource;
  /** The pane's own choice (undefined = follows the account / the default). */
  own: SiLevel | undefined;
  /** What it would follow without an own choice. */
  inherited: SiLevel;
  available: boolean;
  set(level: SiLevel | undefined): void;
  openSettings(): void;
}

/** Menu of the pane's mode button: the four levels, "follow the default" and the way to Settings. */
export function siMenu(c: SiMenuCtx): MenuItem[] {
  if (!c.available) {
    return [{ id: 'na', label: tk('simode.menu.unavailable'), disabled: true }, { id: 'settings', label: tk('simode.menu.settings'), run: c.openSettings }];
  }
  const items: MenuItem[] = SI_LEVELS.map((l) => ({
    id: `level:${l}`,
    label: tk(`simode.menu.${l}`),
    hint: tk(`simode.menuHint.${l}`),
    checked: c.own === l,
    run: () => c.set(l),
  }));
  items.push(
    { id: 's1', label: '', separator: true },
    { id: 'inherit', label: tk('simode.menu.inherit', { level: tk(`simode.level.${c.inherited}`) }), checked: c.own === undefined, run: () => c.set(undefined) },
    { id: 'settings', label: tk('simode.menu.settings'), run: c.openSettings },
  );
  return items;
}
