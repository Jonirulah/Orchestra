import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  baseName, crumbs, errorKey, filterEntries, fmtDate, fmtPerm, fmtSize, joinPath, localBase, parentPath, pct, Queue, resolveClash,
  sftpDest, shellQuote, sortEntries, uniqueName, validName, MAX_RUNNING, deleteTarget, deleteTargetValid, sameDest, dirBase, dirBaseValid,
  nextGen, transferDest, takeDropBase, DROP_REPLY_MS,
} from './sftp.ts';
import type { DirNow, Entry } from './sftp.ts';
import type { Host } from './model.ts';

const e = (name: string, o: Partial<Entry> = {}): Entry => ({ name, size: 0, mtime: 0, perm: 0o100644, isDir: false, isLink: false, ...o });

test('paths: join, go up a level, name and breadcrumbs', () => {
  assert.equal(joinPath('/', 'a'), '/a');
  assert.equal(joinPath('/home/u', 'a b'), '/home/u/a b');
  assert.equal(joinPath('/home/u/', 'x'), '/home/u/x');
  assert.equal(parentPath('/home/u'), '/home');
  assert.equal(parentPath('/home'), '/');
  assert.equal(parentPath('/'), '/');
  assert.equal(parentPath('/a/b/'), '/a');
  assert.equal(parentPath('/C:/Users'), '/C:');
  assert.equal(baseName('/a/b c'), 'b c');
  assert.equal(baseName('/'), '/');
  assert.deepEqual(crumbs('/home/u/año'), [
    { label: '/', path: '/' }, { label: 'home', path: '/home' }, { label: 'u', path: '/home/u' }, { label: 'año', path: '/home/u/año' },
  ]);
  assert.deepEqual(crumbs('/'), [{ label: '/', path: '/' }]);
  assert.equal(localBase('C:\\Users\\me\\Fotos\\'), 'Fotos');
  assert.equal(localBase('C:\\a\\b.txt'), 'b.txt');
});

test('shellQuote: spaces, quotes and safe paths', () => {
  assert.equal(shellQuote('/srv/app/x.log'), '/srv/app/x.log');
  assert.equal(shellQuote('/home/u/a b'), `'/home/u/a b'`);
  assert.equal(shellQuote(`/tmp/it's`), `'/tmp/it'\\''s'`);
  assert.equal(shellQuote('/tmp/$(rm -rf ~)'), `'/tmp/$(rm -rf ~)'`);
  assert.equal(shellQuote('-rf'), `'-rf'`);
  assert.equal(shellQuote('/home/ñandú'), `'/home/ñandú'`);
  assert.equal(shellQuote(''), `''`);
});

test('names: valid and unique', () => {
  assert.ok(validName('año «1».txt'));
  for (const bad of ['', '.', '..', 'a/b', 'a\0b', 'x'.repeat(256)]) assert.ok(!validName(bad), bad);
  assert.equal(uniqueName('a.txt', new Set(['a.txt', 'a (1).txt'])), 'a (2).txt');
  assert.equal(uniqueName('a.txt', new Set()), 'a.txt');
  assert.equal(uniqueName('.bashrc', new Set(['.bashrc'])), '.bashrc (1)');
  assert.equal(uniqueName('Makefile', new Set(['Makefile'])), 'Makefile (1)');
});

test('clash on upload: overwrite, skip, rename', () => {
  const taken = new Set(['r.txt']);
  assert.deepEqual(resolveClash('n.txt', false, null, taken), { name: 'n.txt', overwrite: false });
  assert.deepEqual(resolveClash('r.txt', true, 'overwrite', taken), { name: 'r.txt', overwrite: true });
  assert.deepEqual(resolveClash('r.txt', true, 'rename', taken), { name: 'r (1).txt', overwrite: false });
  assert.equal(resolveClash('r.txt', true, 'skip', taken), null);
  assert.equal(resolveClash('r.txt', true, null, taken), null);
});

