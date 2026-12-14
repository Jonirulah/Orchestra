// Live event files of the Second Opinion addon (addons/second-opinion/live.mjs): the pure parts imported directly, and
// the whole path through the bundle with the doubles (no quota): agy replaying a real captured stream, claude stream-json,
// panels grouped by call, the calling session as the folder, and the answer returned to the caller unchanged.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { server } from './second-opinion-client.mjs';
import { liveDir, liveFile, liveWriter, cleanLive, agyLive, claudeLive, toolSummary, lineSplitter, NO_LIVE } from '../addons/second-opinion/live.mjs';

const ROOT = path.join(fileURLToPath(new URL('.', import.meta.url)), '..');
const FIX = path.join(ROOT, 'scripts', 'fixtures', 'second-opinion');
const STREAM = path.join(FIX, 'agy-stream.jsonl');
const SID = '0b1f6c1e-2a3d-4e5f-8a9b-0c1d2e3f4a5b';
const tmp = (p) => fs.mkdtempSync(path.join(os.tmpdir(), p));
const readEvents = (f) => fs.readFileSync(f, 'utf8').trim().split('\n').map((l) => JSON.parse(l));
// Same scrub rules the server uses for e-mails (enough to check that the writer applies the one it is given).
const scrub = (t) => String(t).replace(/[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}/g, '[email]');

test('live file paths: only a session UUID or pid-N as folder, a safe model name, a positive call time', () => {
  const d = tmp('so-live-p-');
  assert.equal(liveFile(d, SID, 1700000000000, 'neon'), path.join(d, 'live', SID, '1700000000000-neon.jsonl'));
  assert.equal(liveFile(d, 'pid-4242', 5, 'a/b\\..'), path.join(d, 'live', 'pid-4242', '5-a_b_...jsonl'));
  for (const bad of ['', '..', '../x', 'pid-', 'pid-12a', SID.toUpperCase(), SID + '/..', 'C:\\x', null, 7]) assert.equal(liveDir(d, bad), null, String(bad));
  assert.equal(liveFile(d, SID, 0, 'neon'), null);
  assert.equal(liveFile(d, SID, 1.5, 'neon'), null);
  assert.equal(liveWriter(null), NO_LIVE);
});

test('agy stream (real capture): thinking notice, the tool step as one short line, the answer in whole-word pieces', () => {
  const folder = 'C:/proj/x';
  const ev = [];
  const p = agyLive((type, data) => ev.push({ type, ...data }), folder);
  for (const l of fs.readFileSync(STREAM, 'utf8').split('\n')) p.line(l.split('{{FOLDER}}').join(folder));
  p.end();
  assert.deepEqual(ev.filter((e) => e.type === 'step'), [
    { type: 'step', kind: 'thinking', tokens: 83 },
    { type: 'step', kind: 'tool', text: 'read note.txt' },
  ]);
  const answer = ev.filter((e) => e.type === 'answer');
  assert.ok(answer.length >= 2, 'streamed in several pieces');
  assert.ok(answer.every((a) => a.part === 3));
  assert.equal(answer.map((a) => a.text).join(''), `The secret word in [note.txt](file:///${folder}/note.txt) is PELICAN.\n`);
  assert.ok(answer.slice(0, -1).every((a) => /\s$/.test(a.text)), 'every piece but the last ends at a word boundary');
});

test('an e-mail split across two text deltas is still scrubbed in the file', () => {
  const d = tmp('so-live-s-');
  const w = liveWriter(liveFile(d, SID, 1, 'neon'), scrub);
  const p = agyLive(w.ev);
  const delta = (t) => JSON.stringify({ event: 'step_update', step_update: { step_index: 1, state: 'ACTIVE', step_type: 'agent_response', text_delta: t } });
  for (const t of ['Write to ali', 'ce@exam', 'ple.com today', ' please']) p.line(delta(t));
  p.line(JSON.stringify({ event: 'step_update', step_update: { step_index: 1, state: 'DONE', step_type: 'agent_response' } }));
  const raw = fs.readFileSync(w.file, 'utf8');
  assert.ok(!raw.includes('example.com') && !raw.includes('alice'), raw);
  assert.equal(readEvents(w.file).map((e) => e.text).join(''), 'Write to [email] today please');
});

