import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { classifyState, errorText, STATE_VERSION } from './statefile.ts';

const store = readFileSync(new URL('./store.svelte.ts', import.meta.url), 'utf8');
const appSvelte = readFileSync(new URL('../App.svelte', import.meta.url), 'utf8');

test('a valid state loads, including old ones without a version or without some keys', () => {
  for (const raw of [
    '{}',
    '{"version":1,"workspaces":[]}',
    '{"workspaces":[{"id":"w","name":"Main","panes":[]}],"activeId":"w"}',
    '{"version":1,"workspaces":[{"id":"w","panes":[{"id":"p","kind":"shell"}]}],"hosts":[],"settings":{"theme":"x","unknown":1}}',
    '{"workspaces":null}',
  ]) {
    const c = classifyState(raw);
    assert.equal(c.kind, 'ok', raw);
  }
});

test('damaged text never loads as an empty workspace', () => {
  for (const raw of ['', '{', '{"workspaces": [tru', 'null', '[]', '"x"', '42', '{"workspaces":"x"}', '{"workspaces":{}}',
    '{"workspaces":[null]}', '{"workspaces":[{"id":"w"}]}', '{"workspaces":[{"id":"w","panes":"x"}]}', '{"workspaces":[{"id":"w","panes":[null]}]}',
    '{"workspaces":[{"id":"w","panes":[1]}]}', '{"version":"1"}', '{"version":0}', '{"version":1.5}', '{"version":null}']) {
    const c = classifyState(raw);
    assert.equal(c.kind, 'malformed', raw);
  }
});

test('a state from a newer Orchestra is not rewritten in the old format', () => {
  const c = classifyState(`{"version":${STATE_VERSION + 1},"workspaces":[]}`);
  assert.deepEqual(c, { kind: 'unsupported', version: STATE_VERSION + 1 });
});

test('errorText', () => {
  assert.equal(errorText(new Error('boom')), 'boom');
  assert.equal(errorText('plain'), 'plain');
});

// ── Wiring in the store (it can't run under node: it reads its source) ──

const initBody = store.slice(store.indexOf('  async init(): Promise<void> {'), store.indexOf('  // ---------- resume Claude conversations on reopen ----------'));

test('startup: no silent fresh start on a bad state; the state is parsed before it is applied', () => {
  assert.doesNotMatch(store, /corrupt state: start clean/);
  assert.doesNotMatch(initBody, /JSON\.parse\(raw\)/);
  assert.match(initBody, /const \{ st, read \} = await this\.acceptState\(\);/);
  const accept = store.slice(store.indexOf('  private async acceptState()'), store.indexOf('  private recoveryChoice'));
  assert.match(accept, /classifyState\(loaded\.json\)/);
  assert.match(accept, /this\.readState\(c\.state\)/, 'normalizers run before anything is assigned');
  assert.match(accept, /askRecovery\(problem\)/);
  // A load error is a recovery case, never a throw that leaves the boot text up.
  assert.match(accept, /be\.loadState\(this\.saveEpoch\)\.catch\(/);
  // A missing state.json starts empty only when there are no previous copies (a first start).
  const missing = accept.slice(accept.indexOf("if (loaded.kind === 'missing') {"), accept.indexOf("if (loaded.kind === 'ok') {"));
  assert.match(missing, /be\.stateGenerations\(\)/);
  assert.match(missing, /if \(!copies\.length\) return \{ st: null, read: null \};/);
  assert.match(missing, /askRecovery\(\{ kind: 'missing' \}\)/);
});

test('startup: saving starts only once the start has finished', () => {
  const enableAt = initBody.indexOf('this.saver.enable();');
  assert.ok(enableAt > 0, 'enabled in init');
  assert.ok(enableAt > initBody.indexOf('T.initTerminals('), 'after everything that could still fail');
  assert.ok(enableAt < initBody.indexOf('this.ready = true;'));
  assert.equal(store.split('this.saver.enable()').length - 1, 1, 'nowhere else');
  // The unload save is registered at the end of init too, and goes through the gated queue.
  assert.match(initBody, /beforeunload', \(\) => \{ this\.conn\.shutdown\(\); this\.saver\.sendNow\(\); \}/);
});

test('every state write goes through the queue', () => {
  assert.equal(store.split('be.saveState(').length - 1, 1, 'only the queue writes');
  assert.match(store, /write: \(json, seq\) => be\.saveState\(json, \{ epoch: this\.saveEpoch, seq \}\)/);
  assert.match(store, /snapshot: \(\) => \{ this\.autosaveTabs\(\); return this\.stateJson\(\); \}/);
  const persist = store.slice(store.indexOf('  persist(): void {'), store.indexOf('  persist(): void {') + 200);
  assert.match(persist, /this\.saver\.request\(\);/);
  assert.match(store, /persistAndWait\(\): Promise<void> \{\s*return this\.flushState\(\);/);
  assert.match(store, /flushState\(\): Promise<void> \{\s*return this\.saver\.flush\(\);/);
  assert.doesNotMatch(store, /saveTimer/);
});

test('App: a start that throws shows the recovery screen instead of the boot text forever', () => {
  assert.match(appSvelte, /app\.init\(\)\.catch\(\(e\) => app\.bootFailed\(e\)\)/);
  assert.doesNotMatch(appSvelte, /void app\.init\(\)/);
  assert.match(appSvelte, /\{:else if app\.bootIssue\}\s*<StateRecovery \/>/);
  assert.match(appSvelte, /app\.saveError/);
});
