// Credentials and backups (P-12, P-13, P-33, P-41; ACC-05, ACC-06, ENG-03, ENG-04, UI-07, UI-11, UI-12, SEC-I01).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createWithSecret, deleteTokenFor, verifyTokenFlags } from './vaultops.ts';
import {
  BACKUP_LIMITS, MAX_BACKUP_BYTES, buildBackup, checkExport, envForBackup, envPreview, exportLossText, mergeBackup, parseBackup,
  replaceFromBackup, restoreEnv, serializeBackup,
} from './backup.ts';
import type { BackupPicks, BackupState } from './backup.ts';
import { closeIntoSaved, sameContent, staleRestoredLinks, toSaved } from './savedws.ts';
import type { ClosedTab, SavedWorkspace } from './savedws.ts';
import { CODE_MODE_ENV } from './agentenv.ts';
import type { EnvRow } from './agentenv.ts';
import { SUBAGENTS_CONCURRENT_ENV } from './claudelaunch.ts';
import { DEFAULTS } from './settings.ts';
import type { Account, Pane, Workspace } from './model.ts';

// ---------- fixtures ----------

const pane = (id: string, extra: Partial<Pane> = {}): Pane => ({
  id, col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'shell', icon: 'terminal', title: 'PowerShell', ref: 'pwsh',
  spec: { program: 'pwsh.exe', args: ['-NoLogo'] }, ...extra,
});
const ws = (id: string, name: string, panes: Pane[] = [pane(`${id}-p`)], extra: Partial<Workspace> = {}): Workspace =>
  ({ id, name, cols: [0.5, 0.5], rows: [1], panes, ...extra });
const saved = (id: string, w: Workspace): SavedWorkspace => toSaved(w, { name: w.name, id, now: 1 });
const acc = (id: string, dir: string, env?: EnvRow[]): Account => ({ id, name: id, dir, isDefault: false, color: '#888888', provider: 'claude', ...(env ? { env } : {}) });
const rows = (...kv: [string, string][]): EnvRow[] => kv.map(([key, value]) => ({ key, value }));
const state = (patch: Partial<BackupState> = {}): BackupState => ({
  settings: { ...DEFAULTS }, hosts: [], accounts: [], customThemes: [], workspaces: [ws('w0', 'Main')], activeId: 'w0', ignoredDirs: [], ...patch,
});
const ALL: BackupPicks = { settings: true, hosts: true, accounts: true, themes: true, workspaces: true };
const META = { appVersion: '0.7.0', now: new Date('2026-12-14T10:00:00Z') };
const fileOf = (s: BackupState, full = false, includeEnv = false) => buildBackup(s, { ...META, full, includeEnv });

// ---------- ACC-06: a read that fails is not a missing token ----------

test('token flags: only an explicit "not there" drops one; an unreadable vault keeps it', async () => {
  const answers: Record<string, boolean | Error> = { 'claude-token:a': true, 'claude-token:b': false, 'claude-token:c': new Error('locked') };
  const exists = async (k: string) => { const v = answers[k]; if (v instanceof Error) throw v; return v; };
  const r = await verifyTokenFlags(['a', 'b', 'c'], (id) => `claude-token:${id}`, exists);
  assert.deepEqual(r, { missing: ['b'], unavailable: ['c'] });
  // Every read failing (Credential Manager down at startup) drops nothing.
  const down = await verifyTokenFlags(['a', 'b'], (id) => id, async () => { throw new Error('rpc'); });
  assert.deepEqual(down, { missing: [], unavailable: ['a', 'b'] });
});

// ---------- ACC-05: removal waits for the token delete ----------

test('removal: a failed delete keeps an account that holds a token; one without the flag may go, with a warning', async () => {
  const deleted: string[] = [];
  assert.deepEqual(await deleteTokenFor('k', true, async (k) => { deleted.push(k); }), { ok: true });
  assert.deepEqual(deleted, ['k']);
  const fail = async () => { throw new Error('Could not delete'); };
  assert.deepEqual(await deleteTokenFor('k', true, fail), { ok: false, error: 'Could not delete' });
  assert.deepEqual(await deleteTokenFor('k', false, fail), { ok: true, warning: 'Could not delete' });
});

// ---------- ENG-04: creating an SSH-only account ----------

