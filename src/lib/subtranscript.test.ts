import test from 'node:test';
import assert from 'node:assert/strict';
import type { SubEvent, SubChunk } from './backend.ts';
import { emptyState, mergeChunk, buildItems, preview, fmtTime, atBottom, pollDelay } from './subtranscript.ts';

const ev = (kind: SubEvent['kind'], text = '', extra: Partial<SubEvent> = {}): SubEvent => ({ kind, text, error: false, ...extra });
const chunk = (events: SubEvent[], nextOffset: number, done = false): SubChunk => ({ events, nextOffset, done });

test('mergeChunk appends at the end and keeps the offset', () => {
  let s = mergeChunk(emptyState(), chunk([ev('text', 'a'), ev('text', 'b')], 100));
  s = mergeChunk(s, chunk([ev('text', 'c')], 150, true));
  assert.deepEqual(s.rows.map((r) => r.text), ['a', 'b', 'c']);
  assert.equal(s.offset, 150);
  assert.equal(s.done, true);
  assert.equal(new Set(s.rows.map((r) => r.key)).size, 3);
});

test('mergeChunk: an empty chunk doesn\'t change the rows but does change the end state', () => {
  const s = mergeChunk(mergeChunk(emptyState(), chunk([ev('text', 'a')], 10)), chunk([], 10, true));
  assert.equal(s.rows.length, 1);
  assert.equal(s.done, true);
});

test('mergeChunk keeps at most `max` events and counts the dropped ones', () => {
  const many = Array.from({ length: 12 }, (_, i) => ev('text', String(i)));
  const s = mergeChunk(emptyState(), chunk(many, 1), 5);
  assert.deepEqual(s.rows.map((r) => r.text), ['7', '8', '9', '10', '11']);
  assert.equal(s.dropped, 7);
});

test('mergeChunk: if the offset goes back (file rewritten) it starts from scratch', () => {
  let s = mergeChunk(emptyState(), chunk([ev('text', 'old')], 500));
  s = mergeChunk(s, chunk([ev('text', 'new')], 40));
  assert.deepEqual(s.rows.map((r) => r.text), ['new']);
});

test('mergeChunk doesn\'t mutate the previous state', () => {
  const a = mergeChunk(emptyState(), chunk([ev('text', 'a')], 1));
  mergeChunk(a, chunk([ev('text', 'b')], 2));
  assert.equal(a.rows.length, 1);
});

test('buildItems pairs the result with its call', () => {
  const s = mergeChunk(emptyState(), chunk([
    ev('prompt', 'haz'), ev('tool', '', { tool: 'Bash', summary: 'ls', id: 't1' }), ev('result', 'out', { id: 't1', error: true }), ev('text', 'fin'),
  ], 1));
  const it = buildItems(s.rows);
  assert.deepEqual(it.map((x) => x.kind), ['prompt', 'tool', 'text']);
  assert.deepEqual(it[1].result, { text: 'out', error: true });
});

test('buildItems: an orphan result shows on its own', () => {
  const it = buildItems(mergeChunk(emptyState(), chunk([ev('result', 'x', { id: 'zz' })], 1)).rows);
  assert.equal(it.length, 1);
  assert.equal(it[0].kind, 'result');
});

test('buildItems: text with HTML/markdown isn\'t touched (it\'s painted as text)', () => {
  const raw = '<img src=x onerror=alert(1)> **b**';
  const it = buildItems(mergeChunk(emptyState(), chunk([ev('text', raw)], 1)).rows);
  assert.equal(it[0].text, raw);
});

test('preview trims by characters', () => {
  assert.deepEqual(preview('abc', 5), { head: 'abc', more: false });
  assert.deepEqual(preview('abcdef', 3), { head: 'abc', more: true });
  assert.equal(preview('\u{1F600}\u{1F600}\u{1F600}\u{1F600}', 2).head, '\u{1F600}\u{1F600}');
});

test('fmtTime', () => {
  assert.equal(fmtTime('basura'), '');
  assert.equal(fmtTime(null), '');
  assert.match(fmtTime('2026-01-01T10:20:30Z'), /^\d\d:\d\d:\d\d$/);
});

test('atBottom with a margin', () => {
  assert.equal(atBottom(776, 200, 1000), true);
  assert.equal(atBottom(700, 200, 1000), false);
});

test('pollDelay: none if closed or hidden; slow if it finished', () => {
  assert.equal(pollDelay(false, true, false), null);
  assert.equal(pollDelay(true, false, false), null);
  assert.equal(pollDelay(true, true, false), 1500);
  assert.equal(pollDelay(true, true, true), 5000);
});

test('the drawer paints everything as text: no {@html}, innerHTML or eval', async () => {
  const { readFileSync } = await import('node:fs');
  const src = readFileSync(new URL('../components/SubagentDrawer.svelte', import.meta.url), 'utf8');
  for (const bad of ['{@html', 'innerHTML', 'outerHTML', 'insertAdjacentHTML', 'eval(', 'new Function', 'marked', 'markdown']) {
    assert.equal(src.includes(bad), false, `SubagentDrawer.svelte contiene ${bad}`);
  }
  // And the backend never receives a path: only ids.
  const be = readFileSync(new URL('./backend.ts', import.meta.url), 'utf8');
  assert.match(be, /invoke<SubChunk>\('agent_transcript', \{ paneId, subagentId, afterOffset \}\)/);
});
