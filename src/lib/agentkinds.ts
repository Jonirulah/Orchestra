// Agent kinds: ONE descriptor per terminal agent Orchestra knows (Claude Code, Codex, opencode, Antigravity...).
// Pure module (no Svelte or Tauri): tested with node --test.
//
// The data lives in agentkinds.json, the single source for the UI (this file) and the backend
// (src-tauri/src/agent_kinds.rs embeds the same file). Both sides parse it STRICTLY: an unknown, missing or mistyped
// field fails the tests of both, so a field that only one side understands cannot exist.
//
// Adding a terminal agent = one entry in agentkinds.json (see "Adding an agent" in USER_GUIDE.md). Code is only needed
// when the agent brings something no other has: a new `launch.adapter`, a transcript parser, an MCP reader, hooks.
import raw from './agentkinds.json' with { type: 'json' };

export type KindStatus = 'stable' | 'experimental';
export type LaunchAdapter = 'claude' | 'agy' | 'plain';
export type SessionSource = 'claude' | 'agy-log' | 'none';
export type AccountManager = 'claude' | 'provider';
export type HooksKind = 'claude' | 'codex' | 'agy-plugin' | 'none';
export type Verified = 'live' | 'docs-only';
export type KindPaneKind = 'claude' | 'codex' | 'shell';

/** An environment variable of an account. `value`: `{dir}` (the account folder), `{dir}/sub` (a folder inside),
 *  `{parent}` (the folder that contains it) or plain text. */
export interface EnvRule { var: string; value: string }

export interface AgentKind {
  /** Stable id: saved in accounts (`provider`), keys of the history search, the backend's `provider` argument. */
  id: string;
  /** Product name (never translated). */
  name: string;
  /** `experimental` = built only from the product's documentation: hidden until its program is found on PATH. */
  status: KindStatus;
  /** Official pages an experimental entry was built from (empty for the agents verified by use). */
  docs: string[];
  /** Other names people type for it (the history search filter). */
  aliases: string[];
  detect: {
    /** File names looked for in the folders of PATH. */
    exes: string[];
    /** Per-user install under %LOCALAPPDATA% (path segments), tried when PATH has none. */
    localAppData: string[] | null;
  };
  /** How a running agent is recognised in a pane's process tree (names arrive in lowercase). */
  process: {
    /** Whole names, compared ignoring case. */
    exact: string[];
    /** Name prefixes. */
    prefix: string[];
    /** Coarse kind in `machine_status` (name without `.exe`), or null = "other". */
    machine: { kind: string; exact: string[]; prefix: string[] } | null;
  };
  launch: {
    /** Program typed in the pane (`& <command>`). */
    command: string;
    /** Who builds the pane command: `plain` = `& command [args]`; `claude` and `agy` have their own builder. */
    adapter: LaunchAdapter;
    /** Extra arguments when the account is not the default one. */
    isolatedArgs: string[];
    /** Sign-in subcommand, or null when signing in happens inside the agent. */
    loginArgs: string[] | null;
    /** How the CLI resumes a conversation by id (`{id}` is replaced), or null. */
    resumeArgs: string[] | null;
    /** Who tells Orchestra which conversation a pane is in (without it, nothing is resumed). */
    sessions: SessionSource;
  };
  account: {
    /** `claude` = accounts.rs (quota, policy); `provider` = providers.rs (folder + optional session check). */
    manager: AccountManager;
    /** Can the user create accounts in their own folder? `false` = only the usual folder (when the product's documentation
     *  does not say that a second folder also separates the sign-in). */
    ownFolders: boolean;
    /** An own account folder is `~/<dirPrefix><name>`. */
    dirPrefix: string;
    /** The user's usual folder, relative to the home ('/' separated). */
    defaultDir: string;
    /** Path (relative to the home) that must exist for the usual folder to count as an account. */
    defaultDirMarker: string | null;
    /** Path (relative to an own folder) that must exist for it to be discovered on disk. */
    ownDirMarker: string | null;
    /** Pane environment of a non-default account (the default one carries none). */
    env: EnvRule[];
    /** Environment set only around the agent process, not in the pane (non-default accounts). */
    processEnv: EnvRule[];
    /** Created inside a new account folder. Files are only written when the folder was new or empty and lacks them. */
    prepare: { dirs: string[]; files: { name: string; content: string }[] };
  };
  /** Command that answers "is this account signed in?" (run with the account's environment), or null. */
  sessionStatus: { args: string[]; parser: string; timeoutSecs: number } | null;
  /** Where conversations are saved inside the account folder; `parser` = the history search reader (null = not read). */
  transcripts: { parser: string | null; location: string; envHome: string | null } | null;
  mcp: {
    /** Reader of its MCP server configuration in the MCP manager (null = no column). */
    reader: string | null;
    /** Can the MCP manager write to it? */
    writable: boolean;
    /** One configuration for all its accounts. */
    shared: boolean;
    /** Subcommand that signs in ONE MCP server (the name is appended), or null. */
    loginArgs: string[] | null;
  };
  /** Kind of its panes for Orchestra's MCP server. */
  paneKind: KindPaneKind;
  /** Where its usage limits come from. */
  usage: 'claude' | 'agy' | 'none';
  /** Orchestra reads its status line. */
  statusline: boolean;
  /** Idle auto-compact applies to it. */
  autoCompact: boolean;
  /** It has data in the Consumption view. */
  consumption: boolean;
  /** Hook adapter that lets Orchestra watch and stop its tool calls. */
  hooks: HooksKind;
  capabilities: { siMode: boolean; guardRules: boolean; receipts: boolean };
  /** Were the hooks and capabilities above proven against the real CLI (`live`) or only built from its documentation? */
  verified: Verified;
  /** Its ids in the Second Opinion add-on: as a model account and as an agent the tool is installed for. */
  secondOpinion: { account: string | null; target: string | null };
}

