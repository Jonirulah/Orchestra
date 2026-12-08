// What the independent evaluation of 2026-12-08 found in a blind consult and in what goes to a provider: a blind
// consult with nothing in it that still counted as blind, changed files hidden by their name without truncated=1, new
// files sent without a cap and filtered by name only, the home folder and the account folders in the outgoing text,
// and the effort an advisor really ran at not being visible. Through the bundle with the doubles (no quota, no network
// beyond 127.0.0.1).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { server } from './second-opinion-client.mjs';
import os from 'node:os';
import { work, rm, config, dataDir, text, firstLine, counts, fakeOpenAI, sentText, toolCall, session, repo, write, git, commit } from './second-opinion-testkit.mjs';
import { scrub, secretName, riskyNewName, identityScrubber, expandHome } from '../addons/second-opinion/privacy.mjs';
import { gitDelta, FRESH_MAX } from '../addons/second-opinion/blind.mjs';
import { countTokens } from '../addons/second-opinion/families.mjs';

// ---------- the pure helpers ----------

test('the home folder goes as "~" in every spelling, and the account folders inside it lose their names', () => {
  const id = identityScrubber({ home: 'C:\\Users\\Maria Lopez', accounts: ['.claude-work', '.claude-work-2', '.codex-acme'] });
  for (const [from, to] of [
    ['C:\\Users\\Maria Lopez\\proj\\a.js', '~\\proj\\a.js'],
    ['c:/users/maria lopez/proj/a.js', '~/proj/a.js'],
    ['{"file_path":"C:\\\\Users\\\\Maria Lopez\\\\proj"}', '{"file_path":"~\\\\proj"}'], // as JSON writes it
    ['/c/Users/Maria Lopez/proj', '~/proj'],
    ['/mnt/c/Users/Maria Lopez/proj', '~/proj'],
    ['file:///C:/Users/Maria Lopez/x.txt', 'file:///~/x.txt'],
    ['it is in C:\\Users\\Maria Lopez.', 'it is in ~.'],
    ['C:\\Users\\Maria Lopez2\\x', 'C:\\Users\\Maria Lopez2\\x'], // another folder
    ['projects/C--Users-Maria-Lopez-proj/s.jsonl', 'projects/[home]-proj/s.jsonl'], // how Claude Code names a project
    ['C:\\Users\\Maria Lopez\\.claude-work-2\\projects', '~\\.claude-[account-2]\\projects'],
    ['ls: .claude-work .codex-acme .claude-plugin', 'ls: .claude-[account-1] .codex-[account-1] .claude-plugin'],
    ['~/.claude-other/settings.json', '~/.claude-[account]/settings.json'], // an account folder this machine does not have
    ['%USERPROFILE%\\.antigravity-x1\\y and $HOME/.opencode-z9', '%USERPROFILE%\\.antigravity-[account]\\y and $HOME/.opencode-[account]'],
    ['C--Users-Maria-Lopez--claude-work-projects', '[home]--claude-[account-1]-projects'],
    ['.claude/settings.json and .codex/config.toml', '.claude/settings.json and .codex/config.toml'], // the default folders name nobody
    ['plugins live in .claude-plugin/plugin.json', 'plugins live in .claude-plugin/plugin.json'],
  ]) assert.equal(id(from), to, from);
  // A POSIX home; one that is too short to be anybody's is left alone.
  const px = identityScrubber({ home: '/home/maria', accounts: [] });
  assert.equal(px('/home/maria/proj and /home/mariana/x'), '~/proj and /home/mariana/x');
  assert.equal(identityScrubber({ home: '/root', accounts: [] })('cd /root/x'), 'cd /root/x');
  // scrub() does it with the home of this machine, and ~ paths open again.
  assert.equal(scrub(path.join(os.homedir(), 'x', 'y.js')), ['~', 'x', 'y.js'].join(path.sep));
  assert.equal(expandHome('~' + path.sep + 'x', 'H'), 'H' + path.sep + 'x');
  assert.equal(expandHome('~x', 'H'), '~x');
  assert.equal(expandHome('src/a.js', 'H'), 'src/a.js');
});

