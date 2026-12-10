import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  ARM_SETTLE_MS, DEFAULT_LIMIT_MS, PENDING_MAX_MS, freesAt, IDLE_SCANS_TO_DISARM, LIMIT_COOLDOWN_MS, findUsageLimitLine, limitUntilSec, freshWatch, isLimitLine, limitLines, limitUntil, nextAccountInTag, nextAccountOnLimit,
  parseResetTime, pruneLimited, watchLaunch, watchScan, watchSubmit, withLimitNotice,
} from './autorotate.ts';
import type { LimitWatch } from './autorotate.ts';
import type { Candidate, Quota } from './policy.ts';
import type { Account } from './model.ts';
import { en } from './locales/en/index.ts';
import { es } from './locales/es/index.ts';

// ---------- detector ----------

test('matches the notices Claude Code prints, with box glyphs', () => {
  assert.equal(findUsageLimitLine(['│ > hello', '  ⎿ 5-hour limit reached ∙ resets 3pm  ']), '⎿ 5-hour limit reached ∙ resets 3pm');
  assert.ok(isLimitLine("■ You've hit your limit · resets 3pm (Europe/Madrid)"));
  assert.ok(isLimitLine('You’ve hit your usage limit'));
  assert.ok(isLimitLine('Claude usage limit reached. Your limit will reset at 5pm'));
  assert.ok(isLimitLine('Claude AI usage limit reached|1767225600'));
  assert.ok(isLimitLine('Weekly limit reached ∙ resets Oct 20, 3pm'));
  assert.ok(isLimitLine('● Opus weekly limit reached'));
});

test('prose about limits, a prompt line and long lines are not notices', () => {
  assert.equal(isLimitLine('the usage limit reached by users is a known issue'), false);
  assert.equal(isLimitLine("> You've hit your limit"), false); // what the user typed, echoed after the prompt glyph
  assert.equal(isLimitLine("I think you've hit your limit"), false);
  assert.equal(isLimitLine(`5-hour limit reached ${'x'.repeat(240)}`), false);
  assert.equal(isLimitLine(''), false);
  assert.equal(findUsageLimitLine(['nothing', 'here']), null);
});

test('limitLines counts every notice and findUsageLimitLine takes the last one', () => {
  const lines = ['5-hour limit reached ∙ resets 3pm', 'text', "You've hit your limit · resets 5pm"];
  assert.equal(limitLines(lines).length, 2);
  assert.equal(findUsageLimitLine(lines), "You've hit your limit · resets 5pm");
});

const now = new Date(2026, 9, 30, 12, 0, 0);

test('parseResetTime reads relative, absolute and epoch times', () => {
  assert.equal(parseResetTime('try again in 2 hours 5 minutes', now)?.getTime(), now.getTime() + 125 * 60_000);
  assert.equal(parseResetTime('resets 3pm', now)?.getHours(), 15);
  assert.equal(parseResetTime('resets at 3:30 pm', now)?.getMinutes(), 30);
  assert.equal(parseResetTime('resets 9am', now)?.getDate(), 31); // already past today: tomorrow
  assert.equal(parseResetTime('resets 12am', now)?.getHours(), 0);
  const epoch = Math.floor(now.getTime() / 1000) + 3600;
  assert.equal(parseResetTime(`Claude AI usage limit reached|${epoch}`, now)?.getTime(), epoch * 1000);
});

test('parseResetTime refuses what is not a time', () => {
  assert.equal(parseResetTime('resets Oct 20', now), null);
  assert.equal(parseResetTime('resets 7', now), null); // a bare number
  assert.equal(parseResetTime('resets 25:00', now), null);
  assert.equal(parseResetTime('limit reached in Europe', now), null);
  const past = Math.floor(now.getTime() / 1000) - 60;
  assert.equal(parseResetTime(`usage limit reached|${past}`, now), null);
  const far = Math.floor(now.getTime() / 1000) + 30 * 86400;
  assert.equal(parseResetTime(`usage limit reached|${far}`, now), null);
  assert.equal(limitUntil('no time here', now).getTime(), now.getTime() + DEFAULT_LIMIT_MS);
});

