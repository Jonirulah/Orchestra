// What a saved host was granted for ONE destination: its saved password / key passphrase (vault entries `host:<id>:*`) and
// its MCP agent access. When the destination changes, those grants are dropped. Pure module: tested with `node --test`.
//
// Why both secrets: the askpass helper answers any prompt that mentions "password" or "passphrase" (vault.rs
// `prompt_matches`), and a server can show such a prompt itself (keyboard-interactive). So a secret saved for one server must
// not be sent to another one, even a key passphrase. See docs/SECURITY.md ("Changing a host's destination").

import { activeSecretKey, hostSecretKey } from './model.ts';
import type { AgentAccess, Host } from './model.ts';

/** The fields that decide where `ssh` goes and how it logs in. */
export type Destination = Pick<Host, 'host' | 'user' | 'port' | 'authMethod' | 'proxyJump'>;

/** Comparable form of a destination. The host name is case-insensitive (DNS); the user is NOT (Unix user names are
 *  case-sensitive). Surrounding whitespace never counts. An empty port is NOT 22: the host may be an `~/.ssh/config` alias, and
 *  then no port means "whatever the config says". */
export function destinationKey(d: Destination): string {
  return JSON.stringify([
    d.authMethod,
    d.host.trim().toLowerCase().replace(/\.$/, ''),
    d.user?.trim() ?? '',
    Number(d.port) || null, // a port saved as text by an old or hand-edited state.json is the same port
    d.proxyJump?.trim() ?? '',
  ]);
}

/** Same server, same login, same jump host, same access method? Anything else is a new destination. */
export function sameDestination(a: Destination, b: Destination): boolean {
  return destinationKey(a) === destinationKey(b);
}

/** What saving a host over its saved version drops. `destination`: it now points somewhere else. `password` / `passphrase`:
 *  delete that vault entry of the host (even with its flag off: nothing granted for the old destination may stay).
 *  `access`: the agent access goes back to `none`. `claudeStatus`: Orchestra stops answering that host's terminal output. */
export interface HostDrops { destination: boolean; password: boolean; passphrase: boolean; access: boolean; claudeStatus: boolean }

export const NO_DROPS: HostDrops = { destination: false, password: false, passphrase: false, access: false, claudeStatus: false };

/** Drops still owed: the union of two (a save whose vault deletes failed must delete them on the next attempt, even though
 *  the saved host already has the new destination and a fresh comparison would find nothing to drop). */
export function mergeDrops(a: HostDrops, b: HostDrops): HostDrops {
  return {
    destination: a.destination || b.destination, password: a.password || b.password, passphrase: a.passphrase || b.passphrase,
    access: a.access || b.access, claudeStatus: a.claudeStatus || b.claudeStatus,
  };
}

export function anyDrop(d: HostDrops): boolean {
  return d.destination || d.password || d.passphrase || d.access || d.claudeStatus;
}

/**
 * What an edit drops. A new host (no `old`) drops nothing (nothing was granted to it yet).
 * - Destination changed (host, user, port, access method or jump host): both secrets, the agent access and Claude status.
 * - Only the key file changed: the key passphrase (it unlocked the other key). The destination is the same, so the password,
 *   the agent access and Claude status stay.
 */
export function hostEditDrops(old: Host | undefined, next: Host): HostDrops {
  if (!old) return NO_DROPS;
  if (!sameDestination(old, next)) {
    return { destination: true, password: true, passphrase: true, access: old.agentAccess !== 'none', claudeStatus: !!old.claudeStatus };
  }
  const keyChanged = (old.identityFile?.trim() ?? '') !== (next.identityFile?.trim() ?? '');
  return { ...NO_DROPS, passphrase: keyChanged };
}

/** Did the old host hold something the drops take away (worth telling the user)? Orphan vault entries don't count. */
export function lostGrants(old: Host, d: HostDrops): boolean {
  return (d.password && !!old.hasPassword) || (d.passphrase && !!old.hasPassphrase) || d.access || d.claudeStatus;
}

/** The host as it is saved after an edit: flags of dropped secrets off, agent access `none`, Claude status off. Doesn't mutate. */
export function applyDrops(next: Host, drops: HostDrops): Host {
  const h: Host = { ...next };
  if (drops.password) delete h.hasPassword;
  if (drops.passphrase) delete h.hasPassphrase;
  if (drops.destination) {
    h.agentAccess = 'none' satisfies AgentAccess;
    delete h.claudeStatus;
    // An account's own login was chosen for the old server (its credentials are there, not on the new one).
    delete h.claudeLogins;
    delete h.claudeLoginsReady;
  }
  return h;
}

/** Vault entries the hosts use now (their "has a saved secret" flag). The encrypted backup exports only these host entries. */
export function secretsInUse(hosts: readonly Host[]): string[] {
  return hosts.map(activeSecretKey).filter((k): k is string => !!k);
}

/**
 * Host vault entries left stale by an import (to delete after it, best effort): for every host of the new state, the entries
 * the edit rule drops against the same id before (`hostEditDrops`), and both entries of an id that wasn't here (anything under
 * it belongs to no host). Minus `written`: the entries the encrypted import just wrote for the new destination.
 */
export function staleAfterImport(before: readonly Host[], after: readonly Host[], written: readonly string[] = []): string[] {
  const old = new Map(before.map((h) => [h.id, h]));
  const out: string[] = [];
  for (const h of after) {
    const prev = old.get(h.id);
    const d = prev ? hostEditDrops(prev, h) : { password: true, passphrase: true };
    if (d.password) out.push(hostSecretKey(h.id, 'password'));
    if (d.passphrase) out.push(hostSecretKey(h.id, 'passphrase'));
  }
  return out.filter((k) => !written.includes(k));
}
