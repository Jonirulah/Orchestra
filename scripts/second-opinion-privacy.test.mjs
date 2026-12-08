// The privacy filter and the blind delta against the leaks an independent review of 2026-12-08 listed (privacy2):
// quoted values cut in half, PEM blocks in diffs and in JSON, the home folder in the spellings tools really print
// (8.3 short names, URL-encoded, UNC shares, env-variable forms), account folders that live anywhere or appear after
// the server started, missing secret prefixes, untracked files that hold keys, unbounded reads and a junction out of
// the repository. Then a corpus: private strings that must not survive and ordinary ones that must stay as they are.
// Everything personal here is FAKE: a fake home in the temp folder, fake user and account names, fake keys.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import { repo, write, git, commit, rm } from './second-opinion-testkit.mjs';
import { scrub, scrubPem, identityScrubber, riskyNewName, secretName } from '../addons/second-opinion/privacy.mjs';
import { gitDelta, ownerMessages } from '../addons/second-opinion/blind.mjs';

// A fake home for this process: scrub() builds its filter lazily from os.homedir(), which reads these variables.
const HOME_PARENT = fs.mkdtempSync(path.join(os.tmpdir(), 'sohome-'));
const HOME = path.join(HOME_PARENT, 'Ana Ruiz Fake');
fs.mkdirSync(path.join(HOME, '.claude-ana-fake'), { recursive: true });
process.env.USERPROFILE = HOME;
process.env.HOME = HOME;
delete process.env.CLAUDE_CONFIG_DIR;
delete process.env.CODEX_HOME;
process.on('exit', () => rm(HOME_PARENT));
const IS_WIN = process.platform === 'win32';

/** The parts of the fake identity that must never survive (the fake user name in each spelling, the temp folder). */
const PERSONAL = [/Ana.{0,3}Ruiz/i, /ANARUI/i, /sohome-/i, /ana-fake/i, /SOHOME~/i];
const leaks = (out) => PERSONAL.filter((re) => re.test(out)).map(String);
const gone = (out, ...secrets) => secrets.filter((s) => out.includes(s));

// ---------- claim 1: a quoted value goes whole ----------
test('claim 1: a quoted value of a named secret goes whole (double, single, backtick, JSON, escaped JSON, YAML, PowerShell)', () => {
  const S = 'supersecret word 123';
  for (const input of [
    `MY_PASSWORD="${S}"`,
    `MY_PASSWORD='${S}'`,
    'MY_PASSWORD=`' + S + '`',
    `{"db_password": "${S}"}`,
    `{"command":"export API_KEY=\\"${S}\\""}`, // a tool input as JSON.stringify writes it
    `  password: "${S}"`,
    `$env:OPENAI_API_KEY = "${S}"`,
    `set "GITHUB_TOKEN=${S}"`,
    `client_secret = '${S}'`,
  ]) {
    const out = scrub(input);
    assert.deepEqual(gone(out, 'supersecret', 'word 123'), [], `${input} -> ${out}`);
  }
  // Short quoted values of a password key (Godot's export_presets.cfg) and a bare YAML value.
  for (const [input, secret] of [['keystore/release_password="abc123"', 'abc123'], ['notarization/apple_id_password="pw4567"', 'pw4567'], ['api_key: Zx9-fake-value', 'Zx9-fake-value'], ['--password hunter22x', 'hunter22x']]) {
    const out = scrub(input);
    assert.ok(!out.includes(secret), `${input} -> ${out}`);
  }
  // The name stays, so the reviewer still sees what changed.
  assert.match(scrub(`MY_PASSWORD="${S}"`), /^MY_PASSWORD=/);
});

