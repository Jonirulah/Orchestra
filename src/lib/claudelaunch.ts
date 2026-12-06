// Claude Code launch options (Settings → Agents): folder trust, permission bypass and subagent caps.
// Pure module: tested with `node --test`.
//
// Everything is applied WHEN LAUNCHING (terminals.ts → `beforeSpawn` and `launchArgs` hooks), never baked into `pane.spec`: a restored or
// restarted pane takes the settings of that moment (turning off the bypass also removes it from saved panes), and `withResume`,
// `stripResume` and `freshAgentSpec` keep seeing the usual command.

import { type EnvRow, envMap } from './agentenv.ts';

/** Claude Code flag to start in "bypass permissions". */
export const BYPASS_FLAG = '--dangerously-skip-permissions';
/** Cap of concurrent subagents (Claude: integer ≥ 1; default 20 in 2.1.331). */
export const SUBAGENTS_CONCURRENT_ENV = 'CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS';
/** Cap of subagents per session. */
export const SUBAGENTS_SESSION_ENV = 'CLAUDE_CODE_MAX_SUBAGENTS_PER_SESSION';
export const SUBAGENT_ENVS = [SUBAGENTS_CONCURRENT_ENV, SUBAGENTS_SESSION_ENV] as const;
export type SubagentEnv = (typeof SUBAGENT_ENVS)[number];
/** Cap on what can be typed (Claude sets no ceiling; this only avoids absurd numbers). */
export const SUBAGENTS_MAX = 9999;

/** The command of a normal Claude pane (claudeSpec): `& claude …` as the last PowerShell argument. */
const CLAUDE_CMD = /^&\s*claude(?= |$)/;

interface LaunchPane { kind: string; spec: { args?: string[] } }

/** Is it a Claude Code pane launched with claudeSpec? (not Codex, opencode, shells or the MCP sign-in pane). */
export function isClaudeLaunch(p: LaunchPane): boolean {
  if (p.kind !== 'agent') return false;
  const args = p.spec.args ?? [];
  return CLAUDE_CMD.test(args[args.length - 1] ?? '');
}

/**
 * Adds `--dangerously-skip-permissions` to a Claude pane's command: after `& claude` and its `--resume <id>`/`--continue`, before
 * `--settings` and `--mcp-config` (variadic: it has to go last). Returns a new list; if it isn't Claude or already
 * has it, the same command.
 */
export function withBypass(args: readonly string[]): string[] {
  const last = args[args.length - 1] ?? '';
  if (!CLAUDE_CMD.test(last) || last.split(' ').includes(BYPASS_FLAG)) return [...args];
  const next = last.replace(/^(&\s*claude(?: --resume [0-9a-f-]{36}| --continue)?)(?= |$)/, `$1 ${BYPASS_FLAG}`);
  return [...args.slice(0, -1), next];
}

/** Arguments a pane is really launched with (the usual ones, plus the bypass if it's on and it's Claude). */
export function launchArgs(p: LaunchPane, args: readonly string[], opts: { bypass: boolean }): string[] {
  return opts.bypass && isClaudeLaunch(p) ? withBypass(args) : [...args];
}

// ---------- subagents: shortcut over the global variable list ----------

const norm = (k: string) => k.trim().toUpperCase();

/** Valid text for a cap: integer ≥ 1 (digits only, as Claude reads it). null = invalid. '' = no own cap. */
export function cleanSubagents(v: string): string | null {
  const s = v.trim();
  if (s === '') return '';
  if (!/^\d+$/.test(s)) return null;
  const n = Number(s);
  return n >= 1 && n <= SUBAGENTS_MAX ? String(n) : null;
}

/** Value applied now (the one in the global list) or '' if there is none. */
export function subagentsValue(rows: readonly EnvRow[], key: SubagentEnv): string {
  return envMap(rows)[key] ?? '';
}

/**
 * Sets (reusing any existing row) or removes (empty value: all rows with that name out) the cap. An invalid value
 * changes nothing. Returns a new list.
 */
export function setSubagents(rows: readonly EnvRow[], key: SubagentEnv, value: string): EnvRow[] {
  const v = cleanSubagents(value);
  if (v === null) return rows.map((r) => ({ ...r }));
  const is = (r: EnvRow) => norm(r.key) === key;
  if (v === '') return rows.filter((r) => !is(r)).map((r) => ({ ...r }));
  let done = false;
  const out: EnvRow[] = [];
  for (const r of rows) {
    if (!is(r)) { out.push({ ...r }); continue; }
    if (!done) { out.push({ key, value: v }); done = true; }
  }
  if (!done) out.push({ key, value: v });
  return out;
}
