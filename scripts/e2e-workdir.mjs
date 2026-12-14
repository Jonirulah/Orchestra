// The scratch folders of the end-to-end scripts (scripts/e2e-*.mjs). Those scripts used to take a folder from the command
// line and delete it whole before each run, so a folder given by mistake (an account folder when two arguments were swapped,
// a project folder) was lost. Now the folder given is only a PARENT: each run makes a new child of its own inside it, with
// an ownership marker, and the only folders ever deleted are such children whose marker says they belong to the same script
// and whose run is over (a run that was interrupted). The parent is never deleted, nor anything in it that lacks the marker.
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

/** The repository this file belongs to. */
export const REPO = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
/** The ownership marker, inside each child. */
export const MARK = '.orchestra-e2e-workdir';
const OWNER = 'orchestra-e2e';
const PREFIX = 'orchestra-e2e-';
const WIN = process.platform === 'win32';
/** Folders of agent accounts and other configuration: never a parent, wherever they are. */
const CONFIG_NAME = /^\.(claude|codex|gemini|antigravity|opencode)|^\.(ssh|aws|azure|kube|gnupg|docker|config)$/i;
/** Files that make a folder look like an agent account (the account folder given in place of the scratch folder). */
const ACCOUNT_FILES = ['.credentials.json', '.claude.json', 'auth.json', 'oauth_creds.json', 'google_accounts.json'];

const SCRIPT_NAME = /^[a-z0-9][a-z0-9-]{0,40}$/;
/** The whole name of a scratch folder of `script` (`claude-startup` must not match the folders of `claude-startup-ui`). */
const childName = (script) => new RegExp(`^${PREFIX}${script}-[0-9a-f]{12}$`);
const same = (a, b) => (WIN ? a.toLowerCase() === b.toLowerCase() : a === b);
/** `child` is `parent` or inside it (both absolute and normalized). */
export function within(child, parent) {
  const rel = path.relative(parent, child);
  return rel === '' || (!rel.startsWith('..') && !path.isAbsolute(rel));
}
const trim = (p) => p.replace(/[\\/]+$/, '');
const isRoot = (p) => path.dirname(p) === p || same(trim(path.parse(p).root), trim(p));
const lstat = (p) => { try { return fs.lstatSync(p); } catch { return null; } };
/** The path with every link and short name resolved, or null when it does not exist (yet). */
const real = (p) => { try { return fs.realpathSync.native(p); } catch { return null; } };
/** Where `p` really is: its deepest existing ancestor resolved, plus the rest as given (null if nothing resolves). */
function realish(p) {
  const rest = [];
  for (let d = path.resolve(p); ; d = path.dirname(d)) {
    const r = real(d);
    if (r) return path.join(r, ...rest.reverse());
    if (path.dirname(d) === d) return null;
    rest.push(path.basename(d));
  }
}

/**
 * Why `parent` cannot hold the scratch folders ('' = it can). `avoid`: the account folders given to the same script.
 * `home` and `repo` are parameters only for the tests.
 */
