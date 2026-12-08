// Privacy and robustness of the Second Opinion server: one test per bug found in the 2026-12-08 review. Every one of
// them fails on the release before the fix (rel-060). Through the bundle with the doubles (no quota, no network beyond
// 127.0.0.1), plus the pure helpers of threads.mjs.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import { server } from './second-opinion-client.mjs';
import { ROOT, FAKE, tmp, work, rm, config, dataDir, readLog, threadId, alive, sleep, text, fakeOpenAI, sentText, session, repo, write, git } from './second-opinion-testkit.mjs';
import { threadsDir, readThread, saveThread, createThread, recordTurns, inFlightGuard } from '../addons/second-opinion/threads.mjs';

const WIN = process.platform === 'win32';
const sent = (flog) => readLog(flog).filter((x) => typeof x.content === 'string');
const httpCfg = (base, extra = {}) => config(['qwen'], { providers: { local: { base } }, ...extra });

test('session_id cannot name a file outside the projects folder', async () => {
  const cc = tmp('so-trav-');
  fs.mkdirSync(path.join(cc, 'projects', 'p'), { recursive: true });
  fs.mkdirSync(path.join(cc, 'outside'));
  fs.writeFileSync(path.join(cc, 'outside', 'sess.jsonl'), JSON.stringify({ type: 'user', uuid: 'a', parentUuid: null, message: { role: 'user', content: 'TRAVERSAL-MARK-71 notes of another place' } }) + '\n');
  const flog = path.join(tmp('so-log-'), 'agy.jsonl');
  const s = server({ SECOND_OPINION_DATA_DIR: dataDir(), CLAUDE_CONFIG_DIR: cc, SECOND_OPINION_AGY: FAKE, FAKE_AGY_LOG: flog });
  try {
    await s.start();
    for (const id of ['../../outside/sess', '..\\..\\outside\\sess', 'p/../../outside/sess']) {
      const r = await s.call('ask', { model: 'argon', question: 'q', session_id: id, folder: 'no' });
      assert.ok(!sent(flog).some((x) => x.content.includes('TRAVERSAL-MARK-71')), `a file outside projects/ was sent for session_id ${id}`);
      assert.equal(r.isError, true, `session_id ${id} is refused`);
      assert.match(text(r), /not a valid session id/);
    }
    assert.equal(sent(flog).length, 0, 'nothing was sent at all');
  } finally { s.close(); }
});

test('a thread is refused when its alias now points to another address or model (the history is not sent there)', async () => {
  const a = await fakeOpenAI(), b = await fakeOpenAI();
  const d = dataDir(httpCfg(a.base));
  const s = server({ SECOND_OPINION_DATA_DIR: d });
  try {
    await s.start();
    const r1 = await s.call('ask', { model: 'qwen', question: 'PRIVATE-HISTORY-55 first question', include_session: false, folder: 'no' });
    const id = threadId(text(r1));
    assert.ok(id, text(r1));
    // The owner (or anything that can write the config) points the alias at another server.
    fs.writeFileSync(path.join(d, 'models.json'), JSON.stringify(httpCfg(b.base)));
    const r2 = await s.call('ask', { follow_up: id, question: 'second question' });
    assert.equal(b.bodies.length, 0, 'the other server got the conversation');
    assert.equal(r2.isError, true);
    assert.match(text(r2), /cannot be continued.*address changed/);
    // Same address, another model id: refused too.
    const c = httpCfg(a.base); c.models.qwen.id = 'another-model';
    fs.writeFileSync(path.join(d, 'models.json'), JSON.stringify(c));
    const r3 = await s.call('ask', { follow_up: id, question: 'third question' });
    assert.equal(r3.isError, true);
    assert.match(text(r3), /cannot be continued.*model changed/);
    assert.equal(a.bodies.length, 1, 'only the first consult reached the first server');
    // Back to where it was: the thread goes on.
    fs.writeFileSync(path.join(d, 'models.json'), JSON.stringify(httpCfg(a.base)));
    const r4 = await s.call('ask', { follow_up: id, question: 'fourth question' });
    assert.ok(!r4.isError, text(r4));
    assert.equal(a.bodies.length, 2);
  } finally { s.close(); a.srv.close(); b.srv.close(); }
});

