import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  newWorkspace, placePane, reflow, emptyCells, swapPanes, movePaneToCell, removePane,
  resizeTracks, neighbor, sshArgs, emptyHost, parseQuickConnect, equalTracks,
  normalizeHost, sshSpec, sshInstallKeySpec, activeSecretKey, hostSecretKey, exportHosts,
  effectiveHostKeyPolicy, hostKeyAction, hostKeyViaJump, HOSTKEY_JUMP_MSG, slug, accountDir, identitiesOnly,
} from './model.ts';
import { sftpDest } from './sftp.ts';
import { rmReq } from './remotemetrics.ts';
import { mcpHost } from './mcpsync.ts';
import type { Pane, Workspace } from './model.ts';

const mk = (id: string): Pane => ({
  id, col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'shell',
  icon: 'terminal', title: id, spec: { program: 'x', args: [] },
});

function fill(ws: Workspace, n: number) {
  for (let i = 0; i < n; i++) placePane(ws, mk(`p${i}`));
}

test('placePane fills in order and without overlaps', () => {
  const ws = newWorkspace('t', 2, 2);
  fill(ws, 4);
  const cells = ws.panes.map((p) => `${p.col},${p.row}`);
  assert.deepEqual(cells, ['0,0', '1,0', '0,1', '1,1']);
  assert.equal(emptyCells(ws).length, 0);
});

test('with the grid full, the new one replaces the focused one and that one stays alive in the background', () => {
  const ws = newWorkspace('t', 2, 1);
  fill(ws, 2);
  ws.focusId = 'p0';
  const displaced = placePane(ws, mk('new'));
  assert.equal(displaced?.id, 'p0');
  assert.equal(ws.panes.length, 3);
  assert.equal(ws.panes.find((p) => p.id === 'p0')!.parked, true);
  assert.equal(ws.panes.find((p) => p.id === 'new')!.col, 0);
});

test('reflow shrinks without losing panes and recovers them when growing', () => {
  const ws = newWorkspace('t', 2, 2);
  fill(ws, 4);
  reflow(ws, 2, 1);
  assert.equal(ws.panes.filter((p) => p.parked).length, 2);
  assert.equal(ws.panes.length, 4);
  reflow(ws, 4, 4);
  assert.equal(ws.panes.filter((p) => p.parked).length, 0);
  assert.deepEqual(ws.panes.map((p) => p.id), ['p0', 'p1', 'p2', 'p3']);
  assert.deepEqual(equalTracks(4), [0.25, 0.25, 0.25, 0.25]);
});

test('swap and move', () => {
  const ws = newWorkspace('t', 2, 2);
  fill(ws, 2);
  swapPanes(ws, 'p0', 'p1');
  assert.equal(ws.panes[0].col, 1);
  assert.equal(ws.panes[1].col, 0);
  movePaneToCell(ws, 'p0', 0, 1);
  assert.deepEqual([ws.panes[0].col, ws.panes[0].row], [0, 1]);
  movePaneToCell(ws, 'p0', 0, 0); // occupied by p1: they swap
  assert.deepEqual([ws.panes[1].col, ws.panes[1].row], [0, 1]);
});

test('removePane moves the focus', () => {
  const ws = newWorkspace('t', 2, 1);
  fill(ws, 2);
  ws.focusId = 'p1';
  removePane(ws, 'p1');
  assert.equal(ws.focusId, 'p0');
});

test('resizeTracks respects the minimum and keeps the sum', () => {
  const t = resizeTracks([0.5, 0.5], 0, 0.9, 0.1);
  assert.ok(Math.abs(t[0] + t[1] - 1) < 1e-9);
  assert.ok(Math.abs(t[1] - 0.1) < 1e-9);
  const u = resizeTracks([0.5, 0.5], 0, -0.9, 0.1);
  assert.ok(Math.abs(u[0] - 0.1) < 1e-9);
});

test('neighbor navigates the grid', () => {
  const ws = newWorkspace('t', 2, 2);
  fill(ws, 4);
  assert.equal(neighbor(ws, 'p0', 'right'), 'p1');
  assert.equal(neighbor(ws, 'p0', 'down'), 'p2');
  assert.equal(neighbor(ws, 'p3', 'left'), 'p2');
  assert.equal(neighbor(ws, 'p0', 'left'), null);
});

