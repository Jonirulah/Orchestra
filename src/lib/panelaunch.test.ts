// Pane lives and launch attempts (audit P-09: TERM-02, TERM-10, TERM-11). The real `runLaunch` runs with controlled promises
// for preparation, spawn and attach, so every interleaving below is exact, not timed.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  PaneLaunches, afterFailedLaunch, restartStillWanted, runLaunch, sameLaunch, spawnFailure,
  type LaunchId, type LaunchOutcome, type LaunchSteps, type Settle,
} from './panelaunch.ts';

/** A promise the test resolves or rejects by hand. */
function gate<T = void>() {
  let resolve!: (v: T) => void, reject!: (e: unknown) => void;
  const p = new Promise<T>((a, b) => { resolve = a; reject = b; });
  return { p, resolve, reject };
}
const tick = () => new Promise<void>((r) => setTimeout(r, 0));

/** One attempt's steps, recorded; each async step waits on its own gate. */
function steps() {
  const log: string[] = [];
  const prep = gate(), spawn = gate(), attach = gate<number | null>();
  const s: LaunchSteps = {
    starting: () => log.push('starting'),
    prepare: () => { log.push('prepare'); return prep.p; },
    spawn: (op) => { log.push(`spawn ${op.seq}`); return spawn.p; },
    attach: (op) => { log.push(`attach ${op.seq}`); return attach.p; },
    retire: (op) => log.push(`retire ${op.seq}`),
    running: () => log.push('running'),
    exited: (c) => log.push(`exited ${c}`),
    failed: (e, st: Settle) => log.push(`failed ${st.kind}${st.kind === 'exited' ? ' ' + st.code : ''}: ${e}`),
  };
  return { s, log, prep, spawn, attach };
}

function start(L: PaneLaunches, id = 'p') {
  const op = L.begin(id)!;
  const st = steps();
  const out = runLaunch(L, id, op, st.s);
  return { op, ...st, out };
}

/** Runs an attempt straight through to a running process. */
async function running(L: PaneLaunches, id = 'p'): Promise<LaunchId> {
  const a = start(L, id);
  a.prep.resolve(); a.spawn.resolve(); a.attach.resolve(null);
  assert.equal((await a.out).kind, 'running');
  return a.op;
}

test('a plain launch goes through every step and ends running', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const a = start(L);
  a.prep.resolve(); await tick();
  a.spawn.resolve(); await tick();
  a.attach.resolve(null);
  const o = await a.out;
  assert.equal(o.kind, 'running');
  assert.deepEqual(a.log, ['starting', 'prepare', `spawn ${a.op.seq}`, `attach ${a.op.seq}`, 'running']);
  assert.equal(L.phase('p'), 'live');
});

test('closing the pane during a slow preparation: nothing is spawned (TERM-02)', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const a = start(L);
  const floor = L.close('p'); // dispose: what pty_close gets
  assert.ok(floor.seq > a.op.seq, 'the close floor must cover the pending launch (Rust refuses it too)');
  a.prep.resolve();
  const o = await a.out;
  assert.deepEqual(o, { kind: 'cancelled', launch: a.op, reason: 'closed' });
  assert.ok(!a.log.some((l) => l.startsWith('spawn')), `spawned after the close: ${a.log}`);
  assert.equal(L.phase('p'), 'closed');
});

test('the same pane id opened again: the old attempt does not launch the new life', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const a = start(L);
  L.close('p');
  const life = L.open('p'); // a held pane released, a restore
  a.prep.resolve();
  assert.equal((await a.out).kind, 'cancelled');
  assert.ok(!a.log.some((l) => l.startsWith('spawn')));
  // A mount that ensured an older life never begins on the new one.
  assert.equal(L.begin('p', life - 1), null);
  assert.ok(L.begin('p', life));
});

test('a restart during a slow preparation supersedes it: one spawn, the newer one', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const a = start(L);
  const b = start(L);
  a.prep.resolve(); b.prep.resolve();
  b.spawn.resolve(); b.attach.resolve(null);
  assert.deepEqual(await a.out, { kind: 'cancelled', launch: a.op, reason: 'superseded' });
  assert.equal((await b.out).kind, 'running');
  assert.ok(!a.log.some((l) => l.startsWith('spawn')), `the superseded attempt spawned: ${a.log}`);
  assert.ok(!a.log.includes('running'));
});

