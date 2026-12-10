// Claude Code on a saved SSH host with an account's `claude setup-token` token (opt-in; see docs/SECURITY.md).
// Pure (no Svelte or Tauri), tested with node --test. The token itself never reaches this module, the state or the
// backups: only the NAME of its vault entry (`claude-token:<account id>`). Rust builds the remote command, makes the
// handshake nonce and writes the token into the PTY after the server's ready marker (src-tauri/src/remote_launch.rs).
import { providerOf, sshArgs, sshEnv } from './model.ts';
import type { Account, Host, HostKeyPolicy, PaneSpec } from './model.ts';
import { kindOf } from './agentkinds.ts';
import { isTmuxName } from './tmuxaccount.ts';
import { cleanName, idKey, isAccountId } from './sshonly.ts';
import type { RemoteAccount, SshOnlyAccount } from './sshonly.ts';
import { cleanClaudeArgs } from './claudeargs.ts';
import { cleanAgentArgs } from './agentargs.ts';

/** Prefix of the vault entries holding an account token. Rust refuses any other name for a remote Claude launch. */
export const TOKEN_KEY_PREFIX = 'claude-token:';

/** The "account" of a pane that runs the `claude` already signed in on the server (the server's own login): no token is
 *  sent. Not a valid account id (`isAccountId` needs a leading letter or digit), so no real or imported account can have it,
 *  and no `claude-token:` entry name is ever built from it. Rust marks such a kept-alive session `ORCHESTRA_ACCOUNT=@server`. */
export const SERVER_LOGIN = '@server';
export const isServerLogin = (id: string | undefined): boolean => id === SERVER_LOGIN;

/** A pane's display name (Open Claude here…, or Claude's own `/rename`): one line, no control or invisible characters. */
export const cleanPaneName = (v: unknown): string | undefined => cleanName(v);

/** What a remote Claude pane remembers (saved in `state.json`; no secret). */
export interface RemoteClaudePane {
  /** Orchestra account whose token is sent, or `SERVER_LOGIN` (no token: the server's own login). */
  accountId: string;
  /** Folder on the server (`~`, `~/rel`, `/abs`). */
  cwd: string;
  /** Conversation id chosen by Orchestra: resumed on the server if its transcript exists, created otherwise. */
  sessionId: string;
  /** "Keep alive": Claude runs in this tmux session on the server (`orch-xxxxxxxx`); it survives a dropped connection or
   *  closing Orchestra and is reattached on reopen. */
  tmux?: string;
  /** Display only: the account the reattached kept-alive session was born with, when it is not `accountId` (it keeps that
   *  account's token). Never used to pick a token: `accountId` stays the user's choice. */
  liveAccountId?: string;
  /** Extra `claude` arguments (claudeargs.ts; Rust checks them again): reused on every relaunch of this pane. */
  args?: string[];
  /** Name shown in the pane header ("Open Claude here…", or followed from Claude's `/rename`). */
  name?: string;
  /** Set to `accountId` when the pane's last launch ran with that account's own login on its host (plan F6.1). If the host
   *  no longer lists that login, the next launch stops instead of sending the account's token (`remoteClaudeSpec`). */
  loginOf?: string;
  /** Codex or opencode instead of Claude (plan F6.2, remoteagents.ts), with their own login on the server: `accountId` is then
   *  always `SERVER_LOGIN`, and `sessionId` only names the kept-alive session's conversation mark. */
  agent?: RemoteAgentKind;
  /** The agent's own conversation id, once learned from the server (resumed on the next launch). */
  agentSession?: string;
  /** When the pane started its current conversation (epoch ms, this computer's clock): what the learning looks after. */
  agentSince?: number;
}

/** The agents a remote pane can run besides Claude. */
export type RemoteAgentKind = 'codex' | 'opencode';
export const REMOTE_AGENTS: readonly RemoteAgentKind[] = ['codex', 'opencode'];
export const isRemoteAgentKind = (v: unknown): v is RemoteAgentKind => v === 'codex' || v === 'opencode';

