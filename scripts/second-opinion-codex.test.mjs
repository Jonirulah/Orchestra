// Codex as an advisor (`codex exec`): what the server passes to the CLI, what it reads back, and the health check of a
// Codex account. EVERY test here runs against the double (fixtures/second-opinion/fake-codex.mjs), which behaves like
// what is known of the real CLI: none of this was checked with a real Codex (it was not installed where this was
// written). Each test fails on the release before the fix (rel-060).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { server } from './second-opinion-client.mjs';
import { FAKE_CODEX, FAKE_CLAUDE, ROOT, tmp, config, dataDir, readLog, text, doctor } from './second-opinion-testkit.mjs';

/** A user home whose Default Codex home (`.codex`) is signed in with a file, a log for the double and a data folder
 *  with only `codex` enabled. The caller's own CODEX_HOME is that same Default here. */
function setup(extra = {}) {
  const user = tmp('so-user-'), home = path.join(user, '.codex'), flog = path.join(tmp('so-log-'), 'codex.jsonl');
  fs.mkdirSync(home);
  fs.writeFileSync(path.join(home, 'auth.json'), '{}');
  const d = dataDir(config(['codex']));
  return { user, home, flog, d, env: { SECOND_OPINION_DATA_DIR: d, SECOND_OPINION_CODEX: FAKE_CODEX, FAKE_CODEX_LOG: flog, SECOND_OPINION_USER_HOME: user, CODEX_HOME: home, SECOND_OPINION_CODEX_DEFAULT_HOME: home, ...extra } };
}
const header = (r) => text(r).split('\n').find((l) => l.startsWith('## ')) || '';
/** One consult to `codex` in a server of its own; returns the reply and the calls the double got. */
async function consult(a, extra = {}) {
  const s = server(a.env);
  try {
    await s.start();
    const r = await s.call('ask', { model: 'codex', question: 'q', include_session: false, folder: 'no', ...extra });
    return { r, calls: readLog(a.flog) };
  } finally { s.close(); }
}

test('Codex: the consult is not kept in its sessions folder when the CLI can run without it (--ephemeral, read from its --help)', async () => {
  const a = setup();
  const { r, calls } = await consult(a);
  assert.ok(!r.isError, text(r));
  assert.equal(calls.length, 1);
  assert.ok(calls[0].args.includes('--ephemeral'), 'the consult (with the context of the session) was left in the sessions folder of Codex');
  assert.equal(calls[0].persisted, null);
  assert.equal(fs.existsSync(path.join(a.home, 'sessions')), false);
  assert.equal(calls[0].args[0], 'exec');
  assert.equal(calls[0].args.at(-1), '-', 'the prompt still comes through stdin');
  assert.ok(!/session kept/.test(header(r)));
  // An older CLI without the flag: it is not passed (no failed attempt), the consult answers, and the header says
  // where the consult stayed.
  const b = setup({ FAKE_CODEX_OLD: '1' });
  const o = await consult(b);
  assert.ok(!o.r.isError, text(o.r));
  assert.equal(o.calls.length, 1, 'a failed attempt with a flag this CLI does not have');
  assert.ok(!o.calls[0].args.includes('--ephemeral'));
  assert.match(header(o.r), /session kept by Codex in its own folder \(this CLI has no --ephemeral\)/);
});

test('Codex: the tokens it reports (on stderr, not on stdout) reach the header, as the total they are', async () => {
  const a = setup({ FAKE_CODEX_TOKENS: '12,345' });
  const { r } = await consult(a);
  assert.ok(!r.isError, text(r));
  assert.match(header(r), /ChatGPT subscription · 12\.3k tokens in all/);
  assert.match(header(r), / \?→\? tokens /, 'a total is not an output count');
  const b = setup({ FAKE_CODEX_TOKENS: '987' });
  assert.match(header((await consult(b)).r), /ChatGPT subscription · 987 tokens in all/);
});

