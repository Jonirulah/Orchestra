// Threads of the Second Opinion addon (addons/second-opinion/threads.mjs + server.mjs): the pure parts imported directly,
// and the whole path through the bundle with the doubles (no quota): follow_up on agy (same conversation, same account),
// HTTP history growth, claude history re-send, cross, rounds, the in-flight guard, cancelling and the folder guards.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import http from 'node:http';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { server } from './second-opinion-client.mjs';
import { threadsDir, newThreadId, readThread, saveThread, cleanThreads, listThreads, createThread, recordTurns, inFlightGuard, pickMembers, followUpMessage, historyText, textOnlyMessages, THREAD_ID_RE, turnUsage, sessionKey, findSessionThread, transcriptDelta, pickMode, roleText } from '../addons/second-opinion/threads.mjs';

const ROOT = path.join(fileURLToPath(new URL('.', import.meta.url)), '..');
const FIX = path.join(ROOT, 'scripts', 'fixtures', 'second-opinion');
const FAKE = path.join(FIX, 'fake-agy.mjs');
const FAKE_CLAUDE = path.join(FIX, 'fake-claude.mjs');
const tmp = (p) => fs.mkdtempSync(path.join(os.tmpdir(), p));
const template = () => JSON.parse(fs.readFileSync(path.join(ROOT, 'addons', 'second-opinion', 'models.default.json'), 'utf8'));
function dataDir(config) {
  const d = tmp('so-data-');
  if (config) fs.writeFileSync(path.join(d, 'models.json'), JSON.stringify(config));
  return d;
}
const readLog = (f) => fs.readFileSync(f, 'utf8').trim().split('\n').map((l) => JSON.parse(l));
const scrub = (t) => String(t).replace(/[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}/g, '[email]');
const threadId = (text) => (text.match(/thread ([a-z0-9-]+)/) || [])[1];
const alive = (pid) => { try { process.kill(pid, 0); return true; } catch { return false; } };

// ---------- pure parts ----------

test('thread store: create, read back, atomic write (no temporary file left), list, ids that are never paths', () => {
  const dir = threadsDir(tmp('so-th-'));
  const id = createThread(dir, { prefix: 'Neon 4/../x', key: 'pid-1', topic: '  a   b ', folder: null, results: [{ name: 'neon', provider: 'agy', ok: true, state: { conv: 'c1' }, text: 'A1', account: 'default' }] });
  assert.match(id, /^neon-4-x-[0-9a-f]{6}$/);
  assert.ok(THREAD_ID_RE.test(id));
  const h = readThread(dir, id);
  assert.equal(h.topic, 'a b');
  // backend: which API or CLI answered (null here: the caller gave none), so a later turn can refuse another one.
  assert.deepEqual(h.members.neon, { provider: 'agy', backend: null, state: { conv: 'c1' }, turns: 1, last: 'A1', folder: null, account: 'default' });
  assert.deepEqual(fs.readdirSync(dir), [id + '.json'], 'only the thread file: the temporary one was renamed');
  saveThread(dir, { ...h, topic: 'changed' });
  assert.equal(readThread(dir, id).topic, 'changed');
  assert.deepEqual(listThreads(dir).map((x) => x.id), [id]);
  for (const bad of ['../x', '..', 'a/b', 'ab', 'A-B-C', 'x'.repeat(50), '', null, '..\\..\\keys.local']) assert.throws(() => readThread(dir, bad), /not a valid thread id/, String(bad));
  assert.throws(() => readThread(dir, 'neon-000000'), /no thread "neon-000000"/);
  assert.equal(newThreadId('').startsWith('t-'), true);
  // Every model failed (or none can be continued): no thread.
  assert.equal(createThread(dir, { prefix: 'panel', results: [{ name: 'a', ok: false }, { name: 'b', ok: true, state: null, text: 'x' }] }), null);
});

test('thread store: expiry after 14 days (and stale temporary files after a day)', () => {
  const dir = threadsDir(tmp('so-th-'));
  const old = createThread(dir, { prefix: 'old', results: [{ name: 'neon', ok: true, state: { conv: 'c' }, text: 'x' }] });
  const fresh = createThread(dir, { prefix: 'new', results: [{ name: 'neon', ok: true, state: { conv: 'c' }, text: 'x' }] });
  fs.writeFileSync(path.join(dir, 'x.json.1.ab.tmp'), '{');
  const t = (Date.now() - 15 * 864e5) / 1000;
  fs.utimesSync(path.join(dir, old + '.json'), t, t);
  fs.utimesSync(path.join(dir, 'x.json.1.ab.tmp'), t, t);
  assert.equal(cleanThreads(dir), 2);
  assert.deepEqual(fs.readdirSync(dir), [fresh + '.json']);
});

test('follow-up message: cross gives each model the others\' scrubbed answers with their turn; nothing to cross on one model', () => {
  const h = { id: 'panel-abcdef', members: { argon: { turns: 2, last: 'Argon says: write to bob@example.com' }, neon: { turns: 1, last: 'Neon says no' } } };
  const m = followUpMessage({ question: 'Are you sure? ask me at me@corp.io', cross: true }, h, 'neon', { scrub, files: '\n<file path="a">x</file>\n' });
  assert.match(m, /<follow_up turn="2">/);
  // The other answer comes under a letter, never under the model's name (the letters follow the order of the thread's members).
  assert.match(m, /You are Advisor B\.\n<advisor label="Advisor A" turn="2">\nArgon says: write to \[email\]\n<\/advisor>/);
  assert.ok(!/name="argon"|<advisor[^>]*argon/.test(m), 'the other advisor is named');
  assert.ok(!m.includes('Neon says no'), 'not its own answer');
  assert.match(m, /<files>/);
  assert.match(m, /Are you sure\? ask me at \[email\]/);
  assert.ok(!m.includes('me@corp.io'));
  const solo = followUpMessage({ question: 'q', cross: true }, { members: { neon: { turns: 3, last: 'x' } } }, 'neon', { scrub });
  assert.ok(!solo.includes('<other_advisors>'));
  assert.match(solo, /turn="4"/);
  const nf = followUpMessage({ question: 'q' }, h, 'neon', { newFolder: 'READ C:/p' });
  assert.match(nf, /<new_folder>\nFrom now on you can read another folder:\nREAD C:\/p/);
  assert.match(followUpMessage({ question: 'q' }, h, 'neon', { noFolder: true }), /can no longer read the project folder/);
  assert.equal(historyText([]), '');
  assert.match(historyText([{ q: 'q1 x@y.zz', a: 'a1' }], scrub), /<turn n="1">\n<agent_question>\nq1 \[email\]\n<\/agent_question>\n<your_answer>\na1/);
});

test('members: deduplicated, unknown ones reported; in-flight guard per (thread, model); turns recorded only for answers', () => {
  const h = { members: { argon: {}, neon: {} } };
  assert.deepEqual(pickMembers(h, ['neon', 'neon']), { list: ['neon'], missing: [] });
  assert.deepEqual(pickMembers(h, null).list, ['argon', 'neon']);
  assert.deepEqual(pickMembers(h, ['grok']).missing, ['grok']);
  const g = inFlightGuard();
  assert.deepEqual(g.claim('t1', ['neon']), []);
  assert.deepEqual(g.claim('t1', ['argon', 'neon']), ['neon'], 'busy: nothing else claimed');
  assert.deepEqual(g.claim('t2', ['neon']), [], 'another thread is free');
  g.release('t1', ['neon']);
  assert.deepEqual(g.claim('t1', ['argon', 'neon']), []);
  const dir = threadsDir(tmp('so-th-'));
  const id = createThread(dir, { prefix: 'p', results: [{ name: 'argon', ok: true, state: { conv: 'a' }, text: 'A' }, { name: 'neon', ok: true, state: { conv: 'n' }, text: 'N' }] });
  const before = fs.readFileSync(path.join(dir, id + '.json'), 'utf8');
  assert.equal(recordTurns(dir, id, []), null);
  assert.equal(fs.readFileSync(path.join(dir, id + '.json'), 'utf8'), before, 'cancelled / all failed: untouched');
  recordTurns(dir, id, [{ name: 'neon', text: 'N2', state: { conv: 'n' }, folder: null }]);
  const h2 = readThread(dir, id);
  assert.equal(h2.members.neon.turns, 2);
  assert.equal(h2.members.neon.last, 'N2');
  assert.equal(h2.members.argon.turns, 1);
  assert.deepEqual(textOnlyMessages([{ role: 'user', content: [{ type: 'text', text: 'hi' }, { type: 'image_url', image_url: { url: 'data:x' } }] }]), [{ role: 'user', content: 'hi\n[an image was attached here]' }]);
});

