// An account's own Claude login on an SSH host (plan F6.1): which sign-in a remote pane uses, what Orchestra may pick by itself,
// and where the host's choice travels (never in a plain backup or export; the encrypted restore only through its opt-in).
// Planted-bug mindset: each guard has a case that must NOT happen.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  autoRemoteAccounts, cleanClaudeLogins, cleanRemote, hostLogin, launchableAccount, loginLost, loginReady, remoteAccounts,
  markAtLaunch, markFromReport, remoteClaudeSpec, signInOf, HOST_LOGINS_MAX, SERVER_LOGIN,
} from './remotelaunch.ts';
import type { RemoteClaudePane } from './remotelaunch.ts';
import { exportHosts, normalizeHost } from './model.ts';
import type { Account, Host, Pane, Workspace } from './model.ts';
import type { SshOnlyAccount } from './sshonly.ts';
import { applyDrops, hostEditDrops } from './hostgrants.ts';
import { ALL_PICKS, buildBackup, mergeBackup, parseBackup, replaceFromBackup, serializeBackup } from './backup.ts';
import type { BackupState } from './backup.ts';
import { finishImport, trustPlan } from './trustrestore.ts';
import { DEFAULTS } from './settings.ts';
import { remoteEnvIssue } from './agentenv.ts';

const SID = '1b4e28ba-2fa1-41d2-883f-0016d3cca427';
const host = (id: string, extra: Partial<Host> = {}): Host => normalizeHost({ id, name: id, host: `${id}.example.com`, user: 'me', tags: [], authMethod: 'agent', agentAccess: 'none', ...extra } as Host);
const acc = (id: string, extra: Partial<Account> = {}): Account => ({ id, name: id, dir: `C:\\Users\\me\\.claude-${id}`, isDefault: false, color: '#ffffff', provider: 'claude', ...extra });
const ssh = (id: string, extra: Partial<SshOnlyAccount> = {}): SshOnlyAccount => ({ id, name: id, color: '#ffffff', provider: 'claude', sshOnly: true, ...extra });
const pane = (r: RemoteClaudePane): RemoteClaudePane => r;

test('the host list of own logins: valid ids only, once each (as vault names), capped', () => {
  assert.equal(cleanClaudeLogins(undefined), undefined);
  assert.equal(cleanClaudeLogins('acc-1'), undefined);
  assert.equal(cleanClaudeLogins([]), undefined);
  assert.deepEqual(cleanClaudeLogins(['acc-1', 'ACC-1', '../x', '-x', '', 5, '@server', 'b.c_d']), ['acc-1', 'b.c_d']);
  const many = Array.from({ length: HOST_LOGINS_MAX + 20 }, (_, i) => `a${i}`);
  assert.equal(cleanClaudeLogins(many)?.length, HOST_LOGINS_MAX);
});

test('which sign-in a pane uses: the server login, the host-ticked own login (over a token), or the token', () => {
  const h = host('h1', { claudeLogins: ['acc-l'] });
  assert.equal(signInOf(h, SERVER_LOGIN), 'server');
  assert.equal(signInOf(h, 'acc-l'), 'login');
  assert.equal(signInOf(h, 'ACC-L'), 'login', 'compared as vault names');
  assert.equal(signInOf(h, 'acc-t'), 'token');
  assert.equal(signInOf(undefined, 'acc-l'), 'token');
  assert.equal(hostLogin(h, SERVER_LOGIN), false);
});

test('accounts a remote pane can use: token holders, plus the own logins its host ticks (with or without a token)', () => {
  const accounts = [acc('acc-t', { hasToken: true }), acc('acc-l'), acc('acc-x'), { ...acc('codex-1'), provider: 'codex' } as Account];
  const only = [ssh('ssh-t', { hasToken: true }), ssh('ssh-l'), ssh('ssh-x')];
  const h = host('h1', { claudeLogins: ['acc-l', 'ssh-l', 'codex-1'] });
  assert.deepEqual(remoteAccounts(accounts, only, h).map((a) => a.id), ['acc-t', 'acc-l', 'ssh-t', 'ssh-l'], 'never a Codex account');
  assert.deepEqual(remoteAccounts(accounts, only).map((a) => a.id), ['acc-t', 'ssh-t'], 'no host: tokens only');
  assert.deepEqual(remoteAccounts(accounts, only, host('h2')).map((a) => a.id), ['acc-t', 'ssh-t'], 'another host: tokens only');
  assert.equal(launchableAccount(accounts, only, 'acc-l', h)?.id, 'acc-l');
  assert.equal(launchableAccount(accounts, only, 'acc-l', host('h2')), undefined);
  assert.equal(launchableAccount(accounts, only, 'acc-x', h), undefined);
});

