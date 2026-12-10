// Accounts for Claude on SSH hosts: the per-host default, a click that opens Claude, tags with token-only accounts, and
// how backups carry the default. Planted-bug style: each test names the guard it protects.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { cleanHostClaude, clickOpensClaude, pruneHostClaude, resolveRemote, targetOf } from './hostclaude.ts';
import type { ResolveCtx } from './hostclaude.ts';
import type { AccountTag } from './acctags.ts';
import type { SshOnlyAccount } from './sshonly.ts';
import { emptyHost, exportHosts, normalizeHost } from './model.ts';
import { tokenAccounts } from './remotelaunch.ts';
import type { Account, Host } from './model.ts';
import { ALL_PICKS, buildBackup, mergeBackup, parseBackup, pruneHostDefaults, replaceFromBackup, serializeBackup } from './backup.ts';
import type { BackupPicks, BackupState } from './backup.ts';
import { DEFAULTS, clampSettings, parseImport, settingPatch } from './settings.ts';
import { hostMenu, remoteClaudeChoices } from './ctxitems.ts';
import type { HostMenuCtx, RemoteClaudeMenu } from './ctxitems.ts';
import { setLocale } from './i18n.ts';

setLocale('en');

const NOW = 1_800_000_000;
const local = (id: string, over: Partial<Account> = {}): Account => ({ id, name: id, dir: `C:\\u\\.claude-${id}`, isDefault: false, color: '#6cb2ff', provider: 'claude', ...over });
const sshOnly = (id: string, over: Partial<SshOnlyAccount> = {}): SshOnlyAccount => ({ id, name: id, color: '#8fcf7a', provider: 'claude', sshOnly: true, ...over });
const tag = (id: string, accounts: string[], over: Partial<AccountTag> = {}): AccountTag => ({ id, name: id.toUpperCase(), accounts, policy: 'in-order', ...over });
const host = (id: string, over: Partial<Host> = {}): Host => ({ ...emptyHost(), id, name: id, host: `${id}.example`, ...over });

function ctx(over: Partial<ResolveCtx> = {}): ResolveCtx {
  return {
    tokenAccounts: [local('l1', { hasToken: true }), sshOnly('s1', { hasToken: true }), sshOnly('s2', { hasToken: true })],
    tags: [], quota: {}, limitedUntil: {}, policy: 'round-robin', lastRemote: undefined, now: NOW, ...over,
  };
}

// ---------- the click ----------

test('a click opens Claude only with remote Claude on, the click setting on and an account holding a token; Shift is the shell', () => {
  const on = { remoteClaude: true, hostClickClaude: true };
  assert.equal(clickOpensClaude(on, 1), true);
  assert.equal(clickOpensClaude(on, 1, true), false, 'Shift+click is the shell');
  assert.equal(clickOpensClaude({ ...on, remoteClaude: false }, 3), false, 'remote Claude off changes nothing');
  assert.equal(clickOpensClaude({ ...on, hostClickClaude: false }, 3), false, 'the setting off: the shell, as before');
  assert.equal(clickOpensClaude(on, 0), false, 'no token anywhere: the shell');
});

// ---------- the host's default ----------

test('cleanHostClaude: exactly one key, a simple id; anything else is automatic', () => {
  assert.deepEqual(cleanHostClaude({ tag: 'tag-ab12' }), { tag: 'tag-ab12' });
  assert.deepEqual(cleanHostClaude({ account: 'acc-1' }), { account: 'acc-1' });
  for (const bad of [null, 'acc-1', [], {}, { tag: 'a', account: 'b' }, { account: '-oProxy' }, { account: 'a b' }, { tag: '' }, { account: 'a:b' }, { other: 'x' }, { account: 5 }]) {
    assert.equal(cleanHostClaude(bad), undefined, JSON.stringify(bad));
  }
  assert.deepEqual(targetOf(undefined), { kind: 'auto' });
  assert.deepEqual(targetOf({ tag: 't' }), { kind: 'tag', id: 't' });
  assert.deepEqual(targetOf({ account: 'a' }), { kind: 'account', id: 'a' });
});