function steps(opts: { write?: boolean; writeFails?: boolean; commitFails?: boolean; deleteFails?: boolean }) {
  const log: string[] = [];
  const s = {
    ...(opts.write === false ? {} : {
      writeSecret: async () => { log.push('write'); if (opts.writeFails) throw new Error('vault'); },
      deleteSecret: async () => { log.push('delete'); if (opts.deleteFails) throw new Error('vault gone'); },
    }),
    add: () => { log.push('add'); },
    commit: async () => { log.push('commit'); if (opts.commitFails) throw new Error('disk full'); },
    unadd: () => { log.push('unadd'); },
  };
  return { s, log };
}

test('a new account: token, then account, then an acknowledged save; a failed save takes both back', async () => {
  let t = steps({});
  assert.deepEqual(await createWithSecret(t.s), { ok: true });
  assert.deepEqual(t.log, ['write', 'add', 'commit']);

  t = steps({ writeFails: true });
  assert.deepEqual(await createWithSecret(t.s), { ok: false, stage: 'secret', error: 'vault' });
  assert.deepEqual(t.log, ['write'], 'nothing is added when the token is not written');

  t = steps({ commitFails: true });
  assert.deepEqual(await createWithSecret(t.s), { ok: false, stage: 'commit', error: 'disk full' });
  assert.deepEqual(t.log, ['write', 'add', 'commit', 'delete', 'unadd'], 'the token goes before the account');

  t = steps({ commitFails: true, deleteFails: true });
  assert.deepEqual(await createWithSecret(t.s), { ok: false, stage: 'kept', error: 'disk full', cleanupError: 'vault gone' });
  assert.deepEqual(t.log, ['write', 'add', 'commit', 'delete'], 'a token that cannot be deleted keeps its account (its card removes it)');

  t = steps({ write: false, commitFails: true });
  assert.deepEqual(await createWithSecret(t.s), { ok: false, stage: 'commit', error: 'disk full' });
  assert.deepEqual(t.log, ['add', 'commit', 'unadd'], 'without a token there is nothing to delete');
});

// ---------- UI-07 / D8: every export is read back by the importer ----------

test('limits: tabs and panes well above what a real profile holds; hosts and accounts as the encrypted backup', () => {
  assert.ok(BACKUP_LIMITS.workspaces >= 500 && BACKUP_LIMITS.panesPerWorkspace >= 256);
  assert.equal(BACKUP_LIMITS.hosts, 500, 'encbackup.rs MAX_HOSTS');
  assert.equal(BACKUP_LIMITS.accounts, 100, 'encbackup.rs MAX_TOKENS = 100 folder + 100 SSH-only');
  assert.equal(MAX_BACKUP_BYTES, 5 * 1024 * 1024, 'encbackup.rs MAX_BACKUP_JSON_BYTES');
});

test('51 tabs (the old cap was 50) export and import back whole, plain and full', () => {
  const many = state({ workspaces: Array.from({ length: 51 }, (_, i) => ws(`w${i}`, `Tab ${i}`)), activeId: 'w0' });
  for (const full of [false, true]) {
    const c = checkExport(fileOf(many, full), { full });
    assert.ok(c.ok, full ? 'full' : 'plain');
    assert.equal(c.loss, null);
    const r = parseBackup(c.json, { full });
    assert.ok(r.ok && r.sections.workspaces.length === 51);
  }
});

test('at the limits: the last count that fits exports; one more is refused before anything is written', () => {
  const at = state({ workspaces: Array.from({ length: BACKUP_LIMITS.workspaces }, (_, i) => ws(`w${i}`, `T${i}`, [])) });
  assert.ok(checkExport(fileOf(at), { full: false }).ok);
  const over = state({ workspaces: Array.from({ length: BACKUP_LIMITS.workspaces + 1 }, (_, i) => ws(`w${i}`, `T${i}`, [])) });
  const c = checkExport(fileOf(over), { full: false });
  assert.ok(!c.ok && /could not read this backup back/.test(c.error) && /workspaces/.test(c.error));
  const big = state({ workspaces: [ws('w', 'Big', Array.from({ length: BACKUP_LIMITS.panesPerWorkspace }, (_, i) => pane(`p${i}`, { parked: true })))] });
  assert.ok(checkExport(fileOf(big), { full: false }).ok);
  const bigger = state({ workspaces: [ws('w', 'Big', Array.from({ length: BACKUP_LIMITS.panesPerWorkspace + 1 }, (_, i) => pane(`p${i}`, { parked: true })))] });
  assert.ok(!checkExport(fileOf(bigger), { full: false }).ok);
});

