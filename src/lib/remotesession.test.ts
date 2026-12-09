// Remote Claude session options (plan F2): per-pane folder, name and arguments, the server's own login, following the
// conversation from the status line, a new conversation, and the agent variables. node --test.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { SERVER_LOGIN, cleanHostClaude, cleanRemote, isServerLogin, remoteClaudeSpec, tokenAccounts } from './remotelaunch.ts';
import type { RemoteClaudePane } from './remotelaunch.ts';
import { clickOpensClaude, pruneHostClaude, resolveRemote, targetOf } from './hostclaude.ts';
import type { ResolveCtx } from './hostclaude.ts';
import { asksBeforeNew, followBar } from './remotefollow.ts';
import type { BarFacts } from './remotefollow.ts';
import { remoteEnv, remoteEnvIssue } from './agentenv.ts';
import { liveAccountFor } from './tmuxaccount.ts';
import { parseClaudeBar } from './remoteclaude.ts';
import { emptyHost, exportHosts, normalizeHost } from './model.ts';
import type { Account, Host } from './model.ts';
import { buildBackup, parseBackup } from './backup.ts';
import type { BackupState } from './backup.ts';
import { DEFAULTS, NEVER_IMPORTED_KEYS, clampSettings, parseImport } from './settings.ts';
import { isAccountId } from './sshonly.ts';

const SID = '1b4e28ba-2fa1-41d2-883f-0016d3cca427';
const SID2 = '2c5f39cb-3ab2-42e3-994a-1127e4ddb538';
const host = (over: Partial<Host> = {}): Host => ({ ...emptyHost(), id: 'h-1', name: 'srv', host: 'srv.example.com', user: 'dev', ...over });
const remote = (over: Partial<RemoteClaudePane> = {}): RemoteClaudePane => ({ accountId: 'acc-1', cwd: '~/app', sessionId: SID, ...over });

// ---------- F2.1: folder, name and arguments per pane ----------

test('the spec carries the pane\'s arguments (checked) and its folder; never a name', () => {
  const s = remoteClaudeSpec(host(), remote({ args: ['--model=opus', '--dangerously-skip-permissions'], name: 'API work', cwd: '/srv/app' }));
  assert.deepEqual(s.remoteClaude, { tokenKey: 'claude-token:acc-1', cwd: '/srv/app', sessionId: SID, args: ['--model=opus', '--dangerously-skip-permissions'] });
  // A list that fails the rule (edited state.json) is not sent at all: Rust would refuse the launch.
  const bad = remoteClaudeSpec(host(), remote({ args: ['--model=opus', '$(reboot)'] }));
  assert.equal(bad.remoteClaude?.args, undefined);
});

test('cleanRemote keeps valid arguments and a clean name, drops the rest', () => {
  const r = cleanRemote({ ...remote(), args: ['--model=opus'], name: '  API\u202e work\u0007 ' });
  assert.deepEqual(r?.args, ['--model=opus']);
  assert.equal(r?.name, 'API work');
  const r2 = cleanRemote({ ...remote(), args: ['--resume=x'], name: 42 });
  assert.equal(r2?.args, undefined);
  assert.equal(r2?.name, undefined);
  assert.equal(cleanRemote({ ...remote(), name: 'x'.repeat(200) })?.name?.length, 60);
});

test('host default arguments: only a valid list is kept, and they never travel (backup or Export hosts)', () => {
  const h = (extra: Record<string, unknown>): Host => normalizeHost({ ...emptyHost(), id: 'h1', host: 'srv', ...extra } as Host);
  assert.deepEqual(h({ claudeArgs: ['--dangerously-skip-permissions'] }).claudeArgs, ['--dangerously-skip-permissions']);
  for (const bad of [['--model', 'opus'], ['$(id)'], '--model=opus', [], [1]]) assert.equal('claudeArgs' in h({ claudeArgs: bad }), false, JSON.stringify(bad));
  const withArgs = h({ claudeArgs: ['--dangerously-skip-permissions'] });
  assert.ok(!exportHosts([withArgs]).includes('claudeArgs'), 'Export hosts never writes them');
  const state: BackupState = {
    settings: { ...DEFAULTS }, hosts: [withArgs], accounts: [], sshOnlyAccounts: [], accountTags: [],
    customThemes: [], workspaces: [{ id: 'ws-1', name: 'Main', cols: [1], rows: [1], panes: [] }], activeId: 'ws-1', ignoredDirs: [],
  };
  const file = buildBackup(state, { appVersion: 'x' });
  assert.equal('claudeArgs' in file.hosts[0], false, 'not in a backup');
  const parsed = parseBackup(JSON.stringify({ ...file, hosts: [{ ...file.hosts[0], claudeArgs: ['--dangerously-skip-permissions'] }] }));
  assert.ok(parsed.ok);
  if (parsed.ok) assert.equal(parsed.sections.hosts[0].claudeArgs, undefined, 'a hand-edited file cannot set them');
});

