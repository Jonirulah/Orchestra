import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  DEFAULT_SIDEBAR_LAYOUT, SIDEBAR_SECTIONS, applySidebarPreset, canMoveSection, cleanSidebarLayout, defaultSidebarLayout, moveSection,
  sectionFolded, sectionOpen, setSectionHidden, shownSections, sidebarPresetOf, toggleSectionCollapsed, usageBoxRows,
} from './sidebarlayout.ts';
import type { SidebarLayout } from './sidebarlayout.ts';
import { DEFAULTS, SECTION_KEYS, clampSettings, parseImport, resetSection } from './settings.ts';
import { buildBackup, mergeBackup, parseBackup, replaceFromBackup, serializeBackup } from './backup.ts';
import type { BackupPicks, BackupState } from './backup.ts';
import type { Quota } from './policy.ts';
import { setLocale } from './i18n.ts';
import { sectionMenu, sidebarMenu } from './ctxitems.ts';

const L = (p: Partial<SidebarLayout> = {}): SidebarLayout => ({ ...defaultSidebarLayout(), ...p });
const NOW = 1_900_000_000;

// ---------- defaults: today's sidebar, exactly ----------

test('the default layout is today\'s sidebar: same order, nothing hidden or folded, no quota footer', () => {
  assert.deepEqual(defaultSidebarLayout(), { order: ['agents', 'accounts', 'ssh', 'local', 'background'], hidden: [], collapsed: [], usageBox: false });
  assert.deepEqual(DEFAULTS.sidebarLayout, defaultSidebarLayout());
  assert.deepEqual(clampSettings({}).sidebarLayout, defaultSidebarLayout());
});

test('shown sections with the default layout: Active agents only with agents, Background only with parked panes (as always)', () => {
  const d = defaultSidebarLayout();
  assert.deepEqual(shownSections(d, { agents: 0, parked: 0 }), ['accounts', 'ssh', 'local']);
  assert.deepEqual(shownSections(d, { agents: 2, parked: 0 }), ['agents', 'accounts', 'ssh', 'local']);
  assert.deepEqual(shownSections(d, { agents: 0, parked: 1 }), ['accounts', 'ssh', 'local', 'background']);
});

test('defaultSidebarLayout / clean return fresh arrays: changing one never writes into DEFAULTS', () => {
  const a = defaultSidebarLayout();
  a.order.reverse(); a.hidden.push('ssh'); a.collapsed.push('ssh');
  assert.deepEqual(defaultSidebarLayout().order, [...SIDEBAR_SECTIONS]);
  const c = cleanSidebarLayout(DEFAULTS.sidebarLayout);
  c.hidden.push('local');
  assert.deepEqual(DEFAULTS.sidebarLayout.hidden, []);
  assert.notEqual(c.order, DEFAULTS.sidebarLayout.order);
  assert.ok(Object.isFrozen(DEFAULT_SIDEBAR_LAYOUT));
});

// ---------- validation ----------

test('clean: junk gives the default and never throws', () => {
  for (const v of [undefined, null, 7, 'x', [], { order: 'ssh' }, { order: [1, null, {}] }]) assert.deepEqual(cleanSidebarLayout(v), defaultSidebarLayout(), JSON.stringify(v));
});

test('clean: unknown ids (a newer version\'s section) and duplicates are dropped, the known order kept', () => {
  const c = cleanSidebarLayout({ order: ['ssh', 'future', 'ssh', 'local', 'agents', 'accounts', 'background'], hidden: ['future', 'accounts', 'accounts'], collapsed: ['nope', 'local'] });
  assert.deepEqual(c.order, ['ssh', 'local', 'agents', 'accounts', 'background']);
  assert.deepEqual(c.hidden, ['accounts']);
  assert.deepEqual(c.collapsed, ['local']);
});

test('clean: a section missing from the order goes back next to its default neighbour (an older state never loses one)', () => {
  // SSH moved first, Local missing: Local comes back after SSH (its default predecessor), not at the end.
  assert.deepEqual(cleanSidebarLayout({ order: ['ssh', 'agents', 'accounts', 'background'] }).order, ['ssh', 'local', 'agents', 'accounts', 'background']);
  // The first one missing goes first.
  assert.deepEqual(cleanSidebarLayout({ order: ['ssh', 'accounts', 'local', 'background'] }).order, ['agents', 'ssh', 'accounts', 'local', 'background']);
  // Every one missing: the default.
  assert.deepEqual(cleanSidebarLayout({ order: [] }).order, [...SIDEBAR_SECTIONS]);
});