/** Same rule as Rust (`remote_agents::is_agent_session`): Codex uses lowercase UUIDs, opencode `ses_` and letters/digits. */
export function isAgentSession(agent: RemoteAgentKind, v: unknown): v is string {
  if (typeof v !== 'string') return false;
  return agent === 'codex' ? isRemoteSessionId(v) : /^ses_[A-Za-z0-9]{10,60}$/.test(v);
}

/** What goes to Rust inside the spawn spec. Built at launch time from the saved host and account, never saved. Exactly one of
 *  `tokenKey`, `serverLogin` and `loginAccount` (Rust refuses a spec with none or several). */
export interface RemoteClaudeSpawn {
  tokenKey?: string;
  serverLogin?: true;
  /** The account's own login on this server (plan F6.1): `claude` runs with that account's folder there
   *  (`~/.orchestra/claude-accounts/<id>`). No token is sent. */
  loginAccount?: string;
  cwd: string;
  sessionId: string;
  tmux?: string;
  /** Only in a one-off launch (never saved): end the kept-alive session first ("Relaunch with the chosen account"). */
  fresh?: boolean;
  args?: string[];
  /** Agent variables, added to a copy of the spec at launch time only (terminals.ts `remoteSpawn`), never saved. */
  env?: [string, string][];
  /** Codex or opencode (only with `serverLogin`), and its conversation when known. */
  agent?: RemoteAgentKind;
  agentSession?: string;
}

/** A host's default for "Open Claude here" and a click on the host: one tag, one account, or the server's own login (absent =
 *  automatic). Saved by id; it only narrows the choice among the accounts that hold a token (hostclaude.ts). */
export type HostClaude = { tag: string } | { account: string } | { server: true };

/** Saved or imported value -> a valid default, or undefined (= automatic). Exactly one key, `tag` or `account`, a simple id. */
export function cleanHostClaude(v: unknown): HostClaude | undefined {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return undefined;
  const r = v as Record<string, unknown>;
  const keys = Object.keys(r);
  if (keys.length !== 1) return undefined;
  if (keys[0] === 'tag' && typeof r.tag === 'string' && /^[A-Za-z0-9][A-Za-z0-9_.:-]{0,79}$/.test(r.tag)) return { tag: r.tag };
  if (keys[0] === 'account' && typeof r.account === 'string' && /^[A-Za-z0-9][A-Za-z0-9_.-]{0,79}$/.test(r.account)) return { account: r.account };
  if (keys[0] === 'server' && r.server === true) return { server: true };
  return undefined;
}

/** Vault entry name of an account's token. */
export function tokenKey(accountId: string): string {
  return `${TOKEN_KEY_PREFIX}${accountId}`;
}

/** Same rule as Rust (`validate_token`): `sk-ant-oat…`, letters, digits, `-` and `_`, 20..1000 characters. Trimmed first. */
export function validToken(raw: string): boolean {
  const s = raw.trim();
  return s.startsWith('sk-ant-oat') && s.length >= 20 && s.length <= 1000 && /^[A-Za-z0-9_-]+$/.test(s);
}