test('sshArgs', () => {
  const h = { ...emptyHost(), host: 'srv.example.com', user: 'ana', port: 2200, identityFile: 'C:/k', proxyJump: 'b' };
  const a = sshArgs(h);
  assert.deepEqual(a.slice(-7), ['-p', '2200', '-i', 'C:/k', '-J', 'b', 'ana@srv.example.com']);
  const t = sshArgs({ ...h, tmux: true });
  assert.ok(t.includes('-t'));
  assert.ok(t[t.length - 1].startsWith('tmux new-session -A -s orchestra'));
});

test('parseQuickConnect', () => {
  assert.deepEqual(parseQuickConnect('root@10.0.0.1:2222'), { user: 'root', host: '10.0.0.1', port: 2222 });
  assert.deepEqual(parseQuickConnect('miservidor'), { user: undefined, host: 'miservidor', port: undefined });
  assert.equal(parseQuickConnect('dos palabras'), null);
});

// ---------- SSH vault ----------

const base = { ...emptyHost(), id: 'h-1', host: 'srv', user: 'ana' };

test('sshArgs: auth "agent" changes nothing (no IdentitiesOnly, no env)', () => {
  const a = sshArgs({ ...base, identityFile: 'C:/k' });
  assert.ok(a.includes('-i') && !a.includes('IdentitiesOnly=yes'));
  assert.equal(sshSpec(base).env, undefined);
  assert.deepEqual(sshSpec(base).args, sshArgs(base));
});

test('sshArgs: key with a file adds -i and IdentitiesOnly', () => {
  const a = sshArgs({ ...base, authMethod: 'key', identityFile: 'C:/k' });
  const i = a.indexOf('-i');
  assert.equal(a[i + 1], 'C:/k');
  assert.deepEqual(a.slice(a.indexOf('IdentitiesOnly=yes') - 1, a.indexOf('IdentitiesOnly=yes') + 1), ['-o', 'IdentitiesOnly=yes']);
  // Without a file there is no IdentitiesOnly.
  assert.ok(!sshArgs({ ...base, authMethod: 'key' }).includes('IdentitiesOnly=yes'));
});

test('a .pub key file means IdentitiesOnly for any method (1Password / agent keys), and every background call agrees', () => {
  const agentPub = { ...base, identityFile: 'C:/Users/me/.ssh/op_key.pub' };
  assert.ok(identitiesOnly(agentPub));
  assert.ok(identitiesOnly({ ...agentPub, identityFile: ' C:/k/ID.PUB ' }), 'case and spaces');
  const a = sshArgs(agentPub);
  assert.equal(a[a.indexOf('-i') + 1], 'C:/Users/me/.ssh/op_key.pub');
  assert.ok(a.includes('IdentitiesOnly=yes'));
  // The background calls send the same decision to Rust.
  assert.equal(sftpDest(agentPub).identitiesOnly, true);
  assert.equal(rmReq({ ...agentPub, remoteMetrics: true }, 3)?.identitiesOnly, true);
  assert.equal(mcpHost({ ...agentPub, agentAccess: 'full' }).identitiesOnly, true);
  // A private key file with the "agent" method stays as before: ssh may still try the agent's other keys.
  assert.ok(!identitiesOnly({ ...base, identityFile: 'C:/k/id_ed25519' }));
  assert.ok(!identitiesOnly({ ...base, identityFile: 'C:/k/id.pub.bak' }));
  assert.equal(sftpDest({ ...base, identityFile: 'C:/k/id_ed25519' }).identitiesOnly, false);
  assert.ok(!identitiesOnly({ ...base, identityFile: '  ' }));
  assert.ok(identitiesOnly({ ...base, authMethod: 'key', identityFile: 'C:/k/id_ed25519' }));
});