test('the byte ceiling: compact JSON when the indented one would not fit; over the ceiling anyway, refused', () => {
  // Multibyte text: the ceiling counts bytes, not characters.
  const title = 'ñ'.repeat(150);
  const panes = (w: number) => Array.from({ length: BACKUP_LIMITS.panesPerWorkspace }, (_, i) => pane(`p${w}-${i}`, { parked: true, title, spec: { program: 'pwsh.exe', args: ['-NoLogo', 'a', 'b', 'c', 'd', 'e', 'f', 'g'] } }));
  const near = state({ workspaces: Array.from({ length: 25 }, (_, i) => ws(`w${i}`, `T${i}`, panes(i))) });
  const f = fileOf(near);
  const pretty = new TextEncoder().encode(serializeBackup(f)).length;
  const compact = new TextEncoder().encode(JSON.stringify(f)).length;
  assert.ok(pretty > MAX_BACKUP_BYTES && compact <= MAX_BACKUP_BYTES, `fixture: pretty ${pretty}, compact ${compact}`);
  const c = checkExport(f, { full: false });
  assert.ok(c.ok && !c.json.includes('\n  '), 'written compact');
  assert.ok(parseBackup(c.json).ok);
  const huge = state({ workspaces: Array.from({ length: 42 }, (_, i) => ws(`w${i}`, `T${i}`, panes(i))) });
  const h = checkExport(fileOf(huge), { full: false });
  assert.ok(!h.ok && /over the 5 MB/.test(h.error));
});

test('what the importer would leave out is named (and the export still happens)', () => {
  const odd = pane('odd', { spec: { program: 'pwsh.exe', args: Array(BACKUP_LIMITS.args + 1).fill('x') } });
  const s = state({ workspaces: [ws('w', 'W', [pane('ok'), odd])] });
  const c = checkExport(fileOf(s), { full: false });
  assert.ok(c.ok);
  assert.deepEqual(c.loss, { workspaces: 0, panes: 1, hosts: 0, accounts: 0, tags: 0, themes: 0, saved: 0, closed: 0 });
  assert.match(exportLossText(c.loss), /1 pane/);
  assert.equal(exportLossText(null), '');
});

// ---------- UI-11: closing a linked tab during the autosave delay ----------

test('closing a linked tab: its saved entry takes the last snapshot (autosave on), never blanked, never the same object', () => {
  const before = saved('sw-1', ws('w', 'Linked', [pane('a')]));
  const now = saved('tmp', ws('w', 'Linked', [pane('a'), pane('b', { col: 1 })])); // a pane added, not autosaved yet
  const list = [before];
  const after = closeIntoSaved(list, 'sw-1', now, true);
  assert.equal(after[0].panes.length, 2);
  assert.equal(after[0].id, 'sw-1');
  assert.notEqual(after[0].panes, now.panes, 'a copy (Recently closed keeps its own)');
  assert.equal(closeIntoSaved(list, 'sw-1', now, false), list, 'autosave off: untouched');
  assert.equal(closeIntoSaved(list, 'sw-1', { ...now, panes: [] }, true), list, 'a tab with no panes never blanks it');
  assert.equal(closeIntoSaved(list, 'sw-x', now, true), list, 'an entry that is gone');
  assert.ok(sameContent(after[0], now) && !sameContent(before, now));
});

// ---------- UI-12: saved-tab links in a full backup ----------

function linked(): BackupState {
  const w = ws('w-l', 'Linked', [pane('p-l')], { savedId: 'sw-l' });
  const closed: ClosedTab = { ...saved('c-1', ws('w-c', 'Closed', [pane('p-c')])), closedAt: 5, savedId: 'sw-l' };
  return state({ workspaces: [w, ws('w-free', 'Free', [pane('p-f')])], activeId: 'w-l', savedWorkspaces: [saved('sw-l', w)], closedTabs: [closed] });
}