// ---------- claim 2: PEM blocks in diffs and in one JSON line ----------
const B64 = 'MIIEpAIBAAKCAQEAfakeFAKEfake0123456789abcdefABCDEF';
test('claim 2: a private PEM block goes also as removed/added diff lines, escaped in one JSON line and cut without an END', () => {
  const block = ['-----BEGIN RSA PRIVATE KEY-----', B64, 'QUJDREVGR0hJSktMTU5PUFFSU1RVVldY', '-----END RSA PRIVATE KEY-----'];
  for (const prefix of ['-', '+', ' ']) {
    const whole = `diff --git a/k b/k\n@@ -1,4 +0,0 @@\n${block.map((l) => prefix + l).join('\n')}\n`;
    assert.deepEqual(gone(scrub(whole), B64, 'QUJDREVGR0hJ'), [], `whole block with "${prefix}"`);
    const cut = `diff --git a/k b/k\n@@ -1,4 +0,0 @@\n${block.slice(0, 3).map((l) => prefix + l).join('\n')}\n`;
    assert.deepEqual(gone(scrub(cut), B64, 'QUJDREVGR0hJ'), [], `cut block with "${prefix}"`);
  }
  // Escaped in one JSON line (a tool input or a .json file), longer than 200 characters, without its END.
  const esc = '{"key":"-----BEGIN PRIVATE KEY-----\\n' + `${B64}\\n`.repeat(8) + '"}';
  assert.deepEqual(gone(scrub(esc), B64), [], 'escaped one-line PEM');
  const escEnd = '{"key":"-----BEGIN EC PRIVATE KEY-----\\n' + `${B64}\\n`.repeat(3) + '-----END EC PRIVATE KEY-----\\n"}';
  assert.deepEqual(gone(scrub(escEnd), B64), [], 'escaped PEM with its END');
  // Split over concatenated string literals and cut (no END in this chunk).
  const lit = `+const KEY =\n+  "-----BEGIN PRIVATE KEY-----\\n" +\n+  "${B64}\\n" +\n+  "QUJDREVGR0hJSktMTU5PUFFSU1RVVldY\\n" +\n`;
  assert.deepEqual(gone(scrub(lit), B64, 'QUJDREVGR0hJ'), [], 'PEM split over string literals');
  // A certificate is public and stays.
  assert.equal(scrubPem('-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n'), '-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n');
});

// ---------- claim 3: the home folder in the spellings tools print ----------
test('claim 3: the home folder goes as 8.3 short name, URL-encoded, through UNC shares and without a drive; env-variable forms hide account names', () => {
  const id = identityScrubber({ home: 'C:\\Users\\Ana Ruiz Fake', accounts: [] });
  for (const s of [
    'C:\\Users\\ANARUI~1\\AppData\\Local\\Temp\\x.txt',
    'c:\\users\\anarui~2\\x',
    'C%3A%5CUsers%5CAna%20Ruiz%20Fake%5Cproj',
    'file:///C:/Users/Ana%20Ruiz%20Fake/proj/a.js',
    'file:///c%3A/Users/Ana%20Ruiz%20Fake/proj',
    'http://x.invalid/?p=C%3A%5CUsers%5CAna+Ruiz+Fake%5Cproj',
    '\\\\localhost\\c$\\Users\\Ana Ruiz Fake\\proj',
    '\\\\127.0.0.1\\C$\\Users\\Ana Ruiz Fake\\proj',
    '\\\\?\\C:\\Users\\Ana Ruiz Fake\\proj',
    '\\\\?\\UNC\\localhost\\c$\\Users\\Ana Ruiz Fake\\proj',
    'HOMEPATH=\\Users\\Ana Ruiz Fake',
  ]) { const out = id(s); assert.deepEqual(leaks(out), [], `${s} -> ${out}`); }
  // Another user's short name and folder stay.
  assert.equal(id('C:\\Users\\ANABEL~1\\x'), 'C:\\Users\\ANABEL~1\\x');
  for (const s of ['%HOME%\\.claude-ana-fake\\x', '$env:HOME/.claude-ana-fake', '$USERPROFILE/.codex-ana-fake', '${USERPROFILE}/.claude-ana-fake', '%HOMEDRIVE%%HOMEPATH%\\.gemini-ana-fake'])
    assert.deepEqual(leaks(id(s)), [], `${s} -> ${id(s)}`);
  // The same through scrub(), with this process's fake home and its derived short names.
  const shortSeg = (seg) => seg.toUpperCase().replace(/[\s.]/g, '').slice(0, 6) + '~1';
  const shortHome = [path.parse(HOME).root.replace(/[\\/]+$/, ''), ...HOME.slice(path.parse(HOME).root.length).split(/[\\/]/).map((s) => (s.length > 8 || /[\s.]/.test(s) ? shortSeg(s) : s))].join(path.sep);
  for (const s of [path.join(shortHome, 'proj', 'a.js'), (IS_WIN ? 'file:///' : 'file://') + encodeURI(HOME.replace(/\\/g, '/')) + '/x', encodeURIComponent(HOME) + '%5Cx']) {
    const out = scrub(s);
    assert.deepEqual(leaks(out), [], `${s} -> ${out}`);
  }
});