test('limitUntilSec: the time in the notice, else the 7-day window for a weekly notice, else 5 h', () => {
  const nowSec = now.getTime() / 1000;
  assert.equal(limitUntilSec('try again in 1 hour', nowSec + 86400, now), nowSec + 3600);
  assert.equal(limitUntilSec('Weekly limit reached ∙ resets Oct 20, 3pm', nowSec + 3 * 86400, now), nowSec + 3 * 86400);
  assert.equal(limitUntilSec('Weekly limit reached ∙ resets Oct 20, 3pm', nowSec - 10, now), nowSec + DEFAULT_LIMIT_MS / 1000);
  assert.equal(limitUntilSec('5-hour limit reached', nowSec + 3 * 86400, now), nowSec + DEFAULT_LIMIT_MS / 1000);
});

test("Orchestra's own notices can never be read as a limit notice (they are written into the same terminal)", () => {
  // A banner that matched would switch the NEXT account too, once its user sends a prompt.
  // Account names are the user's: the worst ones are names that ARE a notice.
  for (const evil of ["You've hit your limit", '5-hour limit reached', 'Claude usage limit reached', '● Weekly limit reached']) {
    const vars: Record<string, string> = { from: evil, to: evil, name: evil, soonest: evil, time: 'Tue 15:00', wait: '3h', error: evil };
    for (const dict of [en, es] as Record<string, string>[]) {
      for (const [key, text] of Object.entries(dict)) {
        if (!key.startsWith('store.autoRotate.')) continue;
        const filled = text.replace(/\{(\w+)\}/g, (_m, v: string) => vars[v] ?? v);
        assert.equal(isLimitLine(filled), false, `${key}: ${filled}`);
      }
    }
  }
  assert.ok(Object.keys(en).some((k) => k.startsWith('store.autoRotate.')), 'the notices exist');
});

// ---------- choice ----------

const NOW = 1_000_000;
const acc = (id: string): Account => ({ id, name: id.toUpperCase(), dir: `C:/${id}`, isDefault: false, color: '#fff', provider: 'claude' });
const cand = (id: string, quota?: Quota, loggedIn = true): Candidate => ({ acc: acc(id), loggedIn, quota });
const q = (u5: number, r5: number): Quota => ({ fiveHour: { used: u5, resetsAt: r5 }, sevenDay: { used: 10, resetsAt: NOW + 5 * 86400 } });

test('the exhausted account is never chosen, even without quota data or a recorded time', () => {
  const cs = [cand('a'), cand('b')];
  for (const policy of ['manual', 'round-robin', 'reset-soonest', 'most-free'] as const) {
    const r = nextAccountOnLimit(policy, cs, 'a', {}, NOW);
    assert.equal(r.kind, 'switch', policy);
    assert.equal(r.kind === 'switch' && r.acc.id, 'b', policy);
  }
});

test('manual counts as round-robin starting after the exhausted account', () => {
  const cs = [cand('a'), cand('b'), cand('c')];
  const r = nextAccountOnLimit('manual', cs, 'b', {}, NOW);
  assert.equal(r.kind === 'switch' && r.acc.id, 'c');
});

test('accounts whose notice was seen earlier are skipped: A -> B -> C, never back to A', () => {
  const cs = [cand('a'), cand('b'), cand('c')];
  const limited = { a: NOW + 3600 };
  const r = nextAccountOnLimit('round-robin', cs, 'b', limited, NOW);
  assert.equal(r.kind === 'switch' && r.acc.id, 'c');
  // A notice whose time already passed no longer counts.
  const r2 = nextAccountOnLimit('round-robin', cs, 'b', { a: NOW - 1, c: NOW + 60 }, NOW);
  assert.equal(r2.kind === 'switch' && r2.acc.id, 'a');
});

test('quota data counts too, and accounts without a session are skipped', () => {
  const cs = [cand('a'), cand('b', q(100, NOW + 600)), cand('c', undefined, false), cand('d', q(20, NOW + 3600))];
  const r = nextAccountOnLimit('most-free', cs, 'a', {}, NOW);
  assert.equal(r.kind === 'switch' && r.acc.id, 'd');
});