test('a full backup keeps tab links; a plain one never carries them', () => {
  const full = parseBackup(serializeBackup(fileOf(linked(), true)), { full: true });
  assert.ok(full.ok);
  assert.equal(full.sections.workspaces.find((w) => w.id === 'w-l')?.savedId, 'sw-l');
  assert.equal(full.sections.closedTabs?.[0].savedId, 'sw-l');
  const plainText = serializeBackup(fileOf(linked(), false));
  assert.ok(!plainText.includes('"savedId"'));
  // A plain file that says it anyway is not believed.
  const forged = JSON.parse(plainText);
  forged.workspaces[0].savedId = 'sw-l';
  const r = parseBackup(JSON.stringify(forged));
  assert.ok(r.ok && r.sections.workspaces[0].savedId === undefined);
});

test('a link to an entry the file does not hold is dropped (never one here)', () => {
  const f = JSON.parse(serializeBackup(fileOf(linked(), true)));
  f.workspaces[0].savedId = 'sw-elsewhere';
  f.closedTabs[0].savedId = 'sw-elsewhere';
  const r = parseBackup(JSON.stringify(f), { full: true });
  assert.ok(r.ok);
  assert.equal(r.sections.workspaces[0].savedId, undefined);
  assert.equal(r.sections.closedTabs?.[0].savedId, undefined);
});

test('Replace keeps the links (same ids as the restored saved list)', () => {
  const r = parseBackup(serializeBackup(fileOf(linked(), true)), { full: true });
  assert.ok(r.ok);
  const { state: out } = replaceFromBackup(state(), r.sections, ALL);
  assert.equal(out.workspaces.find((w) => w.id === 'w-l')?.savedId, 'sw-l');
  assert.ok(out.savedWorkspaces?.some((s) => s.id === 'sw-l'));
  assert.equal(out.closedTabs?.[0].savedId, 'sw-l');
  // Without the file's saved list (workspaces only... with an older file): links go.
  const noSaved = { ...r.sections, savedWorkspaces: undefined };
  const { state: out2 } = replaceFromBackup(state(), noSaved, ALL);
  assert.equal(out2.workspaces.find((w) => w.id === 'w-l')?.savedId, undefined);
  assert.equal(out2.closedTabs?.[0].savedId, undefined);
});

test('Merge follows a link only to an entry it added, never to one already here', () => {
  const r = parseBackup(serializeBackup(fileOf(linked(), true)), { full: true });
  assert.ok(r.ok);
  // Here: another entry with the same name and other content: the file's comes in (renamed) and its tab links to it.
  const here = state({ savedWorkspaces: [saved('sw-here', ws('x', 'Linked', [pane('o1'), pane('o2', { col: 1 })]))] });
  const { state: out } = mergeBackup(here, r.sections, ALL);
  const added = out.savedWorkspaces?.find((s) => s.id !== 'sw-here');
  assert.ok(added && added.name !== 'Linked');
  assert.equal(out.workspaces.find((w) => w.name === 'Linked')?.savedId, added.id);
  assert.equal(out.closedTabs?.[0].savedId, added.id);
  // An entry here with the file's id (the same saved tab, or not): skipped, so the file's tab is NOT tied to the one here.
  const same = state({ savedWorkspaces: [saved('sw-l', ws('w-l', 'Linked', [pane('p-l')]))] });
  const { state: out2 } = mergeBackup(same, r.sections, ALL);
  assert.equal(out2.savedWorkspaces?.length, 1);
  assert.equal(out2.workspaces.find((w) => w.name === 'Linked')?.savedId, undefined);
  assert.equal(out2.closedTabs?.[0].savedId, undefined);
});

// ---------- SEC-I01 / D9: custom environment values only by choice ----------

function withEnv(): BackupState {
  return state({
    settings: { ...DEFAULTS, agentEnv: rows([CODE_MODE_ENV, '1'], [SUBAGENTS_CONCURRENT_ENV, '3'], ['PROXY_URL', 'http://corp:3128'], ['GITHUB_TOKEN', 'ghp_x']) },
    accounts: [acc('a1', 'C:\\Users\\me\\.claude-a', rows(['TEAM', 'blue'], ['MY_PASSWORD', 'p']))],
  });
}

