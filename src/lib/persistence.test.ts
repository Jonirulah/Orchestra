import { test } from 'node:test';
import assert from 'node:assert/strict';
import { SaveQueue, SAVE_DISABLED, SAVE_TIMEOUT, type SaveStatus } from './persistence.ts';

/** A fake clock, a fake disk whose writes the test finishes by hand, and the state the queue snapshots. */
function rig(opts: { debounceMs?: number; maxDelayMs?: number; retryMs?: number[]; writeTimeoutMs?: number } = {}) {
  let now = 0;
  let timers: { at: number; fn: () => void; id: number }[] = [];
  let nextId = 1;
  const pending: { json: string; seq: number; ok: () => void; fail: (e: Error) => void }[] = [];
  const disk: { json: string; seq: number }[] = [];
  let maxSeq = 0;
  const status: SaveStatus[] = [];
  const state = { v: 0 };
  let inFlight = 0;
  let maxInFlight = 0;
  const q = new SaveQueue({
    snapshot: () => JSON.stringify({ v: state.v }),
    write: (json, seq) => new Promise<void>((res, rej) => {
      inFlight++;
      maxInFlight = Math.max(maxInFlight, inFlight);
      pending.push({
        json, seq,
        ok: () => {
          inFlight--;
          // What the backend does: an older snapshot never replaces a newer one.
          if (seq > maxSeq) { maxSeq = seq; disk.push({ json, seq }); }
          res();
        },
        fail: (e) => { inFlight--; rej(e); },
      });
    }),
    setTimer: (fn, ms) => { const id = nextId++; timers.push({ at: now + ms, fn, id }); return id; },
    clearTimer: (h) => { timers = timers.filter((t) => t.id !== h); },
    now: () => now,
    onChange: (s) => status.push(s),
  }, { debounceMs: 400, maxDelayMs: 2000, retryMs: [1000, 3000], writeTimeoutMs: 20000, ...opts });
  const tick = async (ms: number) => {
    const end = now + ms;
    for (;;) {
      timers.sort((a, b) => a.at - b.at);
      const t = timers[0];
      if (!t || t.at > end) break;
      timers.shift();
      now = t.at;
      t.fn();
      await settle();
    }
    now = end;
    await settle();
  };
  const settle = async () => { for (let i = 0; i < 10; i++) await Promise.resolve(); };
  const onDisk = () => (disk.length ? JSON.parse(disk[disk.length - 1].json).v : undefined);
  return { q, state, pending, disk, status, tick, settle, onDisk, timers: () => timers, maxInFlight: () => maxInFlight };
}

test('nothing is written before enable(), and flush says why', async () => {
  const r = rig();
  r.q.request();
  await r.tick(5000);
  assert.equal(r.pending.length, 0);
  await assert.rejects(r.q.flush(), new RegExp(SAVE_DISABLED));
  r.q.sendNow();
  assert.equal(r.pending.length, 0, 'not even on unload: a damaged state.json waits for the user');
});

test('changes are debounced into one write of the newest state', async () => {
  const r = rig();
  r.q.enable();
  for (let i = 1; i <= 3; i++) { r.state.v = i; r.q.request(); await r.tick(100); }
  assert.equal(r.pending.length, 0);
  await r.tick(400);
  assert.equal(r.pending.length, 1);
  assert.equal(JSON.parse(r.pending[0].json).v, 3);
  r.pending[0].ok();
  await r.settle();
  assert.equal(r.onDisk(), 3);
  assert.equal(r.q.dirty, false);
});

test('a stream of changes is still written: never later than the max delay', async () => {
  const r = rig();
  r.q.enable();
  for (let i = 1; i <= 30; i++) { r.state.v = i; r.q.request(); await r.tick(100); }
  // 3 s of changes every 100 ms: a debounce alone would not have written anything yet.
  assert.ok(r.pending.length >= 1, 'written within maxDelayMs');
});

test('writes never overlap, and the change made during a write is written next (the last one is never lost)', async () => {
  const r = rig();
  r.q.enable();
  r.state.v = 1; r.q.request();
  await r.tick(400);
  assert.equal(r.pending.length, 1);
  r.state.v = 2; r.q.request();
  await r.tick(5000); // its timer fires while the first write is still on its way
  assert.equal(r.pending.length, 1, 'no second write while one is in flight');
  r.pending[0].ok();
  await r.settle();
  await r.tick(400);
  assert.equal(r.pending.length, 2);
  assert.equal(JSON.parse(r.pending[1].json).v, 2);
  r.pending[1].ok();
  await r.settle();
  assert.equal(r.onDisk(), 2);
  assert.equal(r.maxInFlight(), 1);
});

test('flush waits for the write on its way, then writes the newest state and resolves only once it is on disk', async () => {
  const r = rig();
  r.q.enable();
  r.state.v = 1; r.q.request();
  await r.tick(400);
  r.state.v = 2; // no request(): flush still writes the state as it is now
  let done = false;
  const f = r.q.flush().then(() => { done = true; });
  await r.settle();
  assert.equal(r.pending.length, 1, 'waits for the first one');
  r.pending[0].ok();
  await r.settle();
  assert.equal(done, false, 'the first write held an older state');
  assert.equal(r.pending.length, 2);
  assert.equal(JSON.parse(r.pending[1].json).v, 2);
  r.pending[1].ok();
  await f;
  assert.equal(r.onDisk(), 2);
});

