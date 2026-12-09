import { test } from 'node:test';
import assert from 'node:assert/strict';
import { closeNeedsSecondClick, hostSessionState, sessionsByHost, stateTone } from './hostsessions.ts';
import type { HostSessionDeps } from './hostsessions.ts';
import type { SshLook } from './sshdrop.ts';

const deps = (status: Record<string, string>, look: Record<string, SshLook> = {}, silent: string[] = [], unseen: string[] = []): HostSessionDeps => ({
  agentStatus: (id) => status[id],
  look: (id) => look[id] ?? 'up',
  silent: (id) => silent.includes(id),
  unseen: (id) => unseen.includes(id),
});

const ws = [
  { name: 'Main', panes: [
    { id: 'p1', kind: 'ssh', ref: 'h1', title: 'prod' },
    { id: 'p2', kind: 'ssh', ref: 'h2', title: 'staging' },
    { id: 'p3', kind: 'agent', ref: 'h1', title: 'local Claude whose ref looks like a host id' },
  ] },
  { name: 'Remote', panes: [
    { id: 'p4', kind: 'ssh', ref: 'h1', title: 'Claude · prod', remote: { tmux: 'orch-1234abcd' }, parked: true },
    { id: 'p5', kind: 'ssh', ref: 'cfg:h1', title: 'alias' },
    { id: 'p6', kind: 'ssh', ref: 'h1', title: 'Claude · prod 2', remote: {} },
  ] },
];

test('sessionsByHost: only the SSH panes of each saved host, tab by tab, with tab, kept-alive and Claude flags', () => {
  const by = sessionsByHost(ws, ['h1', 'h2', 'h3'], deps({ p4: 'waiting', p6: 'busy' }));
  assert.deepEqual(Object.keys(by).sort(), ['h1', 'h2']); // h3 has nothing open; cfg:h1 is an alias, not h1
  assert.deepEqual(by.h2.map((r) => r.paneId), ['p2']);
  assert.deepEqual(by.h1, [
    { paneId: 'p1', title: 'prod', tab: 'Main', state: 'open', kept: false, claude: false, parked: false },
    { paneId: 'p4', title: 'Claude · prod', tab: 'Remote', state: 'waiting', kept: true, claude: true, parked: true },
    { paneId: 'p6', title: 'Claude · prod 2', tab: 'Remote', state: 'working', kept: false, claude: true, parked: false },
  ]);
  assert.deepEqual(sessionsByHost(ws, ['h2'], deps({})), { h2: by.h2 }); // an unknown (deleted) host id gets no rows
  assert.deepEqual(sessionsByHost(ws, [], deps({})), {});
});

test('hostSessionState: the connection beats the agent; then the agent; then connecting/open', () => {
  assert.equal(hostSessionState('x', deps({ x: 'waiting' }, { x: 'gaveup' })), 'gaveup');
  assert.equal(hostSessionState('x', deps({ x: 'busy' }, { x: 'retrying' })), 'down');
  assert.equal(hostSessionState('x', deps({}, { x: 'waiting' })), 'down'); // sshdrop's "waiting" = countdown to retry
  assert.equal(hostSessionState('x', deps({}, { x: 'deciding' })), 'down');
  assert.equal(hostSessionState('x', deps({ x: 'idle' }, { x: 'exited' })), 'exited');
  assert.equal(hostSessionState('x', deps({ x: 'waiting' })), 'waiting');
  assert.equal(hostSessionState('x', deps({ x: 'busy' })), 'working');
  assert.equal(hostSessionState('x', deps({ x: 'idle' })), 'idle');
  assert.equal(hostSessionState('x', deps({ x: 'idle' }, {}, [], ['x'])), 'done');
  assert.equal(hostSessionState('x', deps({}, {}, [], ['x'])), 'done'); // Claude exited after finishing, shell still open
  assert.equal(hostSessionState('x', deps({ x: 'waiting' }, {}, [], ['x'])), 'waiting');
  assert.equal(hostSessionState('x', deps({ x: 'idle' }, { x: 'exited' }, [], ['x'])), 'exited');
  assert.equal(hostSessionState('x', deps({}, {}, ['x'])), 'connecting');
  assert.equal(hostSessionState('x', deps({})), 'open');
});

test('stateTone', () => {
  assert.equal(stateTone('waiting'), 'bad');
  assert.equal(stateTone('down'), 'warn');
  assert.equal(stateTone('gaveup'), 'bad');
  assert.equal(stateTone('working'), 'accent');
  assert.equal(stateTone('done'), 'ok');
  assert.equal(stateTone('exited'), 'muted');
  assert.equal(stateTone('connecting'), 'info');
  assert.equal(stateTone('idle'), 'muted');
});

test('closeNeedsSecondClick: kept alive always asks (it ends the session on the server); exited never', () => {
  assert.equal(closeNeedsSecondClick({ kept: true, state: 'exited' }, false), true);
  assert.equal(closeNeedsSecondClick({ kept: true, state: 'idle' }, false), true);
  assert.equal(closeNeedsSecondClick({ kept: false, state: 'exited' }, true), false);
  assert.equal(closeNeedsSecondClick({ kept: false, state: 'working' }, true), true);
  assert.equal(closeNeedsSecondClick({ kept: false, state: 'working' }, false), false);
});