test('sorting: folders first, natural, by size and date; filter and hidden files', () => {
  const l = [e('b10.txt', { size: 5, mtime: 3 }), e('b2.txt', { size: 50, mtime: 1 }), e('Zeta', { isDir: true }), e('.env', { size: 1, mtime: 9 }), e('alfa', { isDir: true, isLink: true })];
  assert.deepEqual(sortEntries(l).map((x) => x.name), ['alfa', 'Zeta', '.env', 'b2.txt', 'b10.txt']);
  assert.deepEqual(sortEntries(l, 'size', true).map((x) => x.name), ['Zeta', 'alfa', 'b2.txt', 'b10.txt', '.env']);
  assert.deepEqual(sortEntries(l, 'mtime').filter((x) => !x.isDir).map((x) => x.name), ['b2.txt', 'b10.txt', '.env']);
  assert.deepEqual(filterEntries(l, '', false).map((x) => x.name), ['b10.txt', 'b2.txt', 'Zeta', 'alfa']);
  assert.deepEqual(filterEntries(l, 'B1', true).map((x) => x.name), ['b10.txt']);
  assert.deepEqual(filterEntries(l, 'env', true).map((x) => x.name), ['.env']);
});

test('formats: size, permissions and date', () => {
  assert.equal(fmtSize(0), '0 B');
  assert.equal(fmtSize(1023), '1023 B');
  assert.equal(fmtSize(1536), '1.5 KB');
  assert.equal(fmtSize(50 * 1024 * 1024), '50 MB');
  assert.equal(fmtSize(123.4 * 1024 ** 3), '123 GB');
  assert.equal(fmtPerm(0o040755), 'drwxr-xr-x');
  assert.equal(fmtPerm(0o100644), '-rw-r--r--');
  assert.equal(fmtPerm(0o120777), 'lrwxrwxrwx');
  assert.equal(fmtPerm(0o104755), '-rwsr-xr-x');
  assert.equal(fmtPerm(0o041777), 'drwxrwxrwt');
  assert.match(fmtDate(1_700_000_000), /^2023-11-1[45] \d\d:\d\d$/);
  assert.equal(fmtDate(0), '');
});

test('Rust errors → keys', () => {
  assert.deepEqual(errorKey('E_NOFILE: /x'), { key: 'files.err.nofile', detail: '/x' });
  assert.equal(errorKey('Error: E_HOSTKEY: host key not trusted yet').key, 'files.err.hostkey');
  assert.equal(errorKey('E_CANCEL').key, 'files.err.cancel');
  assert.deepEqual(errorKey('SFTP is not enabled on this server'), { key: 'files.err.other', detail: 'SFTP is not enabled on this server' });
});

test('destination from a saved host: only the secret\'s NAME', () => {
  const h = { id: 'h1', name: 'web', host: 'web.example', user: 'u', port: 2222, authMethod: 'password', hasPassword: true, proxyJump: ' j@b ', tags: [] } as unknown as Host;
  const d = sftpDest(h);
  assert.equal(d.host, 'web.example');
  assert.equal(d.port, 2222);
  assert.equal(d.jump, 'j@b');
  assert.ok(d.secretKey?.startsWith('host:'));
  assert.equal(d.identitiesOnly, false);
  assert.equal(sftpDest({ ...h, port: undefined, authMethod: 'agent', proxyJump: '' } as unknown as Host).port, 22);
});

test('queue: parallel limit, progress, speed, cancel, retry and finish', () => {
  const q = new Queue();
  const mk = (n: string) => q.add({ id: `id-${n}`, dir: 'up', hostId: 'h', hostName: 'web', dest: { host: 'web', port: 22, identitiesOnly: false }, name: n, local: `C:\\${n}`, remoteDir: '/srv' }, 0);
  for (const n of ['a', 'b', 'c', 'd']) mk(n);
  const s1 = q.startable(0);
  assert.equal(s1.length, MAX_RUNNING);
  assert.equal(q.get('id-d')!.state, 'queued');
  q.progress({ id: 'id-a', done: 0, total: 1000, state: 'run' }, 0);
  q.progress({ id: 'id-a', done: 500, total: 1000, state: 'run' }, 1000);
  assert.equal(q.get('id-a')!.speed, 500);
  assert.equal(pct(q.get('id-a')!), 50);
  assert.deepEqual(q.summary(), { active: 4, done: 500, total: 1000, pct: 50 });
  // Cancelling a running one notifies Rust; a queued one doesn't.
  assert.equal(q.cancel('id-b'), true);
  assert.equal(q.cancel('id-d'), false);
  assert.equal(q.get('id-d')!.state, 'cancelled');
  // Late notices from a cancelled one don't bring it back.
  q.progress({ id: 'id-b', done: 10, total: 100, state: 'run' }, 1100);
  assert.equal(q.get('id-b')!.state, 'cancelled');
  // Finish and error.
  q.progress({ id: 'id-a', done: 1000, total: 1000, state: 'done', path: null }, 2000);
  assert.equal(q.get('id-a')!.state, 'done');
  assert.equal(pct(q.get('id-a')!), 100);
  q.progress({ id: 'id-c', done: 3, total: 9, state: 'error', error: 'E_DENIED: /srv/c' }, 2000);
  assert.equal(q.get('id-c')!.error, 'E_DENIED: /srv/c');
  // A late notice after finishing changes nothing.
  q.progress({ id: 'id-a', done: 5, total: 1000, state: 'run' }, 2100);
  assert.equal(q.get('id-a')!.state, 'done');
  // Retry: new id, back to the queue and starts.
  const r = q.retry('id-c', 3000)!;
  assert.notEqual(r.id, 'id-c');
  assert.equal(r.state, 'queued');
  assert.equal(q.retry('id-a'), undefined);
  assert.deepEqual(q.startable(3000).map((x) => x.name), ['c']);
  q.clearFinished();
  assert.deepEqual(q.items.map((x) => x.name), ['c']);
});