test('tool summaries: agy and Claude tools, the search server, paths relative to the folder', () => {
  const f = 'C:\\proj\\x';
  assert.equal(toolSummary('read_file', { Path: 'C:/proj/x/src/a.rs' }, f), 'read src/a.rs');
  assert.equal(toolSummary('view_file', { AbsolutePath: 'D:/other/b.txt' }, f), 'read D:/other/b.txt');
  assert.equal(toolSummary('call_mcp_tool', { ServerName: 'so1_search', ToolName: 'grep', Arguments: { pattern: 'fn main', glob: '*.rs' } }, f), "grep 'fn main' (*.rs)");
  assert.equal(toolSummary('call_mcp_tool', { ToolName: 'glob', Arguments: { pattern: '**/*.json' } }), 'glob **/*.json');
  assert.equal(toolSummary('Grep', { pattern: 'x', path: 'C:/proj/x/src' }, f), "grep 'x' in src");
  assert.equal(toolSummary('Glob', { pattern: '**/*.ts' }), 'find **/*.ts');
  assert.equal(toolSummary('list_dir', { DirectoryPath: 'C:/proj/x/docs' }, f), 'list docs');
  assert.ok(toolSummary('read_file', { Path: 'y'.repeat(2000) }).length <= 401);
});

test('claude stream-json: tool_use, thinking and text blocks', () => {
  const ev = [];
  const p = claudeLive((type, data) => ev.push({ type, ...data }), 'C:/p');
  const s = lineSplitter(p.line);
  s.push(JSON.stringify({ type: 'assistant', message: { content: [{ type: 'thinking', thinking: 'Check\nthe   file' }, { type: 'tool_use', name: 'Read', input: { file_path: 'C:/p/n.txt' } }] } }) + '\n{"type":"user"}\n');
  s.push(JSON.stringify({ type: 'assistant', message: { content: [{ type: 'text', text: 'Done.' }] } }));
  s.end();
  assert.deepEqual(ev, [
    { type: 'step', kind: 'thinking', text: 'Check the file' },
    { type: 'step', kind: 'tool', text: 'read n.txt' },
    { type: 'answer', text: 'Done.', part: 2 },
  ]);
});

test('old live files (> 24 h) are deleted when the server starts, recent ones stay', () => {
  const d = tmp('so-live-c-');
  const old = liveFile(d, SID, 1, 'neon'), fresh = liveFile(d, 'pid-1', 2, 'argon');
  for (const f of [old, fresh]) { fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, '{}\n'); }
  const day = Date.now() - 25 * 3600 * 1000;
  fs.utimesSync(old, day / 1000, day / 1000);
  assert.equal(cleanLive(d), 1);
  assert.ok(!fs.existsSync(path.dirname(old)), 'empty session folder removed');
  assert.ok(fs.existsSync(fresh));
});

// ---------- through the bundle ----------

/** A Claude config folder whose sessions/<pid>.json says that this test process (the server's parent) is session SID. */
function claudeHome(withSession = true) {
  const home = tmp('so-live-home-');
  fs.mkdirSync(path.join(home, 'sessions'));
  fs.mkdirSync(path.join(home, 'projects'));
  if (withSession) fs.writeFileSync(path.join(home, 'sessions', `${process.pid}.json`), JSON.stringify({ sessionId: SID, cwd: os.tmpdir() }));
  return home;
}
/** A path as the privacy filter shows it: the home folder (os.homedir(), the OS account's, HOME, USERPROFILE) as "~". Written here on
 *  purpose instead of importing the filter, so that the test does not check the filter against itself. */