export function parentProblem(parent, { avoid = [], home = os.homedir(), repo = REPO } = {}) {
  if (typeof parent !== 'string' || !parent.trim()) return 'no scratch folder was given';
  if (/^[A-Za-z]:(?![\\/])/.test(parent)) return `give the scratch folder as a full path, not relative to a drive: ${parent}`;
  const typed = path.resolve(parent);
  // Network shares and device paths (\\server\share, \\?\…) dodge the comparisons below, and are refused before the
  // network is touched: a folder on a drive of this PC only.
  const onDrive = (p) => /^[A-Za-z]:\\/.test(p);
  if (WIN && !onDrive(typed)) return `give a scratch folder on a drive of this PC (C:\\…), not a share or device path: ${typed}`;
  // Windows drops a trailing dot or space when it compares names, but Node makes such a folder as typed.
  if (WIN && typed.split(/[\\/]+/).some((s) => /[. ]$/.test(s) && !/^\.{1,2}$/.test(s))) return `a name in the scratch folder ends with a dot or a space: ${typed}`;
  const st = lstat(typed);
  if (st && st.isSymbolicLink()) return `the scratch folder is a link (symbolic link or junction): give the real folder (${typed})`;
  if (st && !st.isDirectory()) return `the scratch folder is not a folder: ${typed}`;
  // Checked as typed and as it really is: a link or a short (8.3) name in the path must not hide a folder below.
  const canon = realish(typed);
  if (!canon) return `the scratch folder cannot be resolved: ${typed}`;
  if (WIN && !onDrive(canon)) return `give a scratch folder on a drive of this PC (C:\\…), not a share or device path: ${typed}`;
  const forms = (p) => { const r = realish(p); return r && !same(r, path.resolve(p)) ? [path.resolve(p), r] : [path.resolve(p)]; };
  const homes = home ? forms(home) : [];
  const repos = repo ? forms(repo) : [];
  const avoids = avoid.filter((a) => typeof a === 'string' && a.trim()).flatMap(forms);
  for (const p of same(canon, typed) ? [typed] : [typed, canon]) {
    if (isRoot(p)) return `the scratch folder is the root of a drive or share: give a folder of its own (${p})`;
    for (const h of homes) if (within(h, p)) return `the scratch folder is your home folder or contains it: give a folder of its own (${p})`;
    for (const r of repos) if (within(p, r)) return `the scratch folder is in the repository: give a folder outside it, so no result is committed (${p})`;
    for (const a of avoids) if (within(p, a)) return `the scratch folder is the account folder given to this script, or inside it: are the arguments the wrong way round? (${p})`;
    const seg = p.split(/[\\/]+/).find((s) => CONFIG_NAME.test(s));
    if (seg) return `the scratch folder is inside "${seg}", a folder of accounts or configuration: are the arguments the wrong way round? (${p})`;
  }
  // Inside any git working tree (another clone, a project): results and screenshots must not land where they get committed.
  // The walk stops below the home folder, so a dotfiles repository in home does not refuse every folder under it.
  const stops = [...homes, ...forms(os.homedir())];
  for (let d = canon; ; d = path.dirname(d)) {
    if (stops.some((h) => within(h, d))) break;
    if (lstat(path.join(d, '.git'))) return `the scratch folder is inside a git repository (${d}): give a folder outside it, so no result is committed`;
    if (path.dirname(d) === d) break;
  }
  if (st) {
    let names;
    try { names = fs.readdirSync(typed); } catch { return `the scratch folder cannot be read: ${typed}`; }
    const hit = ACCOUNT_FILES.find((f) => names.includes(f));
    if (hit) return `the scratch folder holds "${hit}", so it looks like an account folder: are the arguments the wrong way round? (${typed})`;
  }
  return '';
}

/**
 * Why `dir` may not be deleted as a scratch folder of `script` ('' = it may): it must be a real folder (not a link), named
 * as this file names them, directly in `parent` when one is given, with a marker that is a plain file naming this folder
 * and this script. Anything else, a folder with files of somebody else in it for one, is left alone.
 */
export function ownedProblem(dir, script, parent = '') {
  const d = path.resolve(dir);
  const st = lstat(d);
  if (!st) return `it does not exist: ${d}`;
  if (st.isSymbolicLink()) return `it is a link (symbolic link or junction), not a folder of its own: ${d}`;
  if (!st.isDirectory()) return `it is not a folder: ${d}`;
  const canon = real(d);
  if (!canon) return `it cannot be resolved: ${d}`;
  if (parent) {
    const p = real(path.resolve(parent));
    if (!p || !same(path.dirname(canon), p)) return `it is not directly in the scratch folder: ${d}`;
  }
  const name = path.basename(d);
  if (!childName(script).test(name)) return `its name is not that of a scratch folder of ${script}: ${d}`;
  const mark = path.join(d, MARK);
  const ms = lstat(mark);
  if (!ms || !ms.isFile()) return `it has no ownership marker (${MARK}), so it was not made by ${script}: ${d}`;
  let m;
  try { m = JSON.parse(fs.readFileSync(mark, 'utf8')); } catch { return `its ownership marker cannot be read: ${d}`; }
  if (!m || m.owner !== OWNER || m.script !== script || m.name !== name) return `its ownership marker is not of this folder and ${script}: ${d}`;
  return '';
}

/** Deletes a scratch folder made by `script`; refuses (throws) anything `ownedProblem` refuses. */
export function removeWorkDir(dir, script, parent = '') {
  const bad = ownedProblem(dir, script, parent);
  if (bad) throw new Error(`not deleted: ${bad}`);
  // The marker goes last: when something in the folder is still in use (an app left running by an interrupted run) the
  // delete stops there, and the folder keeps its marker so a later run can finish the job.
  const d = path.resolve(dir);
  for (const n of fs.readdirSync(d)) if (n !== MARK) fs.rmSync(path.join(d, n), { recursive: true, force: true, maxRetries: 4, retryDelay: 200 });
  const mark = fs.readFileSync(path.join(d, MARK));
  fs.rmSync(path.join(d, MARK), { force: true });
  // The folder itself in use (a process working in it): the marker goes back, so a later run can still delete it.
  try { fs.rmdirSync(d); } catch (e) { try { fs.writeFileSync(path.join(d, MARK), mark, { flag: 'wx' }); } catch { /* gone after all */ } throw e; }
}