test('by default an export carries no custom value: only the Settings shortcut rows, and says it left them out', () => {
  const text = serializeBackup(fileOf(withEnv()));
  for (const v of ['corp:3128', 'PROXY_URL', 'blue', 'TEAM', 'ghp_x', 'MY_PASSWORD']) assert.ok(!text.includes(v), `${v} in a default export`);
  const f = JSON.parse(text);
  assert.deepEqual(f.settings.agentEnv, rows([CODE_MODE_ENV, '1'], [SUBAGENTS_CONCURRENT_ENV, '3']));
  assert.equal(f.envExcluded, true);
  assert.equal(f.accounts[0].env, undefined);
  // buildBackup itself never includes them unasked, full or not (the encrypted screen passes its box, ticked by default).
  assert.ok(!serializeBackup(fileOf(withEnv(), true)).includes('corp:3128'));
});

test('ticked: the custom values travel; a secret-named one never does', () => {
  const f = JSON.parse(serializeBackup(fileOf(withEnv(), false, true)));
  assert.deepEqual(f.settings.agentEnv.map((r: EnvRow) => r.key), [CODE_MODE_ENV, SUBAGENTS_CONCURRENT_ENV, 'PROXY_URL']);
  assert.deepEqual(f.accounts[0].env, rows(['TEAM', 'blue']));
  assert.equal(f.envExcluded, undefined);
  assert.deepEqual(envForBackup(rows(['GITHUB_TOKEN', 'x'], ['A', 'b']), true), rows(['A', 'b']));
});

test('the preview names what the box adds and what never goes, never a value', () => {
  const p = envPreview(withEnv());
  assert.deepEqual(p.custom, [{ keys: ['PROXY_URL'] }, { account: 'a1', keys: ['TEAM'] }]);
  assert.deepEqual(p.secret.sort(), ['GITHUB_TOKEN', 'MY_PASSWORD']);
  assert.ok(!JSON.stringify(p).includes('corp') && !JSON.stringify(p).includes('blue'));
  assert.deepEqual(envPreview(state()).custom, []);
});

test('restoring keeps the rows the file could not hold', () => {
  const here = rows(['PROXY_URL', 'mine'], ['GITHUB_TOKEN', 'ghp_here'], [CODE_MODE_ENV, '1']);
  // Left out: every custom row here stays; the shortcut rows come from the file.
  assert.deepEqual(restoreEnv(here, rows([SUBAGENTS_CONCURRENT_ENV, '2']), true), rows(['PROXY_URL', 'mine'], ['GITHUB_TOKEN', 'ghp_here'], [SUBAGENTS_CONCURRENT_ENV, '2']));
  // Included: the file's rows win; only the secret-named ones here (never in a file) stay.
  assert.deepEqual(restoreEnv(here, rows(['proxy_url', 'file']), false), rows(['GITHUB_TOKEN', 'ghp_here'], ['proxy_url', 'file']));
  // Never over the row cap, and the rows kept from here are not the ones cut.
  const full64 = Array.from({ length: 64 }, (_, i) => ({ key: `F${i}`, value: 'f' }));
  const out = restoreEnv(rows(['MY_TOKEN', 'keep']), full64, false);
  assert.equal(out.length, 64);
  assert.deepEqual(out[0], { key: 'MY_TOKEN', value: 'keep' });
});

test('a backup without the values does not wipe this computer\'s variables (Merge and Replace)', () => {
  const here = withEnv();
  const r = parseBackup(serializeBackup(fileOf(withEnv())));
  assert.ok(r.ok && r.sections.envExcluded === true);
  for (const fn of [mergeBackup, replaceFromBackup]) {
    const { state: out } = fn(here, r.sections, ALL);
    assert.deepEqual(out.settings.agentEnv.map((x) => x.key).sort(), [CODE_MODE_ENV, SUBAGENTS_CONCURRENT_ENV, 'GITHUB_TOKEN', 'PROXY_URL'].sort());
    assert.deepEqual(out.accounts[0].env, rows(['TEAM', 'blue'], ['MY_PASSWORD', 'p']));
  }
  // A file whose settings have no variable list at all brings none either: the rows here stay.
  const trimmed = JSON.parse(serializeBackup(fileOf(withEnv(), false, true)));
  delete trimmed.settings.agentEnv;
  const r3 = parseBackup(JSON.stringify(trimmed));
  assert.ok(r3.ok && r3.sections.envExcluded === true);
  assert.ok(mergeBackup(here, r3.sections, ALL).state.settings.agentEnv.some((x) => x.key === 'PROXY_URL' && x.value === 'http://corp:3128'));
  // A file WITH the values still keeps the secret-named rows here.
  const r2 = parseBackup(serializeBackup(fileOf(withEnv(), false, true)));
  assert.ok(r2.ok && !r2.sections.envExcluded);
  const { state: out2 } = replaceFromBackup(here, r2.sections, ALL);
  assert.ok(out2.settings.agentEnv.some((x) => x.key === 'GITHUB_TOKEN' && x.value === 'ghp_x'));
  assert.deepEqual(out2.accounts[0].env, rows(['MY_PASSWORD', 'p'], ['TEAM', 'blue']));
});

