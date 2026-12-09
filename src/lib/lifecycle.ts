// Claude panes that sleep and wake (plan F3): hibernation (the agent process is closed, the conversation kept), detaching a
// kept-alive session (it keeps running on the server), and moving a remote pane into tmux ("Make it live"). Pure module (no
// Svelte or Tauri), tested with node --test.

/** A pane without a process on purpose. `hibernated`: Claude was closed and a click resumes the same conversation.
 *  `detached`: a kept-alive pane let go of its tmux session, which keeps running on the server; a click reattaches. */
export type Sleep = 'hibernated' | 'detached';

export function cleanSleep(v: unknown): Sleep | undefined {
  return v === 'hibernated' || v === 'detached' ? v : undefined;
}

/** Minutes without output or input before an idle Claude pane hibernates by itself (0 = never). */
export const HIBERNATE_CHOICES: readonly number[] = [0, 5, 10, 15, 30, 60, 120];

/** How often the automatic hibernation looks at the panes. */
export const HIBERNATE_TICK_MS = 30_000;

/** What `shouldHibernate` needs to know about one pane, right now. */
export interface IdleFacts {
  /** Setting `hibernateMinutes` (0 = off). */
  minutes: number;
  /** A Claude pane (local Claude, or Claude on an SSH host). */
  claude: boolean;
  /** Kept alive in tmux: never hibernated (it is meant to run unattended; its moon detaches instead). */
  kept: boolean;
  /** The process runs (not starting, not exited) and the pane is not asleep already. */
  running: boolean;
  /** An account switch, a rotation or a new conversation is moving the pane. */
  locked: boolean;
  /** Claude's own word about itself: local = the agent scan's status, remote = OSC 7501. Undefined = it said nothing. */
  status: string | undefined;
  /** A local pane: the conversation Orchestra will resume is known (`lastSession`). A remote pane always knows its id. */
  knowsConversation: boolean;
  /** Text typed in the prompt and not sent. */
  draft: boolean;
  /** A process Claude started in the pane (a build, a dev server) is still using CPU: closing the pane would end it too. */
  childrenBusy?: boolean;
  /** Last output or input of the pane (ms); undefined = none since it was launched. */
  lastActivity: number | undefined;
  /** When the current process was launched (ms): a pane with no activity at all counts from there. */
  startedAt: number | undefined;
  now: number;
}

/**
 * Hibernate this pane now? Only a running Claude pane that is not kept alive, not being moved, with nothing typed, that
 * Claude itself reports as idle (never working, never waiting for an answer: the question would be lost; never on silence
 * alone: a remote pane without Claude status is not hibernated automatically), whose conversation is known, and with no
 * output and no input for the chosen minutes.
 */
export function shouldHibernate(f: IdleFacts): boolean {
  if (!(f.minutes > 0) || !f.claude || f.kept || !f.running || f.locked || f.draft || f.childrenBusy || !f.knowsConversation) return false;
  if (f.status !== 'idle') return false;
  const since = f.lastActivity ?? f.startedAt;
  if (since === undefined || !Number.isFinite(since)) return false;
  return f.now - since >= f.minutes * 60_000;
}

/** The moon button of a pane: what it does, or nothing. */
export type MoonAction = 'hibernate' | 'detach' | null;

export function moonAction(p: { claude: boolean; kept: boolean; sleeping: boolean; running: boolean }): MoonAction {
  if (!p.claude || p.sleeping || !p.running) return null;
  return p.kept ? 'detach' : 'hibernate';
}

/** "Make it live": a running (or hibernated) Claude pane on an SSH host that is not kept alive yet. */
export function canMakeLive(p: { remote: boolean; kept: boolean; sleep: Sleep | undefined; running: boolean; remoteClaude: boolean }): boolean {
  if (!p.remoteClaude || !p.remote || p.kept) return false;
  return p.running || p.sleep === 'hibernated';
}

/** After "Make it live", a launch that fails within this long (no tmux, an old one, the handshake) is rolled back. */
export const LIVE_TRIAL_MS = 60_000;
