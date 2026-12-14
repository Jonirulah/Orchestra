import { test } from 'node:test';
import assert from 'node:assert/strict';
import { addUnresolved, cleanOutcome, endedOk, normalizeUnresolved, pruneHosts, removeUnresolved, UNRESOLVED_MAX, unresolvedOf } from './keptpending.ts';
import type { UnresolvedKept } from './keptpending.ts';

const e = (name: string, at: number, extra: Partial<UnresolvedKept> = {}): UnresolvedKept => ({ hostId: 'h1', dest: 'dev@srv:22', name, title: 'api', at, why: 'failed', ...extra });

test('only ended or absent counts as gone; anything Rust did not say is a failure', () => {
  assert.equal(endedOk('ended'), true);
  assert.equal(endedOk('absent'), true);
  assert.equal(endedOk('failed'), false);
  assert.equal(endedOk('unreachable'), false);
  assert.equal(endedOk(undefined), false);
  assert.equal(cleanOutcome('absent'), 'absent');
  assert.equal(cleanOutcome('unreachable'), 'unreachable');
  for (const v of [true, 'ok', 0, null, undefined, 'ENDED']) assert.equal(cleanOutcome(v), 'failed', String(v));
});

test('normalizeUnresolved: malformed entries go, one per host and session (the newest), oldest first', () => {
  const raw = [
    e('orch-aaaaaaaa', 10), e('orch-bbbbbbbb', 5),
    { ...e('orch-aaaaaaaa', 20), why: 'unreachable' }, // same session: the newer one stays
    { ...e('orch-cccccccc', 1), hostId: 'h2' },
    { ...e('orch-dddddddd', 1), name: 'orch-x' }, // not a tmux name Orchestra makes
    { ...e('orch-eeeeeeee', 1), dest: '' },
    { ...e('orch-ffffffff', 1), at: Number.NaN },
    { ...e('orch-gggggggg', 1), why: 'weird' }, // unknown reason: failed
    null, 'x', 3,
  ];
  const out = normalizeUnresolved(raw);
  assert.deepEqual(out.map((x) => `${x.hostId}/${x.name}/${x.why}`), ['h2/orch-cccccccc/failed', 'h1/orch-gggggggg/failed', 'h1/orch-bbbbbbbb/failed', 'h1/orch-aaaaaaaa/unreachable']);
  assert.deepEqual(normalizeUnresolved({}), []);
  assert.deepEqual(normalizeUnresolved(undefined), []);
});

test('addUnresolved caps the list, dropping the oldest; a bad name adds nothing', () => {
  let l: UnresolvedKept[] = [];
  for (let i = 0; i < UNRESOLVED_MAX + 5; i++) l = addUnresolved(l, e(`orch-${String(i).padStart(8, '0')}`, i + 1));
  assert.equal(l.length, UNRESOLVED_MAX);
  assert.equal(l[0].name, 'orch-00000005');
  assert.equal(addUnresolved([], e('bad', 1)).length, 0);
});

test('remove, per host and pruneHosts', () => {
  const l = [e('orch-aaaaaaaa', 1), e('orch-bbbbbbbb', 2), e('orch-aaaaaaaa', 3, { hostId: 'h2' })];
  assert.deepEqual(removeUnresolved(l, 'h1', 'orch-aaaaaaaa').map((x) => `${x.hostId}/${x.name}`), ['h1/orch-bbbbbbbb', 'h2/orch-aaaaaaaa']);
  assert.deepEqual(unresolvedOf(l, 'h2').map((x) => x.name), ['orch-aaaaaaaa']);
  assert.deepEqual(pruneHosts(l, ['h2']).map((x) => x.hostId), ['h2']);
});