// ---------- a delete confirmation acts where it was asked (audit P-01) ----------

const destA = { host: 'a.example', port: 22, user: 'dev', identitiesOnly: false };

/** What the drawer shows: host h1, listed from destA, folder /srv/one, listing 4, nothing loading. */
const shown = (o: Partial<DirNow> = {}): DirNow => ({ hostId: 'h1', listed: { ...destA }, now: { ...destA, secretKey: 'k' }, dir: '/srv/one', gen: 4, loading: false, ...o });

test('an action\'s base fixes host, listed server, folder and listing when it starts', () => {
  const b = dirBase(shown());
  assert.deepEqual(b, { hostId: 'h1', dest: destA, dir: '/srv/one', gen: 4 });
  assert.equal(dirBase(shown({ loading: true })), null, 'not while a listing is loading');
  assert.equal(dirBase(shown({ dir: '' })), null, 'not outside a folder');
  assert.equal(dirBase(shown({ hostId: undefined })), null, 'not without a host');
  assert.equal(dirBase(shown({ listed: null })), null, 'not before anything was listed');
  // The host was edited to another server while this listing is on screen: nothing acts on it (Refresh lists the new one).
  assert.equal(dirBase(shown({ now: { ...destA, host: 'b.example' } })), null);
  assert.equal(dirBase(shown({ now: undefined })), null, 'the host was removed');
});

test('a delete confirmation fixes its base and names when it opens', () => {
  const names = ['build'];
  const listed = { ...destA };
  const d = deleteTarget(dirBase(shown({ listed })), names);
  assert.deepEqual(d, { hostId: 'h1', dest: destA, dir: '/srv/one', gen: 4, names: ['build'] });
  names.push('src'); // the selection changes afterwards: the confirmation does not
  assert.deepEqual(d?.names, ['build']);
  assert.notEqual(d?.dest, listed, 'a copy, not the live object');
  assert.equal(deleteTarget(dirBase(shown({ loading: true })), ['x']), null, 'not while a listing is loading');
  assert.equal(deleteTarget(dirBase(shown()), []), null, 'not with nothing selected');
  assert.equal(deleteTarget(null, ['x']), null);
});

test('an action runs only on the same host, server, folder and listing', () => {
  const b = dirBase(shown())!;
  const d = deleteTarget(b, ['build'])!;
  for (const ok of [b, d]) {
    const valid = (v: DirNow) => (ok === d ? deleteTargetValid(d, v) : dirBaseValid(b, v));
    assert.equal(valid(shown()), true);
    // A refresh of the same folder under way does not stop it (a rename committed while an upload's refresh runs).
    assert.equal(valid(shown({ loading: true })), true);
    // Navigated to another folder with a folder of the same name: refused (the bug was deleting /srv/two/build).
    assert.equal(valid(shown({ dir: '/srv/two' })), false);
    // Away and back to the same folder: another listing (gen), refused.
    assert.equal(valid(shown({ gen: 5 })), false);
    assert.equal(valid(shown({ hostId: 'h2' })), false, 'another host');
    assert.equal(valid(shown({ hostId: undefined })), false, 'the drawer closed');
    assert.equal(valid(shown({ now: undefined })), false, 'the host was removed');
    assert.equal(valid(shown({ now: { ...destA, host: 'b.example' } })), false, 'the host was edited to another address');
    assert.equal(valid(shown({ now: { ...destA, user: 'root' } })), false, 'another user');
    assert.equal(valid(shown({ now: { ...destA, jump: 'bastion' } })), false, 'a jump host added');
    // The other server was listed (Refresh after the edit) and the host points there: still not where it was asked.
    const b2 = { ...destA, host: 'b.example' };
    assert.equal(valid(shown({ listed: b2, now: b2 })), false);
  }
  assert.equal(deleteTargetValid({ ...d, names: [] }, shown()), false);
});

