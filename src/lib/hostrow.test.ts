import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  CONFIG_HOSTS_MODES, anythingAbove, claudeButtonAction, claudeButtonClick, configHostsView, configRowsPainted, hostRowActions, rowCanRemove, rowRemoveClick,
  toggleConfigHosts, toggleConfigHostsShown,
} from './hostrow.ts';
import type { ConfigHostsMode, ConfigHostsNow } from './hostrow.ts';
import { DEFAULTS, clampSettings } from './settings.ts';
import { configHostsMenu, hostMenu, hostsViewMenu } from './ctxitems.ts';
import type { HostMenuCtx, HostsViewMenuCtx } from './ctxitems.ts';
import { canDeleteHost } from './hostrow.ts';
import { hostPaneCount, hostPanesIn } from './hostsessions.ts';
import { keptSessions } from './savedws.ts';
import type { SavedWorkspace } from './savedws.ts';
import { readFileSync } from 'node:fs';
import type { MenuItem } from './ctxmenu.ts';
import { setLocale } from './i18n.ts';

setLocale('en');

const now = (o: Partial<ConfigHostsNow> = {}): ConfigHostsNow => ({ total: 3, matching: 3, anySaved: true, filtering: false, ...o });

// ---------- the setting ----------

test('setting: shown by default, old data without it is shown, garbage falls back to shown', () => {
  assert.equal(DEFAULTS.sshConfigView, 'show');
  assert.equal(clampSettings({ fontSize: 14 }).sshConfigView, 'show');
  for (const m of CONFIG_HOSTS_MODES) assert.equal(clampSettings({ sshConfigView: m }).sshConfigView, m);
  for (const bad of ['Hidden', 'fold', '', 1, null, true, ['hidden'], { hidden: true }]) {
    assert.equal(clampSettings({ sshConfigView: bad }).sshConfigView, 'show', String(bad));
  }
  // A round trip through JSON (state.json, backups) keeps it.
  assert.equal(clampSettings(JSON.parse(JSON.stringify(clampSettings({ sshConfigView: 'collapsed' })))).sshConfigView, 'collapsed');
});

// ---------- what paints ----------

test('shown: a header that folds above them when saved hosts are listed; with none, no header (as before)', () => {
  assert.deepEqual(configHostsView('show', now()), { header: 'fold', open: true, canToggle: true, note: 0, empty: false });
  assert.deepEqual(configHostsView('show', now({ anySaved: false })), { header: 'none', open: true, canToggle: false, note: 0, empty: false });
});

test('collapsed: the header always shows (even with no saved host, or nothing could unfold them), rows closed', () => {
  assert.deepEqual(configHostsView('collapsed', now()), { header: 'fold', open: false, canToggle: true, note: 0, empty: false });
  assert.deepEqual(configHostsView('collapsed', now({ anySaved: false })), { header: 'fold', open: false, canToggle: true, note: 0, empty: false });
});

test('collapsed + filter: open so no match hides, and the header does not toggle (like the sidebar sections)', () => {
  const v = configHostsView('collapsed', now({ filtering: true, matching: 1 }));
  assert.equal(v.open, true);
  assert.equal(v.canToggle, false);
  assert.equal(configHostsView('show', now({ filtering: true })).canToggle, false);
});

test('hidden: no header and no rows, whatever the filter', () => {
  for (const o of [now(), now({ anySaved: false }), now({ filtering: true }), now({ filtering: true, anySaved: false })]) {
    const v = configHostsView('hidden', o);
    assert.equal(v.header, 'none');
    assert.equal(v.open, false);
    assert.equal(v.canToggle, false);
  }
});

test('hidden: a line counts them only when it matters (filter matches, or the section would look empty)', () => {
  assert.equal(configHostsView('hidden', now()).note, 0); // saved hosts listed: hidden means out of the way
  assert.equal(configHostsView('hidden', now({ filtering: true, matching: 2 })).note, 2);
  assert.equal(configHostsView('hidden', now({ filtering: true, matching: 0 })).note, 0);
  assert.equal(configHostsView('hidden', now({ anySaved: false })).note, 3);
  assert.equal(configHostsView('hidden', now({ anySaved: false, total: 0, matching: 0 })).note, 0);
});

