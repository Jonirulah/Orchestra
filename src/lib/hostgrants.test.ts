import { test } from 'node:test';
import assert from 'node:assert/strict';
import { anyDrop, applyDrops, mergeDrops, hostEditDrops, lostGrants, NO_DROPS, sameDestination, secretsInUse, staleAfterImport } from './hostgrants.ts';
import type { Host } from './model.ts';

const base = (extra: Partial<Host> = {}): Host => ({
  id: 'h1', name: 'web', tags: [], host: 'web.example.com', user: 'deploy', port: 2222, authMethod: 'password',
  hasPassword: true, agentAccess: 'full', claudeStatus: true, ...extra,
});
const ALL = { destination: true, password: true, passphrase: true, access: true, claudeStatus: true };

test('same destination: cosmetic differences do not count', () => {
  assert.ok(sameDestination(base(), base({ name: 'renamed', group: 'x', color: '#fff', notes: 'n', tags: ['a'], agentAccess: 'none', identityFile: 'k' })));
  assert.ok(sameDestination(base({ host: ' WEB.example.com. ' }), base()));
  assert.ok(sameDestination(base({ proxyJump: ' ' }), base({ proxyJump: undefined })));
  assert.ok(sameDestination(base({ user: ' deploy ' }), base()));
});

test('same destination: host, user (case-sensitive), port, access method or jump host change it', () => {
  assert.ok(!sameDestination(base(), base({ host: 'evil.example.com' })));
  assert.ok(!sameDestination(base(), base({ user: 'Deploy' })));
  assert.ok(!sameDestination(base(), base({ user: undefined })));
  assert.ok(!sameDestination(base(), base({ port: 22 })));
  assert.ok(!sameDestination(base(), base({ authMethod: 'key' })));
  assert.ok(!sameDestination(base(), base({ proxyJump: 'me@bastion' })));
  assert.ok(!sameDestination(base({ proxyJump: 'me@bastion' }), base({ proxyJump: 'me@other' })));
});

test('same destination: no port is not port 22 (an ~/.ssh/config alias may set another one)', () => {
  assert.ok(!sameDestination(base({ port: undefined }), base({ port: 22 })));
});

test('edit: a new host drops nothing', () => {
  assert.deepEqual(hostEditDrops(undefined, base()), NO_DROPS);
  assert.ok(!anyDrop(NO_DROPS));
});

test('edit: a change that keeps the destination drops nothing', () => {
  const d = hostEditDrops(base(), base({ name: 'x', notes: 'y', agentAccess: 'read', tmux: true }));
  assert.deepEqual(d, NO_DROPS);
});

test('edit: every destination field drops both secrets, the agent access and Claude status', () => {
  for (const change of [{ host: 'other' }, { user: 'root' }, { port: 22 }, { authMethod: 'key' as const }, { proxyJump: 'j@b' }]) {
    assert.deepEqual(hostEditDrops(base(), base(change)), ALL, JSON.stringify(change));
  }
});

test('edit: access already none and Claude status off are not reported as dropped', () => {
  const old = base({ agentAccess: 'none', claudeStatus: undefined });
  assert.deepEqual(hostEditDrops(old, { ...old, host: 'other' }), { ...ALL, access: false, claudeStatus: false });
});

test('edit: another key file drops only the key passphrase', () => {
  const old = base({ authMethod: 'key', hasPassword: undefined, hasPassphrase: true, identityFile: 'C:/k/a' });
  assert.deepEqual(hostEditDrops(old, { ...old, identityFile: 'C:/k/b' }), { ...NO_DROPS, passphrase: true });
  assert.deepEqual(hostEditDrops(old, { ...old, identityFile: undefined }), { ...NO_DROPS, passphrase: true });
  assert.deepEqual(hostEditDrops(old, { ...old, identityFile: ' C:/k/a ' }), NO_DROPS);
});

test('apply: dropped flags go, access goes to none, Claude status off; the input is not mutated', () => {
  const next = base({ host: 'other', hasPassphrase: true });
  const out = applyDrops(next, hostEditDrops(base(), next));
  assert.equal(out.hasPassword, undefined);
  assert.equal(out.hasPassphrase, undefined);
  assert.equal(out.agentAccess, 'none');
  assert.equal(out.claudeStatus, undefined);
  assert.equal(next.agentAccess, 'full');
  assert.equal(next.hasPassword, true);
});

test('apply: a new key file keeps the password, the access and Claude status', () => {
  const old = base({ authMethod: 'key', hasPassword: undefined, hasPassphrase: true, identityFile: 'a' });
  const next = { ...old, identityFile: 'b' };
  const out = applyDrops(next, hostEditDrops(old, next));
  assert.equal(out.hasPassphrase, undefined);
  assert.equal(out.agentAccess, 'full');
  assert.equal(out.claudeStatus, true);
});

test('apply: no drops = the same host', () => {
  assert.deepEqual(applyDrops(base(), NO_DROPS), base());
});

test('lost grants: only what the old host really held', () => {
  const plain = base({ hasPassword: undefined, agentAccess: 'none', claudeStatus: undefined });
  assert.ok(!lostGrants(plain, hostEditDrops(plain, { ...plain, host: 'other' }))); // only orphan entries: nothing to tell
  assert.ok(lostGrants(base(), hostEditDrops(base(), base({ host: 'other' }))));
  assert.ok(lostGrants(plain, hostEditDrops(plain, { ...plain, agentAccess: 'none' })) === false);
});

test('secrets in use: only the entry each host uses now (flag and access method)', () => {
  const hosts = [
    base({ id: 'a' }),
    base({ id: 'b', authMethod: 'key', hasPassword: undefined, hasPassphrase: true }),
    base({ id: 'c', hasPassword: undefined }),
    base({ id: 'd', authMethod: 'agent', hasPassword: true }), // a stray flag of an unused method does not count
  ];
  assert.deepEqual(secretsInUse(hosts), ['host:a:password', 'host:b:passphrase']);
});

test('stale after import: same host keeps its entries; another destination, another key file or a new id do not', () => {
  const before = [base({ id: 'same' }), base({ id: 'moved' }), base({ id: 'key', authMethod: 'key', identityFile: 'a', hasPassword: undefined, hasPassphrase: true })];
  const after = [base({ id: 'same', name: 'renamed' }), base({ id: 'moved', host: 'elsewhere' }), base({ id: 'key', authMethod: 'key', identityFile: 'b', hasPassword: undefined }), base({ id: 'new' })];
  assert.deepEqual(staleAfterImport(before, after), [
    'host:moved:password', 'host:moved:passphrase', 'host:key:passphrase', 'host:new:password', 'host:new:passphrase',
  ]);
  // What the encrypted import just wrote for the new destination stays.
  assert.deepEqual(staleAfterImport(before, after, ['host:moved:password', 'host:new:passphrase']), [
    'host:moved:passphrase', 'host:key:passphrase', 'host:new:password',
  ]);
  // Hosts only in `before` (removed by Replace) keep their entries: the safety copy can bring them back.
  assert.deepEqual(staleAfterImport(before, []), []);
});

test('merge drops: what a failed attempt still owes is kept for the next one', () => {
  const owed = { ...NO_DROPS, destination: true, password: true, passphrase: true };
  assert.deepEqual(mergeDrops(owed, NO_DROPS), owed); // second attempt: the saved host already has the new address
  assert.deepEqual(mergeDrops(NO_DROPS, { ...NO_DROPS, passphrase: true }), { ...NO_DROPS, passphrase: true });
});

test('same destination: a port saved as text is the same port', () => {
  assert.ok(sameDestination(base({ port: '2222' as unknown as number }), base()));
});
