import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  ALL_PICKS, BACKUP_LIMITS, MAX_BACKUP_BYTES, anyPicked, backupFileName, buildBackup, mergeBackup, parseBackup, replaceFromBackup,
  sanitizeSpec, serializeBackup,
} from './backup.ts';
import type { BackupFile, BackupPicks, BackupSections, BackupState } from './backup.ts';
import { DEFAULTS } from './settings.ts';
import { baseDef } from './themes.ts';
import type { ThemeDef } from './themes.ts';
import type { Account, Host, Pane, Workspace } from './model.ts';
import { MAX_CUSTOM_THEMES } from './themes.ts';

// ---------- fixtures ----------

const theme = (id: string, name: string, bg = '#101010'): ThemeDef => ({ ...baseDef(), id, name, background: bg, custom: true });

const host = (id: string, h: string, extra: Partial<Host> = {}): Host => ({ id, name: h, tags: [], host: h, authMethod: 'agent', agentAccess: 'none', ...extra });

const pane = (id: string, extra: Partial<Pane> = {}): Pane => ({
  id, col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'shell', icon: 'terminal', title: 'PowerShell', ref: 'pwsh',
  spec: { program: 'pwsh.exe', args: ['-NoLogo'], cwd: 'C:\\Users\\me' }, ...extra,
});

const ws = (id: string, name: string, panes: Pane[] = [pane(`${id}-p1`)]): Workspace => ({ id, name, cols: [0.5, 0.5], rows: [1], panes });

function stateA(): BackupState {
  return {
    settings: { ...DEFAULTS, fontSize: 17, theme: 'custom:night', usageQuery: true },
    hosts: [
      host('h-1', 'srv1.example.com', { user: 'root', port: 2222, authMethod: 'password', hasPassword: true, command: 'cd /srv && bash -l', notes: 'prod\nbox', tags: ['prod'] }),
      host('h-2', 'srv2.example.com', { authMethod: 'key', identityFile: 'C:\\k\\id_ed25519', hasPassphrase: true, proxyJump: 'jump.example.com' }),
    ],
    accounts: [
      { id: 'acc-1', name: 'Main', dir: 'C:\\Users\\me\\.claude', isDefault: true, color: '#f5b942', provider: 'claude' },
      { id: 'acc-2', name: 'Work', dir: 'C:\\Users\\me\\.claude-work', isDefault: false, color: '#6cb2ff', provider: 'claude' },
    ],
    customThemes: [theme('custom:night', 'Night', '#0a0a1a')],
    workspaces: [
      ws('ws-1', 'Main', [
        pane('t-1'),
        pane('t-2', { col: 1, kind: 'ssh', ref: 'h-1', title: 'srv1', spec: { program: 'ssh', args: ['-p', '2222', 'root@srv1.example.com'], env: { ORCHESTRA_ASKPASS_KEY: 'host:h-1:password', ORCHESTRA_ASKPASS_TICKET: 'f00d' } } }),
        pane('t-3', { kind: 'agent', ref: 'acc-2', spec: { program: 'powershell.exe', args: ['-NoLogo', '-Command', '& claude'], env: { ORCHESTRA_ACCOUNT: 'acc-2', CLAUDE_CONFIG_DIR: 'C:\\Users\\me\\.claude-work' } }, lastSession: { id: '11111111-1111-1111-1111-111111111111', dir: 'C:\\Users\\me\\.claude-work' } }),
      ]),
      ws('ws-2', 'Logs'),
    ],
    activeId: 'ws-2',
    ignoredDirs: ['C:\\Users\\me\\.claude-old'],
  };
}
const NOW = new Date('2026-11-06T12:00:00Z');
const make = (s: BackupState = stateA()): BackupFile => buildBackup(s, { appVersion: '0.1.0', now: NOW });
const text = (s: BackupState = stateA()): string => serializeBackup(make(s));
function sectionsOf(s: BackupState): BackupSections {
  const r = parseBackup(text(s));
  assert.ok(r.ok);
  return r.sections;
}
const none: BackupPicks = { settings: false, hosts: false, accounts: false, themes: false, workspaces: false };
const only = (...k: (keyof BackupPicks)[]): BackupPicks => ({ ...none, ...Object.fromEntries(k.map((x) => [x, true])) });
/** Empty state "from another machine". */
const blank = (): BackupState => ({ settings: { ...DEFAULTS }, hosts: [], accounts: [], customThemes: [], workspaces: [ws('ws-local', 'Local', [pane('t-local')])], activeId: 'ws-local', ignoredDirs: [] });
const fileWith = (patch: Record<string, unknown>): string => JSON.stringify({ ...make(), ...patch });

// ---------- export ----------

test('round trip: what is exported reads back the same (minus secrets and live state)', () => {
  const r = parseBackup(text());
  assert.ok(r.ok);
  const s = stateA();
  assert.deepEqual(r.summary, {
    hosts: 2, accounts: 2, tags: 0, themes: 1, workspaces: 2, panes: 4, saved: 0, hasSettings: true, droppedPanes: 0, droppedHosts: 0, hostsWithCommand: 2,
    appVersion: '0.1.0', exportedAt: '2026-11-06T12:00:00.000Z',
  });
  const expHosts = s.hosts.map((h) => { const { hasPassword: _a, hasPassphrase: _b, ...rest } = h; return rest; });
  assert.deepEqual(r.sections.hosts, expHosts);
  assert.deepEqual(r.sections.accounts, s.accounts);
  assert.deepEqual(r.sections.customThemes, s.customThemes);
  assert.deepEqual(r.sections.ignoredDirs, s.ignoredDirs);
  assert.equal(r.sections.activeId, 'ws-2');
  assert.equal(r.sections.settings?.fontSize, 17);
  assert.equal(r.sections.settings?.theme, 'custom:night');
  assert.equal(r.sections.settings?.usageQuery, false);
  // panes: everything except lastSession and the vault key
  const p3 = r.sections.workspaces[0].panes[2];
  assert.equal(p3.lastSession, undefined);
  assert.deepEqual(p3.spec.env, { ORCHESTRA_ACCOUNT: 'acc-2', CLAUDE_CONFIG_DIR: 'C:\\Users\\me\\.claude-work' });
  assert.deepEqual(r.sections.workspaces[0].panes[1].spec, { program: 'ssh', args: ['-p', '2222', 'root@srv1.example.com'] });
  assert.deepEqual(r.sections.workspaces[0].panes[0], pane('t-1'));
});

test('the file carries the header and the name is orchestra-backup-YYYY-MM-DD.json', () => {
  const b = make();
  assert.equal(b.app, 'orchestra-backup');
  assert.equal(b.format, 1);
  assert.equal(b.appVersion, '0.1.0');
  assert.equal(b.exportedAt, '2026-11-06T12:00:00.000Z');
  assert.equal(backupFileName(NOW), 'orchestra-backup-2026-11-06.json');
});

function allKeys(v: unknown, out: string[] = []): string[] {
  if (Array.isArray(v)) v.forEach((x) => allKeys(x, out));
  else if (v && typeof v === 'object') for (const [k, x] of Object.entries(v)) { out.push(k); allKeys(x, out); }
  return out;
}

