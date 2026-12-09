// Codex and opencode on SSH hosts (plan F6.2): arguments, the pane's remote part, the spec, and which server conversation is a
// pane's own. Planted-bug mindset: each guard has a case that must NOT happen.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { cleanRemote, isAgentSession, remoteClaudeSpec, SERVER_LOGIN } from './remotelaunch.ts';
import { agentArgIssue, cleanAgentArgs, parseAgentArgs } from './agentargs.ts';
import { cleanListing, pickAgentSession, START_SLACK_MS } from './remoteagents.ts';
import { isRemoteClaude, panesToMove, sharedAccount } from './remoterotate.ts';
import { emptyHost } from './model.ts';
import type { Host, Pane } from './model.ts';
import { remoteClaudeChoices } from './ctxitems.ts';
import { convKeys } from './savedws.ts';
import { cleanKeptSessions } from './conversations.ts';
import type { RemoteClaudeMenu } from './ctxitems.ts';

const SID = '1b4e28ba-2fa1-41d2-883f-0016d3cca427';
const CX = '019a2b3c-4d5e-7f60-8a9b-0c1d2e3f4a5b';
const OC = 'ses_e44d7f1b5ffeFIcchRtZuC7stv';
const host = (over: Partial<Host> = {}): Host => ({ ...emptyHost(), id: 'h-1', name: 'srv', host: 'srv.example.com', user: 'dev', ...over });

test('agent arguments: flags with = values, each agent\'s own reserved flags', () => {
  assert.equal(agentArgIssue('codex', '--model=gpt-5'), null);
  assert.equal(agentArgIssue('codex', '--dangerously-bypass-approvals-and-sandbox'), null);
  for (const a of ['resume', '--last', '--no-daemon', '--cd=/x', '-C', '-c', '--config=x=1', '--profile=p', '--oss', '--remote=x']) {
    assert.notEqual(agentArgIssue('codex', a), null, a);
  }
  for (const a of ['-c', '--continue', '-s', '--session=ses_x', '--fork', '--prompt=hi', '--port=1', '--hostname=0.0.0.0', 'run']) {
    assert.notEqual(agentArgIssue('opencode', a), null, a);
  }
  assert.equal(agentArgIssue('codex', '--x=$(id)')?.kind, 'chars');
  assert.equal(agentArgIssue('codex', '-mx')?.kind, 'short');
  assert.equal(parseAgentArgs('codex', '--model gpt-5').issue?.kind, 'bare');
  assert.deepEqual(cleanAgentArgs('codex', ['--model=gpt-5']), ['--model=gpt-5']);
  assert.equal(cleanAgentArgs('codex', ['--model=gpt-5', '--last']), undefined, 'anything invalid drops the whole list');
});

test('conversation ids per agent', () => {
  assert.ok(isAgentSession('codex', CX));
  assert.ok(!isAgentSession('codex', OC));
  assert.ok(isAgentSession('opencode', OC));
  assert.ok(!isAgentSession('opencode', CX));
  assert.ok(!isAgentSession('opencode', 'ses_a b'));
});

test('an agent pane keeps the server login, its own fields and nothing of Claude\'s', () => {
  const base = { accountId: SERVER_LOGIN, cwd: '~/app', sessionId: SID, agent: 'codex', agentSession: CX, agentSince: 1000, args: ['--model=gpt-5'] };
  const r = cleanRemote(base)!;
  assert.deepEqual([r.agent, r.agentSession, r.agentSince, r.args], ['codex', CX, 1000, ['--model=gpt-5']]);
  assert.equal(cleanRemote({ ...base, accountId: 'acc-1' }), undefined, 'never an account: the pane becomes a plain SSH pane');
  assert.equal(cleanRemote({ ...base, agent: 'claude' }), undefined, 'an unknown agent is never run as Claude');
  assert.equal(cleanRemote({ ...base, agentSession: OC })?.agentSession, undefined, 'another agent\'s id');
  assert.equal(cleanRemote({ ...base, args: ['--last'] })?.args, undefined);
  assert.equal(cleanRemote({ ...base, loginOf: SERVER_LOGIN })?.loginOf, undefined);
  // Claude panes never carry agent fields.
  assert.equal(cleanRemote({ accountId: 'acc-1', cwd: '~', sessionId: SID, agentSession: CX })?.agentSession, undefined);
});

test('the spec of an agent pane: the server login, the agent, its conversation, never the host\'s Claude arguments or a token', () => {
  const h = host({ claudeArgs: ['--dangerously-skip-permissions'], claudeLogins: ['acc-1'] });
  const s = remoteClaudeSpec(h, { accountId: SERVER_LOGIN, cwd: '~/app', sessionId: SID, agent: 'opencode', agentSession: OC, tmux: 'orch-abcd1234' });
  assert.deepEqual(s.remoteClaude, { serverLogin: true, cwd: '~/app', sessionId: SID, agent: 'opencode', tmux: 'orch-abcd1234', agentSession: OC });
  const c = remoteClaudeSpec(h, { accountId: SERVER_LOGIN, cwd: '~/app', sessionId: SID, agent: 'codex', args: ['--model=gpt-5'] });
  assert.deepEqual(c.remoteClaude?.args, ['--model=gpt-5']);
  assert.ok(!JSON.stringify(c).includes('claude-token'));
});

