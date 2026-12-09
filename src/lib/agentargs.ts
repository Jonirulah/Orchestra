// Extra arguments of a remote Codex or opencode pane (plan F6.2). Pure module (node --test). The same allowlist as Claude's
// (claudeargs.ts): at most 32 flags of safe characters, a value after `=`, a single-dash flag on its own; with each agent's own
// reserved flags. Rust checks them again at every launch (`remote_agents::validate_agent_args`, same lists).
import type { ArgsIssue } from './claudeargs.ts';
import type { RemoteAgentKind } from './remotelaunch.ts';

const ALLOWED = /^[A-Za-z0-9._,:/=@+-]+$/;
const MAX = { count: 32, length: 200 } as const;

/** Flags Orchestra manages (the conversation, the folder, a server or another mode) or that change what runs (a config or a
 *  profile can name commands). Same lists as Rust's `CODEX_RESERVED` / `OPENCODE_RESERVED`. */
export const RESERVED_AGENT_FLAGS: Record<RemoteAgentKind, readonly string[]> = {
  codex: ['--', '--help', '-h', '--version', '-V', 'resume', '--last', '--all', '--no-daemon', '-C', '--cd', '--remote', '-c', '--config',
    '-p', '--profile', '--oss', '--local-provider', '-i', '--image', '--add-dir'],
  opencode: ['--', '--help', '-h', '--version', '-v', '-c', '--continue', '-s', '--session', '--fork', '--prompt', '--port', '--hostname',
    '--mdns', '--mdns-domain', '--cors', '--print-logs', '--log-level'],
};

/** The flag that runs the agent without approvals or sandbox (shown as a checkbox, and named by the restore prompt). */
export const AGENT_BYPASS_FLAG: Record<RemoteAgentKind, string | null> = {
  codex: '--dangerously-bypass-approvals-and-sandbox',
  opencode: null,
};

export function agentArgIssue(agent: RemoteAgentKind, a: string): ArgsIssue | null {
  if (a.length > MAX.length) return { kind: 'tooLong', arg: a };
  if (!ALLOWED.test(a)) return { kind: 'chars', arg: a };
  if (!a.startsWith('-')) return { kind: 'bare', arg: a };
  const flag = a.split('=')[0];
  if (RESERVED_AGENT_FLAGS[agent].includes(flag)) return { kind: 'reserved', arg: flag };
  if (!a.startsWith('--') && a.length !== 2) return { kind: 'short', arg: a };
  return null;
}

/** Splits on whitespace and checks every argument. */
export function parseAgentArgs(agent: RemoteAgentKind, text: string): { args: string[]; issue: ArgsIssue | null } {
  const args = text.split(/\s+/u).filter(Boolean);
  if (args.length > MAX.count) return { args, issue: { kind: 'tooMany' } };
  for (const a of args) {
    const issue = agentArgIssue(agent, a);
    if (issue) return { args, issue };
  }
  return { args, issue: null };
}

/** Saved or imported value -> a valid list, or undefined (none). Anything invalid drops the whole list. */
export function cleanAgentArgs(agent: RemoteAgentKind, v: unknown): string[] | undefined {
  if (!Array.isArray(v) || !v.length || v.length > MAX.count) return undefined;
  if (!v.every((a) => typeof a === 'string' && agentArgIssue(agent, a) === null)) return undefined;
  return [...v] as string[];
}
