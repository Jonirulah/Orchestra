// Saved tabs that keep their conversations and remote panes, the closed-tabs list, autosave and the "already open" rule.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  autosaveInto, convKeys, duplicateWorkspace, fromSaved, keptSessions, normalizeClosed, normalizeSaved, openConflicts, paneFromSaved,
  plainSaved, pushClosed, toSaved, wholeTabOpenIn, SAVED_LIMITS,
} from './savedws.ts';
import type { ClosedTab, SavedWorkspace } from './savedws.ts';
import { buildBackup, parseBackup, serializeBackup } from './backup.ts';
import type { BackupState } from './backup.ts';
import { DEFAULTS } from './settings.ts';
import type { Pane, Workspace } from './model.ts';

const LOCAL = '0123abcd-0123-4567-89ab-0123456789ab';
const REMOTE = '1b4e28ba-2fa1-41d2-883f-0016d3cca427';
const DEST = '["agent","srv.example.com","me",null,""]';

function tab(): Workspace {
  const panes: Pane[] = [
    { id: 't-claude', col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'agent', icon: 'bot', title: 'Claude · Main', ref: 'acc-main',
      spec: { program: 'powershell.exe', args: ['-NoLogo', '-NoExit', '-Command', `& claude --resume ${LOCAL}`], cwd: 'E:\\proj' },
      lastSession: { id: LOCAL, dir: 'C:\\Users\\me\\.claude' }, tagId: 'tag-work', si: 'debate' },
    { id: 't-remote', col: 1, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'ssh', icon: 'bot', title: 'Claude · Main @ srv', ref: 'h-srv',
      spec: { program: 'ssh', args: ['me@srv.example.com'], remoteClaude: { tokenKey: 'claude-token:acc-main', cwd: '~/app', sessionId: REMOTE } },
      remote: { accountId: 'acc-main', cwd: '~/app', sessionId: REMOTE, tmux: 'orch-abcd1234', liveAccountId: 'acc-other', args: ['--model=opus'], name: 'api' },
      tagId: 'tag-work' },
  ];
  return { id: 'ws-1', name: 'Work', cols: [0.5, 0.5], rows: [1], panes };
}
const dest = (id: string) => (id === 'h-srv' ? DEST : undefined);

test('save with conversations: local session id, the remote pane whole (minus the reported account) and its host destination', () => {
  const sw = toSaved(tab(), { name: 'Work', sessions: true, dest });
  const [local, remote] = sw.panes;
  assert.equal(local.session, LOCAL);
  assert.equal(local.tagId, 'tag-work');
  assert.equal(local.si, 'debate');
  assert.ok(!('lastSession' in local), 'the account folder of this computer is not saved');
  assert.deepEqual(remote.remote, { accountId: 'acc-main', cwd: '~/app', sessionId: REMOTE, tmux: 'orch-abcd1234', args: ['--model=opus'], name: 'api', dest: DEST });
  assert.equal(remote.spec.remoteClaude, undefined, 'the spawn part (token entry name) is rebuilt at launch, never saved');
  assert.ok(!JSON.stringify(sw).includes('claude-token:'));
});

test('a conversation the user ended is not saved; Duplicate keeps no conversation but keeps the remote pane', () => {
  const ws = tab();
  ws.panes[0].lastSession = { id: LOCAL, dir: 'x', ended: true };
  assert.equal(toSaved(ws, { name: 'W', sessions: true }).panes[0].session, undefined);
  const d = duplicateWorkspace(tab(), 'Copy');
  assert.equal(d.panes[0].lastSession, undefined);
  assert.equal(d.panes[1].remote?.accountId, 'acc-main', 'the remote pane survives a Duplicate (the store gives it a new conversation)');
  assert.deepEqual(d.panes[1].remote?.args, ['--model=opus']);
  assert.equal(d.panes[1].remote?.tmux, 'orch-abcd1234', 'still kept alive (the store gives it a new tmux name)');
});

test('opening: new pane ids, the saved destination and conversation stay out of the live pane', () => {
  const sw = toSaved(tab(), { name: 'Work', sessions: true, dest });
  const ws = fromSaved(sw);
  assert.notEqual(ws.panes[0].id, 't-claude');
  assert.equal(ws.panes[1].remote?.sessionId, REMOTE);
  assert.ok(!('dest' in (ws.panes[1].remote ?? {})));
  assert.ok(!('session' in ws.panes[0]));
  const p = paneFromSaved(sw.panes[1]);
  assert.equal(p.remote?.tmux, 'orch-abcd1234');
});

