// Account switch and rotation on usage limit for Claude on SSH hosts (remote panes). Pure module (no Svelte or Tauri), tested
// with node --test. The store wires it (store.svelte.ts `switchRemote`, `remoteLimitCheck`).
//
// A remote pane has no local process to scan. Its limit trigger (autorotate.ts) runs when the pane's output settles and on
// each agent scan, and it reads Claude's own status from the host (OSC 7501, the host's *Claude status* option), the remote
// counterpart of the local session file: Claude saying it is idle (with the output settled) is what makes a pane ready
// and what lets it act. (Not its session id: that only comes with the server status line, a separate opt-in.)
// Which conversation it resumes does not depend on the account: the transcript lives on the server, in the server user's
// `~/.claude/projects`, whatever token Claude runs with.
import type { Host, Pane } from './model.ts';
import type { AgentInfo } from './backend.ts';

type AgentStatus = AgentInfo['status'];

/** Output quiet this long (ms) after a chunk = time to look at the pane again (its spinner redraws while it works). */
export const SETTLE_MS = 1500;

/** A remote Claude pane (it has `remote`). */
export const isRemoteClaude = (p: Pick<Pane, 'kind' | 'remote'>): boolean => p.kind === 'ssh' && !!p.remote;

/**
 * The panes an account change of `pane` moves: the pane itself and, when its host shares one account (`claudeShared`), every
 * remote Claude pane of that host (any tab), the pane first. Shells, other hosts and local panes never.
 */
export function panesToMove<P extends Pick<Pane, 'id' | 'kind' | 'ref' | 'remote'>>(all: readonly P[], pane: P, shared: boolean): P[] {
  if (!shared || !pane.ref) return [pane];
  return [pane, ...all.filter((p) => p.id !== pane.id && p.ref === pane.ref && isRemoteClaude(p))];
}

/**
 * The account a new remote Claude pane takes on a host whose panes share one: the CHOSEN account (`accountId`, never the
 * host-reported `liveAccountId`) of its first remote Claude pane that can still launch, with that pane's tag. undefined = none
 * open (choose as usual).
 */
export function sharedAccount<P extends Pick<Pane, 'kind' | 'ref' | 'remote' | 'tagId'>>(
  all: readonly P[], hostId: string, launchable: (id: string) => boolean,
): { accountId: string; tagId?: string } | undefined {
  const p = all.find((x) => x.ref === hostId && isRemoteClaude(x) && launchable(x.remote!.accountId));
  return p ? { accountId: p.remote!.accountId, ...(p.tagId ? { tagId: p.tagId } : {}) } : undefined;
}

/** What the busy check needs of a pane: Claude's status from the host when it reports one, ms since its last output, and
 *  whether the prompt has unsent text. */
export interface BusyInput { status?: AgentStatus; quietMs: number; draft: boolean }

/** Relaunching cuts what the pane is doing: Claude working or waiting for an answer, output still flowing, or a draft. */
export function remoteBusy(b: BusyInput): boolean {
  return b.status === 'busy' || b.status === 'waiting' || b.quietMs < SETTLE_MS || b.draft;
}

/** Idle for the limit trigger: the host REPORTS Claude idle (no report = never idle: silence alone may be a stalled network)
 *  and the output has settled. */
export function remoteIdle(status: AgentStatus | undefined, quietMs: number): boolean {
  return status === 'idle' && quietMs >= SETTLE_MS;
}

/** Where a remote pane rotates on a usage limit. */
export type RotateScope = { kind: 'tag'; tagId: string } | { kind: 'policy' } | { kind: 'pinned' };

/**
 * Remote rotation only moves among the accounts the user pointed at that host: a pane opened with a tag rotates inside it; an
 * untagged pane follows its host's *Claude accounts* default (a tag: inside that tag; one account: it never rotates; automatic:
 * the account policy among the accounts that hold a token).
 */
export function rotateScope(tagId: string | undefined, hostDefault: Host['claudeAccount']): RotateScope {
  if (tagId) return { kind: 'tag', tagId };
  if (hostDefault && 'tag' in hostDefault) return { kind: 'tag', tagId: hostDefault.tag };
  if (hostDefault && 'account' in hostDefault) return { kind: 'pinned' };
  return { kind: 'policy' };
}

/** What an account change does to one pane: `relaunch` it now (mounted and running; kept alive: a fresh tmux session), `end`
 *  its kept-alive session on the server (not running or not mounted: that session holds the old token) and change the account,
 *  or only change the `account` (the next launch uses it). Never relaunches a pane that is not running: an exited or dropped
 *  pane (the user's `/exit`, a lost connection) is not brought back by someone else's switch. */
export type MoveStep = 'relaunch' | 'end' | 'account';
export function moveStep(p: { mounted: boolean; running: boolean; kept: boolean }): MoveStep {
  if (p.mounted && p.running) return 'relaunch';
  return p.kept ? 'end' : 'account';
}
