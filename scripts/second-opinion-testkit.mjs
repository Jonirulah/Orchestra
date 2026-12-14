// Shared helpers of the Second Opinion tests (doubles, fake APIs, session transcripts, throwaway git repositories).
// Not a test file itself (no ".test." in its name).
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import http from 'node:http';
import { spawn, spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { emptyCodexHome } from './second-opinion-client.mjs';

export const ROOT = path.join(fileURLToPath(new URL('.', import.meta.url)), '..');
export const BUNDLE = process.env.SO_BUNDLE || path.join(ROOT, 'src-tauri', 'addons', 'second-opinion.mjs');
export const ADDON = path.join(ROOT, 'addons', 'second-opinion');
export const FIX = path.join(ROOT, 'scripts', 'fixtures', 'second-opinion');
export const FAKE = path.join(FIX, 'fake-agy.mjs');
export const FAKE_CLAUDE = path.join(FIX, 'fake-claude.mjs');
export const FAKE_CODEX = path.join(FIX, 'fake-codex.mjs');
/** What stands for a CLI no test set a double for: it never runs the agy, claude or codex installed on this machine. */
export const NO_CLI = path.join(FIX, 'no-cli.mjs');

export const tmp = (p) => fs.mkdtempSync(path.join(os.tmpdir(), p));
/** A throwaway folder INSIDE the repository (node_modules/.cache): the folder guards refuse the system temp folder. */
export function work(prefix) {
  const cache = path.join(ROOT, 'node_modules', '.cache');
  fs.mkdirSync(cache, { recursive: true });
  return fs.mkdtempSync(path.join(cache, prefix));
}
export const rm = (dir) => { try { fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 }); } catch {} };
export const template = () => JSON.parse(fs.readFileSync(path.join(ADDON, 'models.default.json'), 'utf8'));
/** The default config with only these models enabled; extra = { models, providers, top }. */
export function config(enabled, extra = {}) {
  const c = template();
  for (const [n, m] of Object.entries(c.models)) m.enabled = enabled.includes(n);
  Object.assign(c.models, extra.models || {});
  for (const [p, v] of Object.entries(extra.providers || {})) c.providers[p] = { ...c.providers[p], ...v };
  Object.assign(c, extra.top || {});
  return c;
}
export function dataDir(cfg, dir = tmp('so-data-')) {
  fs.mkdirSync(dir, { recursive: true });
  if (cfg) fs.writeFileSync(path.join(dir, 'models.json'), JSON.stringify(cfg));
  return dir;
}
export const readLog = (f) => (fs.existsSync(f) ? fs.readFileSync(f, 'utf8').trim().split('\n').filter(Boolean).map((l) => JSON.parse(l)) : []);
export const threadId = (text) => (String(text).match(/thread ([a-z0-9-]+)/) || [])[1];
export const alive = (pid) => { try { process.kill(pid, 0); return true; } catch { return false; } };
export const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms));
export const text = (r) => r?.content?.[0]?.text ?? '';
export const firstLine = (r) => text(r).split('\n')[0];
/**
 * The counts of the first result line, read as strictly as the hook that uses them (the tag opens the line, the counts
 * follow its `]` with single spaces, in this order): { mode, by, families, answered, failed, cross, truncated, avail,
 * delta } or null.
 */
export function counts(r) {
  const m = firstLine(r).match(/^\[context_used=([a-z]+(?:\+blind_one)?) by=(agent|default)\] families=(\d+) answered=(\d+) failed=(\d+) cross=([01]) truncated=([01]) avail=(\d+) delta=(\d+)( |$)/);
  return m ? { mode: m[1], by: m[2], families: +m[3], answered: +m[4], failed: +m[5], cross: +m[6], truncated: +m[7], avail: +m[8], delta: +m[9] } : null;
}

/** OpenAI-style API that answers "<model> saw <n> messages". opts: delay (ms), reply(body, n) → text or message. */
export function fakeOpenAI({ delay = 0, reply = null } = {}) {
  const bodies = [];
  const srv = http.createServer((req, res) => {
    let b = '';
    req.on('data', (d) => (b += d));
    req.on('end', async () => {
      // GET /models (the health check of an OpenAI-style provider): an empty list.
      if (req.method === 'GET') { res.setHeader('content-type', 'application/json'); return res.end(JSON.stringify({ data: [] })); }
      const j = JSON.parse(b);
      bodies.push(j);
      if (delay) await sleep(delay);
      const out = reply ? reply(j, bodies.length) : `${j.model} saw ${j.messages.length} messages`;
      res.setHeader('content-type', 'application/json');
      if (out && out.status) { res.statusCode = out.status; return res.end(JSON.stringify({ error: { message: out.error } })); }
      const message = typeof out === 'string' ? { content: out } : out;
      res.end(JSON.stringify({ choices: [{ message, finish_reason: message.finish_reason || 'stop' }], usage: message.usage || { prompt_tokens: 100, completion_tokens: 3 } }));
    });
  });
  // unref: a test that fails before it closes the API must not keep the test process alive.
  return new Promise((ok) => srv.unref().listen(0, '127.0.0.1', () => ok({ srv, bodies, base: `http://127.0.0.1:${srv.address().port}/v1` })));
}
export const toolCall = (id, name, args) => ({ id, type: 'function', function: { name, arguments: JSON.stringify(args) } });
/** Every piece of text a fake API received in a request body (system + user messages + tool outputs). */
export const sentText = (body) => body.messages.map((m) => (typeof m.content === 'string' ? m.content : JSON.stringify(m.content))).join('\n');

