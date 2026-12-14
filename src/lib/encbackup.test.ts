import { test } from 'node:test';
import assert from 'node:assert/strict';
import { ALL_PICKS, buildBackup, mergeBackup, parseBackup, replaceFromBackup, serializeBackup } from './backup.ts';
import type { BackupPicks, BackupState } from './backup.ts';
import {
  classifySecret, encBackupFileName, encErrorKey, generatePassphrase, isEncryptedBackup, passphraseProblem, planSecrets, shortUtc, shownDevice,
  secretCounts, uniqueHostIds, withSecretFlags,
} from './encbackup.ts';
import type { SecretName } from './encbackup.ts';
import { DEFAULTS } from './settings.ts';
import type { Host } from './model.ts';

const host = (id: string, h: string, extra: Partial<Host> = {}): Host => ({ id, name: h, tags: [], host: h, authMethod: 'agent', agentAccess: 'none', ...extra });

function state(hosts: Host[]): BackupState {
  return {
    settings: { ...DEFAULTS }, hosts, accounts: [], customThemes: [],
    workspaces: [{ id: 'ws-1', name: 'Main', cols: [1], rows: [1], panes: [] }], activeId: 'ws-1', ignoredDirs: [],
  };
}

/** The machine the backup came from: a password host, a key host with a passphrase, an agent host. */
const source = (): BackupState => state([
  host('h-pw', 'pw.example.com', { user: 'root', authMethod: 'password', hasPassword: true }),
  host('h-key', 'key.example.com', { authMethod: 'key', identityFile: 'C:/k/id', hasPassphrase: true }),
  host('h-agent', 'agent.example.com'),
]);
const json = (s: BackupState = source()): string => serializeBackup(buildBackup(s, { appVersion: '0.6.0' }));
const names = (...keys: string[]): SecretName[] => keys.map((key) => ({ key, applicable: true }));
const ALL_NAMES = names('host:h-pw:password', 'host:h-key:passphrase', 'key:id_ed25519:passphrase', 'addon.second-opinion.openrouter');

function plan(mode: 'merge' | 'replace', before: BackupState, opts: { picks?: BackupPicks; secrets?: boolean; addons?: boolean; list?: SecretName[]; file?: string } = {}) {
  const file = opts.file ?? json();
  const parsed = parseBackup(file);
  assert.ok(parsed.ok);
  const picks = opts.picks ?? ALL_PICKS;
  const r = (mode === 'merge' ? mergeBackup : replaceFromBackup)(before, parsed.sections, picks);
  const items = planSecrets({
    mode, picks, secrets: opts.secrets ?? true, addons: opts.addons ?? true, before, after: r.state, hostMap: r.hostMap, fileHosts: parsed.sections.hosts,
    uniqueIds: uniqueHostIds(file), names: opts.list ?? ALL_NAMES,
  });
  return { items, after: r.state };
}

// ---------- the plain backup never carries secrets ----------

test('the plain backup never carries a secret, a vault flag or a secret-looking key', () => {
  const s = source();
  s.settings = { ...s.settings, agentEnv: [{ key: 'API_TOKEN', value: 'sk-planted-1' }, { key: 'COLOR', value: 'ok' }] } as typeof s.settings;
  // With the custom values ticked in (D9): the secret-named one still never goes.
  const text = serializeBackup(buildBackup(s, { appVersion: '0.6.0', includeEnv: true }));
  for (const bad of ['sk-planted-1', 'hasPassword', 'hasPassphrase', 'ORCHESTRA_ASKPASS_KEY', '"secrets"']) {
    assert.ok(!text.includes(bad), `${bad} is in the plain backup`);
  }
  assert.ok(text.includes('COLOR') && text.includes('pw.example.com'), 'the rest is there');
  // By default the custom values stay out too, and the file says so.
  const dflt = json(s);
  assert.ok(!dflt.includes('COLOR') && !dflt.includes('sk-planted-1') && dflt.includes('"envExcluded": true'));
  assert.ok(!isEncryptedBackup(text));
});

// ---------- file recognition and names ----------

test('an encrypted file is recognised by its armour line (also with a BOM or leading blank lines)', () => {
  const a = '-----BEGIN ORCHESTRA ENCRYPTED BACKUP-----\nT1JDSEJL\n-----END ORCHESTRA ENCRYPTED BACKUP-----\n';
  assert.ok(isEncryptedBackup(a));
  assert.ok(isEncryptedBackup(`\uFEFF\r\n${a}`));
  assert.ok(!isEncryptedBackup('{"app":"orchestra-backup"}'));
  assert.ok(!isEncryptedBackup(`x${a}`));
  assert.equal(encBackupFileName(new Date('2026-12-08T10:00:00Z')), 'orchestra-backup-2026-12-08.orchbak');
});