// ---------- through the bundle ----------

// Fake OpenAI-compatible server: records each body and answers with the model and how many messages it got.
// cache: like OpenAI / OpenRouter, prompt_tokens counts everything and cached_tokens the part already seen (all but the last message).
function fakeOpenAI({ cache = false } = {}) {
  const bodies = [];
  const srv = http.createServer((req, res) => {
    let b = '';
    req.on('data', (d) => (b += d));
    req.on('end', () => {
      const j = JSON.parse(b);
      bodies.push(j);
      res.setHeader('content-type', 'application/json');
      const chars = j.messages.reduce((t, m) => t + JSON.stringify(m.content).length, 0);
      const seen = cache ? j.messages.slice(0, -1).reduce((t, m) => t + JSON.stringify(m.content).length, 0) : 0;
      res.end(JSON.stringify({ choices: [{ message: { content: `${j.model} saw ${j.messages.length} messages` } }], usage: { prompt_tokens: chars, completion_tokens: 3, ...(cache ? { prompt_tokens_details: { cached_tokens: seen } } : {}) } }));
    });
  });
  return new Promise((ok) => srv.listen(0, '127.0.0.1', () => ok({ srv, bodies, base: `http://127.0.0.1:${srv.address().port}/v1` })));
}
function httpPanelCfg(base) {
  const c = template();
  c.providers.local.base = base;
  c.models.qwen.enabled = true;
  c.models.qwen2 = { ...c.models.qwen, id: 'qwen-b', label: 'Qwen B' };
  c.panel_default = ['qwen', 'qwen2'];
  return c;
}

