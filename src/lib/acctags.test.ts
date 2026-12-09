import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  addTag, chooseForTag, cleanTagName, freesAt, markUsed, moveInQueue, normalizeTags, pruneTags, removeTag, renameTag, setMember,
  setTagPolicy, setTagRotate, shiftMember, tagAfterSwitch, tagRotates, TAG_LIMITS,
} from './acctags.ts';
import type { AccountTag, TagPolicy } from './acctags.ts';
import type { Candidate, Quota } from './policy.ts';
import type { Account } from './model.ts';

const NOW = 1_000_000;
const acc = (id: string, provider = 'claude'): Account => ({ id, name: id.toUpperCase(), dir: `C:/${id}`, isDefault: false, color: '#fff', provider });
const cand = (id: string, quota?: Quota, loggedIn = true, provider = 'claude'): Candidate => ({ acc: acc(id, provider), loggedIn, quota });
const q = (u5: number, r5 = NOW + 3600, u7 = 10, r7 = NOW + 5 * 86400): Quota => ({
  fiveHour: { used: u5, resetsAt: r5 }, sevenDay: { used: u7, resetsAt: r7 },
});
const tag = (policy: TagPolicy, accounts: string[], last?: string): AccountTag => ({ id: 't1', name: 'Work', accounts, policy, ...(last ? { last } : {}) });
const pickId = (tg: AccountTag, cs: Candidate[], opts = {}) => chooseForTag(tg, cs, NOW, opts)?.acc.id;

// ---------- chooseForTag ----------

test('only members of the tag, signed in and Claude, are ever chosen', () => {
  const cs = [cand('a'), cand('out'), cand('b', undefined, false), cand('cx', undefined, true, 'codex')];
  for (const p of ['most-free', 'in-order', 'round-robin', 'reset-soonest'] as const) {
    assert.equal(pickId(tag(p, ['cx', 'b', 'a']), cs), 'a', p);
    assert.equal(chooseForTag(tag(p, ['cx', 'b']), cs, NOW), null, `${p}: no usable member -> null`);
    assert.equal(chooseForTag(tag(p, ['ghost']), cs, NOW), null, `${p}: unknown id -> null`);
  }
});

test('exclude is honoured, also when it would be the best one, and can empty the pool', () => {
  const cs = [cand('a', q(5)), cand('b', q(50)), cand('c', q(70))];
  assert.equal(pickId(tag('most-free', ['a', 'b', 'c']), cs), 'a');
  assert.equal(pickId(tag('most-free', ['a', 'b', 'c']), cs, { exclude: ['a'] }), 'b');
  assert.equal(pickId(tag('in-order', ['a', 'b', 'c']), cs, { exclude: ['a', 'b'] }), 'c');
  assert.equal(chooseForTag(tag('in-order', ['a', 'b']), cs, NOW, { exclude: ['a', 'b'] }), null);
  // Excluded even when every member is exhausted (the rotation must not go back to the one that just hit its limit).
  const ex = [cand('a', q(100, NOW + 60)), cand('b', q(100, NOW + 9000))];
  assert.equal(pickId(tag('most-free', ['a', 'b']), ex, { exclude: ['a'] }), 'b');
});

test('in-order: first free one of the queue, the queue order and not the list order', () => {
  const cs = [cand('a', q(10)), cand('b', q(80)), cand('c', q(100))];
  assert.equal(pickId(tag('in-order', ['c', 'b', 'a']), cs), 'b'); // c exhausted
  assert.equal(pickId(tag('in-order', ['a', 'b']), cs, {}), 'a');
  assert.match(chooseForTag(tag('in-order', ['b']), cs, NOW)!.reason, /first free in the queue/);
});

test('round-robin: next free one after the last used, wrapping, skipping exhausted', () => {
  const cs = [cand('a'), cand('b'), cand('c', q(100)), cand('d')];
  const tg = tag('round-robin', ['a', 'b', 'c', 'd']);
  assert.equal(pickId(tg, cs), 'a');                         // no last: queue head
  assert.equal(pickId({ ...tg, last: 'a' }, cs), 'b');
  assert.equal(pickId({ ...tg, last: 'b' }, cs), 'd');       // c exhausted
  assert.equal(pickId({ ...tg, last: 'd' }, cs), 'a');       // wraps
  assert.equal(pickId({ ...tg, last: 'a' }, cs, { after: 'b' }), 'd'); // `after` wins over `last`
});