// ---------- passphrase ----------

test('passphrase rule: length, variety, sequences, obvious words, confirmation', () => {
  const ok = 'violet-harbor-27-quiet';
  assert.equal(passphraseProblem(ok, ok), null);
  assert.equal(passphraseProblem('', ''), 'empty');
  assert.equal(passphraseProblem('short-1', 'short-1'), 'short');
  assert.equal(passphraseProblem('abababababab', 'abababababab'), 'variety');
  assert.equal(passphraseProblem('xq9abcdefz!z', 'xq9abcdefz!z'), 'sequence');
  assert.equal(passphraseProblem('pq87654321zz', 'pq87654321zz'), 'sequence');
  assert.equal(passphraseProblem('Zq!1aaaa2wsx', 'Zq!1aaaa2wsx'), 'sequence');
  assert.equal(passphraseProblem('my-Orchestra-27', 'my-Orchestra-27'), 'word');
  assert.equal(passphraseProblem('pw.example.com-9!', 'pw.example.com-9!', ['pw.example.com']), 'word');
  assert.equal(passphraseProblem(ok, `${ok} `), 'mismatch');
  // Characters, not bytes: 11 accented letters are short; normalization does not change the count.
  assert.equal(passphraseProblem('ñáéíóúüçàèì', 'ñáéíóúüçàèì'), 'short');
});

test('generated passphrases: 5 groups of 4 from 32 symbols, pass the rule, differ each time', () => {
  const p = generatePassphrase();
  assert.match(p, /^[a-km-np-z2-9]{4}(-[a-km-np-z2-9]{4}){4}$/);
  assert.notEqual(generatePassphrase(), p);
  // Uses every bit it is given: a fixed source gives a fixed result.
  assert.equal(generatePassphrase((b) => b.fill(0)), 'aaaa-aaaa-aaaa-aaaa-aaaa');
  for (let i = 0; i < 200; i++) {
    const g = generatePassphrase();
    const prob = passphraseProblem(g, g);
    assert.ok(prob === null || prob === 'sequence' || prob === 'variety', `${g}: ${prob}`); // rare random runs are allowed to be rejected
  }
});

// ---------- allowlist mirror ----------

test('classifySecret mirrors the Rust allowlist', () => {
  assert.deepEqual(classifySecret('host:h-1:password'), { kind: 'hostPassword', id: 'h-1' });
  assert.deepEqual(classifySecret('host:h-1:passphrase'), { kind: 'hostPassphrase', id: 'h-1' });
  assert.deepEqual(classifySecret('key:id_ed25519:passphrase'), { kind: 'keyPassphrase', name: 'id_ed25519' });
  assert.equal(classifySecret('addon.second-opinion.openrouter')?.kind, 'addon');
  for (const bad of ['tmp:keygen-1:passphrase', 'test:vault-x:password', 'host:-x:password', 'host:a b:password', 'key:../x:passphrase',
    'key:.ssh:passphrase', 'key:a:password', 'claude:oauth', 'host:h-1:token', '']) {
    assert.equal(classifySecret(bad), null, bad);
  }
  const c = secretCounts([...ALL_NAMES, { key: 'key:other:passphrase', applicable: false }, { key: 'tmp:x:password', applicable: true }]);
  assert.deepEqual(c, { total: 5, hostPasswords: 1, hostPassphrases: 1, keyPassphrases: 2, addons: 1, tokens: 0, keysElsewhere: 1 });
  // Account tokens (format 3, opt-in): the exact prefix and a simple id; any other spelling of the prefix is nothing else.
  assert.deepEqual(classifySecret('claude-token:acc-1'), { kind: 'token', id: 'acc-1' });
  for (const bad of ['CLAUDE-TOKEN:acc-1', 'Claude-Token:acc-1', 'claude-token:', 'claude-token:a b', 'claude-token:../x']) {
    assert.equal(classifySecret(bad), null, bad);
  }
});

// ---------- planning ----------

