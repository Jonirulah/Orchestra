import { test } from 'node:test';
import assert from 'node:assert/strict';
import { alertPlan, fmtSince, nextWaiting, paneOrder, trackWaiting, waitRows, waitingPerWs } from './attention.ts';

// Two tabs: A (a1, a2, a3 parked) and B (b1, b2).
const ws = [
  { id: 'A', panes: [{ id: 'a1' }, { id: 'a2' }, { id: 'a3', parked: true }] },
  { id: 'B', panes: [{ id: 'b1' }, { id: 'b2' }] },
];
const order = paneOrder(ws);

test('paneOrder walks tab by tab', () => {
  assert.deepEqual(order.map((o) => `${o.wsId}:${o.paneId}`), ['A:a1', 'A:a2', 'A:a3', 'B:b1', 'B:b2']);
});

test('nextWaiting: none waiting → null', () => {
  assert.equal(nextWaiting(order, new Set(), 'a1'), null);
});

test('nextWaiting: rotates among the waiting ones, crossing tabs and wrapping to the start', () => {
  const w = new Set(['a2', 'b2']);
  assert.equal(nextWaiting(order, w, 'a1'), 'a2');
  assert.equal(nextWaiting(order, w, 'a2'), 'b2'); // jumps tab
  assert.equal(nextWaiting(order, w, 'b2'), 'a2'); // back to the start
  assert.equal(nextWaiting(order, w, 'b1'), 'b2');
});

test('nextWaiting: includes the parked ones (background)', () => {
  assert.equal(nextWaiting(order, new Set(['a3']), 'a1'), 'a3');
});

test('nextWaiting: if the current one is the only one, it stays on it; without focus or unknown focus, the first one', () => {
  assert.equal(nextWaiting(order, new Set(['b1']), 'b1'), 'b1');
  assert.equal(nextWaiting(order, new Set(['b1', 'a2']), undefined), 'a2');
  assert.equal(nextWaiting(order, new Set(['b1', 'a2']), 'zzz'), 'a2');
});

test('nextWaiting: ignores ids that are waiting but no longer exist', () => {
  assert.equal(nextWaiting(order, new Set(['gone']), 'a1'), null);
});

test('waitingPerWs counts per tab', () => {
  assert.deepEqual(waitingPerWs(ws, new Set(['a2', 'a3', 'b2'])), { A: 2, B: 1 });
  assert.deepEqual(waitingPerWs(ws, new Set()), {});
});

test('waitRows: only the waiting ones, oldest first, with what they ask for', () => {
  const now = 100_000;
  const agents = [
    { paneId: 'a1', status: 'busy' },
    { paneId: 'a2', status: 'waiting', waitingFor: ' Bash: rm -rf build ' },
    { paneId: 'b2', status: 'waiting' },
    { paneId: 'gone', status: 'waiting' },
  ];
  const titles: Record<string, string> = { a1: 'One', a2: 'Two', b2: 'Five' };
  const rows = waitRows(agents, { a2: now - 30_000, b2: now - 200_000 }, now, (id) => titles[id]);
  assert.deepEqual(rows, [
    { paneId: 'b2', title: 'Five', asks: '', sinceSec: 200 },
    { paneId: 'a2', title: 'Two', asks: 'Bash: rm -rf build', sinceSec: 30 },
  ]);
});

test('fmtSince', () => {
  assert.equal(fmtSince(2), '');
  assert.equal(fmtSince(45), '45 s');
  assert.equal(fmtSince(185), '3 min');
  assert.equal(fmtSince(7300), '2 h');
});

test('trackWaiting keeps the start and notifies only about the new ones', () => {
  const a = trackWaiting({}, ['x'], 10);
  assert.deepEqual(a, { since: { x: 10 }, started: ['x'] });
  const b = trackWaiting(a.since, ['x', 'y'], 20);
  assert.deepEqual(b, { since: { x: 10, y: 20 }, started: ['y'] });
  const c = trackWaiting(b.since, ['y'], 30);
  assert.deepEqual(c, { since: { y: 20 }, started: [] });
  // waits again: counts from zero and notifies again
  assert.deepEqual(trackWaiting(c.since, ['x', 'y'], 40).started, ['x']);
});

test('alertPlan: in front it doesn\'t bother; behind it flashes and notifies if the setting allows', () => {
  assert.deepEqual(alertPlan(true, true), { flash: false, notify: false });
  assert.deepEqual(alertPlan(false, true), { flash: true, notify: true });
  assert.deepEqual(alertPlan(false, false), { flash: true, notify: false });
});