test('file names that hold keys: the shared list, and the wider one for new files nobody has committed', () => {
  for (const f of ['.netrc', 'home/_netrc', '.pgpass', '.git-credentials', '.htpasswd', 'store.jks', 'vault.kdbx', 'x.ppk', 'AuthKey_AB12.p8', 'release.keystore', 'id_dsa', 'id_rsa.pub', '.env.local', 'deploy.pem'])
    assert.ok(secretName(f), `${f} should never be read`);
  for (const f of ['.env', 'conf/keys.local.json', 'settings.local.yaml', 'token.txt', 'access_token', 'secrets/github-token.json', 'passwords.txt', 'id_work', '.npmrc', '.pypirc', 'prod.tfvars', 'terraform.tfstate', 'kubeconfig', 'my-credentials.json', 'client_secret.json', 'api_key.txt', 'docs/passwords.md'])
    assert.ok(riskyNewName(f), `${f} should not be sent as a new file`);
  for (const f of ['src/token.rs', 'src/tokenizer.py', 'lib/id_utils.ts', 'src/auth/token_bucket.go', 'README.md', 'src/main.js', 'data/local.json', 'environment.ts', 'src/ApiKeyForm.svelte'])
    assert.ok(!riskyNewName(f), `${f} is source code: it must be reviewed`);
  // A .netrc pasted anywhere loses its password; prose that only talks about passwords stays.
  assert.equal(scrub('machine example.invalid login someone password hunter2abc'), 'machine example.invalid login someone password [key]');
  assert.equal(scrub('machine example.invalid\n  login someone\n  password s3cretValue\n'), 'machine example.invalid\n  login someone\n  password [key]\n');
  assert.equal(scrub('after login the password must be changed'), 'after login the password must be changed');
});

test('the delta counts what it really shows; hidden names, files over the cap and unreadable ones make it cut, binaries do not', () => {
  const p = repo({ 'src/a.js': 'a1\n', 'src/secret_store.rs': 's1\n', 'pic.png': 'x' });
  try {
    const none = gitDelta(p.dir);
    assert.equal(none.sent, 0);
    write(p.dir, { 'src/a.js': 'a2\n', 'src/secret_store.rs': 'HIDDEN-TRACKED\n', 'n1.txt': 'N1\n', 'n2.txt': 'N2\n', 'n3.txt': 'N3\n', 'token.txt': 'HIDDEN-NEW\n' });
    fs.writeFileSync(path.join(p.dir, 'pic.png'), Buffer.from([0x89, 0x50, 0, 1]));
    fs.writeFileSync(path.join(p.dir, 'shot.png'), Buffer.from([0x89, 0x50, 0, 2]));
    const old = new Date(Date.now() - 3600_000);
    fs.utimesSync(path.join(p.dir, 'n1.txt'), old, old);
    const all = gitDelta(p.dir);
    assert.equal(all.sent, 4, all.note); // a.js, n1, n2, n3: the binary and the two hidden ones do not count
    assert.equal(all.newSent, 3);
    assert.equal(all.cut, true, 'two files were hidden by name');
    assert.ok(!all.text.includes('HIDDEN-TRACKED') && !all.text.includes('HIDDEN-NEW'));
    assert.match(all.note, /3 changed \+ 5 new files; sent 4 \(3 new\); NOT sent in full: 2 hidden by name; 2 binary, named only; base set by the server$/);
    // A cap of two new files: the two newest go, the older one is named.
    const two = gitDelta(p.dir, { fresh: { files: 2, bytes: 10_000 } });
    assert.equal(two.newSent, 2);
    assert.ok(two.text.includes('N2') && two.text.includes('N3') && !two.text.includes('N1\n'), 'the cap did not keep the newest files');
    assert.match(two.text, /New files over the cap \(2 files or 10 KB of new files\), named only: n1\.txt \(3 bytes\)/);
    assert.match(two.note, /1 new file over the cap/);
    assert.ok(FRESH_MAX.files >= 10 && FRESH_MAX.bytes >= 20_000);
    // Only binaries left out: named, and the delta is whole.
    git(p.dir, 'checkout', '-q', '--', 'src/secret_store.rs');
    fs.rmSync(path.join(p.dir, 'token.txt'));
    const bin = gitDelta(p.dir);
    assert.equal(bin.cut, false, bin.note);
    assert.equal(bin.sent, 4);
    assert.match(bin.text, /New files not shown: shot\.png \(binary, 4 bytes\)/);
  } finally { rm(p.top); }
});