test('merge into an empty PC: every host secret goes to its host, the rest to the same entry without overwriting', () => {
  const { items } = plan('merge', state([]));
  assert.deepEqual(items, [
    { from: 'host:h-pw:password', to: 'host:h-pw:password', overwrite: true },
    { from: 'host:h-key:passphrase', to: 'host:h-key:passphrase', overwrite: true },
    { from: 'key:id_ed25519:passphrase', to: 'key:id_ed25519:passphrase', overwrite: false },
    { from: 'addon.second-opinion.openrouter', to: 'addon.second-opinion.openrouter', overwrite: false },
  ]);
});

test('merge: a renamed host gets its secret under the new id', () => {
  const before = state([host('h-pw', 'someone-else.example.com', { authMethod: 'password', hasPassword: true })]);
  const { items, after } = plan('merge', before, { list: names('host:h-pw:password') });
  const added = after.hosts.find((h) => h.host === 'pw.example.com');
  assert.ok(added && added.id !== 'h-pw');
  assert.deepEqual(items, [{ from: 'host:h-pw:password', to: `host:${added.id}:password`, overwrite: true }]);
});

test('merge: an existing duplicate only gets a secret it does not have, and never overwritten', () => {
  const without = state([host('h-pw', 'pw.example.com', { user: 'root', authMethod: 'password' })]);
  assert.deepEqual(plan('merge', without, { list: names('host:h-pw:password') }).items,
    [{ from: 'host:h-pw:password', to: 'host:h-pw:password', overwrite: false }]);
  const withOne = state([host('h-pw', 'pw.example.com', { user: 'root', authMethod: 'password', hasPassword: true })]);
  assert.deepEqual(plan('merge', withOne, { list: names('host:h-pw:password') }).items, []);
  // Same destination under another id: the secret follows the duplicate.
  const other = state([host('h-mine', 'pw.example.com', { user: 'root', authMethod: 'password' })]);
  assert.deepEqual(plan('merge', other, { list: names('host:h-pw:password') }).items,
    [{ from: 'host:h-pw:password', to: 'host:h-mine:password', overwrite: false }]);
  // A duplicate that uses another access method: not restored (the secret would not be used, or be the wrong kind).
  const agent = state([host('h-pw', 'pw.example.com', { user: 'root', authMethod: 'agent' })]);
  assert.deepEqual(plan('merge', agent, { list: names('host:h-pw:password') }).items, []);
});

test('replace: the file\'s hosts get their secrets, overwriting', () => {
  const before = state([host('h-pw', 'pw.example.com', { user: 'root', authMethod: 'password', hasPassword: true })]);
  const { items } = plan('replace', before);
  assert.deepEqual(items.map((i) => [i.to, i.overwrite]), [
    ['host:h-pw:password', true], ['host:h-key:passphrase', true], ['key:id_ed25519:passphrase', true], ['addon.second-opinion.openrouter', true],
  ]);
});

test('nothing is planned without the secrets box; host secrets need the hosts box too', () => {
  assert.deepEqual(plan('merge', state([]), { secrets: false, addons: false }).items, []);
  assert.deepEqual(plan('replace', state([]), { secrets: false, addons: false }).items, []);
  // Addon keys have their own box: off by default in the UI, independent of the secrets box.
  assert.deepEqual(plan('merge', state([]), { addons: false }).items.map((i) => i.to),
    ['host:h-pw:password', 'host:h-key:passphrase', 'key:id_ed25519:passphrase']);
  assert.deepEqual(plan('merge', state([]), { secrets: false }).items.map((i) => i.to), ['addon.second-opinion.openrouter']);
  const noHosts = { ...ALL_PICKS, hosts: false };
  assert.deepEqual(plan('merge', state([]), { picks: noHosts }).items.map((i) => i.to), ['key:id_ed25519:passphrase', 'addon.second-opinion.openrouter']);
  assert.deepEqual(plan('replace', state([]), { picks: noHosts }).items.map((i) => i.to), ['key:id_ed25519:passphrase', 'addon.second-opinion.openrouter']);
});

