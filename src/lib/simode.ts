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

// ---------- which agents can run the mode ----------

/** Agents a pane can run (the ids of `Provider` in model.ts). */
export type SiAgent = 'claude' | 'codex' | 'opencode' | 'antigravity';
export const SI_AGENTS: readonly SiAgent[] = ['claude', 'codex', 'antigravity', 'opencode'];
/** How Orchestra's hooks reach an agent. Field names and values are the ones of the agent descriptor. */
export type SiHooks = 'claude' | 'codex' | 'agy-plugin' | 'none';
export interface SiCapability {
  hooks: SiHooks;
  /** The mode is wired for this agent: hooks at launch and an adapter that speaks its hook format. */
  siMode: boolean;
  /** 'live' = seen working in a real run; 'docs-only' = built from the documentation alone. */
  verified: 'live' | 'docs-only';
}
export type SiCaps = Readonly<Partial<Record<SiAgent, SiCapability>>>;

/**
 * LOCAL COPY of the capability flags; the shared agent descriptor replaces it when it lands. It says what THIS tree
 * can do: Claude Code is wired and was checked in a live run. Codex and Antigravity do have hooks that can hold a turn,
 * but their adapters and launch wiring are not here, so their `siMode` stays off rather than offering a mode that
 * would do nothing; when it is turned on, their state shows "experimental (not verified live)" until `verified` is 'live'.
 */
export const SI_CAPS: SiCaps = {
  claude: { hooks: 'claude', siMode: true, verified: 'live' },
  codex: { hooks: 'codex', siMode: false, verified: 'docs-only' },
  // agents-x (agy-x): wired through the opt-in plugin (hooks_agy.rs), only in the panes of an account that has it (siCapabilityOf).
  antigravity: { hooks: 'agy-plugin', siMode: true, verified: 'docs-only' },
  opencode: { hooks: 'none', siMode: false, verified: 'docs-only' },
};