test('empty text: only with no saved host and no config row painted, never while filtering', () => {
  assert.equal(configHostsView('hidden', now({ anySaved: false })).empty, false); // the note says it
  assert.equal(configHostsView('hidden', now({ anySaved: false, total: 0, matching: 0 })).empty, true);
  assert.equal(configHostsView('show', now({ anySaved: false, total: 0, matching: 0 })).empty, true);
  assert.equal(configHostsView('show', now({ anySaved: false })).empty, false);
  assert.equal(configHostsView('collapsed', now({ anySaved: false })).empty, false);
  assert.equal(configHostsView('show', now()).empty, false);
  assert.equal(configHostsView('show', now({ anySaved: false, filtering: true, matching: 0 })).empty, false);
});

test('no config host matches: nothing at all, in every mode', () => {
  for (const m of CONFIG_HOSTS_MODES) {
    const v = configHostsView(m, now({ matching: 0, filtering: true }));
    assert.deepEqual([v.header, v.open, v.canToggle], ['none', false, false], m);
  }
});

test('sweep: rows paint only when not hidden; a fold header never hides a filter match; a closed fold always has a header', () => {
  for (const m of CONFIG_HOSTS_MODES) for (const anySaved of [true, false]) for (const filtering of [true, false]) for (const matching of [0, 1, 4]) {
    const v = configHostsView(m, { total: 4, matching, anySaved, filtering });
    const label = JSON.stringify({ m, anySaved, filtering, matching });
    if (m === 'hidden') assert.equal(v.open, false, label);
    if (filtering && matching && m !== 'hidden') assert.equal(v.open, true, label);
    if (matching && m !== 'hidden' && !v.open) assert.equal(v.header, 'fold', label);
    if (v.canToggle) assert.equal(v.header, 'fold', label);
  }
});

test('country flags: folded or hidden config hosts are not looked up; filtering a folded list opens (and looks up) its matches', () => {
  const rows = [{ alias: 'a' }, { alias: 'b' }];
  assert.deepEqual(configRowsPainted(configHostsView('show', now()), rows), rows);
  assert.deepEqual(configRowsPainted(configHostsView('collapsed', now()), rows), []);
  assert.deepEqual(configRowsPainted(configHostsView('hidden', now()), rows), []);
  assert.deepEqual(configRowsPainted(configHostsView('hidden', now({ filtering: true })), rows), []);
  assert.deepEqual(configRowsPainted(configHostsView('collapsed', now({ filtering: true })), rows), rows);
});

test('toggles: the header folds shown <-> collapsed; the menu check hides / shows (a folded list counts as shown)', () => {
  assert.equal(toggleConfigHosts('show'), 'collapsed');
  assert.equal(toggleConfigHosts('collapsed'), 'show');
  assert.equal(toggleConfigHosts('hidden'), 'hidden');
  assert.equal(toggleConfigHostsShown('show'), 'hidden');
  assert.equal(toggleConfigHostsShown('collapsed'), 'hidden');
  assert.equal(toggleConfigHostsShown('hidden'), 'show');
});

// ---------- menus ----------

const ids = (m: MenuItem[]) => m.filter((x) => !x.separator).map((x) => x.id);
const viewCtx = (o: Partial<HostsViewMenuCtx> = {}): HostsViewMenuCtx => ({
  sort: 'manual', configHosts: 2, hostCount: 1, configShown: true, toggleConfig() {},
  setSort() {}, newFolder() {}, importConfig() {}, importFile() {}, exportHosts() {}, ...o,
});

