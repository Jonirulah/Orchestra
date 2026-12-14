import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { barPeak, groupScope, keptMateIdle, keptShouldCheck, keptSubmit, keptTitle, keptWaitMore, keptWatchFresh, panesToMove, remoteBusy, remoteIdle, rotateScope, sameTurn, SETTLE_MS, scopeAllows, sharedAccount, titleGlyphState } from './remoterotate.ts';
import type { Pane } from './model.ts';

const SID = '1b4e28ba-2fa1-41d2-883f-0016d3cca427';

const rc = (id: string, ref: string, extra: Partial<Pane> = {}): Pane => ({
  id, col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'ssh', icon: 'bot', title: id, ref,
  spec: { program: 'ssh', args: [] }, remote: { accountId: 'acc-a', cwd: '~', sessionId: SID }, ...extra,
});

test('panesToMove: only the pane, unless its host shares one account; then every remote Claude pane of that host', () => {
  const p1 = rc('p1', 'h1');
  const p2 = rc('p2', 'h1');
  const shell = { ...rc('s', 'h1'), remote: undefined, icon: 'server' };
  const other = rc('p3', 'h2');
  const local: Pane = { ...rc('l', 'acc-a'), kind: 'agent', remote: undefined };
  const all = [shell, p2, other, p1, local];
  assert.deepEqual(panesToMove(all, p1, false).map((p) => p.id), ['p1']);
  assert.deepEqual(panesToMove(all, p1, true).map((p) => p.id), ['p1', 'p2'], 'the pane first, never a shell, another host or a local pane');
});

test('sharedAccount: the first open remote Claude pane of the host whose account can launch, with its tag', () => {
  const a = rc('p1', 'h1', { remote: { accountId: 'gone', cwd: '~', sessionId: SID } });
  const b = rc('p2', 'h1', { remote: { accountId: 'acc-b', cwd: '~', sessionId: SID }, tagId: 'tag-1' });
  const c = rc('p3', 'h2', { remote: { accountId: 'acc-c', cwd: '~', sessionId: SID } });
  const ok = (id: string) => id !== 'gone';
  assert.deepEqual(sharedAccount([a, b, c], 'h1', ok), { accountId: 'acc-b', tagId: 'tag-1' });
  assert.deepEqual(sharedAccount([c], 'h2', ok), { accountId: 'acc-c' });
  assert.equal(sharedAccount([a, c], 'h1', ok), undefined, 'an account that can no longer launch is not shared');
  assert.equal(sharedAccount([c], 'h1', ok), undefined);
});

test('remoteBusy: working, waiting, output still flowing or a draft', () => {
  const quiet = SETTLE_MS + 1;
  assert.equal(remoteBusy({ quietMs: quiet, draft: false }), false);
  assert.equal(remoteBusy({ status: 'idle', quietMs: quiet, draft: false }), false);
  assert.equal(remoteBusy({ status: 'busy', quietMs: quiet, draft: false }), true);
  assert.equal(remoteBusy({ status: 'waiting', quietMs: quiet, draft: false }), true);
  assert.equal(remoteBusy({ quietMs: SETTLE_MS - 1, draft: false }), true);
  assert.equal(remoteBusy({ quietMs: quiet, draft: true }), true);
});

test('remoteIdle: only when the host REPORTS Claude idle and the output has settled (silence alone is not idle)', () => {
  const quiet = SETTLE_MS;
  assert.equal(remoteIdle('idle', quiet), true);
  assert.equal(remoteIdle(undefined, 60_000), false, 'no status from the host: a stalled network looks quiet');
  assert.equal(remoteIdle('running', 60_000), false, 'status line only, no program status');
  assert.equal(remoteIdle('busy', 60_000), false);
  assert.equal(remoteIdle('waiting', 60_000), false);
  assert.equal(remoteIdle('idle', quiet - 1), false, 'output still flowing');
});

test('rotateScope: the pane tag, else the host default (tag inside it, one account never rotates), else the policy', () => {
  assert.deepEqual(rotateScope('t1', { account: 'acc-a' }), { kind: 'tag', tagId: 't1' }, 'the pane tag wins');
  assert.deepEqual(rotateScope(undefined, { tag: 't2' }), { kind: 'tag', tagId: 't2' });
  assert.deepEqual(rotateScope(undefined, { account: 'acc-a' }), { kind: 'pinned' });
  assert.deepEqual(rotateScope(undefined, undefined), { kind: 'policy' });
});