test('normalizeHost keeps a valid default and drops an invalid one; exportHosts never carries it', () => {
  assert.deepEqual(normalizeHost(host('h1', { claudeAccount: { account: 'acc-1' } })).claudeAccount, { account: 'acc-1' });
  const bad = normalizeHost({ ...host('h2'), claudeAccount: { account: '--x', extra: 1 } } as unknown as Host);
  assert.ok(!('claudeAccount' in bad), 'an invalid value is deleted, not kept by the spread');
  assert.ok(!exportHosts([host('h3', { claudeAccount: { tag: 't' } })]).includes('claudeAccount'));
});

test('pruneHostClaude drops a default whose tag or account no longer exists', () => {
  const tags = new Set(['t1']);
  const accs = new Set(['a1']);
  assert.deepEqual(pruneHostClaude({ tag: 't1' }, tags, accs), { tag: 't1' });
  assert.equal(pruneHostClaude({ tag: 'gone' }, tags, accs), undefined);
  assert.deepEqual(pruneHostClaude({ account: 'a1' }, tags, accs), { account: 'a1' });
  assert.equal(pruneHostClaude({ account: 'gone' }, tags, accs), undefined);
  assert.equal(pruneHostClaude({ account: 't1' }, tags, accs), undefined, 'a tag id is not an account');
});

// ---------- which account a launch uses ----------

test('resolveRemote, fed as the store feeds it (tokenAccounts), only ever picks an account that holds a token', () => {
  // The store passes `tokenAccounts(accounts, sshOnly)`: a folder account without a token, a Codex account with the flag and a
  // token-only account without its token are all in the lists, and in the tag, first in the queue.
  const accounts = [local('l-notoken'), local('cx', { provider: 'codex', hasToken: true }), local('l1', { hasToken: true })];
  const ssh = [sshOnly('s-notoken'), sshOnly('s1', { hasToken: true })];
  const tokens = tokenAccounts(accounts, ssh);
  assert.deepEqual(tokens.map((a) => a.id), ['l1', 's1']);
  const tags = [tag('t1', ['l-notoken', 'cx', 's-notoken', 's1', 'l1'])];
  const r = resolveRemote({ kind: 'tag', id: 't1' }, ctx({ tokenAccounts: tokens, tags }));
  assert.ok(r.ok && r.accountId === 's1' && r.tagId === 't1', 'in-order skips every member without a usable token');
  // A tag with no token holder at all.
  assert.deepEqual(resolveRemote({ kind: 'tag', id: 't2' }, ctx({ tokenAccounts: tokens, tags: [tag('t2', ['l-notoken', 'cx'])] })), { ok: false, error: 'tagEmpty', tag: 'T2' });
  // An account named directly (host default) without a token, or of another provider.
  for (const id of ['l-notoken', 'cx', 's-notoken']) assert.deepEqual(resolveRemote({ kind: 'account', id }, ctx({ tokenAccounts: tokens })), { ok: false, error: 'noToken' }, id);
  // Automatic: every policy, whatever the pointer, stays among the token holders.
  for (const policy of ['round-robin', 'most-free', 'reset-soonest'] as const) {
    for (const last of [undefined, 'l-notoken', 'cx', 'l1', 's1']) {
      const a = resolveRemote({ kind: 'auto' }, ctx({ tokenAccounts: tokens, policy, lastRemote: last }));
      assert.ok(a.ok && ['l1', 's1'].includes(a.accountId), `${policy} after ${last}`);
    }
  }
  assert.deepEqual(resolveRemote({ kind: 'auto' }, ctx({ tokenAccounts: [] })), { ok: false, error: 'noToken' });
});

test('resolveRemote: a tag uses its own queue and policy and skips a member marked limited', () => {
  const tags = [tag('t1', ['s2', 's1'])];
  const a = resolveRemote({ kind: 'tag', id: 't1' }, ctx({ tags }));
  assert.ok(a.ok && a.accountId === 's2', 'in-order: the first in the queue');
  const b = resolveRemote({ kind: 'tag', id: 't1' }, ctx({ tags, limitedUntil: { s2: NOW + 600 } }));
  assert.ok(b.ok && b.accountId === 's1', 'a limit notice seen earlier counts as exhausted');
  assert.deepEqual(resolveRemote({ kind: 'tag', id: 'gone' }, ctx({ tags })), { ok: false, error: 'tagGone' });
});