test('all exhausted: no switch, and it says which one frees up first', () => {
  const cs = [cand('a'), cand('b', q(100, NOW + 7200)), cand('c')];
  const r = nextAccountOnLimit('round-robin', cs, 'a', { a: NOW + 9000, c: NOW + 3600 }, NOW);
  assert.equal(r.kind, 'none');
  assert.equal(r.kind === 'none' && r.soonest?.acc.id, 'c');
  assert.equal(r.kind === 'none' && r.soonest?.at, NOW + 3600);
});

test('the exhausted account counts as exhausted even without a recorded time, so the other one is reported as freeing up first', () => {
  const r = nextAccountOnLimit('round-robin', [cand('a'), cand('b', q(100, NOW + 600))], 'a', {}, NOW);
  assert.equal(r.kind, 'none');
  assert.equal(r.kind === 'none' && r.soonest?.acc.id, 'b');
});

test('"frees up first" uses the recorded time of the exhausted account and the LAST reset of each exhausted quota', () => {
  // from limited for 1 h, B for 2 h: from frees up first.
  let r = nextAccountOnLimit('round-robin', [cand('a'), cand('b')], 'a', { a: NOW + 3600, b: NOW + 7200 }, NOW);
  assert.equal(r.kind === 'none' && r.soonest?.acc.id, 'a');
  assert.equal(r.kind === 'none' && r.soonest?.at, NOW + 3600);
  // B: 5 h window at 20 % (resets in 10 min) but weekly at 100 % for 4 days: B frees up in 4 days, not 10 min.
  const weekly: Quota = { fiveHour: { used: 20, resetsAt: NOW + 600 }, sevenDay: { used: 100, resetsAt: NOW + 4 * 86400 } };
  r = nextAccountOnLimit('round-robin', [cand('a'), cand('b', weekly)], 'a', { a: NOW + 7200 }, NOW);
  assert.equal(r.kind === 'none' && r.soonest?.acc.id, 'a');
  assert.equal(freesAt(weekly, NOW), NOW + 4 * 86400);
  assert.equal(freesAt(q(10, NOW + 60), NOW), NOW);
  assert.equal(freesAt({ fiveHour: { used: 100, resetsAt: NOW + 600 }, sevenDay: { used: 100, resetsAt: NOW + 4 * 86400 } }, NOW), NOW + 4 * 86400);
});

test('a single account, or none signed in: no switch', () => {
  const alone = nextAccountOnLimit('round-robin', [cand('a')], 'a', {}, NOW);
  assert.equal(alone.kind, 'none');
  assert.equal(alone.kind === 'none' && alone.soonest?.acc.id, 'a');
  assert.deepEqual(nextAccountOnLimit('round-robin', [cand('a', undefined, false), cand('b', undefined, false)], 'a', {}, NOW), { kind: 'none' });
});

test('withLimitNotice and pruneLimited', () => {
  assert.equal(withLimitNotice(undefined, undefined, NOW), undefined);
  assert.equal(withLimitNotice(undefined, NOW - 1, NOW), undefined);
  const qq = withLimitNotice(q(10, NOW + 60), NOW + 100, NOW)!;
  assert.equal(qq.limits?.length, 1);
  assert.equal(qq.fiveHour?.used, 10);
  assert.deepEqual(pruneLimited({ a: NOW - 1, b: NOW + 1 }, NOW), { b: NOW + 1 });
});

// ---------- trigger ----------

const NOTICE = '5-hour limit reached ∙ resets 3pm';
type ScanOpt = { draft?: boolean; now?: number; line?: string; idle?: boolean };
const scan = (w: LimitWatch | undefined, count: number | null, opt: ScanOpt = {}) =>
  watchScan(w, { count, line: count ? (opt.line ?? NOTICE) : null, idle: opt.idle ?? true, draft: opt.draft ?? false, now: opt.now ?? 1000 });

test('nothing is armed before the user sends a prompt: a notice in the replayed screen never acts', () => {
  let w = watchLaunch(undefined);
  for (let i = 0; i < 5; i++) {
    const r = scan(w, 3);
    assert.equal(r.act, null);
    w = r.state;
  }
});