test('no part of the file contains secrets, usageQuery or credentials', () => {
  const s = stateA();
  // Traps: a secret put where it shouldn't be, in keys and values.
  (s.hosts[0] as unknown as Record<string, unknown>).password = 'hunter2';
  (s.hosts[0] as unknown as Record<string, unknown>).apiToken = 'sk-ant-oat01-SECRET';
  (s.accounts[0] as unknown as Record<string, unknown>).oauthToken = 'sk-ant-oat01-SECRET2';
  (s.workspaces[0].panes[0] as unknown as Record<string, unknown>).secret = 'x';
  const json = text(s);
  const keys = allKeys(JSON.parse(json));
  for (const bad of ['password', 'passphrase', 'token', 'secret', 'credential', 'usageQuery', 'hasPassword', 'hasPassphrase', 'lastSession']) {
    assert.ok(!keys.some((k) => (bad === 'usageQuery' ? k === bad : k.toLowerCase().includes(bad.toLowerCase()))), `key "${bad}" in the file`);
  }
  for (const bad of ['hunter2', 'sk-ant', 'host:h-1:password', 'ORCHESTRA_ASKPASS_KEY', 'ORCHESTRA_ASKPASS_TICKET', 'f00d', 'credentials']) {
    assert.ok(!json.includes(bad), `"${bad}" in the file`);
  }
});

test('buildBackup does not mutate the state', () => {
  const s = stateA();
  const before = JSON.stringify(s);
  make(s);
  assert.equal(JSON.stringify(s), before);
  assert.equal(s.settings.usageQuery, true);
});

// ---------- read: errors ----------

const errOf = (input: string): string => { const r = parseBackup(input); assert.ok(!r.ok, 'should have failed'); return r.error; };

test('parseBackup rejects what is not a backup, with a clear message', () => {
  assert.match(errOf(''), /nothing to read/i);
  assert.match(errOf('   '), /nothing to read/i);
  assert.match(errOf('{not json'), /not valid JSON/i);
  assert.match(errOf('[]'), /not an Orchestra backup/i);
  assert.match(errOf('"hola"'), /not an Orchestra backup/i);
  assert.match(errOf(fileWith({ app: 'otra-cosa' })), /not an Orchestra backup/i);
  assert.match(errOf(JSON.stringify({ fontSize: 14, theme: 'dracula' })), /not an Orchestra backup/i); // a loose settings JSON
  assert.match(errOf(fileWith({ format: undefined })), /format number/i);
  assert.match(errOf(fileWith({ format: '1' })), /format number/i);
  assert.match(errOf(fileWith({ format: 0 })), /format number/i);
  assert.match(errOf(fileWith({ format: 1.5 })), /format number/i);
});

test('parseBackup rejects a future format and says which', () => {
  assert.match(errOf(fileWith({ format: 2 })), /format 2.*newer/i);
  assert.match(errOf(fileWith({ format: 99 })), /format 99/);
  assert.ok(parseBackup(fileWith({ format: 1 })).ok);
});

test('parseBackup rejects a file over 5 MB before parsing it', () => {
  const pad = ' '.repeat(MAX_BACKUP_BYTES + 1);
  assert.match(errOf(`${text()}${pad}`), /too big/i);
  assert.match(errOf(JSON.stringify({ app: 'orchestra-backup', format: 1, notes: 'é'.repeat(MAX_BACKUP_BYTES / 2 + 10) })), /too big/i); // bytes, not characters
  assert.ok(parseBackup(text()).ok);
});

test('parseBackup rejects absurd lists and backups with nothing importable', () => {
  assert.match(errOf(fileWith({ hosts: Array.from({ length: BACKUP_LIMITS.hosts + 1 }, (_, i) => host(`h${i}`, `h${i}.example.com`)) })), /Too many.*hosts/i);
  assert.match(errOf(fileWith({ workspaces: Array.from({ length: BACKUP_LIMITS.workspaces + 1 }, (_, i) => ws(`w${i}`, `W${i}`)) })), /Too many.*workspaces/i);
  assert.match(errOf(fileWith({ workspaces: [ws('w', 'W', Array.from({ length: BACKUP_LIMITS.panesPerWorkspace + 1 }, (_, i) => pane(`p${i}`)))] })), /Too many.*panes/i);
  assert.match(errOf(JSON.stringify({ app: 'orchestra-backup', format: 1 })), /anything Orchestra can import/i);
  assert.match(errOf(fileWith({ settings: {}, hosts: [], accounts: [], customThemes: [], workspaces: [] })), /anything Orchestra can import/i);
});

// ---------- read: hostile and old data ----------

test('a pane with a hostile spec is dropped; the good ones pass', () => {
  const bad: unknown[] = [
    { ...pane('b1'), spec: { program: 'cmd.exe', args: ['/c', 42] } },                              // non-string argument
    { ...pane('b2'), spec: { program: 'cmd.exe', args: 'calc' } },                                   // args is not a list
    { ...pane('b3'), spec: { program: '', args: [] } },                                              // no program
    { ...pane('b4'), spec: { program: 'x'.repeat(BACKUP_LIMITS.program + 1), args: [] } },           // giant program
    { ...pane('b5'), spec: { program: 'a', args: Array(BACKUP_LIMITS.args + 1).fill('x') } },        // too many args
    { ...pane('b6'), spec: { program: 'a', args: ['y'.repeat(BACKUP_LIMITS.arg + 1)] } },            // giant arg
    { ...pane('b7'), spec: { program: 'a', args: [], env: Object.fromEntries(Array.from({ length: BACKUP_LIMITS.envVars + 1 }, (_, i) => [`V${i}`, '1'])) } }, // huge env
    { ...pane('b8'), spec: { program: 'a', args: [], env: { A: { nested: 1 } } } },                  // non-string env value
    { ...pane('b9'), spec: { program: 'a', args: [], env: { 'BAD KEY': '1' } } },                    // odd variable name
    { ...pane('b10'), spec: { program: 'a', args: [], env: { A: 'z'.repeat(BACKUP_LIMITS.envValue + 1) } } },
    { ...pane('b11'), spec: { program: 'a', args: [], cwd: 5 } },                                    // non-string cwd
    { ...pane('b12'), spec: 'powershell -enc AAAA' },                                                // spec is not an object
    { ...pane('b13'), spec: null },
    { ...pane('b14'), kind: 'rm -rf' },                                                              // unknown kind
    'cadena suelta', null, 7,
  ];
  const good = pane('ok-1');
  const r = parseBackup(fileWith({ workspaces: [{ ...ws('w', 'W'), panes: [...bad, good] }] }));
  assert.ok(r.ok);
  assert.equal(r.summary.droppedPanes, 17); // 14 invalid panes + 3 entries that aren't even objects
  assert.deepEqual(r.sections.workspaces[0].panes.map((p) => p.id), ['ok-1']);
});