/** Same rule as Rust (`validate_remote_cwd`): `~`, `~/…` or `/…`, without quotes, `$`, `\`, backtick, `!` or control characters. */
export function validRemoteDir(raw: string): boolean {
  const s = raw.trim();
  // eslint-disable-next-line no-control-regex
  return (s === '~' || s.startsWith('~/') || s.startsWith('/')) && s.length <= 1024 && !/['"$\\`!\u0000-\u001f\u007f]/.test(s);
}

/** The host's Claude folder, or `~` if it has none (or an invalid one). */
export function remoteDirOf(h: Pick<Host, 'claudeDir'>): string {
  return h.claudeDir && validRemoteDir(h.claudeDir) ? h.claudeDir.trim() : '~';
}

/** Lowercase UUID, the only conversation id Rust accepts. */
export function isRemoteSessionId(v: unknown): v is string {
  return typeof v === 'string' && /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(v);
}

/** A new conversation id (random UUID v4). */
export function newSessionId(rand: () => string = () => crypto.randomUUID()): string {
  return rand().toLowerCase();
}

/** Claude accounts that hold a token. The local ones first, then the SSH-only ones (see sshonly.ts). */
export function tokenAccounts(accounts: readonly Account[], sshOnly: readonly SshOnlyAccount[] = []): RemoteAccount[] {
  return [...accounts.filter((a) => a.hasToken === true && kindOf(providerOf(a)).launch.adapter === 'claude'), ...sshOnly.filter((a) => a.hasToken === true)];
}

// ---------- an account's own login on a server (plan F6.1) ----------

/** Most accounts a host can list as signed in there. */
export const HOST_LOGINS_MAX = 100;

/** Saved value -> the account ids a host lists as "signed in on this server" (valid ids, once each compared as vault names,
 *  at most `HOST_LOGINS_MAX`), or undefined when there are none. */
export function cleanClaudeLogins(v: unknown): string[] | undefined {
  if (!Array.isArray(v)) return undefined;
  const seen = new Set<string>();
  const out: string[] = [];
  for (const id of v) {
    if (!isAccountId(id) || seen.has(idKey(id))) continue;
    seen.add(idKey(id));
    out.push(id);
    if (out.length >= HOST_LOGINS_MAX) break;
  }
  return out.length ? out : undefined;
}

/** Does host `h` run account `id` with the account's own login there (its explicit per-host choice)? */
export function hostLogin(h: Pick<Host, 'claudeLogins'> | undefined, id: string | undefined): boolean {
  return !!h && !!id && !isServerLogin(id) && (h.claudeLogins ?? []).some((x) => idKey(x) === idKey(id));
}

/** How a remote pane of account `id` signs in on host `h`: the server's own login, the account's own login there (the host's
 *  choice wins over a token), or the account's token. */
export type SignIn = 'server' | 'login' | 'token';
export function signInOf(h: Pick<Host, 'claudeLogins'> | undefined, id: string): SignIn {
  if (isServerLogin(id)) return 'server';
  return hostLogin(h, id) ? 'login' : 'token';
}

/** The pane last ran with its account's own login on `h`, and `h` no longer lists that login. */
export function loginLost(h: Pick<Host, 'claudeLogins'> | undefined, r: Pick<RemoteClaudePane, 'accountId' | 'loginOf'>): boolean {
  return r.loginOf !== undefined && r.loginOf === r.accountId && !hostLogin(h, r.accountId);
}

/** The pane's mark after a launch that really starts a process (a plain remote pane; a kept-alive one learns it from its
 *  session's report: `markFromReport`): it ran with its account's own login exactly when the spec carried it. A spec with no
 *  sign-in (a lost login: Rust refuses it) leaves the mark as it was, so the pane keeps failing closed. */
export function markAtLaunch(r: Pick<RemoteClaudePane, 'accountId' | 'loginOf' | 'tmux'>, rc: Pick<RemoteClaudeSpawn, 'tokenKey' | 'serverLogin' | 'loginAccount'> | undefined): string | undefined {
  if (!rc || r.tmux) return r.loginOf;
  if (!rc.tokenKey && !rc.serverLogin && !rc.loginAccount) return r.loginOf;
  return rc.loginAccount && rc.loginAccount === r.accountId ? r.accountId : undefined;
}

/** The pane's mark after its kept-alive session reported (Rust, nonce-bound): created now with the pane's sign-in, or
 *  reattached. Only a session of the pane's own account that runs that account's own login marks it. */
export function markFromReport(r: Pick<RemoteClaudePane, 'accountId'>, account: string | null, login: boolean): string | undefined {
  return login && account === r.accountId && !isServerLogin(account) ? r.accountId : undefined;
}

/** Has Orchestra seen account `id` working with its own login on `h` (`Host.claudeLoginsReady`)? */
export function loginReady(h: Pick<Host, 'claudeLogins' | 'claudeLoginsReady'> | undefined, id: string): boolean {
  return hostLogin(h, id) && (h?.claudeLoginsReady ?? []).some((x) => idKey(x) === idKey(id));
}

/** The accounts Orchestra may pick BY ITSELF on `h` (Automatic, a tag, a rotation): `remoteAccounts`, but an own login only
 *  once seen working there (a fresh folder stops at Claude's sign-in, and a rotation would leave the pane there). */
export function autoRemoteAccounts(accounts: readonly Account[], sshOnly: readonly SshOnlyAccount[], h?: Pick<Host, 'claudeLogins' | 'claudeLoginsReady'>): RemoteAccount[] {
  return remoteAccounts(accounts, sshOnly, h).filter((a) => !hostLogin(h, a.id) || loginReady(h, a.id));
}

/** Claude accounts a remote pane on host `h` can use: the ones that hold a token, and the ones `h` lists as signed in there.
 *  Without a host: only the token holders. Local accounts first, then SSH-only ones, each in its list's order. */
export function remoteAccounts(accounts: readonly Account[], sshOnly: readonly SshOnlyAccount[], h?: Pick<Host, 'claudeLogins'>): RemoteAccount[] {
  const ok = (a: RemoteAccount) => a.hasToken === true || hostLogin(h, a.id);
  return [...accounts.filter((a) => kindOf(providerOf(a)).launch.adapter === 'claude' && ok(a)), ...sshOnly.filter(ok)];
}

/** The account a remote pane on host `h` can launch with: it exists (a local Claude account or an SSH-only one) and holds a
 *  token or is signed in on `h`. When the user removes an account or its token, the panes that fail this become plain SSH
 *  panes (store `demoteFor`). */
export function launchableAccount(accounts: readonly Account[], sshOnly: readonly SshOnlyAccount[], id: string | undefined, h?: Pick<Host, 'claudeLogins'>): RemoteAccount | undefined {
  return id ? remoteAccounts(accounts, sshOnly, h).find((a) => a.id === id) : undefined;
}

/** The account a remote pane names (`accountId` / `liveAccountId`), with or without a token: a local Claude account or an
 *  SSH-only one. For what the pane SHOWS and for saving its token; launching still needs `tokenAccounts`. */
export function remoteAccountById(accounts: readonly Account[], sshOnly: readonly SshOnlyAccount[], id: string | undefined): RemoteAccount | undefined {
  if (!id) return undefined;
  return accounts.find((a) => a.id === id && kindOf(providerOf(a)).launch.adapter === 'claude') ?? sshOnly.find((a) => a.id === id);
}

/**
 * The pane's spawn spec: the host's own `ssh` arguments (no remote command, no tmux: the remote command is Rust's) and the
 * vault entry NAME of the token (or the server's own login, or the account's own login on this host: `signInOf`). Always rebuilt from the saved host and account, so nothing saved or imported can point a
 * pane at another host or another secret.
 */
export function remoteClaudeSpec(h: Host, r: RemoteClaudePane, policy: HostKeyPolicy = 'confirm'): PaneSpec {
  const args = sshArgs({ ...h, command: undefined, tmux: false }, policy);
  // The sign-in follows the host's choice at every launch (reconnect, wake, restore, rotation). A pane that ran with the
  // account's own login, on a host that no longer lists it, gets no sign-in at all: Rust refuses the launch (a lost or stale
  // choice never turns into "type the token").
  const how = loginLost(h, r) ? 'none' : signInOf(h, r.accountId);
  const rc: RemoteClaudeSpawn = how === 'server' ? { serverLogin: true, cwd: '~', sessionId: r.sessionId }
    : how === 'login' ? { loginAccount: r.accountId, cwd: '~', sessionId: r.sessionId }
    : how === 'token' ? { tokenKey: tokenKey(r.accountId), cwd: '~', sessionId: r.sessionId }
    : { cwd: '~', sessionId: r.sessionId };
  rc.cwd = validRemoteDir(r.cwd) ? r.cwd.trim() : '~';
  if (isTmuxName(r.tmux)) rc.tmux = r.tmux;
  if (r.agent) {
    // Codex or opencode: their own login on the server, their own arguments and conversation (plan F6.2).
    const a: RemoteClaudeSpawn = { serverLogin: true, cwd: rc.cwd, sessionId: r.sessionId, agent: r.agent };
    if (rc.tmux) a.tmux = rc.tmux;
    if (isAgentSession(r.agent, r.agentSession)) a.agentSession = r.agentSession;
    const ax = cleanAgentArgs(r.agent, r.args);
    if (ax) a.args = ax;
    const s: PaneSpec = { program: 'ssh', args, remoteClaude: a };
    const e = sshEnv(h);
    if (e) s.env = e;
    return s;
  }
  const extra = cleanClaudeArgs(r.args);
  if (extra) rc.args = extra;
  const spec: PaneSpec = { program: 'ssh', args, remoteClaude: rc };
  const env = sshEnv(h);
  if (env) spec.env = env;
  return spec;
}

/**
 * Conversation for the next launch of a remote pane. The same id (resumed on the server) unless the user ended it
 * (`ended`: the pane finished with code 0, i.e. `/exit`) or resuming is off (`setting`), which start a new one.
 */
export function nextRemoteSession(r: RemoteClaudePane, opts: { setting: boolean; ended: boolean }, rand?: () => string): RemoteClaudePane {
  if (opts.setting && !opts.ended && isRemoteSessionId(r.sessionId)) return r;
  return { ...r, sessionId: newSessionId(rand) };
}

/** Saved `remote` field -> valid value, or undefined (the pane then opens as a plain SSH pane of its host). */
export function cleanRemote(raw: unknown): RemoteClaudePane | undefined {
  if (!raw || typeof raw !== 'object') return undefined;
  const r = raw as Record<string, unknown>;
  if (typeof r.accountId !== 'string' || !(isServerLogin(r.accountId) || /^[A-Za-z0-9][A-Za-z0-9_.-]{0,79}$/.test(r.accountId))) return undefined;
  if (typeof r.cwd !== 'string' || !validRemoteDir(r.cwd)) return undefined;
  if (!isRemoteSessionId(r.sessionId)) return undefined;
  const out: RemoteClaudePane = { accountId: r.accountId, cwd: r.cwd.trim(), sessionId: r.sessionId };
  if (isTmuxName(r.tmux)) out.tmux = r.tmux;
  if (r.agent !== undefined) {
    // Codex or opencode: a known agent, with the server's own login, or nothing (the pane becomes a plain SSH pane; never a
    // Claude pane by accident).
    if (!isRemoteAgentKind(r.agent) || !isServerLogin(r.accountId)) return undefined;
    out.agent = r.agent;
    if (isAgentSession(r.agent, r.agentSession)) out.agentSession = r.agentSession;
    if (typeof r.agentSince === 'number' && Number.isFinite(r.agentSince) && r.agentSince > 0) out.agentSince = Math.floor(r.agentSince);
    const ax = cleanAgentArgs(r.agent, r.args);
    if (ax) out.args = ax;
    const nm = cleanPaneName(r.name);
    if (nm) out.name = nm;
    return out;
  }
  if (out.tmux && typeof r.liveAccountId === 'string' && (isServerLogin(r.liveAccountId) || /^[A-Za-z0-9][A-Za-z0-9_.-]{0,79}$/.test(r.liveAccountId)) && r.liveAccountId !== r.accountId) {
    out.liveAccountId = r.liveAccountId;
  }
  const args = cleanClaudeArgs(r.args);
  if (args) out.args = args;
  const name = cleanPaneName(r.name);
  if (name) out.name = name;
  if (r.loginOf !== undefined && r.loginOf === out.accountId && isAccountId(r.loginOf)) out.loginOf = r.loginOf;
  return out;
}
