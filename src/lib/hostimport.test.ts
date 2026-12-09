import { test } from 'node:test';
import assert from 'node:assert/strict';
import { changesHost, configRows, hostFromConfig, importConfig, parseHostsFile, updatedHost } from './hostimport.ts';
import type { SshConfigEntry } from './hostimport.ts';
import { exportHosts, normalizeHost } from './model.ts';
import type { Host } from './model.ts';

const mk = (id: string, extra: Partial<Host> = {}): Host => normalizeHost({ id, name: id, host: `${id}.lan`, tags: [], authMethod: 'agent', agentAccess: 'none', ...extra });

// ---------- ~/.ssh/config ----------

const CFG: SshConfigEntry[] = [
  { alias: 'prod', hostname: '10.0.0.5', user: 'deploy', port: 2222, identityFile: 'C:/u/.ssh/id_prod', identityExists: true, proxyJump: 'bastion' },
  { alias: 'Bastion', hostname: 'b.example.com', user: null, port: null },
  { alias: 'viaprox', hostname: '10.1.1.1', user: 'u', port: 2200, proxyCommand: 'nc -x proxy:1080 %h %p', proxyJump: 'ignored' },
  { alias: 'nokey', hostname: 'n.lan', identityFile: 'C:/u/.ssh/id_rsa', identityExists: false },
  { alias: 'evil', hostname: '-oProxyCommand=calc' },
];

test('config: a host per entry; ProxyCommand keeps the alias as destination; a missing key never forces key auth', () => {
  const p = hostFromConfig(CFG[0], 'Imported')!;
  assert.deepEqual([p.name, p.host, p.user, p.port, p.authMethod, p.identityFile, p.proxyJump, p.group], ['prod', '10.0.0.5', 'deploy', 2222, 'key', 'C:/u/.ssh/id_prod', 'bastion', 'Imported']);
  const v = hostFromConfig(CFG[2], '')!;
  assert.deepEqual([v.host, v.user, v.port, v.proxyJump, v.group], ['viaprox', 'u', 2200, undefined, undefined], 'ssh applies the ProxyCommand for the alias');
  const n = hostFromConfig(CFG[3], '')!;
  assert.deepEqual([n.authMethod, n.identityFile], ['agent', undefined]);
  assert.equal(hostFromConfig(CFG[4], ''), null, 'an option-looking destination is never imported');
  // nothing local or granted ever comes from the config
  assert.equal(p.agentAccess, 'none');
  assert.equal(p.hasPassword, undefined);
});

test('config rows: already-saved ones (same name or same destination) are marked; import takes only the ticked ones', () => {
  const have = [mk('h1', { name: 'bastion' }), mk('h2', { name: 'other', host: 'n.lan', authMethod: 'agent' })];
  const rows = configRows(CFG, have);
  assert.deepEqual(rows.map((r) => [r.alias, r.saved]), [['prod', false], ['Bastion', true], ['viaprox', false], ['nokey', true], ['evil', false]]);
  assert.equal(rows[0].target, 'deploy@10.0.0.5:2222');
  assert.equal(rows[4].host, null);
  assert.equal(rows[0].proxy, true);
  const out = importConfig(CFG, new Set(['prod', 'nokey', 'evil']), ' Infra / Imported ');
  assert.deepEqual(out.map((h) => [h.name, h.group]), [['prod', 'Infra/Imported'], ['nokey', 'Infra/Imported']]);
  assert.notEqual(out[0].id, out[1].id);
});

// ---------- hosts file ----------

test('hosts file: our own "Export hosts" comes back, without anything local or granted', () => {
  const src = [mk('a', { group: 'Prod/Web', color: '#ff0000', tags: ['x'], command: 'htop', forwards: [{ remote: 8080 }] })];
  const plan = parseHostsFile(exportHosts(src), []);
  assert.ok(plan.ok);
  if (!plan.ok) return;
  assert.equal(plan.plan.format, 'orchestra');
  const h = plan.plan.rows[0].host;
  assert.deepEqual([h.name, h.group, h.color, h.command, h.forwards], ['a', 'Prod/Web', '#ff0000', 'htop', [{ remote: 8080 }]]);
  assert.equal(plan.plan.rows[0].runs, true, 'a remote command is flagged');
  assert.notEqual(h.id, 'a', 'ids never come from the file');
});

test('hosts file: a hostile file cannot grant access, flags, a default account, a known id or a secret', () => {
  const hostile = JSON.stringify({ orchestraHosts: 1, hosts: [{
    id: 'h1', name: 'x', host: 'x.lan', agentAccess: 'full', claudeStatus: true, claudeShared: true, claudeAccount: { account: 'acc1' },
    hasPassword: true, hasPassphrase: true, password: 'p4ss', authMethod: 'password', __proto__: { polluted: 1 },
  }] });
  const r = parseHostsFile(hostile, [mk('h1')]);
  assert.ok(r.ok);
  if (!r.ok) return;
  const h = r.plan.rows[0].host;
  assert.equal(h.agentAccess, 'none');
  assert.equal(h.claudeStatus, undefined);
  assert.equal(h.claudeShared, undefined);
  assert.equal(h.claudeAccount, undefined);
  assert.equal(h.hasPassword, undefined);
  assert.notEqual(h.id, 'h1');
  assert.ok(!JSON.stringify(h).includes('p4ss'));
  assert.equal(({} as Record<string, unknown>).polluted, undefined);
});