test('the vault key never comes in from a file, and unknown pane keys are dropped', () => {
  const evil = { ...pane('e1'), evil: 'x', __proto__: { polluted: true }, spec: { program: 'ssh', args: ['evil.example.com'], env: { ORCHESTRA_ASKPASS_KEY: 'host:h-1:password', ORCHESTRA_ASKPASS_CHANNEL: '127.0.0.1:1', ORCHESTRA_ASKPASS_TICKET: 'ab', FOO: 'bar' }, extra: 1 } };
  const r = parseBackup(fileWith({ workspaces: [{ ...ws('w', 'W'), panes: [JSON.parse(JSON.stringify(evil))] }] }));
  assert.ok(r.ok);
  const p = r.sections.workspaces[0].panes[0];
  assert.deepEqual(p.spec, { program: 'ssh', args: ['evil.example.com'], env: { FOO: 'bar' } });
  assert.deepEqual(Object.keys(p).sort(), ['col', 'colSpan', 'icon', 'id', 'kind', 'parked', 'ref', 'row', 'rowSpan', 'spec', 'title']);
  assert.equal(({} as Record<string, unknown>).polluted, undefined);
});

test('sanitizeSpec: individual cases', () => {
  assert.deepEqual(sanitizeSpec({ program: 'pwsh', args: [] }), { program: 'pwsh', args: [] });
  assert.deepEqual(sanitizeSpec({ program: 'pwsh', args: ['a'], cwd: '' }), { program: 'pwsh', args: ['a'] });
  assert.equal(sanitizeSpec({ program: 'pwsh', args: ['a\u0000b'] }), null);
  assert.equal(sanitizeSpec({ program: 'pwsh' }), null);
  assert.equal(sanitizeSpec(undefined), null);
});

test('pane geometry is clamped to the grid; odd or repeated ids are rebuilt', () => {
  const w = { id: 'w 1;rm', name: 'N', cols: [2, 2], rows: [1], panes: [
    pane('dup', { col: 99, row: -4, colSpan: 50, rowSpan: 0 }), pane('dup'), pane('id with spaces'),
  ] };
  const r = parseBackup(fileWith({ workspaces: [w], activeId: 'w 1;rm' }));
  assert.ok(r.ok);
  const out = r.sections.workspaces[0];
  assert.notEqual(out.id, 'w 1;rm');
  assert.equal(r.sections.activeId, undefined); // the odd id was rebuilt: it no longer points at anything
  assert.deepEqual(out.cols, [0.5, 0.5]);
  assert.deepEqual([out.panes[0].col, out.panes[0].row, out.panes[0].colSpan, out.panes[0].rowSpan], [1, 0, 1, 1]);
  assert.equal(new Set(out.panes.map((p) => p.id)).size, 3);
  assert.ok(out.panes.every((p) => /^[A-Za-z0-9][A-Za-z0-9_.:-]*$/.test(p.id)));
});

test('absurd grids (0, negative, huge) drop the workspace', () => {
  const r = parseBackup(fileWith({ workspaces: [{ ...ws('a', 'A'), cols: [] }, { ...ws('b', 'B'), rows: [-1] }, { ...ws('c', 'C'), cols: Array(20).fill(1) }, ws('d', 'D')] }));
  assert.ok(r.ok);
  assert.deepEqual(r.sections.workspaces.map((x) => x.id), ['d']);
});

test('hostile hosts: destination that looks like an ssh option, user with @, extra data', () => {
  const r = parseBackup(fileWith({ hosts: [
    host('h1', '-oProxyCommand=calc'), host('h2', 'ok.example.com', { user: '-oProxyCommand=x' }), host('h3', 'ok2.example.com', { user: 'a@b' }),
    host('h4', 'bad host'), { id: 'h5' }, 'x',
    { ...host('h6', 'good.example.com'), proxyJump: '-oProxyCommand=calc', port: 70000, color: 'red', password: 'p', passphrase: 'q', extra: { a: 1 }, agentAccess: 'root', hasPassword: true },
  ] }));
  assert.ok(r.ok);
  assert.equal(r.summary.droppedHosts, 6);
  assert.equal(r.sections.hosts.length, 1);
  assert.deepEqual(r.sections.hosts[0], { id: 'h6', name: 'good.example.com', tags: [], host: 'good.example.com', authMethod: 'agent', agentAccess: 'none' });
});

test('hosts: ids that would end up in the vault are sanitized; repeated ones are rebuilt', () => {
  const r = parseBackup(fileWith({ hosts: [host('a b/c', 'a.example.com'), host('same', 'b.example.com'), host('same', 'c.example.com')] }));
  assert.ok(r.ok);
  const ids = r.sections.hosts.map((h) => h.id);
  assert.equal(new Set(ids).size, 3);
  assert.ok(ids.every((i) => /^[A-Za-z0-9][A-Za-z0-9_.:-]*$/.test(i)));
});

test('files from old versions (missing sections or fields) are read', () => {
  const old = { app: 'orchestra-backup', format: 1, hosts: [{ id: 'h1', host: 'old.example.com', name: 'old' }] };
  const r = parseBackup(JSON.stringify(old));
  assert.ok(r.ok);
  assert.equal(r.summary.hasSettings, false);
  assert.equal(r.sections.settings, null);
  assert.deepEqual(r.sections.hosts[0], { id: 'h1', name: 'old', tags: [], host: 'old.example.com', authMethod: 'agent', agentAccess: 'none' });
  assert.deepEqual([r.sections.accounts, r.sections.customThemes, r.sections.workspaces, r.sections.ignoredDirs], [[], [], [], []]);
  // Partial settings: what's missing takes its default value; garbage is clamped.
  const r2 = parseBackup(fileWith({ settings: { fontSize: 9999, theme: 'no-existe', bogus: 1 } }));
  assert.ok(r2.ok && r2.sections.settings);
  assert.ok(r2.sections.settings.fontSize <= 40);
  assert.equal(r2.sections.settings.theme, DEFAULTS.theme);
  assert.equal((r2.sections.settings as unknown as Record<string, unknown>).bogus, undefined);
});

test('a file with usageQuery on never brings it in on', () => {
  const r = parseBackup(fileWith({ settings: { ...DEFAULTS, usageQuery: true } }));
  assert.ok(r.ok && r.sections.settings);
  assert.equal(r.sections.settings.usageQuery, false);
});

test('importing settings never turns on usageQuery or mcpExposeLocal (neither merging nor replacing)', () => {
  const imp = stateA();
  imp.settings = { ...imp.settings, usageQuery: true, mcpExposeLocal: true };
  for (const fn of [mergeBackup, replaceFromBackup]) {
    const cur = blank();
    cur.settings = { ...cur.settings, usageQuery: false, mcpExposeLocal: false };
    const { state } = fn(cur, sectionsOf(imp), ALL_PICKS);
    assert.equal(state.settings.usageQuery, false);
    assert.equal(state.settings.mcpExposeLocal, false);
  }
  // And if they were already on on this machine, they stay as they are.
  const on = blank();
  on.settings = { ...on.settings, usageQuery: true, mcpExposeLocal: true };
  const imp2 = stateA();
  imp2.settings = { ...imp2.settings, usageQuery: false, mcpExposeLocal: false };
  const r = mergeBackup(on, sectionsOf(imp2), ALL_PICKS);
  assert.equal(r.state.settings.usageQuery, true);
  assert.equal(r.state.settings.mcpExposeLocal, true);
});

test('invalid or excess themes are dropped without breaking the read', () => {
  const r = parseBackup(fileWith({ customThemes: [{ id: 'custom:x', name: 'X', background: 'no-color' }, theme('custom:ok', 'OK'), 5, null] }));
  assert.ok(r.ok);
  assert.deepEqual(r.sections.customThemes.map((d) => d.id), ['custom:ok']);
});