test('Codex: effort max goes as max to a CLI that takes it; an older one gets xhigh and the header says so; a refusal is asked again with xhigh', async () => {
  // 0.174.0 takes it: sent as it is, nothing to say.
  const a = setup();
  const one = await consult(a, { effort: 'max' });
  assert.ok(!one.r.isError, text(one.r));
  assert.deepEqual(one.calls.map((c) => c.effort), ['max'], 'max was lowered without a word');
  assert.ok(!/sent as xhigh|refused/.test(header(one.r)), header(one.r));
  // An older one does not know the level: xhigh, and said.
  const b = setup({ FAKE_CODEX_VERSION: '0.170.0' });
  const two = await consult(b, { effort: 'max' });
  assert.ok(!two.r.isError, text(two.r));
  assert.deepEqual(two.calls.map((c) => c.effort), ['xhigh']);
  assert.match(header(two.r), /effort max sent as xhigh \(Codex 0\.170\.0 does not take max; 0\.174\.0 or later does\)/);
  // A CLI that says 0.174.0 and still refuses it: once more with xhigh, and said (never a failed consult for this).
  const c = setup({ FAKE_CODEX_REJECT_MAX: '1' });
  const three = await consult(c, { effort: 'max' });
  assert.ok(!three.r.isError, text(three.r));
  assert.deepEqual(three.calls.map((x) => [x.effort, x.refused || null]), [['max', 'max'], ['xhigh', null]]);
  assert.match(header(three.r), /effort max refused by this Codex: xhigh was used/);
  // Another level is not touched.
  const d = setup();
  assert.deepEqual((await consult(d, { effort: 'high' })).calls.map((x) => x.effort), ['high']);
});

test('health check of Codex: a sign-in kept in the OS keyring counts, and what its config starts next to the advisor is said (names only)', async () => {
  const user = tmp('so-user-'), home = path.join(user, '.codex');
  fs.mkdirSync(home);
  fs.writeFileSync(path.join(home, 'keyring.marker'), '');
  const d = dataDir(config(['codex']));
  const env = { SECOND_OPINION_CODEX: FAKE_CODEX, SECOND_OPINION_USER_HOME: user, SECOND_OPINION_CODEX_DEFAULT_HOME: home };
  const a = await doctor(d, env);
  assert.equal(a.rep.providers.codex.accounts[0].signedIn, true, 'no auth.json, but `codex login status` says it is signed in');
  assert.equal(a.rep.models.codex.status, 'ok', JSON.stringify(a.rep.providers.codex));
  assert.ok(!a.out.includes('sk-FAKE'), 'what `login status` prints is never passed on (it can show a masked key)');
  // Not signed in anywhere.
  fs.rmSync(path.join(home, 'keyring.marker'));
  const b = await doctor(d, env);
  assert.equal(b.rep.providers.codex.accounts[0].signedIn, false);
  assert.match(b.rep.models.codex.reason, /Codex is not signed in/);
  // An older CLI without `login status`: the file decides, as before.
  fs.writeFileSync(path.join(home, 'auth.json'), '{}');
  const c = await doctor(d, { ...env, FAKE_CODEX_OLD: '1' });
  assert.equal(c.rep.providers.codex.accounts[0].signedIn, true);
  assert.equal(c.rep.models.codex.status, 'ok');
  // Its config starts MCP servers and a notify program with every `codex exec`, the advisor's too.
  fs.writeFileSync(path.join(home, 'config.toml'), [
    'model = "gpt-6"', '# [mcp_servers.commented_out]', 'notify = ["node", "C:/tools/notify-771.js"]',
    '[mcp_servers.files]', 'command = "npx"', '[mcp_servers.files.env]', 'TOKEN = "SECRET-VALUE-771"',
    '[mcp_servers."git hub"]', 'command = "gh-mcp"', '[mcp_servers.off]', 'command = "x"', 'enabled = false',
  ].join('\n'));
  const e = await doctor(d, env);
  const acc = e.rep.providers.codex.accounts[0];
  assert.deepEqual(acc.loads, { mcp: ['files', 'git hub'], hooks: true });
  assert.match(acc.problems[0].msg, /its Codex config starts 2 MCP servers \(files, git hub\) and a notify or hook program with every consult/);
  assert.match(acc.problems[0].fix, /enabled = false/);
  assert.equal(e.rep.models.codex.status, 'warn');
  assert.match(e.rep.models.codex.caps.how, /the MCP servers and hooks of the Codex config are NOT covered/);
  assert.ok(!e.out.includes('SECRET-VALUE-771') && !e.out.includes('notify-771'), 'names only: no value of the config is passed on');
  // Nothing of the kind in the config: nothing to say.
  fs.writeFileSync(path.join(home, 'config.toml'), 'model = "gpt-6"\n');
  const f = await doctor(d, env);
  assert.deepEqual(f.rep.providers.codex.accounts[0].loads, { mcp: [], hooks: false });
  assert.equal(f.rep.models.codex.status, 'ok');
});