test('the count tokens end with delta', () => {
  assert.equal(countTokens({ families: 2, answered: 2, failed: 1, cross: true, truncated: false, avail: 2, delta: 7 }), 'families=2 answered=2 failed=1 cross=1 truncated=0 avail=2 delta=7');
  assert.equal(countTokens(), 'families=0 answered=0 failed=0 cross=0 truncated=0 avail=0 delta=0');
});

const httpCfg = (base, extra = {}) => config(['qwen'], { ...extra, providers: { local: { base }, ...(extra.providers || {}) } });
const blind = (s, p, more = {}) => s.call('ask', { model: 'qwen', question: 'is it right?', context: 'blind', folder: p.dir, include_session: false, ...more });
/** Two HTTP advisors of different families on two fake APIs: "qwen" and "zed". */
async function pair(replyB = null) {
  const a = await fakeOpenAI(), b = await fakeOpenAI({ reply: replyB });
  const cfg = config(['qwen'], { providers: { local: { base: a.base }, other: { base: b.base } }, models: { zed: { provider: 'other', id: 'zed-1', price: [0, 0], enabled: true } }, top: { panel_default: ['qwen', 'zed'], ask_default: 'qwen' } });
  return { a, b, cfg, close: () => { a.srv.close(); b.srv.close(); } };
}

// ---------- delta=<n>: the last count ----------

