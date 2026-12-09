import { test } from 'node:test';
import assert from 'node:assert/strict';
import { cleanSameAs, pruneSameAs, quotaGroup, quotaGroups, relinkWithout, remapSameAs, sameSubscription, shareMarks, shareQuota } from './subgroups.ts';

const NOW = 1_800_000_000;

test('links are read as undirected, transitive groups in list order', () => {
  const accs = [{ id: 'a', sameAs: 'b' }, { id: 'b' }, { id: 'c', sameAs: 'b' }, { id: 'd' }, { id: 'e', sameAs: 'd' }];
  assert.deepEqual(quotaGroup(accs, 'c'), ['a', 'b', 'c']);
  assert.deepEqual(quotaGroup(accs, 'b'), ['a', 'b', 'c']);
  assert.deepEqual(quotaGroup(accs, 'd'), ['d', 'e']);
  assert.deepEqual(quotaGroups(accs), [['a', 'b', 'c'], ['d', 'e']]);
  assert.deepEqual(sameSubscription(accs, 'a'), ['b', 'c']);
});

test('a link to an unknown account or to itself makes no group', () => {
  const accs = [{ id: 'a', sameAs: 'gone' }, { id: 'b', sameAs: 'b' }, { id: 'c' }];
  assert.deepEqual(quotaGroup(accs, 'a'), ['a']);
  assert.deepEqual(quotaGroup(accs, 'b'), ['b']);
  assert.deepEqual(quotaGroups(accs), []);
  assert.deepEqual(sameSubscription(accs, 'a'), []);
  // An id that is not in the list at all is its own group.
  assert.deepEqual(quotaGroup(accs, 'zz'), ['zz']);
});

test('cleanSameAs keeps only a simple id that is not the account itself', () => {
  assert.equal(cleanSameAs('acc-1', 'acc-2'), 'acc-1');
  assert.equal(cleanSameAs('acc-1', 'acc-1'), undefined);
  for (const bad of ['', ' acc', '-x', 'a b', 'a/b', 42, null, {}, 'x'.repeat(81)]) assert.equal(cleanSameAs(bad, 'self'), undefined, String(bad));
});

test('pruneSameAs drops links to unknown ids and to itself, keeps the rest untouched', () => {
  const a = { id: 'a', sameAs: 'b' };
  const out = pruneSameAs([a, { id: 'b', sameAs: 'gone' }, { id: 'c', sameAs: 'c' }, { id: 'd' }, { id: 'e', sameAs: 'bad id' }], ['a', 'b', 'c', 'd', 'e']);
  assert.equal(out[0], a, 'unchanged entries are the same object');
  assert.deepEqual(out, [a, { id: 'b' }, { id: 'c' }, { id: 'd' }, { id: 'e' }]);
});

test('remapSameAs maps through the import map and drops what the file does not own', () => {
  const map = new Map([['f1', 'h1'], ['f2', 'h2']]);
  assert.deepEqual(remapSameAs({ id: 'h2', sameAs: 'f1' }, map), { id: 'h2', sameAs: 'h1' });
  // Not one of the file's accounts: never lands on an account here that happens to have that id.
  assert.deepEqual(remapSameAs({ id: 'h2', sameAs: 'here-1' }, map), { id: 'h2' });
  // Mapped onto itself (both file accounts matched the same one here): no self link.
  assert.deepEqual(remapSameAs({ id: 'h1', sameAs: 'f1' }, map), { id: 'h1' });
  const none = { id: 'x' };
  assert.equal(remapSameAs(none, map), none);
});