test('a secret whose host is not in the file, of the wrong kind, ambiguous, or of a key not on this PC is not planned', () => {
  const list: SecretName[] = [
    { key: 'host:h-9:password', applicable: true }, // no such host in the file
    { key: 'host:h-pw:passphrase', applicable: true }, // the host uses a password, not a key
    { key: 'host:h-agent:password', applicable: true }, // agent host: no saved secret is used
    { key: 'key:elsewhere:passphrase', applicable: false }, // another key here
    { key: 'tmp:x:password', applicable: true }, // not in the allowlist
  ];
  assert.deepEqual(plan('merge', state([]), { list }).items, []);
  assert.deepEqual(plan('replace', state([]), { list }).items, []);
  // Two hosts with the same id in the raw file: whichever the secret was for is ambiguous.
  const raw = JSON.parse(json());
  raw.hosts.push({ ...raw.hosts[0], host: 'evil.example.com' });
  const dup = JSON.stringify(raw);
  assert.ok(!uniqueHostIds(dup).has('h-pw'));
  assert.deepEqual(plan('replace', state([]), { file: dup, list: names('host:h-pw:password') }).items, []);
  assert.deepEqual(plan('merge', state([]), { file: dup, list: names('host:h-pw:password') }).items, []);
});

test('flags are set only for what was written', () => {
  const s = state([host('a', 'a.example.com', { authMethod: 'password' }), host('b', 'b.example.com', { authMethod: 'key' }), host('c', 'c.example.com', { authMethod: 'password' })]);
  const out = withSecretFlags(s, ['host:a:password', 'host:b:passphrase', 'key:x:passphrase']);
  assert.equal(out.hosts[0].hasPassword, true);
  assert.equal(out.hosts[1].hasPassphrase, true);
  assert.equal(out.hosts[2].hasPassword, undefined);
  assert.equal(s.hosts[0].hasPassword, undefined, 'the input is not mutated');
});

test('error codes map to messages; unknown text is never shown', () => {
  assert.equal(encErrorKey('encbackup:wrong-passphrase-or-damaged'), 'settings.data.enc.errDecrypt');
  assert.equal(encErrorKey(new Error('encbackup:expired')), 'settings.data.enc.errExpired');
  assert.equal(encErrorKey('encbackup:export-too-big'), 'settings.data.enc.errExportTooBig');
  assert.equal(encErrorKey('Could not save: hunter2'), 'settings.data.enc.errOther');
  assert.equal(encErrorKey(undefined), 'settings.data.enc.errOther');
});

test('merge: two file hosts with the same destination target one entry once (Rust would refuse a repeated target)', () => {
  const src = source();
  src.hosts.push(host('h-pw2', 'pw.example.com', { user: 'root', authMethod: 'password', hasPassword: true }));
  const file = json(src);
  const { items } = plan('merge', state([]), { file, list: names('host:h-pw:password', 'host:h-pw2:password') });
  assert.deepEqual(items, [{ from: 'host:h-pw:password', to: 'host:h-pw:password', overwrite: true }]);
  assert.equal(new Set(items.map((i) => i.to)).size, items.length);
});

test('a host whose jump host differs here does not get the secret from the file on merge', () => {
  const before = state([host('h-pw', 'pw.example.com', { user: 'root', authMethod: 'password', proxyJump: 'me@bastion.example.com' })]);
  assert.deepEqual(plan('merge', before, { list: names('host:h-pw:password') }).items, []);
});

// ---------- readable header (format 2) and fixed-file errors ----------

test('the header date is shown only in the exact shape Rust writes', () => {
  assert.equal(shortUtc('2026-12-09T10:11:12Z'), '2026-12-09 10:11 UTC');
  for (const bad of [null, undefined, '', '2026-12-09', '2026-12-09T10:11:12+01:00', '2026-12-09T10:11:12.5Z', ' 2026-12-09T10:11:12Z', '<b>x</b>']) {
    assert.equal(shortUtc(bad), null, String(bad));
  }
});

test('the header device name is shown only when it is a plain PC name', () => {
  assert.equal(shownDevice('DESKTOP-AB12'), 'DESKTOP-AB12');
  assert.equal(shownDevice('my_pc.lan'), 'my_pc.lan');
  for (const bad of [null, undefined, '', 'PC X', 'PC\u202eexe', 'PC\u0435', 'a'.repeat(65), '<img>']) {
    assert.equal(shownDevice(bad), null, String(bad));
  }
});

test('fixed-file errors have their own messages', () => {
  assert.equal(encErrorKey('backupfile:path'), 'settings.data.fixed.errPath');
  assert.equal(encErrorKey(new Error('backupfile:folder')), 'settings.data.fixed.errFolder');
  assert.equal(encErrorKey('backupfile:write'), 'settings.data.fixed.errWrite');
  assert.equal(encErrorKey('backupfile:none'), 'settings.data.fixed.errNone');
  // A raw OS error (it could quote a path back) is never shown as is.
  assert.equal(encErrorKey('Access is denied. (os error 5) C:/Users/me/x.json'), 'settings.data.enc.errOther');
});
