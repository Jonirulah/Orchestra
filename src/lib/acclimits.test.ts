import { test } from 'node:test';
import assert from 'node:assert/strict';
import { cleanRemoteQuota, limitState, LIMITS_CAP, MAX_LIMIT_AHEAD_SEC, MAX_QUOTA_AGE_SEC, normalizeLimits } from './acclimits.ts';

const NOW = 1_800_000_000;
const w = (used: number, resetsAt = NOW + 3600) => ({ used, resetsAt });

test('normalizeLimits keeps only known ids, future marks and fresh reports', () => {
  const raw = {
    limitedUntil: { a: NOW + 600, gone: NOW + 600, past: NOW - 1, far: NOW + MAX_LIMIT_AHEAD_SEC + 10, b: 'soon', 'bad id': NOW + 5 },
    remoteQuota: {
      a: { fiveHour: w(40), at: NOW - 60 },
      gone: { fiveHour: w(40), at: NOW - 60 },
      old: { fiveHour: w(40), at: NOW - MAX_QUOTA_AGE_SEC - 1 },
      empty: { at: NOW },
    },
  };
  const out = normalizeLimits(raw, ['a', 'b', 'past', 'far', 'old', 'empty', 'bad id'], NOW);
  assert.deepEqual(out.limitedUntil, { a: NOW + 600 });
  assert.deepEqual(out.remoteQuota, { a: { fiveHour: w(40), at: NOW - 60 } });
});

test('normalizeLimits: older states (no key) and garbage give empty maps', () => {
  for (const raw of [undefined, null, 3, 'x', [], { limitedUntil: [], remoteQuota: 'x' }]) {
    assert.deepEqual(normalizeLimits(raw, ['a'], NOW), { limitedUntil: {}, remoteQuota: {} });
  }
});

test('normalizeLimits caps each map', () => {
  const ids = Array.from({ length: LIMITS_CAP + 20 }, (_, i) => `a${i}`);
  const raw = { limitedUntil: Object.fromEntries(ids.map((id) => [id, NOW + 60])), remoteQuota: Object.fromEntries(ids.map((id) => [id, { fiveHour: w(1), at: NOW }])) };
  const out = normalizeLimits(raw, ids, NOW);
  assert.equal(Object.keys(out.limitedUntil).length, LIMITS_CAP);
  assert.equal(Object.keys(out.remoteQuota).length, LIMITS_CAP);
});

test('cleanRemoteQuota clamps percentages and refuses absurd times', () => {
  assert.deepEqual(cleanRemoteQuota({ fiveHour: { used: 140, resetsAt: NOW + 5.7 }, sevenDay: { used: -3, resetsAt: NOW + 9 }, at: NOW + 0.5 }, NOW),
    { fiveHour: { used: 100, resetsAt: NOW + 5 }, sevenDay: { used: 0, resetsAt: NOW + 9 }, at: NOW });
  assert.equal(cleanRemoteQuota({ fiveHour: w(10), at: NOW + 2 * 86_400 }, NOW), undefined, 'from the future');
  assert.equal(cleanRemoteQuota({ fiveHour: { used: 10, resetsAt: 5 }, at: NOW }, NOW), undefined, 'reset time not plausible');
  // A host can print anything: a window "full until next month" would keep the account limited for good.
  assert.equal(cleanRemoteQuota({ fiveHour: { used: 100, resetsAt: NOW + MAX_LIMIT_AHEAD_SEC + 60 }, at: NOW }, NOW), undefined, 'resets too far after the report');
  assert.ok(cleanRemoteQuota({ sevenDay: { used: 100, resetsAt: NOW + 7 * 86_400 }, at: NOW }, NOW), 'a weekly window is fine');
  assert.equal(cleanRemoteQuota({ fiveHour: { used: Number.NaN, resetsAt: NOW }, at: NOW }, NOW), undefined);
  assert.equal(cleanRemoteQuota({ fiveHour: w(10) }, NOW), undefined, 'no time');
  // Extra keys never survive.
  assert.deepEqual(Object.keys(cleanRemoteQuota({ fiveHour: w(10), at: NOW, token: 'x' }, NOW) ?? {}).sort(), ['at', 'fiveHour']);
});

test('limitState: a notice or a full window marks the account, with when it frees up', () => {
  assert.deepEqual(limitState(undefined, undefined, NOW), { limited: false, freesAt: null });
  assert.deepEqual(limitState({ fiveHour: w(50) }, undefined, NOW), { limited: false, freesAt: null });
  assert.deepEqual(limitState({ fiveHour: w(50) }, NOW + 900, NOW), { limited: true, freesAt: NOW + 900 });
  assert.deepEqual(limitState({ fiveHour: w(100, NOW + 300) }, undefined, NOW), { limited: true, freesAt: NOW + 300 });
  // The latest of the blocking windows: the 5 h one renewing soon does not help while the weekly one is full.
  assert.deepEqual(limitState({ fiveHour: w(100, NOW + 300), sevenDay: w(100, NOW + 90_000) }, undefined, NOW), { limited: true, freesAt: NOW + 90_000 });
  // A mark already past and a window already renewed count as free.
  assert.deepEqual(limitState({ fiveHour: w(100, NOW - 1) }, NOW - 5, NOW), { limited: false, freesAt: null });
});
