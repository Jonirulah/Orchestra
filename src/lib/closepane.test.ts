import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { CLOSE_ARM_MS, CLOSE_MIN_GAP_MS, closeKeyAction, closeNeedsConfirm, closeStep, isArmed } from './closepane.ts';

const f = (o: Partial<{ held: boolean; kept: boolean; exited: boolean }> = {}) => ({ held: false, kept: false, exited: false, ...o });

test('closeNeedsConfirm: kept always (even exited, even with «Ask before closing» off); held never; exited never; others by the setting', () => {
  assert.equal(closeNeedsConfirm(f({ kept: true }), false), true);
  assert.equal(closeNeedsConfirm(f({ kept: true, exited: true }), false), true, 'a kept session whose ssh dropped is still on the server');
  assert.equal(closeNeedsConfirm(f({ kept: true, held: true }), true), false, 'a held pane never ran here: removing it ends nothing');
  assert.equal(closeNeedsConfirm(f({ exited: true }), true), false);
  assert.equal(closeNeedsConfirm(f(), true), true);
  assert.equal(closeNeedsConfirm(f(), false), false);
});

test('closeStep: the first request arms, the second on the same pane in time closes', () => {
  const a = closeStep('p1', f({ kept: true }), false, null, 1000);
  assert.deepEqual(a, { act: 'arm', arm: { id: 'p1', at: 1000, until: 1000 + CLOSE_ARM_MS } });
  assert.deepEqual(closeStep('p1', f({ kept: true }), false, a.arm, 1000 + CLOSE_ARM_MS), { act: 'close', arm: null });
});

test('closeStep: a double-click does not confirm (the second click within the minimum gap keeps it armed)', () => {
  const a = closeStep('p1', f({ kept: true }), false, null, 1000);
  assert.ok(a.act === 'arm');
  assert.deepEqual(closeStep('p1', f({ kept: true }), false, a.arm, 1000 + CLOSE_MIN_GAP_MS - 1), { act: 'arm', arm: a.arm });
  assert.equal(closeStep('p1', f({ kept: true }), false, a.arm, 1000 + CLOSE_MIN_GAP_MS).act, 'close');
});

test('closeStep: an expired arm asks again; an arm on another pane never confirms this one', () => {
  const arm = { id: 'p1', at: 2800, until: 5000 };
  assert.equal(closeStep('p1', f({ kept: true }), true, arm, 5001).act, 'arm', 'too late: it asks again');
  const other = closeStep('p2', f(), true, arm, 4000);
  assert.deepEqual(other, { act: 'arm', arm: { id: 'p2', at: 4000, until: 4000 + CLOSE_ARM_MS } }, 'p2 arms itself and p1 is disarmed');
  assert.deepEqual(closeStep('p2', f(), false, arm, 4000), { act: 'close', arm: null }, 'no confirmation needed: closes, disarms');
});

test('isArmed: only the armed pane, only until its deadline', () => {
  const arm = { id: 'p1', at: 0, until: 100 };
  assert.equal(isArmed(arm, 'p1', 100), true);
  assert.equal(isArmed(arm, 'p1', 101), false);
  assert.equal(isArmed(arm, 'p2', 50), false);
  assert.equal(isArmed(null, 'p1', 0), false);
});

test('Ctrl+Shift+W: never on auto-repeat or under a dialog; otherwise the same request as a click', () => {
  assert.equal(closeKeyAction({ repeat: true, modal: false }), 'none', 'holding the keys must never confirm a close');
  assert.equal(closeKeyAction({ repeat: false, modal: true }), 'none', 'a dialog owns the keyboard');
  assert.equal(closeKeyAction({ repeat: false, modal: false }), 'request');
});

const store = readFileSync(new URL('./store.svelte.ts', import.meta.url), 'utf8');

test('the store: the destructive close is private and only requestClosePane calls it, after closeStep', () => {
  assert.match(store, /\n {2}private closePaneNow\(id: string\): void \{/);
  assert.doesNotMatch(store, /\n {2}closePane\(/, 'no public closePane any more');
  const calls = [...store.matchAll(/this\.closePaneNow\(/g)];
  assert.equal(calls.length, 1, 'one caller');
  const i = store.indexOf('requestClosePane(id: string)');
  const body = store.slice(i, store.indexOf('\n  }\n', i));
  assert.ok(body.indexOf('closeStep(') > 0 && body.indexOf('closeStep(') < body.indexOf('this.closePaneNow('), body);
  assert.match(body, /if \(step\.act === 'close'\) \{ this\.closePaneNow\(id\); return 'closed'; \}/);
});

test('Ctrl+Shift+W goes through requestClosePane, with the repeat and dialog guard', () => {
  const i = store.indexOf("ev.code === 'KeyW'");
  assert.ok(i > 0);
  const block = store.slice(i, store.indexOf("ev.code === 'KeyT'", i));
  assert.ok(block.includes('closeKeyAction({ repeat: ev.repeat'), block);
  assert.ok(block.includes("if (act === 'request') this.requestClosePane(id);"), block);
  assert.doesNotMatch(block, /closePaneNow|closeWorkspace/);
});

test('no component closes a pane except through requestClosePane', () => {
  const dir = new URL('../components/', import.meta.url);
  const offenders: string[] = [];
  let requests = 0;
  for (const name of readdirSync(dir)) {
    if (!name.endsWith('.svelte')) continue;
    const src = readFileSync(new URL(name, dir), 'utf8');
    if (/app\.closePane(Now)?\(/.test(src)) offenders.push(name);
    requests += (src.match(/app\.requestClosePane\(/g) ?? []).length;
  }
  assert.deepEqual(offenders, []);
  // PaneView (x, overlays via close(), detached End), HeldPane, AgentTree, Sidebar x2.
  assert.ok(requests >= 6, `requestClosePane calls: ${requests}`);
});