test('the counts end with delta: the files a blind advisor really got (the server\'s delta and the attached ones); with nothing to show it says delta=0 and tells the advisor', async () => {
  const api = await fakeOpenAI();
  const p = repo({ 'src/a.js': 'export const a = 1;\n', 'src/b.js': 'export const b = 1;\n' });
  const base = p.head();
  write(p.dir, { 'src/a.js': 'export const a = 2;\n', 'src/new.js': 'export const n = 3;\n' });
  const s = server({ SECOND_OPINION_DATA_DIR: dataDir(httpCfg(api.base)) });
  try {
    await s.start();
    // 1. A real delta: one changed file and one new one.
    const r = await blind(s, p, { base_ref: base });
    assert.ok(!r.isError, text(r));
    assert.match(firstLine(r), /^\[context_used=blind by=agent\] families=1 answered=1 failed=0 cross=0 truncated=0 avail=1 delta=2( · |$)/);
    assert.equal(counts(r).delta, 2);
    // The base that was used, and who chose it, is in the notes.
    assert.match(firstLine(r), /delta since base_ref [0-9a-f]{40} \([0-9a-f]{10}\): 0 commits, 1 changed \+ 1 new file; sent 2 \(1 new\); base chosen by the agent/);
    // 1b. Files the agent attached count too, each file once: a.js is already in the delta, b.js is not.
    const more = await blind(s, p, { base_ref: base, files: [path.join(p.dir, 'src', 'a.js'), path.join(p.dir, 'src', 'b.js')] });
    assert.equal(counts(more)?.delta, 3, firstLine(more));
    assert.match(firstLine(more), / · 2 attached files sent( · |$)/);
    // 2. Not blind: no delta, whatever was attached.
    const fresh = await s.call('ask', { model: 'qwen', question: 'q', context: 'fresh', folder: p.dir, include_session: false, files: [path.join(p.dir, 'src', 'a.js')] });
    assert.match(firstLine(fresh), / avail=1 delta=0( · |$)/);
    // 3. Blind with folder "no": nothing to take a delta from. The tag still says blind; the count says there was none.
    let at = api.bodies.length;
    const none = await s.call('ask', { model: 'qwen', question: 'q', context: 'blind', folder: 'no', include_session: false });
    assert.equal(counts(none)?.delta, 0, firstLine(none));
    assert.equal(counts(none).mode, 'blind');
    assert.match(firstLine(none), /NO DELTA SENT: no folder \(asked for\); a blind review takes the delta from the repository folder: pass folder, or attach the files/);
    assert.match(sentText(api.bodies[at]), /<git_delta>\nNO DELTA: [^\n]*\nYou have NOT been shown the change under review: there is no diff here\. Say so/);
    // 3b. The same with a file attached: the advisor got that file (delta=1), and is told that this is all it got.
    at = api.bodies.length;
    const hand = await s.call('ask', { model: 'qwen', question: 'q', context: 'blind', folder: 'no', include_session: false, files: [path.join(p.dir, 'src', 'a.js')] });
    assert.equal(counts(hand)?.delta, 1, firstLine(hand));
    assert.match(firstLine(hand), /NO DELTA SENT: [^·]* · [^·]* · 1 attached file sent( · |$)/);
    assert.match(sentText(api.bodies[at]), /You have NOT been shown the change under review: there is no diff here, only the file the agent chose to attach \(in <files>\)\./);
    assert.ok(sentText(api.bodies[at]).includes('export const a = 2;'), 'the attached file did not go');
    // 4. Blind from a base where the work already is (everything committed, base_ref at HEAD): the notes say that
    // nothing differs, from which base, and what an agent that committed its work should do.
    commit(p.dir, 'all in');
    at = api.bodies.length;
    const same = await blind(s, p, { base_ref: 'HEAD' });
    assert.equal(counts(same)?.delta, 0, firstLine(same));
    assert.match(firstLine(same), /NO DELTA SENT: nothing differs from base_ref HEAD \([0-9a-f]{10}\): if you committed your changes, pass base_ref = the commit before them, or attach the files; base chosen by the agent/);
    assert.match(sentText(api.bodies[at]), /<git_delta>\nNO DELTA: nothing differs from base_ref HEAD[^\n]*\nYou have NOT been shown the change under review/);
    // 5. Without base_ref the notes say which base the server took (here: where the repository was at the first
    // consult of this session, one commit ago) and that it was the server that set it.
    write(p.dir, { 'src/b.js': 'export const b = 2;\n' });
    const own = await blind(s, p);
    assert.equal(counts(own)?.delta, 3, firstLine(own));
    assert.match(firstLine(own), /delta since HEAD at this session's first consult \([^)]* UTC\) \([0-9a-f]{10}\): 1 commit, 3 changed \+ 0 new files; sent 3 \(0 new\); base set by the server/);
  } finally { s.close(); api.srv.close(); rm(p.top); }
});

test('in a panel delta is what the blind advisors that answered got: 0 when the blind one failed', async () => {
  let fail = false;
  const x = await pair(() => (fail ? { status: 500, error: 'boom' } : 'zed answered'));
  const p = repo({ 'src/a.js': 'export const a = 1;\n' });
  const base = p.head();
  write(p.dir, { 'src/a.js': 'export const a = 2;\n', 'src/n1.js': '1\n', 'src/n2.js': '2\n' });
  // Effort max: every member fresh and the last one (zed) blind.
  const s = server({ SECOND_OPINION_DATA_DIR: dataDir(x.cfg), CLAUDE_EFFORT: 'max' });
  try {
    await s.start();
    const both = await s.call('ask_panel', { question: 'q', folder: p.dir, base_ref: base, include_session: false });
    assert.match(firstLine(both), /^\[context_used=fresh\+blind_one by=default\] families=2 answered=2 failed=0 cross=0 truncated=0 avail=2 delta=3( · |$)/);
    assert.ok(sentText(x.b.bodies[0]).includes('<git_delta>'), 'the blind member got no delta');
    assert.ok(!sentText(x.a.bodies[0]).includes('<git_delta>'), 'the member that is not blind got the delta');
    fail = true;
    const one = await s.call('ask_panel', { question: 'q', folder: p.dir, base_ref: base, include_session: false });
    const c = counts(one);
    assert.equal(c?.answered, 1, firstLine(one));
    assert.equal(c.failed, 1);
    assert.equal(c.delta, 0, 'the blind advisor failed: nobody that answered saw the delta');
  } finally { s.close(); x.close(); rm(p.top); }
});

// ---------- what is left out is said ----------

test('a changed file hidden by its name makes the consult truncated: the advisor did not see everything', async () => {
  const api = await fakeOpenAI();
  const p = repo({ 'src/a.js': 'export const a = 1;\n', 'src/auth/credentials.rs': 'pub fn check() -> bool { false }\n' });
  const base = p.head();
  write(p.dir, { 'src/a.js': 'export const a = 2;\n', 'src/auth/credentials.rs': 'pub fn check() -> bool { true } // HIDDEN-BODY-5\n' });
  const s = server({ SECOND_OPINION_DATA_DIR: dataDir(httpCfg(api.base)) });
  try {
    await s.start();
    const r = await blind(s, p, { base_ref: base });
    const got = sentText(api.bodies[0]);
    assert.ok(!got.includes('HIDDEN-BODY-5'), 'a file that looks like a key file was sent');
    assert.match(got, /named, never shown\): src\/auth\/credentials\.rs/);
    const c = counts(r);
    assert.equal(c?.truncated, 1, firstLine(r));
    assert.equal(c.delta, 1, 'only the file that was shown counts');
    assert.match(firstLine(r), /2 changed \+ 0 new files; sent 1 \(0 new\); NOT sent in full: 1 hidden by name/);
  } finally { s.close(); api.srv.close(); rm(p.top); }
});