test('a new notice below the prompt acts once, with the time it was seen', () => {
  const w = watchSubmit(watchLaunch(undefined), 0, 0);
  let r = scan(w, 0);
  assert.equal(r.act, null);
  r = scan(r.state, 1, { line: "You've hit your limit · resets 5pm", now: 1200 });
  assert.deepEqual(r.act, { line: "You've hit your limit · resets 5pm", at: 1200 });
  // Same screen, later scans: nothing more (one action per prompt).
  const again = scan(r.state, 1, { now: 1200 + LIMIT_COOLDOWN_MS + 1 });
  assert.equal(again.act, null);
  assert.equal(again.state.armed, false);
});

test('a notice already below the mark when the prompt is sent is baseline; the count never goes back down', () => {
  let r = scan(watchSubmit(undefined, 1, 0), 1);
  assert.equal(r.act, null);
  // Cleared and redrawn (1 -> 0 -> 1): the same old notice never acts.
  r = scan(r.state, 0);
  r = scan(r.state, 1);
  assert.equal(r.act, null);
  r = scan(r.state, 2);
  assert.ok(r.act);
});

test('the mark is gone (screen cleared, scrolled out): it disarms instead of guessing', () => {
  let r = scan(watchSubmit(undefined, 0, 0), null);
  assert.equal(r.state.armed, false);
  r = scan(r.state, 5);
  assert.equal(r.act, null);
});

test('never acts while Claude is busy: the notice waits for the idle prompt', () => {
  let r = scan(watchSubmit(undefined, 0, 0), 1, { idle: false });
  assert.equal(r.act, null);
  assert.ok(r.state.pending);
  r = scan(r.state, 1, { idle: true });
  assert.ok(r.act);
});

test('deferred while there is unsent text in the prompt, then acts; dropped when it waited too long', () => {
  let r = scan(watchSubmit(undefined, 0, 0), 1, { draft: true });
  assert.equal(r.act, null);
  assert.ok(r.state.pending);
  r = scan(r.state, 1, { draft: true });
  assert.equal(r.act, null);
  const late = scan(r.state, 1, { draft: false, now: 1000 + PENDING_MAX_MS + 1 });
  assert.equal(late.act, null);
  assert.equal(late.state.pending, null);
  r = scan(r.state, 1, { draft: false });
  assert.ok(r.act);
});

test('sending another prompt keeps a pending notice (the account is still limited)', () => {
  const r = scan(watchSubmit(undefined, 0, 0), 1, { draft: true });
  const w = watchSubmit(r.state, 0, 2000);
  assert.ok(w.pending);
  assert.ok(scan(w, 0, { now: 3000 }).act);
});

test('cooldown: no second action right after one, even with a new prompt', () => {
  let r = scan(watchSubmit(undefined, 0, 0), 1, { now: 1000 });
  assert.ok(r.act);
  const w = watchSubmit(watchLaunch(r.state), 0, 1500);
  r = scan(w, 1, { now: 2000 });
  assert.equal(r.act, null);
  r = scan(r.state, 1, { now: 1000 + LIMIT_COOLDOWN_MS });
  assert.ok(r.act);
});

test('the arming lasts one turn: idle for a while without a notice disarms, so later output never acts', () => {
  let w = watchSubmit(undefined, 0, 0);
  for (let i = 0; i < 5; i++) w = scan(w, 0, { now: 1000 + i }).state;
  assert.equal(w.armed, true);
  for (const [now, idle] of [[ARM_SETTLE_MS, true], [ARM_SETTLE_MS + 1, true], [ARM_SETTLE_MS + 2, false]] as const) w = scan(w, 0, { now, idle }).state;
  assert.equal(w.armed, true);
  for (let i = 0; i < IDLE_SCANS_TO_DISARM; i++) w = scan(w, 0, { now: ARM_SETTLE_MS + 10 + i }).state;
  assert.equal(w.armed, false);
  assert.equal(scan(w, 1, { now: ARM_SETTLE_MS + 100 }).act, null);
});

test('a relaunch forgets a pending notice of the old process and disarms', () => {
  const r = scan(watchSubmit(undefined, 0, 0), 1, { draft: true });
  assert.ok(r.state.pending);
  const w = watchLaunch(r.state);
  assert.deepEqual(w, freshWatch(r.state.cooldownUntil));
  assert.equal(scan(w, 5).act, null);
});

