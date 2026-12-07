import test from 'node:test';
import assert from 'node:assert/strict';
import type { LiveEvent, LiveFile } from './backend.ts';
import { liveKeys, callFiles, pickCall, emptyLive, mergeLive, buildConsult, fmtElapsed, MAX_LIVE_EVENTS } from './solive.ts';

const SID = '0b1f6c1e-2a3d-4e5f-8a9b-0c1d2e3f4a5b';
const f = (callMs: number, model: string, done = false): LiveFile => ({ key: SID, file: `${callMs}-${model}.jsonl`, callMs, model, done });
const e = (kind: LiveEvent['kind'], t: number, extra: Partial<LiveEvent> = {}): LiveEvent => ({ kind, t, ...extra });

test('liveKeys: the session id and pid-<pid>; nothing that is not one of those', () => {
  assert.deepEqual(liveKeys({ sessionId: SID, pid: 42 }), [SID, 'pid-42']);
  assert.deepEqual(liveKeys({ pid: 42 }), ['pid-42']);
  assert.deepEqual(liveKeys({ sessionId: '../x', pid: 0 }), []);
});

test('callFiles: the newest call by default, a fixed call once chosen, models sorted', () => {
  const list = [f(200, 'neon'), f(200, 'argon'), f(100, 'neon'), f(300, 'qwen')];
  assert.deepEqual(callFiles(list, null).files.map((x) => `${x.callMs}-${x.model}`), ['300-qwen']);
  assert.deepEqual(callFiles(list, 200).files.map((x) => x.model), ['argon', 'neon']);
  assert.equal(callFiles(list, 200).callMs, 200);
  assert.deepEqual(callFiles([], null), { callMs: null, files: [] });
});

test('pickCall: an old finished consult is not pinned while the agent is still consulting; a running one is', () => {
  const old = [f(100, 'neon', true), f(100, 'argon', true)];
  assert.deepEqual(pickCall(old, null, true), { callMs: null, files: [] }, 'new files not written yet: wait');
  assert.equal(pickCall(old, null, false).callMs, 100, 'not consulting any more: the last consult is what there is to see');
  const now = [...old, f(200, 'neon', false)];
  assert.equal(pickCall(now, null, true).callMs, 200);
  assert.equal(pickCall([...now, f(300, 'qwen', true)], 200, true).callMs, 200, 'pinned stays pinned');
});

test('mergeLive appends, keeps the offset and starts over if the file was rewritten', () => {
  let s = mergeLive(emptyLive(), { events: [e('start', 1)], nextOffset: 50, done: false });
  s = mergeLive(s, { events: [e('step', 2)], nextOffset: 90, done: false });
  assert.equal(s.events.length, 2);
  assert.equal(s.offset, 90);
  s = mergeLive(s, { events: [e('start', 9)], nextOffset: 20, done: false });
  assert.deepEqual(s.events.map((x) => x.t), [9]);
  const many = Array.from({ length: MAX_LIVE_EVENTS + 10 }, (_, i) => e('step', i));
  assert.equal(mergeLive(emptyLive(), { events: many, nextOffset: 1, done: false }).events.length, MAX_LIVE_EVENTS);
});

test('buildConsult: streamed pieces form the answer; text before a tool call becomes a step; the final answer wins', () => {
  const ev: LiveEvent[] = [
    e('start', 1, { model: 'neon', label: 'Gemini 4 Neon', question: 'q?' }),
    e('step', 2, { step: 'account', account: 'default' }),
    e('answer', 3, { part: 1, text: 'Let me check ' }),
    e('answer', 4, { part: 1, text: 'the file.' }),
    e('step', 5, { step: 'tool', text: 'read a.rs' }),
    e('rotate', 6, { account: 'c2', reason: 'quota' }),
    e('answer', 7, { part: 3, text: 'It is ' }),
    e('answer', 8, { part: 3, text: 'fine.' }),
  ];
  const live = buildConsult(ev);
  assert.equal(live.start?.label, 'Gemini 4 Neon');
  assert.deepEqual(live.steps.map((s) => `${s.kind}:${s.account ?? ''}:${s.text}`), ['account:default:', 'text::Let me check the file.', 'tool::read a.rs', 'rotate:c2:quota']);
  assert.equal(live.answer, 'It is fine.');
  assert.equal(live.final, false);
  const done = buildConsult([...ev, e('answer', 9, { final: true, text: 'It is fine (final).' }), e('end', 10, { ok: true, ms: 9 })]);
  assert.equal(done.answer, 'It is fine (final).');
  assert.equal(done.final, true);
  assert.equal(done.end?.ok, true);
  const bad = buildConsult([e('start', 1), e('error', 2, { text: 'no agy account with quota left' }), e('end', 3, { ok: false })]);
  assert.equal(bad.error, 'no agy account with quota left');
  assert.equal(bad.answer, '');
});

test('fmtElapsed', () => {
  assert.equal(fmtElapsed(0), '0 s');
  assert.equal(fmtElapsed(12_900), '12 s');
  assert.equal(fmtElapsed(125_000), '2 min 05 s');
});

test('the consult drawer paints everything as text and the backend only gets ids and a bare file name', async () => {
  const { readFileSync } = await import('node:fs');
  const src = readFileSync(new URL('../components/ConsultDrawer.svelte', import.meta.url), 'utf8');
  for (const bad of ['{@html', 'innerHTML', 'outerHTML', 'insertAdjacentHTML', 'eval(', 'new Function', 'marked']) {
    assert.equal(src.includes(bad), false, `ConsultDrawer.svelte contains ${bad}`);
  }
  const be = readFileSync(new URL('./backend.ts', import.meta.url), 'utf8');
  assert.match(be, /invoke<LiveFile\[\]>\('so_live_list', \{ keys \}\)/);
  assert.match(be, /invoke<LiveChunk>\('so_live_read', \{ key, file, afterOffset \}\)/);
});
