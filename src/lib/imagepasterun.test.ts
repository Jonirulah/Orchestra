// Image paste: where the upload goes and when its path may be typed (audit TERM-01, TERM-16). The Tauri bridge is faked
// through `window.__TAURI_INTERNALS__`, so the real runImagePaste runs against scripted clipboard and upload replies.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import type { Host } from './model.ts';
import type { UploadDest } from './imagepaste.ts';

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let uploadDelay: Promise<void> = Promise.resolve();
(globalThis as Record<string, unknown>).window = {
  __TAURI_INTERNALS__: {
    transformCallback: () => 0,
    invoke: async (cmd: string, args: Record<string, unknown>) => {
      calls.push({ cmd, args });
      if (cmd === 'clipboard_image_info') return { width: 4, height: 3 };
      if (cmd === 'clipboard_image_to_file') return { path: 'C:\\cache\\shot.png', width: 4, height: 3 };
      if (cmd === 'ssh_upload_image') { await uploadDelay; return '/home/dev/.cache/orchestra-paste/shot.png'; }
      return null;
    },
  },
};
const { runImagePaste } = await import('./imagepasterun.ts');

const hostB = { id: 'h1', name: 'web', host: 'b.example', port: 22, user: 'dev', authMethod: 'agent' } as unknown as Host;
const destA: UploadDest = { host: 'a.example', port: 22, user: 'dev', identitiesOnly: false };

function io() {
  const out = { pasted: [] as string[], wrote: [] as string[], toasts: [] as string[] };
  return {
    out,
    io: {
      write: (_id: string, d: string) => { out.wrote.push(d); },
      paste: (_id: string, t: string) => { out.pasted.push(t); },
      toast: (m: string) => { out.toasts.push(m); },
    },
  };
}

test('an SSH image goes to the destination fixed when the paste started, not to the host as edited since', async () => {
  calls.length = 0;
  const { io: x, out } = io();
  await runImagePaste(x, 'p1', { kind: 'ssh', host: hostB }, 'ssh-upload', { dest: destA, canType: () => true });
  const up = calls.find((c) => c.cmd === 'ssh_upload_image');
  assert.deepEqual(up?.args.dest, destA, 'the captured target (server A), never hostB\'s current address');
  assert.deepEqual(out.pasted, ['/home/dev/.cache/orchestra-paste/shot.png']);
  // No captured target: nothing is uploaded.
  calls.length = 0;
  await runImagePaste(x, 'p1', { kind: 'ssh', host: hostB }, 'ssh-upload', { canType: () => true });
  assert.equal(calls.some((c) => c.cmd === 'ssh_upload_image'), false);
});

test('a late upload never types into a pane whose process, server or focus changed meanwhile', async () => {
  calls.length = 0;
  let release = () => {};
  uploadDelay = new Promise<void>((r) => { release = r; });
  let same = true;
  const { io: x, out } = io();
  const run = runImagePaste(x, 'p1', { kind: 'ssh', host: hostB }, 'ssh-upload', { dest: destA, canType: () => same });
  await new Promise((r) => setTimeout(r, 10));
  same = false; // the pane was reconnected (another launch generation) while the upload ran
  release();
  await run;
  uploadDelay = Promise.resolve();
  assert.deepEqual(out.pasted, [], 'nothing typed into the replacement');
  assert.ok(out.toasts.some((m) => m.includes('/home/dev/.cache/orchestra-paste/shot.png')), 'the path is shown instead');
});

test('local panes and Claude\'s shortcut are checked too after their await', async () => {
  const { io: x, out } = io();
  await runImagePaste(x, 'p1', { kind: 'shell', flavor: 'pwsh' }, 'save-path', { canType: () => false });
  await runImagePaste(x, 'p1', { kind: 'claude' }, 'claude-key', { canType: () => false });
  assert.deepEqual(out.pasted, []);
  assert.deepEqual(out.wrote, []);
  await runImagePaste(x, 'p1', { kind: 'shell', flavor: 'pwsh' }, 'save-path', { canType: () => true });
  await runImagePaste(x, 'p1', { kind: 'claude' }, 'claude-key', { canType: () => true });
  assert.deepEqual(out.pasted, ['C:\\cache\\shot.png']);
  assert.deepEqual(out.wrote, ['\x1bv']);
});

