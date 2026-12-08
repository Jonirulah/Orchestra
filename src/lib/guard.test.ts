import { test } from 'node:test';
import assert from 'node:assert/strict';
import { fmtDuration, receiptWarnings, receiptLevel, moreCount, fmtWhen, warningKey, WARNING_CODES, DEMO_RECEIPT, demoGuardState, type Receipt } from './guard.ts';
import en from './locales/en/guard.ts';
import es from './locales/es/guard.ts';

const base: Receipt = { ...DEMO_RECEIPT, warnings: [], dirtyAfterTest: [], dirtyCount: 0, failedUnretried: [], failedCount: 0 };

test('durations are short and never negative', () => {
  assert.equal(fmtDuration(12), '12s');
  assert.equal(fmtDuration(252), '4m12s');
  assert.equal(fmtDuration(3725), '1h02m');
  assert.equal(fmtDuration(null), '');
  assert.equal(fmtDuration(-4), '');
  assert.equal(fmtDuration(Number.NaN), '');
});

test('warnings are shown in a fixed order and unknown codes are dropped', () => {
  const r = { ...base, warnings: ['outside-writes', '<img src=x>', 'cut', 'dirty-after-test'] };
  assert.deepEqual(receiptWarnings(r), ['cut', 'dirty-after-test', 'outside-writes']);
  assert.deepEqual(receiptWarnings(null), []);
});

test('a receipt is only "ok" with a passing run and nothing flagged', () => {
  assert.equal(receiptLevel(base), 'ok');
  assert.equal(receiptLevel({ ...base, warnings: ['dirty-after-test'] }), 'bad');
  assert.equal(receiptLevel({ ...base, runsPassed: 0 }), 'none', 'no recognised passing run is not a pass');
  assert.equal(receiptLevel({ ...base, ended: 'running' }), 'none');
  assert.equal(receiptLevel(null), 'none');
  assert.equal(receiptLevel(DEMO_RECEIPT), 'bad');
});

test('every warning code has its text in both languages', () => {
  for (const c of WARNING_CODES) {
    const key = `guard.receipt.w.${warningKey(c)}`;
    assert.ok((en as Record<string, string>)[key], `en ${key}`);
    assert.ok((es as Record<string, string>)[key], `es ${key}`);
  }
  assert.equal(warningKey('dirty-after-test'), 'dirtyAfterTest');
});

test('helpers', () => {
  assert.equal(moreCount(3, 5), 2);
  assert.equal(moreCount(3, 2), 0);
  assert.equal(fmtWhen(''), '');
  assert.equal(fmtWhen('not a date'), '');
  assert.match(fmtWhen('2026-12-08T03:12:44.000Z'), /^2026-12-0[78] \d\d:\d\d$/);
  const g = demoGuardState();
  assert.ok(g.rules.length >= 2 && g.rules.some((r) => !r.enabled));
});

test('a green that proves nothing, test erosion and risky edits are flagged, not dropped', () => {
  for (const c of ['zero-tests', 'no-test-evidence', 'output-truncated', 'test-erosion', 'risky-unvalidated'] as const) {
    assert.ok(WARNING_CODES.includes(c), c);
    assert.equal(receiptLevel({ ...base, warnings: [c] }), 'bad', `${c} alone must not read as a clean receipt`);
  }
  const r = { ...base, warnings: ['dirty-after-test', 'test-erosion', 'risky-unvalidated', 'zero-tests', 'cut'] };
  assert.deepEqual(receiptWarnings(r), ['cut', 'zero-tests', 'risky-unvalidated', 'test-erosion', 'dirty-after-test']);
  assert.equal(warningKey('no-test-evidence'), 'noTestEvidence');
  assert.equal(warningKey('output-truncated'), 'outputTruncated');
  assert.equal(warningKey('risky-unvalidated'), 'riskyUnvalidated');
});
