// Kept-alive (tmux) sessions Orchestra tried to end on a server and could not confirm gone (plan PR-0.14, owner decision D4).
// Pure module (no Svelte or Tauri), tested with node --test.
//
// Closing a kept-alive pane, starting a new conversation in it, removing its account or "Make it live" rolling back all end
// the pane's tmux session on the server over one `ssh` (remote_launch.rs `end_command`). When that fails (the server can't be
// reached, tmux can't say, the session is still there), the pane still closes or moves on locally, but the session may keep
// running with its account's token. It is recorded here (host, destination, session name: never a token) and listed in that
// host's "Kept-alive sessions…" dialog, where it can be ended again or forgotten. Only an ended or absent answer for that
// session drops it (a listing can't: the list command hides tmux errors, so a session it doesn't show may still run).
// Saved in `state.json` (`unresolvedKept`).
import { isTmuxName } from './tmuxaccount.ts';

/** What ending a kept-alive session came to (Rust `EndOutcome`). */
export type EndOutcome = 'ended' | 'absent' | 'failed' | 'unreachable';

/** Gone for sure: tmux ended it, or it was not there. Anything else may still be running. */
export const endedOk = (o: EndOutcome | undefined): boolean => o === 'ended' || o === 'absent';

/** Rust's answer, checked (an unknown value counts as a failure: never as ended). */
export function cleanOutcome(v: unknown): EndOutcome {
  return v === 'ended' || v === 'absent' || v === 'unreachable' ? v : 'failed';
}

/** One session that may still be running on a server. */
export interface UnresolvedKept {
  /** The saved host it was ended through. */
  hostId: string;
  /** The host's destination (`user@host:port`) then: a host edited to point elsewhere is not retried there. */
  dest: string;
  /** The tmux session name (`orch-` + 8). */
  name: string;
  /** The pane's title then (display only). */
  title: string;
  /** When the end failed (ms). */
  at: number;
  /** `unreachable` = ssh failed (nothing is known); `failed` = the server answered but the session may still be there. */
  why: 'failed' | 'unreachable';
}

/** At most this many are kept (the oldest go first). */
export const UNRESOLVED_MAX = 50;

const str = (v: unknown, max: number): string | undefined => (typeof v === 'string' && v.length > 0 && v.length <= max ? v : undefined);

/** The saved list, validated: anything malformed is dropped, one entry per host and session (the newest), at most `UNRESOLVED_MAX`. */
export function normalizeUnresolved(raw: unknown): UnresolvedKept[] {
  if (!Array.isArray(raw)) return [];
  let out: UnresolvedKept[] = [];
  for (const x of raw) {
    if (!x || typeof x !== 'object') continue;
    const r = x as Record<string, unknown>;
    const hostId = str(r.hostId, 200), dest = str(r.dest, 600), title = typeof r.title === 'string' ? r.title.slice(0, 200) : '';
    const at = typeof r.at === 'number' && Number.isFinite(r.at) && r.at > 0 ? r.at : undefined;
    if (!hostId || !dest || !isTmuxName(r.name) || at === undefined) continue;
    out = addUnresolved(out, { hostId, dest, name: r.name, title, at, why: r.why === 'unreachable' ? 'unreachable' : 'failed' });
  }
  return out;
}

const same = (a: Pick<UnresolvedKept, 'hostId' | 'name'>, b: Pick<UnresolvedKept, 'hostId' | 'name'>): boolean => a.hostId === b.hostId && a.name === b.name;

/** Adds (or refreshes) one entry; the list stays sorted oldest first and capped. */
export function addUnresolved(list: readonly UnresolvedKept[], e: UnresolvedKept): UnresolvedKept[] {
  if (!isTmuxName(e.name)) return [...list];
  const out = [...list.filter((x) => !same(x, e)), e].sort((a, b) => a.at - b.at);
  return out.slice(Math.max(0, out.length - UNRESOLVED_MAX));
}

/** Without that host's session (ended, or forgotten by the user). */
export function removeUnresolved(list: readonly UnresolvedKept[], hostId: string, name: string): UnresolvedKept[] {
  return list.filter((x) => !same(x, { hostId, name }));
}

/** A host's entries (its dialog lists them). */
export function unresolvedOf(list: readonly UnresolvedKept[], hostId: string): UnresolvedKept[] {
  return list.filter((x) => x.hostId === hostId);
}

/** Entries of hosts that no longer exist go (nothing could retry them). */
export function pruneHosts(list: readonly UnresolvedKept[], hostIds: readonly string[]): UnresolvedKept[] {
  const ids = new Set(hostIds);
  return list.filter((x) => ids.has(x.hostId));
}