test('Orchestra picks an own login by itself only once it was seen working on that host', () => {
  const accounts = [acc('acc-t', { hasToken: true }), acc('acc-l', { hasToken: true })];
  const h = host('h1', { claudeLogins: ['acc-l'] });
  assert.deepEqual(autoRemoteAccounts(accounts, [], h).map((a) => a.id), ['acc-t'], 'its token does not count here: it runs its login');
  const ready = host('h1', { claudeLogins: ['acc-l'], claudeLoginsReady: ['acc-l'] });
  assert.equal(loginReady(ready, 'acc-l'), true);
  assert.deepEqual(autoRemoteAccounts(accounts, [], ready).map((a) => a.id), ['acc-t', 'acc-l']);
  // A ready mark without the login is dropped on load.
  assert.equal(host('h1', { claudeLoginsReady: ['acc-l'] }).claudeLoginsReady, undefined);
  assert.deepEqual(host('h1', { claudeLogins: ['a1', 'a2'], claudeLoginsReady: ['a2', 'zz'] }).claudeLoginsReady, ['a2']);
});

test('the spawn spec carries exactly one sign-in, and a lost own login carries none (Rust refuses it)', () => {
  const r = pane({ accountId: 'acc-l', cwd: '~/app', sessionId: SID });
  const h = host('h1', { claudeLogins: ['acc-l'] });
  const login = remoteClaudeSpec(h, r).remoteClaude!;
  assert.equal(login.loginAccount, 'acc-l');
  assert.equal(login.tokenKey, undefined);
  assert.equal(login.serverLogin, undefined);
  const tok = remoteClaudeSpec(host('h1'), r).remoteClaude!;
  assert.equal(tok.tokenKey, 'claude-token:acc-l');
  assert.equal(tok.loginAccount, undefined);
  const server = remoteClaudeSpec(h, { ...r, accountId: SERVER_LOGIN }).remoteClaude!;
  assert.deepEqual([server.serverLogin, server.tokenKey, server.loginAccount], [true, undefined, undefined]);
  // The pane last ran with its own login there, and the host no longer lists it: no token, no sign-in at all.
  const marked = { ...r, loginOf: 'acc-l' };
  assert.equal(loginLost(host('h1'), marked), true);
  const lost = remoteClaudeSpec(host('h1'), marked).remoteClaude!;
  assert.deepEqual([lost.tokenKey, lost.loginAccount, lost.serverLogin], [undefined, undefined, undefined]);
  // A mark of another account (it was switched since) is not a loss: the new account uses its own sign-in.
  assert.equal(loginLost(host('h1'), { ...r, loginOf: 'acc-z' }), false);
  assert.equal(remoteClaudeSpec(h, marked).remoteClaude!.loginAccount, 'acc-l');
});

test('the mark says what a launch or a session really runs with, never what the host ticks now', () => {
  const r = { accountId: 'acc-l', cwd: '~/app', sessionId: SID };
  // A plain pane: set by the launch that carries the account's own login, cleared by one that carries its token.
  assert.equal(markAtLaunch(r, { loginAccount: 'acc-l' }), 'acc-l');
  assert.equal(markAtLaunch({ ...r, loginOf: 'acc-l' }, { tokenKey: 'claude-token:acc-l' }), undefined);
  assert.equal(markAtLaunch({ ...r, loginOf: 'acc-l' }, { serverLogin: true }), undefined);
  // A refused launch (no sign-in: the login was lost) keeps failing closed.
  assert.equal(markAtLaunch({ ...r, loginOf: 'acc-l' }, {}), 'acc-l');
  // A kept-alive pane does not learn it from the launch: the session may be reattached with whatever it was born with.
  assert.equal(markAtLaunch({ ...r, tmux: 'orch-abcd1234' }, { loginAccount: 'acc-l' }), undefined);
  assert.equal(markAtLaunch({ ...r, tmux: 'orch-abcd1234', loginOf: 'acc-l' }, { tokenKey: 'claude-token:acc-l' }), 'acc-l');
  // ... it learns it from the session's report: only that account's own login.
  assert.equal(markFromReport(r, 'acc-l', true), 'acc-l');
  assert.equal(markFromReport(r, 'acc-l', false), undefined, 'a session born with the token');
  assert.equal(markFromReport(r, 'acc-z', true), undefined, 'another account');
  assert.equal(markFromReport({ accountId: SERVER_LOGIN }, SERVER_LOGIN, true), undefined);
  assert.equal(markFromReport(r, null, true), undefined);
});

