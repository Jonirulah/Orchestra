import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { closeImpact, closeKeyAction, closeNeedsAsk, moveItem, tabDropIndex, tabShortcut } from './tabs.ts';
import type { KeyLike } from './tabs.ts';

const key = (k: Partial<KeyLike>): KeyLike => ({ key: '', code: '', ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...k });

test('closeImpact counts working and waiting agents of these panes only, and kept-alive panes', () => {
  const panes = [{ id: 'a' }, { id: 'b', remote: { tmux: 'orch-1' } }, { id: 'c' }, { id: 'd' }, { id: 'e' }, { id: 'f' }];
  const agents = [
    { paneId: 'a', status: 'busy' },
    { paneId: 'b', status: 'waiting' },
    { paneId: 'c', status: 'idle' },
    { paneId: 'd', status: 'running' }, // Codex / Antigravity: can't tell, counted as working
    { paneId: 'e', status: 'idle', subagents: [{ state: 'done' }, { state: 'running' }] }, // idle but its subagents work
    { paneId: 'f', status: 'idle', subagents: [{ state: 'done' }] },
    { paneId: 'elsewhere', status: 'busy' }, // another tab: not counted
    { paneId: 'elsewhere2', status: 'waiting' },
  ];
  assert.deepEqual(closeImpact(panes, agents), { panes: 6, working: 3, waiting: 1, kept: 1 });
});

test('closing asks for working or waiting agents (with «Ask before closing» on) and always for kept-alive sessions', () => {
  const none = { panes: 3, working: 0, waiting: 0, kept: 0 };
  assert.equal(closeNeedsAsk(none, true), false);
  assert.equal(closeNeedsAsk({ ...none, working: 1 }, true), true);
  assert.equal(closeNeedsAsk({ ...none, waiting: 1 }, true), true);
  assert.equal(closeNeedsAsk({ ...none, working: 1, waiting: 1 }, false), false);
  assert.equal(closeNeedsAsk({ ...none, kept: 1 }, false), true);
  assert.equal(closeNeedsAsk({ ...none, kept: 1 }, true), true);
  assert.equal(closeNeedsAsk(closeImpact([{ id: 'a' }], [{ paneId: 'a', status: 'idle' }, { paneId: 'a', status: 'new' }]), true), false);
});

test('moveItem moves forward and back, clamps the target and returns the same array when nothing moves', () => {
  const l = ['a', 'b', 'c', 'd'];
  assert.deepEqual(moveItem(l, 0, 2), ['b', 'c', 'a', 'd']);
  assert.deepEqual(moveItem(l, 3, 0), ['d', 'a', 'b', 'c']);
  assert.deepEqual(moveItem(l, 1, 99), ['a', 'c', 'd', 'b']);
  assert.deepEqual(moveItem(l, 2, -5), ['c', 'a', 'b', 'd']);
  assert.equal(moveItem(l, 1, 1), l);
  assert.equal(moveItem(l, -1, 0), l);
  assert.equal(moveItem(l, 4, 0), l);
  assert.equal(moveItem(l, 0, Number.NaN), l);
  assert.deepEqual(l, ['a', 'b', 'c', 'd']); // never mutated
});

test('tabDropIndex counts the other tabs whose centre is left of the pointer', () => {
  const others = [{ left: 0, width: 100 }, { left: 100, width: 100 }, { left: 200, width: 100 }];
  assert.equal(tabDropIndex(-10, others), 0);
  assert.equal(tabDropIndex(49, others), 0);
  assert.equal(tabDropIndex(51, others), 1);
  assert.equal(tabDropIndex(160, others), 2);
  assert.equal(tabDropIndex(999, others), 3);
});

test('Ctrl+Shift+PageUp / PageDown move the active tab; without Shift (cycling) or with Alt it is not a move', () => {
  assert.deepEqual(tabShortcut(key({ code: 'PageDown', key: 'PageDown', ctrlKey: true, shiftKey: true })), { type: 'move', delta: 1 });
  assert.deepEqual(tabShortcut(key({ code: 'PageUp', key: 'PageUp', ctrlKey: true, shiftKey: true })), { type: 'move', delta: -1 });
  assert.equal(tabShortcut(key({ code: 'PageUp', key: 'PageUp', ctrlKey: true })), null);
  assert.equal(tabShortcut(key({ code: 'PageUp', key: 'PageUp', ctrlKey: true, shiftKey: true, altKey: true })), null);
  assert.equal(tabShortcut(key({ code: 'PageUp', key: 'PageUp', shiftKey: true })), null);
});

