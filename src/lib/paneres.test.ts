import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { byPane, childrenMayBeBusy, paneResText, significant, SHOW_CPU_PCT, SHOW_RAM, SHOW_VRAM } from './paneres.ts';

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

// ---------- automatic hibernation of a local pane (audit P-20) ----------

test('a local pane counts as busy unless a reading says its processes are idle', () => {
  assert.equal(childrenMayBeBusy(u(0.4, 0, 0)), false, 'idle at a prompt');
  assert.equal(childrenMayBeBusy(u(SHOW_CPU_PCT, 0, 0)), true, 'a build');
  assert.equal(childrenMayBeBusy(u(80, 0, 0)), true);
  // No reading is not 0 %: the bug hibernated (and killed) a pane whose build was never measured.
  assert.equal(childrenMayBeBusy(undefined), true, 'no row for the pane');
  assert.equal(childrenMayBeBusy(null), true, 'no reading at all');
  assert.equal(childrenMayBeBusy(u(Number.NaN, 0, 0)), true, 'a figure that is not a number');
  assert.equal(childrenMayBeBusy(byPane([{ paneId: 'p', cpu: -1, ram: 0, vram: 0, procs: 1 }]).p), true, 'a malformed row is dropped');
});

test('automatic hibernation reads the panes afresh and never takes a missing reading as idle', () => {
  const src = readFileSync(new URL('./store.svelte.ts', import.meta.url), 'utf8');
  const tick = src.slice(src.indexOf('private async hibernateTick()'), src.indexOf('/** Panes just moved into tmux'));
  assert.ok(!tick.includes('?? 0'), 'no fallback to 0 %');
  assert.ok(!tick.includes('paneRes.'), 'not the pane headers\' reading (it stops while the window is hidden)');
  assert.match(tick, /byPane\(await be\.machinePanes\(localIds\)\)/);
  assert.match(tick, /childrenBusy: local && childBusy\(p\.id\)/);
  assert.match(tick, /this\.hibernateCandidates\(min, \(id\) => childrenMayBeBusy\(sample\?\.\[id\]\)\)/);
});