// ---------- settings and hosts: what never travels ----------

import { DEFAULTS, parseImport, clampSettings } from './settings.ts';
import { ALL_PICKS, buildBackup, mergeBackup, parseBackup, replaceFromBackup } from './backup.ts';
import type { BackupState } from './backup.ts';
import { emptyHost, exportHosts, normalizeHost } from './model.ts';
import type { Host } from './model.ts';

const bstate = (over: Partial<BackupState> = {}): BackupState => ({
  settings: { ...DEFAULTS }, hosts: [], accounts: [], sshOnlyAccounts: [], accountTags: [],
  customThemes: [], workspaces: [{ id: 'ws-1', name: 'Main', cols: [1], rows: [1], panes: [] }], activeId: 'ws-1', ignoredDirs: [], ...over,
});

test('remote rotation is off by default, never imported from a pasted JSON or a backup, never exported', () => {
  assert.equal(DEFAULTS.autoRotateRemote, false);
  assert.equal(clampSettings({}).autoRotateRemote, false);
  assert.equal(clampSettings({ autoRotateRemote: 'yes' }).autoRotateRemote, false);
  const r = parseImport(JSON.stringify({ autoRotateRemote: true, fontSize: 15 }), { ...DEFAULTS });
  assert.ok(r.ok && r.settings.autoRotateRemote === false && r.ignored.includes('autoRotateRemote'));
  // On here: a pasted JSON that brings it off does not turn it off either.
  const r2 = parseImport(JSON.stringify({ autoRotateRemote: false, fontSize: 15 }), { ...DEFAULTS, autoRotateRemote: true });
  assert.ok(r2.ok && r2.settings.autoRotateRemote === true);
  const file = buildBackup(bstate({ settings: { ...DEFAULTS, autoRotateRemote: true } }), { appVersion: 'x' });
  assert.ok(!('autoRotateRemote' in file.settings), 'not exported');
  const parsed = parseBackup(JSON.stringify({ ...file, settings: { ...file.settings, autoRotateRemote: true } }));
  assert.ok(parsed.ok);
  if (!parsed.ok) return;
  assert.equal(mergeBackup(bstate(), parsed.sections, ALL_PICKS).state.settings.autoRotateRemote, false);
  assert.equal(replaceFromBackup(bstate(), parsed.sections, ALL_PICKS).state.settings.autoRotateRemote, false);
});

test('claudeShared: only `true` is kept, and it never travels (backup or Export hosts)', () => {
  const h = (extra: Record<string, unknown>): Host => normalizeHost({ ...emptyHost(), id: 'h1', host: 'srv', ...extra } as Host);
  assert.equal(h({ claudeShared: true }).claudeShared, true);
  for (const bad of ['true', 1, false, {}]) assert.equal('claudeShared' in h({ claudeShared: bad }), false, String(bad));
  const shared = h({ claudeShared: true });
  assert.ok(!JSON.stringify(JSON.parse(exportHosts([shared]))).includes('claudeShared'), 'Export hosts never writes it');
  const file = buildBackup(bstate({ hosts: [shared] }), { appVersion: 'x' });
  assert.equal('claudeShared' in file.hosts[0], false, 'not exported');
  const parsed = parseBackup(JSON.stringify({ ...file, hosts: [{ ...file.hosts[0], claudeShared: true }] }));
  assert.ok(parsed.ok);
  if (!parsed.ok) return;
  assert.equal(parsed.sections.hosts[0].claudeShared, undefined, 'a hand-edited file cannot turn it on');
});

import { moveStep } from './remoterotate.ts';