test('resolveRemote: automatic under the manual policy asks, unless there is only one account', () => {
  assert.deepEqual(resolveRemote({ kind: 'auto' }, ctx({ policy: 'manual' })), { ok: false, error: 'manual' });
  assert.deepEqual(resolveRemote({ kind: 'auto' }, ctx({ policy: 'manual', tokenAccounts: [sshOnly('s1', { hasToken: true })] })), { ok: true, accountId: 's1' });
  // A host default (tag or account) does not depend on the policy.
  assert.deepEqual(resolveRemote({ kind: 'account', id: 's2' }, ctx({ policy: 'manual' })), { ok: true, accountId: 's2' });
});

// ---------- menus ----------

test('"Open Claude here": host default first, then automatic, tags and accounts with their limit', () => {
  const opened: unknown[] = [];
  const m: RemoteClaudeMenu = {
    accounts: [{ id: 's1', name: 'S1', sshOnly: true, limit: 'limited until Mon 14:30' }, { id: 'l1', name: 'L1' }],
    tags: [{ id: 't1', name: 'Work' }], auto: true, hostDefault: 'Work', keepAlive: false,
    open: (target, keep) => opened.push([target, keep]),
  };
  const items = remoteClaudeChoices(m, false);
  assert.deepEqual(items.map((i) => i.separator ? '—' : i.id), ['claude:default', 'claude:auto', '—', 'claude:tag:t1', '—', 'claude:s1', 'claude:l1', '—', 'claude:server']);
  assert.equal(items[0].label, 'Host default (Work)');
  assert.equal(items.find((i) => i.id === 'claude:s1')?.hint, 'limited until Mon 14:30 · token only');
  assert.equal(items.find((i) => i.id === 'claude:l1')?.hint, undefined);
  for (const i of items) i.run?.();
  assert.deepEqual(opened, [[null, false], [{ kind: 'auto' }, false], [{ kind: 'tag', id: 't1' }, false], [{ kind: 'account', id: 's1' }, false], [{ kind: 'account', id: 'l1' }, false], [{ kind: 'server' }, false]]);
  const plain = remoteClaudeChoices({ ...m, hostDefault: undefined, auto: false, tags: [] }, true);
  assert.deepEqual(plain.map((i) => i.separator ? '—' : i.id), ['claudeKeep:s1', 'claudeKeep:l1', '—', 'claudeKeep:server'], 'no stray separators');
  // With the dialog: "Folder, name and arguments…" first; with no account holding a token, the server's own login is still there.
  const asked: boolean[] = [];
  const withDialog = remoteClaudeChoices({ ...m, accounts: [], tags: [], hostDefault: undefined, auto: false, dialog: (k) => asked.push(k) }, true);
  assert.deepEqual(withDialog.map((i) => i.separator ? '—' : i.id), ['claudeKeep:options', '—', 'claudeKeep:server']);
  withDialog[0].run?.();
  assert.deepEqual(asked, [true]);
});

test('host menu: when a click opens Claude, "Connect" says it is the shell', () => {
  const base: HostMenuCtx = { folder: '', folders: [], canUp: false, canDown: false, connect() {}, edit() {}, up() {}, down() {}, moveTo() {}, moveToNew() {}, remove() {} };
  assert.equal(hostMenu(base)[0].label, 'Connect');
  const c = hostMenu({ ...base, clickClaude: true })[0];
  assert.equal(c.label, 'Connect (shell)');
  assert.equal(c.hint, 'Shift+click');
});

// ---------- settings ----------

test('the click setting is never imported (it makes a click send a token)', () => {
  const cur = { ...DEFAULTS, hostClickClaude: false };
  const r = parseImport(JSON.stringify({ hostClickClaude: true, fontSize: 15 }), cur);
  assert.ok(r.ok && r.settings.hostClickClaude === false && r.ignored.includes('hostClickClaude'));
  const file = buildBackup(state({ settings: { ...DEFAULTS, hostClickClaude: false } }), { appVersion: 'x' });
  assert.ok(!('hostClickClaude' in file.settings), 'not exported');
  const parsed = parseBackup(JSON.stringify({ ...file, settings: { ...file.settings, hostClickClaude: true } }));
  assert.ok(parsed.ok);
  const res = mergeBackup(state({ settings: { ...DEFAULTS, hostClickClaude: false } }), parsed.sections, ALL_PICKS);
  assert.equal(res.state.settings.hostClickClaude, false);
});

