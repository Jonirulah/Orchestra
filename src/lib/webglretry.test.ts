import { test } from 'node:test';
import assert from 'node:assert/strict';
import { frameOwns, freshRetry, webglLost, webglOk, WEBGL_RETRY_MS, WEBGL_STABLE_MS } from './webglretry.ts';

test('after losing the context there is always a new attempt (it never stays on DOM forever)', () => {
  let s = freshRetry();
  const delays: number[] = [];
  for (let i = 0; i < 12; i++) { const r = webglLost(s, 1000 * i); delays.push(r.delayMs); s = r.state; }
  assert.ok(delays.every((d) => Number.isFinite(d) && d > 0));
  assert.deepEqual(delays.slice(0, 5), [...WEBGL_RETRY_MS]);
  assert.ok(delays.slice(5).every((d) => d === WEBGL_RETRY_MS[WEBGL_RETRY_MS.length - 1]), 'in a streak, the wait stays at the longest');
});

test('waits grow during a streak of losses (it doesn\'t hammer the GPU)', () => {
  let s = freshRetry();
  let prev = 0;
  for (let i = 0; i < WEBGL_RETRY_MS.length; i++) {
    const r = webglLost(webglOk(s, 10 * i), 10 * i + 5);
    assert.ok(r.delayMs > prev);
    prev = r.delayMs; s = r.state;
  }
});

test('after a stable stretch with WebGL, the next loss goes back to the short wait', () => {
  let s = freshRetry();
  for (let i = 0; i < 4; i++) s = webglLost(s, i).state;
  s = webglOk(s, 100);
  assert.equal(webglLost(s, 100 + WEBGL_STABLE_MS - 1).delayMs, WEBGL_RETRY_MS[4], 'without a stable stretch the streak continues');
  assert.equal(webglLost(s, 100 + WEBGL_STABLE_MS).delayMs, WEBGL_RETRY_MS[0]);
});

test('a mount frame that runs after the terminal was unmounted (or replaced) takes no WebGL context', () => {
  const e = { mounted: true };
  assert.equal(frameOwns(e, e), true, 'still mounted and still the pane\'s entry: it may take one');
  // mount() then unmount() before the frame: the terminal sits in the stash.
  assert.equal(frameOwns({ mounted: false }, undefined), false);
  const stashed = { mounted: false };
  assert.equal(frameOwns(stashed, stashed), false, 'an unmounted terminal never reacquires WebGL');
  // disposed and created again under the same id: the old entry's frame must not act for the new one.
  assert.equal(frameOwns(e, { mounted: true }), false);
  assert.equal(frameOwns(e, undefined), false, 'disposed: no entry any more');
});