test('most-free: lowest rounded usage; no data counts as 0 % so a new member is used', () => {
  const cs = [cand('a', q(40)), cand('b', q(20, NOW + 100, 90)), cand('new')];
  assert.equal(pickId(tag('most-free', ['a', 'b', 'new']), cs), 'new');
  assert.equal(pickId(tag('most-free', ['a', 'b']), cs), 'a'); // b's bottleneck is the weekly 90 %
  assert.match(chooseForTag(tag('most-free', ['a', 'b']), cs, NOW)!.reason, /most free \(40 % used\)/);
});

test('ties rotate through the queue after the last used (a burst of opens spreads out)', () => {
  const cs = [cand('a', q(30.2)), cand('b', q(29.8)), cand('c', q(30))];
  const tg = tag('most-free', ['a', 'b', 'c']);
  assert.equal(pickId(tg, cs), 'a');                 // all 30 % once rounded: queue head
  assert.equal(pickId({ ...tg, last: 'a' }, cs), 'b');
  assert.equal(pickId({ ...tg, last: 'b' }, cs), 'c');
  assert.equal(pickId({ ...tg, last: 'c' }, cs), 'a');
});

test('reset-soonest: renews first; no data goes last; ties by queue', () => {
  const cs = [cand('a', q(30, NOW + 7200)), cand('b', q(30, NOW + 600)), cand('c')];
  assert.equal(pickId(tag('reset-soonest', ['c', 'a', 'b']), cs), 'b');
  assert.equal(pickId(tag('reset-soonest', ['c', 'a']), cs), 'a');
});

test('no member with quota data: most-free and reset-soonest fall back to round-robin', () => {
  const cs = [cand('a'), cand('b')];
  for (const p of ['most-free', 'reset-soonest'] as const) {
    const r = chooseForTag(tag(p, ['a', 'b'], 'a'), cs, NOW)!;
    assert.equal(r.acc.id, 'b', p);
    assert.match(r.reason, /no quota data/);
    assert.equal(r.exhausted, false);
  }
});

test('all exhausted: the one that frees up first, flagged', () => {
  const cs = [cand('a', q(100, NOW + 5000)), cand('b', q(100, NOW + 900))];
  const r = chooseForTag(tag('in-order', ['a', 'b']), cs, NOW)!;
  assert.equal(r.acc.id, 'b');
  assert.equal(r.exhausted, true);
  assert.match(r.reason, /all exhausted/);
});

// ---------- validation ----------

test('normalizeTags: hostile and broken input', () => {
  assert.deepEqual(normalizeTags('nope'), []);
  assert.deepEqual(normalizeTags(null), []);
  const raw = [
    { id: 'tag-1', name: '  Work\u0000\u202e ', accounts: ['a', 'a', '-x', 'b c', 42, 'b'], policy: 'in-order', last: 'b' },
    { id: 'tag-1', name: 'work', accounts: [] },            // duplicate name (case-insensitive): dropped
    { id: 'tag-1', name: 'Other', policy: 'evil' },          // duplicate id: new one; unknown policy: default
    { name: '   ' }, 7, null, [], JSON.parse('{"__proto__": {"name": "x"}}'),
  ];
  const out = normalizeTags(raw);
  assert.equal(out.length, 2);
  assert.deepEqual(out[0], { id: 'tag-1', name: 'Work', accounts: ['a', 'b'], policy: 'in-order', last: 'b' });
  assert.equal(out[1].name, 'Other');
  assert.notEqual(out[1].id, 'tag-1');
  assert.equal(out[1].policy, 'most-free');
  assert.deepEqual(out[1].accounts, []);
  assert.equal(normalizeTags(raw, { keepLast: false })[0].last, undefined);
});

test('normalizeTags caps tags, names and members', () => {
  const many = Array.from({ length: TAG_LIMITS.tags + 5 }, (_, i) => ({ name: `t${i}`, accounts: Array.from({ length: 300 }, (_, j) => `a${j}`) }));
  const out = normalizeTags(many);
  assert.equal(out.length, TAG_LIMITS.tags);
  assert.equal(out[0].accounts.length, TAG_LIMITS.members);
  assert.equal(cleanTagName('x'.repeat(500)).length, TAG_LIMITS.name);
});

test('pruneTags keeps existing Claude accounts only and clears a dangling last', () => {
  const accounts = [acc('a'), acc('b'), acc('cx', 'codex')];
  const tags: AccountTag[] = [{ id: 't', name: 'T', accounts: ['gone', 'cx', 'b', 'a'], policy: 'round-robin', last: 'gone' }];
  const out = pruneTags(tags, accounts, []);
  assert.deepEqual(out[0].accounts, ['b', 'a']);
  assert.equal(out[0].last, undefined);
  assert.deepEqual(tags[0].accounts, ['gone', 'cx', 'b', 'a'], 'input untouched');
  assert.equal(pruneTags([{ ...tags[0], last: 'a' }], accounts, [])[0].last, 'a');
});