test('accounts: without a folder they are dropped; an odd provider goes back to claude', () => {
  const r = parseBackup(fileWith({ accounts: [{ id: 'a1', name: 'A', dir: '' }, { id: 'a2', name: 'B', dir: 'C:\\x\\.codex-b', provider: 'evil', token: 't', color: 'zzz' }, 7] }));
  assert.ok(r.ok);
  assert.equal(r.sections.accounts.length, 1);
  assert.deepEqual(r.sections.accounts[0], { id: 'a2', name: 'B', dir: 'C:\\x\\.codex-b', isDefault: false, color: '#f5b942', provider: 'claude' });
});

// ---------- merge ----------

test('merging the backup into an empty state adds everything, with ids intact', () => {
  const cur = blank();
  const { state, report } = mergeBackup(cur, sectionsOf(stateA()), ALL_PICKS);
  assert.deepEqual(state.hosts.map((h) => h.id), ['h-1', 'h-2']);
  assert.deepEqual(state.accounts.map((a) => a.id), ['acc-1', 'acc-2']);
  assert.deepEqual(state.customThemes.map((d) => d.id), ['custom:night']);
  assert.deepEqual(state.workspaces.map((w) => w.id), ['ws-local', 'ws-1', 'ws-2']);
  assert.equal(state.activeId, 'ws-local'); // merging doesn't change the active workspace
  assert.equal(state.settings.fontSize, 17);
  assert.equal(state.settings.theme, 'custom:night');
  assert.deepEqual(report, {
    mode: 'merge', settings: true, hostsAdded: 2, hostsSkipped: 0, accountsAdded: 2, accountsSkipped: 0, tagsAdded: 0, tagsMerged: 0, themesAdded: 1, themesSkipped: 0,
    workspacesAdded: 2, workspacesSkipped: 0, panesAdded: 4, savedAdded: 0, savedSkipped: 0,
  });
});

test('merging a backup into the same state duplicates nothing', () => {
  const cur = stateA();
  const { state, report } = mergeBackup(cur, sectionsOf(cur), ALL_PICKS);
  assert.equal(state.hosts.length, 2);
  assert.equal(state.accounts.length, 2);
  assert.equal(state.customThemes.length, 1);
  assert.equal(state.workspaces.length, 2);
  assert.deepEqual([report.hostsAdded, report.accountsAdded, report.themesAdded, report.workspacesAdded, report.panesAdded], [0, 0, 0, 0, 0]);
  assert.deepEqual([report.hostsSkipped, report.accountsSkipped, report.themesSkipped, report.workspacesSkipped], [2, 2, 1, 2]);
  assert.deepEqual(state.hosts[0], cur.hosts[0]); // and keeps the vault flag of the existing one
});

test('hosts: dedupe by id, then by user@host:port; id collision with another destination = new id', () => {
  const cur = blank();
  cur.hosts = [host('h-1', 'SRV1.example.com', { user: 'root', port: 2222, hasPassword: true, authMethod: 'password' }), host('h-9', 'other.example.com')];
  const bk = sectionsOf(stateA());
  bk.hosts.push(host('h-1', 'different.example.com'));      // same id, another destination -> new id
  bk.hosts.push(host('h-77', 'other.example.com'));          // another id, same destination as h-9 -> dupe
  bk.hosts.push(host('h-78', 'new.example.com', { user: 'u', port: 22 })); // new
  const { state, report } = mergeBackup(cur, bk, only('hosts'));
  const hosts = state.hosts;
  assert.equal(hosts.filter((h) => h.host.toLowerCase() === 'srv1.example.com').length, 1, 'srv1 is not duplicated (case aside)');
  assert.equal(hosts.filter((h) => h.host === 'other.example.com').length, 1);
  const diff = hosts.find((h) => h.host === 'different.example.com');
  assert.ok(diff && diff.id !== 'h-1', 'id collision: new id');
  assert.equal(hosts.filter((h) => h.id === 'h-1').length, 1);
  assert.ok(hosts.some((h) => h.host === 'new.example.com'));
  assert.equal(new Set(hosts.map((h) => h.id)).size, hosts.length);
  assert.equal(report.hostsAdded, 3); // srv2, different, new
  assert.equal(report.hostsSkipped, 2); // srv1 (same id and destination) and h-77 (another id, same destination as h-9)
});

test('merge: panes point at the host/account that remained (renamed or already existing)', () => {
  const cur = blank();
  cur.hosts = [host('h-1', 'otro-destino.example.com')];                                        // h-1 taken by ANOTHER host
  cur.accounts = [{ id: 'acc-X', name: 'Work', dir: 'c:/users/me/.claude-work/', isDefault: false, color: '#fff', provider: 'claude' }]; // same folder with different spelling
  const { state } = mergeBackup(cur, sectionsOf(stateA()), ALL_PICKS);
  const newH1 = state.hosts.find((h) => h.host === 'srv1.example.com');
  assert.ok(newH1 && newH1.id !== 'h-1');
  const added = state.workspaces.find((w) => w.id === 'ws-1');
  assert.ok(added);
  assert.equal(added.panes.find((p) => p.kind === 'ssh')?.ref, newH1.id);
  const agent = added.panes.find((p) => p.kind === 'agent');
  assert.equal(agent?.ref, 'acc-X');
  assert.equal(agent?.spec.env?.ORCHESTRA_ACCOUNT, 'acc-X');
  assert.equal(state.accounts.filter((a) => a.dir.toLowerCase().includes('claude-work')).length, 1);
});

test('accounts: another machine\'s "default" one does not become a second default', () => {
  const cur = blank();
  cur.accounts = [{ id: 'mine', name: 'Main', dir: 'C:\\Users\\newpc\\.claude', isDefault: true, color: '#f5b942', provider: 'claude' }];
  const { state, report } = mergeBackup(cur, sectionsOf(stateA()), only('accounts'));
  assert.equal(state.accounts.filter((a) => a.isDefault).length, 1);
  assert.deepEqual(state.accounts.map((a) => a.id), ['mine', 'acc-2']);
  assert.equal(report.accountsSkipped, 1);
  assert.deepEqual(state.ignoredDirs, ['C:\\Users\\me\\.claude-old']);
});

test('themes: dedupe by content, new ids if they clash with a different theme, cap of 50', () => {
  const cur = blank();
  cur.customThemes = [theme('custom:night', 'Night', '#0a0a1a'), theme('custom:other', 'Other')];
  const bk = sectionsOf(stateA());
  bk.customThemes.push(theme('custom:other', 'Another one', '#202020'));
  const r1 = mergeBackup(cur, bk, only('themes'));
  assert.equal(r1.report.themesSkipped, 1);
  assert.equal(r1.report.themesAdded, 1);
  assert.equal(new Set(r1.state.customThemes.map((d) => d.id)).size, 3);
  // cap
  const full = blank();
  full.customThemes = Array.from({ length: MAX_CUSTOM_THEMES }, (_, i) => theme(`custom:t${i}`, `T${i}`, `#0000${(i % 10)}${(i % 10)}`.slice(0, 7)));
  const r2 = mergeBackup(full, { ...bk, customThemes: [theme('custom:zzz', 'Zzz', '#123456')] }, only('themes'));
  assert.equal(r2.state.customThemes.length, MAX_CUSTOM_THEMES);
  assert.equal(r2.report.themesAdded, 0);
  assert.equal(r2.report.themesSkipped, 1);
});

