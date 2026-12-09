import { test } from 'node:test';
import assert from 'node:assert/strict';
import { applyLayout, autoShape, normalizeLayout, cleanLayoutId, cleanMode, currentShape, fitAuto, layoutIdOf, newTabLayout, splitSegments } from './gridlayout.ts';
import { emptyCells, freeCell, movePaneToCell, neighbor, newWorkspace, placePane, removePane, swapPanes } from './model.ts';
import type { Pane, Workspace } from './model.ts';

const mk = (id: string): Pane => ({
  id, col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'shell', icon: 'terminal', title: id, spec: { program: 'x', args: [] },
});
const place = (ws: Workspace, p: Pane) => ({ col: p.col, row: p.row, colSpan: p.colSpan, rowSpan: p.rowSpan, parked: p.parked });
const byId = (ws: Workspace, id: string) => ws.panes.find((p) => p.id === id)!;

/** What the store does to add a pane to an Automatic tab: grow first, then place. */
function addAuto(ws: Workspace, id: string): Pane | null {
  fitAuto(ws, ws.panes.length + 1);
  return placePane(ws, mk(id));
}
function autoWs(): Workspace {
  const ws = newWorkspace('t', 1, 1);
  ws.layout = 'auto';
  return ws;
}

test('autoShape: 1, 1|1, 1+2, 2×2, 3×2, 4×2, then 4×3 and 4×4', () => {
  const got = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 13, 16, 40].map(autoShape);
  assert.deepEqual(got, ['1x1', '1x1', '2x1', '1+2', '2x2', '3x2', '3x2', '4x2', '4x2', '4x3', '4x3', '4x4', '4x4', '4x4']);
});

test('Automatic grows instead of sending a pane to the background, up to 16', () => {
  const ws = autoWs();
  for (let i = 0; i < 16; i++) assert.equal(addAuto(ws, `p${i}`), null, `pane ${i} displaced nothing`);
  assert.equal(ws.panes.filter((p) => p.parked).length, 0);
  assert.equal(currentShape(ws), '4x4');
  // The 17th: the grid is 4 × 4 already; like any full grid, the focused one goes to the background (still alive).
  const displaced = addAuto(ws, 'p16');
  assert.ok(displaced);
  assert.equal(ws.panes.filter((p) => p.parked).length, 1);
});

test('Automatic: three panes are 1+2 (big on the left), a fourth makes 2×2, closing goes back', () => {
  const ws = autoWs();
  addAuto(ws, 'a');
  assert.equal(currentShape(ws), '1x1');
  addAuto(ws, 'b');
  assert.equal(currentShape(ws), '2x1');
  addAuto(ws, 'c');
  assert.equal(currentShape(ws), '1+2');
  assert.deepEqual(place(ws, byId(ws, 'a')), { col: 0, row: 0, colSpan: 1, rowSpan: 2, parked: false });
  assert.deepEqual(place(ws, byId(ws, 'b')), { col: 1, row: 0, colSpan: 1, rowSpan: 1, parked: false });
  assert.deepEqual(place(ws, byId(ws, 'c')), { col: 1, row: 1, colSpan: 1, rowSpan: 1, parked: false });
  addAuto(ws, 'd');
  assert.equal(currentShape(ws), '2x2');
  assert.ok(ws.panes.every((p) => p.rowSpan === 1 && !p.parked));
  removePane(ws, 'b');
  fitAuto(ws);
  assert.equal(currentShape(ws), '1+2');
  removePane(ws, 'a');
  fitAuto(ws);
  assert.equal(currentShape(ws), '2x1');
  assert.equal(emptyCells(ws).length, 0);
});

test('Automatic keeps the user\'s track sizes while the shape does not change', () => {
  const ws = autoWs();
  for (const id of ['a', 'b', 'c', 'd', 'e']) addAuto(ws, id);
  assert.equal(currentShape(ws), '3x2');
  ws.cols = [0.5, 0.3, 0.2];
  addAuto(ws, 'f'); // 6 panes: still 3 × 2
  assert.deepEqual(ws.cols, [0.5, 0.3, 0.2]);
  assert.equal(fitAuto(ws), false);
});