// ---------- backups ----------

function state(over: Partial<BackupState> = {}): BackupState {
  return {
    settings: { ...DEFAULTS }, hosts: [], accounts: [], sshOnlyAccounts: [], accountTags: [],
    customThemes: [], workspaces: [{ id: 'ws-1', name: 'Main', cols: [1], rows: [1], panes: [] }], activeId: 'ws-1', ignoredDirs: [], ...over,
  };
}
const parse = (s: BackupState) => {
  const r = parseBackup(serializeBackup(buildBackup(s, { appVersion: 'x', now: new Date('2026-12-09T00:00:00Z') })));
  assert.ok(r.ok);
  return r.sections;
};
const only = (p: Partial<BackupPicks>): BackupPicks => ({ settings: false, hosts: false, accounts: false, themes: false, workspaces: false, ...p });

test('backup: tags keep their token-only members and their rotation switch; hosts keep their default', () => {
  const src = state({
    accounts: [local('acc-l1')], sshOnlyAccounts: [sshOnly('acc-s1')],
    accountTags: [tag('tag-1', ['acc-l1', 'acc-s1'], { rotate: false })],
    hosts: [host('h-1', { claudeAccount: { tag: 'tag-1' } }), host('h-2', { claudeAccount: { account: 'acc-s1' } })],
  });
  const sec = parse(src);
  assert.deepEqual(sec.accountTags?.[0].accounts, ['acc-l1', 'acc-s1']);
  assert.equal(sec.accountTags?.[0].rotate, false);
  assert.deepEqual(sec.hosts.map((h) => h.claudeAccount), [{ tag: 'tag-1' }, { account: 'acc-s1' }]);
  // Merge into an empty Orchestra: everything comes with its ids.
  const m = mergeBackup(state(), sec, ALL_PICKS).state;
  assert.deepEqual(m.accountTags?.[0].accounts, ['acc-l1', 'acc-s1']);
  assert.equal(m.accountTags?.[0].rotate, false, 'merge keeps the switch');
  assert.deepEqual(m.hosts.map((h) => h.claudeAccount), [{ tag: 'tag-1' }, { account: 'acc-s1' }]);
});

test('backup merge: a host default goes through the mapped ids, and without the accounts section it is dropped', () => {
  const file = state({
    accounts: [local('acc-f1', { dir: 'C:\\u\\.claude-shared' })], sshOnlyAccounts: [sshOnly('acc-fs')],
    accountTags: [tag('tag-f', ['acc-f1'], { name: 'Work' })],
    hosts: [host('h-a', { claudeAccount: { account: 'acc-f1' } }), host('h-b', { claudeAccount: { tag: 'tag-f' } }), host('h-c', { claudeAccount: { account: 'acc-fs' } }),
      // An id that is not one of the file's accounts but is an unrelated account here: never lands on it.
      host('h-d', { claudeAccount: { account: 'acc-h1' } })],
  });
  const here = state({
    // Same folder (the same account under another id) and a tag with the same name.
    accounts: [local('acc-h1', { dir: 'C:\\u\\.claude-shared' })],
    // A token-only account here with the file's token-only id in another case: one vault entry, the same account.
    sshOnlyAccounts: [sshOnly('ACC-FS', { hasToken: true })],
    accountTags: [{ id: 'tag-h', name: 'work', accounts: [], policy: 'most-free' }],
  });
  const m = mergeBackup(here, parse(file), ALL_PICKS).state;
  const def = (id: string) => m.hosts.find((h) => h.id === id)?.claudeAccount;
  assert.deepEqual(def('h-a'), { account: 'acc-h1' }, 'mapped to the account here with that folder');
  assert.deepEqual(def('h-b'), { tag: 'tag-h' }, 'mapped to the tag here with that name');
  assert.deepEqual(def('h-c'), { account: 'ACC-FS' }, 'mapped to the id as it is here');
  assert.equal(def('h-d'), undefined, 'an id the file does not own is dropped');
  // Hosts only: the file's ids could be anything here.
  const h = mergeBackup(here, parse(file), only({ hosts: true })).state;
  assert.ok(h.hosts.every((x) => !x.claudeAccount));
});