test('Replace keeps an account\'s variables when the file gives the same folder another id', () => {
  const here = state({ accounts: [acc('a-here', 'C:\\Users\\me\\.claude-a', rows(['TEAM', 'blue'], ['MY_PASSWORD', 'p']))] });
  const file = state({ accounts: [acc('a-file', 'C:/Users/me/.claude-a/')] });
  const r = parseBackup(serializeBackup(fileOf(file)));
  assert.ok(r.ok);
  const { state: out } = replaceFromBackup(here, r.sections, ALL);
  assert.deepEqual(out.accounts[0].env, rows(['TEAM', 'blue'], ['MY_PASSWORD', 'p']));
});

test('a full export with a plain SSH pane (no remote part) works and reads back', () => {
  const s = state({ hosts: [{ id: 'h1', name: 'srv', tags: [], host: 'srv.example.com', authMethod: 'agent', agentAccess: 'none' }],
    workspaces: [ws('w', 'W', [pane('s1', { kind: 'ssh', ref: 'h1', spec: { program: 'ssh', args: ['srv.example.com'] } })])] });
  const c = checkExport(fileOf(s, true), { full: true });
  assert.ok(c.ok && c.loss === null);
});

test('after a restore, a restored tab keeps its link only while it matches its saved tab (autosave on)', () => {
  const entry = saved('sw-1', ws('w1', 'A', [pane('p1')]));
  const tabs = [{ id: 'w1', savedId: 'sw-1' }, { id: 'w2', savedId: 'sw-1' }, { id: 'w3', savedId: 'sw-gone' }, { id: 'w4' }];
  const same = (id: string) => (id === 'w1' ? saved('x', ws('w1', 'A', [pane('p1')])) : saved('x', ws(id, 'B', [pane('p9'), pane('p8', { col: 1 })])));
  const restored = new Set(['w1', 'w2', 'w3', 'w4']);
  assert.deepEqual(staleRestoredLinks(tabs, [entry], restored, same, true), ['w2', 'w3']);
  assert.deepEqual(staleRestoredLinks(tabs, [entry], new Set(['w1']), same, true), [], 'tabs not from the file are never touched');
  assert.deepEqual(staleRestoredLinks(tabs, [entry], restored, same, false), [], 'autosave off: nothing is written, links stay');
  assert.deepEqual(staleRestoredLinks(tabs, [entry], restored, () => null, true), ['w1', 'w2', 'w3']);
});

// ---------- the store and the Data screen keep the order (source checks; they are Svelte) ----------

const src = (p: string) => readFileSync(new URL(p, import.meta.url), 'utf8');
const body = (code: string, start: string, end: string): string => {
  const i = code.indexOf(start);
  assert.ok(i >= 0, `missing ${start}`);
  const j = code.indexOf(end, i + start.length);
  return code.slice(i, j < 0 ? undefined : j);
};