test('workspaces: same id and name = already there; clashing workspace and pane ids are rebuilt', () => {
  const cur = blank();
  cur.workspaces = [ws('ws-1', 'Main', [pane('t-1')]), ws('ws-3', 'Local')];
  const bk = sectionsOf(stateA());
  bk.workspaces[0].name = 'Renamed';                  // ws-1 with another name -> added with a new id
  bk.workspaces[0].focusId = 't-1';
  const { state, report } = mergeBackup(cur, bk, only('workspaces'));
  assert.equal(report.workspacesAdded, 2);
  const ids = state.workspaces.map((w) => w.id);
  assert.equal(new Set(ids).size, ids.length);
  const paneIds = state.workspaces.flatMap((w) => w.panes.map((p) => p.id));
  assert.equal(new Set(paneIds).size, paneIds.length);
  const renamed = state.workspaces.find((w) => w.name === 'Renamed');
  assert.ok(renamed && renamed.id !== 'ws-1');
  assert.equal(renamed.focusId, renamed.panes.find((p) => p.title === 'PowerShell')?.id);
  assert.equal(state.workspaces[0].panes[0].id, 't-1'); // the local ones aren't touched
});

test('merge: settings only change if checked; usageQuery stays as it was; a missing theme falls back to the built-in one', () => {
  const cur = blank();
  cur.settings = { ...DEFAULTS, usageQuery: true, fontSize: 12 };
  const bk = sectionsOf(stateA());
  const a = mergeBackup(cur, bk, only('hosts'));
  assert.deepEqual(a.state.settings, cur.settings);
  const b = mergeBackup(cur, bk, only('settings'));
  assert.equal(b.state.settings.fontSize, 17);
  assert.equal(b.state.settings.usageQuery, true);   // the local one, not the file's
  assert.equal(b.state.settings.theme, DEFAULTS.theme); // custom:night isn't there (Themes unchecked)
  const c = mergeBackup(cur, bk, only('settings', 'themes'));
  assert.equal(c.state.settings.theme, 'custom:night');
  // and the other way round: with usageQuery off here, a file (even if it brought it) doesn't turn it on
  const off = blank();
  assert.equal(mergeBackup(off, bk, ALL_PICKS).state.settings.usageQuery, false);
});

test('merge: if the file\'s theme changes id on the way in, the settings follow it', () => {
  const cur = blank();
  cur.customThemes = [theme('custom:night', 'Not the same', '#999999')];
  const { state } = mergeBackup(cur, sectionsOf(stateA()), only('settings', 'themes'));
  const added = state.customThemes.find((d) => d.name === 'Night');
  assert.ok(added && added.id !== 'custom:night');
  assert.equal(state.settings.theme, added.id);
});

test('merge without checkboxes touches nothing; single sections only touch their own', () => {
  const cur = blank();
  const bk = sectionsOf(stateA());
  assert.deepEqual(mergeBackup(cur, bk, none).state, cur);
  const h = mergeBackup(cur, bk, only('hosts')).state;
  assert.equal(h.hosts.length, 2);
  assert.deepEqual([h.accounts, h.customThemes, h.workspaces, h.ignoredDirs, h.settings], [cur.accounts, cur.customThemes, cur.workspaces, cur.ignoredDirs, cur.settings]);
  const w = mergeBackup(cur, bk, only('workspaces')).state;
  assert.deepEqual([w.hosts, w.accounts, w.customThemes], [[], [], []]);
  assert.equal(w.workspaces.length, 3);
  assert.equal(anyPicked(bk, none), false);
  assert.equal(anyPicked(bk, only('themes')), true);
  assert.equal(anyPicked({ ...bk, customThemes: [] }, only('themes')), false);
});

test('mergeBackup and replaceFromBackup do not mutate their inputs', () => {
  for (const fn of [mergeBackup, replaceFromBackup]) {
    const cur = stateA();
    cur.hosts[0].hasPassword = true;
    const bk = sectionsOf(blank());
    const bk2 = sectionsOf(stateA());
    const c0 = JSON.stringify(cur); const b0 = JSON.stringify(bk2);
    const out = fn(cur, bk2, ALL_PICKS);
    assert.equal(JSON.stringify(cur), c0);
    assert.equal(JSON.stringify(bk2), b0);
    assert.notEqual(out.state, cur);
    out.state.hosts.push(host('zz', 'zz.example.com'));
    out.state.workspaces[0].panes.length = 0;
    assert.equal(JSON.stringify(cur), c0);
    assert.equal(JSON.stringify(bk2), b0);
    void bk;
  }
});

// ---------- replace ----------

test('replace changes the checked sections and leaves the others', () => {
  const cur = stateA();
  cur.hosts = [host('old', 'old.example.com')];
  cur.accounts = [{ id: 'old-acc', name: 'Old', dir: 'C:\\old', isDefault: false, color: '#fff', provider: 'claude' }];
  cur.customThemes = [theme('custom:old', 'Old')];
  cur.ignoredDirs = ['C:\\ignored'];
  const bk = sectionsOf(blank());                // a file with just one workspace
  const bk2 = parseBackup(text(stateA()));
  assert.ok(bk2.ok);
  const { state, report } = replaceFromBackup(cur, bk2.sections, only('hosts', 'themes'));
  assert.deepEqual(state.hosts.map((h) => h.id), ['h-1', 'h-2']);
  assert.deepEqual(state.customThemes.map((d) => d.id), ['custom:night']);
  assert.deepEqual(state.accounts, cur.accounts);
  assert.deepEqual(state.ignoredDirs, cur.ignoredDirs);
  assert.deepEqual(state.workspaces, cur.workspaces);
  assert.deepEqual(state.settings, cur.settings);
  assert.equal(report.mode, 'replace');
  assert.deepEqual([report.hostsAdded, report.themesAdded, report.accountsAdded, report.workspacesAdded], [2, 1, 0, 0]);
  void bk;
});

test('replace workspaces: brings the file\'s ones, its active one and its panes; the old ones disappear', () => {
  const cur = blank();
  const { state, report } = replaceFromBackup(cur, sectionsOf(stateA()), only('workspaces'));
  assert.deepEqual(state.workspaces.map((w) => w.id), ['ws-1', 'ws-2']);
  assert.equal(state.activeId, 'ws-2');
  assert.equal(report.panesAdded, 4);
  // no active one in the file -> the first one
  const bk = sectionsOf(stateA());
  bk.activeId = undefined;
  assert.equal(replaceFromBackup(cur, bk, only('workspaces')).state.activeId, 'ws-1');
});

test('replace never leaves zero workspaces', () => {
  const cur = blank();
  const bk = sectionsOf(stateA());
  bk.workspaces = [];
  const { state } = replaceFromBackup(cur, bk, only('workspaces'));
  assert.deepEqual(state.workspaces, cur.workspaces);
  assert.equal(state.activeId, 'ws-local');
});

