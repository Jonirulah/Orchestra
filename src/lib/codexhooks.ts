// Orchestra's hooks in Codex terminals (Super Intelligence mode and guard rules), registered PER LAUNCH on Codex's own
// command line: `codex --no-daemon -c hooks.<Event>=[…]` (backend: src-tauri/src/hooks_codex.rs). Nothing is written in
// the user's Codex configuration, and with the setting off a pane gets today's command, byte for byte.
// Pure module: tested with `node --test`.
//
// EXPERIMENTAL (not verified live): built from Codex's documentation and source (rust-v0.174.0); Codex CLI was not
// installed where this was written. scripts/e2e-si-codex.mjs is the live check.
//
// Why the command line and not a config home of Orchestra's own: `-c` values are their own layer of Codex's
// configuration ("session flags"), added to the hooks the user already has instead of replacing them, and they work
// the same for the user's ~/.codex and for an account folder. A config home owned by Orchestra would hide the user's
// own settings, sign-in and trust decisions.
//
// Why `--no-daemon`: with Codex's shared background server the session (and its hooks) would run in a process that
// does not have this pane's environment, so the hook would not know which pane it answers for.

import type { MenuItem } from './ctxmenu.ts';
import { tk } from './i18n.ts';

/** What the backend says a launch needs (`codex_hooks_info`): `[event, command]` pairs, empty when the paths of this
 *  install cannot be written for the shells Codex runs hooks with; `timeout` in seconds. */
export interface CodexHooksInfo { commands: [string, string][]; timeout: number }

/** The first thing missing, or 'ran' (hooks_codex.rs `Doctor`). */
export type CodexDoctorState = 'no-cli' | 'old' | 'hooks-off' | 'never-ran' | 'no-pane' | 'ran';
export const CODEX_DOCTOR_STATES: readonly CodexDoctorState[] = ['no-cli', 'old', 'hooks-off', 'never-ran', 'no-pane', 'ran'];
export interface CodexDoctor {
  state: CodexDoctorState;
  cli: string | null;
  version: string | null;
  /** The Codex release the adapter was written against. */
  checkedVersion: string;
  hooksFeature: boolean | null;
  lastHookSecs: number | null;
  /** 'docs-only' until a live run is recorded: 'ran' proves the wiring, not the behaviour. */
  verified: 'live' | 'docs-only';
}

interface HookPane { kind: string; spec: { args?: string[] } }

const HEAD = /^&\s*codex(?= |$)/;
/** What may follow `& codex` in a launch that gets the hooks: nothing, a conversation sub-command, or options. */
const REST = /^(?:| (?:resume|fork)(?: .*)?| -.*)$/;
/** `--remote` cannot be combined with `--no-daemon` (Codex refuses to start), and that session runs elsewhere anyway. */
const REMOTE = /(?:^| )--remote(?:[ =]|$)/;
const NO_DAEMON = /(?:^| )--no-daemon(?= |$)/;
const TRUST_BYPASS = /(?:^| )--dangerously-bypass-hook-trust(?= |$)/;
/** The user's own "no approvals, no sandbox" launch: only then are the hooks run without Codex's review step. */
const USER_BYPASS = /(?:^| )(?:--yolo|--dangerously-bypass-approvals-and-sandbox)(?= |$)/;
const HOOKS_GIVEN = /(?:^| )(?:-c|--config)[ =]'?hooks\./;
const EVENT = /^[A-Za-z]{1,40}$/;

const lastArg = (args: readonly string[] | undefined): string => args?.[args.length - 1] ?? '';

function restOf(cmd: string): string | null {
  const m = HEAD.exec(cmd);
  if (!m) return null;
  const rest = cmd.slice(m[0].length);
  return REST.test(rest) && !REMOTE.test(rest) ? rest : null;
}

/** A pane that runs Codex itself: new, `resume` or `fork`. Not its sign-in or MCP sub-commands, not `codex exec`, not a
 *  session of a remote server. */
export function codexPane(p: HookPane): boolean {
  return p.kind === 'agent' && restOf(lastArg(p.spec.args)) !== null;
}

/** Can these hooks be put on a command line? `false` = the backend found no way to write this install's paths (or
 *  said something this module will not pass on). */