// ---------- F2.2: the server's own login ----------

test('the server login is no account id, builds no token entry, and is explicit for Rust', () => {
  assert.equal(isAccountId(SERVER_LOGIN), false, 'no real or imported account can have it');
  assert.ok(isServerLogin(SERVER_LOGIN));
  const s = remoteClaudeSpec(host(), remote({ accountId: SERVER_LOGIN, tmux: 'orch-ab12cd34' }));
  assert.deepEqual(s.remoteClaude, { serverLogin: true, cwd: '~/app', sessionId: SID, tmux: 'orch-ab12cd34' });
  assert.ok(!JSON.stringify(s).includes('claude-token:'), 'no vault entry name');
  // Saved and loaded as such (a pane on the server login is not demoted to a shell on reload).
  assert.equal(cleanRemote(remote({ accountId: SERVER_LOGIN }))?.accountId, SERVER_LOGIN);
  assert.equal(cleanRemote(remote({ accountId: '@other' })), undefined);
  assert.equal(cleanRemote(remote({ tmux: 'orch-ab12cd34', liveAccountId: SERVER_LOGIN }))?.liveAccountId, SERVER_LOGIN);
});

test('the server login as a host default: kept, resolved without any token, never by policy, tag or rotation', () => {
  assert.deepEqual(cleanHostClaude({ server: true }), { server: true });
  assert.equal(cleanHostClaude({ server: 'yes' }), undefined);
  assert.equal(cleanHostClaude({ server: true, tag: 't' }), undefined);
  assert.deepEqual(targetOf({ server: true }), { kind: 'server' });
  assert.deepEqual(pruneHostClaude({ server: true }, new Set(), new Set()), { server: true });
  const ctx: ResolveCtx = { tokenAccounts: [], tags: [], quota: {}, limitedUntil: {}, policy: 'roundRobin', lastRemote: undefined, now: 0 };
  assert.deepEqual(resolveRemote({ kind: 'server' }, ctx), { ok: true, accountId: SERVER_LOGIN });
  assert.deepEqual(resolveRemote({ kind: 'auto' }, ctx), { ok: false, error: 'noToken' }, 'automatic never falls back to it');
  // Rotation and switching candidates come from tokenAccounts only: the server login is never one of them.
  const acc = { id: 'acc-1', name: 'A', dir: 'C:/a', isDefault: false, color: '#fff', provider: 'claude', hasToken: true } as Account;
  assert.ok(!tokenAccounts([acc]).some((a) => a.id === SERVER_LOGIN));
  // A click with no token at all opens Claude only on a host whose default is the server login.
  const s = { remoteClaude: true, hostClickClaude: true };
  assert.equal(clickOpensClaude(s, 0), false);
  assert.equal(clickOpensClaude(s, 0, false, true), true);
  assert.equal(clickOpensClaude({ ...s, remoteClaude: false }, 0, false, true), false, 'same opt-in');
  assert.equal(clickOpensClaude(s, 0, true, true), false, 'Shift is the shell');
});

test('a kept-alive session born with the server login is shown as such, only when allowed', () => {
  assert.equal(liveAccountFor(SERVER_LOGIN, 'acc-1', ['acc-1', SERVER_LOGIN]), SERVER_LOGIN);
  assert.equal(liveAccountFor(SERVER_LOGIN, 'acc-1', ['acc-1']), undefined);
  assert.equal(liveAccountFor('@evil', 'acc-1', ['acc-1', '@evil']), undefined);
});