// ---------- which account runs (ACC-01) and account ids (ACC-16) ----------

test('Default Codex runs in the user\'s own ~/.codex, never in the calling account\'s CODEX_HOME', async () => {
  const a = setup();
  // The caller is a session of ANOTHER Codex account: Orchestra put its folder in this server's CODEX_HOME.
  const caller = tmp('so-caller-codex-');
  fs.writeFileSync(path.join(caller, 'auth.json'), '{}');
  a.env.CODEX_HOME = caller;
  a.env.SECOND_OPINION_HOST = 'codex';
  // Default (dir null) is the only enabled Codex account.
  const cfg = JSON.parse(fs.readFileSync(path.join(a.d, 'models.json'), 'utf8'));
  cfg.accounts = [{ id: 'default', label: 'Default', dir: null, enabled: true, type: 'codex' }, { id: 'caller', label: 'caller', dir: caller, enabled: false, type: 'codex' }];
  fs.writeFileSync(path.join(a.d, 'models.json'), JSON.stringify(cfg));
  const { r, calls } = await consult(a);
  assert.ok(!r.isError, text(r));
  assert.equal(calls.length, 1);
  assert.equal(path.resolve(calls[0].home), path.resolve(a.home), 'it ran with the caller\'s Codex home');
  // And with no account list at all (only Default): the same.
  delete cfg.accounts;
  fs.writeFileSync(path.join(a.d, 'models.json'), JSON.stringify(cfg));
  fs.rmSync(a.flog, { force: true });
  const again = await consult(a);
  assert.equal(path.resolve(again.calls[0].home), path.resolve(a.home));
  // The health check looks at the same folder: signed in there, whatever the caller's home holds.
  const rep = (await doctor(a.d, { ...a.env, SECOND_OPINION_DATA_DIR: a.d })).rep;
  assert.equal(rep.providers.codex.accounts[0].signedIn, true);
  fs.rmSync(path.join(a.home, 'auth.json'));
  const out = (await doctor(a.d, { ...a.env, SECOND_OPINION_DATA_DIR: a.d })).rep;
  assert.equal(out.providers.codex.accounts[0].signedIn, false, 'the caller\'s sign-in counted for Default');
});

test('Default accounts drop what the calling session would hand down (CLAUDE_CONFIG_DIR, USERPROFILE, file tokens)', async () => {
  const user = tmp('so-user-'), clog = path.join(tmp('so-log-'), 'claude.jsonl');
  fs.mkdirSync(path.join(user, '.claude'), { recursive: true });
  const d = dataDir(config(['claude-sonnet']));
  // A caller that is somebody else's account in every way.
  const hostile = { CLAUDE_CONFIG_DIR: tmp('so-caller-claude-'), USERPROFILE: tmp('so-account-caller-'), AGY_CLI_FORCE_FILE_TOKEN_STORAGE: '1' };
  const s = server({ SECOND_OPINION_DATA_DIR: d, SECOND_OPINION_CLAUDE: FAKE_CLAUDE, FAKE_CLAUDE_LOG: clog, SECOND_OPINION_USER_HOME: user, ...hostile });
  try {
    await s.start();
    const r = await s.call('ask', { model: 'claude-sonnet', question: 'q', include_session: false, folder: 'no' });
    assert.ok(!r.isError, text(r));
  } finally { s.close(); }
  const [call] = readLog(clog);
  assert.equal(call.account, 'default', 'Claude Default ran in the caller\'s CLAUDE_CONFIG_DIR');
  assert.equal(path.resolve(call.profile), path.resolve(user), 'it ran in the caller\'s profile folder');
  assert.equal(call.forced, null, 'it inherited the caller\'s agy file-token switch');
});