test('the store binds a paste to the pane\'s server and process before uploading', () => {
  const src = readFileSync(new URL('./store.svelte.ts', import.meta.url), 'utf8');
  const part = (a: string, b: string) => src.slice(src.indexOf(a), src.indexOf(b, src.indexOf(a)));
  const paste = part('imagePaste(id: string, clip:', 'private fileDrop(');
  // The file-drop check, before anything is uploaded, and the target fixed then.
  assert.match(paste, /if \(this\.paneDests\.get\(id\) !== dropDest\(h\)\) \{ this\.toast\(t\('imagepaste\.staleDest'/);
  assert.ok(paste.indexOf('dest = uploadDest(h);') > paste.indexOf('this.paneDests.get(id) !== dropDest(h)'));
  assert.match(paste, /const at = this\.typeTicket\(id\);\s+void runImagePaste\(this\.pasteIO, id, target, act, \{ dest, canType: \(\) => this\.canTypeNow\(id, at\) \}\);/);
  // The same process (launch generation), server, tab and focused pane; drops use the same rule.
  const can = part('private canTypeNow(', 'paneOnHostDest(');
  assert.match(can, /at\.gen !== undefined && T\.launchGen\(id\) === at\.gen && this\.paneDests\.get\(id\) === at\.dest/);
  assert.match(can, /this\.activeId === at\.tab && this\.active\.focusId === at\.focus/);
  assert.match(part('private async dropUpload(', 'private dropsOnClose('), /return \{ r, canType: this\.canTypeNow\(id, at\) \};/);
  // A relaunch records its server together with the new process, not while the old one is still attached.
  const go = part('const go = () => {', 'if (h && hostKeyAction(h,');
  const set = go.indexOf('this.setLaunchDest(p.id, dest);');
  assert.ok(go.indexOf('const dest = this.launchDestKey(p);') > go.indexOf('this.refreshSshSpec(p, keep);'), 'what the spec was built for');
  assert.ok(set > go.indexOf('const snap = $state.snapshot(p)') && set < go.indexOf('return T.restart(snap, banner, undefined, ticket.life);'));
  // Every relaunch of a remote pane (account switch, make live, new conversation) records it right before T.restart.
  const restarts = [...src.matchAll(/await T\.restart\(/g)].map((m) => m.index!);
  // (relaunchOn is a local Claude pane: `$state.snapshot(pane)`.)
  const remote = restarts.filter((i) => !src.startsWith('await T.restart($state.snapshot(pane)', i));
  assert.ok(remote.length >= 3, 'the remote relaunch sites (account switch, make live, new conversation)');
  // (The account switch keeps T.restart's answer: `const o = await T.restart(…)`.)
  for (const i of remote) assert.match(src.slice(i - 130, i), /this\.setLaunchDest\((p\.id|id), this\.launchDestKey\(p\)\);\s+(const \w+ = )?$/, src.slice(i - 200, i));
});

test('each launch of a pane\'s process gets a new generation; disposing forgets it', () => {
  // The generation is the pane's current launch id (panelaunch.ts; its behaviour is tested in panelaunch.test.ts): taken by
  // `start` (shared by launch and restart) before anything is awaited, gone when the pane is disposed.
  const src = readFileSync(new URL('./terminals.ts', import.meta.url), 'utf8');
  const part = (a: string, b: string) => src.slice(src.indexOf(a), src.indexOf(b, src.indexOf(a)));
  assert.match(src, /export function launchGen\(id: string\): number \| undefined \{ return launches\.current\(id\)\?\.seq; \}/);
  const start = part('async function start(', 'export function launch(');
  assert.ok(start.indexOf('launches.begin(pane.id, lifeId)') >= 0 && start.indexOf('launches.begin(pane.id, lifeId)') < start.indexOf('be.ptySpawn('));
  assert.match(part('export function launch(', 'export function setOutputTap'), /return start\(pane, lifeId, undefined\);/);
  assert.match(part('export function restart(', 'export function stop('), /return start\(pane, lifeId, /);
  assert.match(part('export function dispose(', 'export function currentGlass'), /const upto = launches\.close\(id\);/);
});