test('clean: Background is never hidden or folded, whatever the file says', () => {
  const c = cleanSidebarLayout({ hidden: ['background', 'local'], collapsed: ['background'] });
  assert.deepEqual(c.hidden, ['local']);
  assert.deepEqual(c.collapsed, []);
});

test('clean: the quota footer is on only with a real true', () => {
  assert.equal(cleanSidebarLayout({ usageBox: true }).usageBox, true);
  for (const v of ['true', 1, null, undefined, {}]) assert.equal(cleanSidebarLayout({ usageBox: v }).usageBox, false);
});

// ---------- changes ----------

test('hiding and showing: a hidden section leaves the sidebar but keeps its place in the order', () => {
  const h = setSectionHidden(L(), 'accounts', true);
  assert.deepEqual(h.hidden, ['accounts']);
  assert.deepEqual(h.order, [...SIDEBAR_SECTIONS]);
  assert.deepEqual(shownSections(h, { agents: 1, parked: 0 }), ['agents', 'ssh', 'local']);
  assert.deepEqual(setSectionHidden(h, 'accounts', false).hidden, []);
  // Already in that state: the same object (nothing to save).
  assert.equal(setSectionHidden(h, 'accounts', true), h);
});

test('Background can\'t be hidden: it is the only list of parked panes', () => {
  const l = L();
  assert.equal(setSectionHidden(l, 'background', true), l);
  assert.deepEqual(shownSections(cleanSidebarLayout({ hidden: ['agents', 'accounts', 'ssh', 'local', 'background'] }), { agents: 3, parked: 1 }), ['background']);
});

test('fold state toggles per section and Background has none', () => {
  const a = toggleSectionCollapsed(L(), 'ssh');
  assert.deepEqual(a.collapsed, ['ssh']);
  assert.deepEqual(toggleSectionCollapsed(a, 'ssh').collapsed, []);
  const l = L();
  assert.equal(toggleSectionCollapsed(l, 'background'), l);
});

test('sectionOpen: rows painted only when the section is shown and not folded; the filter unfolds, never unhides', () => {
  const none = { agents: 0, parked: 0 };
  assert.equal(sectionOpen(L(), 'ssh', none, false), true);
  assert.equal(sectionOpen(L({ hidden: ['ssh'] }), 'ssh', none, false), false, 'hidden through the layout');
  assert.equal(sectionOpen(L({ hidden: ['ssh'] }), 'ssh', none, true), false, 'typing in the filter never shows a hidden section');
  assert.equal(sectionOpen(L({ collapsed: ['ssh'] }), 'ssh', none, false), false, 'folded');
  assert.equal(sectionOpen(L({ collapsed: ['ssh'] }), 'ssh', none, true), true, 'folded, but the filter shows its results');
  assert.equal(sectionOpen(L({ hidden: ['accounts'], collapsed: ['local'] }), 'ssh', none, false), true, 'other sections play no part');
  assert.equal(sectionOpen(applySidebarPreset(L(), 'servers'), 'ssh', none, false), true, 'the servers preset keeps SSH');
  assert.equal(sectionOpen(L(), 'agents', none, false), false, 'Active agents with no agents is not painted');
  assert.equal(sectionFolded(L({ collapsed: ['ssh'] }), 'ssh', false), true);
  assert.equal(sectionFolded(L({ collapsed: ['ssh'] }), 'ssh', true), false);
  assert.equal(sectionFolded(L({ collapsed: ['accounts'] }), 'ssh', false), false);
});

test('move: swaps with the neighbour; at the edges nothing moves', () => {
  assert.deepEqual(moveSection(L(), 'ssh', -1).order, ['agents', 'ssh', 'accounts', 'local', 'background']);
  assert.deepEqual(moveSection(L(), 'ssh', 1).order, ['agents', 'accounts', 'local', 'ssh', 'background']);
  const l = L();
  assert.equal(moveSection(l, 'agents', -1), l);
  assert.equal(moveSection(l, 'background', 1), l);
  assert.equal(canMoveSection(l, 'agents', -1), false);
  assert.equal(canMoveSection(l, 'agents', 1), true);
  assert.equal(canMoveSection(l, 'background', 1), false);
});