test('new files in a blind delta: the newest ones up to a cap, never one whose name says keys or tokens, and the first line says how many went', async () => {
  const api = await fakeOpenAI();
  const p = repo({ 'src/a.js': 'export const a = 1;\n' });
  const base = p.head();
  const name = (i) => `gen/f${String(i).padStart(2, '0')}.txt`;
  const files = {};
  for (let i = 0; i < 34; i++) files[name(i)] = `NEW-FILE-${i}-BODY\n`;
  write(p.dir, {
    ...files,
    'token.txt': 'BARE-TOKEN-VALUE-77\n',
    '.netrc': 'machine example.invalid login someone password NETRC-PASS-88\n',
    'conf/keys.local.json': '{"k":"LOCAL-JSON-99"}\n',
    'src/token_bucket.js': 'export const bucket = 1; // CODE-WITH-TOKEN-NAME\n',
  });
  // The 30 first ones are an hour old: the other four, and the source file, are the newest.
  const old = new Date(Date.now() - 3600_000);
  for (let i = 0; i < 30; i++) fs.utimesSync(path.join(p.dir, name(i)), old, old);
  const s = server({ SECOND_OPINION_DATA_DIR: dataDir(httpCfg(api.base)) });
  try {
    await s.start();
    const r = await blind(s, p, { base_ref: base });
    assert.ok(!r.isError, text(r));
    const got = sentText(api.bodies[0]);
    for (const m of ['BARE-TOKEN-VALUE-77', 'NETRC-PASS-88', 'LOCAL-JSON-99']) assert.ok(!got.includes(m), `${m}: a new file that usually holds keys was sent`);
    assert.ok(got.includes('CODE-WITH-TOKEN-NAME'), 'a source file with "token" in its name was held back');
    for (const i of [30, 31, 32, 33]) assert.ok(got.includes(`NEW-FILE-${i}-BODY`), `the newest file ${name(i)} was not sent`);
    assert.equal((got.match(/NEW-FILE-\d+-BODY/g) || []).length, 29, 'the cap is 30 new files (29 of these and the source file)');
    assert.match(got, /New files over the cap \(30 files or \d+ KB of new files\), named only: gen\/f25\.txt \(\d+ bytes\)/);
    assert.match(got, /named, never shown\): [^\n]*\.netrc[^\n]*token\.txt/);
    const c = counts(r);
    assert.equal(c?.delta, 30, firstLine(r));
    assert.equal(c.truncated, 1);
    assert.match(firstLine(r), /0 changed \+ 38 new files; sent 30 \(30 new\); NOT sent in full: 3 hidden by name, 5 new files over the cap/);
  } finally { s.close(); api.srv.close(); rm(p.top); }
});