test('SSH menu: "Show hosts from ~/.ssh/config" is a check that runs the toggle; import stays usable while they are hidden', () => {
  let ran = 0;
  const shown = hostsViewMenu(viewCtx({ toggleConfig: () => ran++ })).find((x) => x.id === 'showConfig')!;
  assert.equal(shown.checked, true);
  shown.run?.();
  assert.equal(ran, 1);
  const hidden = hostsViewMenu(viewCtx({ configShown: false }));
  assert.equal(hidden.find((x) => x.id === 'showConfig')!.checked, false);
  assert.equal(hidden.find((x) => x.id === 'import')!.disabled, false);
});

test('SSH menu: with no config hosts the check is left out, unless they are hidden (so it can be turned back)', () => {
  assert.ok(!ids(hostsViewMenu(viewCtx({ configHosts: 0 }))).includes('showConfig'));
  assert.ok(ids(hostsViewMenu(viewCtx({ configHosts: 0, configShown: false }))).includes('showConfig'));
});

test('header menu: Collapse / Expand and Hide; no fold choice while filtering', () => {
  const m = configHostsMenu({ collapsed: false, canToggle: true, toggle() {}, hide() {} });
  assert.deepEqual(ids(m), ['toggle', 'hide']);
  assert.equal(m[0].label, 'Collapse');
  assert.equal(configHostsMenu({ collapsed: true, canToggle: true, toggle() {}, hide() {} })[0].label, 'Expand');
  assert.deepEqual(ids(configHostsMenu({ collapsed: true, canToggle: false, toggle() {}, hide() {} })), ['hide']);
});

// ---------- host row buttons ----------

test('saved host: Claude here (only with remote Claude on), Shell, Edit, Delete', () => {
  assert.deepEqual(hostRowActions({ quick: false, remoteClaude: true }), ['claude', 'shell', 'edit', 'remove']);
  assert.deepEqual(hostRowActions({ quick: false, remoteClaude: false }), ['shell', 'edit', 'remove']);
});

test('quick connection: Shell and Save only (never Claude, Edit or a delete), Save last where it always was', () => {
  for (const remoteClaude of [true, false]) assert.deepEqual(hostRowActions({ quick: true, remoteClaude }), ['shell', 'save']);
});

test('Claude button: Shift opens the dialog; one click launches only where a click on the row would (no new token path)', () => {
  assert.equal(claudeButtonAction(true, true), 'dialog');
  assert.equal(claudeButtonAction(true, false), 'dialog');
  assert.equal(claudeButtonAction(false, true), 'default');
  // «Click opens Claude» off, or no account that can launch: the choices menu, never a launch.
  assert.equal(claudeButtonAction(false, false), 'choices');
});

test('Delete from the row: only with no pane open on the host (a kept-alive session would be orphaned)', () => {
  assert.equal(rowCanRemove(0), true);
  assert.equal(rowCanRemove(1), false);
  assert.equal(rowCanRemove(7), false);
});

test('anything above them counts: a quick connection alone gives them their fold header too', () => {
  assert.equal(anythingAbove(false, 0), false);
  assert.equal(anythingAbove(true, 0), true);
  assert.equal(anythingAbove(false, 1), true);
  assert.equal(configHostsView('show', now({ anySaved: anythingAbove(false, 1) })).header, 'fold');
  assert.equal(configHostsView('show', now({ anySaved: anythingAbove(false, 1) })).empty, false);
});

const claudeRun = (shift: boolean, direct: boolean, launchAnswer?: 'manual') => {
  const calls: string[] = [];
  claudeButtonClick(shift, direct, {
    dialog: () => calls.push('dialog'),
    launch: () => { calls.push('launch'); return launchAnswer; },
    choices: () => calls.push('choices'),
  });
  return calls;
};

test('Claude button click: launches only when direct; never launches otherwise (the token path stays the row click\'s)', () => {
  assert.deepEqual(claudeRun(false, true), ['launch']);
  assert.deepEqual(claudeRun(false, false), ['choices']);
  assert.deepEqual(claudeRun(true, true), ['dialog']);
  assert.deepEqual(claudeRun(true, false), ['dialog']);
  // The policy has to pick (automatic under the manual policy): the choices open right after.
  assert.deepEqual(claudeRun(false, true, 'manual'), ['launch', 'choices']);
});