test('move with a skip list: past the hidden sections (the sidebar passes every section not shown)', () => {
  const l = L({ hidden: ['accounts'] });
  // SSH up past the hidden Accounts: it lands above the next shown one, Active agents.
  assert.deepEqual(moveSection(l, 'ssh', -1, l.hidden).order, ['ssh', 'agents', 'accounts', 'local', 'background']);
  // Only hidden ones above: it can't move up.
  const h = L({ hidden: ['agents', 'accounts'] });
  assert.equal(canMoveSection(h, 'ssh', -1, h.hidden), false);
  assert.equal(moveSection(h, 'ssh', -1, h.hidden), h);
  // Settings (no skip) moves one step, hidden or not.
  assert.deepEqual(moveSection(h, 'ssh', -1).order, ['agents', 'ssh', 'accounts', 'local', 'background']);
});

// ---------- presets ----------

test('the «Servers + quota» preset: only SSH (Background still by itself) and the quota footer; folds kept', () => {
  const s = applySidebarPreset(L({ collapsed: ['ssh'] }), 'servers');
  assert.deepEqual(shownSections(s, { agents: 4, parked: 0 }), ['ssh']);
  assert.deepEqual(shownSections(s, { agents: 4, parked: 2 }), ['ssh', 'background']);
  assert.equal(s.usageBox, true);
  assert.deepEqual(s.collapsed, ['ssh']);
  assert.equal(sidebarPresetOf(s), 'servers');
  // A valid layout (what clean would keep).
  assert.deepEqual(cleanSidebarLayout(s), s);
});

test('the «Default» preset gives today\'s layout back, keeping folds; a custom layout matches no preset', () => {
  const custom = L({ order: ['ssh', 'agents', 'accounts', 'local', 'background'], hidden: ['local'], collapsed: ['accounts'], usageBox: true });
  assert.equal(sidebarPresetOf(custom), null);
  const d = applySidebarPreset(custom, 'default');
  assert.deepEqual(d, { ...defaultSidebarLayout(), collapsed: ['accounts'] });
  assert.equal(sidebarPresetOf(d), 'default');
  assert.equal(sidebarPresetOf(defaultSidebarLayout()), 'default');
});

// ---------- settings: persistence, reset, import ----------

test('settings: the layout goes through clampSettings and is part of «General» (Reset section)', () => {
  assert.ok((SECTION_KEYS.general as readonly string[]).includes('sidebarLayout'));
  const s = clampSettings({ sidebarLayout: { order: ['ssh', 'agents', 'accounts', 'local', 'background'], hidden: ['local'], collapsed: ['ssh'], usageBox: true } });
  assert.deepEqual(s.sidebarLayout, { order: ['ssh', 'agents', 'accounts', 'local', 'background'], hidden: ['local'], collapsed: ['ssh'], usageBox: true });
  // Saved and read back (state.json is JSON): the same.
  assert.deepEqual(clampSettings(JSON.parse(JSON.stringify(s))).sidebarLayout, s.sidebarLayout);
});

test('Reset section (General) restores order, hidden and footer, but keeps what is folded; never shares DEFAULTS', () => {
  const cur = clampSettings({ sidebarLayout: { order: ['ssh', 'agents', 'accounts', 'local', 'background'], hidden: ['local'], collapsed: ['accounts'], usageBox: true } });
  const r = resetSection(cur, 'general');
  assert.deepEqual(r.sidebarLayout, { ...defaultSidebarLayout(), collapsed: ['accounts'] });
  assert.notEqual(r.sidebarLayout, DEFAULTS.sidebarLayout);
  r.sidebarLayout.hidden.push('ssh');
  assert.deepEqual(DEFAULTS.sidebarLayout.hidden, []);
  // Another section's reset doesn't touch it.
  assert.equal(resetSection(cur, 'terminal').sidebarLayout, cur.sidebarLayout);
});

test('a pasted settings JSON can carry the layout (it is UI only)', () => {
  const r = parseImport(JSON.stringify({ sidebarLayout: { hidden: ['accounts'], usageBox: true } }), DEFAULTS);
  assert.ok(r.ok);
  assert.deepEqual(r.settings.sidebarLayout.hidden, ['accounts']);
  assert.equal(r.settings.sidebarLayout.usageBox, true);
});

// ---------- backups (plain and the full one inside an encrypted file) ----------

const BLANK_WS = { id: 'ws-1', name: 'Main', cols: [1], rows: [1], panes: [] };
function stateWith(layout: unknown): BackupState {
  return { settings: clampSettings({ sidebarLayout: layout }), hosts: [], accounts: [], customThemes: [], workspaces: [BLANK_WS], activeId: 'ws-1', ignoredDirs: [] } as unknown as BackupState;
}
const PICK_SETTINGS: BackupPicks = { settings: true, hosts: false, accounts: false, themes: false, workspaces: false };
const MINE = { order: ['ssh', 'agents', 'accounts', 'local', 'background'], hidden: ['agents', 'accounts', 'local'], collapsed: ['ssh'], usageBox: true };

