// The scratch folders of the end-to-end scripts (scripts/e2e-workdir.mjs): a folder given by mistake is refused before
// anything is made or deleted, and the only folders deleted are the script's own children with their marker. Every folder
// these tests make or delete is under a fresh temp folder; home and the repository are only ever passed as stand-ins.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { MARK, REPO, makeWorkDir, ownedProblem, parentProblem, pruneWorkDirs, removeWorkDir } from './e2e-workdir.mjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const WIN = process.platform === 'win32';
const S = 'unit';
const dead = () => false;

/** A temp sandbox with a stand-in home and repository; `fn` gets its paths. */
function sandbox(fn) {
  const tmp = fs.realpathSync.native(fs.mkdtempSync(path.join(os.tmpdir(), 'orch-e2e-workdir-')));
  const home = path.join(tmp, 'home');
  const repo = path.join(tmp, 'repo');
  fs.mkdirSync(home);
  fs.mkdirSync(repo);
  try { return fn({ tmp, home, repo, opts: { home, repo } }); } finally { fs.rmSync(tmp, { recursive: true, force: true }); }
}
const tree = (d) => (fs.existsSync(d) ? fs.readdirSync(d, { recursive: true }).map(String).sort() : null);
/** A folder that looks like a signed-in account, with a plain name (no ".claude" in it to give it away). */
function account(dir) {
  fs.mkdirSync(path.join(dir, 'projects'), { recursive: true });
  fs.writeFileSync(path.join(dir, '.credentials.json'), '{"secret":1}');
  fs.writeFileSync(path.join(dir, '.claude.json'), '{}');
}
const link = (target, at) => fs.symlinkSync(target, at, WIN ? 'junction' : 'dir');

test('a new child with its marker is made in the scratch folder, which is made when missing and never deleted', () => sandbox(({ tmp, opts }) => {
  const parent = path.join(tmp, 'scratch', 'deeper');
  const a = makeWorkDir(parent, S, opts);
  assert.equal(path.dirname(a.dir), parent);
  assert.match(path.basename(a.dir), /^orchestra-e2e-unit-[0-9a-f]{12}$/);
  const mark = JSON.parse(fs.readFileSync(path.join(a.dir, MARK), 'utf8'));
  assert.deepEqual([mark.owner, mark.script, mark.name, mark.pid], ['orchestra-e2e', S, path.basename(a.dir), process.pid]);
  assert.equal(ownedProblem(a.dir, S, parent), '');
  // A second run beside a first that is still going (this process): a new folder, the first one kept.
  fs.writeFileSync(path.join(a.dir, 'result.json'), '{}');
  const b = makeWorkDir(parent, S, opts);
  assert.notEqual(b.dir, a.dir);
  assert.equal(fs.existsSync(path.join(a.dir, 'result.json')), true);
  assert.equal(b.left.length, 1);
  assert.match(b.left[0].why, /may still be going/);
  // Its own folder is deleted when asked; the parent stays.
  removeWorkDir(b.dir, S, parent);
  assert.equal(fs.existsSync(b.dir), false);
  assert.equal(fs.existsSync(parent), true);
}));