/**
 * A Claude Code session transcript that grows: { cc (CLAUDE_CONFIG_DIR), SID, file, human(text), assistant(text),
 * raw(entry) }. `human` writes what a typed prompt looks like in a real transcript (origin.kind "human"); `raw` takes
 * any entry (uuid and parentUuid are filled in).
 */
export function session(SID = '44444444-3333-4444-8555-666666666666', { origin = true } = {}) {
  const cc = tmp('so-sess-');
  const file = path.join(cc, 'projects', 'p', SID + '.jsonl');
  fs.mkdirSync(path.dirname(file), { recursive: true });
  let n = 0, prev = null;
  const raw = (o) => { const e = { uuid: `e${n++}`, parentUuid: prev, sessionId: SID, ...o }; prev = e.uuid; fs.appendFileSync(file, JSON.stringify(e) + '\n'); return e; };
  return {
    cc, SID, file, raw,
    human: (t) => raw({ type: 'user', ...(origin ? { origin: { kind: 'human' } } : {}), message: { role: 'user', content: t } }),
    assistant: (t) => raw({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'text', text: t }] } }),
    toolResult: (t) => raw({ type: 'user', toolUseResult: { stdout: t }, message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: 'tu1', content: t }] } }),
    /** A compaction as Claude Code writes it: a boundary (new root, linked back) and the summary entry. */
    compact: (summary) => { const last = prev; prev = null; raw({ type: 'system', subtype: 'compact_boundary', logicalParentUuid: last, content: 'Conversation compacted' }); return raw({ type: 'user', isCompactSummary: true, isVisibleInTranscriptOnly: true, message: { role: 'user', content: summary } }); },
  };
}

const GIT_ID = ['-c', 'user.name=Test', '-c', 'user.email=test@example.invalid', '-c', 'commit.gpgsign=false', '-c', 'core.autocrlf=false'];
/** Runs git in `dir` (throws on failure); returns stdout trimmed. */
export function git(dir, ...args) {
  const r = spawnSync('git', [...GIT_ID, '-C', dir, ...args], { encoding: 'utf8', windowsHide: true });
  if (r.status !== 0) throw new Error(`git ${args.join(' ')}: ${r.stderr || r.stdout}`);
  return r.stdout.trim();
}
/** A git repository in a throwaway folder inside the repository, with `files` committed on branch main. */
export function repo(files = { 'README.md': 'A small test project.\n' }, prefix = 'so-repo-') {
  const top = work(prefix);
  const dir = path.join(top, 'proj');
  fs.mkdirSync(dir);
  git(dir, 'init', '-q', '-b', 'main');
  write(dir, files);
  git(dir, 'add', '-A');
  git(dir, 'commit', '-q', '-m', 'first');
  return { top, dir, head: () => git(dir, 'rev-parse', 'HEAD') };
}
export function write(dir, files) {
  for (const [f, t] of Object.entries(files)) { const p = path.join(dir, f); fs.mkdirSync(path.dirname(p), { recursive: true }); fs.writeFileSync(p, t); }
}
export const commit = (dir, message = 'more') => { git(dir, 'add', '-A'); git(dir, 'commit', '-q', '-m', message); return git(dir, 'rev-parse', 'HEAD'); };

const cleanEnv = () => Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(CLAUDE|SECOND_OPINION|CODEX_HOME|FAKE_)|_API_KEY$/i.test(k)));
/**
 * Runs `--doctor --force` of the bundle on a data folder; returns { rep, out, err }. A CLI the test gives no double
 * for is the inert one (found, and broken): the health check never probes the real ones of this machine.
 */
export function doctor(d, env = {}) {
  return new Promise((ok, bad) => {
    const safe = { SECOND_OPINION_NO_DOCTOR: '1', SECOND_OPINION_AGY: NO_CLI, SECOND_OPINION_CLAUDE: NO_CLI, SECOND_OPINION_CODEX: NO_CLI, CODEX_HOME: emptyCodexHome(), SECOND_OPINION_CODEX_DEFAULT_HOME: emptyCodexHome() };
    const p = spawn(process.execPath, [BUNDLE, '--doctor', '--force'], { env: { ...cleanEnv(), SECOND_OPINION_DATA_DIR: d, ...safe, ...env }, stdio: ['ignore', 'pipe', 'pipe'] });
    let out = '', err = '';
    p.stdout.on('data', (x) => (out += x)); p.stderr.on('data', (x) => (err += x));
    const t = setTimeout(() => { p.kill(); bad(new Error('doctor timed out\n' + err)); }, 60_000);
    p.on('exit', () => { clearTimeout(t); try { ok({ rep: JSON.parse(out), out, err }); } catch { bad(new Error(`not JSON: ${out}\n${err}`)); } });
  });
}