test('Delete click: arms, then deletes on the second click of the same host; never with panes open', () => {
  let removed = 0;
  const rm = () => removed++;
  assert.equal(rowRemoveClick(null, 'h1', 0, rm), 'h1');
  assert.equal(removed, 0);
  assert.equal(rowRemoveClick('h2', 'h1', 0, rm), 'h1'); // another host was armed: this one arms, nothing deleted
  assert.equal(removed, 0);
  assert.equal(rowRemoveClick('h1', 'h1', 0, rm), null);
  assert.equal(removed, 1);
  // Panes open: never armed, never deleted (even if it was armed before they opened).
  assert.equal(rowRemoveClick(null, 'h1', 2, rm), null);
  assert.equal(rowRemoveClick('h1', 'h1', 1, rm), null);
  assert.equal(rowRemoveClick('h2', 'h1', 1, rm), 'h2');
  assert.equal(removed, 1);
});

test('empty text never shows next to the fold header or the hidden note', () => {
  for (const m of CONFIG_HOSTS_MODES) for (const anySaved of [true, false]) for (const filtering of [true, false]) for (const matching of [0, 2]) {
    const v = configHostsView(m, { total: 2, matching, anySaved, filtering });
    if (v.empty) assert.ok(v.header === 'none' && !v.open && v.note === 0, JSON.stringify({ m, anySaved, filtering, matching }));
  }
});

// Every mode is handled (a new one would need its own row in these tests).
test('modes: exactly show, collapsed, hidden', () => {
  assert.deepEqual([...CONFIG_HOSTS_MODES], ['show', 'collapsed', 'hidden'] satisfies ConfigHostsMode[]);
});

// ---------- deleting a host: one rule for the row's button, the context menu and the host dialog ----------

test('every pane on the host counts: hibernated, detached, held and parked ones too, in every tab', () => {
  const ws = [
    { panes: [
      { kind: 'ssh', ref: 'h1' },
      { kind: 'ssh', ref: 'h1', sleep: 'hibernated' },
      { kind: 'agent', ref: 'h1' }, // a local agent whose account id happens to look like the host's: not a session on it
      { kind: 'ssh', ref: 'h2' },
    ] },
    { panes: [
      { kind: 'ssh', ref: 'h1', sleep: 'detached', remote: { tmux: 'orch-1' } },
      { kind: 'ssh', ref: 'h1', held: 'elsewhere' },
      { kind: 'ssh', ref: 'h1', parked: true },
    ] },
  ];
  assert.equal(hostPaneCount(ws, 'h1'), 5);
  assert.equal(hostPaneCount(ws, 'h2'), 1);
  assert.equal(hostPaneCount(ws, 'h3'), 0);
  assert.equal(hostPaneCount([], 'h1'), 0);
});

test('canDeleteHost: only with no pane open; the row button follows the same rule', () => {
  assert.equal(canDeleteHost(0), true);
  assert.equal(canDeleteHost(1), false);
  assert.equal(canDeleteHost(3), false);
});

const menuBase: HostMenuCtx = { folder: '', folders: [], canUp: false, canDown: false, connect() {}, edit() {}, up() {}, down() {}, moveTo() {}, moveToNew() {}, remove() {} };

test('context menu: "Delete" is disabled with panes open and says why; it has nothing to run', () => {
  let removed = 0;
  const busy = hostMenu({ ...menuBase, openSessions: 2, remove: () => removed++ }).find((i) => i.id === 'remove');
  assert.ok(busy);
  assert.equal(busy.disabled, true);
  assert.equal(busy.hint, 'Close its open sessions first (2)');
  assert.equal(busy.run, undefined);
  assert.equal(busy.confirm, undefined);
  const free = hostMenu({ ...menuBase, openSessions: 0, remove: () => removed++ }).find((i) => i.id === 'remove');
  assert.ok(free && !free.disabled && free.confirm, 'no panes: the usual two-click delete');
  free.run?.();
  assert.equal(removed, 1);
  // Not given (other callers): the usual item.
  assert.ok(!hostMenu(menuBase).find((i) => i.id === 'remove')?.disabled);
});