// ---------- strict parser ----------

const STATUSES = ['stable', 'experimental'] as const;
const ADAPTERS = ['claude', 'agy', 'plain'] as const;
const SESSION_SOURCES = ['claude', 'agy-log', 'none'] as const;
const MANAGERS = ['claude', 'provider'] as const;
const STATUS_PARSERS = ['codex-login-status', 'opencode-auth-list', 'agy-usage'] as const;
const TRANSCRIPT_PARSERS = ['claude', 'codex', 'agy'] as const;
const MCP_READERS = ['claude', 'codex', 'opencode', 'agy'] as const;
const PANE_KINDS = ['claude', 'codex', 'shell'] as const;
const USAGE = ['claude', 'agy', 'none'] as const;
const HOOKS = ['claude', 'codex', 'agy-plugin', 'none'] as const;
const VERIFIED = ['live', 'docs-only'] as const;
const SO_ACCOUNTS = ['claude', 'codex', 'agy'] as const;
const SO_TARGETS = ['claude', 'codex', 'opencode', 'agy'] as const;

// The same patterns, character for character, as agent_kinds.rs (`PATTERNS`; a test there compares them): they decide
// what may reach a command line or a path. A path segment starts with a letter or digit, or with ONE dot and then one:
// never `.`, `..` or `-x`. Only explicit ASCII sets (no \s, \w, \b...): those do not mean the same in both languages.
const RE_ID = /^[a-z][a-z0-9-]{1,23}$/;
const RE_LABEL = /^[A-Za-z0-9][A-Za-z0-9 ._()+-]*$/;
const RE_COMMAND = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;
const RE_ARG = /^[A-Za-z0-9._=:\/-]+$/;
const RE_EXE = /^[A-Za-z0-9][A-Za-z0-9._-]*\.(exe|cmd|bat)$/;
const RE_NAME = /^\.?[A-Za-z0-9][A-Za-z0-9._-]*$/;
const RE_PROC = /^[a-z0-9][a-z0-9._-]*$/;
const RE_PREFIX = /^\.[a-z0-9]+-$/;
const RE_REL = /^\.?[A-Za-z0-9][A-Za-z0-9._-]*(\/\.?[A-Za-z0-9][A-Za-z0-9._-]*)*$/;
const RE_VAR = /^[A-Z][A-Z0-9_]*$/;
const RE_RESUME_ARG = /^[A-Za-z0-9._=:\/-]*(\{id\})?$/;
const RE_VALUE = /^(\{dir\}(\/\.?[A-Za-z0-9][A-Za-z0-9._-]*)*|\{parent\}|[A-Za-z0-9._-]*)$/;
const RE_LOCATION = /^[A-Za-z0-9.<][A-Za-z0-9 ._<>\/-]*$/;
const RE_URL = /^https:\/\/[A-Za-z0-9.-]+(\/[A-Za-z0-9._~\/?#=&%+-]*)?$/;

class KindsError extends Error {}
function fail(path: string, what: string): never { throw new KindsError(`agentkinds.json: ${path} ${what}`); }

function obj(v: unknown, path: string, keys: readonly string[]): Record<string, unknown> {
  if (!v || typeof v !== 'object' || Array.isArray(v)) fail(path, 'must be an object');
  const o = v as Record<string, unknown>;
  for (const k of Object.keys(o)) if (!keys.includes(k)) fail(`${path}.${k}`, 'is an unknown field');
  for (const k of keys) if (!Object.prototype.hasOwnProperty.call(o, k)) fail(`${path}.${k}`, 'is missing');
  return o;
}
function str(v: unknown, path: string, re?: RegExp): string {
  if (typeof v !== 'string') fail(path, 'must be a string');
  if (re && !re.test(v)) fail(path, `has an invalid value: ${JSON.stringify(v)}`);
  return v;
}
function bool(v: unknown, path: string): boolean {
  if (typeof v !== 'boolean') fail(path, 'must be true or false');
  return v;
}
function list<T>(v: unknown, path: string, item: (x: unknown, p: string) => T): T[] {
  if (!Array.isArray(v)) fail(path, 'must be a list');
  return v.map((x, i) => item(x, `${path}[${i}]`));
}
const strs = (v: unknown, path: string, re?: RegExp): string[] => list(v, path, (x, p) => str(x, p, re));
function oneOf<T extends string>(v: unknown, path: string, allowed: readonly T[]): T {
  if (typeof v !== 'string' || !allowed.includes(v as T)) fail(path, `must be one of ${allowed.join(' | ')}`);
  return v as T;
}
const orNull = <T>(v: unknown, path: string, f: (x: unknown, p: string) => T): T | null => (v === null ? null : f(v, path));
const envRules = (v: unknown, path: string): EnvRule[] => list(v, path, (x, p) => {
  const o = obj(x, p, ['var', 'value']);
  return { var: str(o.var, `${p}.var`, RE_VAR), value: str(o.value, `${p}.value`, RE_VALUE) };
});

function parseKind(v: unknown, path: string): AgentKind {
  const o = obj(v, path, ['id', 'name', 'status', 'docs', 'aliases', 'detect', 'process', 'launch', 'account', 'sessionStatus', 'transcripts',
    'mcp', 'paneKind', 'usage', 'statusline', 'autoCompact', 'consumption', 'hooks', 'capabilities', 'verified', 'secondOpinion']);
  const detect = obj(o.detect, `${path}.detect`, ['exes', 'localAppData']);
  const process = obj(o.process, `${path}.process`, ['exact', 'prefix', 'machine']);
  const launch = obj(o.launch, `${path}.launch`, ['command', 'adapter', 'isolatedArgs', 'loginArgs', 'resumeArgs', 'sessions']);
  const account = obj(o.account, `${path}.account`, ['manager', 'ownFolders', 'dirPrefix', 'defaultDir', 'defaultDirMarker', 'ownDirMarker', 'env', 'processEnv', 'prepare']);
  const prepare = obj(account.prepare, `${path}.account.prepare`, ['dirs', 'files']);
  const mcp = obj(o.mcp, `${path}.mcp`, ['reader', 'writable', 'shared', 'loginArgs']);
  const caps = obj(o.capabilities, `${path}.capabilities`, ['siMode', 'guardRules', 'receipts']);
  const so = obj(o.secondOpinion, `${path}.secondOpinion`, ['account', 'target']);
  const kind: AgentKind = {
    id: str(o.id, `${path}.id`, RE_ID),
    name: str(o.name, `${path}.name`, RE_LABEL),
    status: oneOf(o.status, `${path}.status`, STATUSES),
    docs: strs(o.docs, `${path}.docs`, RE_URL),
    aliases: strs(o.aliases, `${path}.aliases`, RE_ID),
    detect: {
      exes: strs(detect.exes, `${path}.detect.exes`, RE_EXE),
      localAppData: orNull(detect.localAppData, `${path}.detect.localAppData`, (x, p) => strs(x, p, RE_NAME)),
    },
    process: {
      exact: strs(process.exact, `${path}.process.exact`, RE_PROC),
      prefix: strs(process.prefix, `${path}.process.prefix`, RE_PROC),
      machine: orNull(process.machine, `${path}.process.machine`, (x, p) => {
        const m = obj(x, p, ['kind', 'exact', 'prefix']);
        return { kind: str(m.kind, `${p}.kind`, RE_PROC), exact: strs(m.exact, `${p}.exact`, RE_PROC), prefix: strs(m.prefix, `${p}.prefix`, RE_PROC) };
      }),
    },
    launch: {
      command: str(launch.command, `${path}.launch.command`, RE_COMMAND),
      adapter: oneOf(launch.adapter, `${path}.launch.adapter`, ADAPTERS),
      isolatedArgs: strs(launch.isolatedArgs, `${path}.launch.isolatedArgs`, RE_ARG),
      loginArgs: orNull(launch.loginArgs, `${path}.launch.loginArgs`, (x, p) => strs(x, p, RE_ARG)),
      resumeArgs: orNull(launch.resumeArgs, `${path}.launch.resumeArgs`, (x, p) => strs(x, p, RE_RESUME_ARG)),
      sessions: oneOf(launch.sessions, `${path}.launch.sessions`, SESSION_SOURCES),
    },
    account: {
      manager: oneOf(account.manager, `${path}.account.manager`, MANAGERS),
      ownFolders: bool(account.ownFolders, `${path}.account.ownFolders`),
      dirPrefix: str(account.dirPrefix, `${path}.account.dirPrefix`, RE_PREFIX),
      defaultDir: str(account.defaultDir, `${path}.account.defaultDir`, RE_REL),
      defaultDirMarker: orNull(account.defaultDirMarker, `${path}.account.defaultDirMarker`, (x, p) => str(x, p, RE_REL)),
      ownDirMarker: orNull(account.ownDirMarker, `${path}.account.ownDirMarker`, (x, p) => str(x, p, RE_REL)),
      env: envRules(account.env, `${path}.account.env`),
      processEnv: envRules(account.processEnv, `${path}.account.processEnv`),
      prepare: {
        dirs: strs(prepare.dirs, `${path}.account.prepare.dirs`, RE_NAME),
        files: list(prepare.files, `${path}.account.prepare.files`, (x, p) => {
          const f = obj(x, p, ['name', 'content']);
          return { name: str(f.name, `${p}.name`, RE_NAME), content: str(f.content, `${p}.content`) };
        }),
      },
    },
    sessionStatus: orNull(o.sessionStatus, `${path}.sessionStatus`, (x, p) => {
      const s = obj(x, p, ['args', 'parser', 'timeoutSecs']);
      const secs = s.timeoutSecs;
      if (typeof secs !== 'number' || !Number.isInteger(secs) || secs < 1 || secs > 120) fail(`${p}.timeoutSecs`, 'must be a whole number from 1 to 120');
      return { args: strs(s.args, `${p}.args`, RE_ARG), parser: oneOf(s.parser, `${p}.parser`, STATUS_PARSERS), timeoutSecs: secs };
    }),
    transcripts: orNull(o.transcripts, `${path}.transcripts`, (x, p) => {
      const tr = obj(x, p, ['parser', 'location', 'envHome']);
      return {
        parser: orNull(tr.parser, `${p}.parser`, (y, yp) => oneOf(y, yp, TRANSCRIPT_PARSERS)),
        location: str(tr.location, `${p}.location`, RE_LOCATION),
        envHome: orNull(tr.envHome, `${p}.envHome`, (y, yp) => str(y, yp, RE_VAR)),
      };
    }),
    mcp: {
      reader: orNull(mcp.reader, `${path}.mcp.reader`, (x, p) => oneOf(x, p, MCP_READERS)),
      writable: bool(mcp.writable, `${path}.mcp.writable`),
      shared: bool(mcp.shared, `${path}.mcp.shared`),
      loginArgs: orNull(mcp.loginArgs, `${path}.mcp.loginArgs`, (x, p) => strs(x, p, RE_ARG)),
    },
    paneKind: oneOf(o.paneKind, `${path}.paneKind`, PANE_KINDS),
    usage: oneOf(o.usage, `${path}.usage`, USAGE),
    statusline: bool(o.statusline, `${path}.statusline`),
    autoCompact: bool(o.autoCompact, `${path}.autoCompact`),
    consumption: bool(o.consumption, `${path}.consumption`),
    hooks: oneOf(o.hooks, `${path}.hooks`, HOOKS),
    capabilities: { siMode: bool(caps.siMode, `${path}.capabilities.siMode`), guardRules: bool(caps.guardRules, `${path}.capabilities.guardRules`), receipts: bool(caps.receipts, `${path}.capabilities.receipts`) },
    verified: oneOf(o.verified, `${path}.verified`, VERIFIED),
    secondOpinion: {
      account: orNull(so.account, `${path}.secondOpinion.account`, (x, p) => oneOf(x, p, SO_ACCOUNTS)),
      target: orNull(so.target, `${path}.secondOpinion.target`, (x, p) => oneOf(x, p, SO_TARGETS)),
    },
  };
  // Rules between fields (the backend checks the same ones: agent_kinds.rs `check`).
  const ids = kind.launch.resumeArgs?.filter((a) => a.endsWith('{id}')).length;
  if (ids !== undefined && ids !== 1) fail(`${path}.launch.resumeArgs`, 'must contain {id} exactly once');
  if (kind.launch.sessions !== 'none' && !kind.launch.resumeArgs) fail(`${path}.launch.sessions`, 'needs resumeArgs');
  if (kind.mcp.writable && !kind.mcp.reader) fail(`${path}.mcp.writable`, 'needs a reader');
  const anyCap = kind.capabilities.siMode || kind.capabilities.guardRules || kind.capabilities.receipts;
  if (kind.hooks === 'none' && (anyCap || kind.verified === 'live')) fail(`${path}.hooks`, 'is none: capabilities must be false and verified docs-only');
  if (kind.status === 'experimental') {
    if (!kind.docs.length) fail(`${path}.docs`, 'must list the official pages of an experimental agent');
    if (kind.hooks !== 'none') fail(`${path}.hooks`, 'must be none for an experimental agent');
    if (kind.detect.localAppData) fail(`${path}.detect.localAppData`, 'must be null for an experimental agent (PATH only)');
    if (kind.launch.adapter !== 'plain' || kind.account.manager !== 'provider') fail(`${path}.launch.adapter`, 'must be plain (with a provider account) for an experimental agent');
  }
  return kind;
}

/** Strict parse of the descriptor file. Throws on the first unknown, missing or invalid field (with its path). */
export function parseAgentKinds(data: unknown): AgentKind[] {
  const root = obj(data, '$', ['version', 'kinds']);
  if (root.version !== 1) fail('$.version', 'must be 1');
  const kinds = list(root.kinds, '$.kinds', parseKind);
  const seen = new Set<string>();
  const prefixes = new Set<string>();
  for (const [i, k] of kinds.entries()) {
    for (const name of [k.id, ...k.aliases]) {
      if (seen.has(name)) fail(`$.kinds[${i}].id`, `repeats the id or alias ${JSON.stringify(name)}`);
      seen.add(name);
    }
    if (prefixes.has(k.account.dirPrefix)) fail(`$.kinds[${i}].account.dirPrefix`, 'repeats another agent\'s prefix');
    prefixes.add(k.account.dirPrefix);
  }
  if (kinds[0]?.id !== 'claude') fail('$.kinds[0].id', 'must be claude (the agent of accounts saved without a provider)');
  return kinds;
}

// ---------- lookups ----------

export const AGENT_KINDS: readonly AgentKind[] = parseAgentKinds(raw);
/** Ids in the order of the file (the order of groups, filters and columns). */
export const KIND_IDS: readonly string[] = AGENT_KINDS.map((k) => k.id);
const BY_ID = new Map(AGENT_KINDS.map((k) => [k.id, k] as const));

/** Descriptor of an id, or undefined. */
export function agentKind(id: unknown): AgentKind | undefined {
  return typeof id === 'string' ? BY_ID.get(id) : undefined;
}

/** Descriptor of an id; anything unknown is Claude (accounts saved before providers existed have none). */
export function kindOf(id: unknown): AgentKind {
  return agentKind(id) ?? AGENT_KINDS[0];
}

// ---------- paths and environment ----------

export const joinWin = (dir: string, name: string): string => `${dir.replace(/[\\/]+$/, '')}\\${name}`;

/** Parent folder of a Windows path (`C:\Users\x\.antigravity-a` -> `C:\Users\x`). */
export function parentWin(dir: string): string {
  const d = dir.replace(/\//g, '\\').replace(/\\+$/, '');
  const i = d.lastIndexOf('\\');
  return i > 0 ? d.slice(0, i) : d;
}

/** Value of an environment rule for an account folder. */
export function envValue(value: string, dir: string): string {
  if (value === '{parent}') return parentWin(dir);
  if (value === '{dir}') return dir;
  if (value.startsWith('{dir}/')) return value.slice(6).split('/').reduce(joinWin, dir);
  return value;
}

/** Environment of a list of rules for an account folder, in the order of the file. */
export function expandEnv(rules: readonly EnvRule[], dir: string): Record<string, string> {
  const env: Record<string, string> = {};
  for (const r of rules) env[r.var] = envValue(r.value, dir);
  return env;
}

/** Default folder of a kind under `home` (`C:\Users\x` + `.local/share/opencode`). */
export const defaultDirOf = (k: AgentKind, home: string): string => k.account.defaultDir.split('/').reduce(joinWin, home);

// ---------- commands ----------

const reEsc = (s: string): string => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

/** `& command [login] [isolated]`: the pane command of the kinds without a builder of their own. */
export function plainCommand(k: AgentKind, opts: { login?: boolean; isolated?: boolean; extra?: readonly string[] } = {}): string {
  const args = [...(opts.login ? k.launch.loginArgs ?? [] : []), ...(opts.extra ?? []), ...(opts.isolated ? k.launch.isolatedArgs : [])];
  return ['&', k.launch.command, ...args].join(' ');
}

/** Does a pane command start with some kind's sign-in (`& codex login`, `& opencode auth login`)? */
export function isLoginCommand(cmd: string): boolean {
  return AGENT_KINDS.some((k) => k.launch.loginArgs?.length
    && new RegExp(`^&\\s*${[k.launch.command, ...k.launch.loginArgs].map(reEsc).join('\\s+')}\\b`).test(cmd));
}

/** ` --resume <id>` / ` --conversation <id>` / ` resume <id>` / ` --resume=<id>`: what a kind appends to its command to resume `id`. */
export function resumeSuffix(k: AgentKind, id: string): string {
  return k.launch.resumeArgs ? ` ${k.launch.resumeArgs.map((a) => a.replace('{id}', id)).join(' ')}` : '';
}

/** Regex (global) that finds a kind's resume arguments, with any session id, in a command. */
export function resumePattern(k: AgentKind): RegExp | null {
  if (!k.launch.resumeArgs) return null;
  return new RegExp(` ${k.launch.resumeArgs.map((a) => a.split('{id}').map(reEsc).join('[0-9a-f-]{36}')).join(' ')}(?= |$)`, 'g');
}

/** Regex that captures the start of a kind's pane command (`& claude`): its resume arguments go right after it. */
export function commandHead(k: AgentKind): RegExp {
  return new RegExp(`^(&\\s*${reEsc(k.launch.command)})(?= |$)`);
}

// ---------- what is shown ----------

/** What the backend found of one kind on this machine (`provider_detect`). */
export interface KindDetect { installed: boolean; exe: string | null; dir: string | null; dirs: string[] }

/**
 * Is a kind offered in the UI? The agents Orchestra has always had: yes. An experimental one (built from documentation
 * only): just when its program is on PATH or the user already has an account of it.
 */
export function kindShown(k: AgentKind, detect: Readonly<Record<string, KindDetect>> | null | undefined, accounts: readonly { provider?: unknown }[] = []): boolean {
  if (k.status !== 'experimental') return true;
  return !!detect?.[k.id]?.installed || accounts.some((a) => a.provider === k.id);
}

/** Kinds offered in the UI, in the order of the file. */
export function shownKinds(detect: Readonly<Record<string, KindDetect>> | null | undefined, accounts: readonly { provider?: unknown }[] = []): AgentKind[] {
  return AGENT_KINDS.filter((k) => kindShown(k, detect, accounts));
}
