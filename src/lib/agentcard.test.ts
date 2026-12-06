import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  WINDOW_1M, WINDOW_200K, cardPosition, cardSections, fmtWindow, prettyModel, clampPrompt, contextWindow, ctxBar, fmtDuration, shortCwd, todoProgress, trackStatus,
} from './agentcard.ts';
import type { CardAgent } from './agentcard.ts';

test('window per model: 1m in the id, deduced from usage, 200k for Claude and nothing if unknown', () => {
  assert.equal(contextWindow('claude-opus-5-5[1m]', 10_000), WINDOW_1M);
  assert.equal(contextWindow('claude-sonnet-5-5-1m', 10_000), WINDOW_1M);
  assert.equal(contextWindow('claude-opus-5-5', 150_000), WINDOW_200K);
  assert.equal(contextWindow('claude-opus-5-5', 289_000), WINDOW_1M); // more than 200k: it must be 1M
  assert.equal(contextWindow(undefined, 289_000), WINDOW_1M);
  assert.equal(contextWindow(undefined, 50_000), null);
  assert.equal(contextWindow('gpt-5-codex', 50_000), null);
  assert.equal(contextWindow('claude-1mini', 50_000), WINDOW_200K); // "1m" on its own, not inside another word
});

test('context bar: rounded % and auto-compact mark only if it falls inside', () => {
  assert.deepEqual(ctxBar(121_000, WINDOW_200K, 150_000), { window: WINDOW_200K, pct: 61, markPct: 75 });
  assert.deepEqual(ctxBar(289_000, WINDOW_1M, null), { window: WINDOW_1M, pct: 29, markPct: null });
  assert.equal(ctxBar(289_000, WINDOW_1M, 1_200_000)?.markPct, null);
  assert.equal(ctxBar(250_000, WINDOW_200K, null)?.pct, 100); // never more than 100 %
  assert.equal(ctxBar(0, WINDOW_200K, 150_000), null); // no context, no bar
  assert.equal(ctxBar(100_000, null, 150_000), null); // no window, only the number
});

test('request: first line with text, trimmed with "…"; empty → null', () => {
  assert.equal(clampPrompt('\n\n  Fix the login  \nand the tests'), 'Fix the login');
  assert.equal(clampPrompt('a  b\tc'), 'a b c');
  const largo = 'x'.repeat(200);
  const r = clampPrompt(largo, 140)!;
  assert.equal(Array.from(r).length, 141);
  assert.ok(r.endsWith('…'));
  assert.equal(clampPrompt('ñ'.repeat(140), 140), 'ñ'.repeat(140)); // right at the limit, no "…"
  assert.equal(clampPrompt(''), null);
  assert.equal(clampPrompt('  \n '), null);
  assert.equal(clampPrompt(undefined), null);
});

test('short duration', () => {
  assert.equal(fmtDuration(45), '45 s');
  assert.equal(fmtDuration(180), '3 min');
  assert.equal(fmtDuration(2 * 3600 + 14 * 60), '2 h 14 min');
  assert.equal(fmtDuration(3600), '1 h');
  assert.equal(fmtDuration(3 * 86400 + 4 * 3600), '3 d 4 h');
  assert.equal(fmtDuration(-1), null);
  assert.equal(fmtDuration(null), null);
  assert.equal(fmtDuration(Number.NaN), null);
});

test('shortened folder', () => {
  assert.equal(shortCwd('C:\\Users\\demo'), '~');
  assert.equal(shortCwd('C:\\Users\\demo\\proj\\app'), '~/proj/app');
  assert.equal(shortCwd('E:\\Orchestra\\src-tauri\\src\\deep\\more'), 'E:/…/src/deep/more');
  assert.equal(shortCwd('/home/ana/work/x/'), '~/work/x');
  assert.equal(shortCwd(undefined), null);
});

