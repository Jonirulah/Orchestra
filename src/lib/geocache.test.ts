import { test } from 'node:test';
import assert from 'node:assert/strict';
import { GeoCache, RECHECK_MS } from './geocache.ts';
import { TTL_OK_MS, type GeoResult, type GeoWant } from './geoflag.ts';

/** A backend whose answers are released by hand, a clock and a timer that only move when told. */
function rig(answer: (name: string) => Partial<GeoResult> = (n) => ({ ip: '8.8.8.8', country: 'US' })) {
  const calls: string[][] = [];
  const pending: (() => void)[] = [];
  let now = 1_000_000;
  let timers = 0;
  let tick: (() => void) | null = null;
  let changed = 0;
  const cache = new GeoCache({
    lookup: (names) => {
      calls.push(names);
      return new Promise((resolve) => pending.push(() => resolve(names.map((name) => ({
        name, ip: null, country: null, asn: null, org: null, error: null, ...answer(name),
      })))));
    },
    now: () => now,
    every: (fn, ms) => {
      assert.equal(ms, RECHECK_MS);
      timers++;
      tick = fn;
      return () => { timers--; tick = null; };
    },
    changed: () => { changed++; },
  });
  /** Lets the pending call answer and the run go on to its next step. */
  const release = async () => {
    const p = pending.shift();
    assert.ok(p, 'a lookup is pending');
    p();
    for (let i = 0; i < 5; i++) await Promise.resolve();
  };
  return {
    cache, calls, pending, release,
    get timers() { return timers; },
    get changed() { return changed; },
    advance(ms: number) { now += ms; },
    fire() { tick?.(); },
  };
}

const W = (...names: (string | null)[]): GeoWant[] => names.map((name) => ({ name, rev: 'r' }));
const many = (n: number, p = 'h') => Array.from({ length: n }, (_, i) => `${p}${i}`);

test('want([]) during a run: the batch in flight finishes, no further batch is asked for, the timer stops', async () => {
  const r = rig();
  r.cache.want(W(...many(130)));
  assert.equal(r.calls.length, 1, 'one batch at a time');
  assert.equal(r.timers, 1);
  r.cache.want([]); // setting off / sidebar unmounted
  assert.equal(r.timers, 0, 'periodic re-check stopped');
  await r.release();
  assert.equal(r.calls.length, 1, 'the other 66 names are not looked up');
  assert.equal(r.pending.length, 0);
  assert.equal(r.cache.busy, false);
  r.fire();
  r.advance(RECHECK_MS);
  assert.equal(r.calls.length, 1);
  // The answer that was already on its way is kept.
  assert.equal(r.cache.get('h0')?.ip, '8.8.8.8');
});

test('the wanted set changes mid-run: the next batch comes from the new set only', async () => {
  const r = rig();
  r.cache.want(W(...many(130, 'a')));
  r.cache.want(W('b1', 'b2'));
  await r.release();
  assert.deepEqual(r.calls[1], ['b1', 'b2']);
  await r.release();
  assert.equal(r.calls.length, 2);
});

test('the periodic re-check only asks for due names, and starts again after want(names)', async () => {
  const r = rig();
  r.cache.want(W('x'));
  await r.release();
  r.advance(RECHECK_MS);
  r.fire();
  assert.equal(r.calls.length, 1, 'fresh');
  r.advance(TTL_OK_MS);
  r.fire();
  assert.equal(r.calls.length, 2, 'a day later');
  await r.release();
  r.cache.want([]);
  r.cache.want(W('x'));
  assert.equal(r.timers, 1, 'one timer, not one per want()');
  assert.equal(r.calls.length, 2);
});

test('any host name is a key: constructor, __proto__, toString, hasOwnProperty', async () => {
  const names = ['constructor', '__proto__', 'tostring', 'hasownproperty', 'valueof'];
  const r = rig();
  r.cache.want(W(...names));
  assert.deepEqual(r.calls[0], names);
  await r.release();
  for (const n of names) assert.equal(r.cache.get(n)?.country, 'US', n);
  assert.equal(r.cache.get('nothing'), undefined);
});

test('a failed refresh keeps the flag; a name that fails backs off; editing it retries at once', async () => {
  let fail = false;
  const r = rig(() => (fail ? { error: 'unresolved' } : { ip: '8.8.8.8', country: 'US' }));
  r.cache.want([{ name: 'srv.example', rev: 'v1' }]);
  await r.release();
  fail = true;
  r.advance(TTL_OK_MS);
  r.fire();
  await r.release();
  assert.equal(r.cache.get('srv.example')?.country, 'US', 'still shown after a failed refresh');
  r.advance(15 * 60_000 - 1);
  r.fire();
  assert.equal(r.calls.length, 2, 'not before 15 min');
  r.advance(1);
  r.fire();
  assert.equal(r.calls.length, 3);
  await r.release();
  r.advance(30 * 60_000);
  r.fire();
  assert.equal(r.calls.length, 3, 'second failure: an hour');
  // Same host, same rev (re-render, remount): no retry.
  r.cache.want([]);
  r.cache.want([{ name: 'srv.example', rev: 'v1' }]);
  assert.equal(r.calls.length, 3);
  // The host was edited: retried now.
  fail = false;
  const before = r.changed;
  r.cache.want([{ name: 'srv.example', rev: 'v2' }]);
  assert.equal(r.calls.length, 4);
  assert.ok(r.changed > before);
  await r.release();
  assert.equal(r.cache.get('srv.example')?.fails, undefined);
});

test('a backend error marks the batch failed without throwing, and nulls are never looked up', async () => {
  const r = rig();
  r.cache.want(W(null, null));
  assert.equal(r.calls.length, 0);
  assert.equal(r.timers, 0, 'nothing to look up: no timer');
  const c = new GeoCache({
    lookup: () => Promise.reject(new Error('ipc')),
    now: () => 0,
    every: () => () => {},
    changed: () => {},
  });
  c.want(W('a'));
  for (let i = 0; i < 5; i++) await Promise.resolve();
  assert.equal(c.get('a')?.failed, true);
  assert.equal(c.get('a')?.fails, 1);
});
