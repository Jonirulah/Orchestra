// Claude Code on a saved SSH host with an account's `claude setup-token` token (opt-in; see docs/SECURITY.md).
// Pure (no Svelte or Tauri), tested with node --test. The token itself never reaches this module, the state or the
// backups: only the NAME of its vault entry (`claude-token:<account id>`). Rust builds the remote command, makes the
// handshake nonce and writes the token into the PTY after the server's ready marker (src-tauri/src/remote_launch.rs).
import { providerOf, sshArgs, sshEnv } from './model.ts';
import type { Account, Host, HostKeyPolicy, PaneSpec } from './model.ts';
import { kindOf } from './agentkinds.ts';
import { isTmuxName } from './tmuxaccount.ts';
import type { RemoteAccount, SshOnlyAccount } from './sshonly.ts';

/** Prefix of the vault entries holding an account token. Rust refuses any other name for a remote Claude launch. */
export const TOKEN_KEY_PREFIX = 'claude-token:';

/** What a remote Claude pane remembers (saved in `state.json`; no secret). */
export interface RemoteClaudePane {
  /** Orchestra account whose token is sent. */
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
}

/** What goes to Rust inside the spawn spec. Built at launch time from the saved host and account, never saved. */
export interface RemoteClaudeSpawn {
  tokenKey: string;
  cwd: string;
  sessionId: string;
  tmux?: string;
  /** Only in a one-off launch (never saved): end the kept-alive session first ("Relaunch with the chosen account"). */
  fresh?: boolean;
}

/** A host's default for "Open Claude here" and a click on the host: one tag, or one account (absent = automatic). Saved by
 *  id; it only narrows the choice among the accounts that hold a token (hostclaude.ts). */
export type HostClaude = { tag: string } | { account: string };

/** Saved or imported value -> a valid default, or undefined (= automatic). Exactly one key, `tag` or `account`, a simple id. */
export function cleanHostClaude(v: unknown): HostClaude | undefined {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return undefined;
  const r = v as Record<string, unknown>;
  const keys = Object.keys(r);
  if (keys.length !== 1) return undefined;
  if (keys[0] === 'tag' && typeof r.tag === 'string' && /^[A-Za-z0-9][A-Za-z0-9_.:-]{0,79}$/.test(r.tag)) return { tag: r.tag };
  if (keys[0] === 'account' && typeof r.account === 'string' && /^[A-Za-z0-9][A-Za-z0-9_.-]{0,79}$/.test(r.account)) return { account: r.account };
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

/** Claude accounts that hold a token: the only ones a remote Claude pane can use. The local ones first, then the SSH-only
 *  ones (accounts that exist only as a token; see sshonly.ts). */
export function tokenAccounts(accounts: readonly Account[], sshOnly: readonly SshOnlyAccount[] = []): RemoteAccount[] {
  return [...accounts.filter((a) => a.hasToken === true && kindOf(providerOf(a)).launch.adapter === 'claude'), ...sshOnly.filter((a) => a.hasToken === true)];
}

/** The account a remote pane can launch with: it exists (a local Claude account or an SSH-only one) and holds a token.
 *  When the user removes an account or its token, the panes that fail this become plain SSH panes (store `demoteFor`). */
export function launchableAccount(accounts: readonly Account[], sshOnly: readonly SshOnlyAccount[], id: string | undefined): RemoteAccount | undefined {
  return id ? tokenAccounts(accounts, sshOnly).find((a) => a.id === id) : undefined;
}

/** The account a remote pane names (`accountId` / `liveAccountId`), with or without a token: a local Claude account or an
 *  SSH-only one. For what the pane SHOWS and for saving its token; launching still needs `tokenAccounts`. */
export function remoteAccountById(accounts: readonly Account[], sshOnly: readonly SshOnlyAccount[], id: string | undefined): RemoteAccount | undefined {
  if (!id) return undefined;
  return accounts.find((a) => a.id === id && kindOf(providerOf(a)).launch.adapter === 'claude') ?? sshOnly.find((a) => a.id === id);
}

/**
 * The pane's spawn spec: the host's own `ssh` arguments (no remote command, no tmux: the remote command is Rust's) and the
 * vault entry NAME of the token. Always rebuilt from the saved host and account, so nothing saved or imported can point a
 * pane at another host or another secret.
 */
export function remoteClaudeSpec(h: Host, r: RemoteClaudePane, policy: HostKeyPolicy = 'confirm'): PaneSpec {
  const args = sshArgs({ ...h, command: undefined, tmux: false }, policy);
  const spec: PaneSpec = {
    program: 'ssh',
    args,
    remoteClaude: { tokenKey: tokenKey(r.accountId), cwd: validRemoteDir(r.cwd) ? r.cwd.trim() : '~', sessionId: r.sessionId },
  };
  if (isTmuxName(r.tmux)) spec.remoteClaude!.tmux = r.tmux;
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
  if (typeof r.accountId !== 'string' || !/^[A-Za-z0-9][A-Za-z0-9_.-]{0,79}$/.test(r.accountId)) return undefined;
  if (typeof r.cwd !== 'string' || !validRemoteDir(r.cwd)) return undefined;
  if (!isRemoteSessionId(r.sessionId)) return undefined;
  const out: RemoteClaudePane = { accountId: r.accountId, cwd: r.cwd.trim(), sessionId: r.sessionId };
  if (isTmuxName(r.tmux)) out.tmux = r.tmux;
  if (out.tmux && typeof r.liveAccountId === 'string' && /^[A-Za-z0-9][A-Za-z0-9_.-]{0,79}$/.test(r.liveAccountId) && r.liveAccountId !== r.accountId) {
    out.liveAccountId = r.liveAccountId;
  }
  return out;
}