// ---------- claim 4: account folders anywhere, and new ones ----------
test('claim 4: account folders that live outside the home, named by the configuration or the environment, and ones created after the start', async () => {
  const id = identityScrubber({ home: 'C:\\Users\\Ana Ruiz Fake', accounts: [], dirs: ['E:\\agents\\work-ana-fake', 'D:\\accts\\.claude-ana-fake2', '/srv/agents/ana-fake-3'] });
  for (const s of ['E:\\agents\\work-ana-fake\\projects\\x.jsonl', 'e:/agents/work-ana-fake/auth.json', 'D:\\accts\\.claude-ana-fake2\\settings.json', 'ls: .claude-ana-fake2', '/srv/agents/ana-fake-3/sessions'])
    assert.deepEqual(leaks(id(s)), [], `${s} -> ${id(s)}`);
  // An agent's config folder from the environment, with a name that does not look like an account.
  scrub('warm the cache');
  process.env.CLAUDE_CONFIG_DIR = path.join(HOME_PARENT, 'cfg', 'zz-ana-fake-cfg');
  try {
    await new Promise((ok) => setTimeout(ok, 400));
    const out = scrub(`reading ${path.join(process.env.CLAUDE_CONFIG_DIR, 'projects', 'p.jsonl')}`);
    assert.deepEqual(leaks(out), [], out);
  } finally { delete process.env.CLAUDE_CONFIG_DIR; }
  // A folder created after the first scrub: found without restarting the server.
  assert.ok(!scrub('ls: .claude-ana-fake').includes('ana-fake'));
  fs.mkdirSync(path.join(HOME, '.codex-late-ana-fake'));
  await new Promise((ok) => setTimeout(ok, 400));
  const late = scrub('ls: .codex-late-ana-fake .claude-plugin');
  assert.ok(!late.includes('late-ana-fake'), late);
  assert.ok(late.includes('.claude-plugin'), late);
});

// ---------- claim 5: secret prefixes ----------
const FAKE_SECRETS = [
  'npm_' + 'FaKe0123456789abcdefghijklmnopqrstuv',
  'pypi-' + 'AgEIcHlwaS5vcmcCJGFakeFake0123456789',
  'hf_' + 'FaKeabcdefghijklmnopqrstuvwxyz0123',
  'whsec_' + 'FaKe0123456789abcdefghijklmn',
  'ya29.' + 'a0AfH6SMBFaKe0123456789abcdefg',
  'AGE-SECRET-KEY-1' + 'QFAKE0123456789QFAKE0123456789QFAKE0123456789QFAKE01',
  'glpat-' + 'FaKe0123456789abcdef',
  'xoxb-' + '0123456789-FaKeabcdefghij',
  'xapp-' + '1-A0FAKE-0123456789-abcdef0123',
  'sk-ant-' + 'api03-FaKe0123456789abcdefghij',
  'sk-or-' + 'v1-FaKe0123456789abcdefghijklmn',
  'sk-proj-' + 'FaKe0123456789abcdefghij',
  'AIza' + 'SyFaKe0123456789abcdefghijklmnopq',
  'ghp_' + 'FaKe0123456789abcdefghijklmnopqrstuv',
  'gho_' + 'FaKe0123456789abcdefghijklmnopqrstuv',
  'ghs_' + 'FaKe0123456789abcdefghijklmnopqrstuv',
  'github_pat_' + '11FAKE0123456789_abcdefghijklmnop',
  'AKIA' + 'FAKE0123456789AB',
  'SG.' + 'FaKe0123456789abcdef.FaKe0123456789abcdefghij',
];
test('claim 5: secret prefixes, Authorization headers, OpenSSH keys and URLs with a password', () => {
  for (const s of FAKE_SECRETS) { const out = scrub(`value ${s} end`); assert.ok(!out.includes(s.slice(-10)), `${s} -> ${out}`); }
  for (const [input, secret] of [
    ['Authorization: Token FaKe0123456789abcdef', 'FaKe0123456789abcdef'],
    ['authorization: Basic ZmFrZTpmYWtl', 'ZmFrZTpmYWtl'],
    ['"Authorization": "Bearer FaKe.0123456789.abcdef"', 'FaKe.0123456789'],
    ['-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAAFaKe\n-----END OPENSSH PRIVATE KEY-----', 'b3BlbnNzaC1rZXktdjEAAAAAFaKe'],
    ['git clone https://ana:Fake-pass_99@git.example.invalid/r.git', 'Fake-pass_99'],
    ['redis://:FakePass0123@cache.example.invalid:6379', 'FakePass0123'],
  ]) { const out = scrub(input); assert.ok(!out.includes(secret), `${input} -> ${out}`); }
});