test('saved password: env carries only the key NAME and ssh a single attempt', () => {
  const h = { ...base, authMethod: 'password' as const, hasPassword: true };
  assert.equal(activeSecretKey(h), 'host:h-1:password');
  const s = sshSpec(h);
  assert.deepEqual(s.env, { ORCHESTRA_ASKPASS_KEY: 'host:h-1:password' });
  assert.ok(s.args.join(' ').includes('NumberOfPasswordPrompts=1'));
  // Flagged but with another method, or without the flag: nothing.
  assert.equal(activeSecretKey({ ...h, authMethod: 'agent' }), null);
  assert.equal(activeSecretKey({ ...h, hasPassword: false }), null);
  assert.ok(!sshArgs({ ...h, hasPassword: false }).join(' ').includes('NumberOfPasswordPrompts'));
});

test('saved passphrase with a key', () => {
  const h = { ...base, authMethod: 'key' as const, identityFile: 'C:/k', hasPassphrase: true };
  assert.equal(activeSecretKey(h), hostSecretKey('h-1', 'passphrase'));
  assert.deepEqual(sshSpec(h).env, { ORCHESTRA_ASKPASS_KEY: 'host:h-1:passphrase' });
});

test('a host saved by older versions loads with default values', () => {
  const old = JSON.parse('{"id":"h-old","name":"old","tags":["a"],"host":"srv","identityFile":"C:/k","agentAccess":"read"}');
  const h = normalizeHost(old);
  assert.equal(h.authMethod, 'agent');
  assert.equal(h.hasPassword, undefined);
  assert.deepEqual(sshArgs(h), sshArgs(old));
  assert.equal(normalizeHost({ id: 'x', host: 'y' } as never).agentAccess, 'none');
  assert.deepEqual(normalizeHost({ id: 'x', host: 'y' } as never).tags, []);
  assert.equal(normalizeHost({ ...old, authMethod: 'basura' }).authMethod, 'agent');
});

test('normalizeHost never keeps a secret nor flags that don\'t apply', () => {
  const dirty = { ...base, authMethod: 'agent', hasPassword: true, password: 'hunter2', passphrase: 'x', secret: 'y' };
  const h = normalizeHost(dirty as never);
  assert.ok(!JSON.stringify(h).includes('hunter2'));
  assert.equal(h.hasPassword, undefined);
  assert.equal(normalizeHost({ ...base, authMethod: 'password', hasPassword: true }).hasPassword, true);
});

test('the JSON saved for a host contains no password fields', () => {
  const h = normalizeHost({ ...base, authMethod: 'password', hasPassword: true, password: 'hunter2' } as never);
  const saved = JSON.stringify([h]);
  assert.ok(!/hunter2/.test(saved));
  assert.ok(!/"(password|passphrase|secret)": ?/.test(saved));
  // And what travels in the pane (state.json persists it) only carries the entry name.
  assert.ok(!/hunter2/.test(JSON.stringify(sshSpec(h))));
});

test('exportHosts: no secrets, no vault flags or ids', () => {
  const h = { ...base, authMethod: 'password' as const, hasPassword: true, hasPassphrase: true, tags: ['x'] };
  const txt = exportHosts([h]);
  assert.ok(!/hasPass|"id"|"(password|passphrase|secret)": ?/i.test(txt), txt);
  const o = JSON.parse(txt);
  assert.equal(o.hosts[0].host, 'srv');
  assert.equal(o.hosts[0].authMethod, 'password');
});

test('exportHosts: no MCP agent access (only the user grants it, on this machine)', () => {
  const txt = exportHosts([{ ...base, agentAccess: 'full' }]);
  assert.ok(!txt.includes('agentAccess') && !txt.includes('full'), txt);
});

test('installing a key: PowerShell pipes the .pub to ssh with escaped single quotes', () => {
  const s = sshInstallKeySpec({ ...base, command: 'cd /x', tmux: true }, "C:\\Users\\o'brien\\.ssh\\id.pub");
  assert.equal(s.program, 'powershell.exe');
  const cmd = s.args[s.args.length - 1];
  assert.ok(cmd.startsWith("(Get-Content -Raw -LiteralPath 'C:\\Users\\o''brien\\.ssh\\id.pub').Trim() | ssh "));
  assert.ok(cmd.includes('authorized_keys'));
  assert.ok(!cmd.includes('tmux') && !cmd.includes("'-t'")); // no tmux or -t
  assert.ok(!cmd.includes('"')); // no double quotes: PowerShell 5.1 breaks them when passing them to ssh
});