test('double spawn: an attempt superseded while its spawn was in flight retires its own process and never attaches', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const a = start(L);
  a.prep.resolve(); await tick();
  const b = start(L); // a reconnection fires while the first spawn is still on its way
  a.spawn.resolve();
  const o = await a.out;
  assert.deepEqual(o, { kind: 'cancelled', launch: a.op, reason: 'superseded' });
  assert.ok(a.log.includes(`retire ${a.op.seq}`), `the orphan process was left running: ${a.log}`);
  assert.ok(!a.log.some((l) => l.startsWith('attach')), 'the superseded attempt attached');
  b.prep.resolve(); b.spawn.resolve(); b.attach.resolve(null);
  assert.equal((await b.out).kind, 'running');
  assert.ok(sameLaunch(L.current('p'), b.op));
});

test('Rust refusing an obsolete launch ends it as superseded when a newer one exists', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const a = start(L);
  a.prep.resolve(); await tick();
  start(L);
  a.spawn.reject({ kind: 'obsolete', message: 'newer' });
  assert.equal((await a.out as Extract<LaunchOutcome, { kind: 'cancelled' }>).reason, 'superseded');
  assert.ok(!a.log.some((l) => l.startsWith('failed')), 'an obsolete launch was shown as a failure');
});

test('restart during exit: the old process exiting after the restart began does not end the new launch', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const old = await running(L);
  const b = start(L);
  // The old process ends right as the restart begins (its exit event arrives after `begin`).
  assert.equal(L.onExit('p', old, 255), 'record', 'the old process exit was applied to the new launch');
  b.prep.resolve(); b.spawn.resolve(); b.attach.resolve(null);
  assert.equal((await b.out).kind, 'running');
  // And once the new one is in: a late duplicate of the old exit is dropped.
  assert.equal(L.onExit('p', old, 255), 'ignore');
  assert.equal(L.phase('p'), 'live');
});

test('an exit seen before the attach answered: exited, never marked running (TERM-10)', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const a = start(L);
  a.prep.resolve(); a.spawn.resolve(); await tick();
  assert.equal(L.onExit('p', a.op, 0), 'apply'); // a short-lived command: its exit event beats the attach
  a.attach.resolve(0);
  assert.deepEqual(await a.out, { kind: 'exited', launch: a.op, code: 0 });
  assert.ok(!a.log.includes('running'), `marked running after its exit: ${a.log}`);
  assert.ok(!a.log.some((l) => l.startsWith('exited')), 'settled twice (the exit event already did)');
});

test('an exit code returned by the attach itself: exited, never running (TERM-10)', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const a = start(L);
  a.prep.resolve(); a.spawn.resolve(); a.attach.resolve(3);
  assert.deepEqual(await a.out, { kind: 'exited', launch: a.op, code: 3 });
  assert.deepEqual(a.log.slice(-1), ['exited 3']);
  assert.equal(L.onExit('p', a.op, 3), 'apply'); // a late duplicate event only repeats the same exit
});

test('a failed spawn settles the pane: it never stays starting (TERM-11)', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const a = start(L);
  a.prep.resolve();
  a.spawn.reject(new Error('Could not launch'));
  const o = await a.out;
  assert.equal(o.kind, 'failed');
  assert.deepEqual(a.log.slice(-1), ['failed exited -1: Could not launch']);
  assert.equal(L.phase('p'), 'idle');
});

test('a refused relaunch keeps the previous process: still running, its exit still counts', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const old = await running(L);
  const b = start(L);
  assert.equal(L.current('p')!.seq, b.op.seq, 'launchGen moves with the attempt');
  b.prep.resolve();
  b.spawn.reject({ kind: 'refused', message: 'no token', previous: { kind: 'running', launch: old } });
  const o = await b.out;
  assert.deepEqual(o, { kind: 'failed', launch: b.op, error: 'no token', settle: { kind: 'running' } });
  assert.ok(sameLaunch(L.current('p'), old), 'the pane did not go back to its previous process');
  assert.ok(L.shows('p', old), "the previous process's output is dropped");
  assert.equal(L.onExit('p', old, 1), 'apply', "the previous process's exit is lost");
});