/** Whether the process that wrote a marker is still running (unknown = yes: then its folder is kept). */
export function alive(pid) {
  if (!Number.isInteger(pid) || pid <= 0) return true;
  try { process.kill(pid, 0); return true; } catch (e) { return e.code !== 'ESRCH'; }
}

/**
 * Deletes the scratch folders that earlier runs of `script` left in `parent` and whose run is over. Returns what was
 * deleted and what was left (with the reason): a folder of a run still going, or one `ownedProblem` refuses.
 */
export function pruneWorkDirs(parent, script, { keep = '', isAlive = alive } = {}) {
  const removed = [];
  const left = [];
  let entries;
  try { entries = fs.readdirSync(parent, { withFileTypes: true }); } catch { return { removed, left }; }
  for (const e of entries) {
    if (!childName(script).test(e.name)) continue;
    const d = path.join(parent, e.name);
    if (keep && same(path.resolve(d), path.resolve(keep))) continue;
    const bad = ownedProblem(d, script, parent);
    if (bad) { left.push({ dir: d, why: bad }); continue; }
    let pid;
    try { pid = JSON.parse(fs.readFileSync(path.join(d, MARK), 'utf8')).pid; } catch { pid = 0; }
    if (isAlive(pid)) { left.push({ dir: d, why: `a run of ${script} that may still be going (pid ${pid}) uses it` }); continue; }
    try { removeWorkDir(d, script, parent); removed.push(d); } catch (err) { left.push({ dir: d, why: String(err.message ?? err) }); }
  }
  return { removed, left };
}

/**
 * The scratch folder of one run of `script`: a new folder made inside `parent` (which is made if it does not exist), with
 * the ownership marker in it. Throws, with the reason, when `parent` is refused; nothing is deleted then (and nothing is
 * made, unless the parent only turns out to be refused once it exists). Then the
 * folders that interrupted runs of the same script left in `parent` are deleted (`prune: false` keeps them).
 */
export function makeWorkDir(parent, script, { avoid = [], prune = true, home, repo, isAlive } = {}) {
  if (!SCRIPT_NAME.test(script)) throw new Error(`bad script name: ${script}`);
  const opts = { avoid, ...(home !== undefined && { home }), ...(repo !== undefined && { repo }) };
  let bad = parentProblem(parent, opts);
  if (bad) throw new Error(bad);
  const p = path.resolve(parent);
  fs.mkdirSync(p, { recursive: true });
  // Again now that it exists: a folder made above may have landed below a link.
  bad = parentProblem(p, opts);
  if (bad) throw new Error(bad);
  const name = `${PREFIX}${script}-${crypto.randomBytes(6).toString('hex')}`; // the time is in the marker; paths stay short
  const dir = path.join(p, name);
  fs.mkdirSync(dir); // not recursive: fails when it exists
  fs.writeFileSync(path.join(dir, MARK), `${JSON.stringify({ owner: OWNER, script, name, pid: process.pid, started: new Date().toISOString() })}\n`, { flag: 'wx' });
  const pruned = prune ? pruneWorkDirs(p, script, { keep: dir, ...(isAlive && { isAlive }) }) : { removed: [], left: [] };
  // As it really is (long names, real case): the scripts compare it with the paths the app reports.
  return { dir: real(dir) ?? dir, ...pruned };
}

/**
 * For the scripts: makes the scratch folder of this run and says where it is, or prints why not and exits with code 2.
 */
export function workDirOrExit(parent, script, avoid = []) {
  try {
    const r = makeWorkDir(parent, script, { avoid });
    for (const d of r.removed) console.log(`scratch: deleted the folder of an earlier run: ${d}`);
    for (const l of r.left) console.log(`scratch: left ${l.dir}: ${l.why}`);
    console.log(`scratch: this run's folder is ${r.dir}`);
    return r.dir;
  } catch (e) {
    console.error(`scratch folder refused: ${e.message ?? e}`);
    process.exit(2);
  }
}
