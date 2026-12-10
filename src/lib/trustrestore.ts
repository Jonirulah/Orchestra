// The trust part of an encrypted (full) restore: what it would turn on, and applying exactly that. Pure module (no Svelte or
// Tauri), tested with node --test. See docs/SECURITY.md, "Encrypted backup: restoring trust settings".
//
// A backup passphrase proves who knows it, not who made the file. So a full backup's remote Claude panes, pane arguments,
// trust settings (BACKUP `TRUST_SETTINGS`), host trust (MCP access, Claude status, shared account, default `claude` arguments)
// and host keys are applied ONLY when the user ticks «Also restore trust settings» (off by default), which lists every item
// `trustPlan` returns. `finishImport` applies that plan and nothing else, and always enforces, ticked or not:
// - a remote pane from the file stays a remote pane only if the opt-in is on AND it can't pair a token already here with a
//   server the file brought: its host was already here (same id and destination), or its account's token was written by this
//   same import, or it runs the server's own login (no token). Otherwise it becomes a plain SSH pane of its host.
// - a remote pane of an imported tab is HELD (`imported`): it starts only on a click, which names the server and the account.
// - host trust and host keys only for hosts this import ADDED, with the file's destination unchanged.
import { BYPASS_FLAG } from './claudelaunch.ts';
import { AGENT_BYPASS_FLAG } from './agentargs.ts';
import { sameDestination } from './hostgrants.ts';
import { isServerLogin } from './remotelaunch.ts';
import { displayName, providerOf } from './model.ts';
import type { AgentAccess, Host, Pane } from './model.ts';
import type { SavedPane } from './savedws.ts';
import type { BackupPicks, BackupResult, BackupSections, BackupState, HostTrust, TrustSettingKey } from './backup.ts';

/** One host's keys in the decrypted file (from Rust `KnownHostName`). */
export interface KnownHostInfo { hostId: string; host: string; port: number; fingerprints: string[] }

/** A known host to write (Rust `HostKeyItem`): the file's entry and the target host's ssh fields here. */
export interface HostKeyItem { hostId: string; host: string; port?: number; user?: string; proxyJump?: string }

export type TrustItem =
  | { kind: 'setting'; key: TrustSettingKey }
  | { kind: 'access'; host: string; level: AgentAccess }
  | { kind: 'claudeStatus'; host: string }
  | { kind: 'claudeShared'; host: string }
  | { kind: 'hostArgs'; host: string; args: string[]; bypass: boolean }
  | { kind: 'hostLogins'; host: string; accounts: string[] }
  | { kind: 'remotePanes'; host: string; account: string; n: number; kept: number }
  | { kind: 'paneArgs'; n: number; bypass: boolean }
  | { kind: 'hostKey'; host: string; fingerprints: string[] };

export interface TrustPlan {
  items: TrustItem[];
  settings: TrustSettingKey[];
  /** By the host's final id here. */
  hosts: Record<string, HostTrust>;
  hostKeys: HostKeyItem[];
}

type AnyPane = Pane | SavedPane;

/** Every pane that came from the file, with whether it is a tab's (live) pane. */
function filePanes(st: BackupState, r: BackupResult): { p: AnyPane; live: boolean }[] {
  const ws = new Set(r.origin.workspaces), saved = new Set(r.origin.saved), closed = new Set(r.origin.closed);
  return [
    ...st.workspaces.filter((w) => ws.has(w.id)).flatMap((w) => w.panes.map((p) => ({ p: p as AnyPane, live: true }))),
    ...(st.savedWorkspaces ?? []).filter((s) => saved.has(s.id)).flatMap((s) => s.panes.map((p) => ({ p: p as AnyPane, live: false }))),
    ...(st.closedTabs ?? []).filter((c) => closed.has(c.id)).flatMap((c) => c.panes.map((p) => ({ p: p as AnyPane, live: false }))),
  ];
}

/** May this file pane stay a remote Claude pane? Never pairs a token that was already here with a server the file brought.
 *  `logins`: the accounts each host signs in with their own login once this restore is applied (no token is sent for them). */
function remoteAllowed(p: AnyPane, r: BackupResult, tokens: readonly string[], logins: (hostId: string) => readonly string[]): boolean {
  if (!p.remote || !p.ref) return false;
  return isServerLogin(p.remote.accountId) || !r.origin.addedHosts.includes(p.ref) || tokens.includes(p.remote.accountId)
    || logins(p.ref).includes(p.remote.accountId);
}