test('the pane mark survives saving only when it names the pane account', () => {
  const base = { accountId: 'acc-l', cwd: '~/app', sessionId: SID };
  assert.equal(cleanRemote({ ...base, loginOf: 'acc-l' })?.loginOf, 'acc-l');
  assert.equal(cleanRemote({ ...base, loginOf: 'acc-z' })?.loginOf, undefined);
  assert.equal(cleanRemote({ ...base, loginOf: '../x' })?.loginOf, undefined);
  assert.equal(cleanRemote({ ...base, accountId: SERVER_LOGIN, loginOf: SERVER_LOGIN })?.loginOf, undefined);
});

test('a new destination drops the own logins (they were chosen for the old server); the same one keeps them', () => {
  const old = host('h1', { claudeLogins: ['acc-l'], claudeLoginsReady: ['acc-l'] });
  const moved = applyDrops({ ...old, host: 'other.example.com' }, hostEditDrops(old, { ...old, host: 'other.example.com' }));
  assert.equal(moved.claudeLogins, undefined);
  assert.equal(moved.claudeLoginsReady, undefined);
  const same = applyDrops({ ...old, name: 'renamed' }, hostEditDrops(old, { ...old, name: 'renamed' }));
  assert.deepEqual(same.claudeLogins, ['acc-l']);
});

test('the folder variable of a login launch is reserved, and other credentials are refused next to it', () => {
  for (const n of ['O', 'C', 'o']) assert.equal(remoteEnvIssue(n, 'x', false), 'reserved', n);
  assert.equal(remoteEnvIssue('ANTHROPIC_API_KEY', 'x', true), 'credential');
});

// ---------- where the choice travels ----------

function source(): BackupState {
  const ws: Workspace = { id: 'ws-1', name: 'Work', cols: [1], rows: [1], panes: [{
    id: 't-r', col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'ssh', icon: 'bot', title: 'x', ref: 'h-srv',
    spec: { program: 'ssh', args: ['me@x'] }, remote: { accountId: 'ssh-l', cwd: '~/app', sessionId: SID, loginOf: 'ssh-l' },
  } as Pane] };
  return {
    settings: { ...DEFAULTS, remoteClaude: true }, hosts: [host('h-srv', { claudeLogins: ['ssh-l'], claudeLoginsReady: ['ssh-l'] })],
    accounts: [], sshOnlyAccounts: [ssh('ssh-l')], customThemes: [], workspaces: [ws], activeId: 'ws-1', ignoredDirs: [],
  };
}
const emptyPc = (): BackupState => ({ settings: { ...DEFAULTS }, hosts: [], accounts: [], sshOnlyAccounts: [], customThemes: [], workspaces: [{ id: 'ws-0', name: 'Main', cols: [1], rows: [1], panes: [] }], activeId: 'ws-0', ignoredDirs: [] });

test('never in Export hosts or a plain backup; the full backup carries it only in its trust block', () => {
  assert.ok(!exportHosts(source().hosts).includes('claudeLogins'));
  const plain = serializeBackup(buildBackup(source(), { appVersion: 't' }));
  assert.ok(!plain.includes('claudeLogins') && !plain.includes('claudeLoginsReady'), plain);
  const full = serializeBackup(buildBackup(source(), { appVersion: 't', full: true }));
  assert.ok(!full.includes('claudeLoginsReady'), 'what this computer saw never travels');
  const r = parseBackup(full, { full: true });
  assert.ok(r.ok);
  assert.equal(r.sections.hosts[0].claudeLogins, undefined, 'the host itself comes in without it');
  assert.deepEqual(r.sections.trust?.hosts['h-srv']?.claudeLogins, ['ssh-l']);
  assert.equal(r.sections.workspaces[0].panes[0].remote?.loginOf, 'ssh-l');
  // A plain read of a full file brings none of it.
  const p = parseBackup(full);
  assert.ok(p.ok);
  assert.equal(p.sections.trust, undefined);
});