test('two accounts with one id are refused, not mixed up (the card repairs the config)', async () => {
  const a = setup();
  const one = tmp('so-codex-one-'), two = tmp('so-codex-two-');
  for (const h of [one, two]) fs.writeFileSync(path.join(h, 'auth.json'), '{}');
  const cfg = JSON.parse(fs.readFileSync(path.join(a.d, 'models.json'), 'utf8'));
  cfg.accounts = [{ id: 'team-one', label: 'a', dir: one, enabled: true, type: 'codex' }, { id: 'team-one', label: 'b', dir: two, enabled: true, type: 'codex' }];
  fs.writeFileSync(path.join(a.d, 'models.json'), JSON.stringify(cfg));
  const { r, calls } = await consult(a);
  assert.ok(r.isError || /share the id/.test(text(r)), text(r));
  assert.match(text(r), /share the id "team-one"/);
  assert.equal(calls.length, 0, 'no account ran');
  const rep = (await doctor(a.d, { ...a.env, SECOND_OPINION_DATA_DIR: a.d })).rep;
  assert.equal(rep.providers.codex.status, 'missing');
  assert.match(JSON.stringify(rep.providers.codex.problems), /share the id/);
});

test('Codex Default runs in its own home, never in the CODEX_HOME of the account that called (a Codex pane of another account)', async () => {
  // A: the Default account's home. B: the calling pane's account (Orchestra puts it in that account's MCP entry).
  const a = setup();
  const caller = tmp('so-codex-caller-');
  fs.writeFileSync(path.join(caller, 'auth.json'), '{}');
  fs.writeFileSync(path.join(caller, 'config.toml'), '[mcp_servers.caller_only]\ncommand = "x"\n');
  a.env.CODEX_HOME = caller;
  a.env.SECOND_OPINION_HOST = 'codex';
  const { r, calls } = await consult(a);
  assert.ok(!r.isError, text(r));
  assert.equal(calls.length, 1);
  assert.equal(path.resolve(calls[0].home), path.resolve(a.home), 'Default ran under the calling account\'s CODEX_HOME');
  assert.deepEqual(calls[0].mcp, [], 'the caller\'s config was loaded for Default');
  // The health check looks at the same home: Default is not signed in just because the caller is.
  fs.rmSync(path.join(a.home, 'auth.json'));
  const d = await doctor(a.env.SECOND_OPINION_DATA_DIR, { SECOND_OPINION_CODEX: FAKE_CODEX, SECOND_OPINION_HOST: 'codex', CODEX_HOME: caller, SECOND_OPINION_CODEX_DEFAULT_HOME: a.home });
  const acc = d.rep.providers.codex.accounts[0];
  assert.equal(acc.signedIn, false, 'the caller\'s sign-in counted for Default');
  assert.deepEqual(acc.loads, { mcp: [], hooks: false }, 'the caller\'s config was read for Default');
  // An account with its own folder still runs in that folder, whoever calls.
  const own = tmp('so-codex-own-');
  fs.writeFileSync(path.join(own, 'auth.json'), '{}');
  const b = setup();
  b.env.CODEX_HOME = caller;
  fs.writeFileSync(path.join(b.d, 'models.json'), JSON.stringify(config(['codex'], { top: { accounts: [{ id: 'own', dir: own, type: 'codex' }] } })));
  const o = await consult(b);
  assert.ok(!o.r.isError, text(o.r));
  assert.equal(path.resolve(o.calls[0].home), path.resolve(own));
});

