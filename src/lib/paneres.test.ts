import { test } from 'node:test';
import assert from 'node:assert/strict';
import { byPane, paneResText, significant, SHOW_CPU_PCT, SHOW_RAM, SHOW_VRAM } from './paneres.ts';

const GB = 1024 ** 3;
const u = (cpu: number, ram: number, vram: number) => ({ paneId: 'p', cpu, ram, vram, procs: 3 });

test('an idle pane shows nothing', () => {
  assert.equal(paneResText(u(0.4, 300 * 1024 ** 2, 0)), null);
  assert.equal(paneResText(null), null);
  assert.equal(significant(undefined), false);
});

test('any heavy resource makes it show, VRAM only when used', () => {
  assert.equal(paneResText(u(SHOW_CPU_PCT, 0.5 * GB, 0)), 'CPU 5% · 512 MB');
  assert.equal(paneResText(u(1, SHOW_RAM, 0)), 'CPU 1% · 1.5 GB');
  assert.equal(paneResText(u(12.4, 3.1 * GB, SHOW_VRAM)), 'CPU 12% · 3.1 GB · VRAM 256 MB');
  assert.equal(paneResText(u(30, 3.1 * GB, 2 * GB)), 'CPU 30% · 3.1 GB · VRAM 2.0 GB');
  assert.equal(paneResText(u(250, 1 * GB, 0)), 'CPU 100% · 1.0 GB', 'capped');
});

test('malformed rows from the backend are dropped', () => {
  const m = byPane([
    { paneId: 'a', cpu: 1, ram: 2, vram: 3, procs: 4 },
    { paneId: 'b', cpu: -1, ram: 2, vram: 3, procs: 4 },
    { paneId: 7, cpu: 1, ram: 2, vram: 3, procs: 4 },
    { paneId: 'c', cpu: 1, ram: Number.NaN, vram: 3, procs: 4 },
    null, 'x',
  ]);
  assert.deepEqual(Object.keys(m), ['a']);
  assert.deepEqual(byPane('nope'), {});
});