test('backup replace: a file id that collides with a kept token-only account here never resolves to it', () => {
  // Here: a token-only account holding a token, `acc-x`. The file: a FOLDER account `acc-x` (another account) in a tag and as
  // a host's default, and no token-only accounts. Replace keeps the token holder and gives the file's folder account a new id.
  const here = state({ sshOnlyAccounts: [sshOnly('acc-x', { hasToken: true })] });
  const file = state({
    accounts: [local('acc-x')], sshOnlyAccounts: [sshOnly('acc-y')],
    accountTags: [tag('tag-1', ['acc-x'])], hosts: [host('h-1', { claudeAccount: { account: 'acc-x' } })],
  });
  const sec = parse(file);
  const r = replaceFromBackup(here, sec, ALL_PICKS).state;
  const fileAcc = r.accounts.find((a) => a.dir === local('acc-x').dir);
  assert.ok(fileAcc && fileAcc.id !== 'acc-x', 're-IDed');
  assert.deepEqual(r.accountTags?.[0].accounts, [fileAcc.id], 'the tag follows the file account, not the token holder here');
  assert.deepEqual(r.hosts[0].claudeAccount, { account: fileAcc.id }, 'so does the host default');
  assert.ok(r.sshOnlyAccounts?.some((a) => a.id === 'acc-x' && a.hasToken), 'the token holder here stays');
});

test('backup replace of hosts only: a host that was already here keeps its own default, a new one gets none', () => {
  const here = state({
    sshOnlyAccounts: [sshOnly('acc-s', { hasToken: true })],
    hosts: [host('h-1', { claudeAccount: { account: 'acc-s' } })],
  });
  const file = state({ hosts: [host('h-1', { claudeAccount: { account: 'acc-other' } }), host('h-2', { claudeAccount: { account: 'acc-s' } })] });
  const r = replaceFromBackup(here, parse(file), only({ hosts: true })).state;
  assert.deepEqual(r.hosts.find((h) => h.id === 'h-1')?.claudeAccount, { account: 'acc-s' });
  assert.equal(r.hosts.find((h) => h.id === 'h-2')?.claudeAccount, undefined);
});

test('pruneHostDefaults: a default naming a removed tag, a removed account or a non-Claude account goes', () => {
  const st = state({
    accounts: [local('acc-c'), local('acc-x', { provider: 'codex' })], sshOnlyAccounts: [sshOnly('acc-s')], accountTags: [tag('tag-1', [])],
    hosts: [host('a', { claudeAccount: { tag: 'tag-1' } }), host('b', { claudeAccount: { tag: 'gone' } }), host('c', { claudeAccount: { account: 'acc-x' } }),
      host('d', { claudeAccount: { account: 'acc-s' } }), host('e', { claudeAccount: { account: 'acc-c' } })],
  });
  assert.deepEqual(pruneHostDefaults(st).map((h) => h.claudeAccount), [{ tag: 'tag-1' }, undefined, undefined, { account: 'acc-s' }, { account: 'acc-c' }]);
});

test('migration: a state that already had remote Claude on gets "Clicking a host opens Claude" OFF; turning remote Claude on sets it ON', () => {
  assert.equal(clampSettings({ remoteClaude: true }).hostClickClaude, false, 'upgrade with remote Claude on: no silent change');
  assert.equal(clampSettings({ remoteClaude: false }).hostClickClaude, true, 'remote Claude off: on, ready for when it is turned on');
  assert.equal(clampSettings({}).hostClickClaude, true);
  assert.equal(clampSettings({ remoteClaude: true, hostClickClaude: true }).hostClickClaude, true, 'a saved value wins');
  assert.equal(clampSettings({ remoteClaude: true, hostClickClaude: false }).hostClickClaude, false);
  assert.deepEqual(settingPatch({ remoteClaude: false }, 'remoteClaude', true), { remoteClaude: true, hostClickClaude: true });
  assert.deepEqual(settingPatch({ remoteClaude: true }, 'remoteClaude', true), { remoteClaude: true }, 'already on: the user\'s choice stays');
  assert.deepEqual(settingPatch({ remoteClaude: true }, 'remoteClaude', false), { remoteClaude: false });
  assert.deepEqual(settingPatch({ remoteClaude: false }, 'fontSize', 14), { fontSize: 14 });
});
