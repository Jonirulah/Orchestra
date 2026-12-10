// The open sessions listed under each saved host in the sidebar: which panes run on that host and in what state. Pure
// module (no Svelte or Tauri): tested with node --test.

import type { SshLook } from './sshdrop.ts';

/** State of a host's pane, worst news first when several apply: an agent waiting beats anything about the connection. */
export type HostSessionState = 'waiting' | 'working' | 'done' | 'idle' | 'connecting' | 'down' | 'gaveup' | 'exited' | 'open' | 'hibernated' | 'detached';

export interface HostSessionRow {
  paneId: string;
  title: string;
  /** Name of the tab the pane is in. */
  tab: string;
  state: HostSessionState;
  /** Remote Claude kept alive in tmux on the server: closing it ends that session there. */
  kept: boolean;
}

export interface HostPaneLike {
  id: string;
  kind: string;
  ref?: string;
  title: string;
  parked?: boolean;
  remote?: { tmux?: string };
  /** Put to sleep on purpose (lifecycle.ts): shown as such, never as exited. */
  sleep?: 'hibernated' | 'detached';
}

export interface HostSessionDeps {
  /** Agent status of a pane (local or remote Claude: 'busy' | 'waiting' | 'idle'), undefined without an agent. */
  agentStatus(paneId: string): string | undefined;
  /** Connection look of an SSH pane (sshdrop.ts). */
  look(paneId: string): SshLook;
  /** The pane has written nothing yet (SSH still connecting). */
  silent(paneId: string): boolean;
  /** Its agent finished while the user was not looking (attention.ts). */
  unseen(paneId: string): boolean;
}

/**
 * State of one pane, first match wins: the connection when it is broken (gave up > down > exited), then the agent
 * (waiting > working > finished unseen > idle), then the connection again (connecting > open).
 */
export function hostSessionState(paneId: string, d: HostSessionDeps): HostSessionState {
  const look = d.look(paneId);
  if (look === 'gaveup') return 'gaveup';
  if (look === 'waiting' || look === 'retrying' || look === 'deciding') return 'down';
  if (look === 'exited') return 'exited';
  const st = d.agentStatus(paneId);
  if (st === 'waiting') return 'waiting';
  if (st === 'busy') return 'working';
  if (d.unseen(paneId)) return 'done';
  if (st === 'idle') return 'idle';
  return d.silent(paneId) ? 'connecting' : 'open';
}

/**
 * The SSH panes of each saved host, tab by tab, in one pass (by host id; ~/.ssh/config aliases, `cfg:<alias>`, and quick
 * connects are not saved hosts and get no rows). Hosts without open panes are left out.
 */
export function sessionsByHost(
  workspaces: readonly { name: string; panes: readonly HostPaneLike[] }[],
  hostIds: readonly string[],
  d: HostSessionDeps,
): Record<string, HostSessionRow[]> {
  const known = new Set(hostIds);
  const out: Record<string, HostSessionRow[]> = {};
  for (const w of workspaces) {
    for (const p of w.panes) {
      if (p.kind !== 'ssh' || !p.ref || !known.has(p.ref)) continue;
      (out[p.ref] ??= []).push({
        paneId: p.id, title: p.title, tab: w.name, state: p.sleep ?? hostSessionState(p.id, d),
        kept: !!p.remote?.tmux,
      });
    }
  }
  return out;
}

/** Panes open on a saved host, in every tab and in any state: running, hibernated, detached, held (never launched) or parked.
 *  The same panes `sessionsByHost` lists under the host's row. While there is any, the host can't be deleted (hostrow.ts
 *  `canDeleteHost`): its panes would lose their host, and a kept-alive tmux session (with a token in it) could no longer be
 *  ended on the server from Orchestra. */
export function hostPaneCount(workspaces: readonly { panes: readonly Pick<HostPaneLike, 'kind' | 'ref'>[] }[], hostId: string): number {
  let n = 0;
  for (const w of workspaces) for (const p of w.panes) if (p.kind === 'ssh' && p.ref === hostId) n++;
  return n;
}

/** The saved or closed tabs, each with only its panes on host `hostId` (for naming their kept-alive sessions when the host is
 *  deleted: savedws.ts `keptSessions`). */
export function hostPanesIn<W extends { panes: readonly { kind?: string; ref?: string }[] }>(tabs: readonly W[], hostId: string): W[] {
  return tabs.map((w) => ({ ...w, panes: w.panes.filter((p) => p.kind === 'ssh' && p.ref === hostId) }));
}

/** Colour of a state's dot, the same Orchestra uses elsewhere: waiting and gave up = red (--bad), down = amber (--warn),
 *  working = accent (as a busy agent), finished unseen = green (--ok), connecting = blue (--info), the rest grey. */
export function stateTone(s: HostSessionState): 'bad' | 'warn' | 'accent' | 'ok' | 'info' | 'muted' {
  if (s === 'waiting' || s === 'gaveup') return 'bad';
  if (s === 'down') return 'warn';
  if (s === 'working') return 'accent';
  if (s === 'done') return 'ok';
  if (s === 'connecting') return 'info';
  return 'muted';
}

/**
 * Close button of a row: a kept-alive session always asks for a second click (closing it ends the tmux session on the
 * server), any other one only with «confirm on close». An exited pane closes at once (nothing to lose).
 */
export function closeNeedsSecondClick(row: Pick<HostSessionRow, 'kept' | 'state'>, confirmClose: boolean): boolean {
  if (row.kept) return true;
  if (row.state === 'exited') return false;
  return confirmClose;
}
