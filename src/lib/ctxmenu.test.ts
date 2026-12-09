// Context menu: placement in the window, keyboard navigation, items with confirmation and what each menu offers.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  CONFIRM_MS, activate, clampPosition, entryCount, firstEnabled, isMenuKey, keepsNativeMenu, moveActive, placeSubmenu, sep, shownLabel, tidy,
} from './ctxmenu.ts';
import type { MenuItem } from './ctxmenu.ts';
import { accountMenu, backgroundMenu, paneMenu, sidebarMenu, COLOR_KEYS, PANE_MENU_TABS } from './ctxitems.ts';
import type { AccountMenuCtx, BgMenuCtx } from './ctxitems.ts';
import { ACCOUNT_COLORS, PRESETS } from './model.ts';
import type { Account } from './model.ts';
import { setLocale } from './i18n.ts';

const it = (id: string, over: Partial<MenuItem> = {}): MenuItem => ({ id, label: id, ...over });
const acc = (over: Partial<Account> = {}): Account => ({ id: 'a1', name: 'Work', dir: 'C:\\Users\\me\\.claude-work', isDefault: false, color: ACCOUNT_COLORS[1], provider: 'claude', ...over });

// ---------- placement ----------

test('clampPosition: if it fits, it stays where requested', () => {
  assert.deepEqual(clampPosition(100, 120, 200, 150, 1000, 800), { x: 100, y: 120 });
});

test('clampPosition: against the right / bottom edge it shifts inwards with a margin', () => {
  assert.deepEqual(clampPosition(950, 700, 200, 150, 1000, 800), { x: 1000 - 200 - 4, y: 800 - 150 - 4 });
  assert.deepEqual(clampPosition(999, 799, 200, 150, 1000, 800, 10), { x: 790, y: 640 });
});

test('clampPosition: negative coordinates and a menu bigger than the window: top-left wins', () => {
  assert.deepEqual(clampPosition(-50, -9, 200, 150, 1000, 800), { x: 4, y: 4 });
  assert.deepEqual(clampPosition(10, 10, 300, 900, 250, 700), { x: 4, y: 4 });
});

test('clampPosition: the result always stays inside the window (sweep)', () => {
  for (let x = -20; x <= 1100; x += 37) for (let y = -20; y <= 900; y += 41) {
    const p = clampPosition(x, y, 220, 310, 1000, 800);
    assert.ok(p.x >= 4 && p.x + 220 <= 996, `x=${x} -> ${p.x}`);
    assert.ok(p.y >= 4 && p.y + 310 <= 796, `y=${y} -> ${p.y}`);
  }
});

test('placeSubmenu: to the right of the row; if it doesn\'t fit, to the left; always inside', () => {
  const row = { left: 100, right: 300, top: 200, bottom: 224 };
  const a = placeSubmenu(row, 180, 120, 1000, 800);
  assert.equal(a.side, 'right');
  assert.equal(a.x, 296);
  const edge = { left: 700, right: 900, top: 200, bottom: 224 };
  const b = placeSubmenu(edge, 180, 120, 1000, 800);
  assert.equal(b.side, 'left');
  assert.ok(b.x + 180 <= 700 + 4);
  const low = placeSubmenu(row, 180, 300, 1000, 400);
  assert.ok(low.y + 300 <= 396);
  const narrow = placeSubmenu({ left: 10, right: 190, top: 0, bottom: 24 }, 180, 100, 250, 800);
  assert.ok(narrow.x >= 4 && narrow.x + 180 <= 246);
});

// ---------- keyboard ----------

const list = [it('a'), sep('s'), it('b', { disabled: true }), it('c'), it('d', { disabled: true })];

test('moveActive: skips separators and disabled items, and wraps around', () => {
  assert.equal(moveActive(list, -1, 'ArrowDown'), 0);
  assert.equal(moveActive(list, 0, 'ArrowDown'), 3);
  assert.equal(moveActive(list, 3, 'ArrowDown'), 0);
  assert.equal(moveActive(list, 0, 'ArrowUp'), 3);
  assert.equal(moveActive(list, -1, 'ArrowUp'), 3);
  assert.equal(moveActive(list, 3, 'ArrowUp'), 0);
});

test('moveActive: Home / End go to the first / last choosable; with none choosable it returns -1', () => {
  assert.equal(moveActive(list, 3, 'Home'), 0);
  assert.equal(moveActive(list, 0, 'End'), 3);
  const none = [it('x', { disabled: true }), sep()];
  assert.equal(moveActive(none, -1, 'ArrowDown'), -1);
  assert.equal(moveActive(none, -1, 'Home'), -1);
  assert.equal(moveActive(none, -1, 'End'), -1);
  assert.equal(firstEnabled(list), 0);
  assert.equal(firstEnabled(none), -1);
});