test('flush rejects when its write fails; the state stays dirty, the error is reported and retried with backoff', async () => {
  const r = rig();
  r.q.enable();
  r.state.v = 1;
  const f = r.q.flush();
  await r.settle();
  r.pending[0].fail(new Error('disk full'));
  await assert.rejects(f, /disk full/);
  assert.equal(r.q.dirty, true);
  assert.equal(r.q.error, 'disk full');
  assert.deepEqual(r.status.at(-1), { error: 'disk full', failures: 1 });
  // Changes during the backoff do not hammer the disk.
  r.state.v = 2; r.q.request();
  await r.tick(500);
  assert.equal(r.pending.length, 1);
  await r.tick(600); // the 1 s retry
  assert.equal(r.pending.length, 2);
  r.pending[1].fail(new Error('disk full'));
  await r.settle();
  await r.tick(2500);
  assert.equal(r.pending.length, 2, 'second wait is longer');
  await r.tick(600);
  assert.equal(r.pending.length, 3);
  r.pending[2].ok();
  await r.settle();
  assert.equal(r.onDisk(), 2);
  assert.equal(r.q.error, null);
  assert.deepEqual(r.status.at(-1), { error: null, failures: 0 });
});

test('a failed earlier write does not fail a later flush: it writes again', async () => {
  const r = rig();
  r.q.enable();
  r.state.v = 1; r.q.request();
  await r.tick(400);
  r.state.v = 2;
  const f = r.q.flush();
  await r.settle();
  r.pending[0].fail(new Error('locked'));
  await r.settle();
  assert.equal(r.pending.length, 2);
  r.pending[1].ok();
  await f;
  assert.equal(r.onDisk(), 2);
});

test('a snapshot that throws is a failed write, not a lost one', async () => {
  const r = rig();
  r.q.enable();
  const orig = r.state;
  let boom = true;
  Object.defineProperty(orig, 'v', { get: () => { if (boom) throw new Error('snapshot'); return 7; }, configurable: true });
  await assert.rejects(r.q.flush(), /snapshot/);
  assert.equal(r.q.dirty, true);
  boom = false;
  const f = r.q.flush();
  await r.settle();
  r.pending[0].ok();
  await f;
  assert.equal(r.onDisk(), 7);
});

test('unload: the newest state is posted at once even with a write on its way, and the late older one does not win', async () => {
  const r = rig();
  r.q.enable();
  r.state.v = 1; r.q.request();
  await r.tick(400);
  assert.equal(r.pending.length, 1);
  r.state.v = 2; r.q.request();
  r.q.sendNow();
  assert.equal(r.pending.length, 2, 'posted synchronously, not after the first write');
  assert.equal(JSON.parse(r.pending[1].json).v, 2);
  assert.ok(r.pending[1].seq > r.pending[0].seq);
  // The unload write lands first, then the older one arrives.
  r.pending[1].ok();
  r.pending[0].ok();
  await r.settle();
  assert.equal(r.onDisk(), 2);
  assert.equal(r.timers().length, 0, 'the pending debounce was cancelled');
});

test('unload always writes: parts of the state change without request() (an ended conversation, usage figures)', async () => {
  const r = rig();
  r.q.enable();
  r.state.v = 5; // changed with no request()
  r.q.sendNow();
  assert.equal(r.pending.length, 1);
  assert.equal(JSON.parse(r.pending[0].json).v, 5);
  r.pending[0].ok();
  await r.settle();
  assert.equal(r.onDisk(), 5);
  assert.equal(r.q.dirty, false);
});

test('an unload that was cancelled and whose write failed is retried', async () => {
  const r = rig();
  r.q.enable();
  r.state.v = 1;
  r.q.sendNow();
  r.pending[0].fail(new Error('locked'));
  await r.settle();
  assert.equal(r.q.dirty, true);
  await r.tick(1000);
  assert.equal(r.pending.length, 2, 'retried after the first backoff step');
  r.pending[1].ok();
  await r.settle();
  assert.equal(r.onDisk(), 1);
});

test('a write that never answers fails after the timeout: flush rejects instead of hanging, and the next write goes out', async () => {
  const r = rig();
  r.q.enable();
  r.state.v = 1;
  const f = r.q.flush();
  await r.settle();
  assert.equal(r.pending.length, 1);
  let rejected: unknown = null;
  f.catch((e) => { rejected = e; });
  await r.tick(20000);
  assert.match(String(rejected), new RegExp(SAVE_TIMEOUT));
  assert.equal(r.q.busy, false);
  r.state.v = 2;
  const g = r.q.flush();
  await r.settle();
  assert.equal(r.pending.length, 2);
  r.pending[1].ok();
  await g;
  assert.equal(r.onDisk(), 2);
  // The stuck one answering late changes nothing (the backend drops the older seq).
  r.pending[0].ok();
  await r.settle();
  assert.equal(r.onDisk(), 2);
});