test('a refused relaunch whose previous process exited meanwhile: exited with that code, not running', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const old = await running(L);
  const b = start(L);
  b.prep.resolve();
  assert.equal(L.onExit('p', old, 255), 'record'); // it dropped while the relaunch was on its way
  // Rust answered from before that exit (the event and the answer travel separately).
  b.spawn.reject({ kind: 'refused', message: 'no token', previous: { kind: 'running', launch: old } });
  const o = await b.out as Extract<LaunchOutcome, { kind: 'failed' }>;
  assert.deepEqual(o.settle, { kind: 'exited', code: 255 }, 'stuck running on a dead process');
});

test('stop during a pending launch: no spawn, no attach; the exit of the process being killed still counts', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const old = await running(L);
  const b = start(L);
  const floor = L.stop('p'); // hibernate while a wake/restart is preparing
  assert.ok(floor.seq > b.op.seq);
  assert.equal(L.phase('p'), 'live', 'the old process is still there until the kill lands');
  assert.equal(L.onExit('p', old, 1), 'apply', 'the killed process exit was swallowed: wake would wait forever');
  b.prep.resolve();
  assert.deepEqual(await b.out, { kind: 'cancelled', launch: b.op, reason: 'stopped' });
  assert.ok(!b.log.some((l) => l.startsWith('spawn')));
  assert.equal(L.phase('p'), 'idle');
});

test('stop after the spawn resolved: the attempt retires its process and does not mark it running', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const a = start(L);
  a.prep.resolve(); a.spawn.resolve(); await tick();
  L.stop('p');
  a.attach.resolve(null);
  const o = await a.out;
  assert.equal((o as Extract<LaunchOutcome, { kind: 'cancelled' }>).reason, 'stopped');
  assert.ok(!a.log.includes('running'));
  assert.ok(a.log.includes(`retire ${a.op.seq}`));
});

test('a refused attach after a good spawn: the process is retired and the pane settled', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const a = start(L);
  a.prep.resolve(); a.spawn.resolve(); a.attach.reject(new Error('Terminal p does not exist'));
  const o = await a.out;
  assert.equal(o.kind, 'failed');
  assert.ok(a.log.includes(`retire ${a.op.seq}`));
  assert.ok(a.log.some((l) => l.startsWith('failed exited')));
});

test('output of a replaced process is not shown once the new one is in', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const old = await running(L);
  const b = start(L);
  assert.ok(L.shows('p', old), 'the old process still runs until the new spawn: its output shows');
  b.prep.resolve(); b.spawn.resolve(); await tick();
  assert.ok(!L.shows('p', old), "a replaced process's queued output would credit the new launch");
  assert.ok(L.shows('p', b.op));
});

test('exits of another page or a closed pane are dropped; one without a launch (the demo) is the pane\'s own', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const op = await running(L);
  assert.equal(L.onExit('p', { page: 'older-page', seq: op.seq }, 1), 'ignore');
  assert.equal(L.onExit('q', op, 1), 'ignore');
  assert.equal(L.onExit('p', undefined, 1), 'apply');
});

test('every floor is fresh: newer than all launches so far, older than every later one', () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const a = L.begin('p')!;
  const f1 = L.stop('p');
  const b = L.begin('p')!;
  const f2 = L.close('p');
  assert.ok(a.seq < f1.seq && f1.seq < b.seq && b.seq < f2.seq);
  // A pane closed before it was ever launched still gets a floor (its older session in Rust is closed).
  L.open('q');
  assert.ok(L.close('q').seq > f2.seq);
});

