// A Claude pane on an SSH host follows what Claude says about itself in its status line (OSC 7502, remoteclaude.ts): after
// `/clear`, `/resume` or `/rename` the conversation id, its folder and its name change, and the pane must remember the new
// ones so a reconnection, a restart or reopening Orchestra resume the conversation the user is in. Pure, tested with node --test.
//
// The status line comes from the host, so everything here is checked: only a valid id that no other open pane of that host
// holds, and that the pane did not just leave ("Restart with a new conversation" retires the old id); its folder only when it
// is a folder the remote script accepts; the name only as display text (cleaned, capped). It never chooses an account or a
// host: at worst a forged report makes the pane resume another conversation of the same server user on that same server.
import { cleanPaneName, isRemoteSessionId, validRemoteDir } from './remotelaunch.ts';
import type { RemoteClaudePane } from './remotelaunch.ts';

export interface BarFacts { sessionId: string | null; sessionName: string | null; cwd: string | null; projectDir: string | null }

export interface FollowCtx {
  /** The last name this pane's Claude reported (in memory): '' = an unnamed conversation, undefined = no report yet. */
  lastName: string | undefined;
  /** Conversation ids of the other remote panes of the same host (open, parked or not). */
  openElsewhere: ReadonlySet<string>;
  /** Ids this pane left on purpose (a new conversation): a late report of the old process never brings one back. */
  retired: ReadonlySet<string>;
}

export interface FollowPatch {
  sessionId?: string;
  cwd?: string;
  /** The pane's new name; '' = drop it (the conversation it came from was left for an unnamed one). */
  name?: string;
  /** The name to remember as `lastName` (it changed; '' = unnamed). */
  seenName?: string;
}

/**
 * What the pane takes from a status line. The id is adopted with its folder (`project_dir`, else the current one): a
 * `/resume` into a conversation of another folder resumes there next time. With a folder the script would refuse (relative,
 * or with quotes, `$`…) the id is not adopted either: it would be resumed in the wrong folder. With no folder at all, only the
 * id. The name is followed when it changes while the pane runs, or when the pane has none (a name given in "Open Claude
 * here…" stays until a `/rename`).
 */
export function followBar(r: RemoteClaudePane, bar: BarFacts, ctx: FollowCtx): FollowPatch {
  const out: FollowPatch = {};
  const id = bar.sessionId;
  if (id && isRemoteSessionId(id) && id !== r.sessionId && !ctx.openElsewhere.has(id) && !ctx.retired.has(id)) {
    const dir = bar.projectDir ?? bar.cwd;
    if (dir === null) out.sessionId = id;
    else if (dir.startsWith('/') && validRemoteDir(dir)) {
      out.sessionId = id;
      if (dir !== r.cwd) out.cwd = dir;
    }
  }
  const name = cleanPaneName(bar.sessionName) ?? '';
  if (name !== ctx.lastName) {
    out.seenName = name;
    if (name) {
      // A change while the pane runs (`/rename`, or moving to a named conversation), or a pane with no name yet.
      if ((ctx.lastName !== undefined || !r.name) && name !== r.name) out.name = name;
    } else if (ctx.lastName && r.name === ctx.lastName) {
      // The name came from Claude and the pane is now in an unnamed conversation (`/clear`, `/resume`): it goes. A name given
      // in "Open Claude here…" (never reported by Claude) stays.
      out.name = '';
    }
  }
  return out;
}

/**
 * "Restart with a new conversation" asks first (a second click) when it would cut Claude's work: the pane runs and Claude is
 * busy. A remote pane whose Claude has said nothing about itself (its host has no *Claude status*) may be working too: it asks.
 */
export function asksBeforeNew(c: { running: boolean; status: string | undefined | null; remote: boolean }): boolean {
  if (!c.running) return false;
  if (c.status === 'busy') return true;
  return c.remote && !c.status;
}