test('moveStep: only a mounted, running pane is relaunched; a kept-alive one otherwise has its session ended', () => {
  assert.equal(moveStep({ mounted: true, running: true, kept: false }), 'relaunch');
  assert.equal(moveStep({ mounted: true, running: true, kept: true }), 'relaunch');
  assert.equal(moveStep({ mounted: true, running: false, kept: false }), 'account', 'an exited pane is not brought back');
  assert.equal(moveStep({ mounted: false, running: false, kept: false }), 'account');
  assert.equal(moveStep({ mounted: true, running: false, kept: true }), 'end', 'a dropped kept-alive pane: its session holds the old token');
  assert.equal(moveStep({ mounted: false, running: true, kept: true }), 'end');
});

// ---------- F1.5b: kept-alive (tmux) panes ----------

test('the title glyph: spinning = working, ✳ = idle, anything else = unknown (never idle)', () => {
  for (const g of ['◐', '◑', '◒', '◓']) assert.equal(titleGlyphState(`${g} Fix the login`), 'working');
  assert.equal(titleGlyphState('✳ Fix the login'), 'idle');
  assert.equal(titleGlyphState('  ✳ x'), 'idle');
  for (const t of ['Fix the login', 'Claude Code', 'dev@srv: ~', '', undefined, '✻ x', '· x']) assert.equal(titleGlyphState(t), null, String(t));
});

test('a kept-alive pane looks for the notice only after prompt → working → idle and a newer status line at 99 %', () => {
  let w = keptWatchFresh();
  const ok = { peak: 99, glyph: 'idle' as const, quietMs: SETTLE_MS, draft: false };
  assert.equal(keptShouldCheck(w, { ...ok, barAt: 10 }), false, 'nothing armed');
  // Titles before the Enter count for nothing (a reattach shows ✳ and a replay may spin).
  w = keptTitle(w, 'working', 1);
  w = keptTitle(w, 'idle', 2);
  assert.deepEqual(w, keptWatchFresh(), 'nothing recorded before the Enter');
  assert.equal(keptShouldCheck(w, { ...ok, barAt: 10 }), false);
  w = keptSubmit(100);
  w = keptTitle(w, 'idle', 101);
  assert.equal(w.endedAt, null, 'idle before any work is not the end of the turn');
  w = keptTitle(w, 'working', 102);
  w = keptTitle(w, null, 103);
  assert.equal(w.endedAt, null, 'an unknown title is never idle');
  w = keptTitle(w, 'idle', 110);
  assert.equal(w.endedAt, 110);
  assert.equal(keptShouldCheck(w, { ...ok, barAt: 110 }), true);
  assert.equal(keptShouldCheck(w, { ...ok, barAt: 105 }), true, 'a status line of this turn, before the title went idle');
  assert.equal(keptShouldCheck(w, { ...ok, barAt: 101 }), false, 'a status line from before Claude worked (the previous turn\'s numbers)');
  assert.equal(w.workingAt, 102, 'the first spin after the prompt');
  // Waiting only helps when the title is idle and nothing is typed but the output is still flowing.
  assert.equal(keptWaitMore(w, { glyph: 'idle', quietMs: 0, draft: false }), true);
  assert.equal(keptWaitMore(w, { glyph: 'idle', quietMs: SETTLE_MS, draft: false }), false);
  assert.equal(keptWaitMore(w, { glyph: 'working', quietMs: 0, draft: false }), false);
  assert.equal(keptWaitMore(w, { glyph: 'idle', quietMs: 0, draft: true }), false);
  assert.equal(keptShouldCheck(w, { ...ok, barAt: 120, peak: 98.9 }), false, 'below the threshold');
  assert.equal(keptShouldCheck(w, { ...ok, barAt: 120, peak: null }), false, 'no rate limits in the status line');
  assert.equal(keptShouldCheck(w, { ...ok, barAt: 120, glyph: 'working' }), false, 'working again');
  assert.equal(keptShouldCheck(w, { ...ok, barAt: 120, glyph: null }), false, 'title unknown');
  assert.equal(keptShouldCheck(w, { ...ok, barAt: 120, quietMs: SETTLE_MS - 1 }), false, 'output still flowing');
  assert.equal(keptShouldCheck(w, { ...ok, barAt: 120, draft: true }), false, 'unsent text');
  // Working again after the end: a new turn (the end is forgotten until it stops again).
  const again = keptTitle(w, 'working', 130);
  assert.equal(again.endedAt, null);
  assert.equal(keptShouldCheck(again, { ...ok, barAt: 140 }), false);
});