test('fitAuto does nothing outside Automatic tabs', () => {
  const ws = newWorkspace('t', 2, 1);
  placePane(ws, mk('a'));
  placePane(ws, mk('b'));
  assert.equal(fitAuto(ws, 3), false);
  assert.equal(currentShape(ws), '2x1');
  assert.equal(placePane(ws, mk('c'))?.id, 'b'); // the old behaviour: the focused one goes to the background
});

test('Automatic brings background panes back when the tab switches to it', () => {
  const ws = newWorkspace('t', 1, 1);
  for (const id of ['a', 'b', 'c']) placePane(ws, mk(id));
  assert.equal(ws.panes.filter((p) => p.parked).length, 2);
  applyLayout(ws, 'auto');
  assert.equal(ws.layout, 'auto');
  assert.equal(currentShape(ws), '1+2');
  assert.equal(ws.panes.filter((p) => p.parked).length, 0);
});

test('1+2: the big slot stays one slot when empty, and a pane placed there takes it whole', () => {
  const ws = newWorkspace('t', 2, 2);
  applyLayout(ws, '1+2');
  assert.equal(layoutIdOf(ws), '1+2');
  assert.deepEqual(emptyCells(ws), [
    { col: 0, row: 0, colSpan: 1, rowSpan: 2 }, { col: 1, row: 0, colSpan: 1, rowSpan: 1 }, { col: 1, row: 1, colSpan: 1, rowSpan: 1 },
  ]);
  for (const id of ['a', 'b', 'c']) placePane(ws, mk(id));
  assert.deepEqual(place(ws, byId(ws, 'a')), { col: 0, row: 0, colSpan: 1, rowSpan: 2, parked: false });
  removePane(ws, 'a');
  assert.deepEqual(emptyCells(ws), [{ col: 0, row: 0, colSpan: 1, rowSpan: 2 }]);
  // Dropping on the lower half of the big slot still fills the whole slot.
  placePane(ws, mk('z'), { col: 0, row: 1 });
  assert.deepEqual(place(ws, byId(ws, 'z')), { col: 0, row: 0, colSpan: 1, rowSpan: 2, parked: false });
  // Full "1+2" (a fixed layout): the fourth replaces the focused one, which goes to the background, and takes its slot.
  ws.focusId = 'z';
  assert.equal(placePane(ws, mk('w'))?.id, 'z');
  assert.deepEqual(place(ws, byId(ws, 'w')), { col: 0, row: 0, colSpan: 1, rowSpan: 2, parked: false });
});

test('1+2: moving a small pane into the empty big slot makes it big; swapping keeps the slots', () => {
  const ws = newWorkspace('t', 2, 2);
  applyLayout(ws, '1+2');
  for (const id of ['a', 'b', 'c']) placePane(ws, mk(id));
  swapPanes(ws, 'a', 'c');
  assert.deepEqual(place(ws, byId(ws, 'c')), { col: 0, row: 0, colSpan: 1, rowSpan: 2, parked: false });
  assert.deepEqual(place(ws, byId(ws, 'a')), { col: 1, row: 1, colSpan: 1, rowSpan: 1, parked: false });
  removePane(ws, 'c');
  movePaneToCell(ws, 'b', 0, 1);
  assert.deepEqual(place(ws, byId(ws, 'b')), { col: 0, row: 0, colSpan: 1, rowSpan: 2, parked: false });
  assert.deepEqual(freeCell(ws), { col: 1, row: 0, colSpan: 1, rowSpan: 1 });
});

