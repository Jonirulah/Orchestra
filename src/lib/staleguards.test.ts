// The guards against late results and stale state live in components (no Svelte runtime under node --test): these
// checks read their source, so removing a guard fails here. The logic they call is tested in reqgen, webglretry and
// sftpedit tests.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const src = (p: string) => readFileSync(new URL(p, import.meta.url), 'utf8');
const between = (s: string, from: string, to: string) => {
  const i = s.indexOf(from);
  assert.ok(i >= 0, `missing: ${from}`);
  const j = s.indexOf(to, i + from.length);
  return s.slice(i, j < 0 ? undefined : j);
};

test('terminals: the first mount frame and the WebGL retry check they still own the terminal; dispose clears mounted', () => {
  const s = src('./terminals.ts');
  const frame = between(s, 'export function mount(', 'export function unmount(');
  assert.match(frame, /requestAnimationFrame\(\(\) => \{\s*if \(!frameOwns\(e, entries\.get\(id\)\)\) return;/);
  assert.match(between(s, 'function scheduleWebgl(', '/** Panes with WebGL'), /if \(!frameOwns\(e, entries\.get\(e\.id\)\)\) return;/);
  assert.match(between(s, 'export function dispose(', '/** Are the xterms'), /e\.mounted = false;[\s\S]*releaseWebgl\(e\);/);
});

test('HistorySearch: a read only writes while it is the current one; closing, searching and new results cancel it', () => {
  const s = src('../components/HistorySearch.svelte');
  const toggle = between(s, 'async function toggle(', 'function onKey(');
  assert.ok(toggle.includes('const ticket = reads.next();'));
  assert.ok(toggle.includes('if (reads.isCurrent(ticket)) window_ = w;'));
  assert.ok(toggle.includes('if (reads.isCurrent(ticket)) readErr = String(e);'));
  assert.ok(toggle.includes('if (openKey === k) { closeOpen(); return; }'));
  assert.ok(s.includes("function closeOpen() { openKey = ''; window_ = null; reads.cancel(); }"));
  const run = between(s, 'async function run(', 'async function toggle(');
  assert.equal(run.split('closeOpen();').length - 1, 3, 'before the search, on new results and on an error');
});

test('StatusBar: another destination drops the last sample at once and a late reply for the old one is ignored', () => {
  const s = src('../components/StatusBar.svelte');
  const eff = between(s, '    const key = fKey;', '  $effect(() => {');
  assert.match(eff, /const key = fKey;\s*snap = null;/);
  assert.ok(eff.includes('if (current) snap = r;'));
  assert.ok(eff.includes('return () => { current = false; clearInterval(iv); };'));
  assert.ok(!/snap = await/.test(eff), 'an unchecked write of the reply');
});

test('ReceiptCard: one read at a time, and the refresh resumes when the window is shown again', () => {
  const s = src('../components/ReceiptCard.svelte');
  assert.match(s, /async function load\(\) \{\s*if \(busy\) return;\s*busy = true;/);
  assert.ok(s.includes("const onVis = () => { if (alive && live && !document.hidden) void load(); };"));
  assert.ok(s.includes("if (live) document.addEventListener('visibilitychange', onVis);"));
  assert.ok(s.includes("document.removeEventListener('visibilitychange', onVis);"));
});

test('SettingsData: every encrypted export attempt ends with an empty form (saved, cancelled or failed)', () => {
  const s = src('../components/SettingsData.svelte');
  const fin = between(between(s, 'async function saveEncrypted(', 'async function copyBackup('), '} finally {', 'eBusy = false;');
  for (const reset of ["ePass = '';", "eConfirm = '';", 'eShow = false;', 'eTokens = false;']) assert.ok(fin.includes(reset), reset);
});

test('FileEditor: the text is encoded once per change, for the size shown and the save check', () => {
  const s = src('../components/FileEditor.svelte');
  assert.equal(s.split('savedBytes(').length - 1, 1, 'savedBytes called more than once');
  assert.ok(s.includes('const tooBig = $derived(!!file && overEditLimit(bytes));'));
  assert.ok(s.includes('fmtSize(bytes)'));
});