test('moveActive: a key that isn\'t navigation moves nothing', () => {
  assert.equal(moveActive(list, 3, 'a'), 3);
});

test('isMenuKey: Menu key and Shift+F10, but not F10 alone nor with Ctrl / Alt', () => {
  assert.ok(isMenuKey({ key: 'ContextMenu' }));
  assert.ok(isMenuKey({ key: 'F10', shiftKey: true }));
  assert.ok(!isMenuKey({ key: 'F10' }));
  assert.ok(!isMenuKey({ key: 'F10', shiftKey: true, ctrlKey: true }));
  assert.ok(!isMenuKey({ key: 'Enter' }));
});

// ---------- item model ----------

test('activate: a disabled item or a separator does nothing and doesn\'t touch the arming', () => {
  assert.deepEqual(activate(it('x', { disabled: true }), 'y'), { kind: 'none', armed: 'y' });
  assert.deepEqual(activate(sep(), null), { kind: 'none', armed: null });
});

test('activate: a normal item runs and disarms', () => {
  assert.deepEqual(activate(it('x'), 'other'), { kind: 'run', armed: null });
});

test('activate: with a submenu it opens it (doesn\'t run)', () => {
  assert.equal(activate(it('x', { children: [it('c')] }), null).kind, 'sub');
});

test('activate: "confirm" needs two presses on the same item', () => {
  const del = it('del', { danger: true, confirm: 'Sure?' });
  const first = activate(del, null);
  assert.deepEqual(first, { kind: 'arm', armed: 'del' });
  assert.deepEqual(activate(del, first.armed), { kind: 'run', armed: null });
  // another one armed: the first press of this one arms again
  assert.deepEqual(activate(del, 'other'), { kind: 'arm', armed: 'del' });
  // after the reset (armed = null) it has to start over
  assert.equal(activate(del, null).kind, 'arm');
  assert.ok(CONFIRM_MS >= 1500 && CONFIRM_MS <= 3000);
});

test('shownLabel: shows the confirmation text only with the item armed', () => {
  const del = it('del', { label: 'Remove', confirm: 'Click again' });
  assert.equal(shownLabel(del, null), 'Remove');
  assert.equal(shownLabel(del, 'del'), 'Click again');
  assert.equal(shownLabel(del, 'other'), 'Remove');
  assert.equal(shownLabel(it('n', { label: 'N' }), 'n'), 'N');
});

test('tidy: removes leading, trailing and repeated separators', () => {
  const out = tidy([sep('a'), it('x'), sep('b'), sep('c'), it('y'), sep('d')]);
  assert.deepEqual(out.map((i) => i.id), ['x', 'b', 'y']);
  assert.deepEqual(tidy([sep()]), []);
  assert.equal(entryCount([it('x'), sep(), it('y')]), 2);
});

test('keepsNativeMenu: text fields, editables and the terminal keep their menu; the rest don\'t', () => {
  assert.ok(keepsNativeMenu({ tagName: 'INPUT' }));
  assert.ok(keepsNativeMenu({ tagName: 'TEXTAREA' }));
  assert.ok(keepsNativeMenu({ tagName: 'DIV', isContentEditable: true }));
  assert.ok(keepsNativeMenu({ tagName: 'CANVAS', closest: (s) => (s === '.xterm' ? {} : null) }));
  assert.ok(!keepsNativeMenu({ tagName: 'BUTTON', closest: () => null }));
  assert.ok(!keepsNativeMenu(null));
});

// ---------- account menu ----------

function acctCtx(a: Account, over: Partial<AccountMenuCtx> = {}) {
  const calls: string[] = [];
  const ctx: AccountMenuCtx = {
    account: a, signedIn: true, checking: false,
    openTerminal: () => calls.push('open'), signIn: () => calls.push('signin'), check: () => calls.push('check'),
    rename: () => calls.push('rename'), setColor: (c) => calls.push(`color:${c}`), openFolder: () => calls.push('folder'),
    copyPath: () => calls.push('copy'), remove: () => calls.push('remove'), ...over,
  };
  return { ctx, calls };
}
const ids = (items: MenuItem[]) => items.filter((i) => !i.separator).map((i) => i.id);

test('Claude account menu: no "check session", with /login and everything else', () => {
  setLocale('en');
  const m = accountMenu(acctCtx(acc()).ctx);
  assert.deepEqual(ids(m), ['open', 'signin', 'rename', 'color', 'folder', 'copy', 'remove']);
  assert.equal(m.find((i) => i.id === 'signin')?.hint, '/login');
});