// ---------- claim 6: untracked (and tracked) files that hold keys ----------
const RISKY = ['secrets/config.yaml', 'secrets/db/prod.json', '.aws/config', '.aws/credentials', '.docker/config.json', '.kube/config', '.ssh/known_hosts', '.ssh/config', '.gnupg/pubring.kbx',
  'prod.env', 'app.local.env', '.env.staging', '.dev.vars', '.my.cnf', '.pgpass', '.netrc', '.npmrc', '.pypirc', '.yarnrc.yml', 'auth.json', 'credentials', 'credentials.csv',
  'service-account.json', 'service-account-prod.json', 'gcp-key.json', 'vpn.ovpn', 'signing.asc', 'cert.der', 'id.p12', 'id.pfx', 'release.keystore', 'store.jks',
  'export_presets.cfg', 'game/export_presets.cfg', '.godot/export_credentials.cfg',
  'set_api_key.ps1', 'tools/rotate_token.sh', 'get_password.bat', 'secret_setup.cmd', 'passwords.md', 'tokens.txt', 'api_keys.sql', 'dump.sql', 'db/prod_dump.sql',
  'password.ini', 'token.cfg', 'api-key.toml', 'access_key.yaml', 'tokens.yml', 'token.json'];
const ORDINARY = ['src/main.js', 'src/token.rs', 'src/tokenizer.py', 'src/auth/token_bucket.go', 'lib/id_utils.ts', 'README.md', 'docs/guide.md', 'data/local.json', 'environment.ts', 'src/ApiKeyForm.svelte',
  'scenes/player.gd', 'project.godot', 'config/app.yaml', 'tests/fixtures/sample.json', 'scripts/build.sh'];
test('claim 6: new files that hold keys are refused by name and by path; ordinary new source files go', () => {
  for (const f of RISKY) assert.ok(riskyNewName(f), `${f} should not be sent as a new file`);
  for (const f of ORDINARY) assert.ok(!riskyNewName(f), `${f} is ordinary: it must be reviewed`);
  for (const f of ['.godot/export_credentials.cfg', 'prod.env', '.aws/credentials', '.dev.vars', '.ssh/id_work', '.docker/config.json', '.kube/config'])
    assert.ok(secretName(f), `${f} should never be read, tracked or not`);
});

test('claim 6: in a temp repository every risky new file stays out of the delta, ordinary ones go; a tracked export_presets.cfg loses its passwords', () => {
  const p = repo({ 'src/a.js': 'a1\n', 'export_presets.cfg': '[preset.0]\nname="Windows"\n', '.env': 'A=1\n' });
  try {
    const files = {};
    RISKY.forEach((f, i) => { files[f] = `RISKY-CONTENT-${i}\n`; });
    ORDINARY.forEach((f, i) => { files[f] = `ORDINARY-CONTENT-${i}\n`; });
    files['export_presets.cfg'] = '[preset.0]\nname="Windows"\nkeystore/release_password="abc123"\ncodesign/certificate_password="Pw-99887"\n';
    files['.env'] = 'API_KEY=TRACKED-ENV-VALUE\n';
    write(p.dir, files);
    const d = gitDelta(p.dir, { fresh: { files: 200, bytes: 400_000 }, maxBytes: 400_000, scrub });
    const sentRisky = RISKY.map((f, i) => [f, i]).filter(([f, i]) => f !== 'export_presets.cfg' && d.text.includes(`RISKY-CONTENT-${i}\n`)).map(([f]) => f);
    assert.deepEqual(sentRisky, [], 'risky new files were sent');
    const missing = ORDINARY.filter((f, i) => !d.text.includes(`ORDINARY-CONTENT-${i}`));
    assert.deepEqual(missing, [], 'ordinary new files were not sent');
    assert.ok(!d.text.includes('abc123') && !d.text.includes('Pw-99887'), 'export_presets.cfg passwords went out');
    assert.ok(!d.text.includes('TRACKED-ENV-VALUE'), 'a tracked .env went out');
  } finally { rm(p.top); }
});

