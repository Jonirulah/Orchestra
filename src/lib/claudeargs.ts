// Extra `claude` arguments of a Claude pane on an SSH host ("Open Claude here…" and the host's defaults): the text the user
// types ("--dangerously-skip-permissions --model opus") to a list and back. Pure module, tested with node --test.
//
// The rule that counts is Rust's (`remote_launch::validate_claude_args`): the arguments end up inside the remote `sh -c`
// script, so they are checked again there and a launch with a bad one is refused. This copy only tells the user before.
import { BYPASS_FLAG } from './claudelaunch.ts';

export { BYPASS_FLAG };

export const CLAUDE_ARGS_LIMITS = { count: 32, length: 200 } as const;

/** Flags Orchestra manages (the conversation, the mode, where Claude runs) or that would take the pane out of an interactive
 *  Claude: compared on the part before `=`. Same list as Rust's `RESERVED_CLAUDE_FLAGS`. */
export const RESERVED_CLAUDE_FLAGS: readonly string[] = [
  '--', '--resume', '-r', '--continue', '-c', '--session-id', '--fork-session', '--print', '-p', '--output-format', '--input-format',
  '--settings', '--help', '-h', '--version', '-v', '--worktree', '-w', '--tmux', '--bg', '--background', '--cloud', '--teleport',
  '--remote-control', '--from-pr', '--desktop', '--environment', '--bare', '--no-session-persistence', '--remote', '--sdk-url',
];

/** Letters, digits and `. _ , : / = @ + -` only: nothing a shell reads inside double quotes, no spaces, no globs. */
const ALLOWED = /^[A-Za-z0-9._,:/=@+-]+$/;

export type ArgsIssue = { kind: 'tooMany' } | { kind: 'tooLong'; arg: string } | { kind: 'chars'; arg: string } | { kind: 'reserved'; arg: string }
  | { kind: 'short'; arg: string } | { kind: 'bare'; arg: string };

/** Problem of one argument, or null. Every argument is a flag, its value after `=` (`--model=opus`): a bare word would be a
 *  `claude` subcommand (`update`, `mcp`) or a prompt sent again on every restart. A single-dash argument must be exactly one
 *  flag (`-d`): no `-pc` group and no `-rID`. */
export function argIssue(a: string): ArgsIssue | null {
  if (a.length > CLAUDE_ARGS_LIMITS.length) return { kind: 'tooLong', arg: a };
  if (!ALLOWED.test(a)) return { kind: 'chars', arg: a };
  if (!a.startsWith('-')) return { kind: 'bare', arg: a };
  const flag = a.split('=')[0];
  if (RESERVED_CLAUDE_FLAGS.includes(flag)) return { kind: 'reserved', arg: flag };
  if (a.startsWith('-') && !a.startsWith('--') && a.length !== 2) return { kind: 'short', arg: a };
  return null;
}

/** Splits on whitespace and checks every argument. */
export function parseClaudeArgs(text: string): { args: string[]; issue: ArgsIssue | null } {
  const args = text.split(/\s+/u).filter(Boolean);
  if (args.length > CLAUDE_ARGS_LIMITS.count) return { args, issue: { kind: 'tooMany' } };
  for (const a of args) {
    const issue = argIssue(a);
    if (issue) return { args, issue };
  }
  return { args, issue: null };
}

/** Saved or imported value -> a valid list, or undefined (none). Anything invalid drops the whole list. */
export function cleanClaudeArgs(v: unknown): string[] | undefined {
  if (!Array.isArray(v) || !v.length || v.length > CLAUDE_ARGS_LIMITS.count) return undefined;
  if (!v.every((a) => typeof a === 'string' && argIssue(a) === null)) return undefined;
  return [...v] as string[];
}

export const argsText = (args: readonly string[] | undefined): string => (args ?? []).join(' ');

export const hasFlag = (text: string, flag: string): boolean => text.split(/\s+/u).includes(flag);

/** Adds or removes a flag without a value, keeping the rest of the text. */
export function toggleFlag(text: string, flag: string, on: boolean): string {
  const rest = text.split(/\s+/u).filter((a) => a && a !== flag);
  return (on ? [flag, ...rest] : rest).join(' ');
}