test('refused scratch folders: roots, home, the repository, account and configuration folders', () => sandbox(({ tmp, home, repo, opts }) => {
  const root = path.parse(tmp).root;
  assert.match(parentProblem(root, opts), /root of a drive/);
  assert.match(parentProblem('', opts), /no scratch folder/);
  assert.match(parentProblem(home, opts), /home folder or contains it/);
  assert.match(parentProblem(tmp, opts), /home folder or contains it/); // an ancestor of home (C:\Users)
  assert.match(parentProblem(repo, opts), /in the repository/);
  assert.match(parentProblem(path.join(repo, 'out'), opts), /in the repository/);
  for (const name of ['.claude', '.claude-x', '.claude2', '.codex', '.codex-test', '.gemini', '.antigravity-zz', '.ssh', '.config']) {
    assert.match(parentProblem(path.join(tmp, 'w', name, 'sub'), opts), /accounts or configuration/, name);
  }
  assert.equal(parentProblem(path.join(tmp, 'w', 'claude-notes'), opts), '');
  if (WIN) {
    assert.match(parentProblem('C:scratch', opts), /full path/);
    assert.match(parentProblem('\\\\localhost\\C$\\Temp\\scratch', opts), /not a share or device path/);
    assert.match(parentProblem('\\\\?\\C:\\Temp\\scratch', opts), /not a share or device path/);
    assert.match(parentProblem(path.join(tmp, 'w', 'scratch.'), opts), /ends with a dot or a space/);
    assert.match(parentProblem(path.join(tmp, 'w ', 'scratch'), opts), /ends with a dot or a space/);
  }
  // Inside another git working tree (a clone, a project): refused, so results are not committed by mistake.
  const clone = path.join(tmp, 'clone');
  fs.mkdirSync(path.join(clone, '.git'), { recursive: true });
  assert.match(parentProblem(path.join(clone, 'out', 'e2e'), opts), /inside a git repository/);
  assert.match(parentProblem(clone, opts), /inside a git repository/);
  // A repository of the home folder itself (dotfiles) does not refuse everything under home.
  fs.mkdirSync(path.join(home, '.git'));
  assert.equal(parentProblem(path.join(home, 'scratch'), opts), '');
  fs.rmSync(path.join(home, '.git'), { recursive: true });
  // The real ones, with the real defaults.
  assert.match(parentProblem(os.homedir()), /home folder/);
  assert.match(parentProblem(REPO), /in the repository/);
  assert.match(parentProblem(path.join(HERE, 'fixtures')), /in the repository/);
  // Nothing was made for any of them.
  assert.equal(fs.existsSync(path.join(tmp, 'w')), false);
}));

test('the arguments the wrong way round: the account folder is refused as the scratch folder and left as it was', () => sandbox(({ tmp, opts }) => {
  const acc = path.join(tmp, 'test-account'); // a plain name: only its files and the other argument give it away
  account(acc);
  const before = tree(acc);
  const scratch = path.join(tmp, 'scratch');
  // As the other argument names it…
  assert.match(parentProblem(acc, { ...opts, avoid: [scratch, acc] }), /account folder given to this script/);
  // …and by what is in it, even when the swap put a scratch path in the account slot.
  assert.match(parentProblem(acc, { ...opts, avoid: [scratch] }), /looks like an account folder/);
  assert.throws(() => makeWorkDir(acc, S, { ...opts, avoid: [scratch] }), /looks like an account folder/);
  assert.throws(() => makeWorkDir(path.join(acc, 'projects'), S, { ...opts, avoid: [acc] }), /account folder given/);
  for (const name of ['auth.json', 'oauth_creds.json', 'google_accounts.json']) {
    const d = path.join(tmp, `acc-${name}`);
    fs.mkdirSync(d);
    fs.writeFileSync(path.join(d, name), '{}');
    assert.match(parentProblem(d, opts), /looks like an account folder/, name);
  }
  assert.deepEqual(tree(acc), before);
  assert.equal(fs.existsSync(scratch), false);
  // Account and scratch folders side by side under one test folder is fine: nothing of the parent is deleted.
  assert.equal(parentProblem(scratch, { ...opts, avoid: [acc] }), '');
}));