// ---------- F2.3: following /clear, /resume and /rename ----------

const bar = (over: Partial<BarFacts> = {}): BarFacts => ({ sessionId: null, sessionName: null, cwd: null, projectDir: null, ...over });
const none = { lastName: undefined as string | undefined, openElsewhere: new Set<string>(), retired: new Set<string>() };
/** The same, once an unnamed conversation was reported (the id tests do not look at names). */
const seen = { ...none, lastName: '' };

test('the status line parses the conversation name and folder', () => {
  const b64 = Buffer.from(JSON.stringify({ session_id: SID.toUpperCase(), session_name: ' API\u0007 work ', workspace: { current_dir: '/srv/app/sub', project_dir: '/srv/app' } })).toString('base64');
  const p = parseClaudeBar(b64);
  assert.equal(p?.sessionId, SID);
  assert.equal(p?.sessionName, 'API work');
  assert.equal(p?.cwd, '/srv/app/sub');
  assert.equal(p?.projectDir, '/srv/app');
});

test('a new conversation id is adopted with its folder', () => {
  assert.deepEqual(followBar(remote(), bar({ sessionId: SID2, projectDir: '/srv/other', cwd: '/srv/other/x' }), seen), { sessionId: SID2, cwd: '/srv/other' });
  assert.deepEqual(followBar(remote(), bar({ sessionId: SID2 }), seen), { sessionId: SID2 }, 'no folder reported: the id only');
  assert.deepEqual(followBar(remote({ cwd: '/srv/app' }), bar({ sessionId: SID2, cwd: '/srv/app' }), seen), { sessionId: SID2 });
  assert.deepEqual(followBar(remote(), bar({ sessionId: SID }), seen), {}, 'same id: nothing');
});

test('an id is never adopted from a folder the script refuses, another pane, or one the pane left', () => {
  for (const dir of ['relative/dir', '/srv/$(id)', '/srv/a"b', '~/x']) {
    assert.deepEqual(followBar(remote(), bar({ sessionId: SID2, projectDir: dir }), seen), {}, dir);
  }
  assert.deepEqual(followBar(remote(), bar({ sessionId: SID2 }), { ...seen, openElsewhere: new Set([SID2]) }), {}, 'open in another pane of the host');
  assert.deepEqual(followBar(remote(), bar({ sessionId: SID2 }), { ...seen, retired: new Set([SID2]) }), {}, 'a late report of the old process');
  assert.deepEqual(followBar(remote(), bar({ sessionId: 'not-a-uuid' }), seen), {});
});

test('the name follows /rename, but a name given at opening stays until Claude reports a change', () => {
  // A pane without a name takes the first one Claude reports.
  assert.deepEqual(followBar(remote(), bar({ sessionName: 'Refactor' }), none), { name: 'Refactor', seenName: 'Refactor' });
  // A pane named in the dialog keeps it on the first report (remembered as seen)…
  assert.deepEqual(followBar(remote({ name: 'Mine' }), bar({ sessionName: 'Old' }), none), { seenName: 'Old' });
  // …and follows a later /rename.
  assert.deepEqual(followBar(remote({ name: 'Mine' }), bar({ sessionName: 'New' }), { ...none, lastName: 'Old' }), { name: 'New', seenName: 'New' });
  assert.deepEqual(followBar(remote({ name: 'Mine' }), bar({ sessionName: 'Old' }), { ...none, lastName: 'Old' }), {}, 'unchanged');
  assert.deepEqual(followBar(remote(), bar({ sessionName: '\u0007\u202e' }), none), { seenName: '' }, 'nothing printable: an unnamed conversation');
  assert.deepEqual(followBar(remote(), bar({ sessionName: null }), seen), {}, 'still unnamed: nothing');
  // A pane named in the dialog whose conversation had no name yet follows the first /rename.
  assert.deepEqual(followBar(remote({ name: 'Mine' }), bar({ sessionName: 'First' }), seen), { name: 'First', seenName: 'First' });
  // A name Claude gave goes when the pane moves to an unnamed conversation; a name given in the dialog stays.
  assert.deepEqual(followBar(remote({ name: 'Old' }), bar({ sessionName: null }), { ...none, lastName: 'Old' }), { name: '', seenName: '' });
  assert.deepEqual(followBar(remote({ name: 'Mine' }), bar({ sessionName: null }), { ...none, lastName: 'Old' }), { seenName: '' });
});