/** The command of an agent pane launched by Orchestra (`& claude …`, `& codex`, `& opencode`, agy): the last argument. */
const CLAUDE_CMD = /^&\s*claude(?= |$)/;
const AGENT_CMD: readonly [SiAgent, RegExp][] = [
  ['claude', CLAUDE_CMD],
  // The agent itself, not its sign-in or MCP sub-commands.
  ['codex', /^&\s*codex(?! (?:login|logout|mcp)(?= |$))(?= |$)/],
  ['opencode', /^&\s*opencode(?! (?:auth|mcp)(?= |$))(?= |$)/],
];
/** `agy` however it is launched (detected path, PATH, with the account's USERPROFILE around it), but not its sign-in. */
const AGY_CMD = /(?:^|[\s'"\\\/({])agy(?:\.exe)?(?=['"\s)}]|$)/i;
/** How the command of Antigravity's "Sign in" pane starts (`agyCommand` in model.ts): plain `agy` is agent and sign-in. */
const AGY_LOGIN_MARK = '$__orchAgyLogin';

/** Which agent a pane runs, or null (shells, SSH, sign-in panes). Read from the command it was launched with. */
export function siAgentOf(p: Pick<SiPane, 'kind' | 'spec'>): SiAgent | null {
  if (p.kind !== 'agent') return null;
  const args = p.spec.args ?? [];
  const cmd = args[args.length - 1] ?? '';
  for (const [agent, re] of AGENT_CMD) if (re.test(cmd)) return agent;
  return !cmd.startsWith(AGY_LOGIN_MARK) && AGY_CMD.test(cmd) ? 'antigravity' : null;
}

/** What the mode can do in this pane (null = no agent Orchestra knows, or one without the mode). */
export function siCapabilityOf(p: Pick<SiPane, 'kind' | 'spec'>, caps: SiCaps = SI_CAPS): SiCapability | null {
  const agent = siAgentOf(p);
  const cap = agent ? caps[agent] : undefined;
  // agents-x (agy-x): the plugin's hooks answer only in the panes of an account that has the plugin installed.
  if (cap?.hooks === 'agy-plugin' && !agyHookedPane(p)) return null;
  return cap && cap.siMode && cap.hooks !== 'none' ? cap : null;
}

/** Can the mode be turned on in this pane? Comes from the capability lookup, never from the agent's name. */
export function siAvailable(p: Pick<SiPane, 'kind' | 'spec'>, caps: SiCaps = SI_CAPS): boolean {
  return siCapabilityOf(p, caps) !== null;
}

/** The mode works in this pane but was not seen working in a live run (built from the agent's documentation): shown as experimental. */
export function siExperimental(p: Pick<SiPane, 'kind' | 'spec'>, caps: SiCaps = SI_CAPS): boolean {
  const cap = siCapabilityOf(p, caps);
  return cap !== null && cap.verified !== 'live';
}

const AGENT_NAMES: Record<SiAgent, string> = { claude: 'Claude Code', codex: 'Codex', antigravity: 'Antigravity', opencode: 'opencode' };
const wired = (caps: SiCaps, a: SiAgent): boolean => !!caps[a]?.siMode && caps[a]?.hooks !== 'none';

/** Product names of the agents the mode is wired for ("Claude Code"), for the "not available here" texts. */
export function siAgentNames(caps: SiCaps = SI_CAPS): string {
  return SI_AGENTS.filter((a) => wired(caps, a)).map((a) => AGENT_NAMES[a]).join(', ');
}

/** Of those, the ones built from the documentation alone ('' = none): named as experimental wherever the agents are listed. */
export function siExperimentalNames(caps: SiCaps = SI_CAPS): string {
  return SI_AGENTS.filter((a) => wired(caps, a) && caps[a]?.verified !== 'live').map((a) => AGENT_NAMES[a]).join(', ');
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
  level: string;
  /** Consults that ANSWERED in this turn / in the session (a failed consult is not a consult). */
  turn: number; session: number;
  /** 'unvalidated' = the hook let the turn (or a launch) go on without the level being met, and no consult answered since. */
  state: 'idle' | 'due' | 'blocked' | 'pending' | 'ok' | 'unvalidated' | string;
  reason?: string | null; reasonDetail?: string | null;
  /** What the level still lacks while a consult is required: 'none' | 'failed' | 'stale' | 'families' | 'counts' | 'cold' | 'followup'. */
  unmet?: string | null;
  /** The panel answered with ONE model family because one is all Second Opinion had. */
  oneFamily?: boolean;
}

export interface SiLineView {
  /** "SI · debate" */
  badge: string;
  /** "risk: large diff" (why a consult is required in this turn), if anything. */
  reason: string | null;
  /** "1 this turn · 4 in session" */
  counts: string;
  /** "consult due", "objections pending", "consulted", "consulted (one family)", "unvalidated"… (null when there is nothing to say). */
  state: string | null;
  /** Visual tone of the state. */
  tone: 'idle' | 'warn' | 'ok';
  /** "experimental (not verified live)": the mode runs here on hooks that were only built from the agent's documentation. */
  note: string | null;
  /** "Google quota low (8 %)" */
  quota: string | null;
  /** The pane's session was launched without the hooks: the level applies after a restart. */
  restart: boolean;
  /** Everything in one line (title, agent tree row, statusline). */
  text: string;
  /** Longer explanation for the tooltip. */
  title: string;
}

const REASONS = ['path', 'subagent', 'diff', 'failures', 'agents', 'long', 'edits'];
const STATES = ['due', 'blocked', 'pending', 'ok', 'unvalidated'];
/** What the level still lacks (si_mode.rs → `Unmet::code`). */
const UNMET = ['none', 'failed', 'stale', 'families', 'counts', 'cold', 'followup'];
/** States in which "what is missing" explains the state ("pending" too: objections open and the level not met). */
const LACKING = ['due', 'blocked', 'pending', 'unvalidated'];

/**
 * The mode line of a pane. `info` = what the scan saw (absent: no session yet, or the scan has not run). `quota` =
 * fraction of Google quota left (null = unknown). `hooked` = the session was launched with the hooks. `experimental` =
 * the pane's agent runs the mode on hooks that were not verified in a live run.
 */
export function siLine(level: SiLevel, info: SiInfo | undefined | null, opts: { quota?: number | null; hooked?: boolean; trigger?: SiTrigger; experimental?: boolean } = {}): SiLineView | null {
  if (level === 'off') return null;
  const badge = tk('simode.badge', { level: tk(`simode.level.${level}`) });
  const restart = opts.hooked === false;
  const code = info?.reason && REASONS.includes(info.reason) ? info.reason : null;
  const always = code === 'edits';
  const why = code ? tk(`simode.reason.${code}`) : '';
  const reason = !code ? null : always ? tk('simode.reason.always', { why }) : tk('simode.reason.risk', { why });
  const counts = tk('simode.counts', { turn: info?.turn ?? 0, session: info?.session ?? 0 });
  const st = info && STATES.includes(info.state) ? info.state : null;
  // One family is all Second Opinion had: the level is met, and the state says with what.
  const oneFamily = info?.oneFamily === true && (level === 'debate' || level === 'max');
  const said = st ? tk(`simode.state.${st}`) : null;
  const state = restart ? tk('simode.state.restart') : said && oneFamily && (st === 'ok' || st === 'pending') ? tk('simode.stateWith', { state: said, note: tk('simode.oneFamily') }) : said;
  // "unvalidated" warns: the turn went on without the second opinion the level asks for.
  const tone: SiLineView['tone'] = restart || st === 'due' || st === 'blocked' || st === 'pending' || st === 'unvalidated' ? 'warn' : st === 'ok' ? 'ok' : 'idle';
  const note = opts.experimental ? tk('simode.experimental') : null;
  const q = opts.quota;
  const quota = typeof q === 'number' && q >= 0 && q < SI_QUOTA_LOW ? tk('simode.quotaLow', { pct: Math.round(q * 100) }) : null;
  const text = [badge, reason, counts, state, note, quota].filter(Boolean).join(' · ');
  const unmet = st && LACKING.includes(st) && info?.unmet && UNMET.includes(info.unmet) ? info.unmet : null;
  const title = [
    tk(`simode.levelHint.${level}`),
    tk('simode.rulesHint'),
    opts.trigger === 'always' ? tk('simode.triggerHint.always') : tk('simode.triggerHint.risk'),
    code && info?.reasonDetail ? tk('simode.reasonDetail', { why, detail: info.reasonDetail }) : null,
    st === 'unvalidated' ? tk('simode.unvalidatedHint') : null,
    unmet ? tk(`simode.unmet.${unmet}`) : null,
    oneFamily ? tk('simode.oneFamilyHint') : null,
    note ? tk('simode.experimentalHint') : null,
    restart ? tk('simode.restartHint') : null,
    quota ? tk('simode.quotaHint') : null,
    tk('simode.changeHint'),
  ].filter(Boolean).join('\n');
  return { badge, reason, counts, state, tone, note, quota, restart, text, title };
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
  /** The pane's agent runs the mode on hooks that were not verified in a live run (see `siExperimental`). */
  experimental?: boolean;
  set(level: SiLevel | undefined): void;
  openSettings(): void;
}

/** Menu of the pane's mode button: the four levels, "follow the default" and the way to Settings. */
export function siMenu(c: SiMenuCtx): MenuItem[] {
  if (!c.available) {
    // Which agents it does work with comes from the capability lookup, as availability itself does.
    return [{ id: 'na', label: tk('simode.menu.unavailable', { agents: siAgentNames() }), disabled: true }, { id: 'settings', label: tk('simode.menu.settings'), run: c.openSettings }];
  }
  const items: MenuItem[] = [];
  if (c.experimental) items.push({ id: 'experimental', label: tk('simode.menu.experimental'), disabled: true }, { id: 's0', label: '', separator: true });
  items.push(...SI_LEVELS.map((l): MenuItem => ({
    id: `level:${l}`,
    label: tk(`simode.menu.${l}`),
    hint: tk(`simode.menuHint.${l}`),
    checked: c.own === l,
    run: () => c.set(l),
  })));
  items.push(
    { id: 's1', label: '', separator: true },
    { id: 'inherit', label: tk('simode.menu.inherit', { level: tk(`simode.level.${c.inherited}`) }), checked: c.own === undefined, run: () => c.set(undefined) },
    { id: 'settings', label: tk('simode.menu.settings'), run: c.openSettings },
  );
  return items;
}