test('barPeak takes the highest window the status line reports', () => {
  assert.equal(barPeak({ fiveHour: { used: 40 }, sevenDay: { used: 99.5 } }), 99.5);
  assert.equal(barPeak({ fiveHour: { used: 100 }, sevenDay: null }), 100);
  assert.equal(barPeak({ fiveHour: null, sevenDay: null }), null);
  assert.equal(barPeak({ fiveHour: { used: Number.NaN }, sevenDay: null }), null);
});

test('a kept-alive host-mate is relaunched by a rotation only when attached, running and idle', () => {
  const ok = { sleeping: false, running: true, glyph: 'idle' as const, quietMs: SETTLE_MS };
  assert.equal(keptMateIdle(ok), true);
  assert.equal(keptMateIdle({ ...ok, sleeping: true }), false, 'detached: its Claude may be working unseen');
  assert.equal(keptMateIdle({ ...ok, running: false }), false, 'not running: the switch would end its session');
  assert.equal(keptMateIdle({ ...ok, glyph: 'working' }), false);
  assert.equal(keptMateIdle({ ...ok, glyph: null }), false);
  assert.equal(keptMateIdle({ ...ok, quietMs: 0 }), false);
});

// ---------- consent checked again after the tmux capture (audit P-05) ----------

test('a kept-alive pane checks that it may still rotate once the screen capture returns, before acting on it', () => {
  const src = readFileSync(new URL('./store.svelte.ts', import.meta.url), 'utf8');
  const fn = src.slice(src.indexOf('private async keptLimitCheck('), src.indexOf('private remoteRotatable('));
  const cap = fn.indexOf('await be.remoteTmuxCapture(');
  const again = fn.indexOf('if (!this.keptRotatable(pane)) return;', cap);
  const act = fn.indexOf('await this.onRemoteLimitNotice(');
  assert.ok(cap > 0 && act > 0, 'capture and act found');
  assert.ok(again > cap && again < act, 'rechecked between the capture and the switch');
  // Nothing else is awaited between that check and the switch decision.
  assert.ok(!fn.slice(again, act).includes('await '), fn.slice(again, act));
});

test('groupScope: the accounts every pane of a shared host allows (D2); refused when pinned, a tag is gone or none is in all', () => {
  const tags: Record<string, string[]> = { t1: ['a', 'b', 'c'], t2: ['b', 'c', 'd'], t3: ['x'], empty: [] };
  const of = (id: string) => tags[id];
  // One tagged pane: its tag.
  assert.deepEqual(groupScope(['t1'], undefined, of), { ok: true, allowed: ['a', 'b', 'c'] });
  // Overlapping tags: only what both allow; an untagged mate on an automatic host adds no limit.
  assert.deepEqual(groupScope(['t1', 't2', undefined], undefined, of), { ok: true, allowed: ['b', 'c'] });
  // Disjoint tags: refused, never one pane's tag for everybody.
  assert.deepEqual(groupScope(['t1', 't3'], undefined, of), { ok: false, why: 'disjoint' });
  assert.deepEqual(groupScope(['empty'], undefined, of), { ok: false, why: 'disjoint' });
  // An untagged mate follows the host default: a tag there limits it too; one account there pins the whole group.
  assert.deepEqual(groupScope(['t1', undefined], { tag: 't2' }, of), { ok: true, allowed: ['b', 'c'] });
  assert.deepEqual(groupScope(['t1', undefined], { account: 'a' }, of), { ok: false, why: 'pinned' });
  assert.deepEqual(groupScope(['t1', 'gone'], undefined, of), { ok: false, why: 'noTag' });
  // No tag anywhere: the account policy, any account.
  assert.deepEqual(groupScope([undefined, undefined], undefined, of), { ok: true, allowed: null });
  assert.equal(scopeAllows(groupScope(['t1', 't2'], undefined, of), 'a'), false, 'a is outside t2: the t2 pane may not go there');
  assert.equal(scopeAllows(groupScope(['t1', 't2'], undefined, of), 'b'), true);
  assert.equal(scopeAllows(groupScope([undefined], undefined, of), 'z'), true);
  assert.equal(scopeAllows(groupScope(['t1', 't3'], undefined, of), 'a'), false);
});