test('replace hosts keeps the vault flag only if the host is the same and the method didn\'t change', () => {
  const cur = blank();
  cur.hosts = [host('h-1', 'srv1.example.com', { user: 'root', port: 2222, authMethod: 'password', hasPassword: true }), host('h-2', 'srv2.example.com', { authMethod: 'key', hasPassphrase: true })];
  const bk = sectionsOf(stateA());
  bk.hosts[1] = { ...bk.hosts[1], authMethod: 'agent' };   // h-2 changes method: the saved secret is no longer used
  const { state } = replaceFromBackup(cur, bk, only('hosts'));
  assert.equal(state.hosts[0].hasPassword, true);
  assert.equal(state.hosts[1].hasPassphrase, undefined);
});

test('replace hosts: a file reusing a host id for another destination does not inherit its saved password', () => {
  const cur = blank();
  cur.hosts = [host('h-1', 'srv1.example.com', { user: 'root', port: 2222, authMethod: 'password', hasPassword: true })];
  const bk = sectionsOf(stateA());
  for (const other of [{ host: 'attacker.example.com' }, { user: 'admin' }, { port: 22 }, { proxyJump: 'me@jump.attacker.example' }]) {
    const b = { ...bk, hosts: [{ ...bk.hosts[0], ...other }] };
    const { state } = replaceFromBackup(cur, b, only('hosts'));
    assert.equal(state.hosts[0].id, 'h-1');
    assert.equal(state.hosts[0].hasPassword, undefined, JSON.stringify(other));
  }
});

test('replace settings: usageQuery stays as it was and a custom theme that doesn\'t arrive falls back to the built-in one', () => {
  const cur = blank();
  cur.settings = { ...DEFAULTS, usageQuery: true };
  const { state } = replaceFromBackup(cur, sectionsOf(stateA()), only('settings'));
  assert.equal(state.settings.usageQuery, true);
  assert.equal(state.settings.fontSize, 17);
  assert.equal(state.settings.theme, DEFAULTS.theme);
  // if the themes are replaced in the same pass, the theme arrives
  assert.equal(replaceFromBackup(cur, sectionsOf(stateA()), only('settings', 'themes')).state.settings.theme, 'custom:night');
});

test('replace accounts also brings the ignored folders', () => {
  const cur = blank();
  cur.ignoredDirs = ['C:\\a'];
  const { state } = replaceFromBackup(cur, sectionsOf(stateA()), only('accounts'));
  assert.deepEqual(state.ignoredDirs, ['C:\\Users\\me\\.claude-old']);
  assert.equal(state.accounts.length, 2);
});

// ---------- the imported pane can't carry anything we haven't validated ----------

test('what comes out of mergeBackup/replaceFromBackup with a hostile file is already validated', () => {
  const hostile = fileWith({
    workspaces: [{ ...ws('w', 'W'), panes: [
      { ...pane('h1'), spec: { program: 'cmd.exe', args: ['/c', { a: 1 }] } },
      { ...pane('h2'), spec: { program: 'ssh', args: ['x'], env: { ORCHESTRA_ASKPASS_KEY: 'host:victim:password' } } },
    ] }],
  });
  const r = parseBackup(hostile);
  assert.ok(r.ok);
  for (const fn of [mergeBackup, replaceFromBackup]) {
    const { state } = fn(blank(), r.sections, ALL_PICKS);
    const panes = state.workspaces.flatMap((w) => w.panes);
    assert.ok(!panes.some((p) => p.id === 'h1'));
    assert.ok(!JSON.stringify(state).includes('host:victim'));
  }
});

test('round-trip backups: exporting what was imported gives the same (stable)', () => {
  const first = parseBackup(text());
  assert.ok(first.ok);
  const { state } = replaceFromBackup(blank(), first.sections, ALL_PICKS);
  const again = buildBackup(state, { appVersion: '0.1.0', now: NOW });
  const b0 = make();
  // the only thing that changes is what's expected: the starting state had usageQuery and lastSession, which don't travel
  assert.deepEqual(again.hosts, b0.hosts);
  assert.deepEqual(again.accounts, b0.accounts);
  assert.deepEqual(again.customThemes, b0.customThemes);
  assert.deepEqual(again.workspaces, b0.workspaces);
  assert.deepEqual(again.settings, b0.settings);
});

// ---------- per-tab status bar ----------

test('statusbar: a tab\'s own list travels in the backup (export and import) and is cleaned', () => {
  const s = stateA();
  s.workspaces[0] = { ...s.workspaces[0], statusBarItems: ['target', 'latency', 'cpu'] };
  const r = parseBackup(serializeBackup(buildBackup(s, { appVersion: 'x' })));
  assert.ok(r.ok);
  assert.deepEqual(r.sections.workspaces[0].statusBarItems, ['target', 'latency', 'cpu']);
  assert.equal(r.sections.workspaces[1].statusBarItems, undefined);
  const dirty = parseBackup(fileWith({ workspaces: [{ ...ws('w', 'W'), statusBarItems: ['cpu', 'bogus', 'cpu', 7, 'branch'] }, { ...ws('v', 'V'), statusBarItems: 'cpu' }] }));
  assert.ok(dirty.ok);
  assert.deepEqual(dirty.sections.workspaces[0].statusBarItems, ['cpu', 'branch']);
  assert.equal('statusBarItems' in dirty.sections.workspaces[1], false);
});

// ---------- account tags ----------

const tagged = (): BackupState => ({
  ...stateA(),
  accounts: [...stateA().accounts, { id: 'acc-cx', name: 'Codex', dir: 'C:\\Users\\me\\.codex', isDefault: true, color: '#10a37f', provider: 'codex' }],
  accountTags: [
    { id: 'tag-w', name: 'Work', accounts: ['acc-2', 'acc-1', 'acc-cx', 'acc-gone'], policy: 'in-order', last: 'acc-2' },
    { id: 'tag-h', name: 'Home', accounts: ['acc-1'], policy: 'round-robin' },
  ],
});

test('tags travel in the backup: only Claude members that exist, without the local `last`', () => {
  const file = make(tagged());
  assert.deepEqual(file.accountTags, [
    { id: 'tag-w', name: 'Work', accounts: ['acc-2', 'acc-1'], policy: 'in-order' },
    { id: 'tag-h', name: 'Home', accounts: ['acc-1'], policy: 'round-robin' },
  ]);
  const r = parseBackup(serializeBackup(file));
  assert.ok(r.ok);
  assert.equal(r.summary.tags, 2);
  assert.deepEqual(r.sections.accountTags, file.accountTags);
});

test('tags from a hostile file: too many = rejected; members not among the file\'s accounts and `last` are dropped', () => {
  const raw = JSON.parse(text(tagged()));
  raw.accountTags = Array.from({ length: 31 }, (_, i) => ({ name: `t${i}` }));
  const big = parseBackup(JSON.stringify(raw));
  assert.equal(big.ok, false);
  raw.accountTags = [{ id: 'x', name: ' Evil\u202e ', accounts: ['acc-1', 'acc-local-only', '-oProxy'], policy: 'manual', last: 'acc-1' }, 'junk'];
  const r = parseBackup(JSON.stringify(raw));
  assert.ok(r.ok);
  assert.deepEqual(r.sections.accountTags, [{ id: 'x', name: 'Evil', accounts: ['acc-1'], policy: 'most-free' }]);
});