// ---------- SSH fingerprint policy (hosts with a saved secret) ----------

const pw = { ...base, authMethod: 'password' as const, hasPassword: true };
const strictOf = (a: string[]) => a.filter((x) => x.startsWith('StrictHostKeyChecking='));

test('fingerprint: policy × (saved secret / not) matrix -> exact arguments', () => {
  // With a secret + confirm: the fingerprint must already be in known_hosts (yes). Never accept-new.
  assert.deepEqual(sshArgs(pw, 'confirm'), [
    '-o', 'ServerAliveInterval=30', '-o', 'ServerAliveCountMax=4',
    '-o', 'NumberOfPasswordPrompts=1', '-o', 'StrictHostKeyChecking=yes', 'ana@srv',
  ]);
  // With a secret + accept-new: exactly the previous behaviour.
  assert.deepEqual(sshArgs(pw, 'accept-new'), [
    '-o', 'ServerAliveInterval=30', '-o', 'ServerAliveCountMax=4',
    '-o', 'NumberOfPasswordPrompts=1', '-o', 'StrictHostKeyChecking=accept-new', 'ana@srv',
  ]);
  // Without a secret: no fingerprint option, whatever the policy (ssh asks in the terminal).
  for (const pol of ['confirm', 'accept-new'] as const) {
    const a = sshArgs(base, pol);
    assert.deepEqual(strictOf(a), []);
    assert.ok(!a.includes('NumberOfPasswordPrompts=1'));
    assert.deepEqual(a, sshArgs({ ...pw, hasPassword: false }, pol));
  }
  // Saved passphrase of a key: same rule.
  const key = { ...base, authMethod: 'key' as const, identityFile: 'C:/k', hasPassphrase: true };
  assert.deepEqual(strictOf(sshArgs(key, 'confirm')), ['StrictHostKeyChecking=yes']);
  assert.deepEqual(strictOf(sshArgs(key, 'accept-new')), ['StrictHostKeyChecking=accept-new']);
  // Without a policy given, the safe one.
  assert.deepEqual(strictOf(sshArgs(pw)), ['StrictHostKeyChecking=yes']);
});

test('fingerprint: the host value wins over the global one; "default" and the old ones follow the global', () => {
  assert.equal(effectiveHostKeyPolicy({}, 'confirm'), 'confirm');
  assert.equal(effectiveHostKeyPolicy({}, 'accept-new'), 'accept-new');
  assert.equal(effectiveHostKeyPolicy({ hostKeyPolicy: 'default' }, 'accept-new'), 'accept-new');
  assert.equal(effectiveHostKeyPolicy({ hostKeyPolicy: 'accept-new' }, 'confirm'), 'accept-new');
  assert.equal(effectiveHostKeyPolicy({ hostKeyPolicy: 'confirm' }, 'accept-new'), 'confirm');
  assert.equal(effectiveHostKeyPolicy({ hostKeyPolicy: 'basura' as never }, 'confirm'), 'confirm');
  // In the real arguments:
  assert.deepEqual(strictOf(sshArgs({ ...pw, hostKeyPolicy: 'accept-new' }, 'confirm')), ['StrictHostKeyChecking=accept-new']);
  assert.deepEqual(strictOf(sshArgs({ ...pw, hostKeyPolicy: 'confirm' }, 'accept-new')), ['StrictHostKeyChecking=yes']);
  assert.deepEqual(strictOf(sshArgs({ ...pw, hostKeyPolicy: 'default' }, 'accept-new')), ['StrictHostKeyChecking=accept-new']);
  // Also in the installed key and in the spec.
  assert.ok(sshInstallKeySpec(pw, 'C:/k.pub', 'confirm').args.join(' ').includes('StrictHostKeyChecking=yes'));
  assert.ok(sshInstallKeySpec(pw, 'C:/k.pub', 'accept-new').args.join(' ').includes('StrictHostKeyChecking=accept-new'));
  assert.deepEqual(sshSpec(pw, 'accept-new').args, sshArgs(pw, 'accept-new'));
});

