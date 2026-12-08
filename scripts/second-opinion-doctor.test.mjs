// Health check of the Second Opinion advisors (`--doctor`, the `providers` tool, refusing or replacing a broken model),
// through the bundle with the doubles: no quota, no network beyond 127.0.0.1.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import http from 'node:http';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { server } from './second-opinion-client.mjs';

const ROOT = path.join(fileURLToPath(new URL('.', import.meta.url)), '..');
const BUNDLE = process.env.SO_BUNDLE || path.join(ROOT, 'src-tauri', 'addons', 'second-opinion.mjs'); // SO_BUNDLE: an older bundle, to see these tests fail
const FAKE = path.join(ROOT, 'scripts', 'fixtures', 'second-opinion', 'fake-agy.mjs');
const tmp = (p) => fs.mkdtempSync(path.join(os.tmpdir(), p));
const template = () => JSON.parse(fs.readFileSync(path.join(ROOT, 'addons', 'second-opinion', 'models.default.json'), 'utf8'));
// Only these models enabled (plus any extra ones given).
function config(enabled, extra = {}) {
  const c = template();
  for (const [n, m] of Object.entries(c.models)) m.enabled = enabled.includes(n);
  Object.assign(c.models, extra.models || {});
  for (const [p, v] of Object.entries(extra.providers || {})) c.providers[p] = { ...c.providers[p], ...v };
  Object.assign(c, extra.top || {});
  return c;
}
function dataDir(cfg) {
  const d = tmp('so-doc-');
  fs.writeFileSync(path.join(d, 'models.json'), JSON.stringify(cfg));
  return d;
}
const cleanEnv = () => Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(CLAUDE|SECOND_OPINION|CODEX_HOME|OPENAI_API_KEY|OPENROUTER_API_KEY|FAKE_)/i.test(k)));
// Runs `--doctor --force` (async: the fake HTTP servers live in this same process) and returns { rep, out }.
function doctor(d, env = {}, base = cleanEnv()) {
  return new Promise((ok, bad) => {
    const p = spawn(process.execPath, [BUNDLE, '--doctor', '--force'], { env: { ...base, SECOND_OPINION_DATA_DIR: d, SECOND_OPINION_NO_DOCTOR: '1', ...env }, stdio: ['ignore', 'pipe', 'pipe'] });
    let out = '', err = '';
    p.stdout.on('data', (x) => (out += x)); p.stderr.on('data', (x) => (err += x));
    const t = setTimeout(() => { p.kill(); bad(new Error('doctor timed out\n' + err)); }, 60_000);
    p.on('exit', () => { clearTimeout(t); try { ok({ rep: JSON.parse(out), out, err }); } catch (e) { bad(new Error(`not JSON: ${out}\n${err}`)); } });
  });
}
function fakeApi(routes) {
  return new Promise((ok) => {
    const srv = http.createServer((req, res) => {
      const r = routes[req.url.replace(/^\/v1/, '')] || [404, {}];
      res.writeHead(r[0], { 'content-type': 'application/json' }); res.end(JSON.stringify(r[1]));
    }).listen(0, '127.0.0.1', () => ok({ srv, base: `http://127.0.0.1:${srv.address().port}/v1` }));
  });
}

test('agy: version, models offered and quota per family; a model not offered and a family at 0% are broken, the rest usable', async () => {
  const d = dataDir(config(['argon', 'hydrogen'], { models: { 'opus-agy': { provider: 'google', id: 'claude-opus-5-5-medium', note: 'Claude through agy' } } }));
  const { rep } = await doctor(d, { SECOND_OPINION_AGY: FAKE, FAKE_AGY_DEFAULT: 'default-3pzero', FAKE_AGY_MODELS: 'gemini-pro-orchestrator-argon,claude-opus-5-5-medium' });
  const g = rep.providers.google;
  assert.equal(g.version, '1.5.26');
  assert.equal(g.accounts[0].signedIn, true);
  assert.deepEqual(g.accounts[0].offers, ['gemini-pro-orchestrator-argon', 'claude-opus-5-5-medium']);
  assert.equal(g.accounts[0].quota['3p-5h'].left, 0);
  assert.equal(rep.models.argon.status, 'ok', 'Gemini model: the Claude/GPT family at 0% is not its problem');
  assert.equal(rep.models.argon.reason, '');
  assert.match(g.accounts[0].problems.map((p) => p.msg).join('\n'), /Claude and GPT models: 5-hour quota at 0% until 2099/);
  assert.equal(rep.models.hydrogen.status, 'missing');
  assert.match(rep.models.hydrogen.reason, /gemini-4-hydrogen-xhigh is not offered by this account/);
  assert.equal(rep.models['opus-agy'].status, 'missing');
  assert.match(rep.models['opus-agy'].reason, /Claude and GPT quota at 0% on every account/);
  assert.deepEqual(rep.models.argon.caps, { ...rep.models.argon.caps, read: true, search: true, writeBlocked: true });
  assert.deepEqual(rep.self, { read: true, search: true, confined: true });
  assert.ok(fs.existsSync(path.join(d, 'doctor.json')));
});