test('Codex / opencode account menu: includes "check session"', () => {
  setLocale('en');
  for (const provider of ['codex', 'opencode'] as const) {
    const m = accountMenu(acctCtx(acc({ provider })).ctx);
    assert.deepEqual(ids(m), ['open', 'signin', 'check', 'rename', 'color', 'folder', 'copy', 'remove']);
    assert.equal(m.find((i) => i.id === 'check')?.disabled, false);
    assert.equal(m.find((i) => i.id === 'signin')?.hint, undefined);
  }
});

test('account menu: the "Rename" shortcut only shows if the caller says so', () => {
  setLocale('en');
  const plain = accountMenu(acctCtx(acc()).ctx).find((i) => i.id === 'rename');
  assert.equal(plain?.hint, undefined);
  const withHint = accountMenu(acctCtx(acc(), { renameHint: 'F2' }).ctx).find((i) => i.id === 'rename');
  assert.equal(withHint?.hint, 'F2');
});

test('account menu: a check in progress disables "check"; "sign in" changes text according to the session', () => {
  setLocale('en');
  const busy = accountMenu(acctCtx(acc({ provider: 'codex' }), { checking: true }).ctx);
  assert.equal(busy.find((i) => i.id === 'check')?.disabled, true);
  const out = accountMenu(acctCtx(acc(), { signedIn: false }).ctx);
  const inn = accountMenu(acctCtx(acc(), { signedIn: true }).ctx);
  assert.notEqual(out.find((i) => i.id === 'signin')?.label, inn.find((i) => i.id === 'signin')?.label);
});

test('account menu: "remove" is red and asks for confirmation; it only runs after arming', () => {
  setLocale('en');
  const { ctx, calls } = acctCtx(acc());
  const rm = accountMenu(ctx).find((i) => i.id === 'remove')!;
  assert.ok(rm.danger && rm.confirm);
  let armed: string | null = null;
  const first = activate(rm, armed); armed = first.armed;
  assert.equal(first.kind, 'arm');
  assert.deepEqual(calls, []);
  const second = activate(rm, armed);
  if (second.kind === 'run') rm.run?.();
  assert.deepEqual(calls, ['remove']);
  // the other actions don't ask for confirmation
  assert.ok(accountMenu(ctx).filter((i) => i.id !== 'remove').every((i) => !i.confirm));
});

test('account menu: the color submenu has the 8 colors, marks the current one and its run applies that color', () => {
  setLocale('en');
  const a = acc({ color: ACCOUNT_COLORS[3] });
  const { ctx, calls } = acctCtx(a);
  const kids = accountMenu(ctx).find((i) => i.id === 'color')!.children!;
  assert.equal(kids.length, ACCOUNT_COLORS.length);
  assert.equal(COLOR_KEYS.length, ACCOUNT_COLORS.length);
  assert.deepEqual(kids.filter((k) => k.checked).map((k) => k.swatch), [ACCOUNT_COLORS[3]]);
  assert.ok(kids.every((k) => k.label && !k.label.startsWith('ctx.')));
  kids[5].run?.();
  assert.deepEqual(calls, [`color:${ACCOUNT_COLORS[5]}`]);
});

test('account menu in Spanish: no untranslated keys', () => {
  setLocale('es');
  try {
    for (const provider of ['claude', 'codex'] as const) {
      const m = accountMenu(acctCtx(acc({ provider })).ctx);
      const all = m.flatMap((i) => [i, ...(i.children ?? [])]);
      assert.ok(all.every((i) => i.separator || !i.label.startsWith('ctx.')), 'untranslated key');
    }
  } finally { setLocale('en'); }
});

// ---------- background menu ----------

function bgCtx(over: Partial<BgMenuCtx> = {}) {
  const calls: string[] = [];
  const ctx: BgMenuCtx = {
    accounts: [acc(), acc({ id: 'a2', provider: 'codex', name: 'Dev' })], hasShell: true, hasClaude: true, cols: 2, rows: 2, layoutId: '2x2',
    newTerminal: () => calls.push('term'), newSsh: () => calls.push('ssh'), newClaudeAuto: () => calls.push('auto'),
    openAccount: (a) => calls.push(`acc:${a.id}`), setLayout: (c, r) => calls.push(`layout:${c}x${r}`), setLayoutId: (id) => calls.push(`layoutId:${id}`), equalize: () => calls.push('eq'), ...over,
  };
  return { ctx, calls };
}