test('state duration: change = now; the first time it is only deduced for idle/waiting', () => {
  const now = 10_000;
  let m = trackStatus({}, [
    { paneId: 'a', status: 'busy', lastRequestAt: 9_000 },
    { paneId: 'b', status: 'waiting', lastRequestAt: 9_800 },
    { paneId: 'c', status: 'idle' },
  ], now);
  assert.deepEqual(m, { a: { status: 'busy', since: null }, b: { status: 'waiting', since: 9_800 }, c: { status: 'idle', since: null } });
  m = trackStatus(m, [{ paneId: 'a', status: 'waiting', lastRequestAt: 10_050 }, { paneId: 'b', status: 'waiting' }], now + 60);
  assert.deepEqual(m.a, { status: 'waiting', since: now + 60 }); // change seen: since now
  assert.deepEqual(m.b, { status: 'waiting', since: 9_800 }); // same state: kept
  assert.equal(m.c, undefined); // the one no longer there is forgotten
});

const agent = (over: Partial<CardAgent> = {}): CardAgent => ({ status: 'idle', ctxTokens: 0, todos: [], subagents: [], ...over });
const zero = { input: 0, output: 0, cacheRead: 0, cacheCreate: 0, requests: 0 };

test('sections: without data nothing is shown; each piece of data turns its own on', () => {
  assert.deepEqual(cardSections(agent({ tokens: zero, subTokens: zero })), { ctx: false, now: false, tasks: false, subs: false, session: false });
  const s = cardSections(agent({ ctxTokens: 5, lastPrompt: 'hola', todos: [{ status: 'pending' }], subagents: [{ state: 'done' }] }));
  assert.deepEqual(s, { ctx: true, now: true, tasks: true, subs: true, session: false });
  assert.equal(cardSections(agent({ lastPrompt: '  \n' })).now, false);
  assert.equal(cardSections(agent({ current: 'Bash: ls' })).now, true);
  assert.equal(cardSections(agent(), 'main').session, true);
  assert.equal(cardSections(agent({ tokens: { ...zero, requests: 3 } })).session, true);
  assert.equal(cardSections(agent({ startedAt: 1 })).session, true);
});

test('task progress', () => {
  assert.deepEqual(todoProgress([{ status: 'completed' }, { status: 'in_progress' }, { status: 'pending' }]), { done: 1, total: 3, current: 1 });
  assert.deepEqual(todoProgress([]), { done: 0, total: 0, current: -1 });
});

test('position: to the right of the bar; goes up if it doesn\'t fit; never outside the window', () => {
  const view = { width: 1420, height: 860 };
  const card = { width: 320, height: 300 };
  assert.deepEqual(cardPosition({ top: 100, bottom: 130 }, 260, card, view), { left: 268, top: 100 });
  // row at the very bottom: the card goes up and ends flush with the row's bottom edge
  assert.deepEqual(cardPosition({ top: 700, bottom: 730 }, 260, card, view), { left: 268, top: 430 });
  // card taller than the window: at the top with a margin
  assert.equal(cardPosition({ top: 700, bottom: 730 }, 260, { width: 320, height: 2000 }, view).top, 8);
  // narrow window: doesn't go off the right
  assert.equal(cardPosition({ top: 10, bottom: 40 }, 260, card, { width: 500, height: 860 }).left, 172);
});

test('short model name', () => {
  assert.equal(prettyModel('claude-opus-5-5'), 'Opus 5.5');
  assert.equal(prettyModel('claude-sonnet-4-5-20250929'), 'Sonnet 4.5');
  assert.equal(prettyModel('claude-opus-4-20250514'), 'Opus 4');
  assert.equal(prettyModel('claude-opus-5-5[1m]'), 'Opus 5.5 1M');
  assert.equal(prettyModel('gpt-5-codex'), 'gpt-5-codex');
  assert.equal(prettyModel(''), null);
  assert.equal(prettyModel(undefined), null);
});

test('short window', () => {
  assert.equal(fmtWindow(200_000), '200k');
  assert.equal(fmtWindow(1_000_000), '1M');
  assert.equal(fmtWindow(1_500_000), '1.5M');
});