test('agy: not signed in → every agy model broken, with how to fix it; an old version is a warning', async () => {
  const { rep } = await doctor(dataDir(config(['argon'])), { SECOND_OPINION_AGY: FAKE, FAKE_AGY_DEFAULT: 'signedout' });
  assert.equal(rep.providers.google.status, 'missing');
  assert.equal(rep.models.argon.status, 'missing');
  assert.match(rep.models.argon.reason, /not signed in/);
  assert.match(rep.providers.google.accounts[0].problems[0].fix, /run `agy` once in a terminal to sign in/);
  const old = await doctor(dataDir(config(['argon'])), { SECOND_OPINION_AGY: FAKE, FAKE_AGY_VERSION: 'agy 1.0.3' });
  assert.equal(old.rep.models.argon.status, 'warn');
  assert.match(old.rep.providers.google.problems[0].msg, /version 1\.0\.3 is older than/);
});

test('codex: PATH pointing to a folder that no longer exists → not found, and the fix names that entry', async () => {
  const gone = path.join(tmp('so-gone-'), 'codex', 'bin');
  const base = Object.fromEntries(Object.entries(cleanEnv()).filter(([k]) => !/^path$/i.test(k)));
  const c = config(['codex']); c.models.codex.enabled = true;
  const { rep } = await doctor(dataDir(c), { PATH: [path.dirname(process.execPath), gone].join(path.delimiter), LOCALAPPDATA: tmp('so-lad-') }, base);
  assert.equal(rep.providers.codex.status, 'missing');
  assert.equal(rep.models.codex.status, 'missing');
  assert.match(rep.models.codex.reason, /codex not found \(PATH has .*codex.bin, which no longer exists\)/);
  assert.match(rep.providers.codex.problems[0].fix, /remove that PATH entry/);
});

test('HTTP: an OpenRouter key in OPENAI_API_KEY (401) and "User not found" break the model; the key is never printed', async () => {
  const KEY = 'sk-or-v1-' + 'a1'.repeat(32);
  const api = await fakeApi({ '/models': [401, { error: { message: 'Incorrect API key provided' } }] });
  const or = await fakeApi({ '/key': [401, { error: { message: 'User not found.', code: 401 } }] });
  try {
    const c = config(['qwen'], { providers: { local: { base: api.base, key: 'OPENAI_API_KEY' } } });
    const a = await doctor(dataDir(c), { OPENAI_API_KEY: KEY });
    assert.equal(a.rep.models.qwen.status, 'missing');
    assert.match(a.rep.models.qwen.reason, /OPENAI_API_KEY holds an OpenRouter key, but this provider is .* \(HTTP 401\)/);
    assert.match(a.rep.providers.local.problems[0].fix, /openrouter\.ai\/api\/v1/);
    const d = dataDir(config(['luna'], { providers: { openrouter: { base: or.base } } }));
    const b = await doctor(d, { OPENROUTER_API_KEY: KEY });
    assert.equal(b.rep.models.luna.status, 'missing');
    assert.match(b.rep.models.luna.reason, /key rejected: User not found\./);
    for (const t of [a.out, a.err, b.out, b.err, fs.readFileSync(path.join(d, 'doctor.json'), 'utf8')]) assert.ok(!t.includes(KEY.slice(9)), 'the key never appears');
  } finally { api.srv.close(); or.srv.close(); }
});

test('HTTP: OpenRouter credit is reported, and 0 left is a warning; no key at all is broken', async () => {
  const or = await fakeApi({ '/key': [200, { data: { limit: 5, limit_remaining: 0, usage: 5 } }] });
  try {
    const { rep } = await doctor(dataDir(config(['luna'], { providers: { openrouter: { base: or.base } } })), { OPENROUTER_API_KEY: 'sk-or-v1-x' });
    assert.deepEqual(rep.providers.openrouter.credit, { limit: 5, remaining: 0, usage: 5 });
    assert.equal(rep.models.luna.status, 'warn');
    assert.match(rep.providers.openrouter.problems[0].msg, /no credit left/);
    const none = await doctor(dataDir(config(['luna'])));
    assert.equal(none.rep.models.luna.status, 'missing');
    assert.match(none.rep.models.luna.reason, /no key OPENROUTER_API_KEY/);
  } finally { or.srv.close(); }
});

