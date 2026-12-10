import { test } from 'node:test';
import assert from 'node:assert/strict';
import { blockNativeMenu, isEditableTarget, isReloadKey } from './reloadguard.ts';

const k = (key: string, code: string, mods: Partial<{ ctrlKey: boolean; altKey: boolean; metaKey: boolean }> = {}) =>
  ({ key, code, ctrlKey: false, altKey: false, metaKey: false, ...mods });

test('F5, Ctrl+R and Ctrl+Shift+R are reload keys', () => {
  assert.ok(isReloadKey(k('F5', 'F5')));
  assert.ok(isReloadKey(k('F5', 'F5', { ctrlKey: true })));
  assert.ok(isReloadKey(k('BrowserRefresh', 'BrowserRefresh')), 'the refresh key of some keyboards');
  assert.ok(isReloadKey(k('r', 'KeyR', { ctrlKey: true })));
  assert.ok(isReloadKey(k('R', 'KeyR', { ctrlKey: true }))); // Ctrl+Shift+R
  // Another keyboard layout: the physical key is elsewhere, the letter is what WebView2 uses.
  assert.ok(isReloadKey(k('r', 'KeyP', { ctrlKey: true })));
});

test('ordinary keys are not touched', () => {
  assert.ok(!isReloadKey(k('r', 'KeyR')), 'typing r');
  assert.ok(!isReloadKey(k('R', 'KeyR')), 'typing R');
  assert.ok(!isReloadKey(k('r', 'KeyR', { ctrlKey: true, altKey: true })), 'AltGr / Ctrl+Alt+R');
  assert.ok(!isReloadKey(k('F4', 'F4')));
  assert.ok(!isReloadKey(k('F12', 'F12')), 'dev tools stay');
  assert.ok(!isReloadKey(k('I', 'KeyI', { ctrlKey: true })), 'Ctrl+Shift+I stays');
  assert.ok(!isReloadKey(k('c', 'KeyC', { ctrlKey: true })));
});

const m = (o: Partial<{ defaultPrevented: boolean; editable: boolean; shiftKey: boolean; dev: boolean }> = {}) =>
  ({ defaultPrevented: false, editable: false, shiftKey: false, dev: false, ...o });

test('the native menu (with "Refresh") is blocked wherever Orchestra shows none', () => {
  assert.ok(blockNativeMenu(m()));
  assert.ok(blockNativeMenu(m({ shiftKey: true })), 'Shift in a release build does not bring it back');
  assert.ok(blockNativeMenu(m({ dev: true })), 'a dev build blocks it too');
});

test('text fields keep their menu, dev builds keep Inspect with Shift, an own menu is left alone', () => {
  assert.ok(!blockNativeMenu(m({ editable: true })));
  assert.ok(!blockNativeMenu(m({ dev: true, shiftKey: true })));
  assert.ok(!blockNativeMenu(m({ defaultPrevented: true })));
});

test('editable targets', () => {
  const cls = (...c: string[]) => ({ contains: (x: string) => c.includes(x) });
  assert.ok(isEditableTarget({ tagName: 'INPUT', type: 'text' }));
  assert.ok(isEditableTarget({ tagName: 'INPUT', type: 'password' }));
  assert.ok(isEditableTarget({ tagName: 'TEXTAREA', classList: cls() }));
  assert.ok(isEditableTarget({ tagName: 'DIV', isContentEditable: true }));
  assert.ok(!isEditableTarget({ tagName: 'TEXTAREA', classList: cls('xterm-helper-textarea') }), 'xterm is not a text field');
  assert.ok(!isEditableTarget({ tagName: 'INPUT', type: 'checkbox' }));
  assert.ok(!isEditableTarget({ tagName: 'BUTTON' }));
  assert.ok(!isEditableTarget({ tagName: 'DIV' }));
  assert.ok(!isEditableTarget(null));
});