test('spawnFailure reads Rust\'s SpawnError and treats anything else as nothing running', () => {
  assert.deepEqual(spawnFailure({ kind: 'obsolete', message: 'm' }), { kind: 'obsolete', message: 'm' });
  assert.deepEqual(spawnFailure({ kind: 'refused', message: 'm', previous: { kind: 'running', launch: { page: 'x', seq: 2 } } }),
    { kind: 'refused', message: 'm', previous: { kind: 'running', launch: { page: 'x', seq: 2 } } });
  assert.deepEqual(spawnFailure({ kind: 'refused', message: 'm', previous: { kind: 'exited', code: 4 } }).kind, 'refused');
  assert.deepEqual(spawnFailure({ kind: 'refused', message: 'm', previous: { kind: 'weird' } }), { kind: 'refused', message: 'm', previous: { kind: 'none' } });
  assert.deepEqual(spawnFailure('plain text'), { kind: 'failed', message: 'plain text' });
  assert.deepEqual(spawnFailure(new Error('boom')), { kind: 'failed', message: 'boom' });
});

test('a failed wake goes back to sleep; a refused relaunch on a live process keeps its output seen', () => {
  const pre = { output: true, startedAt: 5, firstOutputAt: 6, sleep: 'hibernated' };
  assert.deepEqual(afterFailedLaunch(pre, { kind: 'exited', code: -1 }), { live: { state: 'exited', code: -1, output: true }, sleep: 'hibernated' });
  assert.deepEqual(afterFailedLaunch({ output: true, startedAt: 5, firstOutputAt: 6 }, { kind: 'running' }),
    { live: { state: 'running', code: undefined, output: true, startedAt: 5, firstOutputAt: 6 } });
  assert.equal(afterFailedLaunch(undefined, { kind: 'exited', code: 2 }).sleep, undefined);
});

test('a store restart goes ahead only for the same pane life, the newest request, and not into a sleeping pane', () => {
  const t0 = { life: 7, seq: 3 };
  const now = { exists: true, life: 7, seq: 3, asleep: false, wake: false };
  assert.equal(restartStillWanted(t0, now), true);
  assert.equal(restartStillWanted(t0, { ...now, exists: false }), false, 'closed');
  assert.equal(restartStillWanted(t0, { ...now, life: 9 }), false, 'disposed and opened again');
  assert.equal(restartStillWanted(t0, { ...now, seq: 4 }), false, 'restarted again or put to sleep (seq bumped)');
  assert.equal(restartStillWanted(t0, { ...now, asleep: true }), false, 'asleep');
  assert.equal(restartStillWanted(t0, { ...now, asleep: true, wake: true }), true, 'the wake itself');
  assert.equal(restartStillWanted({ life: undefined, seq: 3 }, { ...now, life: undefined }), false, 'no terminal: nothing to restart');
});

test('restart never creates a terminal for a pane that has none (the old `ensure(pane); return launch(pane)` path)', () => {
  // terminals.ts needs a DOM (xterm), so its contract is checked on the source: restart goes through `start`, which ends a
  // pane without an entry as cancelled: closed.
  const src = readFileSync(new URL('./terminals.ts', import.meta.url), 'utf8');
  const body = src.slice(src.indexOf('export function restart('), src.indexOf('export function stop('));
  assert.ok(body.length > 0 && !/ensure\(|create\(/.test(body), 'restart creates a terminal again');
  const startBody = src.slice(src.indexOf('async function start('), src.indexOf('export function launch('));
  assert.match(startBody, /if \(!entry \|\| !from\) return \{ kind: 'cancelled', launch: null, reason: 'closed' \}/);
  // An attempt with `proceed` only reserves (it may still decline); one without begins at once.
  assert.match(startBody, /const from = !entry \? null : proceed \? launches\.reserve\(pane\.id, lifeId\) : launches\.begin\(pane\.id, lifeId\);/);
});

// ---------- a stopped pane must never wait for an exit that cannot come (review findings) ----------

test('a spawn that fails after Rust removed the old process: nothing counts as running any more', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  await running(L);
  const b = start(L);
  b.prep.resolve();
  b.spawn.reject({ kind: 'failed', message: 'x' });
  assert.equal((await b.out).kind, 'failed');
  assert.equal(L.phase('p'), 'idle', 'the replaced process still counted as live (no exit event will ever come for it)');
  start(L);
  L.stop('p');
  assert.notEqual(L.phase('p'), 'live', 'a stop would wait for an exit that never comes');
});

test('superseded after its spawn landed, then stopped during the newer attempt: the retired process exit settles it', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  await running(L);
  const b = start(L);
  b.prep.resolve(); await tick();
  const c = start(L); // supersedes b while its spawn is in Rust
  b.spawn.resolve(); // Rust replaced the first process by b's (no exit event for the first)
  assert.equal((await b.out).kind, 'cancelled');
  assert.equal(L.onExit('p', b.op, 1), 'record', "b's retired process exit was dropped");
  L.stop('p');
  assert.equal(L.phase('p'), 'idle', 'still waiting for the first process, which Rust already replaced');
  c.prep.resolve();
  assert.equal((await c.out).kind, 'cancelled');
});