test('the listing generation changes only when another folder or server replaces the one on screen', () => {
  assert.equal(nextGen(3, { dest: destA, dir: '/srv' }, { dest: { ...destA, secretKey: 'k' }, dir: '/srv' }), 3, 'a refresh');
  assert.equal(nextGen(3, { dest: destA, dir: '/srv' }, { dest: destA, dir: '/srv/x' }), 4);
  assert.equal(nextGen(3, { dest: destA, dir: '/srv' }, { dest: { ...destA, port: 2222 }, dir: '/srv' }), 4);
  assert.equal(nextGen(3, { dest: null, dir: '' }, { dest: destA, dir: '/srv' }), 4, 'the first listing');
});

test('sameDest compares the server, not how to log in to it', () => {
  assert.equal(sameDest(destA, { ...destA }), true);
  assert.equal(sameDest(destA, { ...destA, port: 2222 }), false);
  assert.equal(sameDest(destA, { ...destA, user: undefined }), false);
  assert.equal(sameDest(destA, { ...destA, identity: 'C:/k/id' }), false);
  assert.equal(sameDest(destA, { ...destA, identitiesOnly: true }), false);
  assert.equal(sameDest(destA, { ...destA, jump: 'bastion' }), false);
  // A password saved to the vault while the confirmation is open, or the dialog label: still the same server.
  assert.equal(sameDest(destA, { ...destA, secretKey: 'k' }), true);
  assert.equal(sameDest(destA, { ...destA, hostId: 'h1' }), true);
});