test('fingerprint: a host saved before (without the field) loads and follows the global', () => {
  const old = { id: 'o', name: 'old', host: 'srv', authMethod: 'password', hasPassword: true };
  const h = normalizeHost(old as never);
  assert.equal(h.hostKeyPolicy, undefined);
  assert.ok(!('hostKeyPolicy' in h));
  assert.deepEqual(strictOf(sshArgs(h, 'confirm')), ['StrictHostKeyChecking=yes']);
  // Valid own values are kept; 'default' and garbage are discarded.
  assert.equal(normalizeHost({ ...old, hostKeyPolicy: 'accept-new' } as never).hostKeyPolicy, 'accept-new');
  assert.equal(normalizeHost({ ...old, hostKeyPolicy: 'confirm' } as never).hostKeyPolicy, 'confirm');
  assert.ok(!('hostKeyPolicy' in normalizeHost({ ...old, hostKeyPolicy: 'default' } as never)));
  assert.ok(!('hostKeyPolicy' in normalizeHost({ ...old, hostKeyPolicy: 'yes' } as never)));
  // The saved JSON doesn't contain the secret.
  assert.ok(!/hunter2/.test(JSON.stringify(normalizeHost({ ...old, password: 'hunter2' } as never))));
});

test('fingerprint: what has to be done before opening (secret × policy × known/unknown)', () => {
  // Without a saved secret: there's never a previous step, not even with confirm.
  assert.equal(hostKeyAction(base, 'confirm'), 'spawn');
  assert.equal(hostKeyAction({ ...pw, hasPassword: false }, 'confirm'), 'spawn');
  assert.equal(hostKeyAction({ ...base, authMethod: 'agent', hasPassword: true }, 'confirm'), 'spawn');
  // accept-new: opens without a previous step.
  assert.equal(hostKeyAction(pw, 'accept-new'), 'spawn');
  assert.equal(hostKeyAction({ ...pw, hostKeyPolicy: 'accept-new' }, 'confirm'), 'spawn');
  // confirm: check first; known -> opens; unknown -> asks.
  assert.equal(hostKeyAction(pw, 'confirm'), 'probe');
  assert.equal(hostKeyAction({ ...pw, hostKeyPolicy: 'confirm' }, 'accept-new'), 'probe');
  assert.equal(hostKeyAction(pw, 'confirm', 'known'), 'spawn');
  assert.equal(hostKeyAction(pw, 'confirm', 'unknown'), 'ask');
  // With a jump or alias, unknown: blocked (no pretending); known: it opens.
  assert.equal(hostKeyAction({ ...pw, proxyJump: 'u@bastion' }, 'confirm', 'jump'), 'blocked-jump');
  assert.equal(hostKeyAction({ ...pw, proxyJump: 'u@bastion' }, 'confirm', 'known'), 'spawn');
  assert.equal(hostKeyAction(pw, 'confirm', 'alias'), 'blocked-alias');
  // With accept-new the jump doesn't get in the way.
  assert.equal(hostKeyAction({ ...pw, proxyJump: 'u@bastion' }, 'accept-new', 'jump'), 'spawn');
});

test('fingerprint: ProxyJump detected and exact message', () => {
  assert.equal(hostKeyViaJump({ proxyJump: 'u@bastion' }), true);
  assert.equal(hostKeyViaJump({ proxyJump: '   ' }), false);
  assert.equal(hostKeyViaJump({}), false);
  assert.equal(
    HOSTKEY_JUMP_MSG,
    "This host is reached through a jump host, so its key can't be checked in advance. Set this host to 'Trust on first use' in its settings, or connect once without a saved password.",
  );
});

test('slug: folder name for new accounts (accents removed, English fallback)', () => {
  assert.equal(slug('Mí Cuenta 2'), 'mi-cuenta-2');
  assert.equal(slug('  ¡¿!!  '), 'account');
  assert.equal(accountDir('claude', 'C:\\Users\\ana', '***'), 'C:\\Users\\ana\\.claude-account');
});