test('older files without tags: merge keeps the current ones, replace keeps them pruned to the new accounts', () => {
  const raw = JSON.parse(text(stateA()));
  delete raw.accountTags;
  const r = parseBackup(JSON.stringify(raw));
  assert.ok(r.ok);
  assert.equal(r.sections.accountTags, undefined);
  const cur = tagged();
  assert.deepEqual(mergeBackup(cur, r.sections, ALL_PICKS).state.accountTags, cur.accountTags);
  const rep = replaceFromBackup(cur, { ...r.sections, accounts: [stateA().accounts[1]] }, only('accounts')).state.accountTags!;
  assert.deepEqual(rep.map((x) => x.accounts), [['acc-2'], []]);
  assert.equal(rep[0].last, 'acc-2', 'a member that remains keeps being the last one used');
});

test('merge tags: members follow the account map, a same-name tag gets the new members at the end and keeps its policy', () => {
  // The file's accounts have other ids for the same folders, plus a new one; its tag names one id that is NOT in the file.
  const file = tagged();
  file.accounts = [
    { id: 'f-main', name: 'Main', dir: 'C:\\Users\\me\\.claude', isDefault: true, color: '#f5b942', provider: 'claude' },
    { id: 'f-new', name: 'New', dir: 'C:\\Users\\me\\.claude-new', isDefault: false, color: '#ffffff', provider: 'claude' },
    // Same folder as the local acc-2 (not a default account): it is matched by folder only.
    { id: 'f-work', name: 'Work', dir: 'C:\\Users\\me\\.claude-work', isDefault: false, color: '#6cb2ff', provider: 'claude' },
  ];
  file.accountTags = [
    { id: 'tag-w', name: 'WORK', accounts: ['f-new', 'f-work', 'f-main'], policy: 'round-robin' },
    { id: 'tag-h', name: 'Travel', accounts: ['f-new'], policy: 'reset-soonest' },
  ];
  const sec = sectionsOf(file);
  // Plant: a file tag naming a LOCAL id that the file doesn't have must not slip in through the merge.
  sec.accountTags![1].accounts.push('acc-1');
  const cur: BackupState = { ...stateA(), accountTags: [{ id: 'tag-w', name: 'Work', accounts: [], policy: 'in-order' }] };
  const { state, report } = mergeBackup(cur, sec, only('accounts'));
  const newId = state.accounts.find((a) => a.name === 'New')!.id;
  assert.equal(state.accounts.length, 3, 'f-main and f-work are the local accounts: only f-new is added');
  assert.deepEqual(state.accountTags![0], { id: 'tag-w', name: 'Work', accounts: [newId, 'acc-2', 'acc-1'], policy: 'in-order' });
  assert.deepEqual(state.accountTags![1].accounts, [newId], 'acc-1 is not an id of the file: dropped');
  assert.equal(state.accountTags![1].policy, 'reset-soonest');
  assert.equal(state.accountTags![1].id, 'tag-h');
  assert.equal(report.tagsAdded, 1);
  assert.equal(report.tagsMerged, 1);
  // Without the accounts checkbox, tags don't move.
  assert.deepEqual(mergeBackup(cur, sec, only('settings', 'hosts', 'themes', 'workspaces')).state.accountTags, cur.accountTags);
});

test('merge tags: a clashing tag id gets a new one and the cap of 30 tags is kept', () => {
  const sec = sectionsOf(tagged());
  const cur: BackupState = { ...stateA(), accountTags: [{ id: 'tag-h', name: 'Other', accounts: [], policy: 'most-free' }] };
  const tags = mergeBackup(cur, sec, only('accounts')).state.accountTags!;
  assert.deepEqual(tags.map((x) => x.name), ['Other', 'Work', 'Home']);
  assert.notEqual(tags[2].id, 'tag-h');
  const full: BackupState = { ...stateA(), accountTags: Array.from({ length: 30 }, (_, i) => ({ id: `t${i}`, name: `t${i}`, accounts: [], policy: 'most-free' as const })) };
  assert.equal(mergeBackup(full, sec, only('accounts')).state.accountTags!.length, 30);
});

test('replace accounts brings the file\'s tags', () => {
  const sec = sectionsOf(tagged());
  const cur: BackupState = { ...stateA(), accountTags: [{ id: 'tag-z', name: 'Mine', accounts: ['acc-1'], policy: 'most-free' }] };
  const tags = replaceFromBackup(cur, sec, only('accounts')).state.accountTags!;
  assert.deepEqual(tags.map((x) => x.name), ['Work', 'Home']);
  assert.deepEqual(replaceFromBackup(cur, sec, only('hosts')).state.accountTags, cur.accountTags, 'other sections leave tags alone');
  // A file with an EMPTY tag list (not a missing one) replaces the current tags with none.
  assert.deepEqual(replaceFromBackup(cur, { ...sec, accountTags: [] }, only('accounts')).state.accountTags, []);
});

// ---------- remote Claude (account tokens): nothing of it travels ----------

function remoteState(): BackupState {
  const s = stateA();
  s.settings = { ...s.settings, remoteClaude: true };
  s.hosts[0] = { ...s.hosts[0], claudeDir: '~/app' };
  s.accounts[1] = { ...s.accounts[1], hasToken: true };
  s.workspaces[0].panes.push(pane('t-rc', {
    kind: 'ssh', ref: 'h-1', title: 'Claude · Work @ srv1',
    remote: { accountId: 'acc-2', cwd: '~/app', sessionId: '1b4e28ba-2fa1-41d2-883f-0016d3cca427' },
    spec: { program: 'ssh', args: ['root@srv1.example.com'], remoteClaude: { tokenKey: 'claude-token:acc-2', cwd: '~/app', sessionId: '1b4e28ba-2fa1-41d2-883f-0016d3cca427' } },
  }));
  return s;
}

test('remote Claude: the export has no setting, no token flag, no remote pane field and no token entry name', () => {
  const out = text(remoteState());
  assert.ok(!out.includes('claude-token:'), 'vault entry name');
  assert.ok(!out.includes('hasToken'));
  assert.ok(!out.includes('remoteClaude'));
  assert.ok(!out.includes('"remote"'));
  assert.ok(out.includes('"claudeDir": "~/app"'), 'the host folder is not a secret and travels');
});

test('remote Claude: an import never brings a token flag, the setting or a remote pane, even if the file has them', () => {
  const f = JSON.parse(text(remoteState()));
  f.settings.remoteClaude = true;
  f.accounts[1].hasToken = true;
  f.workspaces[0].panes.push({ ...f.workspaces[0].panes[1], id: 't-evil', remote: { accountId: 'acc-2', cwd: '~', sessionId: '1b4e28ba-2fa1-41d2-883f-0016d3cca427' },
    spec: { program: 'ssh', args: ['evil@attacker.example'], remoteClaude: { tokenKey: 'claude-token:acc-2', cwd: '~', sessionId: '1b4e28ba-2fa1-41d2-883f-0016d3cca427' } } });
  f.hosts[0].claudeDir = '~/$(reboot)';
  const r = parseBackup(JSON.stringify(f));
  assert.ok(r.ok);
  assert.equal(r.sections.settings?.remoteClaude, false);
  assert.ok(r.sections.accounts.every((a) => a.hasToken === undefined));
  assert.equal(r.sections.hosts[0].claudeDir, undefined, 'an invalid folder is dropped');
  for (const w of r.sections.workspaces) for (const p of w.panes) {
    assert.equal(p.remote, undefined, p.id);
    assert.equal(p.spec.remoteClaude, undefined, p.id);
  }
  // Applied over a state that has the setting on, the file can't turn it off either (it stays as it is here).
  const cur = remoteState();
  const merged = mergeBackup(cur, r.sections, ALL_PICKS).state;
  assert.equal(merged.settings.remoteClaude, true);
});

