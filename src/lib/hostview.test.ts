import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  HOSTS_SORTS, addFolder, buildHostView, canStepHost, cleanFolderList, compareNames, deleteFolder, folderOf, folderOrder,
  freeFolderName, freezeOrder, moveFolder, moveHost, renameFolder, sortHosts, stepFolder, stepHost, toggleCollapsed,
} from './hostview.ts';
import { DEFAULTS, clampSettings } from './settings.ts';
import { normalizeHost } from './model.ts';
import type { Host } from './model.ts';
import { buildBackup, parseBackup } from './backup.ts';

const mk = (id: string, name: string, group?: string): Host => ({ id, name, host: `${id}.lan`, tags: [], authMethod: 'agent', agentAccess: 'none', ...(group ? { group } : {}) });
const ids = (l: readonly Host[]) => l.map((h) => h.id);
/** Summarized view: "folder: ids". */
const view = (hosts: Host[], o: Partial<Parameters<typeof buildHostView>[1]> = {}) =>
  buildHostView(hosts, { sort: 'manual', folders: [], collapsed: [], ...o }).map((f) => `${f.name || '-'}:${ids(f.hosts).join(',')}`);

// Saved order deliberately unsorted.
const H = (): Host[] => [
  mk('z', 'zeta', 'Prod'),
  mk('a', 'Álamo', 'Prod'),
  mk('n', 'nube'),
  mk('b', 'beta', 'Dev'),
  mk('w10', 'web10', 'Prod'),
  mk('w2', 'web2', 'Prod'),
  mk('c', 'casa'),
];

test('old data without order: folders A-Z, "no folder" last, hosts in the saved order (as always)', () => {
  assert.deepEqual(view(H()), ['Dev:b', 'Prod:z,a,w10,w2', '-:n,c']);
});

test('order by name: ignoring case and accents and with natural numbers; folders A-Z too', () => {
  assert.deepEqual(view(H(), { sort: 'name', folders: ['Prod', 'Dev'] }), ['Dev:b', 'Prod:a,w2,w10,z', '-:c,n']);
  assert.equal(compareNames('álamo', 'Alamo'), 0);
  assert.ok(compareNames('web2', 'web10') < 0);
  assert.deepEqual(HOSTS_SORTS, ['manual', 'name']);
});

test('sortHosts doesn\'t mutate and is stable on ties', () => {
  const l = [mk('1', 'x'), mk('2', 'X'), mk('3', 'a')];
  const before = ids(l);
  assert.deepEqual(ids(sortHosts(l, 'name')), ['3', '1', '2']);
  assert.deepEqual(ids(l), before);
  assert.deepEqual(ids(sortHosts(l, 'manual')), before);
});

test('saved folder order wins; the missing ones go after A-Z; empty ones in the list are shown', () => {
  const h = H();
  assert.deepEqual(folderOrder(h, ['Prod', 'Empty']), ['Prod', 'Empty', 'Dev']);
  assert.deepEqual(view(h, { folders: ['Prod', 'Empty'] }), ['Prod:z,a,w10,w2', 'Empty:', 'Dev:b', '-:n,c']);
});

test('text filter: only folders with results, and expanded', () => {
  const v = buildHostView(H(), { sort: 'manual', folders: [], collapsed: ['Prod'], text: 'web' });
  assert.deepEqual(v.map((f) => [f.name, ids(f.hosts), f.total, f.collapsed]), [['Prod', ['w10', 'w2'], 4, false]]);
  assert.deepEqual(view(H(), { text: 'zzz' }), []);
  // without text, the collapsed one is marked (its hosts stay in the view for the counter)
  const p = buildHostView(H(), { sort: 'manual', folders: [], collapsed: ['Prod'] }).find((f) => f.name === 'Prod')!;
  assert.equal(p.collapsed, true);
  assert.equal(p.total, 4);
});

test('"no folder" only appears if it has hosts', () => {
  assert.deepEqual(view([mk('x', 'x', 'A')]), ['A:x']);
});

