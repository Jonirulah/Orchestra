// Token-only ("SSH-only") Claude accounts: they live in their own list, never in `accounts`, never carry a folder, and only
// "Open Claude here" sees them. Planted-bug style: each test names the guard it protects.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { exportSshOnly, freeId, isSshOnly, normalizeSshOnly, SSH_ONLY_LIMITS } from './sshonly.ts';
import type { SshOnlyAccount } from './sshonly.ts';
import { launchableAccount, remoteAccountById, tokenAccounts } from './remotelaunch.ts';
import { normalizeAccounts } from './model.ts';
import type { Account } from './model.ts';
import { pickAccount } from './policy.ts';
import { pruneTags } from './acctags.ts';
import { hostMenu } from './ctxitems.ts';
import type { HostMenuCtx } from './ctxitems.ts';
import { ALL_PICKS, buildBackup, mergeBackup, parseBackup, replaceFromBackup, serializeBackup } from './backup.ts';
import type { BackupPicks, BackupState } from './backup.ts';
import { DEFAULTS } from './settings.ts';
import { setLocale } from './i18n.ts';

setLocale('en');

const local = (id: string, over: Partial<Account> = {}): Account => ({ id, name: id, dir: `C:\\u\\.claude-${id}`, isDefault: false, color: '#6cb2ff', provider: 'claude', ...over });
const sshOnly = (id: string, over: Partial<SshOnlyAccount> = {}): SshOnlyAccount => ({ id, name: id, color: '#8fcf7a', provider: 'claude', sshOnly: true, ...over });

// ---------- normalizing (state.json) ----------

test('normalize keeps only id, name, color, marker and the token flag: no folder or anything local survives', () => {
  const [a] = normalizeSshOnly([{ id: 'acc-t1', name: ' Remote ', color: '#ff0000', hasToken: true, dir: 'C:\\Users\\me\\.claude', isDefault: true, env: [{ name: 'X', value: '1' }], si: 'high', provider: 'codex' }], []);
  assert.deepEqual(a, { id: 'acc-t1', name: 'Remote', color: '#ff0000', provider: 'claude', sshOnly: true, hasToken: true });
  assert.ok(!('dir' in a), 'never a folder');
});

test('normalize drops bad ids, empty names, duplicates and ids a local account already uses', () => {
  const list = normalizeSshOnly([
    { id: 'ok-1', name: 'A' },
    { id: '-bad', name: 'B' }, // would read as an option / not a valid vault entry id
    { id: 'a b', name: 'C' },
    { id: 'x:y', name: 'C2' }, // ':' would make another vault entry shape
    { id: 'ok-2', name: '   ' },
    { id: 'ok-1', name: 'dupe' },
    { id: 'acc-local', name: 'clash' },
    null, 'str', [1],
  ], ['acc-local']);
  assert.deepEqual(list.map((a) => a.id), ['ok-1']);
});

test('normalize: the token flag only as literal true, and never when the caller says so (backups)', () => {
  assert.equal(normalizeSshOnly([{ id: 'a', name: 'A', hasToken: 'yes' }], [])[0].hasToken, undefined);
  assert.equal(normalizeSshOnly([{ id: 'a', name: 'A', hasToken: true }], [], { keepToken: false })[0].hasToken, undefined);
});