test('a uniform preset drops the mode and resets spans', () => {
  const ws = newWorkspace('t', 2, 2);
  applyLayout(ws, '1+2');
  for (const id of ['a', 'b', 'c']) placePane(ws, mk(id));
  applyLayout(ws, '3x1');
  assert.equal(ws.layout, undefined);
  assert.equal(layoutIdOf(ws), '3x1');
  assert.ok(ws.panes.every((p) => p.rowSpan === 1 && !p.parked));
  applyLayout(ws, 'nonsense');
  assert.equal(layoutIdOf(ws), '3x1');
});

test('neighbor is span-aware in 1+2', () => {
  const ws = newWorkspace('t', 2, 2);
  applyLayout(ws, '1+2');
  for (const id of ['big', 'top', 'bottom']) placePane(ws, mk(id));
  assert.equal(neighbor(ws, 'big', 'right'), 'top');
  assert.equal(neighbor(ws, 'big', 'down'), null);
  assert.equal(neighbor(ws, 'big', 'up'), null);
  assert.equal(neighbor(ws, 'big', 'left'), null);
  assert.equal(neighbor(ws, 'top', 'left'), 'big');
  assert.equal(neighbor(ws, 'bottom', 'left'), 'big');
  assert.equal(neighbor(ws, 'top', 'down'), 'bottom');
  assert.equal(neighbor(ws, 'bottom', 'up'), 'top');
  assert.equal(neighbor(ws, 'bottom', 'right'), null);
});

test('neighbor prefers a pane that lines up over a nearer diagonal one, and skips empty cells', () => {
  const ws = newWorkspace('t', 3, 2);
  for (const id of ['a', 'b', 'c', 'd', 'e', 'f']) placePane(ws, mk(id));
  assert.equal(neighbor(ws, 'a', 'right'), 'b');
  assert.equal(neighbor(ws, 'e', 'up'), 'b');
  removePane(ws, 'b');
  assert.equal(neighbor(ws, 'a', 'right'), 'c'); // the gap is skipped, same row wins over e (diagonal, nearer)
  assert.equal(neighbor(ws, 'e', 'up'), 'a'); // straight up is empty: focus falls back to a diagonal one (top-left first)
  assert.equal(neighbor(ws, 'e', 'up', { aligned: true }), null); // swapping never goes diagonal
  assert.equal(neighbor(ws, 'a', 'right', { aligned: true }), 'c');
});

test('new tab layouts and the cleaners', () => {
  assert.deepEqual(newTabLayout('auto'), { cols: 1, rows: 1, layout: 'auto' });
  assert.deepEqual(newTabLayout('1+2'), { cols: 2, rows: 2, layout: '1+2' });
  assert.deepEqual(newTabLayout('3x2'), { cols: 3, rows: 2 });
  assert.equal(cleanLayoutId('1+2', '2x2'), '1+2');
  assert.equal(cleanLayoutId('9x9', '2x2'), '2x2');
  assert.equal(cleanLayoutId({}, '2x2'), '2x2');
  assert.equal(cleanMode('auto'), 'auto');
  assert.equal(cleanMode('1+2'), '1+2');
  assert.equal(cleanMode('2x2'), undefined);
  assert.equal(cleanMode('__proto__'), undefined);
});

test('splitters skip what a pane spans: in 1+2 the horizontal one only runs along the right column', () => {
  const ws = newWorkspace('t', 2, 2);
  applyLayout(ws, '1+2');
  for (const id of ['a', 'b', 'c']) placePane(ws, mk(id));
  const s = splitSegments(ws.cols, ws.rows, ws.panes);
  assert.deepEqual(s.v, [{ i: 0, at: 0.5, start: 0, end: 1, k: 0 }]);
  assert.deepEqual(s.h, [{ i: 0, at: 0.5, start: 0.5, end: 1, k: 1 }]);
  // A plain 2 × 2 has full splitters.
  const g = newWorkspace('t', 2, 2);
  for (const id of ['a', 'b', 'c', 'd']) placePane(g, mk(id));
  assert.deepEqual(splitSegments(g.cols, g.rows, g.panes).h, [{ i: 0, at: 0.5, start: 0, end: 1, k: 0 }]);
  // The empty big slot blocks it as well.
  removePane(ws, 'a');
  assert.deepEqual(splitSegments(ws.cols, ws.rows, [...ws.panes, ...emptyCells(ws)]).h, [{ i: 0, at: 0.5, start: 0.5, end: 1, k: 1 }]);
});