test('the Files drawer deletes from the target it captured, never from the folder now on screen', () => {
  const src = readFileSync(new URL('../components/FilesDrawer.svelte', import.meta.url), 'utf8');
  const fn = src.slice(src.indexOf('async function doDelete()'), src.indexOf('function editSel()'));
  assert.ok(fn.includes('if (!deleteTargetValid(c, cur))'), 'checked again before it runs');
  assert.ok(fn.includes('sb.sftpRemove(c.dest, c.dir, c.names)'), fn);
  assert.ok(!/sftpRemove\([^)]*\bpath\b/.test(fn), 'not the mutable `path`');
  // Opening a confirmation goes through deleteTarget on the current base, from the button and from the Delete key.
  assert.ok(!src.includes('confirmDel = sel.map('), 'no bare name list');
  assert.match(src, /confirmDel = deleteTarget\(base, sel\.map\(\(e\) => e\.name\)\)/);
  assert.match(src, /const base = \$derived\(dirBase\(cur\)\)/);
  // Only navigation holds actions back (a refresh of the same folder doesn't): `navigating` is set by non-refresh loads.
  assert.match(src, /const cur = \$derived<DirNow>\(\{ hostId: view\?\.hostId, listed, now: nowDest, dir: path, gen, loading: navigating \}\)/);
  // Going to another folder starts a new listing and drops a pending delete, rename or new folder.
  const load = src.slice(src.indexOf('async function load('), src.indexOf('/** A pending delete'));
  assert.match(load, /if \(!keepSel\) \{ gen\+\+; dropPending\(\); \}\s+navigating = !keepSel;/);
  assert.match(load, /if \(keepSel && listed && !sameDest\(listed, d\)\) keepSel = false;/, 'a refresh onto another server is navigation');
  assert.match(load, /const g = nextGen\(gen, \{ dest: listed, dir: path \}, \{ dest: d, dir: l\.path \}\);/);
  assert.match(load, /listed = d;/, 'the target the listing was fetched with, captured before the request');
  assert.ok(load.indexOf('const d = sftpDest(h);') < load.indexOf('await sb.sftpList(d, p)'));
  assert.match(src, /function dropPending\(\) \{ confirmDel = null; renaming = null; renameBase = null; creating = false; newBase = null;/);
  // The mutating buttons wait for the listing; the confirmation names the folder.
  assert.match(src, /disabled=\{!sel\.length \|\| loading\} onclick=\{askDelete\}/);
  assert.match(src, /disabled=\{sel\.length !== 1 \|\| loading\} onclick=\{startRename\}/);
  assert.match(src, /disabled=\{!path \|\| loading\} onclick=\{startNew\}/);
  assert.match(src, /t\('files\.delWhere', \{ dir: confirmDel\.dir/);
});

test('rename, new folder, uploads, downloads and the editor act on the base they started on (audit P-01)', () => {
  const src = readFileSync(new URL('../components/FilesDrawer.svelte', import.meta.url), 'utf8');
  const part = (a: string, b: string) => src.slice(src.indexOf(a), src.indexOf(b, src.indexOf(a)));
  const ren = part('async function commitRename()', 'function startNew()');
  assert.match(ren, /if \(!dirBaseValid\(b, cur\)\)/);
  assert.match(ren, /sb\.sftpRename\(b\.dest, b\.dir, from, to\)/);
  assert.ok(!/sftpRename\([^)]*\bpath\b/.test(ren) && !ren.includes('sftpDest(host)'), 'not the live folder or host');
  assert.match(part('function startRename()', 'async function commitRename()'), /const b = base;\s+if \(sel\.length !== 1 \|\| !b\) return;\s+renameBase = b;/);
  const mk = part('async function commitNew()', 'function askDelete()');
  assert.match(mk, /if \(!dirBaseValid\(b, cur\)\)/);
  assert.match(mk, /sb\.sftpMkdir\(b\.dest, b\.dir, n\)/);
  assert.ok(!mk.includes('sftpDest(host)') && !/sftpMkdir\([^)]*\bpath\b/.test(mk));
  assert.match(part('function startNew()', 'async function commitNew()'), /const b = base;\s+if \(!b\) return;\s+newBase = b;/);
  // Uploads: the base is taken at the click / drop, before any await, and rechecked after every clash question.
  const up = part('async function uploadPaths(', 'async function pickUpload()');
  assert.match(up, /if \(!dirBaseValid\(b, cur\)\) \{ opMsg = t\('files\.opStale'\); return; \}[\s\S]*await askClash[\s\S]*if \(!dirBaseValid\(b, cur\)\)/);
  assert.match(up, /files\.upload\(b\.hostId, b\.dest, paths\[i\], b\.dir, res\.name, res\.overwrite\)/);
  assert.match(src, /async function pickUpload\(\) \{ const b = base; if \(!b\) \{ noBase\(\); return; \} const p = await sb\.sftpPick\(false\);/);
  assert.match(src, /\{ dropBases\.push\(\{ base, at: Date\.now\(\) \}\); wv\.postMessageWithAdditionalObjects\(/);
  assert.match(src, /files\.onDrop = \(paths\) => void uploadPaths\(paths, takeDropBase\(dropBases, Date\.now\(\)\)\);/);
  // Downloads and the editor: the listed server, not the host's current one.
  assert.match(src, /files\.download\(base\.hostId, base\.dest, joinPath\(base\.dir, e\.name\), e\.name\)/);
  assert.match(src, /files\.download\(b\.hostId, b\.dest, joinPath\(b\.dir, e\.name\), e\.name\)/);
  assert.match(src, /editing = \{ hostId: b\.hostId, dest: b\.dest, path: joinPath\(b\.dir, name\) \}/);
  assert.match(src, /<FileEditor dest=\{target\.dest\} stale=\{!nowDest \|\| !sameDest\(nowDest, target\.dest\)\}/);
  assert.ok(!src.includes('dest={sftpDest(host)}'));
  // Automatic reloads never list another server by themselves; typing paths into the pane needs the pane on the listed server.
  assert.match(src, /async function refresh\(\): Promise<void> \{ if \(!moved && path && !navigating\) await load\(path, true\); \}/);
  const paste = part('function pastePaths()', 'function askClash(');
  assert.match(paste, /if \(!base\) \{ noBase\(\); return; \}\s+if \(!app\.paneOnHostDest\(pane\.id, host\)\)/);
  // A pending "already exists" question is answered Skip when the listing goes (its upload then stops).
  assert.match(src, /function dropPending\(\) \{[^}]*if \(clash\) answerClash\('skip'\); \}/);
});

test('the editor refuses a save once its host points elsewhere, and never writes in place silently (audit P-21)', () => {
  const src = readFileSync(new URL('../components/FileEditor.svelte', import.meta.url), 'utf8');
  const fn = src.slice(src.indexOf('async function save('), src.indexOf('function focusMe('));
  assert.ok(fn.indexOf("if (stale) {") >= 0 && fn.indexOf("if (stale) {") < fn.indexOf('sb.sftpWriteText('), 'checked before sending');
  assert.match(fn, /sb\.sftpWriteText\(dest, f\.path, fromEditor\(sent, eol\), f\.bom, f\.sha256, force, f\.perm, inPlaceAllowed\(app\.settings\.sftpAtomicOnly, files\.inPlaceOk, key\)\)/);
  // Accepting the warning remembers the server only when "atomic saves only" is off, and only in memory.
  assert.match(fn, /if \(inPlace && !app\.settings\.sftpAtomicOnly\) files\.inPlaceOk\.add\(key\);/);
  assert.match(fn, /if \(app\.settings\.sftpAtomicOnly\) \{ notAtomic = null; msg = /);
  assert.match(src, /onclick=\{\(\) => void save\(na\.force, true\)\}/);
});

// ---------- transfers keep the server they were asked for (audit P-02) ----------

test('a transfer runs or retries only while its host still resolves to the server it was asked for', () => {
  const x = { dest: { ...destA } };
  const now = { ...destA, secretKey: 'host:h1:password', hostId: 'h1' };
  // Same server (a password saved since then): runs, with the CURRENT target (its vault entry name).
  assert.equal(transferDest(x, now), now);
  // Edited to another server, user, port, key or jump host: never sent there with the old folder and overwrite choice.
  for (const d of [{ host: 'b.example' }, { user: 'root' }, { port: 2222 }, { identity: 'C:/k/other' }, { jump: 'bastion' }]) {
    assert.equal(transferDest(x, { ...destA, ...d }), null, JSON.stringify(d));
  }
  assert.equal(transferDest(x, undefined), null, 'the host was removed');
});

test('the queue checks the destination when a transfer starts and before a retry, and records it at creation', () => {
  const src = readFileSync(new URL('./files.svelte.ts', import.meta.url), 'utf8');
  const part = (a: string, b: string) => src.slice(src.indexOf(a), src.indexOf(b, src.indexOf(a)));
  const pump = part('private pump()', 'private progress(');
  assert.match(pump, /const d = transferDest\(x, sftpDest\(h\)\);\s+if \(!d\) \{ fail\('E_DESTCHANGED'\); continue; \}/);
  assert.match(pump, /sb\.sftpUpload\(x\.id, d,/);
  assert.match(pump, /sb\.sftpDownload\(x\.id, d,/);
  assert.ok(!pump.includes('const d = sftpDest(h)'), 'not the host\'s current target unchecked');
  const retry = part('  retry(id: string)', 'clearFinished()');
  assert.ok(retry.indexOf('if (!this.retryable(x))') >= 0 && retry.indexOf('if (!this.retryable(x))') < retry.indexOf('this.gesture('), 'refused before anything else');
  assert.ok(retry.indexOf('this.q.retry(id)') > retry.indexOf('if (!this.retryable(x))'));
  assert.match(part('  upload(hostId', 'async download('), /const h = this\.still\(hostId, dest\);[\s\S]*dest: \{ \.\.\.dest \}/);
  const down = part('async download(', 'retryable(x');
  assert.ok(down.indexOf('const h = this.still(hostId, dest);') > down.indexOf('await sb.sftpPick(true)'), 'checked after the folder picker');
  assert.match(down, /dest: \{ \.\.\.dest \}/);
});

test('each drop on the drawer gets its own base, and one Rust never answered expires', () => {
  const a = dirBase(shown())!, b = dirBase(shown({ gen: 5 }))!;
  const q = [{ base: a, at: 0 }, { base: b, at: 100 }];
  assert.equal(takeDropBase(q, 200), a, 'in order');
  assert.equal(takeDropBase(q, 300), b);
  assert.equal(takeDropBase(q, 400), null, 'nothing queued: nothing uploaded');
  // The first drop got no reply (Rust found no paths): its base expires, the second drop's paths keep their own base.
  const q2 = [{ base: a, at: 0 }, { base: b, at: DROP_REPLY_MS + 10 }];
  assert.equal(takeDropBase(q2, DROP_REPLY_MS + 20), b);
  assert.equal(q2.length, 0);
});

test('downloads and uploads are refused at creation when the host already points elsewhere', () => {
  const src = readFileSync(new URL('./files.svelte.ts', import.meta.url), 'utf8');
  const still = src.slice(src.indexOf('private still('), src.indexOf('upload(hostId'));
  assert.match(still, /return h && sameDest\(sftpDest\(h\), dest\) \? h : undefined;/);
});