test('agent panes are never moved or shared by Claude account switches', () => {
  const pane = (id: string, agent?: 'codex'): Pane => ({ id, col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'ssh', icon: 'bot', title: id, ref: 'h-1', spec: { program: 'ssh' }, remote: { accountId: SERVER_LOGIN, cwd: '~', sessionId: SID, ...(agent ? { agent } : {}) } });
  const claude = pane('c'), codex = pane('x', 'codex');
  assert.equal(isRemoteClaude(codex), false);
  assert.deepEqual(panesToMove([claude, codex], claude, true).map((p) => p.id), ['c']);
  assert.equal(sharedAccount([codex], 'h-1', () => true), undefined, 'a Codex pane never decides a new Claude pane\'s account');
});

test('the host menu offers Codex and opencode with their own login', () => {
  const opened: string[] = [];
  const menu: RemoteClaudeMenu = { accounts: [], tags: [], auto: false, keepAlive: true, open: () => {}, openAgent: (a, k) => opened.push(`${a}:${k}`) };
  const items = remoteClaudeChoices(menu, true);
  items.find((i) => i.id === 'claudeKeep:codex')?.run?.();
  items.find((i) => i.id === 'claudeKeep:opencode')?.run?.();
  assert.deepEqual(opened, ['codex:true', 'opencode:true']);
});

test('the pane\'s own conversation: started since the pane did, not another pane\'s, the newest; the current one stays', () => {
  const now = 1_800_000_000_000;
  const since = now - 120_000;
  const s = (id: string, created: number, updated?: number) => ({ id, created, updated: updated ?? created });
  const ids = ['019a2b3c-4d5e-7f60-8a9b-0c1d2e3f4a51', '019a2b3c-4d5e-7f60-8a9b-0c1d2e3f4a52', '019a2b3c-4d5e-7f60-8a9b-0c1d2e3f4a53'];
  const listing = cleanListing('codex', { now, sessions: [s(ids[0], since - 3_600_000, now - 1000), s(ids[1], since + 5000, now - 5000), s(ids[2], since + 9000, now - 2000)] });
  // The old conversation of that folder (updated recently, but created long before) is never taken.
  assert.equal(pickAgentSession(listing, { since, askedAt: now, claimed: [] }), ids[2]);
  assert.equal(pickAgentSession(listing, { since, askedAt: now, claimed: [ids[2]] }), ids[1], 'another pane holds the newest');
  assert.equal(pickAgentSession(listing, { since: undefined, askedAt: now, claimed: [] }), null, 'no start: nothing new is taken');
  assert.equal(pickAgentSession(listing, { since: undefined, current: ids[0], askedAt: now, claimed: [] }), ids[0], 'its current one stays a candidate');
  // The server's clock runs 10 minutes ahead: corrected with its own time.
  const ahead = cleanListing('codex', { now: now + 600_000, sessions: [s(ids[1], since + 600_000 + 5000)] });
  assert.equal(pickAgentSession(ahead, { since, askedAt: now, claimed: [] }), ids[1]);
  // ... and without the correction it would have been missed by a server running behind.
  const behind = cleanListing('codex', { now: now - 600_000, sessions: [s(ids[1], since - 600_000 + 5000)] });
  assert.equal(pickAgentSession(behind, { since, askedAt: now, claimed: [] }), ids[1]);
  assert.equal(pickAgentSession(cleanListing('codex', { now, sessions: [s(ids[1], since - START_SLACK_MS - 1)] }), { since, askedAt: now, claimed: [] }), null);
});

test('the server\'s list is checked again: valid ids of that agent, once', () => {
  const l = cleanListing('opencode', { now: 5, sessions: [{ id: OC, created: 1, updated: 2 }, { id: OC, created: 1 }, { id: CX, created: 1 }, { id: 'x' }, null] });
  assert.deepEqual(l.sessions.map((s) => s.id), [OC]);
  assert.equal(cleanListing('codex', null).sessions.length, 0);
});

test('a Codex / opencode conversation counts as open in its pane (never two TUIs on one)', () => {
  assert.ok(convKeys({ kind: 'ssh', dest: 'd', remoteSession: SID, agentSession: CX }).includes(`a|d|${CX}`));
});

test('kept-alive sessions keep their agent (so they are reattached with it), and only a known one', () => {
  const [a, b, c] = cleanKeptSessions([{ name: 'orch-aaaa0001', agent: 'codex' }, { name: 'orch-aaaa0002', agent: 'claude' }, { name: 'orch-aaaa0003', agent: 'x' }]);
  assert.equal(a.agent, 'codex');
  assert.equal(b.agent, undefined);
  assert.equal(c.agent, undefined);
});
