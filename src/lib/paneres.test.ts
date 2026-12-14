import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { byPane, childrenMayBeBusy, paneResText, QUIET_CORE_SHARE, QUIET_MAX_GAP_MS, QUIET_MIN_GAP_MS, significant, SHOW_CPU_PCT, SHOW_RAM, SHOW_VRAM, treeQuiet } from './paneres.ts';

const GB = 1024 ** 3;
const u = (cpu: number, ram: number, vram: number, cpuMs = 0, late = 0, procs = 3, newest = 50) => ({ paneId: 'p', cpu, ram, vram, procs, cpuMs, late, newest });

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
    { paneId: 'a', cpu: 1, ram: 2, vram: 3, procs: 4, cpuMs: 5, late: 0, newest: 1 },
    { paneId: 'b', cpu: -1, ram: 2, vram: 3, procs: 4, cpuMs: 5, late: 0, newest: 1 },
    { paneId: 7, cpu: 1, ram: 2, vram: 3, procs: 4, cpuMs: 5, late: 0, newest: 1 },
    { paneId: 'c', cpu: 1, ram: Number.NaN, vram: 3, procs: 4, cpuMs: 5, late: 0, newest: 1 },
    { paneId: 'd', cpu: 1, ram: 2, vram: 3, procs: 4, late: 0, newest: 1 }, // no CPU time: not evidence
    { paneId: 'e', cpu: 1, ram: 2, vram: 3, procs: 4, cpuMs: 5, newest: 1 },
    { paneId: 'f', cpu: 1, ram: 2, vram: 3, procs: 4, cpuMs: 5, late: 0 },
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
  assert.equal(childrenMayBeBusy(byPane([{ paneId: 'p', cpu: -1, ram: 0, vram: 0, procs: 1, cpuMs: 0, late: 0, newest: 1 }]).p), true, 'a malformed row is dropped');
});

test('treeQuiet: only two readings of the same process, 20 s to 5 min apart, with almost no CPU time in between, are evidence', () => {
  const T0 = 1_000_000;
  const started = 5;
  const prev = { at: T0, cpuMs: 10_000, startedAt: started, procs: 3, newest: 50 };
  const at = T0 + 30_000;
  const idle = u(0.2, 0, 0, 10_000 + 200); // 0.2 s of CPU in 30 s: Claude idling
  assert.equal(treeQuiet(prev, idle, at, started, false), true);
  // A bursty or I/O-bound build: the 300 ms sample reads ~0 %, its CPU time does not.
  assert.equal(treeQuiet(prev, u(0.1, 0, 0, 10_000 + 30_000 * QUIET_CORE_SHARE + 1), at, started, false), false);
  assert.equal(treeQuiet(prev, u(0.1, 0, 0, 10_000 + 30_000 * QUIET_CORE_SHARE), at, started, false), true, 'the limit itself');
  assert.equal(treeQuiet(prev, u(SHOW_CPU_PCT, 0, 0, 10_000), at, started, false), false, 'busy right now');
  // No earlier reading, another process, too close or too old: not evidence (it waits for the next look).
  assert.equal(treeQuiet(undefined, idle, at, started, false), false, 'first look');
  assert.equal(treeQuiet(prev, idle, at, started + 1, false), false, 'relaunched since');
  assert.equal(treeQuiet(prev, idle, at, undefined, false), false, 'no process');
  assert.equal(treeQuiet(prev, idle, T0 + QUIET_MIN_GAP_MS - 1, started, false), false, 'too close');
  assert.equal(treeQuiet(prev, u(0.2, 0, 0, 10_000), T0 + QUIET_MAX_GAP_MS + 1, started, false), false, 'too old');
  assert.equal(treeQuiet(prev, u(0.2, 0, 0, 9_000), at, started, false), false, 'CPU time went down: a process ended');
  assert.equal(treeQuiet(prev, undefined, at, started, false), false, 'no reading now');
  // A build forking short-lived compilers: one alive at this reading, started after the last one; or a process came or went.
  assert.equal(treeQuiet(prev, u(0.2, 0, 0, 10_100, 0, 3, 70), at, started, false), false, 'a process started in between');
  assert.equal(treeQuiet(prev, u(0.2, 0, 0, 10_100, 0, 4, 50), at, started, false), false, 'one more process');
  // The opt-in: a process the pane started later (a dev server idling at 0 %) keeps it awake; off, only CPU counts.
  const server = u(0, 0, 0, 10_000, 1);
  assert.equal(treeQuiet(prev, server, at, started, false), true);
  assert.equal(treeQuiet(prev, server, at, started, true), false);
  assert.equal(treeQuiet(prev, idle, at, started, true), true, 'nothing started later: the opt-in changes nothing');
});

test('automatic hibernation reads the panes afresh and never takes a missing reading as idle', () => {
  const src = readFileSync(new URL('./store.svelte.ts', import.meta.url), 'utf8');
  const tick = src.slice(src.indexOf('private async hibernateTick()'), src.indexOf('/** Panes just moved into tmux'));
  assert.ok(!tick.includes('?? 0'), 'no fallback to 0 %');
  assert.ok(!tick.includes('paneRes.'), 'not the pane headers\' reading (it stops while the window is hidden)');
  assert.match(tick, /byPane\(await be\.machinePanes\(localIds\)\)/);
  assert.match(tick, /childrenBusy: local && childBusy\(p\.id\)/);
  assert.match(tick, /treeQuiet\(this\.treeSeen\.get\(id\), sample\?\.\[id\], now, this\.live\[id\]\?\.startedAt, this\.settings\.hibernateSpareChildren\)/);
});