test('the encrypted restore: listed, applied only with the opt-in, mapped to the accounts here; its panes stay remote', () => {
  const sections = (() => { const r = parseBackup(serializeBackup(buildBackup(source(), { appVersion: 't', full: true })), { full: true }); assert.ok(r.ok); return r.sections; })();
  const r = mergeBackup(emptyPc(), sections, ALL_PICKS);
  const plan = trustPlan(r, sections, ALL_PICKS, []);
  const item = plan.items.find((i) => i.kind === 'hostLogins');
  assert.ok(item && item.kind === 'hostLogins' && item.accounts.includes('ssh-l'), JSON.stringify(plan.items));
  const hostId = r.hostMap['h-srv'];
  const accId = r.origin.accMap['ssh-l'];
  assert.deepEqual(plan.hosts[hostId]?.claudeLogins, [accId]);
  // With the opt-in: the host signs it in, and the pane (no token written) stays a remote pane, held until clicked.
  const st = finishImport(r, { plan, tokens: [] });
  assert.deepEqual(st.hosts.find((h) => h.id === hostId)?.claudeLogins, [accId]);
  const p = st.workspaces.flatMap((w) => w.panes).find((x) => x.ref === hostId)!;
  assert.equal(p.remote?.accountId, accId);
  assert.equal(p.remote?.loginOf, accId, 'the mark follows the account id');
  assert.equal(p.held, 'imported');
  // Without it: no login on the host, and the pane is a plain SSH pane (it would otherwise need a token it does not have).
  const off = finishImport(r, { plan: null, tokens: [] });
  assert.equal(off.hosts.find((h) => h.id === hostId)?.claudeLogins, undefined);
  assert.equal(off.workspaces.flatMap((w) => w.panes).find((x) => x.ref === hostId)?.remote, undefined);
});

test('the restore plan never lists an account that did not come with the file, nor a non-Claude one, nor any without the accounts section', () => {
  const src = source();
  src.accounts = [{ ...acc('cx-1'), provider: 'codex', dir: 'C:\Users\me\.codex-cx' } as Account];
  const sections = (() => { const r = parseBackup(serializeBackup(buildBackup(src, { appVersion: 't', full: true })), { full: true }); assert.ok(r.ok); return r.sections; })();
  sections.trust!.hosts['h-srv'].claudeLogins = ['ssh-l', 'someone-else', 'cx-1'];
  const r = mergeBackup(emptyPc(), sections, ALL_PICKS);
  const plan = trustPlan(r, sections, ALL_PICKS, []);
  assert.deepEqual(plan.hosts[r.hostMap['h-srv']]?.claudeLogins, [r.origin.accMap['ssh-l']]);
  const noAcc = { ...ALL_PICKS, accounts: false };
  const r2 = mergeBackup(emptyPc(), sections, noAcc);
  assert.equal(trustPlan(r2, sections, noAcc, []).items.some((i) => i.kind === 'hostLogins'), false);
});

test('a replace never drops an SSH-only account that a host here signs in with its own login', () => {
  const here = source(); // ssh-l: no token, signed in on h-srv
  const other = source();
  other.sshOnlyAccounts = [ssh('ssh-other')];
  const file = (() => { const r = parseBackup(serializeBackup(buildBackup(other, { appVersion: 't' }))); assert.ok(r.ok); return r.sections; })();
  const r = replaceFromBackup(here, file, ALL_PICKS);
  assert.ok(r.state.sshOnlyAccounts?.some((a) => a.id === 'ssh-l'), JSON.stringify(r.state.sshOnlyAccounts));
});

test('a replace keeps the own logins of a host that stays the same server', () => {
  const here = source();
  const file = (() => { const r = parseBackup(serializeBackup(buildBackup(here, { appVersion: 't' }))); assert.ok(r.ok); return r.sections; })();
  const r = replaceFromBackup(here, file, ALL_PICKS);
  assert.deepEqual(r.state.hosts.find((h) => h.id === 'h-srv')?.claudeLogins, ['ssh-l']);
  // The file moved the host elsewhere: not kept.
  file.hosts[0] = { ...file.hosts[0], host: 'elsewhere.example.com' };
  const r2 = replaceFromBackup(here, file, ALL_PICKS);
  assert.equal(r2.state.hosts.find((h) => h.id === 'h-srv')?.claudeLogins, undefined);
});