// ---------- the person's folders ----------

test('what goes to a provider does not carry the home folder or the names of the account folders, in any spelling', async () => {
  const top = work('so-home-');
  const home = path.join(top, 'Zed Quixote');
  for (const acc of ['.claude-acme-corp', '.codex-side-job']) fs.mkdirSync(path.join(home, acc), { recursive: true });
  const dir = path.join(home, 'proj');
  fs.mkdirSync(dir);
  git(dir, 'init', '-q', '-b', 'main');
  write(dir, { 'src/a.js': 'export const a = 1; // A-FILE-BODY-1\n' });
  commit(dir, 'first');
  const base = git(dir, 'rev-parse', 'HEAD');
  const fwd = home.replace(/\\/g, '/');
  const bash = fwd.replace(/^([A-Za-z]):/, (m, d) => '/' + d.toLowerCase());
  const json = JSON.stringify(home).slice(1, -1);
  const enc = home.replace(/[^A-Za-z0-9]/g, '-'); // how Claude Code names the folder of a project
  write(dir, { 'src/a.js': `export const a = 2; // settings in ${path.join(home, '.claude-acme-corp', 'settings.json')}\n`, 'src/new.js': `// copied from ${fwd}/old\n` });
  const t = session();
  t.human(`please check ${path.join(home, 'notes.txt')} first`);
  t.raw({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', id: 'tu1', name: 'Read', input: { file_path: path.join(dir, 'src', 'a.js') } }] } });
  t.toolResult(`listing of ${path.join(home, '.codex-side-job', 'sessions')}`);
  t.assistant(`I looked at ${bash}/proj and at projects/${enc}-proj`);
  const tilde = ['~', 'proj', 'src', 'a.js'].join(path.sep);
  // An advisor with the folder: it asks for a file by the path it was shown.
  const api = await fakeOpenAI({ reply: (j) => (j.tools && !j.messages.some((m) => m.role === 'tool') ? { content: null, tool_calls: [toolCall('c1', 'read_file', { path: tilde })] } : 'done') });
  const s = server({ SECOND_OPINION_DATA_DIR: dataDir(httpCfg(api.base)), CLAUDE_CONFIG_DIR: t.cc, USERPROFILE: home, HOME: home });
  const question = `Compare ${path.join(dir, 'src', 'a.js')} with ${fwd}/proj/src/new.js (${bash}/proj, ${json}); accounts ${path.join(home, '.claude-acme-corp')} and .codex-side-job; transcript under projects/${enc}-proj`;
  try {
    await s.start();
    const a = await s.call('ask', { model: 'qwen', question, context: 'fresh', session_id: t.SID, folder: dir, files: [path.join(dir, 'src', 'a.js')] });
    assert.ok(!a.isError, text(a));
    const b = await s.call('ask', { model: 'qwen', question, context: 'blind', session_id: t.SID, folder: dir, base_ref: base });
    assert.ok(!b.isError, text(b));
    assert.ok(api.bodies.length >= 3, 'the advisor did not use the folder');
    for (const [i, body] of api.bodies.entries()) {
      const all = JSON.stringify(body);
      for (const [what, re] of [['the home folder', /zed quixote/i], ['the home folder as a project name', /zed-quixote/i], ['a Claude account folder', /acme-corp/i], ['a Codex account folder', /side-job/i]])
        assert.ok(!re.test(all), `request ${i} carries ${what}: …${all.slice(Math.max(0, all.search(re) - 80), all.search(re) + 40)}…`);
    }
    const first = sentText(api.bodies[0]);
    assert.ok(first.includes(tilde), 'the path of the file is not there as ~');
    assert.ok(first.includes('~/proj/src/new.js'), 'the path with forward slashes is not there as ~');
    assert.match(first, /\.claude-\[account-1\]/);
    assert.match(first, /\.codex-\[account-1\]/);
    assert.ok(first.includes('projects/[home]-proj'), 'the project folder name of Claude Code still spells the home');
    assert.match(first, /<folder_tree path="~[\\/]proj">/);
    // The path the advisor was shown still opens the file.
    const tool = api.bodies.flatMap((x) => x.messages).find((m) => m.role === 'tool');
    assert.match(String(tool?.content), /A-FILE-BODY-1|export const a = 2/, `read_file with the ~ path failed: ${String(tool?.content).slice(0, 200)}`);
    // The blind delta and the developer's request are filtered the same way.
    const blindText = sentText(api.bodies.at(-1));
    assert.match(blindText, /<git_delta>[\s\S]*settings in ~[\\/]\.claude-\[account-1\][\\/]settings\.json/);
    assert.match(blindText, /<owner_request>[\s\S]*please check ~[\\/]notes\.txt first/);
  } finally { s.close(); api.srv.close(); rm(top); rm(t.cc); }
});

// ---------- the effort that was really used ----------

test('the first line says the effort every advisor really ran at, also when it is not the one that was asked', async () => {
  const api = await fakeOpenAI();
  const run = async (prov, env, args) => {
    const s = server({ SECOND_OPINION_DATA_DIR: dataDir(httpCfg(api.base, { providers: { local: { base: api.base, ...prov } } })), ...env });
    try { await s.start(); return await s.call('ask', { model: 'qwen', question: 'q', include_session: false, folder: 'no', ...args }); }
    finally { s.close(); }
  };
  try {
    // 1. A level the API takes: sent as asked.
    let r = await run({ reasoning: 'openai' }, {}, { effort: 'high' });
    assert.match(firstLine(r), / delta=0 · effort high( · |$)/);
    assert.equal(api.bodies.at(-1).reasoning_effort, 'high');
    // 2. max where the API tops at xhigh: what was sent, and what was asked.
    r = await run({ reasoning: 'openai' }, {}, { effort: 'max' });
    assert.match(firstLine(r), / delta=0 · effort xhigh \(asked max\)( · |$)/);
    assert.equal(api.bodies.at(-1).reasoning_effort, 'xhigh');
    // 3. Nothing asked, nothing set for the model: its own default, and the line says so.
    r = await run({ reasoning: 'openai' }, {}, {});
    assert.match(firstLine(r), / delta=0 · effort default( · |$)/);
    assert.equal(api.bodies.at(-1).reasoning_effort, undefined);
    // 4. A session at max asks at max without the agent passing anything.
    r = await run({ reasoning: 'openai', max_effort: 'max' }, { CLAUDE_EFFORT: 'max' }, {});
    assert.match(firstLine(r), / · effort max( · |$)/);
    assert.equal(api.bodies.at(-1).reasoning_effort, 'max');
    // 5. A provider that cannot be passed a level: the default, whatever was asked.
    r = await run({}, {}, { effort: 'high' });
    assert.match(firstLine(r), / delta=0 · effort default \(asked high\)( · |$)/);
    assert.equal(api.bodies.at(-1).reasoning_effort, undefined);
  } finally { api.srv.close(); }
});