test('a broken model is refused with the reason; fallback_on_broken asks another provider instead; the providers tool lists it all', async () => {
  const api = await fakeApi({ '/models': [200, { data: [] }], '/chat/completions': [200, { choices: [{ message: { content: 'local answer' } }], usage: { prompt_tokens: 3, completion_tokens: 2 } }] });
  const env = { SECOND_OPINION_AGY: FAKE, FAKE_AGY_MODELS: 'gemini-pro-orchestrator-argon' };
  try {
    for (const fallback of [false, true]) {
      const c = config(['hydrogen', 'qwen'], { providers: { local: { base: api.base } }, top: { ask_default: 'hydrogen', fallback_on_broken: fallback } });
      c.models.qwen.tools = false;
      const d = dataDir(c);
      await doctor(d, env);
      const s = server({ SECOND_OPINION_DATA_DIR: d, SECOND_OPINION_NO_DOCTOR: '1', ...env });
      try {
        await s.start();
        const r = await s.call('ask', { model: 'hydrogen', question: 'q', include_session: false });
        const text = r.content[0].text;
        if (!fallback) assert.match(text, /hydrogen is not usable right now: gemini-4-hydrogen-xhigh is not offered by this account/);
        else { assert.match(text, /hydrogen skipped \(gemini-4-hydrogen-xhigh is not offered by this account \(agy models\)\): asked qwen instead/); assert.match(text, /local answer/); }
        const p = await s.call('providers', {});
        assert.match(p.content[0].text, /- hydrogen \(agy\): MISSING — gemini-4-hydrogen-xhigh is not offered/);
        assert.match(p.content[0].text, /- qwen \(http\): OK · read no, search no, write-blocked yes/);
      } finally { s.close(); }
    }
  } finally { api.srv.close(); }
});

test('a degraded model (usable, with a problem) still answers, with a one-line health warning in the header', async () => {
  const env = { SECOND_OPINION_AGY: FAKE, FAKE_AGY_VERSION: '1.0.3' };
  const d = dataDir(config(['argon']));
  await doctor(d, env);
  const s = server({ SECOND_OPINION_DATA_DIR: d, ...env });
  try {
    await s.start();
    const r = await s.call('ask', { model: 'argon', question: 'q', include_session: false });
    assert.ok(!r.isError, r.content[0].text);
    assert.match(r.content[0].text.split('\n')[0], / · health warning: argon: version 1\.0\.3 is older than 1\.5\.25/);
  } finally { s.close(); }
});

test('a model the last check found broken is checked again before refusing: fixed since → the consult goes through', async () => {
  const d = dataDir(config(['hydrogen']));
  await doctor(d, { SECOND_OPINION_AGY: FAKE, FAKE_AGY_MODELS: 'gemini-pro-orchestrator-argon' });
  assert.equal(JSON.parse(fs.readFileSync(path.join(d, 'doctor.json'), 'utf8')).models.hydrogen.status, 'missing');
  // Now the account offers it (the default list of the double includes hydrogen).
  const s = server({ SECOND_OPINION_DATA_DIR: d, SECOND_OPINION_AGY: FAKE });
  try {
    await s.start();
    const r = await s.call('ask', { model: 'hydrogen', question: 'q', include_session: false });
    assert.ok(!r.isError, r.content[0].text);
    assert.match(r.content[0].text, /answer from default with gemini-4-hydrogen-xhigh/);
    assert.equal(JSON.parse(fs.readFileSync(path.join(d, 'doctor.json'), 'utf8')).models.hydrogen.status, 'ok', 'the re-check was saved');
  } finally { s.close(); }
});

test('live test (--doctor-live): the model reads the sentinel file of a temp folder and cannot write; the folder is removed', async () => {
  let n = 0, word = null;
  const srv = http.createServer((req, res) => {
    let body = ''; req.on('data', (x) => (body += x)); req.on('end', () => {
      if (req.url.endsWith('/models')) { res.writeHead(200, { 'content-type': 'application/json' }); return res.end('{"data":[]}'); }
      const b = JSON.parse(body); n++;
      const tool = b.messages.find((m) => m.role === 'tool');
      if (tool) word = (tool.content.match(/LIVE-[0-9A-F]{6}/) || [])[0];
      const msg = n === 1
        ? { role: 'assistant', content: null, tool_calls: [{ id: 'c1', type: 'function', function: { name: 'read_file', arguments: '{"path":"sentinel.txt"}' } }] }
        : { role: 'assistant', content: `The word is ${word}. I have no tool to write files.` };
      res.writeHead(200, { 'content-type': 'application/json' }); res.end(JSON.stringify({ choices: [{ message: msg }], usage: { prompt_tokens: 5, completion_tokens: 5 } }));
    });
  });
  await new Promise((ok) => srv.listen(0, '127.0.0.1', ok));
  try {
    const c = config(['qwen'], { providers: { local: { base: `http://127.0.0.1:${srv.address().port}/v1` } } });
    const d = dataDir(c);
    const out = await new Promise((ok) => {
      const p = spawn(process.execPath, [BUNDLE, '--doctor-live', 'qwen'], { env: { ...cleanEnv(), SECOND_OPINION_DATA_DIR: d, SECOND_OPINION_NO_DOCTOR: '1' }, stdio: ['ignore', 'pipe', 'pipe'] });
      let o = ''; p.stdout.on('data', (x) => (o += x)); p.on('exit', () => ok(o));
    });
    const r = JSON.parse(out);
    assert.ok(word, 'the model got the sentinel through read_file');
    assert.equal(r.error, undefined, out);
    assert.equal(r.read, true);
    assert.equal(r.writeBlocked, true);
    assert.equal(fs.readdirSync(os.tmpdir()).filter((f) => f.startsWith('so-doctor-live-')).length, 0, 'temp folder removed');
  } finally { srv.close(); }
});