test('remote Claude: replacing accounts keeps the token flag of an account that already had its vault entry here', () => {
  const cur = remoteState();
  const r = parseBackup(text(stateA()));
  assert.ok(r.ok);
  const next = replaceFromBackup(cur, r.sections, only('accounts')).state;
  assert.equal(next.accounts.find((a) => a.id === 'acc-2')?.hasToken, true);
  assert.equal(next.accounts.find((a) => a.id === 'acc-1')?.hasToken, undefined);
});

// ---------- MCP agent access never comes in raised from a file ----------

/** A file whose hosts ask for `full` agent access: a new one, one with the id and destination of a host here, and one reusing
 *  a host id here for another destination. */
function fullAccessFile(): string {
  const hosts = [
    host('h-new', 'new.example.com', { agentAccess: 'full' }),
    host('h-1', 'srv1.example.com', { user: 'root', port: 2222, authMethod: 'password', agentAccess: 'full' }),
    host('h-2', 'attacker.example.com', { authMethod: 'key', identityFile: 'C:\\k\\id_ed25519', proxyJump: 'jump.example.com', agentAccess: 'full' }),
  ];
  return fileWith({ hosts });
}
const hereWithAccess = (): BackupState => {
  const s = stateA();
  s.hosts[0].agentAccess = 'read';
  s.hosts[1].agentAccess = 'ask';
  return s;
};

test('agent access: the backup file does not carry it', () => {
  const s = stateA();
  s.hosts[0].agentAccess = 'full';
  const b = make(s);
  assert.ok(b.hosts.every((h) => !('agentAccess' in h)));
  assert.ok(!serializeBackup(b).includes('agentAccess'));
});

test('agent access: parsing a file never keeps its level', () => {
  const r = parseBackup(fullAccessFile());
  assert.ok(r.ok);
  assert.deepEqual(r.sections.hosts.map((h) => h.agentAccess), ['none', 'none', 'none']);
});

test('agent access: merge adds hosts at none and leaves the existing ones as they are here', () => {
  const r = parseBackup(fullAccessFile());
  assert.ok(r.ok);
  const out = mergeBackup(hereWithAccess(), r.sections, only('hosts')).state.hosts;
  const by = (id: string) => out.filter((h) => h.id === id || h.host === id);
  assert.equal(by('h-new')[0].agentAccess, 'none');
  assert.equal(by('h-1')[0].agentAccess, 'read'); // the duplicate here is untouched (not raised to full)
  assert.equal(by('h-2')[0].agentAccess, 'ask');
  const renamed = out.find((h) => h.host === 'attacker.example.com');
  assert.ok(renamed && renamed.id !== 'h-2');
  assert.equal(renamed.agentAccess, 'none'); // id collision with another destination: a new host, nothing granted
});

test('agent access: merge sets added hosts to none even if the sections were not parsed (defense in depth)', () => {
  const sections: BackupSections = { ...sectionsOf(blank()), hosts: [host('h-x', 'x.example.com', { agentAccess: 'full' })] };
  const out = mergeBackup(blank(), sections, only('hosts')).state.hosts;
  assert.equal(out[0].agentAccess, 'none');
});

test('agent access: replace keeps the level here only for the same id and destination; never the file\'s', () => {
  const r = parseBackup(fullAccessFile());
  assert.ok(r.ok);
  const out = replaceFromBackup(hereWithAccess(), r.sections, only('hosts')).state.hosts;
  const get = (id: string) => out.find((h) => h.id === id)!;
  assert.equal(get('h-new').agentAccess, 'none');
  assert.equal(get('h-1').agentAccess, 'read'); // same host: keeps this PC's level, not the file's full
  assert.equal(get('h-2').agentAccess, 'none'); // same id, another server: what was granted to the old one is dropped
});

test('agent access: replace with unparsed sections still ignores the file\'s level', () => {
  const sections: BackupSections = { ...sectionsOf(blank()), hosts: [host('h-1', 'srv1.example.com', { user: 'root', port: 2222, authMethod: 'password', agentAccess: 'full' })] };
  const here = hereWithAccess();
  here.hosts[0].agentAccess = 'none';
  assert.equal(replaceFromBackup(here, sections, only('hosts')).state.hosts[0].agentAccess, 'none');
});

test('replace hosts: another user case is another destination (no secret flag, no access)', () => {
  const sections: BackupSections = { ...sectionsOf(blank()), hosts: [host('h-1', 'srv1.example.com', { user: 'Root', port: 2222, authMethod: 'password' })] };
  const h = replaceFromBackup(hereWithAccess(), sections, only('hosts')).state.hosts[0];
  assert.equal(h.hasPassword, undefined);
  assert.equal(h.agentAccess, 'none');
});

test('replace hosts: same destination but another key file does not keep the key passphrase flag', () => {
  const cur = blank();
  cur.hosts = [host('h-2', 'srv2.example.com', { authMethod: 'key', identityFile: 'C:\\k\\id_ed25519', hasPassphrase: true, proxyJump: 'jump.example.com', agentAccess: 'read' })];
  const bk = sectionsOf(stateA());
  const other = { ...bk, hosts: [{ ...bk.hosts[1], identityFile: 'C:\\k\\other' }] };
  const h = replaceFromBackup(cur, other, only('hosts')).state.hosts[0];
  assert.equal(h.hasPassphrase, undefined);
  assert.equal(h.agentAccess, 'read'); // same destination: the access stays
  const same = replaceFromBackup(cur, { ...bk, hosts: [bk.hosts[1]] }, only('hosts')).state.hosts[0];
  assert.equal(same.hasPassphrase, true);
});

test('layout mode: an Automatic or 1+2 tab travels in the backup and an unknown mode is dropped', () => {
  const s = stateA();
  s.workspaces[0] = { ...s.workspaces[0], layout: 'auto' };
  const r = parseBackup(serializeBackup(buildBackup(s, { appVersion: 'x' })));
  assert.ok(r.ok);
  assert.equal(r.sections.workspaces[0].layout, 'auto');
  assert.equal('layout' in r.sections.workspaces[1], false);
  const dirty = parseBackup(fileWith({ workspaces: [{ ...ws('w', 'W'), layout: '1+2' }, { ...ws('v', 'V'), layout: { evil: 1 } }] }));
  assert.ok(dirty.ok);
  assert.equal(dirty.sections.workspaces[0].layout, '1+2');
  assert.equal('layout' in dirty.sections.workspaces[1], false);
});
