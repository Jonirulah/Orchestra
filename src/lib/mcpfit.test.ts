// MCP table density (v7): ONE density per table depending on the width (normal → compact → window of whole
// columns); a cell's content is never cut or abbreviated.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { cellWidth, columnMinWidth, tableLayout, windowFor } from './mcpmatrix.ts';
import type { CellParts, Density } from './mcpmatrix.ts';

const m = (s: string) => s.length * 7;
const auth: CellParts = { version: null, scope: 'user', status: 'login', statusIcon: true };
const gh: CellParts = { version: 'A/B', scope: '2 scopes', status: '26', statusIcon: true };
const slow: CellParts = { version: null, scope: 'project', status: 'no answer', statusIcon: true };
const COLS: CellParts[][] = [[auth, gh], [slow], [gh, slow], [auth], [gh], [slow, auth], [auth]];
const mins = (d: Density) => COLS.map((c) => columnMinWidth(c, d, m, 80));

test('compact = without the scope word; the status is the same in both densities', () => {
  assert.equal(cellWidth(auth, 'normal', m) - cellWidth(auth, 'compact', m), 3 + m('user'));
});

test('a single density per table: every visible cell fits whole in the chosen density', () => {
  const N = mins('normal'), C = mins('compact');
  for (let w = 300; w < 2400; w += 7) for (let s = 0; s < COLS.length; s++) {
    const L = tableLayout(w, 180, N, C, s);
    const W = L.density === 'normal' ? N : C;
    // What is shown (whole columns + arrows) fits in the width, except a single column that no longer fits anywhere.
    const used = 180 + W.slice(L.start, L.end).reduce((x, y) => x + y, 0) + (L.start > 0 ? 28 : 0) + (L.end < COLS.length ? 28 : 0);
    assert.ok(L.end - L.start === 1 || used <= w, `${w}px from ${s}: ${used}`);
    assert.ok(L.end > L.start, 'at least one column is always shown');
    // Every cell of every visible column uses the SAME density (the table's) and fits in its column's minimum.
    for (let i = L.start; i < L.end; i++) for (const p of COLS[i]) assert.ok(cellWidth(p, L.density, m) <= W[i]);
    if (L.density === 'normal') assert.deepEqual([L.start, L.end], [0, COLS.length]);
  }
});

test('normal if everything fits; otherwise compact; if not even that, a window of whole columns with arrows', () => {
  const N = mins('normal'), C = mins('compact');
  const sum = (a: number[]) => a.reduce((x, y) => x + y, 0);
  assert.equal(tableLayout(180 + sum(N), 180, N, C).density, 'normal');
  assert.deepEqual(tableLayout(180 + sum(N) - 1, 180, N, C), { density: 'compact', start: 0, end: COLS.length });
  const L = tableLayout(180 + sum(C) - 1, 180, N, C);
  assert.equal(L.density, 'compact');
  assert.ok(L.end < COLS.length && L.start === 0);
});

test('going to a hidden column brings it fully into view', () => {
  const N = mins('normal'), C = mins('compact');
  const w = 180 + 28 * 2 + C[0] + C[1] + C[2];
  let L = tableLayout(w, 180, N, C, 0);
  for (const idx of [6, 0, 4, 2]) {
    const s = windowFor(idx, L, w, 180, N, C);
    L = tableLayout(w, 180, N, C, s);
    assert.ok(idx >= L.start && idx < L.end, `column ${idx} in [${L.start}, ${L.end})`);
  }
});