test('stopped while its spawn fails after the claim: the pane is settled as exited', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  await running(L);
  const b = start(L);
  b.prep.resolve(); await tick();
  L.stop('p');
  b.spawn.reject({ kind: 'failed', message: 'x' });
  assert.equal((await b.out).kind, 'cancelled');
  assert.ok(b.log.includes('exited -1'), `left "starting" with nothing to settle it: ${b.log}`);
  assert.equal(L.phase('p'), 'idle');
});

test("a refused launch never falls back to an earlier page's process (this page can't show it)", async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const b = start(L);
  b.prep.resolve();
  b.spawn.reject({ kind: 'refused', message: 'no token', previous: { kind: 'running', launch: { page: 'before-reload', seq: 9 } } });
  const o = await b.out as Extract<LaunchOutcome, { kind: 'failed' }>;
  assert.deepEqual(o.settle, { kind: 'exited', code: -1 });
  assert.equal(L.current('p'), undefined);
});

test('markGone: a stopped pane Rust had nothing to kill for is not live', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  await running(L);
  const upto = L.stop('p');
  assert.equal(L.phase('p'), 'live');
  assert.equal(L.markGone('p', upto), true);
  assert.equal(L.phase('p'), 'idle');
});

test('markGone never marks a process newer than the kill (a wake that spawned before the late kill ran)', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  await running(L);
  const upto = L.stop('p'); // hibernate: its pty_kill runs off the main thread
  const wake = await running(L); // the wake's spawn got to Rust first
  L.stop('p'); // (stopped again, so only the floor tells them apart)
  assert.equal(L.markGone('p', upto), false, 'the late kill marked the woken process as gone');
  assert.ok(L.shows('p', wake));
  assert.equal(L.phase('p'), 'live');
});

/** A reserved attempt (it has a `proceed` check, like a rotation or an account switch). */
function reserved(L: PaneLaunches, answer: () => boolean, id = 'p') {
  const t = L.reserve(id)!;
  const st = steps();
  const out = runLaunch(L, id, t, { ...st.s, proceed: () => { st.log.push('proceed'); return answer(); } });
  return { ...st, out };
}

test('proceed declining: nothing changes, the old process and its generation stay', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const old = await running(L);
  const r = reserved(L, () => false);
  assert.ok(sameLaunch(L.current('p'), old), 'a reservation moved the generation before it went ahead');
  r.prep.resolve();
  assert.deepEqual(await r.out, { kind: 'cancelled', launch: null, reason: 'declined' });
  assert.deepEqual(r.log, ['prepare', 'proceed'], `the pane was touched (banner, reset or spawn): ${r.log}`);
  assert.ok(sameLaunch(L.current('p'), old), 'the generation moved although nothing was launched (pasted text would be refused)');
  assert.equal(L.onExit('p', old, 1), 'apply', "the old process's exit no longer counts");
});

test('proceed saying yes: the attempt begins then, is shown as starting only then, and supersedes what was pending', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  const r = reserved(L, () => true);
  r.prep.resolve(); r.spawn.resolve(); r.attach.resolve(null);
  assert.equal((await r.out).kind, 'running');
  assert.deepEqual(r.log.slice(0, 3), ['prepare', 'proceed', 'starting']);
  // Going ahead over an attempt in flight takes the pane from it (the account switch relaunches over "starting" on purpose).
  const a = start(L);
  a.prep.resolve(); await tick();
  const b = reserved(L, () => true);
  b.prep.resolve(); await tick();
  a.spawn.resolve();
  assert.equal((await a.out as Extract<LaunchOutcome, { kind: 'cancelled' }>).reason, 'superseded');
  assert.ok(a.log.includes(`retire ${a.op.seq}`));
  b.spawn.resolve(); b.attach.resolve(null);
  assert.equal((await b.out).kind, 'running');
});