function shownPath(p) {
  const homes = [os.homedir(), os.userInfo().homedir, process.env.HOME, process.env.USERPROFILE].filter((h) => h && path.isAbsolute(h)).map((h) => h.replace(/[\\/]+$/, '')).sort((a, b) => b.length - a.length);
  for (const h of homes) {
    if (p.length > h.length && p.slice(0, h.length).toLowerCase() === h.toLowerCase() && /[\\/]/.test(p[h.length])) return '~' + p.slice(h.length);
  }
  return p;
}
function project() {
  const base = path.join(ROOT, 'node_modules', '.cache');
  fs.mkdirSync(base, { recursive: true });
  const top = fs.mkdtempSync(path.join(base, 'so-live-'));
  fs.writeFileSync(path.join(top, 'note.txt'), 'The secret word is PELICAN.\n');
  return top;
}

test('agy through the bundle: the live file grows during the call, has start/steps/answer/end, the reply is unchanged', async () => {
  const d = tmp('so-live-d-'), home = claudeHome(), folder = project();
  const s = server({ SECOND_OPINION_DATA_DIR: d, SECOND_OPINION_AGY: path.join(FIX, 'fake-agy.mjs'), CLAUDE_CONFIG_DIR: home, FAKE_AGY_STREAM: STREAM, FAKE_AGY_STREAM_DELAY: '60' });
  try {
    await s.start();
    const dir = path.join(d, 'live', SID);
    const sizes = [];
    const watch = setInterval(() => { try { const f = fs.readdirSync(dir)[0]; if (f) sizes.push(fs.statSync(path.join(dir, f)).size); } catch {} }, 40);
    // Cleared in `finally`: a rejected call (timeout, server error) must not leave the interval keeping the worker alive.
    let r;
    try {
      r = await s.call('ask', { model: 'neon', question: 'What is the secret word? Mail me at bob@example.com', include_session: false, folder });
    } finally {
      clearInterval(watch);
    }
    assert.ok(!r.isError, r.content[0].text);
    assert.match(r.content[0].text, /## neon \(gemini-4-neon-xhigh\) — [\d.]+ s · 10→5 tokens · Google subscription · read 1 file · 0 searches\n\nanswer from default with gemini-4-neon-xhigh/);
    const files = fs.readdirSync(dir);
    assert.equal(files.length, 1);
    assert.match(files[0], /^\d{13}-neon\.jsonl$/);
    assert.ok(new Set(sizes.filter((n) => n > 0)).size >= 3, `the file grew while the call ran: ${sizes.join(',')}`);
    const ev = readEvents(path.join(dir, files[0]));
    const start = ev[0];
    assert.equal(start.type, 'start');
    assert.equal(start.model, 'neon');
    assert.equal(start.label, 'Gemini 4 Neon');
    assert.equal(start.provider, 'agy');
    assert.equal(start.question, 'What is the secret word? Mail me at [email]');
    // Every string of the live file goes through the privacy filter, which writes the home folder as "~". The project
    // sits in this checkout: on CI that is outside the home (D:\a\...), on a developer's machine it is usually inside.
    assert.equal(start.folder, shownPath(fs.realpathSync.native(folder)));
    assert.ok(start.chars > 100 && start.images === 0);
    assert.deepEqual(ev.filter((e) => e.type === 'step').map((e) => `${e.kind}:${e.text ?? e.tokens ?? e.account}`), ['account:default', 'thinking:83', 'tool:read note.txt']);
    assert.match(ev.filter((e) => e.type === 'answer' && !e.final).map((e) => e.text).join(''), /is PELICAN\.\n$/);
    const fin = ev.find((e) => e.type === 'answer' && e.final);
    assert.ok(r.content[0].text.replace(/\n\n\[thread [^\]]+\]$/, '').endsWith('\n\n' + fin.text), 'the final answer in the file is the one the caller got (before the thread footer)');
    assert.match(fin.text, /^answer from default with gemini-4-neon-xhigh/);
    const end = ev.at(-1);
    assert.equal(end.type, 'end');
    assert.equal(end.ok, true);
    assert.equal(end.account, 'default');
    assert.ok(end.ms > 0);
    assert.ok(!fs.readFileSync(path.join(dir, files[0]), 'utf8').includes('example.com'));
  } finally { s.close(); fs.rmSync(folder, { recursive: true, force: true }); }
});