test('state.json keeps everything (full); a FILE never brings remote panes, conversations, tags or levels', () => {
  const raw = JSON.parse(JSON.stringify([toSaved(tab(), { name: 'Work', sessions: true, dest })]));
  const full = normalizeSaved(raw, { full: true });
  assert.equal(full[0].panes[0].session, LOCAL);
  assert.equal(full[0].panes[1].remote?.dest, DEST);
  assert.equal(full[0].panes[1].tagId, 'tag-work');
  const plain = normalizeSaved(raw); // what parseBackup and buildBackup use for a plain file
  assert.equal(plain[0].panes[0].session, undefined);
  assert.equal(plain[0].panes[1].remote, undefined);
  assert.equal(plain[0].panes[1].tagId, undefined);
  assert.equal(plain[0].panes[0].si, undefined);
  assert.equal(plain[0].panes[1].kind, 'ssh', 'the pane stays, as a plain SSH pane of its host');
  assert.deepEqual(plainSaved(full)[0].panes.map((p) => Object.keys(p).some((k) => ['remote', 'session', 'tagId', 'si'].includes(k))), [false, false]);
});

test('full read still validates: a bad remote, session or tag is dropped, never taken as is', () => {
  const raw = [toSaved(tab(), { name: 'Work', sessions: true, dest })] as unknown as Record<string, unknown>[];
  const panes = (raw[0] as { panes: Record<string, unknown>[] }).panes;
  panes[0].session = '../../etc';
  panes[0].tagId = '-x y';
  panes[1].remote = { accountId: 'acc-main', cwd: '~/$(reboot)', sessionId: REMOTE };
  const [sw] = normalizeSaved(JSON.parse(JSON.stringify(raw)), { full: true });
  assert.equal(sw.panes[0].session, undefined);
  assert.equal(sw.panes[0].tagId, undefined);
  assert.equal(sw.panes[1].remote, undefined);
});

test('the plain backup never carries the remote panes or conversations of saved tabs, and a plain file cannot bring them in', () => {
  const state: BackupState = {
    settings: { ...DEFAULTS }, hosts: [], accounts: [], customThemes: [], workspaces: [{ ...tab(), panes: [] }], activeId: 'ws-1', ignoredDirs: [],
    savedWorkspaces: [toSaved(tab(), { name: 'Work', sessions: true, dest })],
  };
  const out = serializeBackup(buildBackup(state, { appVersion: 't' }));
  assert.ok(!out.includes(REMOTE) && !out.includes(LOCAL), 'no conversation id');
  assert.ok(!out.includes('"remote"') && !out.includes('orch-abcd1234') && !out.includes(DEST));
  // A hand-made plain file that has them: parsed without them.
  const f = JSON.parse(out);
  f.savedWorkspaces[0].panes[1].remote = { accountId: 'acc-main', cwd: '~', sessionId: REMOTE, tmux: 'orch-abcd1234' };
  f.savedWorkspaces[0].panes[0].session = LOCAL;
  const r = parseBackup(JSON.stringify(f));
  assert.ok(r.ok);
  assert.equal(r.sections.savedWorkspaces?.[0].panes[1].remote, undefined);
  assert.equal(r.sections.savedWorkspaces?.[0].panes[0].session, undefined);
});