test('moving a host within its folder (before another and to the end)', () => {
  const h = H();
  const r = moveHost(h, 'w2', 'Prod', 'z');
  assert.deepEqual(view(r), ['Dev:b', 'Prod:w2,z,a,w10', '-:n,c']);
  assert.deepEqual(view(moveHost(h, 'z', 'Prod', null)), ['Dev:b', 'Prod:a,w10,w2,z', '-:n,c']);
  assert.deepEqual(ids(h), ['z', 'a', 'n', 'b', 'w10', 'w2', 'c'], 'doesn\'t mutate');
});

test('moving a host to another folder changes its group; to "no folder" removes it', () => {
  const r = moveHost(H(), 'a', 'Dev', 'b');
  assert.equal(r.find((x) => x.id === 'a')!.group, 'Dev');
  assert.deepEqual(view(r), ['Dev:a,b', 'Prod:z,w10,w2', '-:n,c']);
  const u = moveHost(H(), 'b', '', 'c');
  assert.equal('group' in u.find((x) => x.id === 'b')!, false);
  assert.deepEqual(view(u, { folders: ['Dev'] }), ['Dev:', 'Prod:z,a,w10,w2', '-:n,b,c']);
  // to an empty folder
  assert.deepEqual(view(moveHost(H(), 'n', 'Empty', null), { folders: ['Empty'] }), ['Empty:n', 'Dev:b', 'Prod:z,a,w10,w2', '-:c']);
  // unknown id: identical copy
  assert.deepEqual(ids(moveHost(H(), 'nope', 'Dev', null)), ids(H()));
});

test('Alt+↑/↓: one place; at the edge it jumps to the neighbouring folder', () => {
  const h = H();
  assert.deepEqual(view(stepHost(h, [], 'a', -1)), ['Dev:b', 'Prod:a,z,w10,w2', '-:n,c']);
  assert.deepEqual(view(stepHost(h, [], 'a', 1)), ['Dev:b', 'Prod:z,w10,a,w2', '-:n,c']);
  // first of Prod moves up: to the end of Dev
  assert.deepEqual(view(stepHost(h, [], 'z', -1)), ['Dev:b,z', 'Prod:a,w10,w2', '-:n,c']);
  // last of Prod moves down: to the start of "no folder"
  assert.deepEqual(view(stepHost(h, [], 'w2', 1)), ['Dev:b', 'Prod:z,a,w10', '-:w2,n,c']);
  // ends: no changes
  assert.equal(canStepHost(h, [], 'b', -1), false);
  assert.equal(canStepHost(h, [], 'c', 1), false);
  assert.equal(canStepHost(h, [], 'b', 1), true);
});

test('moving folders and moving them up/down', () => {
  const h = H();
  assert.deepEqual(moveFolder(h, [], 'Prod', 'Dev'), ['Prod', 'Dev']);
  assert.deepEqual(moveFolder(h, ['Prod', 'Dev', 'X'], 'Prod', null), ['Dev', 'X', 'Prod']);
  assert.deepEqual(stepFolder(h, [], 'Dev', 1), ['Prod', 'Dev']);
  assert.deepEqual(stepFolder(h, [], 'Dev', -1), ['Dev', 'Prod']);
  assert.deepEqual(moveFolder(h, [], 'nope', 'Dev'), ['Dev', 'Prod']);
});

test('freezing A-Z as manual: what is visible doesn\'t change when switching to Manual', () => {
  const h = H();
  const f = freezeOrder(h, ['Prod', 'Dev'], 'name');
  assert.deepEqual(f.folders, ['Dev', 'Prod']);
  assert.deepEqual(view(f.hosts, { folders: f.folders }), view(h, { sort: 'name', folders: ['Prod', 'Dev'] }));
});

test('renaming a folder: the hosts follow it; if it already exists, they merge', () => {
  const r = renameFolder(H(), ['Prod', 'Dev'], ['Prod'], 'Prod', 'Production');
  assert.deepEqual(r.folders, ['Production', 'Dev']);
  assert.deepEqual(r.collapsed, ['Production']);
  assert.equal(r.hosts.filter((x) => x.group === 'Production').length, 4);
  const m = renameFolder(H(), ['Prod', 'Dev'], ['Dev'], 'Dev', 'Prod');
  assert.deepEqual(m.folders, ['Prod']);
  assert.deepEqual(m.collapsed, []);
  assert.deepEqual(view(m.hosts, { folders: m.folders }), ['Prod:z,a,b,w10,w2', '-:n,c']);
  const same = renameFolder(H(), [], [], 'Dev', '  ');
  assert.deepEqual(same.folders, ['Dev', 'Prod']);
});

