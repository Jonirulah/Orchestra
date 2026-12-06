import test from 'node:test';
import assert from 'node:assert/strict';
import { tokK, tokSummary } from './tokfmt.ts';

test('tokK abbreviates with k, M and B', () => {
  assert.equal(tokK(42), '42');
  assert.equal(tokK(999), '999');
  assert.equal(tokK(1000), '1k');
  assert.equal(tokK(289_400), '289k');
  assert.equal(tokK(1_500_000), '1.5M');
  assert.equal(tokK(2_300_000_000), '2.3B');
});

test('tokK doesn\'t blow up with odd data', () => {
  assert.equal(tokK(NaN), '0');
  assert.equal(tokK(-5), '0');
  assert.equal(tokK(Infinity), '0');
});

test('tokSummary: context, new input and output; empty without data', () => {
  assert.equal(tokSummary(289_000, 4_700_000, 1_500_000), '289k · ↑4.7M ↓1.5M');
  assert.equal(tokSummary(0, 0, 0), '');
  assert.equal(tokSummary(61_000, 0, 789), '61k · ↑0 ↓789');
  assert.equal(tokSummary(0, 10, 0), '↑10 ↓0');
});