test('the Default Codex home is never shared as the consult folder, even when another account called (it holds that sign-in)', async () => {
  // Not under %TEMP% (inside AppData, already protected): a scratch folder of the repo.
  const cache = path.join(ROOT, 'node_modules', '.cache');
  fs.mkdirSync(cache, { recursive: true });
  const def = fs.mkdtempSync(path.join(cache, 'so-codex-default-'));
  try {
    fs.writeFileSync(path.join(def, 'auth.json'), '{}');
    const a = setup({ SECOND_OPINION_CODEX_DEFAULT_HOME: def });
    a.env.CODEX_HOME = tmp('so-codex-caller-');
    for (const folder of [def, path.dirname(def)]) {
      const { r, calls } = await consult(a, { folder });
      assert.match(text(r), /rejected \(it (is inside|contains) /, folder);
      assert.ok(!calls.at(-1).args.includes(folder), 'the folder reached Codex');
    }
  } finally { fs.rmSync(def, { recursive: true, force: true }); }
});

test('without the test override: from a Codex host Default is <user home>\\.codex, or no CODEX_HOME at all while it does not exist (Codex makes it); from another host a user-wide one is kept', async () => {
  // The user folder is a temporary one, so <home>\\.codex here is never the developer's.
  const isolated = (env, user) => ({ ...env, SECOND_OPINION_USER_HOME: user, SECOND_OPINION_CODEX_DEFAULT_HOME: undefined });
  const a = setup();
  const caller = tmp('so-codex-caller-');
  a.env = isolated({ ...a.env, SECOND_OPINION_HOST: 'codex', CODEX_HOME: caller }, a.user);
  const one = await consult(a);
  assert.ok(!one.r.isError, text(one.r));
  assert.equal(path.resolve(one.calls[0].home), path.resolve(a.home), 'Default from a Codex pane ran in the caller\'s CODEX_HOME');
  // No .codex yet in the user folder: nothing named (Codex refuses a CODEX_HOME that does not exist), and not the caller's.
  a.env = isolated({ ...a.env }, tmp('so-user-fresh-'));
  fs.rmSync(a.flog, { force: true });
  const none = await consult(a);
  assert.equal(none.calls[0].home, null, 'Default from a Codex pane still got a CODEX_HOME (the caller\'s)');
  // A Claude pane: the CODEX_HOME it passes on is the user's own setting, which Orchestra's Default Codex panes follow too.
  const b = setup();
  const userWide = tmp('so-codex-user-');
  b.env = isolated({ ...b.env, CODEX_HOME: userWide }, b.user);
  const two = await consult(b);
  assert.ok(!two.r.isError, text(two.r));
  assert.equal(path.resolve(two.calls[0].home), path.resolve(userWide));
});

test('Codex: a failure is told by its own ERROR line, not by a line of the prompt it echoes; only a real limit marks the account', async () => {
  const quota = (a) => { try { return JSON.parse(fs.readFileSync(path.join(a.d, 'quota.json'), 'utf8')); } catch { return {}; } };
  // The prompt echoed on stderr says "limit", "model", "quota"...: a failure that has nothing to do with quota
  // must keep the account usable and show Codex's reason.
  const a = setup({ FAKE_CODEX_FAIL: 'stream disconnected before completion' });
  const long = `why does the quota limit of this model fail? ${'context '.repeat(120)}`; // one long echoed line, like the real prompt
  const { r } = await consult(a, { question: long });
  assert.ok(r.isError, text(r));
  assert.match(text(r), /ERROR: stream disconnected before completion/);
  assert.ok(!/out of quota|no codex account with quota/.test(text(r)), text(r));
  assert.ok(!quota(a)['codex:default']?.exhausted, 'an account was marked out of quota by a line of the prompt');
  // The real usage limit: the account is marked and the reason is the one Codex gave.
  const b = setup({ FAKE_CODEX_FAIL: 'You’ve hit your usage limit. Try again at 10:23 PM.' });
  const o = await consult(b, { question: long });
  assert.ok(o.r.isError);
  assert.match(text(o.r), /hit your usage limit/);
  assert.ok(quota(b)['codex:default']?.exhausted, 'the real usage limit did not mark the account');
});