test('deleting a folder: its hosts move to "no folder" without losing any or their order', () => {
  const d = deleteFolder(H(), ['Prod', 'Dev'], ['Prod'], 'Prod');
  assert.equal(d.hosts.length, 7);
  assert.deepEqual(d.folders, ['Dev']);
  assert.deepEqual(d.collapsed, []);
  assert.deepEqual(view(d.hosts, { folders: d.folders }), ['Dev:b', '-:z,a,n,w10,w2,c']);
});

test('new folder: free name and at the end', () => {
  const h = H();
  assert.equal(freeFolderName(h, [], 'New folder'), 'New folder');
  const f = addFolder(h, [], 'New folder');
  assert.deepEqual(f, ['Dev', 'Prod', 'New folder']);
  assert.equal(freeFolderName(h, f, 'new FOLDER'), 'new FOLDER 2');
  assert.deepEqual(addFolder(h, f, 'Dev'), f, 'repeated: no changes');
});

test('collapse / expand', () => {
  assert.deepEqual(toggleCollapsed([], 'A'), ['A']);
  assert.deepEqual(toggleCollapsed(['A', 'B'], 'A'), ['B']);
});

test('folderOf trims and treats empty as "no folder"', () => {
  assert.equal(folderOf({ group: '  ' }), '');
  assert.equal(folderOf({ group: ' Prod ' }), 'Prod');
  assert.equal(folderOf({}), '');
});

test('settings: default values, cleaning and old data without the fields', () => {
  assert.equal(DEFAULTS.hostsSort, 'manual');
  const old = clampSettings({ fontSize: 14 });
  assert.deepEqual([old.hostsSort, old.hostFolders, old.hostFoldersCollapsed], ['manual', [], []]);
  const s = clampSettings({ hostsSort: 'name', hostFolders: [' Prod ', 'Prod', '', 3, 'Dev'], hostFoldersCollapsed: 'x' });
  assert.deepEqual([s.hostsSort, s.hostFolders, s.hostFoldersCollapsed], ['name', ['Prod', 'Dev'], []]);
  assert.equal(clampSettings({ hostsSort: 'lastUsed' }).hostsSort, 'manual');
  assert.equal(cleanFolderList(Array.from({ length: 500 }, (_, i) => `f${i}`)).length, 200);
});

test('migration: hosts saved without order keep their order on load', () => {
  const raw = [{ id: 'h2', name: 'b', host: 'b' }, { id: 'h1', name: 'a', host: 'a', group: 'G' }, { id: 'h3', name: 'c', host: 'c' }];
  const hosts = raw.map((r) => normalizeHost(r as Host));
  assert.deepEqual(view(hosts), ['G:h1', '-:h2,h3']);
});

test('full backup: keeps the order of the hosts, their folder and the folder order/collapsing', () => {
  const h = moveHost(H(), 'w2', 'Dev', null);
  const settings = clampSettings({ hostsSort: 'manual', hostFolders: ['Prod', 'Dev'], hostFoldersCollapsed: ['Dev'] });
  const file = buildBackup({ settings, hosts: h, accounts: [], customThemes: [], workspaces: [], activeId: '', ignoredDirs: [] }, { appVersion: 't' });
  const back = parseBackup(JSON.stringify(file));
  assert.ok(back.ok);
  if (!back.ok) return;
  assert.deepEqual(ids(back.sections.hosts), ids(h));
  assert.equal(back.sections.hosts.find((x) => x.id === 'w2')!.group, 'Dev');
  assert.deepEqual(back.sections.settings!.hostFolders, ['Prod', 'Dev']);
  assert.deepEqual(back.sections.settings!.hostFoldersCollapsed, ['Dev']);
});