/** A host as the list shows it: its name AND where it really goes (the file chooses the name). */
const hostName = (h: Host): string => {
  const dest = `${h.user ? `${h.user}@` : ''}${h.host}${h.port ? `:${h.port}` : ''}`;
  return h.name && h.name !== h.host ? `${h.name} (${dest})` : dest;
};
function accountName(st: BackupState, id: string): string {
  if (isServerLogin(id)) return id;
  const a = st.accounts.find((x) => x.id === id) ?? (st.sshOnlyAccounts ?? []).find((x) => x.id === id);
  return a ? displayName(a.name) : id;
}

/**
 * What «Also restore trust settings» would turn on, after the merge or replace `r` (and the token writes planned: `tokens`, the
 * final ids of the accounts whose token the import plans to write). Only what goes UP is listed, each gated on its section:
 * settings (Settings), host trust and keys (Hosts; hosts this import added, same destination), remote panes and their
 * arguments (the invariant above). Applying the plan can only narrow it (a planned token that was not written drops its panes).
 */
export function trustPlan(r: BackupResult, sections: BackupSections, picks: BackupPicks, tokens: readonly string[], knownHosts: readonly KnownHostInfo[] = []): TrustPlan {
  const st = r.state;
  const plan: TrustPlan = { items: [], settings: [], hosts: {}, hostKeys: [] };
  if (!sections.full || !sections.trust) return plan;
  if (picks.settings && sections.settings) {
    for (const k of sections.trust.settings) {
      if (st.settings[k] === true) continue;
      plan.settings.push(k);
      plan.items.push({ kind: 'setting', key: k });
    }
  }
  /** A host this import added here with the file host's destination: file id -> the host here. */
  const added = (fileId: string): Host | undefined => {
    if (!picks.hosts) return undefined;
    const id = r.hostMap[fileId];
    const fh = sections.hosts.find((h) => h.id === fileId);
    const h = id && r.origin.addedHosts.includes(id) ? st.hosts.find((x) => x.id === id) : undefined;
    return h && fh && sameDestination(h, fh) ? h : undefined;
  };
  for (const [fileId, t] of Object.entries(sections.trust.hosts)) {
    const h = added(fileId);
    if (!h) continue;
    const ht: HostTrust = {};
    if (t.agentAccess && t.agentAccess !== 'none' && h.agentAccess !== t.agentAccess) { ht.agentAccess = t.agentAccess; plan.items.push({ kind: 'access', host: hostName(h), level: t.agentAccess }); }
    if (t.claudeStatus && !h.claudeStatus) { ht.claudeStatus = true; plan.items.push({ kind: 'claudeStatus', host: hostName(h) }); }
    if (t.claudeShared && !h.claudeShared) { ht.claudeShared = true; plan.items.push({ kind: 'claudeShared', host: hostName(h) }); }
    if (t.claudeArgs?.length && !h.claudeArgs?.length) {
      ht.claudeArgs = [...t.claudeArgs];
      plan.items.push({ kind: 'hostArgs', host: hostName(h), args: [...t.claudeArgs], bypass: t.claudeArgs.includes(BYPASS_FLAG) });
    }
    // The accounts that sign in there with their own login: by the file's ids, through the accounts this import applied (an id
    // that did not come with the file, or that names no Claude account here, is dropped). Their panes ask to sign in on that
    // server, and its credentials then stay there.
    if (t.claudeLogins?.length && picks.accounts && !h.claudeLogins?.length) {
      const known = new Set([...st.accounts.filter((a) => providerOf(a) === 'claude').map((a) => a.id), ...(st.sshOnlyAccounts ?? []).map((a) => a.id)]);
      const ids = [...new Set(t.claudeLogins.map((id) => r.origin.accMap[id]).filter((id): id is string => !!id && known.has(id)))];
      if (ids.length) {
        ht.claudeLogins = ids;
        plan.items.push({ kind: 'hostLogins', host: hostName(h), accounts: ids.map((id) => accountName(st, id)) });
      }
    }
    if (Object.keys(ht).length) plan.hosts[h.id] = ht;
  }
  const groups = new Map<string, { host: string; account: string; n: number; kept: number }>();
  let withArgs = 0, bypass = false;
  const planned = (hostId: string): readonly string[] => plan.hosts[hostId]?.claudeLogins ?? [];
  for (const { p } of filePanes(st, r)) {
    if (!remoteAllowed(p, r, tokens, planned)) continue;
    const h = st.hosts.find((x) => x.id === p.ref);
    if (!h || !p.remote) continue;
    const key = `${h.id}|${p.remote.accountId}`;
    const g = groups.get(key) ?? { host: hostName(h), account: accountName(st, p.remote.accountId), n: 0, kept: 0 };
    g.n++;
    if (p.remote.tmux) g.kept++;
    groups.set(key, g);
    if (p.remote.args?.length) {
      withArgs++;
      const flag = p.remote.agent ? AGENT_BYPASS_FLAG[p.remote.agent] : BYPASS_FLAG; // Codex has its own (plan F6.2)
      if (flag && p.remote.args.includes(flag)) bypass = true;
    }
  }
  for (const g of groups.values()) plan.items.push({ kind: 'remotePanes', ...g });
  if (withArgs) plan.items.push({ kind: 'paneArgs', n: withArgs, bypass });
  for (const k of knownHosts) {
    const h = added(k.hostId);
    if (!h || !k.fingerprints.length) continue;
    // Never for a server one of the hosts already here also reaches (another user, the same host and port): its key would be
    // pinned for that host too.
    const place = (x: Host) => `${x.host.trim().toLowerCase().replace(/\.$/, '')}:${x.port ?? 22}`;
    if (st.hosts.some((x) => x.id !== h.id && !r.origin.addedHosts.includes(x.id) && place(x) === place(h))) continue;
    plan.hostKeys.push({ hostId: k.hostId, host: h.host, ...(h.port ? { port: h.port } : {}), ...(h.user ? { user: h.user } : {}), ...(h.proxyJump ? { proxyJump: h.proxyJump } : {}) });
    plan.items.push({ kind: 'hostKey', host: hostName(h), fingerprints: [...k.fingerprints] });
  }
  return plan;
}