test('a folder with somebody else\'s files: usable as a parent, never deleted', () => sandbox(({ tmp, opts }) => {
  const project = path.join(tmp, 'project');
  fs.mkdirSync(path.join(project, 'src'), { recursive: true });
  fs.writeFileSync(path.join(project, 'thesis.txt'), 'years of work');
  const before = tree(project);
  const run = makeWorkDir(project, S, { ...opts, isAlive: dead });
  assert.deepEqual(tree(project).filter((f) => !f.startsWith('orchestra-e2e-')), before);
  assert.match(ownedProblem(project, S), /name is not that of a scratch folder/);
  assert.throws(() => removeWorkDir(project, S), /not deleted/);
  // Named like one but without the marker, or with one of another folder or script: left alone too.
  const fake = path.join(project, 'orchestra-e2e-unit-00000000beef');
  fs.mkdirSync(fake);
  fs.writeFileSync(path.join(fake, 'notes.txt'), 'mine');
  assert.match(ownedProblem(fake, S, project), /no ownership marker/);
  fs.copyFileSync(path.join(run.dir, MARK), path.join(fake, MARK)); // copied from another folder
  assert.match(ownedProblem(fake, S, project), /not of this folder/);
  assert.match(ownedProblem(run.dir, 'other', project), /not that of a scratch folder of other/);
  const mark = JSON.parse(fs.readFileSync(path.join(run.dir, MARK), 'utf8'));
  fs.writeFileSync(path.join(fake, MARK), JSON.stringify({ ...mark, name: path.basename(fake), script: 'other' })); // another script's
  assert.match(ownedProblem(fake, S, project), /not of this folder and unit/);
  fs.writeFileSync(path.join(fake, MARK), JSON.stringify({ ...mark, name: path.basename(fake), owner: 'someone' }));
  assert.match(ownedProblem(fake, S, project), /not of this folder and unit/);
  fs.writeFileSync(path.join(fake, MARK), 'not json');
  assert.match(ownedProblem(fake, S, project), /cannot be read/);
  fs.rmSync(path.join(fake, MARK));
  fs.mkdirSync(path.join(fake, MARK)); // a folder in place of the marker
  assert.match(ownedProblem(fake, S, project), /no ownership marker/);
  const pr = pruneWorkDirs(project, S, { isAlive: dead });
  assert.deepEqual(pr.removed, [run.dir]);
  assert.deepEqual(pr.left.map((l) => l.dir), [fake]);
  assert.equal(fs.readFileSync(path.join(fake, 'notes.txt'), 'utf8'), 'mine');
  assert.equal(fs.readFileSync(path.join(project, 'thesis.txt'), 'utf8'), 'years of work');
  // A child that is not directly in the scratch folder given is not its own.
  const nested = makeWorkDir(path.join(project, 'src'), S, opts);
  assert.match(ownedProblem(nested.dir, S, project), /not directly in the scratch folder/);
}));

test('links: a junction or symbolic link is never a parent, never deleted, and its target stays', () => sandbox(({ tmp, opts }) => {
  const target = path.join(tmp, 'precious');
  fs.mkdirSync(target);
  fs.writeFileSync(path.join(target, 'keep.txt'), 'keep');
  const parent = path.join(tmp, 'scratch');
  fs.mkdirSync(parent);
  // A link given as the scratch folder.
  const asParent = path.join(tmp, 'link-parent');
  link(target, asParent);
  assert.match(parentProblem(asParent, opts), /is a link/);
  assert.throws(() => makeWorkDir(asParent, S, opts), /is a link/);
  // A link to a real folder that carries a valid marker, planted where a child would be: not followed, not deleted.
  const run = makeWorkDir(parent, S, { ...opts, prune: false });
  const decoy = path.join(tmp, 'decoy');
  fs.mkdirSync(decoy);
  const asChild = path.join(parent, 'orchestra-e2e-unit-00000000cafe');
  fs.writeFileSync(path.join(decoy, MARK), JSON.stringify({ owner: 'orchestra-e2e', script: S, name: path.basename(asChild), pid: 1 }));
  fs.writeFileSync(path.join(decoy, 'keep.txt'), 'keep');
  link(decoy, asChild);
  assert.match(ownedProblem(asChild, S, parent), /is a link/);
  assert.throws(() => removeWorkDir(asChild, S, parent), /not deleted/);
  const pr = pruneWorkDirs(parent, S, { keep: run.dir, isAlive: dead });
  assert.deepEqual(pr.removed, []);
  assert.equal(fs.readFileSync(path.join(decoy, 'keep.txt'), 'utf8'), 'keep');
  // A parent reached through a link higher up (its real place is checked too): inside the repository.
  const viaLink = path.join(tmp, 'link-to-repo');
  link(opts.repo, viaLink);
  assert.match(parentProblem(path.join(viaLink, 'sub'), opts), /in the repository/);
  // A link inside an own folder: deleting the folder removes the link, not what it points at.
  link(target, path.join(run.dir, 'j'));
  removeWorkDir(run.dir, S, parent);
  assert.equal(fs.existsSync(run.dir), false);
  assert.equal(fs.readFileSync(path.join(target, 'keep.txt'), 'utf8'), 'keep');
}));

