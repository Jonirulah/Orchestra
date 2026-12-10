import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  MAX_BAR_DATA, MAX_STATUS_DATA, PROBE_REPLY, PROBE_REPLY_KEYS, PROBE_ANSWER_GAP_MS, agentStatusOf, cleanText, decodeB64Utf8,
  isStatusProbe, parseClaudeBar, parseProgramStatus, remoteAgentInfo, resetsAtSec, shouldAnswerProbe, win32InputKeys, withBar, withStatus,
} from './remoteclaude.ts';

const b64 = (s: string) => Buffer.from(s, 'utf8').toString('base64');
const b64url = (s: string) => Buffer.from(s, 'utf8').toString('base64url');
const SID = '0f5a2c3e-1b2d-4c5e-8f90-123456789abc';

// ---------- probe ----------

test('probe: only the exact `?` is a probe', () => {
  assert.equal(isStatusProbe('?'), true);
  for (const d of ['??', '? ', ' ?', '?state=working', 'state=working', '']) assert.equal(isStatusProbe(d), false, JSON.stringify(d));
});

test('probe reply: win32-input-mode key events, one down and one up per character, decoding back to the OSC', () => {
  assert.equal(PROBE_REPLY, '\x1b]7501;?\x1b\\');
  assert.equal(win32InputKeys('A'), '\x1b[0;0;65;1;0;1_\x1b[0;0;65;0;0;1_');
  const events = [...PROBE_REPLY_KEYS.matchAll(/\x1b\[0;0;(\d+);([01]);0;1_/g)];
  assert.equal(events.length, PROBE_REPLY.length * 2);
  const typed = events.filter((m) => m[2] === '1').map((m) => String.fromCharCode(Number(m[1]))).join('');
  assert.equal(typed, PROBE_REPLY, 'the key-down characters are exactly the reply');
  // Nothing outside the key events (a raw OSC would be swallowed by ConPTY anyway).
  assert.equal(PROBE_REPLY_KEYS.replace(/\x1b\[0;0;\d+;[01];0;1_/g, ''), '');
});

test('probe answers are rate limited per pane', () => {
  assert.equal(shouldAnswerProbe(undefined, 1000), true);
  assert.equal(shouldAnswerProbe(1000, 1000 + PROBE_ANSWER_GAP_MS - 1), false);
  assert.equal(shouldAnswerProbe(1000, 1000 + PROBE_ANSWER_GAP_MS), true);
  assert.equal(shouldAnswerProbe(5000, 1000), true, 'a clock that went back does not block forever');
});

// ---------- OSC 7501 ----------

test('7501: a full Claude Code status (the root one has no id; a status with id is a child)', () => {
  const s = parseProgramStatus(`state=blocked:app=claude-code:kind=permission:progress=40:title=${b64url('Fix the bug ñ')}:msg=${b64url('Run npm test?')}`);
  assert.deepEqual(s, { state: 'blocked', child: false, kind: 'permission', progress: 40, title: 'Fix the bug ñ', msg: 'Run npm test?' });
  assert.equal(parseProgramStatus('state=working:app=claude-code:id=task-7')?.child, true);
  assert.equal(parseProgramStatus('state=clear:id=task-7')?.child, true, 'a child ending is not Claude leaving');
  assert.equal(parseProgramStatus('state=working:app=claude-code')?.state, 'working');
  assert.equal(parseProgramStatus(`state=working:app=claude-code:title=${b64('std alphabet')}`)?.title, 'std alphabet');
});

test('7501: the probe, other programs, unknown states and junk are not statuses', () => {
  assert.equal(parseProgramStatus('?'), null);
  assert.equal(parseProgramStatus('state=working'), null, 'no app');
  assert.equal(parseProgramStatus('state=working:app=codex'), null, 'another program');
  assert.equal(parseProgramStatus('state=pwned:app=claude-code'), null, 'unknown state is ignored, not mapped to idle');
  assert.equal(parseProgramStatus('app=claude-code'), null);
  assert.equal(parseProgramStatus(''), null);
  assert.equal(parseProgramStatus(`state=working:app=claude-code:x=${'a'.repeat(MAX_STATUS_DATA)}`), null, 'over the cap');
  assert.equal(parseProgramStatus('state=clear')?.state, 'clear', 'clear may come alone');
});

test('7501: bad optional fields are dropped, the status stays', () => {
  const s = parseProgramStatus('state=blocked:app=claude-code:id=../../etc:kind=perm ission!:progress=999999:title=***:msg=%%%')!;
  assert.equal(s.state, 'blocked');
  assert.equal(s.kind, null);
  assert.equal(s.progress, null);
  assert.equal(s.title, null);
  assert.equal(s.msg, null);
  assert.equal(parseProgramStatus('state=working:app=claude-code:progress=250')?.progress, 100);
  // Invalid UTF-8 inside valid base64: rejected (fatal decoder), not replaced with U+FFFD.
  assert.equal(parseProgramStatus(`state=working:app=claude-code:title=${Buffer.from([0xff, 0xfe, 0x41]).toString('base64')}`)?.title, null);
});

test('7501: titles lose control characters and are capped (they reach toasts)', () => {
  const evil = `a\x1b]0;x\x07b\nc\u202ed${'z'.repeat(500)}`;
  const s = parseProgramStatus(`state=working:app=claude-code:title=${b64url(evil)}`)!;
  assert.ok(!/[\x00-\x1f\x7f\u202e]/.test(s.title!), JSON.stringify(s.title));
  assert.ok(s.title!.startsWith('a ]0;x b c d'));
  assert.equal(Array.from(s.title!).length, 200);
  assert.equal(cleanText('  x \t y  '), 'x y');
});

test('decodeB64Utf8 is strict', () => {
  assert.equal(decodeB64Utf8(b64('hi')), 'hi');
  assert.equal(decodeB64Utf8('aGk=x'), null);
  assert.equal(decodeB64Utf8('a'), null, 'impossible length');
  assert.equal(decodeB64Utf8('aG k='), null, 'whitespace');
  assert.equal(decodeB64Utf8('_-8', false), null, 'url alphabet only when asked');
  assert.equal(decodeB64Utf8(b64url('é?>'), true), 'é?>');
});

// ---------- OSC 7502 ----------

const NOW = 1_800_000_000;
const PAYLOAD = {
  session_id: SID, transcript_path: `/home/u/.claude/projects/-srv/${SID}.jsonl`, cwd: '/srv',
  model: { id: 'claude-opus-5-5', display_name: 'Opus 5.5' }, workspace: { current_dir: '/srv/app' },
  cost: { total_cost_usd: 1.2345 },
  context_window: { context_window_size: 200000, used_percentage: 41.6 },
  rate_limits: { five_hour: { used_percentage: 23.5, resets_at: NOW + 3600 }, seven_day: { used_percentage: 71, resets_at: `${new Date((NOW + 86400) * 1000).toISOString()}` } },
};

test('7502: a realistic payload', () => {
  const bar = parseClaudeBar(`${b64(JSON.stringify(PAYLOAD))};main`)!;
  assert.equal(bar.model, 'Opus 5.5');
  assert.equal(bar.ctxPct, 41.6);
  assert.equal(bar.ctxWindow, 200000);
  assert.equal(bar.costUsd, 1.2345);
  assert.equal(bar.branch, 'main');
  assert.equal(bar.sessionId, SID);
  assert.equal(bar.cwd, '/srv/app');
  assert.deepEqual(bar.fiveHour, { used: 23.5, resetsAt: NOW + 3600 });
  assert.deepEqual(bar.sevenDay, { used: 71, resetsAt: NOW + 86400 });
});

test('7502: junk is rejected whole; missing pieces are null', () => {
  assert.equal(parseClaudeBar('not base64!;main'), null);
  assert.equal(parseClaudeBar(`${b64('[1,2]')};x`), null, 'not an object');
  assert.equal(parseClaudeBar(`${b64('{"a":')}`), null, 'broken JSON');
  assert.equal(parseClaudeBar(`${b64('{}')} ;x`), null, 'no spaces inside the base64');
  assert.equal(parseClaudeBar('A'.repeat(MAX_BAR_DATA + 1)), null, 'over the cap, before decoding');
  const empty = parseClaudeBar(b64('{}'))!;
  assert.deepEqual(empty, { model: null, ctxPct: null, ctxWindow: null, costUsd: null, branch: null, sessionId: null, sessionName: null, cwd: null, projectDir: null, fiveHour: null, sevenDay: null });
  assert.equal(parseClaudeBar(`${b64('{}')};HEAD`)!.branch, null, 'detached HEAD is no branch');
});

test('7502: numbers are clamped and quota windows need a plausible reset', () => {
  const p = {
    session_id: 'not-a-uuid',
    context_window: { used_percentage: 250, context_window_size: -5 },
    cost: { total_cost_usd: -3 },
    rate_limits: { five_hour: { used_percentage: 140, resets_at: (NOW + 60) * 1000 }, seven_day: { used_percentage: 10, resets_at: 12 } },
  };
  const bar = parseClaudeBar(b64(JSON.stringify(p)))!;
  assert.equal(bar.ctxPct, 100);
  assert.equal(bar.ctxWindow, null);
  assert.equal(bar.costUsd, null);
  assert.equal(bar.sessionId, null);
  assert.deepEqual(bar.fiveHour, { used: 100, resetsAt: NOW + 60 }, 'ms become s, % clamped');
  assert.equal(bar.sevenDay, null, 'a reset in 1970 is garbage');
  assert.equal(resetsAtSec('soon'), null);
  assert.equal(resetsAtSec(Number.NaN), null);
});

test('7502: texts are cleaned (branch and model reach the UI)', () => {
  const p = { model: { display_name: `Op\x1b[31mus${'x'.repeat(100)}` } };
  const bar = parseClaudeBar(`${b64(JSON.stringify(p))};feat/\x07x\x1b]52;c;AAAA`)!;
  assert.ok(!/[\x00-\x1f]/.test(bar.model!));
  assert.equal(Array.from(bar.model!).length, 60);
  assert.ok(!/[\x00-\x1f]/.test(bar.branch!), JSON.stringify(bar.branch));
});

// ---------- per-pane state ----------

test('state: statuses and bars accumulate; clear forgets the pane', () => {
  let r = withStatus(null, parseProgramStatus(`state=working:app=claude-code:title=${b64url('Tests')}`)!, 100)!;
  assert.equal(r.state, 'working');
  assert.equal(r.sessionId, null, 'the session comes from the status line only');
  assert.equal(withStatus(r, parseProgramStatus('state=blocked:app=claude-code:id=child-1:kind=permission')!, 101), r, 'a child changes nothing');
  assert.equal(withStatus(r, parseProgramStatus('state=clear:id=child-1')!, 101), r, 'a child ending does not remove the row');
  assert.equal(r.title, 'Tests');
  r = withBar(r, parseClaudeBar(b64(JSON.stringify(PAYLOAD)))!, 105);
  assert.equal(r.bar?.model, 'Opus 5.5');
  assert.equal(r.since, 100, 'a bar does not change since when it is working');
  r = withStatus(r, parseProgramStatus(`state=blocked:app=claude-code:kind=permission:msg=${b64url('Bash: rm -rf build')}`)!, 110)!;
  assert.equal(r.state, 'blocked');
  assert.equal(r.msg, 'Bash: rm -rf build');
  assert.equal(r.since, 110);
  assert.equal(r.bar?.model, 'Opus 5.5', 'the bar survives a state change');
  r = withStatus(r, parseProgramStatus('state=idle:app=claude-code')!, 120)!;
  assert.equal(r.msg, null, 'the question goes away with the waiting');
  assert.equal(withStatus(r, parseProgramStatus('state=clear')!, 130), null);
});

test('state → Orchestra status: existing statuses only', () => {
  assert.equal(agentStatusOf('working'), 'busy');
  assert.equal(agentStatusOf('blocked'), 'waiting');
  for (const s of ['done', 'idle', 'stopped', 'failed'] as const) assert.equal(agentStatusOf(s), 'idle');
  assert.equal(agentStatusOf(null), 'running', 'only the status line spoke: we know it runs, not what it does');
});

test('agent row: remote, no account folder, no pid, no subagents, card data when known', () => {
  let r = withStatus(null, parseProgramStatus('state=blocked:app=claude-code:kind=permission')!, 100)!;
  r = withBar(r, parseClaudeBar(`${b64(JSON.stringify(PAYLOAD))};dev`)!, 101);
  const a = remoteAgentInfo('p1', 'srv.example', r, null);
  assert.equal(a.agent, 'claude');
  assert.equal(a.pid, 0);
  assert.equal(a.configDir, undefined, 'no local account folder: nothing local reads it');
  assert.deepEqual(a.remote, { host: 'srv.example', costUsd: 1.2345, branch: 'dev' });
  assert.equal(a.status, 'waiting');
  assert.equal(a.waitingFor, 'permission');
  assert.equal(a.ctxTokens, Math.round(0.416 * 200000));
  assert.equal(a.model, 'Opus 5.5');
  assert.deepEqual(a.subagents, []);
  assert.equal(a.tokens.requests, 0, 'token totals are not known remotely: not invented');
  const withCard = remoteAgentInfo('p1', 'srv.example', r, {
    title: 'Fix login', current: 'Bash: npm test', model: 'claude-opus-5-5', lastPrompt: 'fix it', ctxTokens: 45000, lastRequestAt: 99, cacheTtl: 3600,
    todos: [{ content: 'a', status: 'in_progress' }],
  });
  assert.equal(withCard.title, 'Fix login');
  assert.equal(withCard.ctxTokens, 45000);
  assert.equal(withCard.waitingFor, 'permission');
  assert.equal(withCard.current, undefined, 'the current tool only while busy');
  assert.equal(withCard.todos.length, 1);
});
