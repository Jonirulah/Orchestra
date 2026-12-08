// Antigravity panes: Orchestra learns their conversation from agy's own log (`launch.sessions: "agy-log"`, read by
// src-tauri/src/agy_pane.rs) and reopens it with the resume arguments of the descriptor (`agy --conversation <id>`).
// Run with: node --test src/lib/agentkinds.agy.test.ts
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { kindOf } from './agentkinds.ts';
import { agyCommand, providerSpec, restoreSpecFor, resumeCandidate, stripResume, trackSession } from './model.ts';
import type { Account, Pane } from './model.ts';
import { sessionExists } from './backend.ts';

const HOME = 'C:\\Users\\u';
const EXE = 'C:\\bin\\agy.exe';
const ID = '11111111-2222-4333-8444-555555555555';
const USUAL: Account = { id: 'ag', name: 'ag', dir: `${HOME}\\.gemini`, isDefault: true, color: '#fff', provider: 'antigravity' };
const OWN: Account = { id: 'ag2', name: 'ag2', dir: `${HOME}\\.antigravity-work`, isDefault: false, color: '#fff', provider: 'antigravity' };
const CODEX: Account = { id: 'x1', name: 'x1', dir: `${HOME}\\.codex-x1`, isDefault: false, color: '#fff', provider: 'codex' };
const last = (s: { args?: string[] }) => s.args!.at(-1)!;
const pane = (ls: Pane['lastSession']): Pick<Pane, 'kind' | 'lastSession'> => ({ kind: 'agent', lastSession: ls });

test('descriptor: Antigravity says where its conversation is learned and how it is resumed', () => {
  const k = kindOf('antigravity');
  assert.equal(k.launch.sessions, 'agy-log');
  assert.deepEqual(k.launch.resumeArgs, ['--conversation', '{id}']);
  // Codex and opencode still say nothing about theirs: they are not resumed.
  for (const id of ['codex', 'opencode', 'copilot', 'qwen']) assert.equal(kindOf(id).launch.sessions, 'none', id);
});

test('command: the resume arguments go right after the program, in every form of the agy command', () => {
  // Usual account, detected program.
  assert.equal(agyCommand(USUAL, { exe: EXE, resumeId: ID }), `& '${EXE}' --conversation ${ID}`);
  // Usual account, program not detected yet (agy from PATH or the per-user install).
  const noExe = agyCommand(USUAL, {});
  assert.equal(agyCommand(USUAL, { resumeId: ID }), `${noExe} --conversation ${ID}`);
  assert.ok(noExe.endsWith(')'), 'the form without a detected program ends at the program expression');
  // Account with its own folder: inside the block that sets its environment, so the environment is still restored after.
  const plain = agyCommand(OWN, { exe: EXE });
  const resumed = agyCommand(OWN, { exe: EXE, resumeId: ID });
  assert.equal(resumed, plain.replace(`try { & '${EXE}' }`, `try { & '${EXE}' --conversation ${ID} }`));
  assert.notEqual(resumed, plain);
  assert.ok(resumed.includes('finally { $env:USERPROFILE = $__orchUp;'));
});

test('command: nothing that is not a conversation id reaches the command line, and a sign-in pane resumes nothing', () => {
  const plain = agyCommand(USUAL, { exe: EXE });
  for (const bad of ['', 'abc', `${ID}; calc`, `${ID} --yolo`, '$(calc)', `'; calc; '`, 'AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE', undefined]) {
    assert.equal(agyCommand(USUAL, { exe: EXE, resumeId: bad as string }), plain, String(bad));
  }
  assert.equal(agyCommand(USUAL, { exe: EXE, login: true, resumeId: ID }), agyCommand(USUAL, { exe: EXE, login: true }));
});