test('store: tokens are checked three-state, removed before the account, and a new account is saved before success', () => {
  const store = src('./store.svelte.ts');
  const check = body(store, 'private async checkTokens', '\n  }\n');
  assert.match(check, /verifyTokenFlags\(/);
  assert.ok(!/catch\s*\{/.test(check), 'no catch that hides an unreadable vault');
  for (const name of ['async removeAccount(id: string)', 'async removeSshOnlyAccount(id: string)']) {
    const b = body(store, name, '\n  }\n');
    const del = b.indexOf('await deleteTokenFor(');
    const drop = b.search(/this\.(accounts|sshOnlyAccounts) = this\.\w+\.filter/);
    assert.ok(del > 0 && drop > del, `${name}: the token delete is awaited before the account goes`);
    assert.ok(b.includes('if (!gone.ok)'), `${name}: a failed delete stops the removal`);
    assert.ok(!b.includes('.catch(() => {})'), `${name}: no silenced delete`);
  }
  for (const name of ['async removeAccount(id: string)', 'async removeSshOnlyAccount(id: string)']) {
    const b = body(store, name, '\n  }\n');
    assert.match(b, /if \(this\.removing\.has\(id\)/, `${name}: a second click while waiting does nothing`);
    assert.match(b, /this\.removing\.delete\(id\)/);
  }
  const add = body(store, 'async addSshOnlyAccount(', '\n  }\n');
  assert.match(add, /accountKeptUnsaved[^\n]*return true;/, 'an account kept with its token closes the dialog (it exists)');
  assert.match(add, /await createWithSecret\(/);
  assert.match(add, /commit: \(\) => this\.flushState\(\)/);
  assert.ok(!add.includes('persistNow()'), 'no unacknowledged save');
});

test('store: a restore resolves only once the state is on disk; closing a linked tab autosaves it first', () => {
  const store = src('./store.svelte.ts');
  const apply = body(store, 'async applyBackupState(', '\n  }\n');
  assert.match(apply, /const saved = this\.flushState\(\);/);
  assert.match(apply, /await saved;/);
  const unlink = apply.indexOf('SW.staleRestoredLinks(');
  assert.ok(unlink > 0 && unlink < apply.indexOf('const saved = this.flushState()'), 'stale restored links go before the first save');
  assert.match(apply, /delete w\.savedId/);
  assert.ok(!apply.includes('persistNow()'));
  const close = body(store, 'closeWorkspace(id: string)', '\n  }\n');
  const into = close.indexOf('SW.closeIntoSaved(');
  const gone = close.indexOf('this.workspaces = this.workspaces.filter');
  assert.ok(into > 0 && gone > into, 'the saved entry is updated before the tab goes');
});

test('Data screen: success and cleanup only after the restore is saved; every export is checked; env opt-ins reset', () => {
  const ui = src('../components/SettingsData.svelte');
  const run = body(ui, 'async function runImport()', '\n  }\n');
  const commit = run.indexOf('await app.applyBackupState(');
  const cleanup = run.indexOf('staleAfterImport(cur.hosts, next.hosts, written)');
  const done = run.indexOf("settings.data.backup.doneMerge");
  assert.ok(commit > 0 && cleanup > commit && done > commit, 'commit, then cleanup and the success message');
  assert.match(body(run, 'await app.applyBackupState(', 'staleAfterImport'), /catch \(err\) \{[\s\S]*commitFailed[\s\S]*return;/);
  for (const fn of ['function saveBackup()', 'async function exportPlainNow()', 'async function copyBackup()', 'async function saveEncrypted(']) {
    const b = body(ui, fn, '\n  }\n');
    assert.match(b, /exportFor\((true|false)\)/, `${fn} goes through the export check`);
    assert.match(b, /if \(!c\.ok\)/, `${fn} stops on a refused export`);
  }
  assert.ok(!/serializeBackup\(buildBackup/.test(ui), 'no unchecked export left');
  for (const fn of ['function saveBackup()', 'async function exportPlainNow()', 'async function copyBackup()', 'async function copyJson()']) {
    assert.match(body(ui, fn, '\n  }\n'), /pEnv = P_ENV_DEFAULT/, `${fn} puts the plain env box back to its default`);
  }
  assert.match(body(ui, 'async function saveEncrypted(', '\n  }\n'), /finally \{[\s\S]*eEnv = E_ENV_DEFAULT/);
  // Owner decision (plan F0.4): the encrypted backup is a 1:1 copy, so its box starts ticked; the plain one (D9) unticked.
  assert.match(ui, /const P_ENV_DEFAULT = false;/);
  assert.match(ui, /const E_ENV_DEFAULT = true;/);
  assert.match(ui, /includeEnv: full \? eEnv : pEnv/, 'each export reads its own box');
  assert.match(ui, /let pEnv = \$state\(P_ENV_DEFAULT\);/);
  assert.match(body(ui, 'function apply()', '\n  }\n'), /restoreEnv\(app\.settings\.agentEnv, r\.settings\.agentEnv, false\)/, 'a pasted list keeps the secret-named rows here');
  assert.match(ui, /let eEnv = \$state\(E_ENV_DEFAULT\);/);
});