for (const full of [false, true]) {
  test(`backup (${full ? 'full, as in an encrypted file' : 'plain'}): the sidebar layout travels and is restored`, () => {
    const file = serializeBackup(buildBackup(stateWith(MINE), { appVersion: '0.6.2', full }));
    const parsed = parseBackup(file, { full });
    assert.ok(parsed.ok);
    for (const apply of [mergeBackup, replaceFromBackup]) {
      const res = apply(stateWith(undefined), parsed.sections, PICK_SETTINGS);
      assert.deepEqual(res.state.settings.sidebarLayout, MINE, apply.name);
    }
  });
}

test('backup: a newer version\'s layout (unknown section, junk) is read safely', () => {
  const st = stateWith(MINE);
  const b = buildBackup(st, { appVersion: '0.6.2' });
  (b.settings as unknown as Record<string, unknown>).sidebarLayout = { order: ['zeta', 'ssh', 'ssh'], hidden: ['zeta', 'background', 'local'], collapsed: 5, usageBox: 'yes' };
  const parsed = parseBackup(JSON.stringify(b));
  assert.ok(parsed.ok);
  const res = replaceFromBackup(stateWith(undefined), parsed.sections, PICK_SETTINGS);
  assert.deepEqual(res.state.settings.sidebarLayout, { order: ['agents', 'accounts', 'ssh', 'local', 'background'], hidden: ['local'], collapsed: [], usageBox: false });
});

test('backup: without the settings pick the layout here stays', () => {
  const file = serializeBackup(buildBackup(stateWith(MINE), { appVersion: '0.6.2' }));
  const parsed = parseBackup(file);
  assert.ok(parsed.ok);
  const res = replaceFromBackup(stateWith(undefined), parsed.sections, { ...PICK_SETTINGS, settings: false });
  assert.deepEqual(res.state.settings.sidebarLayout, defaultSidebarLayout());
});

// ---------- quota footer ----------

const acc = (id: string, name = id, color = '#fff') => ({ id, name, color });
const q = (five?: number, seven?: number, extra: Partial<Quota> = {}): Quota => ({
  ...(five !== undefined ? { fiveHour: { used: five, resetsAt: NOW + 3600 } } : {}),
  ...(seven !== undefined ? { sevenDay: { used: seven, resetsAt: NOW + 86400 } } : {}),
  at: NOW - 10, ...extra,
});

test('footer rows: only accounts with a 5 h or 7 d window, in the order given; no data = no rows', () => {
  const rows = usageBoxRows([acc('a'), acc('b'), acc('c'), acc('d')], { a: q(40, 10), c: q(undefined, 70), d: {} }, NOW);
  assert.deepEqual(rows.map((r) => r.id), ['a', 'c']);
  assert.equal(rows[0].five?.pct, 40);
  assert.equal(rows[0].seven?.pct, 10);
  assert.equal(rows[1].five, null);
  assert.equal(rows[1].seven?.level, 'warn');
  assert.deepEqual(usageBoxRows([acc('a')], {}, NOW), []);
  assert.deepEqual(usageBoxRows([], { a: q(1, 1) }, NOW), []);
});

test('footer rows: a renewed window shows 0 %, a model limit alone makes no row (it has no column), and is listed when there is one', () => {
  const old: Quota = { fiveHour: { used: 90, resetsAt: NOW - 5 }, at: NOW - 9000 };
  assert.equal(usageBoxRows([acc('a')], { a: old }, NOW)[0].five?.pct, 0);
  const onlyModel: Quota = { at: NOW, limits: [{ kind: 'weekly_scoped', percent: 95, resetsAt: NOW + 999, scope: 'Fable', active: true }] };
  assert.deepEqual(usageBoxRows([acc('a')], { a: onlyModel }, NOW), []);
  const both = q(10, 20, { limits: [{ kind: 'weekly_scoped', percent: 95, resetsAt: NOW + 999, scope: 'Fable', active: true }] });
  const r = usageBoxRows([acc('a')], { a: both }, NOW)[0];
  assert.equal(r.seven?.pct, 20); // the 7 d column is always the general weekly window
  assert.deepEqual(r.models.map((m) => m.label), ['Fable']);
});