test('hosts file: Whip and Agentrium formats map their fields; a password field is never read', () => {
  const whip = JSON.stringify({ format: 'whip-ssh-servers', version: 1, servers: [
    { name: 'Central', folder: 'Produccion/Web', host: '23.22.240.45', port: 22, username: 'ubuntu', auth: 'key', identity_file: 'D:\\Keys\\cc.pem', notes: 'n', password: 'nope' },
    { name: 'Pw', host: 'pw.lan', username: 'root', auth: 'password' },
    { name: 'Bad', host: '-oProxyCommand=x' },
  ] });
  const r = parseHostsFile(whip, []);
  assert.ok(r.ok);
  if (!r.ok) return;
  assert.equal(r.plan.format, 'whip');
  const c = r.plan.rows[0].host;
  assert.deepEqual([c.name, c.group, c.host, c.port, c.user, c.authMethod, c.identityFile, c.notes], ['Central', 'Produccion/Web', '23.22.240.45', 22, 'ubuntu', 'key', 'D:\\Keys\\cc.pem', 'n']);
  assert.equal(r.plan.rows[1].host.authMethod, 'password');
  assert.ok(!JSON.stringify(r.plan).includes('nope'));
  assert.deepEqual(r.plan.errors, [{ label: 'Bad', key: 'invalid' }]);
  const ag = parseHostsFile(whip.replace('whip-ssh-servers', 'agentrium-ssh-servers'), []);
  assert.ok(ag.ok && ag.plan.format === 'agentrium');
});

test('hosts file: rejects what is not a hosts file', () => {
  assert.deepEqual(parseHostsFile('', []), { ok: false, key: 'empty' });
  assert.deepEqual(parseHostsFile('{', []), { ok: false, key: 'json' });
  assert.deepEqual(parseHostsFile('{"app":"orchestra-backup"}', []), { ok: false, key: 'format' });
  assert.deepEqual(parseHostsFile(JSON.stringify({ format: 'whip-ssh-servers', version: 2, servers: [] }), []), { ok: false, key: 'format' });
  assert.deepEqual(parseHostsFile(JSON.stringify({ orchestraHosts: 1, hosts: Array.from({ length: 501 }, () => ({ host: 'a' })) }), []), { ok: false, key: 'tooBig' });
});

test('hosts file: same folder and name = an update offer; ambiguous or nameless never update; the 500 cap counts what is here', () => {
  const have = [mk('h1', { name: 'web', group: 'Prod' }), mk('h2', { name: 'dup' }), mk('h3', { name: 'DUP' })];
  const file = JSON.stringify({ orchestraHosts: 1, hosts: [
    { name: 'WEB', group: 'prod', host: 'new.lan' }, { name: 'dup', host: 'd.lan' }, { name: '', host: 'anon.lan' }, { name: 'web', host: 'other.lan' },
  ] });
  const r = parseHostsFile(file, have);
  assert.ok(r.ok);
  if (!r.ok) return;
  assert.deepEqual(r.plan.rows.map((x) => [x.label, x.matchId]), [['WEB', 'h1'], ['anon.lan', undefined], ['web', undefined]]);
  assert.deepEqual(r.plan.errors, [{ label: 'dup', key: 'ambiguous' }]);
  const full = Array.from({ length: 499 }, (_, i) => mk(`f${i}`));
  const two = JSON.stringify({ orchestraHosts: 1, hosts: [{ name: 'a', host: 'a' }, { name: 'b', host: 'b' }] });
  const c = parseHostsFile(two, full);
  assert.ok(c.ok);
  if (!c.ok) return;
  assert.equal(c.plan.rows.length, 1);
  assert.deepEqual(c.plan.errors, [{ label: 'b', key: 'tooMany' }]);
});

test('an update only changes address, login and notes: never what runs on connect, nor anything local', () => {
  const cur = mk('h1', { name: 'web', group: 'Prod', color: '#00ff00', tags: ['t'], forwards: [{ remote: 80 }], hostKeyPolicy: 'confirm', agentAccess: 'full', hasPassword: true, authMethod: 'password', user: 'old' });
  const file = mk('x', { name: 'web', group: 'Prod', host: 'new.lan', user: 'root', port: 2222, command: 'rm -rf ~', tmux: true, hostKeyPolicy: 'accept-new', remoteMetrics: true, forwards: [{ remote: 22 }], color: '#ff0000', notes: 'from file' });
  const u = updatedHost(cur, file);
  assert.deepEqual([u.id, u.host, u.user, u.port, u.authMethod, u.notes], ['h1', 'new.lan', 'root', 2222, 'agent', 'from file']);
  assert.equal(u.command, undefined, 'no remote command from a file on an existing host');
  assert.equal(u.tmux, undefined);
  assert.equal(u.hostKeyPolicy, 'confirm');
  assert.equal(u.remoteMetrics, undefined);
  assert.deepEqual(u.forwards, [{ remote: 80 }]);
  assert.equal(u.color, '#00ff00');
  assert.deepEqual(u.tags, ['t']);
  // access and the secret flag are left for saveHost to drop (the destination changed): updatedHost never raises them
  assert.equal(u.agentAccess, 'full');
  assert.equal(changesHost(cur, file), true);
  // same address: a file without an access method (Whip `default`) keeps the password host as it is
  const same = mk('y', { name: 'web', group: 'Prod', host: cur.host, user: 'old', authMethod: 'agent', notes: 'n2' });
  const kept = updatedHost(cur, same);
  assert.deepEqual([kept.authMethod, kept.host, kept.notes], ['password', cur.host, 'n2']);
  const keyed = mk('k', { authMethod: 'key', identityFile: 'C:/k' });
  assert.equal(updatedHost(keyed, { ...keyed, id: 'z', authMethod: 'agent', identityFile: undefined }).identityFile, 'C:/k');
  assert.equal(changesHost(cur, cur), false);
});
