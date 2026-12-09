import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  cleanRemote, isRemoteSessionId, nextRemoteSession, remoteClaudeSpec, remoteDirOf, tokenAccounts, tokenKey, validRemoteDir, validToken,
} from './remotelaunch.ts';
import type { RemoteClaudePane } from './remotelaunch.ts';
import { emptyHost, normalizeAccounts, normalizeHost } from './model.ts';
import type { Account, Host } from './model.ts';

const SID = '1b4e28ba-2fa1-41d2-883f-0016d3cca427';
const CANARY = 'sk-ant-oat01-CANARYdummyTOKENnotREAL_0123456789';

const host = (over: Partial<Host> = {}): Host => ({ ...emptyHost(), id: 'h-1', name: 'srv', host: 'srv.example.com', user: 'dev', ...over });
const remote = (over: Partial<RemoteClaudePane> = {}): RemoteClaudePane => ({ accountId: 'acc-1', cwd: '~/app', sessionId: SID, ...over });
const acc = (id: string, over: Partial<Account> = {}): Account => ({ id, name: id, dir: `C:/u/.claude-${id}`, isDefault: false, color: '#fff', provider: 'claude', ...over });

test('the spec carries only the vault entry NAME, the host args and no remote command', () => {
  const s = remoteClaudeSpec(host({ port: 2222, command: 'htop', tmux: true }), remote());
  assert.equal(s.program, 'ssh');
  assert.deepEqual(s.remoteClaude, { tokenKey: 'claude-token:acc-1', cwd: '~/app', sessionId: SID });
  assert.equal(s.args[s.args.length - 1], 'dev@srv.example.com', 'destination last: Rust appends the remote command');
  assert.ok(!s.args.includes('-t'), 'no host remote command or tmux: the remote command is Rust\'s');
  assert.ok(!s.args.some((a) => a.includes('htop') || a.includes('tmux')));
  assert.ok(!JSON.stringify(s).includes('sk-ant'), 'never a token');
});

test('the spec keeps the host vault askpass NAME for password hosts', () => {
  const s = remoteClaudeSpec(host({ authMethod: 'password', hasPassword: true }), remote());
  assert.deepEqual(s.env, { ORCHESTRA_ASKPASS_KEY: 'host:h-1:password' });
});

test('an invalid folder falls back to ~ (never reaches Rust as is)', () => {
  assert.equal(remoteClaudeSpec(host(), remote({ cwd: '/srv/$(reboot)' })).remoteClaude?.cwd, '~');
  assert.equal(remoteDirOf(host({ claudeDir: '~/x"y' })), '~');
  assert.equal(remoteDirOf(host({ claudeDir: ' /srv/app ' })), '/srv/app');
  assert.equal(remoteDirOf(host()), '~');
});

test('token and folder rules match Rust', () => {
  assert.ok(validToken(CANARY));
  assert.ok(validToken(`  ${CANARY}\n`), 'pasted with spaces around');
  for (const bad of ['short', 'with space in the middle 0123456789', 'x$0123456789abcdefghijk', `${CANARY}\n${CANARY}`, 'a'.repeat(1001), 'sk-ant-api03-0123456789abcdefghij']) {
    assert.ok(!validToken(bad), bad);
  }
  for (const ok of ['~', '~/a b', '/srv/app']) assert.ok(validRemoteDir(ok), ok);
  for (const bad of ['', 'rel', '~/a\'b', '/a"b', '/a$b', '/a`b', '/a\\b', '/a!b', '/a\nb']) assert.ok(!validRemoteDir(bad), JSON.stringify(bad));
  assert.equal(tokenKey('acc-1'), 'claude-token:acc-1');
});

test('only Claude accounts holding a token are offered', () => {
  const list = [acc('a', { hasToken: true }), acc('b'), acc('c', { hasToken: true, provider: 'codex' })];
  assert.deepEqual(tokenAccounts(list).map((a) => a.id), ['a']);
});

test('hasToken survives a reload only as `true` on Claude accounts', () => {
  const out = normalizeAccounts([
    { id: 'a', name: 'a', dir: 'C:/a', isDefault: false, color: '#fff', hasToken: true },
    { id: 'b', name: 'b', dir: 'C:/b', isDefault: false, color: '#fff', hasToken: 'yes' },
    { id: 'c', name: 'c', dir: 'C:/c', isDefault: false, color: '#fff', provider: 'codex', hasToken: true },
  ]);
  assert.deepEqual(out.map((a) => a.hasToken), [true, undefined, undefined]);
});

test('a host claudeDir is kept only when valid', () => {
  assert.equal(normalizeHost({ ...host(), claudeDir: '~/app' }).claudeDir, '~/app');
  assert.equal(normalizeHost({ ...host(), claudeDir: '~/a`id`' }).claudeDir, undefined);
  assert.equal(normalizeHost({ ...host(), claudeDir: '~' }).claudeDir, undefined);
});

test('next session: same id unless ended by the user or resuming is off', () => {
  const r = remote();
  const rand = () => '00000000-0000-4000-8000-000000000001';
  assert.equal(nextRemoteSession(r, { setting: true, ended: false }, rand), r);
  assert.equal(nextRemoteSession(r, { setting: true, ended: true }, rand).sessionId, rand());
  assert.equal(nextRemoteSession(r, { setting: false, ended: false }, rand).sessionId, rand());
  assert.equal(nextRemoteSession(remote({ sessionId: 'bad' }), { setting: true, ended: false }, rand).sessionId, rand());
  assert.ok(isRemoteSessionId(nextRemoteSession(remote({ sessionId: 'bad' }), { setting: true, ended: false }).sessionId));
});

test('a saved remote field is validated', () => {
  assert.deepEqual(cleanRemote(remote()), remote());
  assert.equal(cleanRemote({ ...remote(), accountId: 'a b' }), undefined);
  assert.equal(cleanRemote({ ...remote(), cwd: '/$x' }), undefined);
  assert.equal(cleanRemote({ ...remote(), sessionId: '../x' }), undefined);
  assert.equal(cleanRemote(null), undefined);
  // Unknown fields (a token someone put there) are dropped.
  assert.deepEqual(Object.keys(cleanRemote({ ...remote(), token: CANARY })!).sort(), ['accountId', 'cwd', 'sessionId']);
});

test('a saved or duplicated workspace keeps a remote Claude pane, never its token entry name or spawn part', async () => {
  const { toSaved, fromSaved } = await import('./savedws.ts');
  const pane = {
    id: 't-1', col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'ssh' as const, icon: 'bot', title: 'Claude · a @ srv', ref: 'h-1',
    remote: remote(),
    spec: { program: 'ssh', args: ['dev@srv'], remoteClaude: { tokenKey: tokenKey('acc-1'), cwd: '~', sessionId: SID } },
  };
  const saved = toSaved({ id: 'ws', name: 'W', cols: [1], rows: [1], panes: [pane] }, { name: 'W', sessions: true });
  const json = JSON.stringify(saved);
  assert.ok(!json.includes('claude-token:') && !json.includes('remoteClaude'), json);
  const back = fromSaved(saved, 'W');
  assert.equal(back.panes[0].remote?.accountId, remote().accountId, 'the remote pane survives (rebuilt from its saved host at launch)');
  assert.equal(back.panes[0].spec.remoteClaude, undefined, 'no token entry name until the store rebuilds the spec');
});