// ---------- editing ----------

test('add, rename and remove tags: names unique and clean', () => {
  let r = addTag([], '  ');
  assert.deepEqual(r, { ok: false, error: 'empty' });
  r = addTag([], 'Work', ['a', 'a', '-bad']);
  assert.ok(r.ok);
  if (!r.ok) return;
  assert.deepEqual(r.tags[0].accounts, ['a']);
  assert.equal(r.tags[0].policy, 'most-free');
  assert.deepEqual(addTag(r.tags, 'WORK'), { ok: false, error: 'duplicate' });
  const r2 = addTag(r.tags, 'Home');
  assert.ok(r2.ok);
  if (!r2.ok) return;
  assert.deepEqual(renameTag(r2.tags, r2.id, 'work'), { ok: false, error: 'duplicate' });
  assert.deepEqual(renameTag(r2.tags, 'nope', 'X'), { ok: false, error: 'missing' });
  const rn = renameTag(r2.tags, r2.id, 'Personal');
  assert.ok(rn.ok && rn.tags[1].name === 'Personal');
  assert.deepEqual(removeTag(r2.tags, r.id).map((x) => x.name), ['Home']);
  const full = normalizeTags(Array.from({ length: TAG_LIMITS.tags }, (_, i) => ({ name: `t${i}` })));
  assert.deepEqual(addTag(full, 'one more'), { ok: false, error: 'tooMany' });
});

test('members: added at the end of the queue, removed with their last, reordered per tag', () => {
  let tags: AccountTag[] = [tag('round-robin', ['a', 'b'], 'b'), { id: 't2', name: 'Other', accounts: ['b', 'a'], policy: 'in-order' }];
  tags = setMember(tags, 't1', 'c', true);
  assert.deepEqual(tags[0].accounts, ['a', 'b', 'c']);
  tags = setMember(tags, 't1', 'b', false);
  assert.deepEqual(tags[0].accounts, ['a', 'c']);
  assert.equal(tags[0].last, undefined);
  tags = shiftMember(tags, 't1', 'c', -1);
  assert.deepEqual(tags[0].accounts, ['c', 'a']);
  assert.deepEqual(tags[1].accounts, ['b', 'a'], 'each tag keeps its own queue');
  tags = shiftMember(tags, 't1', 'c', -1);
  assert.deepEqual(tags[0].accounts, ['c', 'a'], 'clamped at the top');
  assert.deepEqual(moveInQueue(['a', 'b', 'c'], 'a', 99), ['b', 'c', 'a']);
  assert.deepEqual(moveInQueue(['a', 'b'], 'zz', 0), ['a', 'b']);
  tags = markUsed(tags, 't1', 'a');
  assert.equal(tags[0].last, 'a');
  assert.equal(markUsed(tags, 't1', 'b')[0].last, 'a', 'a non-member is never recorded');
  assert.equal(setTagPolicy(tags, 't1', 'reset-soonest')[0].policy, 'reset-soonest');
  assert.equal(setTagPolicy(tags, 't1', 'manual' as TagPolicy)[0].policy, 'round-robin', 'manual is not a tag policy');
});

// ---------- review follow-ups: rotation shapes and edge cases ----------

test('`after` that is no longer in the queue falls back to `last`, then to the queue head', () => {
  const cs = [cand('a'), cand('b'), cand('c')];
  const tg = tag('round-robin', ['a', 'b', 'c'], 'b');
  assert.equal(pickId(tg, cs, { after: 'gone' }), 'c');
  assert.equal(pickId({ ...tg, last: 'gone' }, cs, { after: 'gone' }), 'a');
});

test('round-robin counts from `last` even when `last` itself is exhausted, signed out or excluded', () => {
  const tg = tag('round-robin', ['a', 'b', 'c'], 'b');
  assert.equal(pickId(tg, [cand('a'), cand('b', q(100)), cand('c')]), 'c');
  assert.equal(pickId(tg, [cand('a'), cand('b', undefined, false), cand('c')]), 'c');
  assert.equal(pickId(tg, [cand('a'), cand('b'), cand('c')], { exclude: ['b'] }), 'c');
});