test('a run that was interrupted: its folder is deleted by the next run; one still going is kept', () => sandbox(({ tmp, opts }) => {
  const parent = path.join(tmp, 'scratch');
  const old = makeWorkDir(parent, S, { ...opts, prune: false });
  fs.writeFileSync(path.join(old.dir, 'result.json'), '{}');
  const other = makeWorkDir(parent, 'other', { ...opts, prune: false });
  const mark = JSON.parse(fs.readFileSync(path.join(old.dir, MARK), 'utf8'));
  // The process is gone (a pid that is no process): the next run deletes its folder, and only that one.
  fs.writeFileSync(path.join(old.dir, MARK), JSON.stringify({ ...mark, pid: 0x7ffffff0 }));
  const next = makeWorkDir(parent, S, opts);
  assert.deepEqual(next.removed, [old.dir]);
  assert.equal(fs.existsSync(old.dir), false);
  assert.equal(fs.existsSync(other.dir), true, 'a folder of another script is not touched');
  assert.equal(fs.existsSync(next.dir), true);
  // A marker without a usable pid: not known to be over, so kept (only the real check of the process says "dead").
  const odd = makeWorkDir(parent, S, { ...opts, prune: false });
  fs.writeFileSync(path.join(odd.dir, MARK), JSON.stringify({ ...mark, name: path.basename(odd.dir), pid: 'x' }));
  const after = makeWorkDir(parent, S, opts);
  assert.equal(fs.existsSync(odd.dir), true);
  assert.match(after.left.find((l) => l.dir === odd.dir)?.why ?? '', /may still be going/);
  // A run still going (its pid alive): kept, and said why.
  const going = makeWorkDir(parent, S, { ...opts, isAlive: () => true });
  assert.equal(fs.existsSync(next.dir), true);
  assert.match(going.left.find((l) => l.dir === next.dir)?.why ?? '', /may still be going/);
}));

test('the folders of a script whose name starts like another one\'s are not taken for its own', () => sandbox(({ tmp, opts }) => {
  const parent = path.join(tmp, 'scratch');
  const ui = makeWorkDir(parent, 'unit-ui', { ...opts, prune: false });
  const mark = path.join(ui.dir, MARK);
  fs.writeFileSync(mark, JSON.stringify({ ...JSON.parse(fs.readFileSync(mark, 'utf8')), pid: 0x7ffffff0 }));
  assert.match(ownedProblem(ui.dir, S, parent), /not that of a scratch folder of unit/);
  const run = makeWorkDir(parent, S, opts);
  assert.deepEqual([run.removed, run.left], [[], []]);
  assert.equal(fs.existsSync(ui.dir), true);
}));

/** A process working in `cwd` (which Windows then refuses to delete), once it says it is running there. */
async function holder(cwd) {
  const child = spawn(process.execPath, ['-e', "console.log('ready'); setTimeout(() => {}, 60000)"], { cwd, stdio: ['ignore', 'pipe', 'ignore'], windowsHide: true });
  await new Promise((r, j) => { child.stdout.once('data', r); child.once('exit', () => j(new Error('the holder exited'))); });
  return child;
}
const stop = async (child) => { if (child && child.exitCode === null && child.signalCode === null) { const gone = new Promise((r) => child.once('exit', r)); child.kill(); await gone; } };