test('footer rows: linked accounts (one subscription, one quota) make one line with both names', () => {
  const shared = q(50, 30);
  const rows = usageBoxRows([acc('a', 'Main', '#a00'), acc('x', 'Other'), acc('b', 'Work')], { a: shared, b: shared, x: q(5, 5) }, NOW, [['a', 'b']]);
  assert.deepEqual(rows.map((r) => [r.id, r.names, r.color]), [['a', ['Main', 'Work'], '#a00'], ['x', ['Other'], '#fff']]);
});

test('footer rows: the read time is carried for the stale warning', () => {
  assert.equal(usageBoxRows([acc('a')], { a: q(1, 1) }, NOW)[0].at, NOW - 10);
});

// ---------- menus ----------

test('section header menu: fold, move, hide and the layout; Background offers neither fold nor hide', () => {
  setLocale('en');
  const calls: string[] = [];
  const base = { collapsible: true, collapsed: false, hideable: true, canUp: false, canDown: true,
    toggle: () => calls.push('toggle'), up: () => calls.push('up'), down: () => calls.push('down'), hide: () => calls.push('hide'), layout: () => calls.push('layout') };
  const m = sectionMenu(base);
  assert.deepEqual(m.filter((i) => !i.separator).map((i) => i.id), ['toggle', 'up', 'down', 'hide', 'layout']);
  assert.equal(m.find((i) => i.id === 'toggle')?.label, 'Collapse');
  assert.equal(m.find((i) => i.id === 'up')?.disabled, true);
  assert.equal(m.find((i) => i.id === 'down')?.disabled, false);
  for (const i of m) i.run?.();
  assert.deepEqual(calls, ['toggle', 'up', 'down', 'hide', 'layout']);
  assert.equal(sectionMenu({ ...base, collapsed: true }).find((i) => i.id === 'toggle')?.label, 'Expand');
  const bg = sectionMenu({ ...base, collapsible: false, hideable: false });
  assert.deepEqual(bg.filter((i) => !i.separator).map((i) => i.id), ['up', 'down', 'layout']);
});

test('sidebar background menu: «Show hidden sections» only when something is hidden, and the layout entry', () => {
  setLocale('en');
  const base = { addAccount() {}, newHost() {}, importHosts() {}, settings() {}, importable: 0, layout() {}, showHidden() {} };
  assert.equal(sidebarMenu({ ...base, hiddenCount: 0 }).some((i) => i.id === 'showHidden'), false);
  const m = sidebarMenu({ ...base, hiddenCount: 2 });
  assert.ok(m.find((i) => i.id === 'showHidden')!.label.includes('2'));
  assert.ok(m.some((i) => i.id === 'layout'));
});

test('move from the sidebar also skips sections not painted now (no agents, nothing parked)', () => {
  const l = L();
  const shown = shownSections(l, { agents: 0, parked: 0 });
  const skip = l.order.filter((x) => !shown.includes(x));
  // Accounts is the first one painted: «Move up» would only swap with the invisible Active agents.
  assert.equal(canMoveSection(l, 'accounts', -1, skip), false);
  // Local is the last one painted: nothing visible below it.
  assert.equal(canMoveSection(l, 'local', 1, skip), false);
  assert.deepEqual(moveSection(l, 'local', -1, skip).order, ['agents', 'accounts', 'local', 'ssh', 'background']);
});

test('clean keeps hidden and collapsed as sets in the default order, so presets still match an imported layout', () => {
  const c = cleanSidebarLayout({ order: ['ssh', 'agents', 'accounts', 'local', 'background'], hidden: ['local', 'agents', 'accounts'], collapsed: ['local', 'ssh'], usageBox: true });
  assert.deepEqual(c.hidden, ['agents', 'accounts', 'local']);
  assert.deepEqual(c.collapsed, ['ssh', 'local']);
  assert.equal(sidebarPresetOf(c), 'servers');
});

test('footer rows: a linked group shows its freshest quota, even when only a later member has one', () => {
  const rows = usageBoxRows([acc('a', 'Main'), acc('b', 'Work')], { b: q(70, 20) }, NOW, [['a', 'b']]);
  assert.equal(rows.length, 1);
  assert.deepEqual(rows[0].names, ['Main', 'Work']);
  assert.equal(rows[0].five?.pct, 70);
  const older = { ...q(10, 10), at: NOW - 500 };
  const newer = { ...q(50, 50), at: NOW - 5 };
  assert.equal(usageBoxRows([acc('a'), acc('b')], { a: older, b: newer }, NOW, [['a', 'b']])[0].five?.pct, 50);
});
