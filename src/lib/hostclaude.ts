// Which account "Open Claude here" (and a click on a host) uses on a saved SSH host. Pure module (tested with node --test).
//
// A host can name its default: a tag or one account (`Host.claudeAccount`; absent = automatic, the global account policy).
// Whatever the target, the account is always chosen among the accounts that hold a token (`tokenAccounts`): a default, a tag or
// a saved state can only narrow that set, never add to it. The token itself never reaches this module.
import { chooseForTag } from './acctags.ts';
import type { AccountTag } from './acctags.ts';
import { pickAccount } from './policy.ts';
import type { AccountPolicy, Quota } from './policy.ts';
import { withLimitNotice } from './autorotate.ts';
import type { RemoteAccount } from './sshonly.ts';
import { SERVER_LOGIN } from './remotelaunch.ts';
import type { HostClaude } from './remotelaunch.ts';
export { cleanHostClaude } from './remotelaunch.ts';
export type { HostClaude } from './remotelaunch.ts';


/** What a launch asks for: the host's default, automatic, a tag, an account, or the server's own login (no token). */
export type ClaudeTarget = { kind: 'auto' } | { kind: 'tag'; id: string } | { kind: 'account'; id: string } | { kind: 'server' };


/** Does a plain click (or Enter in the palette) on a saved host open Claude there? Only with remote Claude on, the click
 *  setting on and at least one account holding a token; Shift (or "Connect (shell)") always opens the shell. Otherwise
 *  nothing changes: a click is the shell, as before. */
export function clickOpensClaude(s: { remoteClaude: boolean; hostClickClaude: boolean }, tokenCount: number, shift = false, serverDefault = false): boolean {
  return s.remoteClaude && s.hostClickClaude && (tokenCount > 0 || serverDefault) && !shift;
}

/** The launch target a host's default stands for. */
export function targetOf(d: HostClaude | undefined): ClaudeTarget {
  if (!d) return { kind: 'auto' };
  if ('server' in d) return { kind: 'server' };
  return 'tag' in d ? { kind: 'tag', id: d.tag } : { kind: 'account', id: d.account };
}

/** A default that names a tag or an account that no longer exists is dropped (the host goes back to automatic). */
export function pruneHostClaude(d: HostClaude | undefined, tagIds: ReadonlySet<string>, accountIds: ReadonlySet<string>): HostClaude | undefined {
  if (!d) return undefined;
  if ('server' in d) return d;
  if ('tag' in d) return tagIds.has(d.tag) ? d : undefined;
  return accountIds.has(d.account) ? d : undefined;
}

export interface ResolveCtx {
  /** Accounts that hold a token (`tokenAccounts`): the only ones a remote pane can use. */
  tokenAccounts: readonly RemoteAccount[];
  tags: readonly AccountTag[];
  quota: Readonly<Record<string, Quota | undefined>>;
  /** Limit notices seen (account id -> epoch s). */
  limitedUntil: Readonly<Record<string, number>>;
  policy: AccountPolicy;
  /** The automatic choice's own pointer for remote panes (`lastRemoteAccountId`). */
  lastRemote: string | undefined;
  now: number;
}

export type Resolved =
  | { ok: true; accountId: string; tagId?: string; reason?: string }
  /** `noToken`: no account with a token (or the named one has none). `tagEmpty`: the tag has no member with a token.
   *  `tagGone`: the tag no longer exists. `manual`: automatic was asked for but the policy is manual (the caller asks). */
  | { ok: false; error: 'noToken' | 'tagEmpty' | 'tagGone' | 'manual'; tag?: string };

/**
 * The account a remote Claude pane opens with. Candidates are only `tokenAccounts`, with their quota marked by any limit notice
 * seen. A tag picks among its members that hold a token with its own queue and policy; automatic uses the global policy (with
 * `manual` it returns `manual` unless there is exactly one account to choose); an account must hold a token.
 */
export function resolveRemote(target: ClaudeTarget, c: ResolveCtx): Resolved {
  // The server's own login needs no token: only an explicit choice (a menu entry or the host's default) gets it, never the
  // policy, a tag or a rotation.
  if (target.kind === 'server') return { ok: true, accountId: SERVER_LOGIN };
  if (!c.tokenAccounts.length) return { ok: false, error: 'noToken' };
  const cands = c.tokenAccounts.map((acc) => ({ acc, loggedIn: true, quota: withLimitNotice(c.quota[acc.id], c.limitedUntil[acc.id], c.now) }));
  if (target.kind === 'account') {
    return c.tokenAccounts.some((a) => a.id === target.id) ? { ok: true, accountId: target.id } : { ok: false, error: 'noToken' };
  }
  if (target.kind === 'tag') {
    const tag = c.tags.find((x) => x.id === target.id);
    if (!tag) return { ok: false, error: 'tagGone' };
    const pick = chooseForTag(tag, cands, c.now);
    if (!pick) return { ok: false, error: 'tagEmpty', tag: tag.name };
    return { ok: true, accountId: pick.acc.id, tagId: tag.id, reason: pick.reason };
  }
  if (c.policy === 'manual') {
    return c.tokenAccounts.length === 1 ? { ok: true, accountId: c.tokenAccounts[0].id } : { ok: false, error: 'manual' };
  }
  const pick = pickAccount(c.policy, cands, c.lastRemote, c.now);
  return pick ? { ok: true, accountId: pick.acc.id, reason: pick.reason } : { ok: false, error: 'noToken' };
}