// ---------- rotation inside a tag ----------

test('nextAccountInTag: only members of the tag, never the one that hit its limit, an excluded one or a limited one', () => {
  const tg = { id: 't', name: 'T', accounts: ['a', 'b', 'c'], policy: 'in-order' as const };
  const cs = [cand('a', q(10, NOW + 3600)), cand('b', q(10, NOW + 3600)), cand('c', q(10, NOW + 3600)), cand('out', q(0, NOW + 3600))];
  const pick = (from: string, limited: Record<string, number> = {}, exclude: string[] = []) => {
    const r = nextAccountInTag(tg, cs, from, limited, NOW, exclude);
    return r.kind === 'switch' ? r.acc.id : null;
  };
  assert.equal(pick('a'), 'b', 'in order, after the one that hit its limit');
  assert.equal(pick('a', { b: NOW + 600 }), 'c', 'a notice seen earlier counts as exhausted');
  assert.equal(pick('a', {}, ['b']), 'c', 'an excluded one (no copy of the conversation) is skipped');
  assert.equal(pick('a', {}, ['b', 'c']), null, 'never a non-member, even the freest one');
});

test('nextAccountInTag: when no member is free it says which one frees up first', () => {
  const tg = { id: 't', name: 'T', accounts: ['a', 'b'], policy: 'most-free' as const };
  const cs = [cand('a', q(10, NOW + 3600)), cand('b', q(100, NOW + 900)), cand('out', q(0, NOW + 3600))];
  const r = nextAccountInTag(tg, cs, 'a', { a: NOW + 5000 }, NOW);
  assert.equal(r.kind, 'none');
  assert.ok(r.kind === 'none' && r.soonest?.acc.id === 'b' && r.soonest.at === NOW + 900);
  // The pane's own account is never the one named, even when it frees up first; alone in the tag: nobody is named.
  const r2 = nextAccountInTag(tg, cs, 'a', { a: NOW + 60 }, NOW);
  assert.ok(r2.kind === 'none' && r2.soonest?.acc.id === 'b');
  const r3 = nextAccountInTag({ ...tg, accounts: ['a'] }, cs, 'a', {}, NOW);
  assert.ok(r3.kind === 'none' && r3.soonest === undefined);
});

// ---------- subscription groups (subgroups.ts) ----------

test('nextAccountOnLimit never moves to an account of the same subscription, even unmarked and freest', () => {
  // b shares a's subscription (same quota): moving there would hit the same limit. c is the only real way out.
  const cs = [cand('a', q(10, NOW + 3600)), cand('b', q(0, NOW + 3600)), cand('c', q(50, NOW + 3600))];
  for (const policy of ['round-robin', 'most-free', 'reset-soonest', 'manual'] as const) {
    const r = nextAccountOnLimit(policy, cs, 'a', {}, NOW, ['b']);
    assert.ok(r.kind === 'switch' && r.acc.id === 'c', policy);
  }
  // Only the group left: none, and the group member is not offered as a way out.
  const r = nextAccountOnLimit('round-robin', [cand('a'), cand('b')], 'a', { a: NOW + 3600 }, NOW, ['b']);
  assert.equal(r.kind, 'none');
  // Without the group the same list does switch to b (the guard is what keeps it out).
  assert.ok(nextAccountOnLimit('round-robin', [cand('a'), cand('b')], 'a', { a: NOW + 3600 }, NOW).kind === 'switch');
});

test('nextAccountInTag never moves to a member of the same subscription and never names it as the soonest', () => {
  const tg = { id: 't', name: 'T', accounts: ['a', 'b', 'c'], policy: 'in-order' as const };
  const cs = [cand('a', q(10, NOW + 3600)), cand('b', q(10, NOW + 3600)), cand('c', q(10, NOW + 3600))];
  const r = nextAccountInTag(tg, cs, 'a', {}, NOW, [], ['b']);
  assert.ok(r.kind === 'switch' && r.acc.id === 'c');
  const r2 = nextAccountInTag(tg, cs, 'a', { c: NOW + 900 }, NOW, [], ['b']);
  assert.ok(r2.kind === 'none' && r2.soonest?.acc.id === 'c', 'b shares the limit: c is the one that frees up');
});