test('the store refuses on its own: deleteHost checks the open panes before removing anything, and every caller goes through it', () => {
  const store = readFileSync(new URL('./store.svelte.ts', import.meta.url), 'utf8');
  const body = store.slice(store.indexOf('  deleteHost(id: string): boolean {'), store.indexOf('// ---------- hosts: folders'));
  assert.ok(body.length > 0, 'deleteHost found');
  const guard = body.indexOf('if (!canDeleteHost(n))');
  const filter = body.indexOf('this.hosts = this.hosts.filter');
  const secrets = body.indexOf('secretDelete');
  assert.ok(guard > 0 && body.slice(guard, filter).includes('return false;'), 'refuses and returns');
  assert.ok(guard < filter && guard < secrets, 'the check comes before the host or its secrets go');
  assert.ok(body.includes('const n = this.hostPaneCount(id);'));
  assert.ok(store.includes('hostPaneCount(id: string): number { return hostPaneCount(this.workspaces, id); }'), 'counts every tab');
  // The dialog closes only when it was deleted; the sidebar's menu gets the count; the row deletes only through the store.
  const dialog = readFileSync(new URL('../components/HostDialog.svelte', import.meta.url), 'utf8');
  assert.ok(dialog.includes('if (app.deleteHost(h.id)) app.hostDialog = null;'));
  const side = readFileSync(new URL('../components/Sidebar.svelte', import.meta.url), 'utf8');
  assert.ok(side.includes('openSessions: app.hostPaneCount(h.id),'));
  assert.ok(side.includes('if (!app.deleteHost(h.id)) return;'), 'the row moves focus only after a real delete');
  // deleteHost is the only code that removes one host (a backup Replace swaps the whole list: see SECURITY.md).
  const others = store.split('this.hosts = this.hosts.filter').length - 1;
  assert.equal(others, 1, 'only deleteHost removes a saved host');
});

test('saved and closed tabs never block a delete, but their kept-alive sessions on that host are named', () => {
  const sw = (panes: Record<string, unknown>[]) => ({ id: 's', name: 'S', savedAt: 0, cols: [1], rows: [1], panes } as unknown as SavedWorkspace);
  const tabs = [
    sw([{ kind: 'ssh', title: 'api', ref: 'h1', remote: { tmux: 'orch-a' } }, { kind: 'ssh', title: 'web', ref: 'h2', remote: { tmux: 'orch-b' } }, { kind: 'ssh', title: 'sh', ref: 'h1' }, { kind: 'agent', title: 'local', ref: 'h1', remote: { tmux: 'orch-z' } }]),
    sw([{ kind: 'ssh', title: 'db', ref: 'h1', remote: { tmux: 'orch-c' } }]),
  ];
  assert.deepEqual(keptSessions(hostPanesIn(tabs, 'h1')), ['api (orch-a)', 'db (orch-c)']);
  assert.deepEqual(keptSessions(hostPanesIn(tabs, 'h3')), []);
  assert.equal(tabs[0].panes.length, 4, 'the tabs themselves are untouched');
  const store = readFileSync(new URL('./store.svelte.ts', import.meta.url), 'utf8');
  const body = store.slice(store.indexOf('  deleteHost(id: string): boolean {'), store.indexOf('// ---------- hosts: folders'));
  assert.ok(body.includes('SW.keptSessions(hostPanesIn([...this.savedWorkspaces, ...this.closedTabs], id))'), 'both lists are looked at');
  assert.ok(body.indexOf('hostDeletedKept') > body.indexOf('this.hosts = this.hosts.filter'), 'only after a real delete');
  assert.ok(body.includes("if (kept.length) this.toast(t('store.toast.hostDeletedKept', { name: h.name || h.host, names: kept.join(', ') }));"), 'the notice is shown when there is any');
});
