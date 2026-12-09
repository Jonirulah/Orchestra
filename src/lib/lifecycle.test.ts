// Plan F3.1–F3.3: hibernation, detaching a kept-alive session, "Make it live". node --test.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { canMakeLive, cleanSleep, moonAction, shouldHibernate } from './lifecycle.ts';
import type { IdleFacts } from './lifecycle.ts';
import { DEFAULTS, clampSettings } from './settings.ts';
import { sessionsByHost } from './hostsessions.ts';
import { normalizeSaved, plainSavedPane, toSaved } from './savedws.ts';

const MIN = 60_000;
const facts = (over: Partial<IdleFacts> = {}): IdleFacts => ({
  minutes: 15, claude: true, kept: false, running: true, locked: false, status: 'idle', knowsConversation: true, draft: false,
  lastActivity: 0, startedAt: 0, now: 15 * MIN, ...over,
});

test('hibernates an idle Claude pane after the chosen minutes without output or input', () => {
  assert.equal(shouldHibernate(facts()), true);
  assert.equal(shouldHibernate(facts({ now: 15 * MIN - 1 })), false, 'one ms short');
  assert.equal(shouldHibernate(facts({ lastActivity: 5 * MIN, now: 19 * MIN })), false, 'activity restarts the clock');
  assert.equal(shouldHibernate(facts({ lastActivity: undefined, startedAt: 0 })), true, 'no activity at all counts from the launch');
  assert.equal(shouldHibernate(facts({ lastActivity: undefined, startedAt: undefined })), false, 'no clock at all: never');
});

test('never hibernates when it is off, or a pane that is not an idle Claude', () => {
  assert.equal(shouldHibernate(facts({ minutes: 0 })), false, 'off');
  assert.equal(shouldHibernate(facts({ minutes: Number.NaN })), false);
  assert.equal(shouldHibernate(facts({ claude: false })), false, 'shells and other agents');
  assert.equal(shouldHibernate(facts({ kept: true })), false, 'kept alive: meant to run unattended');
  assert.equal(shouldHibernate(facts({ running: false })), false, 'exited, starting or asleep');
  assert.equal(shouldHibernate(facts({ locked: true })), false, 'being switched or rotated');
  assert.equal(shouldHibernate(facts({ draft: true })), false, 'unsent text in the prompt');
  assert.equal(shouldHibernate(facts({ knowsConversation: false })), false, 'nothing known to resume');
  assert.equal(shouldHibernate(facts({ childrenBusy: true })), false, 'a build or dev server Claude started is still working');
});

test('only Claude\'s own "idle" counts: working, waiting for an answer, or silence are never enough', () => {
  assert.equal(shouldHibernate(facts({ status: 'busy' })), false);
  assert.equal(shouldHibernate(facts({ status: 'waiting' })), false, 'a pending question would be lost');
  assert.equal(shouldHibernate(facts({ status: undefined })), false, 'a remote pane without Claude status: never automatic');
  assert.equal(shouldHibernate(facts({ status: 'running' })), false, 'a status-line-only row is not idle');
});

test('the moon hibernates a plain Claude pane and detaches a kept-alive one', () => {
  assert.equal(moonAction({ claude: true, kept: false, sleeping: false, running: true }), 'hibernate');
  assert.equal(moonAction({ claude: true, kept: true, sleeping: false, running: true }), 'detach');
  assert.equal(moonAction({ claude: true, kept: true, sleeping: true, running: false }), null, 'already asleep');
  assert.equal(moonAction({ claude: true, kept: false, sleeping: false, running: false }), null, 'nothing to close');
  assert.equal(moonAction({ claude: false, kept: false, sleeping: false, running: true }), null, 'not a Claude pane');
});

test('"Make it live" is for a running or hibernated remote pane that is not kept alive yet', () => {
  const base = { remote: true, kept: false, sleep: undefined, running: true, remoteClaude: true } as const;
  assert.equal(canMakeLive(base), true);
  assert.equal(canMakeLive({ ...base, running: false, sleep: 'hibernated' }), true);
  assert.equal(canMakeLive({ ...base, running: false }), false, 'exited: Restart first');
  assert.equal(canMakeLive({ ...base, kept: true }), false);
  assert.equal(canMakeLive({ ...base, remote: false }), false, 'local panes: no tmux on Windows');
  assert.equal(canMakeLive({ ...base, remoteClaude: false }), false, 'remote Claude off');
});

test('a saved sleep value is one of the two, or nothing', () => {
  assert.equal(cleanSleep('hibernated'), 'hibernated');
  assert.equal(cleanSleep('detached'), 'detached');
  for (const v of ['', 'asleep', 1, null, undefined, {}]) assert.equal(cleanSleep(v), undefined);
});

test('hibernateMinutes: off by default, only one of the offered choices', () => {
  assert.equal(DEFAULTS.hibernateMinutes, 0);
  assert.equal(clampSettings({ hibernateMinutes: 15 }).hibernateMinutes, 15);
  for (const v of [7, -5, 1e9, '15', null, Number.NaN]) assert.equal(clampSettings({ hibernateMinutes: v }).hibernateMinutes, 0, String(v));
});

test('the host session list shows a sleeping pane as hibernated or detached, never as exited', () => {
  const deps = { agentStatus: () => undefined, look: () => 'exited' as const, silent: () => false, unseen: () => false };
  const ws = [{ name: 'Main', panes: [
    { id: 'a', kind: 'ssh', ref: 'h', title: 'A', remote: {}, sleep: 'hibernated' as const },
    { id: 'b', kind: 'ssh', ref: 'h', title: 'B', remote: { tmux: 'orch-aaaaaaaa' }, sleep: 'detached' as const },
    { id: 'c', kind: 'ssh', ref: 'h', title: 'C' },
  ] }];
  assert.deepEqual(sessionsByHost(ws, ['h'], deps).h.map((r) => r.state), ['hibernated', 'detached', 'exited']);
});

test('saved and closed tabs keep a sleeping pane asleep on this computer; a plain copy never carries it', () => {
  const ws = { id: 'w', name: 'W', cols: [1], rows: [1], panes: [
    { id: 't1', col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'agent' as const, icon: 'bot', title: 'C', ref: 'acc1', spec: { program: 'claude', args: [] }, sleep: 'hibernated' as const },
  ] };
  const sw = toSaved(ws, { name: 'W', sessions: true });
  assert.equal(sw.panes[0].sleep, 'hibernated');
  const back = normalizeSaved(JSON.parse(JSON.stringify([sw])), { full: true });
  assert.equal(back[0].panes[0].sleep, 'hibernated', 'read back from state.json');
  assert.equal(normalizeSaved(JSON.parse(JSON.stringify([sw])))[0].panes[0].sleep, undefined, 'not from a file');
  assert.equal(plainSavedPane(sw.panes[0]).sleep, undefined, 'a plain backup never carries it');
  const bad = normalizeSaved([{ ...sw, panes: [{ ...sw.panes[0], sleep: 'asleep' }] }], { full: true });
  assert.equal(bad[0].panes[0].sleep, undefined, 'only the two values');
});