export function codexHooksUsable(info: CodexHooksInfo | null | undefined): info is CodexHooksInfo {
  return !!info && Array.isArray(info.commands) && info.commands.length > 0
    && Number.isInteger(info.timeout) && info.timeout >= 1 && info.timeout <= 600
    // TOML literal strings have no escapes: a command with a `'` or a control character cannot be written.
    && info.commands.every((c) => Array.isArray(c) && typeof c[0] === 'string' && typeof c[1] === 'string'
      && EVENT.test(c[0]) && c[1].length > 0 && c[1].length <= 1000 && !/['\u0000-\u001f\u007f]/.test(c[1]));
}

/** One `-c` value: the hook of an event as a TOML inline declaration. The text is the same in every pane and launch
 *  (Codex remembers its trust by the hash of the declaration), so nothing of the pane goes in it. */
export function codexHookOverride(event: string, command: string, timeout: number): string {
  return `hooks.${event}=[{hooks=[{type='command',command='${command}',timeout=${timeout}}]}]`;
}

/** One word of a Windows PowerShell 5.1 command line: single-quoted, with each `"` escaped for the program that gets
 *  it (5.1 does not do that itself). Measured byte-exact with a native exe, an npm `.cmd` shim and an npm `.ps1` shim. */
export function psWord(v: string): string {
  return `'${v.replace(/(\\*)"/g, '$1$1\\"').replace(/'/g, "''")}'`;
}

/**
 * Launch arguments with Orchestra's hooks: `& codex` becomes `& codex --no-daemon -c '…' -c '…' …` and whatever
 * followed stays where it was. The same arguments come back when the hooks do not apply (another program, a sign-in,
 * a remote session, hooks already given) or cannot be written.
 *
 * Codex asks the user to review hooks it has not seen ("Hooks need review"); that step is left alone. Only a launch
 * the user already runs without approvals or sandbox (`--yolo`) also skips it.
 */
export function withCodexHooks(args: readonly string[], info: CodexHooksInfo | null | undefined): string[] {
  const last = lastArg(args);
  const rest = restOf(last);
  if (rest === null || HOOKS_GIVEN.test(rest) || !codexHooksUsable(info)) return [...args];
  const words = [
    ...(NO_DAEMON.test(rest) ? [] : ['--no-daemon']),
    ...(USER_BYPASS.test(rest) && !TRUST_BYPASS.test(rest) ? ['--dangerously-bypass-hook-trust'] : []),
    ...info.commands.flatMap(([event, command]) => ['-c', psWord(codexHookOverride(event, command, info.timeout))]),
  ];
  const head = last.slice(0, last.length - rest.length);
  return [...args.slice(0, -1), `${head} ${words.join(' ')}${rest}`];
}

/** Whether new Codex panes get the hooks: the setting and what the backend said (the store's reactive state, read on
 *  every call so a view follows the switch at once). */
export interface CodexHooksNow { on: boolean; info: CodexHooksInfo | null }
let source: () => CodexHooksNow = () => ({ on: false, info: null });
export function codexHooksSource(get: () => CodexHooksNow): void {
  source = get;
}

/** A Codex pane that Orchestra launches with its hooks: the mode can be offered there. */
export function codexHookedPane(p: HookPane): boolean {
  const s = source();
  return s.on && codexHooksUsable(s.info) && codexPane(p);
}

/** Why a Codex pane does not have the mode: 'off' (the setting), 'unsupported' (this install's paths cannot be
 *  written for Codex's shells), or null (it has it, or it is not a Codex pane). */
export function codexHooksMissing(p: HookPane, now: CodexHooksNow = source()): 'off' | 'unsupported' | null {
  if (!codexPane(p)) return null;
  if (!now.on) return 'off';
  return codexHooksUsable(now.info) ? null : 'unsupported';
}

/** Menu of the mode's button in a Codex pane without the hooks: says where they are turned on, not "not available". */
export function codexOffMenu(why: 'off' | 'unsupported', openSettings: () => void): MenuItem[] {
  return [
    { id: 'codex-hooks', label: tk(`codexhooks.menu.${why}`), disabled: true },
    { id: 'settings', label: tk('codexhooks.menu.settings'), run: openSettings },
  ];
}

const camel = (s: string): string => s.replace(/-([a-z])/g, (_m, c: string) => c.toUpperCase());

/** The key of a finding's sentence: the state in camelCase, as the i18n check asks of every key (`no-cli` -> `…doctor.noCli`). */
export function codexDoctorKey(state: CodexDoctorState): string {
  return `codexhooks.doctor.${camel(state)}`;
}

/** The doctor's finding as a sentence (the key of its text and what goes in it). */
export function codexDoctorText(d: CodexDoctor): string {
  const state = CODEX_DOCTOR_STATES.includes(d.state) ? d.state : 'never-ran';
  return tk(`codexhooks.doctor.${camel(state)}`, { version: d.version ?? '?', checked: d.checkedVersion });
}