test('normalizeLayout: unknown modes drop, Automatic is fitted, a broken 1+2 is laid out again, a plain grid is left alone', () => {
  const bad = newWorkspace('t', 2, 2);
  (bad as { layout?: unknown }).layout = 'weird';
  normalizeLayout(bad);
  assert.equal('layout' in bad, false);

  const auto = newWorkspace('t', 2, 2);
  for (const id of ['a', 'b']) placePane(auto, mk(id));
  auto.layout = 'auto';
  normalizeLayout(auto);
  assert.equal(currentShape(auto), '2x1');

  // An older Orchestra unparked a pane under the big one (its free-cell search ignored spans): the 1+2 is laid out again.
  const one = newWorkspace('t', 2, 2);
  applyLayout(one, '1+2');
  for (const id of ['a', 'b', 'c']) placePane(one, mk(id));
  Object.assign(byId(one, 'c'), { col: 0, row: 1, colSpan: 1, rowSpan: 1 });
  normalizeLayout(one);
  assert.deepEqual(one.panes.map((p) => [p.col, p.row, p.rowSpan]), [[0, 0, 2], [1, 0, 1], [1, 1, 1]]);
  // ...and a "1+2" whose grid lost its shape too.
  const shrunk = newWorkspace('t', 3, 1);
  shrunk.layout = '1+2';
  for (const id of ['a', 'b']) placePane(shrunk, mk(id));
  normalizeLayout(shrunk);
  assert.equal(layoutIdOf(shrunk), '1+2');
  assert.deepEqual(place(shrunk, byId(shrunk, 'a')), { col: 0, row: 0, colSpan: 1, rowSpan: 2, parked: false });

  const plain = newWorkspace('t', 3, 1);
  for (const id of ['a', 'b']) placePane(plain, mk(id));
  plain.cols = [0.6, 0.2, 0.2];
  const before = JSON.stringify(plain);
  normalizeLayout(plain);
  assert.equal(JSON.stringify(plain), before);

  // A sound 1+2 keeps its track sizes.
  const ok = newWorkspace('t', 2, 2);
  applyLayout(ok, '1+2');
  for (const id of ['a', 'b', 'c']) placePane(ok, mk(id));
  ok.cols = [0.7, 0.3];
  normalizeLayout(ok);
  assert.deepEqual(ok.cols, [0.7, 0.3]);
});

test('a pane dropped on a spanning pane takes that pane\'s whole place, also where the grid has no slots for it', () => {
  // Automatic with three panes: the big one spans two rows, but an Automatic grid has plain 1×1 slots.
  const ws = autoWs();
  for (const id of ['a', 'b', 'c']) addAuto(ws, id);
  const displaced = placePane(ws, mk('z'), { col: 0, row: 1 }); // the lower half of the big pane
  assert.equal(displaced?.id, 'a');
  assert.deepEqual(place(ws, byId(ws, 'z')), { col: 0, row: 0, colSpan: 1, rowSpan: 2, parked: false });
  assert.equal(emptyCells(ws).length, 0);
});

test('a re-layout that sends the focused pane to the background moves the focus to a visible one', () => {
  const ws = newWorkspace('t', 2, 2);
  for (const id of ['a', 'b', 'c', 'd']) placePane(ws, mk(id));
  ws.focusId = 'd';
  applyLayout(ws, '1+2'); // d is the 4th: parked
  assert.equal(byId(ws, 'd').parked, true);
  assert.equal(ws.focusId, 'a');
  const g = newWorkspace('t', 2, 1);
  for (const id of ['a', 'b']) placePane(g, mk(id));
  g.focusId = 'b';
  applyLayout(g, '1x1');
  assert.equal(g.focusId, 'a');
});