test('rotation shape { exclude: [x], after: x }: never x, and ties continue after x', () => {
  const cs = [cand('a', q(20)), cand('b', q(20)), cand('c', q(20))];
  for (const p of ['most-free', 'reset-soonest', 'round-robin', 'in-order'] as const) {
    const r = pickId(tag(p, ['a', 'b', 'c'], 'a'), cs, { exclude: ['b'], after: 'b' });
    assert.notEqual(r, 'b', p);
    if (p !== 'in-order') assert.equal(r, 'c', `${p}: the next one after b`);
  }
});

test('reset-soonest: an exact tie goes to the queue order', () => {
  const cs = [cand('a', q(30, NOW + 600)), cand('b', q(30, NOW + 600))];
  assert.equal(pickId(tag('reset-soonest', ['b', 'a']), cs), 'b');
  assert.equal(pickId(tag('reset-soonest', ['a', 'b']), cs), 'a');
});

test('all exhausted: decided by when the blocking window frees up, not by the earliest reset of any window', () => {
  // a: weekly at 100 % for 5 days, its 5 h window resets in 10 min (that doesn't free it). b: 5 h at 100 % for 1 h.
  const a = cand('a', q(50, NOW + 600, 100, NOW + 5 * 86400));
  const b = cand('b', q(100, NOW + 3600));
  assert.equal(freesAt(a.quota, NOW), NOW + 5 * 86400);
  assert.equal(freesAt(b.quota, NOW), NOW + 3600);
  assert.equal(freesAt(q(10), NOW), NOW);
  const r = chooseForTag(tag('most-free', ['a', 'b']), [a, b], NOW)!;
  assert.equal(r.acc.id, 'b');
  assert.equal(r.exhausted, true);
  // Same moment: the queue decides.
  const c = cand('c', q(100, NOW + 3600));
  assert.equal(pickId(tag('in-order', ['c', 'b']), [b, c]), 'c');
});

test('duplicate ids in an unnormalized queue do not break the choice', () => {
  const cs = [cand('a'), cand('b')];
  assert.equal(pickId(tag('round-robin', ['a', 'a', 'b'], 'a'), cs), 'b');
  assert.equal(pickId(tag('in-order', ['b', 'b', 'a']), cs), 'b');
});

// ---------- rotation switch, switching by hand, token-only members ----------

test('the tag rotation switch: absent = on; only `false` is kept; both switches must be on', () => {
  const [a, b] = normalizeTags([{ id: 't1', name: 'A', accounts: [], policy: 'in-order', rotate: false }, { id: 't2', name: 'B', accounts: [], policy: 'in-order', rotate: 'no' }]);
  assert.equal(a.rotate, false);
  assert.ok(!('rotate' in b), 'garbage = on');
  const off = setTagRotate([a, b], 't2', false);
  assert.equal(off[1].rotate, false);
  assert.ok(!('rotate' in setTagRotate(off, 't2', true)[1]));
  assert.equal(tagRotates({}, true), true);
  assert.equal(tagRotates({ rotate: false }, true), false, 'the tag off');
  assert.equal(tagRotates({}, false), false, 'the global switch is the master switch');
});

test('tagAfterSwitch: a member keeps the tag; an account outside it (or no tag) drops it', () => {
  const tags: AccountTag[] = [{ id: 't1', name: 'T', accounts: ['a', 'b'], policy: 'in-order' }];
  assert.equal(tagAfterSwitch(tags, 't1', 'b'), 't1');
  assert.equal(tagAfterSwitch(tags, 't1', 'c'), undefined);
  assert.equal(tagAfterSwitch(tags, 'gone', 'a'), undefined);
  assert.equal(tagAfterSwitch(tags, undefined, 'a'), undefined);
});

test('chooseForTag never picks a member that is not a candidate, whatever the policy (how the store keeps token-only members out of a local launch)', () => {
  // The tag lists a token-only account first; a local launch passes only folder accounts as candidates.
  for (const p of ['most-free', 'in-order', 'round-robin', 'reset-soonest'] as const) {
    const tg: AccountTag = { id: 't', name: 'T', accounts: ['s1', 'a', 'b'], policy: p, last: 'b' };
    for (let i = 0; i < 4; i++) assert.notEqual(pickId(tg, [cand('a'), cand('b')], { after: ['a', 'b', 's1', undefined][i] }), 's1', p);
  }
  // A remote launch passes token holders of either kind, typed as such: the token-only one can be picked there.
  const s1 = { id: 's1', name: 'S1', provider: 'claude', sshOnly: true as const, color: '#fff' };
  const pick = chooseForTag({ id: 't', name: 'T', accounts: ['s1', 'a'], policy: 'in-order' }, [{ acc: s1, loggedIn: true }, { acc: acc('a'), loggedIn: true }], NOW);
  assert.equal(pick?.acc.id, 's1');
});