test('Ctrl+Alt+digit goes to tab N only when the key yields its own digit (AltGr characters reach the terminal)', () => {
  assert.deepEqual(tabShortcut(key({ code: 'Digit3', key: '3', ctrlKey: true, altKey: true })), { type: 'index', n: 3 });
  assert.deepEqual(tabShortcut(key({ code: 'Numpad9', key: '9', ctrlKey: true, altKey: true })), { type: 'index', n: 9 });
  // Spanish keyboard: AltGr+2 = «@», AltGr+3 = «#», AltGr+1 = «|».
  assert.equal(tabShortcut(key({ code: 'Digit2', key: '@', ctrlKey: true, altKey: true })), null);
  assert.equal(tabShortcut(key({ code: 'Digit3', key: '#', ctrlKey: true, altKey: true })), null);
  assert.equal(tabShortcut(key({ code: 'Digit1', key: '|', ctrlKey: true, altKey: true })), null);
  // Alt+digit alone focuses a pane (the store), Ctrl+digit is not ours, 0 is not a tab, Meta and Shift stay out.
  assert.equal(tabShortcut(key({ code: 'Digit3', key: '3', altKey: true })), null);
  assert.equal(tabShortcut(key({ code: 'Digit3', key: '3', ctrlKey: true })), null);
  assert.equal(tabShortcut(key({ code: 'Digit0', key: '0', ctrlKey: true, altKey: true })), null);
  assert.equal(tabShortcut(key({ code: 'Digit3', key: '3', ctrlKey: true, altKey: true, metaKey: true })), null);
  assert.equal(tabShortcut(key({ code: 'Digit3', key: '3', ctrlKey: true, altKey: true, shiftKey: true })), null);
});

// ---------- Ctrl+Shift+W asks as the close button does (audit P-08) ----------

test('Ctrl+Shift+W: never on auto-repeat or under a dialog; a held pane is removed; any other asks its pane', () => {
  assert.equal(closeKeyAction({ repeat: false, modal: false, held: false }), 'ask');
  assert.equal(closeKeyAction({ repeat: true, modal: false, held: false }), 'none', 'holding the keys never confirms');
  assert.equal(closeKeyAction({ repeat: false, modal: true, held: false }), 'none', 'a dialog owns the keyboard');
  assert.equal(closeKeyAction({ repeat: true, modal: false, held: true }), 'none');
  assert.equal(closeKeyAction({ repeat: false, modal: false, held: true }), 'remove');
});

test('the shortcut goes through the pane\'s close button instead of closing the pane itself', () => {
  const src = readFileSync(new URL('./store.svelte.ts', import.meta.url), 'utf8');
  const i = src.indexOf("ev.code === 'KeyW'");
  assert.ok(i > 0);
  const block = src.slice(i, src.indexOf("ev.code === 'KeyT'", i));
  assert.ok(block.includes('closeKeyAction({ repeat: ev.repeat'), block);
  assert.ok(block.includes("new CustomEvent('orchestra-close', { detail: id })"), block);
  // closePane only for a held pane.
  const calls = block.split('\n').filter((l) => l.includes('closePane('));
  assert.deepEqual(calls.map((l) => l.trim().startsWith("if (act === 'remove') this.closePane(id);")), [true], block);
  const view = readFileSync(new URL('../components/PaneView.svelte', import.meta.url), 'utf8');
  assert.match(view, /const onClose = \(e: Event\) => \{ if \(\(e as CustomEvent\)\.detail === pane\.id\) close\(\); \};/);
  assert.match(view, /addEventListener\('orchestra-close', onClose\)/);
  assert.match(view, /removeEventListener\('orchestra-close', onClose\)/);
});