test('sameTurn: a prompt sent or a relaunch since the decision means the pane is not replaced by it', () => {
  assert.equal(sameTurn({ submits: 2, startedAt: 10 }, { submits: 2, startedAt: 10 }), true);
  assert.equal(sameTurn({ submits: 2, startedAt: 10 }, { submits: 3, startedAt: 10 }), false, 'a new prompt (its draft is already empty)');
  assert.equal(sameTurn({ submits: 2, startedAt: 10 }, { submits: 2, startedAt: 11 }), false, 'another process');
  assert.equal(sameTurn({ submits: 0, startedAt: undefined }, { submits: 0, startedAt: 10 }), false);
});

// ---------- wiring in the store (audit P-05, P-06, P-10) ----------

const store = readFileSync(new URL('./store.svelte.ts', import.meta.url), 'utf8');
const between = (a: string, b: string) => store.slice(store.indexOf(a), store.indexOf(b, store.indexOf(a)));

test('remote rotation picks only accounts every moved pane allows, and checks again right before each launch', () => {
  const notice = between('private async onRemoteLimitNotice(', '// ---------- opening terminals ----------');
  assert.match(notice, /const group = this\.groupScopeOf\(mates, h\);/);
  assert.match(notice, /accs\.filter\(\(acc\) => scopeAllows\(group, acc\.id\)\)/, 'candidates come from the group scope, not the trigger pane alone');
  assert.match(notice, /allowed: \(\) => this\.remoteAutoAllowed\(pane, mates, to\.id\)/);
  const allowed = between('private remoteAutoAllowed(', 'private remoteWorkingNow(');
  for (const k of ['s.autoRotateOnLimit', 's.autoRotateRemote', 's.remoteClaude', 'claudeStatusHost(', 'groupScopeOf(now, h)', 'autoAccountsOn(h)', 'tagRotates(']) assert.ok(allowed.includes(k), k);
  const move = between('private async moveRemote(', 'private waitCreated(');
  assert.match(move, /T\.restart\(snap, banner \?\? [^\n]*, proceed\)/, 'the last check runs right before the new process replaces the old one');
  assert.match(move, /guard\.allowed\(\) && guard\.quiet\(p\)/);
});

test('a local rotation checks consent and new work after its disk checks and right before the relaunch', () => {
  const local = between('private async onLimitNotice(', 'private rotateNotice(');
  assert.match(local, /const turn = this\.turnOf\(pane\.id\);/);
  assert.match(local, /sameTurn\(turn, this\.turnOf\(pane\.id\)\)/);
  assert.match(local, /this\.relaunchOn\(pane, to, sid, [^\n]*, proceed\)/);
  assert.match(between('private async relaunchOn(', '// ---------- rotation on usage limit'), /T\.restart\([^\n]*, banner, proceed\)/);
  assert.match(store, /this\.submits\.set\(a\.paneId, [^\n]*\);\n\s*be\.ptyWrite\(a\.paneId, '\/compact\\r'\)/, 'auto-compact counts as a prompt');
});

test('a kept-alive switch counts only once the new session says it was created; ending is recorded before the ssh runs', () => {
  const move = between('private async moveRemote(', 'private waitCreated(');
  assert.match(move, /const created = kept \? this\.waitCreated\(p\.id\) : undefined;/);
  assert.ok(move.indexOf('const created = kept') < move.indexOf('await T.restart('), 'listened for before the launch');
  assert.ok(move.indexOf('await created') < move.lastIndexOf('res.moved++'), 'counted after the report');
  const step = move.slice(move.indexOf("if (step === 'end') {"), move.indexOf('this.barMuted.add(p.id);'));
  assert.match(step, /if \(!endedOk\(out\)\) \{[^\n]*continue; \}/, 'a failed end keeps the old account');
  const end = between('private async endOnServer(', 'forgetUnresolved(hostId: string');
  assert.ok(end.indexOf("record('failed')") > 0 && end.indexOf("record('failed')") < end.indexOf('await be.remoteClaudeEnd('), 'recorded before the wait');
  assert.match(end, /if \(endedOk\(out\)\) \{\s*this\.forgetUnresolved/);
});