test('shareQuota gives every member the freshest quota of the group', () => {
  const old = { fiveHour: { used: 10, resetsAt: NOW + 100 }, at: NOW - 600 };
  const fresh = { fiveHour: { used: 99, resetsAt: NOW + 200 }, at: NOW - 5 };
  const lone = { fiveHour: { used: 50, resetsAt: NOW + 300 }, at: NOW };
  const quota = { a: old, b: fresh, z: lone };
  const out = shareQuota(quota, [['a', 'b', 'c']]);
  assert.deepEqual(out, { a: fresh, b: fresh, c: fresh, z: lone });
  assert.deepEqual(quota, { a: old, b: fresh, z: lone }, 'input not mutated');
  // Nobody in the group has data: nothing is added.
  assert.deepEqual(shareQuota({ z: lone }, [['a', 'b']]), { z: lone });
  // A quota without `at` is the oldest.
  assert.deepEqual(shareQuota({ a: { fiveHour: fresh.fiveHour }, b: old }, [['a', 'b']]).a, old);
});

test('shareMarks gives every member the latest mark of the group', () => {
  const marks = { a: NOW + 60, b: NOW + 600, z: NOW + 5 };
  assert.deepEqual(shareMarks(marks, [['a', 'b', 'c']]), { a: NOW + 600, b: NOW + 600, c: NOW + 600, z: NOW + 5 });
  assert.deepEqual(shareMarks({ z: NOW }, [['a', 'b']]), { z: NOW });
  assert.deepEqual(marks, { a: NOW + 60, b: NOW + 600, z: NOW + 5 }, 'input not mutated');
});

test('relinkWithout keeps the rest of the group together', () => {
  const chain = [{ id: 'a', sameAs: 'b' }, { id: 'b', sameAs: 'c' }, { id: 'c' }];
  assert.deepEqual([...relinkWithout(chain, 'b')], [['a', 'c']], 'a -> b -> c without b: a -> c');
  const star = [{ id: 'a', sameAs: 'b' }, { id: 'b' }, { id: 'c', sameAs: 'b' }];
  const m = relinkWithout(star, 'b');
  assert.deepEqual([...m], [['a', undefined], ['c', 'a']], 'a and c stay one group');
  const after = star.filter((x) => x.id !== 'b').map((x) => (m.has(x.id) ? { id: x.id, sameAs: m.get(x.id) } : x));
  assert.deepEqual(quotaGroup(after, 'c'), ['a', 'c']);
  // Alone with the removed one: the link just goes.
  assert.deepEqual([...relinkWithout([{ id: 'a', sameAs: 'b' }, { id: 'b' }], 'b')], [['a', undefined]]);
  assert.deepEqual([...relinkWithout([{ id: 'a' }], 'a')], []);
});

// ---------- backups and loading ----------

import { ALL_PICKS, buildBackup, mergeBackup, parseBackup, replaceFromBackup } from './backup.ts';
import type { BackupSections, BackupState } from './backup.ts';
import { DEFAULTS } from './settings.ts';
import { normalizeAccounts } from './model.ts';
import type { Account } from './model.ts';
import { normalizeSshOnly } from './sshonly.ts';
import type { SshOnlyAccount } from './sshonly.ts';

const folder = (id: string, dir: string, extra: Partial<Account> = {}): Account => ({ id, name: id, dir, isDefault: false, color: '#fff', provider: 'claude', ...extra });
const tokenOnly = (id: string, extra: Partial<SshOnlyAccount> = {}): SshOnlyAccount => ({ id, name: id, color: '#fff', provider: 'claude', sshOnly: true, ...extra });
const st = (over: Partial<BackupState> = {}): BackupState => ({
  settings: { ...DEFAULTS }, hosts: [], accounts: [], sshOnlyAccounts: [], accountTags: [],
  customThemes: [], workspaces: [{ id: 'ws-1', name: 'Main', cols: [1], rows: [1], panes: [] }], activeId: 'ws-1', ignoredDirs: [], ...over,
});
const sections = (file: BackupState): BackupSections => {
  const p = parseBackup(JSON.stringify(buildBackup(file, { appVersion: 'x' })));
  assert.ok(p.ok);
  return (p as { sections: BackupSections }).sections;
};