// ---------- claim 7: bounded reads ----------
test('claim 7: the developer\'s messages come from a bounded read of a huge transcript (its head and tail), not the whole file', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'so-big-'));
  try {
    const f = path.join(dir, 's.jsonl');
    const fd = fs.openSync(f, 'w');
    const msg = (uuid, parent, text) => JSON.stringify({ type: 'user', uuid, parentUuid: parent, message: { role: 'user', content: text } }) + '\n';
    const asst = (uuid, parent, text) => JSON.stringify({ type: 'assistant', uuid, parentUuid: parent, message: { role: 'assistant', content: [{ type: 'text', text }] } }) + '\n';
    fs.writeSync(fd, msg('u1', null, 'FIRST REQUEST: build the thing'));
    const filler = 'x'.repeat(100_000);
    let prev = 'u1';
    for (let i = 0; i < 400; i++) { fs.writeSync(fd, asst(`a${i}`, prev, filler)); prev = `a${i}`; } // ~40 MB
    fs.writeSync(fd, msg('u2', prev, 'LAST AMENDMENT: and test it'));
    fs.writeSync(fd, asst('a-last', 'u2', 'ok'));
    fs.closeSync(fd);
    let read = 0;
    const rfs = fs.readFileSync, rs = fs.readSync;
    fs.readFileSync = function (...a) { const r = rfs.apply(this, a); if (String(a[0]).endsWith('s.jsonl')) read += r.length; return r; };
    fs.readSync = function (...a) { const n = rs.apply(this, a); read += n; return n; };
    let got;
    try { got = ownerMessages(f); } finally { fs.readFileSync = rfs; fs.readSync = rs; }
    assert.ok(read <= 20 * 1024 * 1024, `read ${read} bytes of a ${fs.statSync(f).size}-byte transcript`);
    assert.equal(got[0], 'FIRST REQUEST: build the thing');
    assert.equal(got.at(-1), 'LAST AMENDMENT: and test it');
  } finally { rm(dir); }
});

test('claim 7: the delta is capped before it is scrubbed: a large diff does not go through the filter whole', () => {
  const files = {};
  for (let i = 0; i < 40; i++) files[`src/f${i}.txt`] = 'old\n';
  const p = repo(files);
  try {
    const big = {};
    for (let i = 0; i < 40; i++) big[`src/f${i}.txt`] = `line ${i} `.repeat(10_000) + '\n'; // ~100 KB each, ~4 MB in all
    write(p.dir, big);
    let scrubbed = 0;
    const d = gitDelta(p.dir, { scrub: (t) => { scrubbed += t.length; return scrub(t); } });
    assert.ok(d.sent >= 1, d.note);
    assert.ok(scrubbed < 1_000_000, `scrubbed ${scrubbed} characters for a delta capped at 120 KB`);
    assert.match(d.text, /NOT shown/);
  } finally { rm(p.top); }
});