// ---------- F2.4: a new conversation ----------

test('a new conversation asks first only when Claude works or a remote pane cannot say', () => {
  assert.equal(asksBeforeNew({ running: true, status: 'busy', remote: false }), true);
  assert.equal(asksBeforeNew({ running: true, status: 'idle', remote: false }), false);
  assert.equal(asksBeforeNew({ running: true, status: 'waiting', remote: true }), false);
  assert.equal(asksBeforeNew({ running: true, status: undefined, remote: true }), true, 'no Claude status on the host');
  assert.equal(asksBeforeNew({ running: true, status: undefined, remote: false }), false);
  assert.equal(asksBeforeNew({ running: false, status: 'busy', remote: true }), false, 'nothing runs');
});

// ---------- F2.6: agent variables ----------

test('agent variables for a server: the global ones under the account\'s, checked like Rust checks them', () => {
  const global = [{ key: 'F2_A', value: 'one' }, { key: 'F2_B', value: 'global' }, { key: 'PATH', value: '/evil' }, { key: 'ANTHROPIC_API_KEY', value: 'k' }];
  const account = [{ key: 'F2_B', value: 'account' }, { key: 'LD_PRELOAD', value: '/x.so' }, { key: 'F2_C', value: 'é' }];
  assert.deepEqual(remoteEnv(global, account, true), [['F2_A', 'one'], ['F2_B', 'account']]);
  assert.deepEqual(remoteEnv(global, undefined, false), [['F2_A', 'one'], ['F2_B', 'global'], ['ANTHROPIC_API_KEY', 'k']], 'the server login may take an API key');
  for (const k of ['PATH', 'path', 'CLAUDE_CODE_OAUTH_TOKEN', 'CLAUDE_CONFIG_DIR', 'BASH_ENV', 'IFS', 'UID', 'NODE_OPTIONS', 'ORCHESTRA_X', 'SSH_AUTH_SOCK', 'TMUX_TMPDIR', 'HISTFILE', 'T', 'CL']) {
    assert.equal(remoteEnvIssue(k, 'v', false), 'reserved', k);
  }
  assert.equal(remoteEnvIssue('1X', 'v', false), 'name');
  assert.equal(remoteEnvIssue('ANTHROPIC_AUTH_TOKEN', 'v', true), 'credential');
  for (const v of ['a\u0003b', 'a\rb', 'a\tb', 'é', 'x'.repeat(1000)]) assert.equal(remoteEnvIssue('F2', v, false), 'value', JSON.stringify(v.slice(0, 5)));
  assert.equal(remoteEnvIssue('F2', 'a b $(id) `x` "q"', false), null, 'printable ASCII is data, never evaluated');
  const many = Array.from({ length: 70 }, (_, i) => ({ key: `V${i}`, value: 'x' }));
  assert.equal(remoteEnv(many, undefined, false).length, 64);
});

test('sending agent variables to servers is off by default, never imported, never exported', () => {
  assert.equal(DEFAULTS.remoteAgentEnv, false);
  assert.equal(clampSettings({ remoteAgentEnv: 'yes' }).remoteAgentEnv, false);
  assert.ok((NEVER_IMPORTED_KEYS as readonly string[]).includes('remoteAgentEnv'));
  const r = parseImport(JSON.stringify({ remoteAgentEnv: true, fontSize: 15 }), { ...DEFAULTS });
  assert.ok(r.ok);
  if (r.ok) assert.equal(r.settings.remoteAgentEnv, false);
  const state: BackupState = {
    settings: { ...DEFAULTS, remoteAgentEnv: true }, hosts: [], accounts: [], sshOnlyAccounts: [], accountTags: [],
    customThemes: [], workspaces: [{ id: 'ws-1', name: 'Main', cols: [1], rows: [1], panes: [] }], activeId: 'ws-1', ignoredDirs: [],
  };
  assert.equal('remoteAgentEnv' in buildBackup(state, { appVersion: 'x' }).settings, false);
});
