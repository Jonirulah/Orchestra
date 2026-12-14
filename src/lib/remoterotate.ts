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

/** A remote Claude pane (it has `remote`, and is not a Codex or opencode one: those have no account to share or switch). */
export const isRemoteClaude = (p: Pick<Pane, 'kind' | 'remote'>): boolean => p.kind === 'ssh' && !!p.remote && !p.remote.agent;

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

/** Where an automatic rotation of a group of panes (a pane and, on a host that shares one account, its host-mates) may go.
 *  `allowed`: the only accounts it may pick (null = any the account policy offers); refused: `pinned` (a pane's host default is
 *  one account), `noTag` (a pane's tag no longer exists), `disjoint` (no account is in every pane's scope). */
export type GroupScope = { ok: true; allowed: string[] | null } | { ok: false; why: 'pinned' | 'noTag' | 'disjoint' };

/**
 * The accounts EVERY pane of the group may move to (owner decision D2): each pane's own scope (`rotateScope`: its tag, or its
 * host's default), intersected. A shared host moves all its panes together, so one pane's tag must never take another pane
 * outside its own tag. Panes whose scope is the account policy add no limit; with no tag at all, `allowed` is null.
 */
export function groupScope(tagIds: readonly (string | undefined)[], hostDefault: Host['claudeAccount'], tagAccounts: (tagId: string) => readonly string[] | undefined): GroupScope {
  let allowed: string[] | null = null;
  for (const tagId of tagIds) {
    const s = rotateScope(tagId, hostDefault);
    if (s.kind === 'pinned') return { ok: false, why: 'pinned' };
    if (s.kind === 'policy') continue;
    const members = tagAccounts(s.tagId);
    if (!members) return { ok: false, why: 'noTag' };
    allowed = allowed === null ? [...members] : allowed.filter((id) => members.includes(id));
  }
  if (allowed !== null && !allowed.length) return { ok: false, why: 'disjoint' };
  return { ok: true, allowed };
}

/** Does the group's scope let it move to `accountId`? */
export function scopeAllows(scope: GroupScope, accountId: string): boolean {
  return scope.ok && (scope.allowed === null || scope.allowed.includes(accountId));
}

/** What a rotation records of a pane when it decides: how many prompts were sent in it (Enter, or a command Orchestra typed)
 *  and when its current process started. */
export interface TurnMark { submits: number; startedAt: number | undefined }

/** Nothing new since the decision: no prompt sent and the same process. A pane that got a new prompt meanwhile (its draft is
 *  already empty again) or was relaunched is never replaced by that decision. */
export function sameTurn(then: TurnMark, now: TurnMark): boolean {
  return then.submits === now.submits && then.startedAt === now.startedAt;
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

// ---------- kept-alive (tmux) panes (plan F1.5b) ----------
//
// Inside tmux there is no OSC 7501 (tmux drops an OSC it doesn't know, so Claude's status probe is never answered) and the
// screen is tmux's alternate screen (the row of a prompt can't be told from a redraw), so the trigger of plain remote panes
// can't run there. What does cross tmux: the terminal title Claude sets (`set-titles`; its first glyph spins ◐◑◒◓ while it
// works and is ✳ when it waits for you) and Orchestra's status line (OSC 7502, wrapped in DCS passthrough), whose
// `rate_limits` say how much of the account's windows is used. A kept-alive pane rotates only after this sequence, each
// step newer than the one before: the user sends a prompt (Enter), Claude works (spinning title), Claude stops (✳), and a
// status line arrives with a window at `KEPT_LIMIT_PCT` or more. The store then reads the pane's screen on the server (tmux
// `capture-pane`, no terminal) and acts only if a usage-limit notice is there (autorotate.ts), which also gives the reset time.

/** A status-line window at or above this (percent) after a turn makes Orchestra look for the limit notice. */
export const KEPT_LIMIT_PCT = 99;

/** What Claude's terminal title says (its first glyph): working, idle (waiting for you), or unknown (no glyph it knows). */
export function titleGlyphState(title: string | undefined): 'working' | 'idle' | null {
  const first = Array.from((title ?? '').trim())[0] ?? '';
  if (first !== '' && '◐◑◒◓'.includes(first)) return 'working';
  if (first === '✳') return 'idle';
  return null;
}

/** The trigger state of one kept-alive pane. In memory only; a new launch starts it over. */
export interface KeptWatch {
  /** When the user last sent a prompt (ms), or null: nothing armed. */
  armedAt: number | null;
  /** The title spun (Claude worked) after that prompt. */
  working: boolean;
  /** When it first spun after that prompt (ms): status lines from then on carry this turn's numbers. */
  workingAt: number | null;
  /** When the title went back to ✳ after working (ms): the turn ended. */
  endedAt: number | null;
}

export const keptWatchFresh = (): KeptWatch => ({ armedAt: null, working: false, workingAt: null, endedAt: null });

/** The user sent a prompt: armed again, from scratch. */
export function keptSubmit(now: number): KeptWatch {
  return { armedAt: now, working: false, workingAt: null, endedAt: null };
}

/** A title arrived. Unknown titles change nothing (never taken as idle). */
export function keptTitle(w: KeptWatch, glyph: 'working' | 'idle' | null, now: number): KeptWatch {
  if (w.armedAt === null || glyph === null) return w;
  if (glyph === 'working') return { ...w, working: true, workingAt: w.workingAt ?? now, endedAt: null };
  return w.working && w.endedAt === null ? { ...w, endedAt: now } : w;
}

/** The highest window a status line reports, or null when it reports none. */
export function barPeak(bar: { fiveHour: { used: number } | null; sevenDay: { used: number } | null }): number | null {
  const v = [bar.fiveHour?.used, bar.sevenDay?.used].filter((x): x is number => typeof x === 'number' && Number.isFinite(x));
  return v.length ? Math.max(...v) : null;
}

/**
 * Look for the limit notice now? Only after the whole sequence (armed, worked, stopped), for a status line of this turn (it
 * arrived once Claude was working after the prompt, `barAt`: never the numbers of an earlier turn) that reports a window at
 * `KEPT_LIMIT_PCT` or more, with the title still idle, the output settled and nothing typed.
 */
export function keptShouldCheck(w: KeptWatch, f: { barAt: number; peak: number | null; glyph: 'working' | 'idle' | null; quietMs: number; draft: boolean }): boolean {
  if (w.armedAt === null || !w.working || w.workingAt === null || w.endedAt === null) return false;
  if (f.barAt < w.workingAt || f.peak === null || f.peak < KEPT_LIMIT_PCT) return false;
  return f.glyph === 'idle' && f.quietMs >= SETTLE_MS && !f.draft;
}

/** What only waiting can fix: the title is idle again and nothing is typed, but the output hasn't settled yet. */
export function keptWaitMore(w: KeptWatch, f: { glyph: 'working' | 'idle' | null; quietMs: number; draft: boolean }): boolean {
  return w.endedAt !== null && f.glyph === 'idle' && !f.draft && f.quietMs < SETTLE_MS;
}

/** A kept-alive host-mate lets a rotation relaunch it only when it is attached, running and its title says idle with the
 *  output settled. A detached one (its Claude keeps running unseen) or one that is not running never does: the relaunch would
 *  end its session. */
export function keptMateIdle(p: { sleeping: boolean; running: boolean; glyph: 'working' | 'idle' | null; quietMs: number }): boolean {
  return !p.sleeping && p.running && p.glyph === 'idle' && p.quietMs >= SETTLE_MS;
}