test('normalize: names lose control and invisible characters and are capped; a bad color takes the palette', () => {
  const [a] = normalizeSshOnly([{ id: 'a', name: `x\u0007\u202ey${'z'.repeat(200)}`, color: 'red' }], []);
  assert.equal(a.name.length, SSH_ONLY_LIMITS.name);
  assert.ok(a.name.startsWith('xy'));
  assert.match(a.color, /^#[0-9a-f]{6}$/i);
});

test('a folder account list never takes an entry marked as token only (hand-edited state)', () => {
  const accs = normalizeAccounts([local('a1'), { id: 'a2', name: 'x', dir: '', sshOnly: true }, { id: 'a3', name: 'y', dir: '', tokenOnly: true }]);
  assert.deepEqual(accs.map((a) => a.id), ['a1']);
});

// ---------- remote launch: where they appear ----------

test('tokenAccounts: local Claude accounts with a token, then SSH-only ones with a token', () => {
  const accs = [local('l1', { hasToken: true }), local('l2'), local('c1', { provider: 'codex', hasToken: true })];
  const ssh = [sshOnly('s1', { hasToken: true }), sshOnly('s2')];
  assert.deepEqual(tokenAccounts(accs, ssh).map((a) => a.id), ['l1', 's1']);
  assert.deepEqual(tokenAccounts(accs).map((a) => a.id), ['l1'], 'callers that pass no SSH-only list keep the old behaviour');
});

test('remoteAccountById finds SSH-only accounts (with or without token), never a non-Claude local one', () => {
  const accs = [local('l1'), local('c1', { provider: 'codex' })];
  const ssh = [sshOnly('s1')];
  assert.equal(remoteAccountById(accs, ssh, 's1')?.id, 's1');
  assert.ok(isSshOnly(remoteAccountById(accs, ssh, 's1')));
  assert.equal(remoteAccountById(accs, ssh, 'l1')?.id, 'l1');
  assert.equal(remoteAccountById(accs, ssh, 'c1'), undefined);
  assert.equal(remoteAccountById(accs, ssh, undefined), undefined);
});

test('the account policy picks among SSH-only accounts too (quota from their remote panes)', () => {
  const cands = [
    { acc: sshOnly('s1', { hasToken: true }), loggedIn: true, quota: { fiveHour: { used: 90, resetsAt: 2000 } } },
    { acc: sshOnly('s2', { hasToken: true }), loggedIn: true, quota: { fiveHour: { used: 10, resetsAt: 2000 } } },
  ];
  const p = pickAccount('most-free', cands, undefined, 1000);
  assert.equal(p?.acc.id, 's2');
  assert.ok(isSshOnly(p?.acc), 'the pick keeps its type: the store can never hand it to a local launch by mistake');
});

test('host menu: SSH-only accounts are offered with a "token only" marker, local ones without', () => {
  let opened: [unknown, boolean] | null = null;
  const ctx: HostMenuCtx = {
    folder: '', folders: [], canUp: false, canDown: false, connect() {}, edit() {}, up() {}, down() {}, moveTo() {}, moveToNew() {}, remove() {},
    claude: { accounts: [{ id: 'l1', name: 'Local' }, { id: 's1', name: 'Remote', sshOnly: true }], tags: [], auto: true, keepAlive: false, open: (id, k) => { opened = [id, k]; } },
  };
  const claude = hostMenu(ctx).find((i) => i.id === 'claude');
  const kids = claude?.children ?? [];
  const s1 = kids.find((i) => i.id === 'claude:s1');
  const l1 = kids.find((i) => i.id === 'claude:l1');
  assert.equal(s1?.hint, 'token only');
  assert.equal(l1?.hint, undefined);
  s1?.run?.();
  assert.deepEqual(opened, [{ kind: 'account', id: 's1' }, false]);
});

// ---------- tags ----------

test('tags hold an SSH-only account only when it is in the SSH-only list (not a stray id)', () => {
  const tags = pruneTags([{ id: 't1', name: 'T', accounts: ['l1', 's1', 'ghost'], policy: 'most-free' }], [local('l1')], [sshOnly('s1')]);
  assert.deepEqual(tags[0].accounts, ['l1', 's1']);
  assert.deepEqual(pruneTags(tags, [local('l1')], [])[0].accounts, ['l1'], 'without the list it goes');
});

// ---------- backups ----------

function state(): BackupState {
  return {
    settings: { ...DEFAULTS, remoteClaude: true }, hosts: [],
    accounts: [local('acc-1', { hasToken: true })],
    sshOnlyAccounts: [sshOnly('acc-s1', { name: 'Remote', hasToken: true })],
    customThemes: [], workspaces: [{ id: 'ws-1', name: 'Main', cols: [1], rows: [1], panes: [] }], activeId: 'ws-1', ignoredDirs: [],
  };
}
const fileOf = (s: BackupState = state()) => serializeBackup(buildBackup(s, { appVersion: '0.6.2', now: new Date('2026-12-08T00:00:00Z') }));
const accountsOnly: BackupPicks = { settings: false, hosts: false, accounts: true, themes: false, workspaces: false };

test('backup: SSH-only accounts travel by name, color and marker, never the token flag, in their own section', () => {
  const out = fileOf();
  const raw = JSON.parse(out);
  assert.deepEqual(raw.sshOnlyAccounts, [{ id: 'acc-s1', name: 'Remote', color: '#8fcf7a', provider: 'claude', sshOnly: true }]);
  assert.ok(!out.includes('hasToken'));
  assert.ok(!out.includes('sk-ant'));
  assert.equal(raw.accounts.length, 1, 'not mixed into the folder accounts');
});

test('backup: exportSshOnly drops the flag even if scrub() were removed', () => {
  assert.deepEqual(exportSshOnly([sshOnly('a', { hasToken: true })]), [{ id: 'a', name: 'a', color: '#8fcf7a', provider: 'claude', sshOnly: true }]);
});

test('backup parse: a crafted hasToken, folder or bad id never comes in; an id the file gives a folder account is dropped', () => {
  const raw = JSON.parse(fileOf());
  raw.sshOnlyAccounts = [
    { id: 'acc-s1', name: 'Remote', hasToken: true, dir: 'C:\\Users\\me\\.claude' },
    { id: 'acc-1', name: 'Clash' },
    { id: '-x', name: 'Bad' },
  ];
  const r = parseBackup(JSON.stringify(raw));
  assert.ok(r.ok);
  assert.deepEqual(r.sections.sshOnlyAccounts, [{ id: 'acc-s1', name: 'Remote', color: '#f5b942', provider: 'claude', sshOnly: true }]);
  assert.equal(r.summary.accounts, 2);
});

test('backup parse: more SSH-only accounts than the cap rejects the file', () => {
  const raw = JSON.parse(fileOf());
  raw.sshOnlyAccounts = Array.from({ length: SSH_ONLY_LIMITS.count + 1 }, (_, i) => ({ id: `a${i}`, name: 'x' }));
  assert.equal(parseBackup(JSON.stringify(raw)).ok, false);
});

test('backup parse: a file with only SSH-only accounts is not "nothing to import"', () => {
  const s = state();
  s.accounts = [];
  s.workspaces = [];
  const raw = JSON.parse(fileOf(s));
  raw.settings = {};
  const r = parseBackup(JSON.stringify(raw));
  assert.ok(r.ok);
  assert.equal(r.sections.sshOnlyAccounts?.length, 1);
});

test('backup merge: never matched to a folder account, never creates one, never brings the token flag', () => {
  const r = parseBackup(fileOf());
  assert.ok(r.ok);
  const here: BackupState = { ...state(), accounts: [local('other', { dir: '' as string })], sshOnlyAccounts: [] };
  const { state: next } = mergeBackup(here, r.sections, accountsOnly);
  assert.ok(next.accounts.every((a) => a.id !== 'acc-s1'), 'not added as a folder account');
  assert.deepEqual(next.sshOnlyAccounts, [{ id: 'acc-s1', name: 'Remote', color: '#8fcf7a', provider: 'claude', sshOnly: true }]);
});

test('backup merge: same id already here is skipped; an id a folder account uses here gets a new one', () => {
  const r = parseBackup(fileOf());
  assert.ok(r.ok);
  const same = mergeBackup(state(), r.sections, accountsOnly);
  assert.equal(same.state.sshOnlyAccounts?.length, 1);
  assert.equal(same.state.sshOnlyAccounts?.[0].hasToken, true, 'the one here keeps its token');
  const clash: BackupState = { ...state(), accounts: [local('acc-s1')], sshOnlyAccounts: [] };
  const m = mergeBackup(clash, r.sections, accountsOnly);
  const added = m.state.sshOnlyAccounts ?? [];
  assert.equal(added.length, 1);
  assert.notEqual(added[0].id, 'acc-s1', 'two accounts with one id would share one vault entry');
  assert.equal(added[0].hasToken, undefined, 'a folder account\'s token never becomes this one\'s');
});

test('backup merge: without the accounts pick nothing changes', () => {
  const r = parseBackup(fileOf());
  assert.ok(r.ok);
  const here: BackupState = { ...state(), sshOnlyAccounts: [] };
  const m = mergeBackup(here, r.sections, { ...accountsOnly, accounts: false });
  assert.deepEqual(m.state.sshOnlyAccounts, []);
});

test('backup replace: the file\'s list; the flag stays only for an id that held a token here as SSH-only', () => {
  const r = parseBackup(fileOf());
  assert.ok(r.ok);
  const kept = replaceFromBackup(state(), r.sections, ALL_PICKS).state.sshOnlyAccounts ?? [];
  assert.equal(kept[0].hasToken, true);
  const fromLocal: BackupState = { ...state(), accounts: [local('acc-s1', { hasToken: true })], sshOnlyAccounts: [] };
  const rr = replaceFromBackup(fromLocal, { ...r.sections, accounts: [] }, accountsOnly).state.sshOnlyAccounts ?? [];
  assert.equal(rr[0].hasToken, undefined, 'a folder account\'s token flag never moves to an SSH-only account');
});

test('backup replace: an older file (no section) keeps the current SSH-only accounts', () => {
  const raw = JSON.parse(fileOf());
  delete raw.sshOnlyAccounts;
  const r = parseBackup(JSON.stringify(raw));
  assert.ok(r.ok);
  assert.equal(r.sections.sshOnlyAccounts, undefined);
  const next = replaceFromBackup(state(), r.sections, accountsOnly).state;
  assert.deepEqual(next.sshOnlyAccounts?.map((a) => a.id), ['acc-s1']);
});

test('backup replace: a folder account from the file never takes an SSH-only account’s id (case-insensitive): it gets a new one', () => {
  const r = parseBackup(fileOf());
  assert.ok(r.ok);
  const sections = { ...r.sections, accounts: [local('ACC-S1', { hasToken: true })], sshOnlyAccounts: undefined };
  const next = replaceFromBackup(state(), sections, accountsOnly).state;
  assert.deepEqual(next.sshOnlyAccounts?.map((a) => [a.id, a.hasToken]), [['acc-s1', true]], 'the token holder stays');
  assert.equal(next.accounts.length, 1);
  assert.notEqual(next.accounts[0].id.toLowerCase(), 'acc-s1');
  assert.equal(next.accounts[0].hasToken, undefined);
});

test('backup replace: a file with only SSH-only accounts keeps the folder accounts, their tags and ignored folders', () => {
  const s = state();
  s.accountTags = [{ id: 'tg', name: 'T', accounts: ['acc-1'], policy: 'most-free' }];
  s.ignoredDirs = ['C:\old'];
  const r = parseBackup(fileOf());
  assert.ok(r.ok);
  const next = replaceFromBackup(s, { ...r.sections, accounts: [], ignoredDirs: [], accountTags: [] }, accountsOnly).state;
  assert.deepEqual(next.accounts.map((a) => a.id), ['acc-1']);
  assert.deepEqual(next.accountTags?.[0].accounts, ['acc-1']);
  assert.deepEqual(next.ignoredDirs, ['C:\old']);
  assert.deepEqual(next.sshOnlyAccounts?.map((a) => a.id), ['acc-s1']);
});

test('backup replace: an SSH-only account from the file whose id a folder account here uses gets a new id and no token flag', () => {
  const r = parseBackup(fileOf());
  assert.ok(r.ok);
  const here: BackupState = { ...state(), accounts: [local('Acc-S1', { hasToken: true })], sshOnlyAccounts: [] };
  const next = replaceFromBackup(here, { ...r.sections, accounts: [] }, accountsOnly).state;
  assert.deepEqual(next.accounts.map((a) => [a.id, a.hasToken]), [['Acc-S1', true]]);
  const [a] = next.sshOnlyAccounts ?? [];
  assert.notEqual(a.id.toLowerCase(), 'acc-s1');
  assert.equal(a.hasToken, undefined);
});

test('backup merge: a folder account from the file never takes an SSH-only account’s id here (case-insensitive)', () => {
  const s = state();
  s.accounts = [];
  s.sshOnlyAccounts = [];
  const raw = JSON.parse(fileOf(s));
  raw.accounts = [{ id: 'ACC-S1', name: 'Folder', dir: 'C:\Users\me\.claude-x', isDefault: false, provider: 'claude', color: '#ffffff' }];
  const r = parseBackup(JSON.stringify(raw));
  assert.ok(r.ok);
  const next = mergeBackup(state(), r.sections, accountsOnly).state;
  const added = next.accounts.find((a) => a.name === 'Folder');
  assert.ok(added);
  assert.notEqual(added.id.toLowerCase(), 'acc-s1', 'it would share claude-token:acc-s1 with the SSH-only account');
  assert.equal(next.sshOnlyAccounts?.[0].hasToken, true);
});

test('ids are compared as vault names: case-insensitively (Credential Manager)', () => {
  assert.deepEqual(normalizeSshOnly([{ id: 'ACC-1', name: 'x' }, { id: 'acc-2', name: 'y' }, { id: 'ACC-2', name: 'z' }], ['acc-1']).map((a) => a.id), ['acc-2']);
  let n = 0;
  const ids = ['Acc-1', 'acc-1', 'ACC-1', 'acc-9'];
  assert.equal(freeId(['acc-1'], () => ids[n++]), 'acc-9');
});

test('backup replace: a file that moves a folder account\'s id into the SSH-only list never inherits that token', () => {
  const r = parseBackup(fileOf());
  assert.ok(r.ok);
  // Here: folder account acc-s1 holds a token. The file replaces the folder accounts (acc-1 only) and brings acc-s1 as SSH-only.
  const here: BackupState = { ...state(), accounts: [local('acc-s1', { hasToken: true })], sshOnlyAccounts: [] };
  const next = replaceFromBackup(here, { ...r.sections, accounts: [local('acc-1')] }, accountsOnly).state;
  const moved = next.sshOnlyAccounts?.find((a) => a.name === 'Remote');
  assert.ok(moved);
  assert.equal(moved.hasToken, undefined, 'the flag is only kept for an id that was SSH-only here');
  assert.notEqual(moved.id.toLowerCase(), 'acc-s1', 'that vault entry is still the folder account’s: the card must not name it');
  assert.equal(launchableAccount(next.accounts, next.sshOnlyAccounts ?? [], 'acc-s1'), undefined, 'and no pane can launch with it');
});

test('backup replace: a file without SSH-only accounts (empty section) keeps the current ones and their tokens', () => {
  const s = state();
  s.sshOnlyAccounts = [];
  const r = parseBackup(fileOf(s));
  assert.ok(r.ok);
  assert.deepEqual(r.sections.sshOnlyAccounts, []);
  const here: BackupState = { ...state(), sshOnlyAccounts: [sshOnly('acc-s1', { hasToken: true }), sshOnly('acc-flagless')] };
  const next = replaceFromBackup(here, r.sections, accountsOnly).state;
  assert.deepEqual(next.sshOnlyAccounts?.map((a) => [a.id, a.hasToken]), [['acc-s1', true], ['acc-flagless', undefined]]);
});

test('backup replace never drops an SSH-only account that holds a token here; one without a token is replaced', () => {
  const s = state();
  s.sshOnlyAccounts = [sshOnly('acc-file', { name: 'FromFile' })];
  const r = parseBackup(fileOf(s));
  assert.ok(r.ok);
  const here: BackupState = { ...state(), sshOnlyAccounts: [sshOnly('acc-tok', { hasToken: true }), sshOnly('acc-flagless')] };
  const next = replaceFromBackup(here, r.sections, accountsOnly).state;
  assert.deepEqual(next.sshOnlyAccounts?.map((a) => a.id), ['acc-tok', 'acc-file']);
});

test('backup merge: the same SSH-only id in another case is the same account (skipped, not a duplicate)', () => {
  const s = state();
  s.sshOnlyAccounts = [sshOnly('ACC-S1', { name: 'Upper' })];
  const r = parseBackup(fileOf(s));
  assert.ok(r.ok);
  const next = mergeBackup(state(), r.sections, accountsOnly).state;
  assert.deepEqual(next.sshOnlyAccounts?.map((a) => a.id), ['acc-s1']);
});

test('launchableAccount: only an existing account that holds a token, from either list', () => {
  const accs = [local('l1', { hasToken: true }), local('l2')];
  const ssh = [sshOnly('s1', { hasToken: true }), sshOnly('s2')];
  assert.equal(launchableAccount(accs, ssh, 'l1')?.id, 'l1');
  assert.equal(launchableAccount(accs, ssh, 's1')?.id, 's1');
  for (const id of ['l2', 's2', 'gone', undefined]) assert.equal(launchableAccount(accs, ssh, id), undefined, String(id));
});

test('backup replace: the cap never drops a token-only account that holds a token here', () => {
  const s = state();
  s.sshOnlyAccounts = Array.from({ length: SSH_ONLY_LIMITS.count }, (_, i) => sshOnly(`f${i}`));
  const r = parseBackup(fileOf(s));
  assert.ok(r.ok);
  const here: BackupState = { ...state(), sshOnlyAccounts: [sshOnly('acc-tok', { hasToken: true })] };
  const next = normalizeSshOnly(replaceFromBackup(here, r.sections, accountsOnly).state.sshOnlyAccounts, []);
  assert.equal(next.length, SSH_ONLY_LIMITS.count);
  assert.ok(next.some((a) => a.id === 'acc-tok' && a.hasToken), 'its token would be left without a card');
});

test('backup replace: the same token-only id in another case keeps its token flag', () => {
  const s = state();
  s.sshOnlyAccounts = [sshOnly('ACC-S1', { name: 'Upper' })];
  const r = parseBackup(fileOf(s));
  assert.ok(r.ok);
  const next = replaceFromBackup(state(), r.sections, accountsOnly).state;
  assert.deepEqual(next.sshOnlyAccounts?.map((a) => [a.id, a.hasToken]), [['ACC-S1', true]]);
});