// ---------- claim 8: a junction inside the repository ----------
test('claim 8: a new file reached through a junction or link inside the repository is not read from outside it', () => {
  const p = repo({ 'src/a.js': 'a1\n' });
  const outside = fs.mkdtempSync(path.join(os.tmpdir(), 'so-outside-'));
  try {
    fs.mkdirSync(path.join(outside, 'inner'));
    fs.writeFileSync(path.join(outside, 'inner', 'notes.txt'), 'OUTSIDE-THE-REPO\n');
    fs.writeFileSync(path.join(outside, 'plain.txt'), 'OUTSIDE-PLAIN\n');
    fs.symlinkSync(outside, path.join(p.dir, 'linked'), IS_WIN ? 'junction' : 'dir');
    write(p.dir, { 'src/new.js': 'INSIDE-NEW\n' });
    const d = gitDelta(p.dir, { scrub });
    assert.ok(d.text.includes('INSIDE-NEW'), d.note);
    assert.ok(!d.text.includes('OUTSIDE-THE-REPO') && !d.text.includes('OUTSIDE-PLAIN'), 'a file outside the repository was read through a junction');
  } finally { rm(p.top); rm(outside); }
});

// ---------- the corpus ----------
test('corpus: at least 50 private strings lose their private part; at least 30 ordinary ones stay exactly as they are', () => {
  const H = HOME;
  const fwd = H.replace(/\\/g, '/');
  const root = path.parse(H).root; // "C:\" or "/"
  const drive = IS_WIN ? root[0] : '';
  const rest = H.slice(root.length);
  const priv = [
    // the home folder, every spelling (fake home)
    path.join(H, 'proj', 'a.js'), fwd + '/proj/a.js', JSON.stringify({ file_path: path.join(H, 'x') }), `cd "${H}" && ls`,
    encodeURIComponent(H) + '%5Cproj', 'file:///' + encodeURI(fwd).replace(/^\//, '') + '/x.txt', encodeURI(fwd) + '/a b',
    ...(IS_WIN ? [
      `/${drive.toLowerCase()}/${rest.replace(/\\/g, '/')}/proj`, `/mnt/${drive.toLowerCase()}/${rest.replace(/\\/g, '/')}/x`,
      `\\\\localhost\\${drive.toLowerCase()}$\\${rest}\\x`, `\\\\?\\${H}\\x`, `\\${rest}\\x`, H.toUpperCase() + '\\X', H.toLowerCase() + '\\x',
      `${drive}--${rest.replace(/[^A-Za-z0-9]/g, '-')}-proj`,
    ] : [`${H}/.config`, `${H}/`, `cd ${H}`, `${H}:x`, `HOME=${H}`, `x ${H}/a`, `"${H}"`, `[${H}]`]),
    // account folders
    '.claude-ana-fake', path.join(H, '.claude-ana-fake', 'projects'), '~/.claude-ana-fake/x', '%USERPROFILE%\\.codex-ana-fake2', '$env:HOME\\.gemini-ana-fake9', '${HOME}/.opencode-ana-fake7',
    // secrets with a prefix
    ...FAKE_SECRETS.map((s) => `key: ${s}`),
    // quoted and unquoted pairs
    'DB_PASSWORD="ana fake pass 1"', "DB_PASSWORD='ana fake pass 2'", 'DB_PASSWORD=`ana fake pass 3`', '{"password":"ana fake pass 4"}', 'password: ana-fake-pass-5!',
    '$env:SERVICE_TOKEN = "ana fake pass 6"', 'export STRIPE_SECRET=anafakepass7x', 'apiKey: "anaFakePass8"', 'private_key = "ana fake pass 9"', 'access-key=ana_fake_pass_10',
    'DB_PASSWORD=anafake(1)cd;ef!', 'SECRET_KEY=anafake{y}z[1]w', 'REDIS_PASS=anafake<9>,x', 'export API_TOKEN=anafake;rm(2)',
    '{"command":"set DEPLOY_TOKEN=\\"ana fake pass 11\\""}', '--api-key anafake12x9', 'Authorization: Bearer anafake.pass.thirteen', 'machine h.invalid login ana password anafake14!',
    // emails and URLs with a password
    'contact ana.ruiz.fake@example.invalid now', 'postgres://ana:anafake15x@db.example.invalid/x', 'https://ana:anafake16!@h.example.invalid/',
    // PEM in each form
    `-----BEGIN RSA PRIVATE KEY-----\n${B64}\n-----END RSA PRIVATE KEY-----`, `-----BEGIN PRIVATE KEY-----\n${B64}\n`, `+-----BEGIN EC PRIVATE KEY-----\n+${B64}\n`,
    `------BEGIN OPENSSH PRIVATE KEY-----\n-${B64}\n------END OPENSSH PRIVATE KEY-----`, `{"k":"-----BEGIN PRIVATE KEY-----\\n${B64}\\n${B64}\\n${B64}\\n${B64}\\n${B64}\\n"}`,
    `-----BEGIN ENCRYPTED PRIVATE KEY-----\r\n${B64}\r\n-----END ENCRYPTED PRIVATE KEY-----\r\n`,
  ];
  const secretsIn = (s) => [...PERSONAL.filter((re) => re.test(s)), ...FAKE_SECRETS.filter((k) => s.includes(k)).map((k) => k.slice(-10)), ...(s.match(/ana[ _-]?fake[ _-]?pass[ _-]?\d+|anafake\w*|anaFakePass\d+|ana\.ruiz\.fake/gi) || []), ...(s.includes(B64) ? [B64] : [])];
  assert.ok(priv.length >= 50, `only ${priv.length} private strings`);
  const survived = [];
  for (const s of priv) {
    const want = secretsIn(s);
    assert.ok(want.length, `corpus entry without a private part: ${s}`);
    const out = scrub(s);
    for (const w of want) if (w instanceof RegExp ? w.test(out) : out.includes(w)) survived.push(`${s} -> ${out}`);
  }
  assert.deepEqual(survived, []);
  const ordinary = [
    'const password = user_password;', 'token = crypto.randomBytes(32)', 'Please enter your password to continue.', 'function validateApiKey(key) { return key.length > 0; }',
    'mask-sk-overlay-component-name', 'src/components/TokenInput.tsx', 'test result: ok. 42 passed; 0 failed', 'C:\\proj\\src\\main.rs', 'ok 12 - scrub keeps code readable',
    'at Object.<anonymous> (src/lib/foo.test.ts:12:5)', 'git diff --stat HEAD~3', 'the secret to good code is tests', 'MAX_TOKENS=4096', 'const KEY_COUNT = 12;', 'apiKey: string;',
    'password: z.string().min(8),', 'if (token === undefined) throw new Error("no token");', 'Bearer tokens expire after an hour.', 'https://example.com/docs/api-keys',
    '~/proj/src/a.js', '.claude/settings.json', '.claude-plugin/plugin.json', 'C:\\Users\\Public\\Documents\\x.txt', 'version 1.2.3-beta+build.5', 'SELECT * FROM users WHERE id = 1;',
    'npm run build && npm test', 'let skip_tokens_count = 0;', 'export_presets.cfg changed: 2 lines', 'The function returns a PEM encoded certificate.',
    '-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----', 'Authorization header is required', 'export API_URL=https://api.example.invalid/v1', 'diff --git a/src/x.js b/src/x.js',
    'const tokenizer = new Tokenizer({ maxLength: 512 });', 'expected "password" to be hidden', 'the user typed their password: no echo', '%HOME%\\.claude\\settings.json',
  ];
  assert.ok(ordinary.length >= 30);
  const changed = ordinary.filter((s) => scrub(s) !== s).map((s) => `${s} -> ${scrub(s)}`);
  assert.deepEqual(changed, []);
});

test('the filter stays fast: 10 MB of mixed text in under 2 s', () => {
  const piece = [path.join(HOME, 'proj', 'a.js'), 'const password = user_password;', 'DB_PASSWORD="ana fake pass"', 'ghp_' + 'FaKe0123456789abcdefghijklmnopqrstuv', 'ordinary text with some words in it',
    '-----BEGIN CERTIFICATE-----', 'MIIB', '-----END CERTIFICATE-----', 'C%3A%5CUsers%5Csomeone%5Cx', 'contact a@b.example', 'x'.repeat(200)].join('\n') + '\n';
  const big = piece.repeat(Math.ceil(10_000_000 / piece.length));
  const t0 = Date.now();
  const out = scrub(big);
  const ms = Date.now() - t0;
  console.log(`# scrub of ${big.length} characters: ${ms} ms`);
  assert.ok(ms < 2000, `scrub took ${ms} ms on ${big.length} characters`);
  assert.ok(!out.includes('ana fake pass'));
});