test('a run folder that is itself in use keeps its marker after a failed delete', { skip: !WIN && 'Windows locks a folder that a process works in' }, async () => {
  const tmp = fs.realpathSync.native(fs.mkdtempSync(path.join(os.tmpdir(), 'orch-e2e-workdir-')));
  const opts = { home: path.join(tmp, 'home'), repo: path.join(tmp, 'repo') };
  let child;
  try {
    const parent = path.join(tmp, 'scratch');
    const old = makeWorkDir(parent, S, { ...opts, prune: false });
    fs.writeFileSync(path.join(old.dir, 'result.json'), '{}');
    child = await holder(old.dir);
    const first = pruneWorkDirs(parent, S, { isAlive: dead });
    assert.deepEqual(first.removed, []);
    assert.equal(ownedProblem(old.dir, S, parent), '', 'still marked, so still its own');
    await stop(child);
    assert.deepEqual(pruneWorkDirs(parent, S, { isAlive: dead }).removed, [old.dir]);
  } finally {
    await stop(child);
    fs.rmSync(tmp, { recursive: true, force: true, maxRetries: 8, retryDelay: 200 });
  }
});

test('a folder still in use by what an interrupted run left running keeps its marker, and goes on a later run', { skip: !WIN && 'Windows locks a folder that a process works in' }, async () => {
  const tmp = fs.realpathSync.native(fs.mkdtempSync(path.join(os.tmpdir(), 'orch-e2e-workdir-')));
  const opts = { home: path.join(tmp, 'home'), repo: path.join(tmp, 'repo') };
  let child;
  try {
    const parent = path.join(tmp, 'scratch');
    const old = makeWorkDir(parent, S, { ...opts, prune: false });
    fs.mkdirSync(path.join(old.dir, 'repo'));
    fs.writeFileSync(path.join(old.dir, 'result.json'), '{}');
    // The app of that run is still going, working in its folder (Ctrl+C skipped the script's own clean-up).
    child = await holder(path.join(old.dir, 'repo'));
    const first = pruneWorkDirs(parent, S, { isAlive: dead });
    assert.deepEqual(first.removed, []);
    assert.equal(first.left.length, 1);
    assert.equal(fs.existsSync(path.join(old.dir, MARK)), true, 'the marker stays while the folder cannot go');
    assert.equal(ownedProblem(old.dir, S, parent), '');
    await stop(child);
    const second = pruneWorkDirs(parent, S, { isAlive: dead });
    assert.deepEqual(second.removed, [old.dir]);
    assert.equal(fs.existsSync(old.dir), false);
  } finally {
    await stop(child);
    fs.rmSync(tmp, { recursive: true, force: true, maxRetries: 8, retryDelay: 200 });
  }
});

test('every end-to-end script makes its folder with the helper and deletes nothing it was given', () => {
  const scripts = fs.readdirSync(HERE).filter((f) => /^e2e-.*\.mjs$/.test(f) && !f.endsWith('.test.mjs') && f !== 'e2e-workdir.mjs');
  assert.ok(scripts.length >= 9, scripts.join(' '));
  for (const f of scripts) {
    const src = fs.readFileSync(path.join(HERE, f), 'utf8');
    assert.match(src, /from '\.\/e2e-workdir\.mjs'/, `${f} uses the helper`);
    assert.match(src, /workDirOrExit\(|makeWorkDir\(/, `${f} makes its folder with the helper`);
    // `P` builds paths under the run's own folder (when the script has one).
    const pDef = src.match(/const P = \(\.\.\.x\) => path\.join\(([^,]+),/);
    if (pDef) assert.equal(pDef[1], 'work', `${f}: P is built on the run's folder`);
    // No delete of a path from the command line: only of paths under the run's own folder, or through the helper.
    for (const m of src.matchAll(/\b(?:rmSync|rmdirSync|rm|rmdir|unlinkSync)\(([^,)]+)/g)) {
      const target = m[1].trim();
      const ok = /^(P\(|path\.join\(work\b)/.test(target) || (f === 'e2e-antigravity.mjs' && target === 'acc');
      assert.ok(ok, `${f}: ${m[0]}`);
    }
  }
});