test('loading: a link is a simple id on a Claude account only', () => {
  const accs = normalizeAccounts([folder('a', 'C:/a', { sameAs: 'b' }), folder('b', 'C:/b', { sameAs: 'b' }), folder('c', 'C:/c', { sameAs: 'bad id' }),
    { ...folder('x', 'C:/x', { sameAs: 'a' }), provider: 'codex' }]);
  assert.deepEqual(accs.map((a) => a.sameAs), ['b', undefined, undefined, undefined]);
  const ssh = normalizeSshOnly([tokenOnly('t1', { sameAs: 'a' }), tokenOnly('t2', { sameAs: 't2' })], ['a', 'b', 'c']);
  assert.deepEqual(ssh.map((a) => a.sameAs), ['a', undefined]);
});

test('backup round trip keeps links between the file accounts (folder and token-only)', () => {
  const file = st({ accounts: [folder('f1', 'C:/one')], sshOnlyAccounts: [tokenOnly('t1', { sameAs: 'f1' })] });
  const res = replaceFromBackup(st(), sections(file), ALL_PICKS);
  assert.equal(res.state.sshOnlyAccounts?.[0].sameAs, 'f1');
});

test('Replace maps links through the same map as tag members: a re-IDed account never lands on one here', () => {
  // Here: a token-only account "f1". The file has a FOLDER account "f1" (re-IDed on Replace) and a token-only one linked to it.
  const here = st({ sshOnlyAccounts: [tokenOnly('f1', { hasToken: true })] });
  const file = st({ accounts: [folder('f1', 'C:/one'), folder('f2', 'C:/two', { sameAs: 'f1' })], sshOnlyAccounts: [tokenOnly('t1', { sameAs: 'f1' })] });
  const res = replaceFromBackup(here, sections(file), ALL_PICKS);
  const newFolder = res.state.accounts.find((a) => a.dir === 'C:/one')!;
  assert.notEqual(newFolder.id, 'f1');
  const t1 = res.state.sshOnlyAccounts?.find((a) => a.id === 't1');
  assert.equal(t1?.sameAs, newFolder.id, 'linked to the re-IDed file account, never to the token-only "f1" here');
  assert.equal(res.state.accounts.find((a) => a.dir === 'C:/two')?.sameAs, newFolder.id, 'a folder account too');
});

test('Merge keeps a link only between two accounts the merge adds; never onto an account already here', () => {
  const here = st({ accounts: [folder('mine', 'C:/mine')] });
  // The file brings the same folder as "mine" (matched, so not added) and two new accounts linked to it / to each other.
  const file = st({
    accounts: [folder('fm', 'C:/mine'), folder('n1', 'C:/new1', { sameAs: 'fm' }), folder('n2', 'C:/new2', { sameAs: 'n1' })],
    sshOnlyAccounts: [tokenOnly('t9', { sameAs: 'fm' }), tokenOnly('t8', { sameAs: 'n2' })],
  });
  const res = mergeBackup(here, sections(file), ALL_PICKS);
  const by = (id: string) => [...res.state.accounts, ...(res.state.sshOnlyAccounts ?? [])].find((a) => a.id === id);
  assert.equal(by('mine')?.sameAs, undefined, 'the account here is untouched');
  assert.equal(by('n1')?.sameAs, undefined, 'a link onto an account already here is dropped');
  assert.equal(by('n2')?.sameAs, 'n1', 'between two added accounts: kept');
  assert.equal(by('t9')?.sameAs, undefined);
  assert.equal(by('t8')?.sameAs, 'n2');
});

test('a link that names no account of the result is dropped', () => {
  const file = st({ accounts: [folder('f1', 'C:/one', { sameAs: 'ghost' })] });
  const res = replaceFromBackup(st(), sections(file), ALL_PICKS);
  assert.equal(res.state.accounts[0].sameAs, undefined);
});
