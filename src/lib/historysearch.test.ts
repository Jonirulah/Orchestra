import { test } from 'node:test';
import assert from 'node:assert/strict';
import { snippetParts } from './historysearch.ts';

test('snippetParts splits «marks» into hit parts', () => {
  assert.deepEqual(snippetParts('set «BD»_«GODOT» now'), [
    { text: 'set ', hit: false }, { text: 'BD', hit: true }, { text: '_', hit: false }, { text: 'GODOT', hit: true }, { text: ' now', hit: false },
  ]);
});

test('snippetParts keeps text without marks and unbalanced marks as plain text', () => {
  assert.deepEqual(snippetParts('plain'), [{ text: 'plain', hit: false }]);
  assert.deepEqual(snippetParts('a « b'), [{ text: 'a « b', hit: false }]);
  assert.deepEqual(snippetParts('«x» and » y'), [{ text: 'x', hit: true }, { text: ' and » y', hit: false }]);
  assert.deepEqual(snippetParts(''), []);
});

test('snippetParts never produces HTML: tags stay as text', () => {
  assert.deepEqual(snippetParts('<img src=x onerror=alert(1)> «hit»'), [{ text: '<img src=x onerror=alert(1)> ', hit: false }, { text: 'hit', hit: true }]);
});

test('HistorySearch.svelte renders transcript text as plain text (no {@html})', async () => {
  const { readFileSync } = await import('node:fs');
  const src = readFileSync(new URL('../components/HistorySearch.svelte', import.meta.url), 'utf8');
  assert.ok(!src.includes('{@html'), 'transcripts are untrusted: never render them as HTML');
});