test('HTTP follow_up: the whole history is sent again and grows each turn; the threads tool lists it', async () => {
  const o = await fakeOpenAI();
  const d = dataDir(httpPanelCfg(o.base));
  const s = server({ SECOND_OPINION_DATA_DIR: d });
  try {
    await s.start();
    const r1 = await s.call('ask', { model: 'qwen', question: 'Codeword is HERON. Ok?', include_session: false, folder: 'no' });
    const id = threadId(r1.content[0].text);
    assert.match(id, /^qwen-[0-9a-f]{6}$/, r1.content[0].text);
    assert.match(r1.content[0].text, /pass follow_up: "qwen-/);
    const r2 = await s.call('ask', { follow_up: id, question: 'Repeat the codeword.' });
    assert.ok(!r2.isError, r2.content[0].text);
    assert.match(r2.content[0].text, /qwen4 saw 4 messages/);
    assert.match(r2.content[0].text, /turn 2/);
    const r3 = await s.call('ask', { follow_up: id, question: 'Again.' });
    assert.match(r3.content[0].text, /saw 6 messages · |saw 6 messages/);
    assert.deepEqual(o.bodies.map((b) => b.messages.length), [2, 4, 6]);
    const last = o.bodies[2].messages;
    assert.equal(last[0].role, 'system');
    assert.match(last[1].content, /Codeword is HERON/);
    assert.equal(last[2].content, 'qwen4 saw 2 messages');
    assert.match(last[3].content, /<follow_up turn="2">[\s\S]*Repeat the codeword/);
    assert.ok(!/<new_folder>|folder/i.test(last[5].content.replace(/<\/?follow_up[^>]*>/g, '')), 'HTTP models never get folder text');
    const usage = o.bodies.map((b) => b.messages.reduce((t, m) => t + JSON.stringify(m.content).length, 0));
    assert.ok(usage[0] < usage[1] && usage[1] < usage[2], 'input grows every turn');
    assert.equal(readThread(threadsDir(d), id).members.qwen.turns, 3);
    const l = await s.call('threads', {});
    assert.match(l.content[0].text, new RegExp(`${id} · qwen×3 · \\d+ min ago`));
    assert.match(l.content[0].text, /Codeword is HERON/);
    // A thread that does not exist, and a path as id.
    assert.match((await s.call('ask', { follow_up: 'qwen-000000', question: 'x' })).content[0].text, /no thread "qwen-000000"/);
    assert.match((await s.call('ask', { follow_up: '../models', question: 'x' })).content[0].text, /not a valid thread id/);
  } finally { s.close(); o.srv.close(); }
});

test('ask_panel: ONE thread; follow_up with cross gives each the other\'s latest answer; rounds = N automatic cross turns', async () => {
  const o = await fakeOpenAI();
  const d = dataDir(httpPanelCfg(o.base));
  const s = server({ SECOND_OPINION_DATA_DIR: d });
  try {
    await s.start();
    const r1 = await s.call('ask_panel', { question: 'Lockstep or server-authoritative?', include_session: false, folder: 'no' });
    const id = threadId(r1.content[0].text);
    assert.match(id, /^panel-/);
    // On a panel thread, ask needs to know which model.
    assert.match((await s.call('ask', { follow_up: id, question: 'x' })).content[0].text, /several models \(qwen, qwen2\)/);
    o.bodies.length = 0;
    const r2 = await s.call('ask_panel', { follow_up: id, question: 'Debate.', cross: true });
    assert.match(r2.content[0].text, /crossed/);
    const toQwen = o.bodies.find((b) => b.model === 'qwen4').messages.at(-1).content;
    // The other one's answer comes under a letter (qwen is Advisor A, qwen2 is Advisor B), never under its name.
    assert.match(toQwen, /You are Advisor A\.\n<advisor label="Advisor B" turn="1">\nqwen-b saw 2 messages\n<\/advisor>/);
    assert.ok(!toQwen.includes('<advisor label="Advisor A"'), 'not its own answer');
    assert.ok(!/qwen2|Qwen B/.test(toQwen), 'the other advisor is named');
    // rounds: 2 more automatic turns, each one crossed, returned in blocks.
    o.bodies.length = 0;
    const r3 = await s.call('ask_panel', { follow_up: id, question: 'Settle it.', rounds: 2 });
    const t = r3.content[0].text;
    assert.match(t, /=== CROSSING ROUND 1\/2 ===[\s\S]*=== CROSSING ROUND 2\/2 ===/);
    assert.equal(o.bodies.length, 6, '1 follow-up + 2 rounds, 2 models each');
    assert.deepEqual(o.bodies.filter((b) => b.model === 'qwen4').map((b) => b.messages.length), [6, 8, 10], 'history grows every round');
    assert.match(o.bodies.at(-1).messages.at(-1).content, /Crossing round 2 of 2[\s\S]*End with your verdict in one line/);
    assert.match(o.bodies.at(-1).messages.at(-1).content, /<other_advisors>/);
    const h = readThread(threadsDir(d), id);
    assert.equal(h.members.qwen.turns, 5);
    assert.equal(h.members.qwen2.turns, 5);
    // A fresh panel with rounds: first answers + N rounds → turn N+1 for each model.
    const r4 = await s.call('ask_panel', { question: 'Fresh one', include_session: false, folder: 'no', rounds: 3 });
    const id4 = threadId(r4.content[0].text);
    assert.match(r4.content[0].text, /=== CROSSING ROUND 3\/3 ===/);
    const h4 = readThread(threadsDir(d), id4);
    assert.deepEqual([h4.members.qwen.turns, h4.members.qwen2.turns], [4, 4]);
  } finally { s.close(); o.srv.close(); }
});

test('agy follow_up: same conversation (--conversation, no system text again), same account without rotating, error instead of moving', async () => {
  const root = tmp('so-acc-');
  const good = path.join(root, 'so-account-good'), broke = path.join(root, 'so-account-quota-fails');
  for (const x of [good, broke]) fs.mkdirSync(x);
  const c = template();
  c.accounts = [{ id: 'default', dir: null, enabled: true, type: 'agy' }, { id: 'g', dir: good, enabled: true, type: 'agy' }];
  const d = dataDir(c);
  const flog = path.join(root, 'agy.jsonl');
  const s = server({ SECOND_OPINION_DATA_DIR: d, SECOND_OPINION_AGY: FAKE, FAKE_AGY_DEFAULT: 'default-exhausted', FAKE_AGY_LOG: flog });
  try {
    await s.start();
    const r1 = await s.call('ask', { model: 'neon', question: 'Remember HERON', include_session: false, folder: 'no' });
    const id = threadId(r1.content[0].text);
    assert.match(r1.content[0].text, /answer from so-account-good/);
    const th = readThread(threadsDir(d), id);
    assert.equal(th.members.neon.account, 'g');
    assert.match(th.members.neon.state.conv, /^conv-so-account-good-/);
    fs.writeFileSync(flog, '');
    const r2 = await s.call('ask', { follow_up: id, question: 'Which word?' });
    assert.ok(!r2.isError, r2.content[0].text);
    assert.match(r2.content[0].text, new RegExp(`resuming ${th.members.neon.state.conv}`));
    const calls = readLog(flog);
    assert.deepEqual(calls.map((x) => x.account), ['so-account-good'], 'straight to its account: no usage check, no default');
    const a = calls[0].allArgs;
    assert.equal(a[a.indexOf('--conversation') + 1], th.members.neon.state.conv);
    for (const f of ['--sandbox', '--settings', '--model', '--disable-slash-commands']) assert.ok(a.includes(f), f);
    assert.ok(!calls[0].content.includes('independent ADVISOR'), 'the system text is not sent again');
    assert.match(calls[0].content, /<follow_up turn="2">[\s\S]*Which word\?/);
    // Its account now out of quota: an error that says to start over, never another account.
    c.accounts[1].dir = broke;
    fs.writeFileSync(path.join(d, 'models.json'), JSON.stringify(c));
    fs.writeFileSync(flog, '');
    const r3 = await s.call('ask', { follow_up: id, question: 'Still there?' });
    assert.ok(r3.isError);
    assert.match(r3.content[0].text, /account "g" that holds this conversation is out of quota[\s\S]*start a new consult/);
    assert.deepEqual(readLog(flog).map((x) => x.account), ['so-account-quota-fails']);
    assert.equal(readThread(threadsDir(d), id).members.neon.turns, 2, 'failed turn not recorded');
    // Account no longer enabled.
    c.accounts[1].enabled = false;
    fs.writeFileSync(path.join(d, 'models.json'), JSON.stringify(c));
    assert.match((await s.call('ask', { follow_up: id, question: 'x' })).content[0].text, /lives in the agy account "g", which is not enabled any more/);
  } finally { s.close(); }
});

test('agy follow_up with a NEW folder: explained with its tree and --add-dir; the folder guards run again', async () => {
  // Not under %TEMP% (it is inside AppData, a protected folder): a scratch folder of the repo, like the other tests.
  const cache = path.join(ROOT, 'node_modules', '.cache');
  fs.mkdirSync(cache, { recursive: true });
  const proj = fs.mkdtempSync(path.join(cache, 'so-proj-'));
  fs.writeFileSync(path.join(proj, 'main.rs'), 'fn main() {}');
  const flog = path.join(tmp('so-log-'), 'agy.jsonl');
  const d = dataDir();
  const s = server({ SECOND_OPINION_DATA_DIR: d, SECOND_OPINION_AGY: FAKE, FAKE_AGY_LOG: flog });
  try {
    await s.start();
    const id = threadId((await s.call('ask', { model: 'neon', question: 'q', include_session: false, folder: 'no' })).content[0].text);
    fs.writeFileSync(flog, '');
    const r = await s.call('ask', { follow_up: id, question: 'Now read it', folder: proj });
    assert.ok(!r.isError, r.content[0].text);
    const call = readLog(flog)[0];
    assert.ok(call.allArgs.includes(fs.realpathSync.native(proj)), '--add-dir of the new folder');
    assert.match(call.content, /<new_folder>[\s\S]*You can READ files in the project folder[\s\S]*main\.rs[\s\S]*<\/new_folder>/);
    assert.equal(readThread(threadsDir(d), id).members.neon.folder, fs.realpathSync.native(proj));
    // Same folder again: not explained again, still given.
    fs.writeFileSync(flog, '');
    await s.call('ask', { follow_up: id, question: 'And now?' });
    const c2 = readLog(flog)[0];
    assert.ok(!c2.content.includes('<new_folder>'));
    assert.ok(c2.allArgs.includes(fs.realpathSync.native(proj)));
    // A hook planted since then: the folder is held back this turn.
    fs.mkdirSync(path.join(proj, '.agents'));
    fs.writeFileSync(path.join(proj, '.agents', 'hooks.json'), '{}');
    fs.writeFileSync(flog, '');
    const r3 = await s.call('ask', { follow_up: id, question: 'Again' });
    assert.match(r3.content[0].text, /folder not shared: it contains agent plugins\/hooks/);
    const c3 = readLog(flog)[0];
    assert.ok(!c3.allArgs.includes(fs.realpathSync.native(proj)));
    assert.match(c3.content, /can no longer read the project folder/);
  } finally { s.close(); fs.rmSync(proj, { recursive: true, force: true }); }
});

test('claude follow_up: no session to resume, so the earlier turns go again as text; the folder text stays in its system prompt', async () => {
  const flog = path.join(tmp('so-log-'), 'claude.jsonl');
  const s = server({ SECOND_OPINION_DATA_DIR: dataDir(), SECOND_OPINION_CLAUDE: FAKE_CLAUDE, FAKE_CLAUDE_LOG: flog });
  try {
    await s.start();
    const id = threadId((await s.call('ask', { model: 'claude-sonnet', question: 'The codeword is OTTER', include_session: false, folder: 'no' })).content[0].text);
    assert.match(id, /^claude-sonnet-/);
    const r = await s.call('ask', { follow_up: id, question: 'Codeword?' });
    assert.ok(!r.isError, r.content[0].text);
    const second = readLog(flog)[1];
    assert.match(second.input, /<conversation_so_far>[\s\S]*The codeword is OTTER[\s\S]*claude answer from default[\s\S]*<\/conversation_so_far>[\s\S]*<follow_up turn="2">[\s\S]*Codeword\?/);
    assert.ok(second.args.includes('--no-session-persistence'), 'still no session saved');
  } finally { s.close(); }
});

test('cancelling: the agy process is killed, the log says cancelled, no thread is created; a busy follow-up is refused', async () => {
  const flog = path.join(tmp('so-log-'), 'agy.jsonl');
  const d = dataDir();
  const s = server({ SECOND_OPINION_DATA_DIR: d, SECOND_OPINION_AGY: FAKE, FAKE_AGY_LOG: flog, FAKE_AGY_SLEEP: '20000' });
  try {
    await s.start();
    const c = s.begin('ask', { model: 'neon', question: 'slow', include_session: false, folder: 'no' });
    c.done.catch(() => {}); // a cancelled request gets no response (MCP spec): the client times out on it

    let pid = null;
    for (let i = 0; i < 100 && !pid; i++) { await new Promise((ok) => setTimeout(ok, 100)); try { pid = readLog(flog).find((x) => x.pid && x.args[0] !== 'usage')?.pid; } catch {} }
    assert.ok(pid && alive(pid), 'the fake agy is running');
    s.notify('notifications/cancelled', { requestId: c.id, reason: 'test' });
    for (let i = 0; i < 50 && alive(pid); i++) await new Promise((ok) => setTimeout(ok, 100));
    assert.ok(!alive(pid), 'agy killed');
    let log = [];
    for (let i = 0; i < 50 && !log.length; i++) { await new Promise((ok) => setTimeout(ok, 100)); try { log = readLog(path.join(d, 'second-opinion.log.jsonl')); } catch {} }
    assert.equal(log[0].cancelled, true);
    assert.match(log[0].error, /cancelled/);
    assert.deepEqual(fs.existsSync(threadsDir(d)) ? fs.readdirSync(threadsDir(d)) : [], [], 'no thread for a cancelled consult');
  } finally { s.close(); }
  // In-flight guard: two follow-ups at once to the same model of a thread.
  const s2 = server({ SECOND_OPINION_DATA_DIR: d, SECOND_OPINION_AGY: FAKE, FAKE_AGY_SLEEP: '1500' });
  try {
    await s2.start();
    const id = threadId((await s2.call('ask', { model: 'neon', question: 'q', include_session: false, folder: 'no' })).content[0].text);
    const first = s2.begin('ask', { follow_up: id, question: 'one' });
    await new Promise((ok) => setTimeout(ok, 300));
    const second = await s2.call('ask', { follow_up: id, question: 'two' });
    assert.ok(second.isError);
    assert.match(second.content[0].text, /already running/);
    assert.ok(!(await first.done).isError);
    assert.equal(readThread(threadsDir(d), id).members.neon.turns, 2);
  } finally { s2.close(); }
});

test('folder guard: a folder that contains the data folder is rejected, also with the data next to the script (no data folder given)', async () => {
  // Without SECOND_OPINION_DATA_DIR the data lives next to the script: a copy of the bundle in a temp folder.
  // Outside %TEMP% (inside AppData, already protected): a scratch folder of the repo.
  const cache = path.join(ROOT, 'node_modules', '.cache');
  fs.mkdirSync(cache, { recursive: true });
  const base = fs.mkdtempSync(path.join(cache, 'so-nodata-'));
  const addons = path.join(base, 'addons');
  fs.mkdirSync(addons);
  fs.copyFileSync(path.join(ROOT, 'src-tauri', 'addons', 'second-opinion.mjs'), path.join(addons, 'second-opinion.mjs'));
  const s = server({}, os.tmpdir(), path.join(addons, 'second-opinion.mjs'));
  try {
    await s.start();
    const parent = await s.call('ask', { model: 'neon', question: 'x', include_session: false, folder: base, dry_run: true });
    assert.match(parent.content[0].text, /rejected \(it contains /, 'the parent of the data folder');
    const own = await s.call('ask', { model: 'neon', question: 'x', include_session: false, folder: addons, dry_run: true });
    assert.match(own.content[0].text, /rejected \(it is inside /);
  } finally { s.close(); }
  // With a data folder given (how Orchestra runs it): its parent holds keys.local.json and the threads too.
  const data = path.join(base, 'orchestra', 'addons', 'second-opinion');
  fs.mkdirSync(data, { recursive: true });
  const s2 = server({ SECOND_OPINION_DATA_DIR: data });
  try {
    await s2.start();
    for (const f of [path.join(base, 'orchestra'), path.join(base, 'orchestra', 'addons')]) {
      const r = await s2.call('ask', { model: 'neon', question: 'x', include_session: false, folder: f, dry_run: true });
      assert.match(r.content[0].text, /rejected \(it contains /, f);
    }
  } finally { s2.close(); fs.rmSync(base, { recursive: true, force: true }); }
});

// ---------- agy's silent cut at ~191.5 KB ----------

// A long Claude session: `n` turns of multi-byte text (3 bytes per character), the first one marked FIRST-MESSAGE.
function longSession(n, chunk = '日本語のテキスト'.repeat(400)) {
  const cc = tmp('so-long-');
  const SID = '33333333-3333-4444-8555-666666666666';
  fs.mkdirSync(path.join(cc, 'projects', 'p'), { recursive: true });
  let prev = null;
  const lines = [];
  for (let i = 0; i < n; i++) {
    const type = i % 2 ? 'assistant' : 'user';
    const o = { type, uuid: `u${i}`, parentUuid: prev, message: { role: type, content: [{ type: 'text', text: `${i === 0 ? 'FIRST-MESSAGE ' : ''}turn ${i} ${chunk}${i === n - 1 ? ' LAST-MESSAGE' : ''}` }] } };
    prev = o.uuid;
    lines.push(JSON.stringify(o));
  }
  fs.writeFileSync(path.join(cc, 'projects', 'p', SID + '.jsonl'), lines.join('\n') + '\n');
  return { cc, SID };
}

test('agy: the whole message stays under 175 KB in BYTES (multi-byte transcript), first message + latest tail kept, question first and last', async () => {
  const { cc, SID } = longSession(200); // ~200 × 9.6 KB = ~1.9 MB of UTF-8, ~640k characters
  const flog = path.join(tmp('so-log-'), 'agy.jsonl');
  const s = server({ SECOND_OPINION_DATA_DIR: dataDir(), CLAUDE_CONFIG_DIR: cc, SECOND_OPINION_AGY: FAKE, FAKE_AGY_LOG: flog });
  try {
    await s.start();
    const r = await s.call('ask', { model: 'neon', question: 'SENTINEL-QUESTION-42 what now?', session_id: SID, folder: 'no', max_kchars: 2000 });
    assert.ok(!r.isError, r.content[0].text);
    assert.match(r.content[0].text, /cut to fit agy's ~175 KB message limit/);
    const content = readLog(flog).find((x) => x.content).content;
    const size = Buffer.byteLength(content, 'utf8');
    assert.ok(size <= 175_000, `message is ${size} bytes`);
    assert.ok(size > 120_000, `but not needlessly small: ${size} bytes`);
    assert.ok(content.includes('FIRST-MESSAGE') && content.includes('LAST-MESSAGE'), 'first message and latest tail');
    assert.ok(!content.includes('�'), 'no character split');
    const q = content.indexOf('SENTINEL-QUESTION-42');
    assert.ok(q >= 0 && q < content.indexOf('<session_transcript>'), 'question before the transcript');
    assert.ok(content.lastIndexOf('SENTINEL-QUESTION-42') > content.indexOf('</session_transcript>'), 'and again after it');
  } finally { s.close(); }
});

test('agy: files that alone exceed the limit are refused with a clear reason (ask: error; panel: only that model fails)', async () => {
  // Files are capped at 80k characters each and 200k in all: 3 × 70k 'ñ' = 200k characters = ~400 KB of UTF-8.
  const bd = tmp('so-big-');
  const bigs = [1, 2, 3].map((i) => { const f = path.join(bd, 'big' + i + '.txt'); fs.writeFileSync(f, 'ñ'.repeat(70_000)); return f; });
  const o = await fakeOpenAI();
  const c = httpPanelCfg(o.base);
  c.panel_default = ['neon', 'qwen'];
  const flog = path.join(tmp('so-log-'), 'agy.jsonl');
  const d = dataDir(c);
  const s = server({ SECOND_OPINION_DATA_DIR: d, SECOND_OPINION_AGY: FAKE, FAKE_AGY_LOG: flog });
  try {
    await s.start();
    const r = await s.call('ask', { model: 'neon', question: 'q', include_session: false, folder: 'no', files: bigs });
    assert.ok(r.isError);
    assert.match(r.content[0].text, /agy cuts anything over ~190 KB without warning[\s\S]*pass fewer files/);
    assert.ok(!fs.existsSync(flog), 'agy was not called');
    const p = await s.call('ask_panel', { question: 'q', include_session: false, folder: 'no', files: bigs });
    assert.match(p.content[0].text, /## qwen[\s\S]*qwen4 saw 2 messages/);
    assert.match(p.content[0].text, /neon[\s\S]*agy cuts anything over/);
    // HTTP keeps the stable layout: context first, the question only at the end (prompt-cache prefix).
    const userMsg = o.bodies[0].messages[1].content;
    assert.ok(userMsg.startsWith('<files>'), userMsg.slice(0, 80));
    assert.equal(userMsg.split('<agent_question>').length, 2, 'question once, at the end');
    // A follow-up that would be too big for agy is refused too.
    const id = threadId((await s.call('ask', { model: 'neon', question: 'q', include_session: false, folder: 'no' })).content[0].text);
    const f = await s.call('ask', { follow_up: id, question: 'and this?', files: bigs });
    assert.ok(f.isError);
    assert.match(f.content[0].text, /follow-up not sent: agy cuts anything over/);
    assert.equal(readThread(threadsDir(d), id).members.neon.turns, 1);
  } finally { s.close(); o.srv.close(); }
});

test('rounds: no debate when an answer shows the question did not arrive (agy marker or the advisor says so)', async () => {
  const replies = ['I did not receive your question, only the context.', 'fine'];
  const bodies = [];
  const srv = http.createServer((req, res) => {
    let b = '';
    req.on('data', (d) => (b += d));
    req.on('end', () => {
      const j = JSON.parse(b);
      bodies.push(j);
      res.setHeader('content-type', 'application/json');
      res.end(JSON.stringify({ choices: [{ message: { content: j.model === 'qwen4' ? replies[0] : 'ok <truncated 58390 bytes> ok' } }], usage: { prompt_tokens: 1, completion_tokens: 1 } }));
    });
  });
  await new Promise((ok) => srv.listen(0, '127.0.0.1', ok));
  const s = server({ SECOND_OPINION_DATA_DIR: dataDir(httpPanelCfg(`http://127.0.0.1:${srv.address().port}/v1`)) });
  try {
    await s.start();
    const r = await s.call('ask_panel', { question: 'q', include_session: false, folder: 'no', rounds: 2 });
    assert.match(r.content[0].text.split('\n')[0], /crossing NOT started: an advisor says it did not get the question, or its context arrived cut/);
    assert.match(r.content[0].text.split('\n')[0], / cross=0 /);
    assert.ok(!/=== (CROSSING|DEBATE) ROUND/.test(r.content[0].text));
    assert.equal(bodies.length, 2, 'only the first answers');
  } finally { s.close(); srv.close(); }
});

// ---------- usage per turn (agy reports conversation totals) ----------

test('turnUsage: three cumulative agy results → per-turn uncached, cached and output', () => {
  const seq = [{ input: 32383, cached: 0, output: 900 }, { input: 35028, cached: 30326, output: 1013 }, { input: 37363, cached: 61248, output: 1150 }];
  let tot = null;
  const turns = seq.map((c) => { const u = turnUsage(c, tot); tot = u.tot; return [u.input, u.cached, u.output]; });
  assert.deepEqual(turns, [[32383, 0, 900], [2645, 30326, 113], [2335, 30922, 137]]);
  assert.deepEqual(turnUsage({ input: 5 }, { input: 9, cached: 0, output: 0 }), { input: 0, cached: 0, output: 0, tot: { input: 5, cached: 0, output: 0 } }, 'never negative');
});

test('agy follow_up through the bundle: the header, the log and the live end event show this turn, not the conversation totals', async () => {
  const seq = [
    { input_tokens: 32383, cache_read_tokens: 0, output_tokens: 900 },
    { input_tokens: 35028, cache_read_tokens: 30326, output_tokens: 1013 },
    { input_tokens: 37363, cache_read_tokens: 61248, output_tokens: 1150 },
  ];
  const dir = tmp('so-seq-');
  const d = dataDir();
  const s = server({ SECOND_OPINION_DATA_DIR: d, SECOND_OPINION_AGY: FAKE, FAKE_AGY_USAGE_SEQ: JSON.stringify(seq), FAKE_AGY_SEQ_FILE: path.join(dir, 'n') });
  try {
    await s.start();
    const r1 = await s.call('ask', { model: 'neon', question: 'q', include_session: false, folder: 'no' });
    assert.match(r1.content[0].text, /32\.4k→900 tokens/);
    const id = threadId(r1.content[0].text);
    assert.match((await s.call('ask', { follow_up: id, question: 'q2' })).content[0].text, /2\.6k \(\+30\.3k cached\)→113 tokens/);
    assert.match((await s.call('ask', { follow_up: id, question: 'q3' })).content[0].text, /2\.3k \(\+30\.9k cached\)→137 tokens/);
    const log = readLog(path.join(d, 'second-opinion.log.jsonl')).filter((x) => x.model === 'neon');
    assert.deepEqual(log.map((x) => [x.input_tokens, x.cached_tokens, x.output_tokens]), [[32383, undefined, 900], [2645, 30326, 113], [2335, 30922, 137]]);
    assert.deepEqual(readThread(threadsDir(d), id).members.neon.state.tot, { input: 37363, cached: 61248, output: 1150 });
  } finally { s.close(); }
});

// ---------- session threads: context continue / fresh / blind, effort defaults, roles ----------

test('transcriptDelta: only the parts after the mark, the thread\'s own consults left out; a missing mark = compacted', () => {
  const parts = [{ id: 'a:0', text: 'one' }, { id: 'b:0', text: 'two' }, { id: 'c:0', text: '[result] thread so-x answer' }, { id: 'd:0', text: 'three' }];
  const d = transcriptDelta(parts, 'a:0', (p) => p.text.includes('so-x'));
  assert.deepEqual([d.ok, d.text, d.count, d.last], [true, 'two\n\nthree', 2, 'd:0']);
  assert.deepEqual(transcriptDelta(parts, 'd:0'), { ok: true, text: '', count: 0, last: 'd:0' });
  assert.match(transcriptDelta(parts, 'gone:0').reason, /compacted or rewound/);
  assert.equal(transcriptDelta(parts, null).ok, false);
});

test('pickMode: explicit context wins; effort low-high continue, xhigh fresh after N turns, max fresh (panel: one blind)', () => {
  for (const e of [null, 'low', 'medium', 'high']) assert.equal(pickMode({ effort: e, turns: 40 }).mode, 'continue', String(e));
  assert.equal(pickMode({ effort: 'xhigh', turns: 5, freshAfter: 6 }).mode, 'continue');
  const x = pickMode({ effort: 'xhigh', turns: 6, freshAfter: 6 });
  assert.equal(x.mode, 'fresh'); assert.match(x.why, /xhigh .* 6 turns/);
  assert.deepEqual(pickMode({ effort: 'max' }).blindOne, false);
  assert.deepEqual([pickMode({ effort: 'max', panel: true }).mode, pickMode({ effort: 'max', panel: true }).blindOne], ['fresh', true]);
  for (const c of ['continue', 'fresh', 'blind']) assert.deepEqual([pickMode({ explicit: c, effort: 'max', panel: true }).mode, pickMode({ explicit: c, effort: 'max', panel: true }).why], [c, 'chosen by the agent']);
  assert.match(roleText('red_team'), /counter-example/); assert.match(roleText('oracle'), /Before you look/); assert.equal(roleText(null), '');
});

test('findSessionThread: newest thread of that key, none once it is older than the thread lifetime', () => {
  const d = tmp('so-st-');
  const k = sessionKey('S1', ['neon']);
  assert.equal(k, 'S1|neon'); assert.equal(sessionKey('S1', ['neon', 'argon', 'neon'], true), 'S1|argon,neon|panel');
  const old = { id: newThreadId('neon'), created: '2026-01-01T00:00:00Z', updated: '2026-01-01T00:00:00Z', members: { neon: { turns: 1 } }, session: { key: k, last: 'x' } };
  saveThread(d, old);
  assert.equal(findSessionThread(d, k)?.id, old.id); // saveThread stamps updated = now
  assert.equal(findSessionThread(d, k, Date.now() + 15 * 86400e3), null, 'expired');
  assert.equal(findSessionThread(d, 'S2|neon'), null, 'other session');
});

// A Claude session file the test can grow (append) or compact (rewrite without the old entries).
function growingSession() {
  const cc = tmp('so-grow-');
  const SID = '44444444-3333-4444-8555-666666666666';
  const file = path.join(cc, 'projects', 'p', SID + '.jsonl');
  fs.mkdirSync(path.dirname(file), { recursive: true });
  let n = 0, prev = null;
  const entry = (text) => { const type = n % 2 ? 'assistant' : 'user'; const o = { type, uuid: `g${n++}`, parentUuid: prev, message: { role: type, content: [{ type: 'text', text }] } }; prev = o.uuid; return JSON.stringify(o) + '\n'; };
  const add = (...texts) => fs.appendFileSync(file, texts.map(entry).join(''));
  const compact = (summary) => { prev = null; fs.writeFileSync(file, JSON.stringify({ type: 'user', isCompactSummary: true, uuid: `g${n++}`, parentUuid: null, message: { role: 'user', content: summary } }) + '\n'); prev = `g${n - 1}`; };
  return { cc, SID, add, compact };
}

test('context continue: the 2nd consult resumes the session thread with only the transcript since; compaction, fresh and a too-big delta start a new thread', async () => {
  const g = growingSession();
  g.add('OLD-PART-ALPHA plan the cache', 'OLD-PART-BETA first idea');
  const flog = path.join(tmp('so-log-'), 'agy.jsonl');
  const d = dataDir();
  const s = server({ SECOND_OPINION_DATA_DIR: d, CLAUDE_CONFIG_DIR: g.cc, SECOND_OPINION_AGY: FAKE, FAKE_AGY_LOG: flog });
  const sent = () => readLog(flog).filter((x) => x.content).pop();
  try {
    await s.start();
    const base = { model: 'neon', session_id: g.SID, folder: 'no' };
    const r1 = await s.call('ask', { ...base, question: 'Q1' });
    assert.ok(!r1.isError, r1.content[0].text);
    assert.match(r1.content[0].text, /context continue \(default\): first consult of this session with neon, new session thread/);
    const id = threadId(r1.content[0].text.replace(/^[^\n]*?(thread so-)/, '$1'));
    assert.match(sent().content, /OLD-PART-ALPHA/);
    assert.equal(readThread(threadsDir(d), id).session.key, `${g.SID}|neon`);

    g.add(`[result] the answer of ${id}: SHOULD-NOT-COME-BACK`, 'NEW-PART-GAMMA I changed the plan');
    const r2 = await s.call('ask', { ...base, question: 'Q2' });
    assert.ok(!r2.isError, r2.content[0].text);
    // The first line opens with the tag a hook reads and the counts; what the server did with the context comes after.
    assert.match(r2.content[0].text, new RegExp(`^\\[context_used=continue by=default\\] families=1 answered=1 failed=0 cross=0 truncated=0 avail=\\d+ delta=0 · effort [^·]+ · context continue \\(default\\): session thread ${id}, 1 new transcript blocks since the last consult · thread ${id}`));
    assert.match(r2.content[0].text, /turn 2/);
    const c2 = sent();
    assert.ok(c2.conversation, 'same agy conversation');
    assert.match(c2.content, /<session_since_last_consult>[\s\S]*NEW-PART-GAMMA[\s\S]*<\/session_since_last_consult>/);
    assert.ok(!/OLD-PART-ALPHA|SHOULD-NOT-COME-BACK|<session_transcript>/.test(c2.content), 'neither the old transcript nor its own answer again');

    const r3 = await s.call('ask', { ...base, question: 'Q3' });
    assert.match(sent().content, /Nothing new in the agent's session/);
    assert.equal(threadId(r3.content[0].text.replace(/^[^\n]*?· (thread so-)/, '$1')), id);

    g.compact('SUMMARY-AFTER-COMPACT'); g.add('POST-COMPACT-DELTA');
    const r4 = await s.call('ask', { ...base, question: 'Q4' });
    assert.match(r4.content[0].text, /new thread, the session was compacted or rewound since the last consult/);
    const c4 = sent();
    assert.ok(!c4.conversation && /<session_transcript>[\s\S]*SUMMARY-AFTER-COMPACT/.test(c4.content), 'a new conversation with the whole (compacted) transcript');
    const id4 = (r4.content[0].text.match(/· thread ([a-z0-9]+-[a-z0-9]+)/) || [])[1];
    assert.ok(id4 && id4 !== id);

    const r5 = await s.call('ask', { ...base, question: 'Q5', context: 'fresh' });
    assert.match(r5.content[0].text, /context fresh \(chosen by the agent\)/);
    assert.ok(!sent().conversation);

    g.add('X'.repeat(60_000), 'Y'.repeat(60_000), 'Z'.repeat(60_000));
    const r6 = await s.call('ask', { ...base, question: 'Q6' });
    assert.match(r6.content[0].text, /new thread, the session grew too much since the last consult/);
    assert.ok(!sent().conversation);
  } finally { s.close(); }
});

test('context blind: no transcript and no plan, only the question, what the developer typed and the git delta of the folder; effort max on a panel makes the last member blind', async () => {
  const g = growingSession();
  // What the developer typed reaches a blind advisor (copied by the server); what the agent wrote does not.
  g.add('DEVELOPER-TYPED make add() subtract', 'SECRET-PLAN-OF-THE-AGENT and more of the agent story');
  const cache = path.join(ROOT, 'node_modules', '.cache');
  fs.mkdirSync(cache, { recursive: true });
  const repo = fs.mkdtempSync(path.join(cache, 'so-blind-'));
  const git = (...a) => spawnSync('git', ['-C', repo, '-c', 'user.email=t@e.st', '-c', 'user.name=t', ...a], { encoding: 'utf8' });
  git('init', '-q'); fs.writeFileSync(path.join(repo, 'calc.js'), 'export const add = (a, b) => a + b;\n'); git('add', '.'); git('commit', '-qm', 'one');
  fs.writeFileSync(path.join(repo, 'calc.js'), 'export const add = (a, b) => a - b; // CHANGED-LINE\n');
  fs.writeFileSync(path.join(repo, 'brand-new.js'), 'x');
  fs.writeFileSync(path.join(repo, '.env'), 'TOKEN=abc');
  const flog = path.join(tmp('so-log-'), 'agy.jsonl');
  const d = dataDir();
  try {
    const s = server({ SECOND_OPINION_DATA_DIR: d, CLAUDE_CONFIG_DIR: g.cc, SECOND_OPINION_AGY: FAKE, FAKE_AGY_LOG: flog });
    try {
      await s.start();
      const r = await s.call('ask', { model: 'neon', session_id: g.SID, folder: repo, question: 'BLIND-Q is this right?', context: 'blind', role: 'red_team' });
      assert.ok(!r.isError, r.content[0].text);
      // (truncated=1: the new .env is named, not sent, so the advisor did not get everything; delta=2: the two files it did get)
      assert.match(r.content[0].text, /^\[context_used=blind by=agent\] families=1 answered=1 failed=0 cross=0 truncated=1 avail=\d+ delta=2 · effort [^·]+ · context blind \(chosen by the agent\) · /);
      assert.match(r.content[0].text.split('\n')[0], /blind: no transcript · delta since HEAD \([^)]*\) \([0-9a-f]{10}\): 0 commits, 1 changed \+ 2 new files; sent 2 \(1 new\); NOT sent in full: 1 hidden by name; base set by the server/);
      const c = readLog(flog).filter((x) => x.content).pop().content;
      assert.ok(!/SECRET-PLAN|<session_transcript>/.test(c), 'no transcript');
      assert.match(c, /<owner_request>[\s\S]*DEVELOPER-TYPED make add\(\) subtract[\s\S]*<\/owner_request>/);
      assert.match(c, /<git_delta>[\s\S]*CHANGED-LINE[\s\S]*brand-new\.js[\s\S]*<\/git_delta>/);
      assert.ok(!c.includes('TOKEN=abc'));
      assert.match(c, /look like key or credential files \(named, never shown\): \.env/);
      assert.match(c, /<your_role>\nRED TEAM[\s\S]*<agent_question>\nThis question was written by the agent[^\n]*\nBLIND-Q/);
      const th = listThreads(threadsDir(d))[0];
      assert.equal(th.session, undefined, 'a blind consult never becomes the session thread');
    } finally { s.close(); }

    fs.writeFileSync(flog, '');
    const p = server({ SECOND_OPINION_DATA_DIR: d, CLAUDE_CONFIG_DIR: g.cc, SECOND_OPINION_AGY: FAKE, FAKE_AGY_LOG: flog, CLAUDE_EFFORT: 'max' });
    try {
      await p.start();
      const r = await p.call('ask_panel', { models: ['argon', 'neon'], session_id: g.SID, folder: repo, question: 'PANEL-Q', roles: { argon: 'oracle' } });
      assert.ok(!r.isError, r.content[0].text);
      assert.match(r.content[0].text, /^\[context_used=fresh\+blind_one by=default\] families=1 answered=2 failed=0 cross=0 truncated=1 avail=\d+ delta=2 · effort [^·]+ · context fresh \(effort max: an independent answer, one member blind\) · [^\n]*neon blind/);
      const cs = readLog(flog).filter((x) => x.content).map((x) => x.content);
      assert.equal(cs.length, 3, 'the oracle in its two calls, and the blind member');
      const withT = cs.filter((x) => x.includes('SECRET-PLAN')), without = cs.filter((x) => !x.includes('SECRET-PLAN'));
      assert.equal(withT.length, 1, 'only the second call of the oracle has the transcript');
      assert.match(withT[0], /<your_role>\nORACLE/);
      // The first call of the oracle: the problem, before it sees the session, the folder or the change.
      const first = without.filter((x) => !x.includes('CHANGED-LINE')), blind = without.filter((x) => x.includes('CHANGED-LINE'));
      assert.equal(first.length, 1); assert.equal(blind.length, 1);
      assert.match(first[0], /PANEL-Q/);
      assert.ok(!blind[0].includes('<your_role>'));
    } finally { p.close(); }
  } finally { fs.rmSync(repo, { recursive: true, force: true }); }
});

test('scrub stays linear: a 300k-character run without spaces in the transcript does not hang the consult (email pattern bounded)', async () => {
  const g = growingSession();
  g.add('A'.repeat(300_000), 'mail me at someone.here@example.org please');
  const s = server({ SECOND_OPINION_DATA_DIR: dataDir(), CLAUDE_CONFIG_DIR: g.cc, SECOND_OPINION_AGY: FAKE });
  try {
    await s.start();
    const t = Date.now();
    const r = await s.call('ask', { model: 'neon', session_id: g.SID, folder: 'no', question: 'q', dry_run: true, max_kchars: 2000 });
    assert.ok(Date.now() - t < 5000, `took ${Date.now() - t} ms`);
    assert.match(r.content[0].text, /\[email\] please/);
    assert.ok(!r.content[0].text.includes('someone.here@'));
  } finally { s.close(); }
});

test('HTTP session thread: continue re-sends the history (a stable prefix the provider caches); cached tokens shown apart and billed at the cache price', async () => {
  const o = await fakeOpenAI({ cache: true });
  const g = growingSession();
  g.add('HTTP-OLD context of the work');
  const c = template();
  c.providers.local.base = o.base;
  c.models.qwen.enabled = true;
  c.models.qwen.price = [0.1, 0.5, 0.01];
  const d = dataDir(c);
  const s = server({ SECOND_OPINION_DATA_DIR: d, CLAUDE_CONFIG_DIR: g.cc });
  try {
    await s.start();
    const r1 = await s.call('ask', { model: 'qwen', session_id: g.SID, question: 'H1' });
    assert.ok(!r1.isError, r1.content[0].text);
    g.add('HTTP-NEW what changed');
    const r2 = await s.call('ask', { model: 'qwen', session_id: g.SID, question: 'H2' });
    assert.match(r2.content[0].text, /context continue \(default\): session thread qwen-/);
    const b2 = o.bodies[1].messages;
    assert.equal(JSON.stringify(b2.slice(0, -1)), JSON.stringify([...o.bodies[0].messages, { role: 'assistant', content: 'qwen4 saw 2 messages' }]), 'same prefix as before');
    assert.match(JSON.stringify(b2.at(-1).content), /session_since_last_consult[\s\S]*HTTP-NEW/);
    const log = readLog(path.join(d, 'second-opinion.log.jsonl'));
    const last = log.at(-1);
    assert.ok(last.cached_tokens > 0 && last.input_tokens < last.cached_tokens, JSON.stringify(last));
    assert.match(r2.content[0].text, /— [\d.]+ s · \d+ \(\+[\d.]+k cached\)→3 tokens/);
    assert.ok(Math.abs(last.cost - (last.input_tokens * 0.1 + last.cached_tokens * 0.01 + 3 * 0.5) / 1e6) < 1e-12, String(last.cost));
  } finally { s.close(); o.srv.close(); }
});

// ---------- HTTP models with tools ----------

// A fake OpenAI-compatible server driven by `turn(body, n)`, which returns the assistant message (or { status, error }).
function fakeToolServer(turn) {
  const bodies = [];
  const srv = http.createServer((req, res) => {
    let b = '';
    req.on('data', (d) => (b += d));
    req.on('end', () => {
      const j = JSON.parse(b);
      bodies.push(j);
      const m = turn(j, bodies.length);
      res.setHeader('content-type', 'application/json');
      if (m.status) { res.statusCode = m.status; return res.end(JSON.stringify({ error: { message: m.error } })); }
      res.end(JSON.stringify({ choices: [{ message: m }], usage: m.usage || { prompt_tokens: 100, completion_tokens: 5 } }));
    });
  });
  return new Promise((ok) => srv.listen(0, '127.0.0.1', () => ok({ srv, bodies, base: `http://127.0.0.1:${srv.address().port}/v1` })));
}
const call = (id, name, args) => ({ id, type: 'function', function: { name, arguments: JSON.stringify(args) } });
function toolProject() {
  const cache = path.join(ROOT, 'node_modules', '.cache');
  fs.mkdirSync(cache, { recursive: true });
  const top = fs.mkdtempSync(path.join(cache, 'so-http-'));
  const proj = path.join(top, 'proj'), outside = path.join(top, 'outside');
  fs.mkdirSync(path.join(proj, 'src'), { recursive: true }); fs.mkdirSync(outside);
  fs.writeFileSync(path.join(proj, 'src', 'deep.rs'), 'fn helper() {}\n// the answer is KESTREL-58\nfn main() { helper(); }\n');
  fs.writeFileSync(path.join(proj, 'README.md'), 'A small test project.\n');
  fs.writeFileSync(path.join(proj, '.env'), 'API_TOKEN=do-not-leak-123456');
  fs.writeFileSync(path.join(outside, 'secret.txt'), 'OUTSIDE-SECRET');
  let junction = true;
  try { fs.symlinkSync(outside, path.join(proj, 'link'), 'junction'); } catch { junction = false; }
  return { top, proj, junction };
}
function httpToolCfg(base, extra = {}) {
  const c = template();
  c.providers.local.base = base;
  c.models.qwen.enabled = true;
  Object.assign(c.models.qwen, extra.model || {});
  Object.assign(c, extra.top || {});
  return c;
}

test('HTTP tools: parallel read + grep in one round, then the answer; tree in the context; header and log count rounds, reads and searches; follow-up keeps the tool turns', async () => {
  const p = toolProject();
  const o = await fakeToolServer((b, n) => n === 1
    ? { content: null, tool_calls: [call('c1', 'grep', { pattern: 'answer is' }), call('c2', 'read_file', { path: 'src/deep.rs', start_line: 2, end_line: 2 })] }
    : { content: `final: ${b.messages.filter((m) => m.role === 'tool').map((m) => m.content).join(' | ')}` });
  const d = dataDir(httpToolCfg(o.base));
  const s = server({ SECOND_OPINION_DATA_DIR: d });
  try {
    await s.start();
    const r = await s.call('ask', { model: 'qwen', question: 'Where is the answer?', include_session: false, folder: p.proj });
    assert.ok(!r.isError, r.content[0].text);
    const t = r.content[0].text;
    assert.match(t, /1 tool round · read 1 file · 1 search/);
    assert.match(t, /src\/deep\.rs:2: \/\/ the answer is KESTREL-58/);
    assert.match(t, /2: \/\/ the answer is KESTREL-58/);
    const first = o.bodies[0];
    assert.deepEqual(first.tools.map((x) => x.function.name), ['read_file', 'list_dir', 'grep', 'glob']);
    assert.match(first.messages[0].content, /read_file, list_dir, grep and glob/);
    assert.match(first.messages[1].content, /<folder_tree[\s\S]*deep\.rs/);
    assert.ok(!first.messages[1].content.includes('.env'), 'key files are not in the tree');
    const tools = o.bodies[1].messages.filter((m) => m.role === 'tool');
    assert.deepEqual(tools.map((m) => m.tool_call_id), ['c1', 'c2'], 'both calls of the round answered, in order');
    const log = readLog(path.join(d, 'second-opinion.log.jsonl')).at(-1);
    assert.deepEqual([log.tool_rounds, log.reads, log.searches, log.input_tokens], [1, 1, 1, 200]);
    const id = threadId(t);
    const r2 = await s.call('ask', { follow_up: id, question: 'And?' });
    assert.ok(!r2.isError, r2.content[0].text);
    const hist = o.bodies[2].messages;
    assert.ok(hist.some((m) => m.role === 'assistant' && m.tool_calls?.length === 2) && hist.filter((m) => m.role === 'tool').length === 2, 'the tool turns stay in the history');
  } finally { s.close(); o.srv.close(); fs.rmSync(p.top, { recursive: true, force: true }); }
});

test('HTTP tools: "..", a junction out of the folder, key files and SKIP folders are refused; list_dir hides key files', async () => {
  const p = toolProject();
  const o = await fakeToolServer((b, n) => n === 1
    ? { content: null, tool_calls: [call('a', 'read_file', { path: '../outside/secret.txt' }), call('b', 'read_file', { path: 'link/secret.txt' }), call('c', 'read_file', { path: '.env' }), call('d', 'list_dir', {}), call('e', 'grep', { pattern: 'OUTSIDE-SECRET|do-not-leak' }), call('f', 'read_file', { path: path.join(p.top, 'outside', 'secret.txt') }), call('g', 'nope', {})] }
    : { content: 'done' });
  const s = server({ SECOND_OPINION_DATA_DIR: dataDir(httpToolCfg(o.base)) });
  try {
    await s.start();
    const r = await s.call('ask', { model: 'qwen', question: 'q', include_session: false, folder: p.proj });
    assert.ok(!r.isError, r.content[0].text);
    const out = Object.fromEntries(o.bodies[1].messages.filter((m) => m.role === 'tool').map((m) => [m.tool_call_id, m.content]));
    assert.match(out.a, /^ERROR: .*outside the project folder/);
    if (p.junction) assert.match(out.b, /^ERROR: .*(points outside|outside the project folder)/);
    assert.match(out.c, /^ERROR: .*key or credential file/);
    assert.ok(!out.d.includes('.env') && out.d.includes('src/'), out.d);
    assert.match(out.e, /^0 matches/);
    assert.match(out.f, /^ERROR: .*outside the project folder/);
    assert.match(out.g, /^ERROR: unknown tool "nope"/);
    const outputs = Object.values(out).join('\n');
    assert.ok(!/OUTSIDE-SECRET|do-not-leak-123456/.test(outputs), 'no tool output carries what is outside or in .env');
  } finally { s.close(); o.srv.close(); fs.rmSync(p.top, { recursive: true, force: true }); }
});

test('HTTP tools: the round limit and the cost cap force a final answer without tools', async () => {
  const p = toolProject();
  const greedy = (b) => (b.tool_choice === 'none' ? { content: `forced: ${b.messages.at(-1).content}` } : { content: null, tool_calls: [call(`x${b.messages.length}`, 'list_dir', {})], usage: { prompt_tokens: 1_000_000, completion_tokens: 0 } });
  for (const [extra, re] of [[{ top: { http_tool_rounds: 2 } }, /stopped at 2 tool rounds/], [{ model: { price: [0.3, 1] } }, /stopped at \$0\.50 of cost/]]) {
    const o = await fakeToolServer(greedy);
    const s = server({ SECOND_OPINION_DATA_DIR: dataDir(httpToolCfg(o.base, extra)) });
    try {
      await s.start();
      const r = await s.call('ask', { model: 'qwen', question: 'q', include_session: false, folder: p.proj });
      assert.ok(!r.isError, r.content[0].text);
      assert.match(r.content[0].text, re);
      assert.match(r.content[0].text, /forced: Limit reached .*no more tool calls/);
      assert.equal(o.bodies.at(-1).tool_choice, 'none');
      assert.ok(o.bodies.length <= 3, `${o.bodies.length} requests`);
    } finally { s.close(); o.srv.close(); }
  }
  fs.rmSync(p.top, { recursive: true, force: true });
});

test('HTTP tools: a model without tool support answers without them and the header says so; tools: false sends none', async () => {
  const p = toolProject();
  const o = await fakeToolServer((b) => (b.tools ? { status: 400, error: 'This model does not support tools' } : { content: 'plain answer' }));
  const s = server({ SECOND_OPINION_DATA_DIR: dataDir(httpToolCfg(o.base)) });
  try {
    await s.start();
    const r = await s.call('ask', { model: 'qwen', question: 'q', include_session: false, folder: p.proj });
    assert.ok(!r.isError, r.content[0].text);
    assert.match(r.content[0].text, /no tools: this model answers only from what was sent/);
    assert.match(r.content[0].text, /plain answer/);
    assert.match(o.bodies[1].messages[0].content, /You have no tools/);
  } finally { s.close(); o.srv.close(); }
  const o2 = await fakeToolServer(() => ({ content: 'ok' }));
  const s2 = server({ SECOND_OPINION_DATA_DIR: dataDir(httpToolCfg(o2.base, { model: { tools: false } })) });
  try {
    await s2.start();
    const r = await s2.call('ask', { model: 'qwen', question: 'q', include_session: false, folder: p.proj, dry_run: true });
    assert.match(r.content[0].text, /folder ignored \(this model has no tools\)/);
  } finally { s2.close(); o2.srv.close(); fs.rmSync(p.top, { recursive: true, force: true }); }
});