test('background menu: expected rows and at most 9 choosable', () => {
  setLocale('en');
  const m = backgroundMenu(bgCtx().ctx);
  assert.deepEqual(ids(m), ['term', 'ssh', 'claude', 'accounts', 'layout', 'equalize']);
  assert.ok(entryCount(m) <= 9);
});

test('background menu: accounts submenu = one entry per account; layouts = the PRESETS with the current one marked', () => {
  setLocale('en');
  const { ctx, calls } = bgCtx();
  const m = backgroundMenu(ctx);
  const accs = m.find((i) => i.id === 'accounts')!.children!;
  assert.deepEqual(accs.map((a) => a.id), ['acc:a1', 'acc:a2']);
  accs[1].run?.();
  const lay = m.find((i) => i.id === 'layout')!.children!;
  assert.equal(lay.length, PRESETS.length + 2); // + Automatic and 1+2
  assert.deepEqual(lay.filter((l) => l.checked).map((l) => l.id), ['layout:2x2']);
  lay.find((l) => l.id === 'layout:3x2')!.run?.();
  lay.find((l) => l.id === 'layout:auto')!.run?.();
  assert.deepEqual(calls, ['acc:a2', 'layout:3x2', 'layoutId:auto']);
});

test('background menu: an Automatic or 1+2 tab marks that entry, not the uniform preset of the same size', () => {
  setLocale('en');
  const auto = backgroundMenu(bgCtx({ layoutId: 'auto' }).ctx);
  assert.deepEqual(auto.find((i) => i.id === 'layout')!.children!.filter((l) => l.checked).map((l) => l.id), ['layout:auto']);
  assert.equal(auto.find((i) => i.id === 'layout')!.label, 'Layout (Automatic)');
  const one = backgroundMenu(bgCtx({ layoutId: '1+2' }).ctx);
  assert.deepEqual(one.find((i) => i.id === 'layout')!.children!.filter((l) => l.checked).map((l) => l.id), ['layout:1+2']);
});

test('background menu: without a local terminal / accounts / Claude, those rows are disabled', () => {
  setLocale('en');
  const m = backgroundMenu(bgCtx({ accounts: [], hasShell: false, hasClaude: false }).ctx);
  for (const id of ['term', 'claude', 'accounts']) assert.equal(m.find((i) => i.id === id)?.disabled, true, id);
  assert.equal(m.find((i) => i.id === 'ssh')?.disabled, undefined);
});

test('sidebar menu: "import" disabled if there is nothing to import', () => {
  setLocale('en');
  const base = { addAccount() {}, newHost() {}, importHosts() {}, settings() {} };
  const none = sidebarMenu({ ...base, importable: 0 });
  assert.equal(none.find((i) => i.id === 'import')?.disabled, true);
  const some = sidebarMenu({ ...base, importable: 3 });
  assert.equal(some.find((i) => i.id === 'import')?.disabled, false);
  assert.ok(some.find((i) => i.id === 'import')!.label.includes('3'));
});

// ---------- pane header menu ----------

test('pane menu: "Move to workspace" lists the other tabs (not its own), then a new one; each runs its move', () => {
  setLocale('en');
  const calls: string[] = [];
  const m = paneMenu({
    tabs: [{ id: 'w1', name: 'Main' }, { id: 'w2', name: 'Build' }, { id: 'w3', name: 'Logs' }],
    currentId: 'w2', moveTo: (id) => calls.push(id), moveToNew: () => calls.push('new'),
  });
  const kids = m.find((i) => i.id === 'moveToTab')!.children!;
  assert.deepEqual(kids.map((k) => k.id), ['tab:w1', 'tab:w3', 's1', 'tab:new']);
  assert.deepEqual(kids.filter((k) => !k.separator).map((k) => k.label), ['Main', 'Logs', 'New workspace']);
  kids[1].run?.();
  kids[3].run?.();
  assert.deepEqual(calls, ['w3', 'new']);
});

test('pane menu: a single tab offers only "New workspace"; the list is capped', () => {
  setLocale('en');
  const one = paneMenu({ tabs: [{ id: 'w1', name: 'Main' }], currentId: 'w1', moveTo() {}, moveToNew() {} });
  assert.deepEqual(one[0].children!.map((k) => k.id), ['tab:new']);
  const many = Array.from({ length: 30 }, (_, i) => ({ id: `w${i}`, name: `W${i}` }));
  const capped = paneMenu({ tabs: many, currentId: 'w0', moveTo() {}, moveToNew() {} });
  assert.equal(capped[0].children!.filter((k) => k.id.startsWith('tab:w')).length, PANE_MENU_TABS);
});