/**
 * The state to write after the vault writes: `r.state` with the file's remote panes resolved (kept, and held when they are a
 * tab's, only with the opt-in and the invariant; otherwise plain SSH panes, their arguments gone) and, with the opt-in, the
 * plan's settings and host trust. `tokens`: final ids of the accounts whose token was actually WRITTEN. Doesn't mutate `r`.
 */
export function finishImport(r: BackupResult, opts: { plan: TrustPlan | null; tokens: readonly string[] }): BackupState {
  const st = JSON.parse(JSON.stringify(r.state)) as BackupState;
  const trusted = !!opts.plan;
  const pinned = new Map<string, string>();
  // The own logins this restore applies (only with the opt-in): what `remoteAllowed` and the kept host defaults may rely on.
  const applied = (hostId: string): readonly string[] => opts.plan?.hosts[hostId]?.claudeLogins ?? [];
  for (const { p, live } of filePanes(st, r)) {
    if (!p.remote) continue;
    if (!trusted || !remoteAllowed(p, r, opts.tokens, applied)) {
      delete p.remote;
      delete p.tagId;
      p.icon = 'server';
      continue;
    }
    if (live) (p as Pane).held = 'imported';
    // On a host this import added, the pane never switches account by itself: rotation would type another local token into
    // a server the file brought, timed by output that server prints. No tag, and the host pinned to the pane's account.
    if (r.origin.addedHosts.includes(p.ref!)) {
      delete p.tagId;
      pinned.set(p.ref!, p.remote.accountId);
    }
  }
  // Every host the import added: its default may name only the server's own login or an account whose token this import wrote
  // (a tag or another of your accounts, with its host key now known, would send your token there on a click).
  st.hosts = st.hosts.map((h) => {
    const d = h.claudeAccount;
    if (!d || !r.origin.addedHosts.includes(h.id) || 'server' in d || ('account' in d && (opts.tokens.includes(d.account) || applied(h.id).includes(d.account)))) return h;
    const o = { ...h };
    delete o.claudeAccount;
    return o;
  });
  if (pinned.size) st.hosts = st.hosts.map((h) => (pinned.has(h.id) ? { ...h, claudeAccount: isServerLogin(pinned.get(h.id)) ? { server: true as const } : { account: pinned.get(h.id)! } } : h));
  if (opts.plan) {
    for (const k of opts.plan.settings) st.settings = { ...st.settings, [k]: true };
    st.hosts = st.hosts.map((h) => {
      const t = opts.plan!.hosts[h.id];
      if (!t) return h;
      const o: Host = { ...h };
      if (t.agentAccess) o.agentAccess = t.agentAccess;
      if (t.claudeStatus) o.claudeStatus = true;
      if (t.claudeShared) o.claudeShared = true;
      if (t.claudeArgs) o.claudeArgs = [...t.claudeArgs];
      if (t.claudeLogins) o.claudeLogins = [...t.claudeLogins];
      return o;
    });
  }
  return st;
}