// Fable's third review: a declined attempt must never cancel an attempt already in flight (it began at entry before).
test('decline while a launch is spawning, then its spawn lands: that launch runs, nothing is retired', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  await running(L);
  const a = start(L); // the user's Restart, past "starting", spawning
  a.prep.resolve(); await tick();
  const r = reserved(L, () => false); // a rotation over it, which declines (new work started)
  r.prep.resolve();
  assert.equal((await r.out as Extract<LaunchOutcome, { kind: 'cancelled' }>).reason, 'declined');
  a.spawn.resolve(); a.attach.resolve(null);
  assert.equal((await a.out).kind, 'running', 'the declined rotation cancelled the Restart: the pane is left with nothing');
  assert.ok(!a.log.some((l) => l.startsWith('retire')), a.log.join());
  assert.equal(L.phase('p'), 'live');
});

test('spawn lands and the new process exits, then a decline: the exit settles the pane, nothing is stuck', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  await running(L);
  const a = start(L);
  a.prep.resolve(); await tick();
  const r = reserved(L, () => false);
  a.spawn.resolve(); await tick();
  assert.equal(L.onExit('p', a.op, 1), 'apply', 'the exit of the launch in flight was only recorded: the pane stays "starting"');
  r.prep.resolve();
  assert.equal((await r.out as Extract<LaunchOutcome, { kind: 'cancelled' }>).reason, 'declined');
  a.attach.resolve(1);
  assert.equal((await a.out).kind, 'exited');
  assert.equal(L.phase('p'), 'idle');
});

test('the exit beats the spawn answer, then a decline: still the launch in flight, settled as exited', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  await running(L);
  const a = start(L);
  a.prep.resolve(); await tick();
  const r = reserved(L, () => false);
  assert.equal(L.onExit('p', a.op, 3), 'apply', 'the exit was dropped: the pane would read live on a dead process');
  r.prep.resolve();
  await r.out;
  a.spawn.resolve(); a.attach.resolve(3);
  assert.deepEqual(await a.out, { kind: 'exited', launch: a.op, code: 3 });
  assert.equal(L.phase('p'), 'idle');
});

test('a decline never drops a Restart that is still preparing', async () => {
  const L = new PaneLaunches('pg');
  L.open('p');
  await running(L);
  const a = start(L); // the user's Restart, still in its preparations
  const r = reserved(L, () => false);
  r.prep.resolve();
  await r.out;
  a.prep.resolve(); a.spawn.resolve(); a.attach.resolve(null);
  assert.equal((await a.out).kind, 'running', 'the Restart was cancelled by a rotation that declined');
});

test('a reservation gives way: to an attempt begun meanwhile, to a stop, to a close', async () => {
  for (const [what, act, reason] of [
    ['begin', (L: PaneLaunches) => { L.begin('p'); }, 'superseded'],
    ['stop', (L: PaneLaunches) => { L.stop('p'); }, 'stopped'],
    ['close', (L: PaneLaunches) => { L.close('p'); L.open('p'); }, 'closed'],
    // A stop and then a newer attempt (a sleep, then a wake): the newer attempt owns the pane, so this one was superseded.
    ['stop then begin', (L: PaneLaunches) => { L.stop('p'); L.begin('p'); }, 'superseded'],
  ] as const) {
    const L = new PaneLaunches('pg');
    L.open('p');
    const r = reserved(L, () => true);
    act(L);
    r.prep.resolve();
    assert.deepEqual(await r.out, { kind: 'cancelled', launch: null, reason }, what);
    assert.deepEqual(r.log, ['prepare'], `${what}: it went ahead anyway (${r.log})`);
  }
});