test('closed tabs: newest first, capped; the evicted ones are returned with their kept-alive sessions; empty tabs are not kept', () => {
  let list: ClosedTab[] = [];
  const evicted: ClosedTab[] = [];
  for (let i = 0; i < SAVED_LIMITS.closed + 2; i++) {
    const c: ClosedTab = { ...toSaved(tab(), { name: `T${i}`, sessions: true }), closedAt: i + 1 };
    const r = pushClosed(list, c);
    list = r.list;
    evicted.push(...r.evicted);
  }
  assert.equal(list.length, SAVED_LIMITS.closed);
  assert.equal(list[0].name, `T${SAVED_LIMITS.closed + 1}`);
  assert.deepEqual(evicted.map((c) => c.name), ['T0', 'T1']);
  assert.deepEqual(keptSessions(evicted), ['Claude · Main @ srv (orch-abcd1234)', 'Claude · Main @ srv (orch-abcd1234)']);
  const empty = pushClosed(list, { ...toSaved({ ...tab(), panes: [] }, { name: 'E' }), closedAt: 99 });
  assert.equal(empty.list.length, list.length);
  // Read back: same order, the link only in a full read.
  const raw = JSON.parse(JSON.stringify(list.map((c, i) => (i === 0 ? { ...c, savedId: 'sw-1' } : c))));
  assert.equal(normalizeClosed(raw, { full: true })[0].savedId, 'sw-1');
  assert.equal(normalizeClosed(raw)[0].savedId, undefined);
  assert.equal(normalizeClosed(raw)[0].panes[1].remote, undefined);
});

test('autosave: rewrites the linked entry only when it changed, keeps its id and name, never blanks it', () => {
  const sw: SavedWorkspace = { ...toSaved(tab(), { name: 'Work', sessions: true }), id: 'sw-1', savedAt: 1 };
  const list = [sw];
  const same = autosaveInto(list, 'sw-1', { ...toSaved(tab(), { name: 'Other', sessions: true }), savedAt: 99 });
  assert.equal(same, list, 'nothing changed: the same list (nothing to write)');
  const moved = tab();
  moved.cols = [0.3, 0.7];
  const next = autosaveInto(list, 'sw-1', toSaved(moved, { name: 'Renamed', sessions: true }));
  assert.notEqual(next, list);
  assert.equal(next[0].id, 'sw-1');
  assert.equal(next[0].name, 'Work');
  assert.deepEqual(next[0].cols, [0.3, 0.7]);
  const blank = autosaveInto(list, 'sw-1', toSaved({ ...tab(), panes: [] }, { name: 'Work' }));
  assert.equal(blank, list, 'a tab closed down to no panes never blanks its saved tab');
  assert.equal(autosaveInto(list, 'sw-gone', toSaved(moved, { name: 'x' })), list, 'a deleted entry is not recreated');
});

test('already open: by local conversation, by remote conversation or kept-alive session on the same destination', () => {
  assert.deepEqual(convKeys({ kind: 'agent', ref: 'acc', session: LOCAL }), [`l|acc|${LOCAL}`]);
  assert.deepEqual(convKeys({ kind: 'ssh', dest: DEST, remoteSession: REMOTE, tmux: 'orch-abcd1234' }), [`r|${DEST}|${REMOTE}`, `t|${DEST}|orch-abcd1234`]);
  assert.deepEqual(convKeys({ kind: 'ssh', remoteSession: REMOTE }), [], 'no destination, no key');
  assert.deepEqual(convKeys({ kind: 'shell' }), []);
  const open = [
    { paneId: 'p1', wsId: 'w1', kind: 'agent' as const, ref: 'acc', session: LOCAL },
    { paneId: 'p2', wsId: 'w1', kind: 'ssh' as const, dest: DEST, remoteSession: 'aaaaaaaa-2fa1-41d2-883f-0016d3cca427', tmux: 'orch-abcd1234' },
  ];
  const want = [
    { kind: 'agent' as const, ref: 'acc', session: LOCAL },
    { kind: 'ssh' as const, dest: DEST, remoteSession: REMOTE, tmux: 'orch-abcd1234' }, // another conversation, same tmux: conflict
    { kind: 'ssh' as const, dest: '["agent","other",null,null,""]', remoteSession: REMOTE }, // another server: no conflict
    { kind: 'agent' as const, ref: 'acc2', session: LOCAL }, // same id, another account: no conflict
  ];
  const c = openConflicts(want, open);
  assert.deepEqual([...c.keys()], [0, 1]);
  assert.equal(wholeTabOpenIn(want.length, c), null, 'not every pane is open');
  assert.equal(wholeTabOpenIn(2, c), 'w1', 'every pane open in one tab: go there');
  assert.equal(wholeTabOpenIn(2, new Map([[0, { wsId: 'w1' }], [1, { wsId: 'w2' }]])), null, 'split across tabs: a new tab with them held');
  assert.equal(wholeTabOpenIn(0, new Map()), null);
});