test('an empty or refused answer is a failure: not stored as a turn and not crossed to the other advisors', async () => {
  const api = await fakeOpenAI({ reply: (j) => (j.model === 'qwen-b' ? { content: '', refusal: 'I cannot help with that' } : 'SOLID-ANSWER from qwen') });
  const c = config(['qwen'], { providers: { local: { base: api.base } }, models: { qwen2: { provider: 'local', id: 'qwen-b', enabled: true } } });
  const d = dataDir(c);
  const s = server({ SECOND_OPINION_DATA_DIR: d });
  try {
    await s.start();
    const r = await s.call('ask_panel', { models: ['qwen', 'qwen2'], question: 'q', include_session: false, folder: 'no', rounds: 1 });
    const t = text(r);
    assert.ok(!api.bodies.some((b) => sentText(b).includes('(empty answer)')), 'an empty answer was shown to another advisor as an answer');
    assert.match(t, /## qwen2 — FAILED\n.*(empty answer|refus)/);
    const id = threadId(t);
    assert.deepEqual(Object.keys(readThread(threadsDir(d), id).members), ['qwen'], 'only the advisor that answered is in the thread');
    assert.match(t, /SOLID-ANSWER/);
  } finally { s.close(); api.srv.close(); }
});

test('an invalid folder in a follow-up is refused and does not erase the folder the advisor had', async () => {
  const api = await fakeOpenAI();
  const p = repo({ 'src/a.js': 'export const a = 1;\n' });
  const d = dataDir(httpCfg(api.base));
  const s = server({ SECOND_OPINION_DATA_DIR: d });
  try {
    await s.start();
    const r1 = await s.call('ask', { model: 'qwen', question: 'q', include_session: false, folder: p.dir });
    const id = threadId(text(r1));
    const member = () => readThread(threadsDir(d), id).members.qwen;
    assert.equal(fs.realpathSync(member().folder), fs.realpathSync(p.dir));
    const before = api.bodies.length;
    for (const bad of ['relative/path', path.join(p.dir, 'does-not-exist'), path.join(p.dir, 'src', 'a.js')]) {
      const r = await s.call('ask', { follow_up: id, question: 'again', folder: bad });
      assert.equal(api.bodies.length, before, `the turn was sent anyway with folder ${bad}`);
      assert.equal(r.isError, true);
      assert.match(text(r), /folder/);
      assert.ok(member().folder, `the advisor lost its folder after folder ${bad}`);
    }
    // Without `folder` the advisor keeps reading it; "no" is the way to take it away.
    const ok = await s.call('ask', { follow_up: id, question: 'again' });
    assert.ok(!ok.isError, text(ok));
    assert.ok(api.bodies.at(-1).tools?.length, 'the folder tools are still offered');
    await s.call('ask', { follow_up: id, question: 'again', folder: 'no' });
    assert.equal(member().folder, null);
  } finally { s.close(); api.srv.close(); rm(p.top); }
});

test('secrets in lower case, camelCase, JSON-quoted keys and PEM blocks are stripped from what is sent', async () => {
  const g = session();
  const secrets = ['fake-ABCD1234efgh5678', 'fakeZZ99887766topsecret', 'fakeS3cretValue0001', 'fake-hunter2-pass', 'fakeghtoken1234567890', 'b3BlbnNzaC1rZXktdjEAAAAAfake', 'fakeJsonEnvValue4455'];
  g.human([
    'Here is my config, why does the login fail?',
    `{ "api_key": "${secrets[0]}", "user": "kestrel" }`,
    `const client = new Client({ apiKey: '${secrets[1]}' });`,
    `client_secret = ${secrets[2]}`,
    `"password": "${secrets[3]}"`,
    `export github_token=${secrets[4]}`,
    `{ "SERVICE_API_KEY": "${secrets[6]}" }`,
    '-----BEGIN OPENSSH PRIVATE KEY-----', secrets[5], 'AAAABG5vbmUAAAAEbm9uZQAAAAAAAAAB', '-----END OPENSSH PRIVATE KEY-----',
    'const password = user_password; // code, not a secret: KEEP-THIS-LINE',
  ].join('\n'));
  g.assistant('Let me look.');
  const flog = path.join(tmp('so-log-'), 'agy.jsonl');
  const s = server({ SECOND_OPINION_DATA_DIR: dataDir(), CLAUDE_CONFIG_DIR: g.cc, SECOND_OPINION_AGY: FAKE, FAKE_AGY_LOG: flog });
  try {
    await s.start();
    const r = await s.call('ask', { model: 'argon', question: 'q', session_id: g.SID, folder: 'no' });
    assert.ok(!r.isError, text(r));
    const content = sent(flog)[0].content;
    assert.match(content, /why does the login fail/);
    for (const x of secrets) assert.ok(!content.includes(x), `${x} reached the advisor`);
    assert.match(content, /user_password; \/\/ code, not a secret: KEEP-THIS-LINE/);
    assert.match(content, /"user": "kestrel"/);
  } finally { s.close(); }
});

test('an expired thread is refused on read, not only swept when a server starts', async () => {
  const dir = threadsDir(tmp('so-exp-'));
  const id = createThread(dir, { prefix: 'old', key: 'k', topic: 't', results: [{ name: 'argon', provider: 'agy', ok: true, state: { conv: 'c1' }, text: 'a' }] });
  const f = path.join(dir, id + '.json');
  const h = JSON.parse(fs.readFileSync(f, 'utf8'));
  h.created = h.updated = new Date(Date.now() - 15 * 864e5).toISOString();
  fs.writeFileSync(f, JSON.stringify(h));
  assert.throws(() => readThread(dir, id), /expired/);
  h.updated = new Date(Date.now() - 13 * 864e5).toISOString();
  fs.writeFileSync(f, JSON.stringify(h));
  assert.equal(readThread(dir, id).id, id, 'a thread used 13 days ago is still good');

  // Through the server: the thread expires while the server is running.
  const flog = path.join(tmp('so-log-'), 'agy.jsonl');
  const d = dataDir();
  const s = server({ SECOND_OPINION_DATA_DIR: d, SECOND_OPINION_AGY: FAKE, FAKE_AGY_LOG: flog });
  try {
    await s.start();
    const r1 = await s.call('ask', { model: 'argon', question: 'q', include_session: false, folder: 'no' });
    const tid = threadId(text(r1));
    const tf = path.join(threadsDir(d), tid + '.json');
    const th = JSON.parse(fs.readFileSync(tf, 'utf8'));
    th.created = th.updated = new Date(Date.now() - 20 * 864e5).toISOString();
    fs.writeFileSync(tf, JSON.stringify(th));
    const r2 = await s.call('ask', { follow_up: tid, question: 'again' });
    assert.equal(sent(flog).length, 1, 'the expired conversation was resumed');
    assert.equal(r2.isError, true);
    assert.match(text(r2), /expired/);
    const list = await s.call('threads', {});
    assert.ok(!text(list).includes(tid), 'an expired thread is not listed');
  } finally { s.close(); }
});

test('an attached file is never read whole: a huge file gives its head (declared as cut), not an error', async () => {
  const top = work('so-big-');
  const big = path.join(top, 'huge.log');
  try {
    // 200 KB of text and then 600 MB of nothing (allocated without being written): more than a string can hold.
    const line = 'HEAD-MARK-33 a log line with some text in it\n';
    fs.writeFileSync(big, line.repeat(Math.ceil(200_000 / line.length)));
    fs.truncateSync(big, 600 * (1 << 20));
    const flog = path.join(tmp('so-log-'), 'agy.jsonl');
    const s = server({ SECOND_OPINION_DATA_DIR: dataDir(), SECOND_OPINION_AGY: FAKE, FAKE_AGY_LOG: flog });
    try {
      await s.start();
      const r = await s.call('ask', { model: 'argon', question: 'q', include_session: false, folder: 'no', files: [big] });
      assert.ok(!r.isError, text(r));
      const content = sent(flog)[0].content;
      assert.match(content, /HEAD-MARK-33/, 'the head of the file was not attached');
      assert.match(content, /cut: the file is 600\.0 MB/);
      assert.ok(content.length < 150_000, `far more than the per-file cap was sent (${content.length})`);
      assert.match(text(r).split('\n')[0], /truncated=1/);
    } finally { s.close(); }
  } finally { rm(top); }
});

test('an attached path that is not a regular file (a pipe, a folder) is refused without reading it', { skip: !WIN && 'named pipes by path: Windows' }, async () => {
  const pipe = `\\\\.\\pipe\\so-test-${process.pid}-${Date.now()}`;
  const pipeSrv = net.createServer(() => {}); // accepts and never writes: a read on it would wait for ever
  await new Promise((ok) => pipeSrv.listen(pipe, ok));
  const p = repo();
  const flog = path.join(tmp('so-log-'), 'agy.jsonl');
  const s = server({ SECOND_OPINION_DATA_DIR: dataDir(), SECOND_OPINION_AGY: FAKE, FAKE_AGY_LOG: flog });
  try {
    await s.start();
    const r = await Promise.race([s.call('ask', { model: 'argon', question: 'q', include_session: false, folder: 'no', files: [pipe, p.dir, 'relative.txt'] }), sleep(8000).then(() => 'hung')]);
    assert.notEqual(r, 'hung', 'the server hung reading a pipe');
    const content = sent(flog)[0].content;
    assert.match(content, /pipe\\so-test-[^"]*">\[not attached: (a device path|not a regular file)/);
    assert.match(content, /">\[not attached: it is a folder, not a file\]/);
    assert.match(content, /<file path="relative\.txt">\[not attached: not an absolute path\]/);
  } finally { s.close(); pipeSrv.close(); rm(p.top); }
});

test('a cancelled background consult saves nothing, even if the answer arrives right after the cancel', async () => {
  const flog = path.join(tmp('so-log-'), 'agy.jsonl');
  const c = config(['argon'], { top: { background: true } });
  const d = dataDir(c);
  const s = server({ SECOND_OPINION_DATA_DIR: d, SECOND_OPINION_AGY: FAKE, FAKE_AGY_LOG: flog, FAKE_AGY_SLEEP: '450' });
  try {
    await s.start();
    const created = await s.request('tools/call', { name: 'ask', arguments: { model: 'argon', question: 'q', include_session: false, folder: 'no' }, task: { ttl: 60_000 } });
    const taskId = created.result?.task?.taskId;
    assert.ok(taskId, `no task was created: ${JSON.stringify(created).slice(0, 300)}`);
    // Wait until the advisor is really running, then cancel: its answer comes ~450 ms later.
    for (let i = 0; i < 100 && !sent(flog).length; i++) await sleep(30);
    assert.equal(sent(flog).length, 1);
    const pid = sent(flog)[0].pid;
    await s.request('tasks/cancel', { taskId });
    await sleep(1800);
    const files = fs.existsSync(threadsDir(d)) ? fs.readdirSync(threadsDir(d)).filter((f) => f.endsWith('.json')) : [];
    assert.deepEqual(files, [], 'the cancelled consult left a thread behind');
    assert.ok(!alive(pid), 'the advisor process is still running');
  } finally { s.close(); }
});

test('cutting an advisor off kills its whole process tree, not only the CLI', async () => {
  const flog = path.join(tmp('so-log-'), 'agy.jsonl');
  const s = server({ SECOND_OPINION_DATA_DIR: dataDir(), SECOND_OPINION_AGY: FAKE, FAKE_AGY_LOG: flog, FAKE_AGY_FOREIGN_MCP: '1', FAKE_AGY_GRANDCHILD: '1' });
  let child = null;
  try {
    await s.start();
    const r = await s.call('ask', { model: 'argon', question: 'q', include_session: false, folder: 'no' });
    assert.match(text(r), /cut off/);
    child = readLog(flog).find((x) => x.grandchild)?.grandchild;
    assert.ok(child, 'the double started its own process');
    for (let i = 0; i < 40 && alive(child); i++) await sleep(50);
    assert.ok(!alive(child), 'a process started by the advisor outlived the cut');
  } finally { s.close(); if (child && alive(child)) { try { process.kill(child); } catch {} } }
});

test('two processes cannot follow the same member of a thread at once, and a stale answer never overwrites a newer turn', async () => {
  // Pure: the guard of two servers on the same threads folder.
  const dir = threadsDir(tmp('so-lock-'));
  const id = createThread(dir, { prefix: 'p', key: 'k', topic: 't', results: [{ name: 'qwen', provider: 'http', ok: true, state: { messages: [] }, text: 'first' }] });
  const g1 = inFlightGuard(dir), g2 = inFlightGuard(dir);
  assert.deepEqual(g1.claim(id, ['qwen']), []);
  assert.deepEqual(g2.claim(id, ['qwen']), ['qwen'], 'a second process claimed the same member');
  g1.release(id, ['qwen']);
  assert.deepEqual(g2.claim(id, ['qwen']), []);
  g2.release(id, ['qwen']);
  // A lock left by a process that died is not a lock.
  const lock = fs.readdirSync(dir).filter((f) => f.endsWith('.lock'));
  assert.deepEqual(lock, [], 'released locks are gone');
  assert.deepEqual(g1.claim(id, ['qwen']), []);
  const lf = path.join(dir, fs.readdirSync(dir).find((f) => f.endsWith('.lock')));
  fs.writeFileSync(lf, JSON.stringify({ pid: 2 ** 22 + 12345, t: Date.now() }));
  assert.deepEqual(g2.claim(id, ['qwen']), [], 'the lock of a dead process blocked the thread');
  g2.release(id, ['qwen']);
  // Version check: an answer computed from turn 1 does not overwrite a turn 2 written meanwhile.
  recordTurns(dir, id, [{ name: 'qwen', text: 'A', state: { messages: ['A'] }, expect: 1 }]);
  const h = recordTurns(dir, id, [{ name: 'qwen', text: 'B', state: { messages: ['B'] }, expect: 1 }]);
  const m = readThread(dir, id).members.qwen;
  assert.deepEqual([m.last, m.turns, m.state.messages[0]], ['A', 2, 'A'], 'the stale answer overwrote the newer turn');
  assert.deepEqual(h.conflicts, ['qwen']);

  // Through two servers on one data folder.
  const api = await fakeOpenAI({ delay: 700 });
  const d = dataDir(httpCfg(api.base));
  const s1 = server({ SECOND_OPINION_DATA_DIR: d }), s2 = server({ SECOND_OPINION_DATA_DIR: d });
  try {
    await s1.start(); await s2.start();
    const tid = threadId(text(await s1.call('ask', { model: 'qwen', question: 'q0', include_session: false, folder: 'no' })));
    const a = s1.begin('ask', { follow_up: tid, question: 'from-one' });
    await sleep(150);
    const b = s2.begin('ask', { follow_up: tid, question: 'from-two' });
    const [ra, rb] = await Promise.all([a.done, b.done]);
    assert.ok(!ra.isError, text(ra));
    assert.equal(rb.isError, true, 'the second process followed the same thread at the same time');
    assert.match(text(rb), /already running/);
    const mem = readThread(threadsDir(d), tid).members.qwen;
    assert.equal(mem.turns, 2);
    assert.ok(mem.state.messages.some((x) => String(x.content).includes('from-one')));
  } finally { s1.close(); s2.close(); api.srv.close(); }
});

test('the folder guards compare the real place: a data folder reached through a junction, a UNC or a \\\\?\\ path', { skip: !WIN && 'junctions and UNC paths: Windows' }, async () => {
  const top = work('so-guard-');
  const real = path.join(top, 'real'), dataReal = path.join(real, 'data'), link = path.join(top, 'link-data');
  fs.mkdirSync(path.join(dataReal, 'threads'), { recursive: true });
  write(real, { 'notes.txt': 'project notes\n' });
  dataDir(config(['argon']), dataReal);
  fs.writeFileSync(path.join(dataReal, 'keys.local.json'), JSON.stringify({ SOME_KEY: 'fake-value-not-a-key' }));
  fs.symlinkSync(dataReal, link, 'junction');
  const flog = path.join(tmp('so-log-'), 'agy.jsonl');
  // The server is given its data folder through the junction; the agent then names the real place.
  const s = server({ SECOND_OPINION_DATA_DIR: link, SECOND_OPINION_AGY: FAKE, FAKE_AGY_LOG: flog });
  const other = repo();
  try {
    await s.start();
    const ask = (folder) => s.call('ask', { model: 'argon', question: 'q', include_session: false, folder, dry_run: true });
    for (const folder of [dataReal, path.join(dataReal, 'threads'), real, link]) {
      const r = await ask(folder);
      assert.match(text(r), /going without a folder/, `${folder} was shared: ${text(r).slice(0, 300)}`);
    }
    // The same places under other names.
    const long = await ask('\\\\?\\' + dataReal);
    assert.match(text(long), /going without a folder/);
    const drive = dataReal[0];
    const unc = `\\\\localhost\\${drive}$${dataReal.slice(2)}`;
    if (fs.existsSync(`\\\\localhost\\${drive}$\\`)) {
      const r = await ask(unc);
      assert.match(text(r), /going without a folder/, `the data folder was shared through ${unc}`);
      const ok = await ask(`\\\\localhost\\${drive}$${path.join(top, 'real').slice(2)}`);
      assert.match(text(ok), /going without a folder/);
    }
    // A project folder that holds none of that is still shared, also under its other names.
    const ok = await ask(other.dir);
    assert.match(text(ok), / · folder [A-Za-z]:\\/, text(ok).slice(0, 300));
    assert.match(text(await ask('\\\\?\\' + other.dir)), / · folder [A-Za-z]:\\/);
  } finally { s.close(); try { fs.rmSync(link); } catch {} rm(top); rm(other.top); }
});

test('git output keeps non-ASCII file names as they are (no octal escapes in the blind context)', async () => {
  const p = repo({ 'canción.txt': 'uno\n', 'src/normal.js': 'export const n = 1;\n' });
  fs.writeFileSync(path.join(p.dir, 'canción.txt'), 'uno\ndos CHANGED-LINE-9\n');
  fs.writeFileSync(path.join(p.dir, 'añadir.js'), 'export const nuevo = "NEW-FILE-BODY-4";\n');
  const flog = path.join(tmp('so-log-'), 'agy.jsonl');
  const s = server({ SECOND_OPINION_DATA_DIR: dataDir(), SECOND_OPINION_AGY: FAKE, FAKE_AGY_LOG: flog });
  try {
    await s.start();
    const r = await s.call('ask', { model: 'argon', question: 'q', context: 'blind', folder: p.dir });
    assert.ok(!r.isError, text(r));
    const content = sent(flog)[0].content;
    assert.match(content, /CHANGED-LINE-9/);
    assert.ok(content.includes('canción.txt'), 'the changed file is named with an escape');
    assert.ok(content.includes('añadir.js'), 'the new file is named with an escape');
    assert.ok(!/\\30[0-9]\\2[0-9]{2}/.test(content), 'octal escapes in a file name');
    assert.equal(git(p.dir, 'status', '--porcelain').split('\n').length, 2, 'the repository was not touched');
  } finally { s.close(); rm(p.top); }
});

test('the test client never hands an API key of the shell to the server under test', async () => {
  // A developer's shell often holds real keys (OPENROUTER_API_KEY, OPENAI_API_KEY...): a test that enabled a paid
  // provider by mistake would spend them. The client drops every *_API_KEY it inherits; a test passes its own in `env`.
  const api = await fakeOpenAI();
  const before = process.env.OPENROUTER_API_KEY;
  process.env.OPENROUTER_API_KEY = 'sk-or-v1-FAKE-SHELL-KEY-0000';
  const d = dataDir(config(['luna'], { providers: { openrouter: { base: api.base } } }));
  const a = server({ SECOND_OPINION_DATA_DIR: d });
  const b = server({ SECOND_OPINION_DATA_DIR: d, OPENROUTER_API_KEY: 'sk-or-v1-FAKE-TEST-KEY-0000' });
  try {
    await a.start();
    const r = await a.call('ask', { model: 'luna', question: 'q', include_session: false, folder: 'no' });
    assert.equal(api.bodies.length, 0, 'a request left with the key of the shell');
    assert.equal(r.isError, true, text(r));
    assert.match(text(r), /missing key OPENROUTER_API_KEY/);
    await b.start();
    const ok = await b.call('ask', { model: 'luna', question: 'q', include_session: false, folder: 'no' });
    assert.ok(!ok.isError, text(ok));
    assert.equal(api.bodies.length, 1, 'the key a test passes on purpose still works');
  } finally {
    a.close(); b.close(); api.srv.close(); rm(d);
    if (before === undefined) delete process.env.OPENROUTER_API_KEY; else process.env.OPENROUTER_API_KEY = before;
  }
});