test('ask_panel: one file per model sharing the call time; a failing model writes error + end; no session → pid-<parent>', async () => {
  const d = tmp('so-live-d-'), home = claudeHome(false);
  const c = JSON.parse(fs.readFileSync(path.join(ROOT, 'addons', 'second-opinion', 'models.default.json'), 'utf8'));
  c.accounts = [{ id: 'q1', label: 'someone@example.com', dir: path.join(home, 'so-account-quota-fails'), enabled: true, type: 'agy' }];
  fs.mkdirSync(c.accounts[0].dir);
  fs.writeFileSync(path.join(d, 'models.json'), JSON.stringify(c));
  const s = server({ SECOND_OPINION_DATA_DIR: d, SECOND_OPINION_AGY: path.join(FIX, 'fake-agy.mjs'), SECOND_OPINION_CLAUDE: path.join(FIX, 'fake-claude.mjs'), CLAUDE_CONFIG_DIR: home });
  try {
    await s.start();
    const r = await s.call('ask_panel', { models: ['neon', 'claude-sonnet'], question: 'Panel?', include_session: false, folder: 'no' });
    assert.match(r.content[0].text, /## neon — FAILED/);
    assert.match(r.content[0].text, /claude answer from/);
    const dir = path.join(d, 'live', `pid-${process.pid}`);
    const files = fs.readdirSync(dir).sort();
    assert.equal(files.length, 2);
    const [a, b] = files.map((f) => f.split('-')[0]);
    assert.equal(a, b, 'same call time for every model of the panel');
    const neon = readEvents(path.join(dir, files.find((f) => f.endsWith('-neon.jsonl'))));
    const rot = neon.find((e) => e.type === 'rotate');
    assert.equal(rot.account, 'q1', 'the account by id, never its label');
    assert.ok(!JSON.stringify(neon).includes('someone@'), 'no e-mail anywhere');
    assert.equal(neon.at(-2).type, 'error');
    assert.match(neon.at(-2).msg, /no agy account with quota left/);
    assert.deepEqual([neon.at(-1).type, neon.at(-1).ok], ['end', false]);
    const cl = readEvents(path.join(dir, files.find((f) => f.endsWith('-claude-sonnet.jsonl'))));
    assert.deepEqual(cl.filter((e) => e.type === 'step').map((e) => `${e.kind}:${e.text ?? e.account}`), ['account:default', 'thinking:Let me look at the file.', 'tool:read C:/x/note.txt']);
    assert.ok(cl.some((e) => e.type === 'answer' && !e.final && /claude answer from/.test(e.text)));
    assert.deepEqual([cl.at(-1).type, cl.at(-1).ok], ['end', true]);
    // A second call gets its own (later) call time.
    await s.call('ask', { model: 'claude-sonnet', question: 'again', include_session: false, folder: 'no' });
    const later = fs.readdirSync(dir).map((f) => +f.split('-')[0]);
    assert.equal(new Set(later).size, 2);
  } finally { s.close(); }
});

test('dry_run writes no live file', async () => {
  const d = tmp('so-live-d-'), home = claudeHome();
  const s = server({ SECOND_OPINION_DATA_DIR: d, CLAUDE_CONFIG_DIR: home });
  try {
    await s.start();
    await s.call('ask', { model: 'neon', question: 'x', include_session: false, folder: 'no', dry_run: true });
    assert.ok(!fs.existsSync(path.join(d, 'live', SID)));
  } finally { s.close(); }
});
