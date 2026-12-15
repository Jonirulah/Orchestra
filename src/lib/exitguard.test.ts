import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { ExitGuards, exitStep } from './exitguard.ts';
import type { ExitFacts, ExitGuard } from './exitguard.ts';

const facts = (o: Partial<ExitFacts> = {}): ExitFacts => ({
  reason: 'window', busy: false, dirty: 0, discarded: false, working: 0, confirmClose: true, agentsOk: false, ...o,
});

test('exitStep: a save on its way is waited for first, whatever else is pending', () => {
  assert.equal(exitStep(facts({ busy: true, dirty: 2, working: 3 })), 'wait');
  assert.equal(exitStep(facts({ busy: true, discarded: true })), 'wait', 'discarding does not skip a save already writing the file');
});

test('exitStep: unsaved editors ask, unless the user chose to quit without saving', () => {
  assert.equal(exitStep(facts({ dirty: 1 })), 'ask');
  assert.equal(exitStep(facts({ dirty: 1, reason: 'tray' })), 'ask');
  assert.equal(exitStep(facts({ dirty: 1, reason: 'update' })), 'ask', 'an update protects editors the same way');
  assert.equal(exitStep(facts({ dirty: 1, discarded: true })), 'flush');
  assert.equal(exitStep(facts({ dirty: 1, confirmClose: false })), 'ask', '«Ask before closing» off never skips unsaved files');
});

test('exitStep: busy agents ask with «Ask before closing» (not for an update, whose dialog already listed them)', () => {
  assert.equal(exitStep(facts({ working: 2 })), 'ask');
  assert.equal(exitStep(facts({ working: 2, confirmClose: false })), 'flush');
  assert.equal(exitStep(facts({ working: 2, agentsOk: true })), 'flush');
  assert.equal(exitStep(facts({ working: 2, reason: 'update' })), 'flush');
  assert.equal(exitStep(facts()), 'flush', 'nothing pending: the state is written and awaited, then quit');
});

test('ExitGuards: dirty and busy are read at the moment of asking; a removed editor no longer counts', () => {
  let dirty = true;
  let busy = false;
  const g: ExitGuard = { label: 'h: /a', dirty: () => dirty, busy: () => busy, save: async () => true };
  const gs = new ExitGuards();
  const off = gs.add(g);
  assert.deepEqual(gs.dirty().map((x) => x.label), ['h: /a']);
  busy = true;
  assert.equal(gs.busy(), true);
  dirty = false; busy = false;
  assert.deepEqual(gs.dirty(), []);
  assert.equal(gs.busy(), false);
  dirty = true;
  off();
  assert.deepEqual(gs.dirty(), [], 'a closed editor');
});

const src = (p: string) => readFileSync(new URL(p, import.meta.url), 'utf8');
const body = (s: string, start: string, end: string) => { const i = s.indexOf(start); assert.ok(i >= 0, start); return s.slice(i, s.indexOf(end, i)); };

test('the file editor registers its unsaved text, and "saved" means nothing left unsaved afterwards', () => {
  const ed = src('../components/FileEditor.svelte');
  assert.match(ed, /onMount\(\(\) => app\.exitGuards\.add\(\{/, 'registered at mount; the returned remover runs at destroy');
  assert.match(ed, /busy: \(\) => saving,/);
  assert.match(ed, /save: async \(\) => \{ await save\(\); return !dirty && !conflict && !notAtomic; \},/);
});

test('the store: the exit flushes the state and awaits it before quitting; only a finished exit quits', () => {
  const store = src('./store.svelte.ts');
  const next = body(store, 'private async exitNext()', '\n  }\n');
  const flush = next.indexOf('await this.flushState();');
  const fin = next.indexOf('this.finishExit(true)');
  assert.ok(flush > 0 && fin > flush, 'the state is on disk before the quit');
  assert.match(next, /catch \(e\) \{\s*clearTimeout\(slow\);\s*if \(this\.exitRun === run\) this\.showExit\('failed', String\(e\)\);\s*return;/);
  const finish = body(store, 'private finishExit(ok: boolean)', '\n  }\n');
  assert.match(finish, /if \(ok && run\.reason !== 'update'\) be\.appQuit\(\);/);
  const quits = [...store.matchAll(/be\.appQuit\(\)/g)].length;
  assert.equal(quits, 2, 'only a finished exit quits, or a request that comes after it (the quit call again)');
  const req = body(store, 'requestExit(reason: ExitReason): Promise<boolean> {', '\n  }\n');
  assert.match(req, /if \(cur\.quitting\) \{ be\.appQuit\(\); return cur\.done; \}/);
  // A quit never answers an update (and the other way round): each kind decides on its own.
  assert.match(req, /if \(\(cur\.reason === 'update'\) !== \(reason === 'update'\)\)/);
  assert.match(store, /\|\| this\.exitDialog\);/, 'the exit dialog counts as a dialog (no shortcut behind it)');
  // Save all: a save that does not end saved cancels the exit.
  const saveAll = body(store, 'async exitSaveAll()', '\n  }\n');
  assert.match(saveAll, /if \(!ok\) \{ this\.finishExit\(false\);/);
});

test('the page answers the exit request at once, and the boot screen quits without asking', () => {
  const app = src('../App.svelte');
  const h = body(app, 'be.onExitRequest(', '});');
  const ack = h.indexOf('be.exitAck(serial)');
  assert.ok(ack >= 0 && ack < h.indexOf('app.requestExit(reason)'), h);
  assert.match(h, /if \(!app\.ready\) \{ be\.appQuit\(\); return; \}/);
  assert.match(app, /void off\.then\(\(\) => be\.exitListening\(\)\);/, 'listening is announced only once the listener is up');
});

test('an update downloads, then goes through the exit, then installs; a cancelled exit installs nothing', () => {
  const u = src('./updater.svelte.ts');
  const inst = body(u, 'async install(): Promise<void>', '\n  }\n');
  const dl = inst.indexOf("await invoke('update_download'");
  const ask = inst.indexOf("await app.requestExit('update')");
  const apply = inst.indexOf("await invoke('update_apply')");
  assert.ok(dl > 0 && ask > dl && apply > ask, inst);
  assert.match(inst, /if \(!\(await app\.requestExit\('update'\)\)\) \{\s*await invoke\('update_cancel'\)/);
  assert.doesNotMatch(inst, /persistNow\(\)|update_install/);
});

test('the title bar close button takes the one close path (CloseRequested), never destroy() or exit()', () => {
  const wc = src('../components/WindowControls.svelte');
  assert.match(wc, /'close'/);
  assert.doesNotMatch(wc, /destroy\(|\.exit\(|onCloseRequested/);
  // No page code takes the window's close away from Rust (lifecycle.rs request_exit).
  for (const f of ['../App.svelte', './store.svelte.ts', './backend.ts']) assert.doesNotMatch(src(f), /onCloseRequested|\.destroy\(\)/, f);
});
