// Codex and opencode on SSH hosts (plan F6.2): which of the server's conversations is a pane's own. Pure (node --test).
//
// Neither CLI lets Orchestra choose the id of a new conversation, so a pane starts without one (`agentSince` = when it did)
// and learns it from the server's list of the folder's conversations (`remote_agent_sessions`, remote_agents.rs): the newest
// one created since the pane started it (server clock corrected with the server's own time) that no other pane of that
// server holds. Its current id stays a candidate, so a newer conversation started in the same pane (`/new`) is followed.
// Ported from Whip (`core/codex.ts` `pickNewConversation`, `core/opencode.ts` `pickOpencodeSession`).
import type { RemoteAgentKind } from './remotelaunch.ts';
import { isAgentSession } from './remotelaunch.ts';

/** One conversation of the pane's folder on the server (remote_agents.rs `AgentSession`). Epoch ms, server clock. */
export interface AgentSession { id: string; created: number | null; updated: number | null }
export interface AgentListing { missingFolder: boolean; missingAgent: boolean; now: number | null; sessions: AgentSession[] }

/** How long before the pane's start a conversation may have been created and still be its own (clock steps, slow starts). */
export const START_SLACK_MS = 60_000;

const num = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) && v > 0 ? v : null);

/** The server's answer, checked again: valid ids of that agent, once each. */
export function cleanListing(agent: RemoteAgentKind, raw: unknown): AgentListing {
  const r = (raw && typeof raw === 'object' ? raw : {}) as Record<string, unknown>;
  const seen = new Set<string>();
  const sessions: AgentSession[] = [];
  for (const s of Array.isArray(r.sessions) ? r.sessions.slice(0, 100) : []) {
    const x = (s && typeof s === 'object' ? s : {}) as Record<string, unknown>;
    if (!isAgentSession(agent, x.id) || seen.has(x.id)) continue;
    seen.add(x.id);
    sessions.push({ id: x.id, created: num(x.created), updated: num(x.updated) });
  }
  return { missingFolder: r.missingFolder === true, missingAgent: r.missingAgent === true, now: num(r.now), sessions };
}

/**
 * The pane's own conversation in `listing` (asked at `askedAt` on this computer's clock), or null.
 * - `since`: when the pane started its conversation (this computer's clock), corrected by the server's clock skew;
 * - `current`: the id the pane holds now (always a candidate);
 * - `claimed`: ids other panes of that server hold (never taken).
 * The newest (last updated, then created) candidate wins.
 */
export function pickAgentSession(listing: Pick<AgentListing, 'sessions' | 'now'>, opts: { since: number | undefined; current?: string; askedAt: number; claimed: Iterable<string> }): string | null {
  const skew = listing.now !== null ? listing.now - opts.askedAt : 0;
  const start = opts.since !== undefined ? opts.since + skew - START_SLACK_MS : null;
  const taken = new Set(opts.claimed);
  let best: AgentSession | null = null;
  const key = (s: AgentSession) => [s.updated ?? s.created ?? 0, s.created ?? 0];
  for (const s of listing.sessions) {
    if (taken.has(s.id)) continue;
    const mine = s.id === opts.current;
    if (!mine && (start === null || s.created === null || s.created < start)) continue;
    if (!best) { best = s; continue; }
    const [a1, a2] = key(s), [b1, b2] = key(best);
    if (a1 > b1 || (a1 === b1 && a2 > b2)) best = s;
  }
  return best ? best.id : null;
}

/** The display name of an agent. */
export const agentName = (a: RemoteAgentKind): string => (a === 'codex' ? 'Codex' : 'opencode');