test('pane: an Antigravity pane is rebuilt resuming; an agent whose conversation is not learned ignores the id', () => {
  const spec = providerSpec(OWN, { cwd: 'C:\\w', agyExe: EXE, resumeId: ID });
  assert.equal(last(spec), agyCommand(OWN, { exe: EXE, resumeId: ID }));
  assert.deepEqual({ ...spec, args: undefined }, { ...providerSpec(OWN, { cwd: 'C:\\w', agyExe: EXE }), args: undefined }, 'same program, folder and environment');
  assert.equal(last(providerSpec(CODEX, { resumeId: ID })), '& codex');
  // "Restart" after the user quit agy, or a conversation that is gone: the same command without the arguments.
  for (const acc of [USUAL, OWN]) {
    for (const exe of [EXE, undefined]) {
      assert.deepEqual(stripResume(providerSpec(acc, { agyExe: exe, resumeId: ID }), 'antigravity'), providerSpec(acc, { agyExe: exe }), `${acc.id} ${exe}`);
    }
  }
});

test('what is resumed: the conversation the pane had, in the same account, unless the user ended it', () => {
  // What a scan of the pane reports (agy_pane.rs): the conversation and the ACCOUNT folder it was found in.
  const seen = trackSession(undefined, { sessionId: ID, configDir: OWN.dir }, 5);
  assert.deepEqual(seen, { id: ID, dir: OWN.dir, since: 5 });
  assert.equal(trackSession(undefined, { sessionId: undefined, configDir: OWN.dir }), null, 'agy running without a conversation yet');
  assert.equal(resumeCandidate(pane(seen!), true, OWN), ID);
  assert.equal(resumeCandidate(pane(seen!), false, OWN), null, 'the setting is off');
  assert.equal(resumeCandidate(pane(seen!), true, USUAL), null, 'the pane now belongs to another account');
  assert.equal(resumeCandidate(pane({ ...seen!, ended: true }), true, OWN), null, 'the user quit agy');
  assert.equal(resumeCandidate(pane({ ...seen!, id: 'not-an-id' }), true, OWN), null);
  assert.equal(resumeCandidate(pane(seen!), true, { ...CODEX, dir: OWN.dir }), null, 'not an agent whose conversation is learned');
  // Resumed only while the conversation is still on disk and no other pane has it.
  assert.deepEqual(restoreSpecFor(pane(seen!), { setting: true, account: OWN, exists: true }), { mode: 'resume', id: ID });
  assert.deepEqual(restoreSpecFor(pane(seen!), { setting: true, account: OWN, exists: false }), { mode: 'fresh' });
  assert.deepEqual(restoreSpecFor(pane(seen!), { setting: true, account: OWN, exists: true, taken: true }), { mode: 'fresh' });
});

test('on disk: the question goes to the reader of that agent; an agent without one has nothing to resume', async () => {
  // Outside the app there is no disk to look at (demo mode): the readers answer yes, anything else no.
  assert.equal(await sessionExists('claude', OWN.dir, ID), true);
  assert.equal(await sessionExists('agy-log', OWN.dir, ID), true);
  assert.equal(await sessionExists('none', OWN.dir, ID), false);
  assert.equal(await sessionExists('whatever', OWN.dir, ID), false);
});

test('the store tracks and resumes by descriptor, and the card gives no percentage without a known window', () => {
  const store = readFileSync(new URL('./store.svelte.ts', import.meta.url), 'utf8');
  assert.ok(store.includes("if ((agentKind(a.agent)?.launch.sessions ?? 'none') === 'none') continue;"), 'sessions are remembered for every kind that has a source');
  assert.equal(store.split('be.sessionExists(kind.launch.sessions, acc.dir, id)').length - 1, 2, 'asked on reopen and on restart');
  assert.ok(store.includes("this.accounts.filter((a) => kindOf(providerOf(a)).launch.sessions !== 'none').map((a) => a.dir)"), 'the scan gets the folders of those accounts');
  assert.ok(store.includes('providerSpec(acc, { cwd: p.spec.cwd, agyExe: this.providers?.antigravityExe, resumeId: id })'));
  const card = readFileSync(new URL('../components/AgentCard.svelte', import.meta.url), 'utf8');
  assert.ok(card.includes("kindOf(a.agent).launch.adapter === 'claude' ? contextWindow(a.model, a.ctxTokens) : null"));
});
