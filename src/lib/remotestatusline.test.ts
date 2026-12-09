import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import {
  COMMAND, LINE_AWK, MARK, installStatusLine, isOurs, ourEntry, removeStatusLine, rslView, statusLineState, utf8B64, wrapCommand, wrappedEntry,
} from './remotestatusline.ts';

const BOM = String.fromCharCode(0xfeff);

test('the command: marker first, OSC 7502 to the tty, tmux passthrough, POSIX tools only', () => {
  assert.ok(COMMAND.startsWith(`${MARK} v1; `));
  assert.ok(COMMAND.includes(String.raw`printf '\033]7502;%s;%s\007' "$b" "$g"`));
  assert.ok(COMMAND.includes('Ptmux;'), 'inside tmux it goes through the DCS passthrough');
  assert.ok(COMMAND.includes('( : >/dev/tty ) 2>/dev/null'), 'open test in a subshell: a failed `:` redirection kills sh');
  assert.ok(!/\{ : >/.test(COMMAND));
  assert.ok(COMMAND.includes('readlink "/proc/$p/fd/0"'), 'no controlling tty: the pty of a parent');
  assert.ok(!/\bjq\b/.test(COMMAND), 'no jq: it is not on every server');
  assert.ok(!LINE_AWK.includes("'"), 'the awk program sits between single quotes');
  assert.ok(COMMAND.endsWith(String.raw`' 2>/dev/null || printf 'claude'`));
  assert.ok(!/WHIP|ORCHESTRA_/.test(COMMAND), 'no environment hooks of any app');
  assert.ok(isOurs(COMMAND));
});

test('state: none, ours (current / outdated), other, invalid', () => {
  assert.deepEqual(statusLineState(''), { kind: 'none' });
  assert.deepEqual(statusLineState(' \n'), { kind: 'none' });
  assert.deepEqual(statusLineState('{"model":"opus"}'), { kind: 'none' });
  assert.deepEqual(statusLineState('{"statusLine":null}'), { kind: 'none' });
  assert.deepEqual(statusLineState(JSON.stringify({ statusLine: ourEntry(null) })), { kind: 'ours', current: true, wrapped: false });
  assert.deepEqual(statusLineState(JSON.stringify({ statusLine: { type: 'command', command: `${MARK} v0; echo old` } })), { kind: 'ours', current: false, wrapped: false });
  assert.deepEqual(statusLineState('{"statusLine":{"type":"command","command":"~/bar.sh"}}'), { kind: 'other', command: '~/bar.sh' });
  // A look-alike is not ours: the marker must be the very start.
  assert.equal(statusLineState(JSON.stringify({ statusLine: { command: `echo; ${MARK} v1; x` } })).kind, 'other');
  assert.equal(statusLineState('{not json').kind, 'invalid');
  assert.equal(statusLineState('[1,2]').kind, 'invalid');
  assert.equal(statusLineState('"text"').kind, 'invalid');
  assert.deepEqual(statusLineState(`${BOM}{"a":1}`), { kind: 'none' }, 'a BOM is tolerated');
});

test('install: keeps the rest of the file, is recognised and idempotent', () => {
  const before = '{"model": "opus", "permissions": {"allow": ["Bash(ls)"]}, "env": {"X": "1"}}';
  const r = installStatusLine(before, false);
  assert.ok(r.ok);
  const v = JSON.parse(r.text);
  assert.equal(v.model, 'opus');
  assert.deepEqual(v.permissions, { allow: ['Bash(ls)'] });
  assert.deepEqual(v.env, { X: '1' });
  assert.deepEqual(v.statusLine, { type: 'command', command: COMMAND });
  assert.deepEqual(r.entry, v.statusLine, 'what the dialog shows is what is written');
  assert.ok(r.text.endsWith('}\n'));
  const again = installStatusLine(r.text, false);
  assert.ok(again.ok);
  assert.equal(again.text, r.text);
  // Missing or empty file: created with only our entry.
  const fresh = installStatusLine('', false);
  assert.ok(fresh.ok);
  assert.deepEqual(Object.keys(JSON.parse(fresh.text)), ['statusLine']);
});

test('install: never over a foreign status line unless asked to wrap; never over a broken file', () => {
  const theirs = '{"statusLine": {"type": "command", "command": "~/bar.sh", "padding": 2}, "a": 1}';
  assert.deepEqual(installStatusLine(theirs, false), { ok: false, reason: 'other' });
  assert.deepEqual(installStatusLine('{"statusLine": "weird"}', true), { ok: false, reason: 'other' }, 'nothing runnable to wrap');
  assert.deepEqual(installStatusLine('{broken', true), { ok: false, reason: 'invalid' });
  assert.deepEqual(installStatusLine('[]', false), { ok: false, reason: 'invalid' });
});

test('wrap: the user\'s entry is kept inside and comes back exactly on removal', () => {
  const entry = { type: 'command', command: "~/bar.sh --x 'quoted' \"$HOME\" ; echo é", padding: 2 };
  const theirs = JSON.stringify({ a: 1, statusLine: entry, z: [1] });
  const r = installStatusLine(theirs, true);
  assert.ok(r.ok);
  const v = JSON.parse(r.text);
  assert.equal(v.statusLine.padding, 2, 'their other fields stay');
  assert.equal(v.statusLine.command, wrapCommand(entry));
  assert.deepEqual(wrappedEntry(v.statusLine.command), entry);
  assert.deepEqual(statusLineState(r.text), { kind: 'ours', current: true, wrapped: true });
  // Only base64 between the quotes: nothing of theirs can break out of the shell string.
  assert.match(v.statusLine.command, /^: orchestra-statusline v1 wrap; e='[A-Za-z0-9+/=]+'; c='[A-Za-z0-9+/=]+'; /);
  // Installing again (e.g. an update) keeps wrapping the same entry.
  const again = installStatusLine(r.text, false);
  assert.ok(again.ok);
  assert.equal(again.text, r.text);
  const back = removeStatusLine(r.text)!;
  assert.deepEqual(JSON.parse(back), { a: 1, statusLine: entry, z: [1] });
});

test('remove: only ours; the rest stays; nothing to do otherwise', () => {
  const r = installStatusLine('{"a": 1}', false);
  assert.ok(r.ok);
  const without = removeStatusLine(r.text)!;
  assert.deepEqual(JSON.parse(without), { a: 1 });
  assert.equal(removeStatusLine('{"statusLine": {"type": "command", "command": "~/bar.sh"}}'), null, 'never someone else\'s');
  assert.equal(removeStatusLine('{"a": 1}'), null);
  assert.equal(removeStatusLine('{oops'), null);
  // An older version of ours is removed too.
  assert.deepEqual(JSON.parse(removeStatusLine(JSON.stringify({ b: 2, statusLine: { command: `${MARK} v0; x` } }))!), { b: 2 });
});

test('wrappedEntry: damaged or foreign payloads are not trusted', () => {
  assert.equal(wrappedEntry(COMMAND), null);
  assert.equal(wrappedEntry(`${MARK} v1 wrap; e='%%%'; c=''; x`), null);
  assert.equal(wrappedEntry(`${MARK} v1 wrap; e='${Buffer.from('[1]').toString('base64')}'; c=''; x`), null, 'must be an object');
});

// ---------- the command itself, run by a real POSIX sh (Git Bash on Windows, sh on Linux) ----------

const SAMPLE = JSON.stringify({
  session_id: '0f5a2c3e-1b2d-4c5e-8f90-123456789abc', model: { id: 'claude-opus-5-5', display_name: 'Opus 5.5' },
  workspace: { current_dir: '/srv/a "b"', added_dirs: ['x', 'y'] },
  rate_limits: { five_hour: { used_percentage: 23.5, resets_at: 1893456000 }, seven_day: { used_percentage: 71 } },
  cost: { total_cost_usd: 1.2345, total_lines_added: 38, total_lines_removed: 4, total_duration_ms: null },
  context_window: { context_window_size: 200000, used_percentage: 41.6, current_usage: { input_tokens: 5 } },
  effort: { level: 'medium' }, exceeds_200k_tokens: false,
});

// The command forks a dozen small programs (cat, base64, git, awk...). Under Git Bash each fork costs far more than on
// Linux, and on a busy Windows CI runner (every test file runs in parallel) one run has taken more than 15 s. The deadline
// only stops a sh that really hangs, so it is generous; running out of it fails with its own message, never as an empty
// line that looks like a wrong answer.
const SH_DEADLINE_MS = 120_000;
function runSh(cmd: string, input: string): string | null {
  try {
    return execFileSync('sh', ['-c', cmd], { input, encoding: 'utf8', stdio: ['pipe', 'pipe', 'ignore'], timeout: SH_DEADLINE_MS, cwd: process.platform === 'win32' ? process.env.TEMP : '/tmp' });
  } catch (e) {
    const err = e as { code?: string; stdout?: string };
    if (err.code === 'ENOENT') return null;
    if (err.code === 'ETIMEDOUT') throw new Error(`sh did not finish in ${SH_DEADLINE_MS / 1000} s (output so far: ${JSON.stringify(err.stdout ?? '')})`);
    return err.stdout ?? '';
  }
}
const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, '');

test('the command prints the line inside Claude (real sh + awk)', (t) => {
  const line = runSh(COMMAND, SAMPLE);
  if (line === null) { t.skip('no sh on this machine'); return; }
  assert.equal(strip(line), 'Opus 5.5 · ctx ━━─── 42% · $1.23 · medium · 5h ━──── 24%', JSON.stringify(line));
  assert.ok(line.startsWith('\x1b[1;38;5;173mOpus 5.5\x1b[0m'));
  assert.ok(!line.includes('\x1b]7502'), 'the OSC goes to the tty, never into Claude\'s line');
  assert.equal(strip(runSh(COMMAND, '{"model":{"display_name":"Fable 5"}}')!), 'Fable 5');
  assert.equal(strip(runSh(COMMAND, 'not json')!), 'claude', 'garbage in: at least a name');
});

test('the wrapping command runs the user\'s command with the same input', (t) => {
  const out = runSh(wrapCommand({ type: 'command', command: "printf 'theirs:'; head -c 13" }), SAMPLE);
  if (out === null) { t.skip('no sh on this machine'); return; }
  assert.equal(out, 'theirs:{"session_id"');
});

const unb64 = (s: string) => Buffer.from(s, 'base64').toString('utf8');

test('dialog view: what is offered for each server file, and the compare-and-swap pair', () => {
  assert.deepEqual(rslView({ state: 'link', content: '' }), { kind: 'refuse', why: 'link' });
  assert.deepEqual(rslView({ state: 'other', content: '' }), { kind: 'refuse', why: 'notFile' });
  assert.equal(rslView({ state: 'file', content: '{oops' }).kind, 'refuse');
  // No file yet: installs into a new one, and the write requires that it still does not exist.
  const none = rslView({ state: 'none', content: '' });
  assert.ok(none.kind === 'offer' && none.mode === 'install' && none.expected === null);
  if (none.kind === 'offer') assert.deepEqual(JSON.parse(unb64(none.next)), { statusLine: { type: 'command', command: COMMAND } });
  // A file: the expected content is exactly what was read (byte for byte, UTF-8).
  const content = '{"model": "opus", "x": "ñ"}';
  const v = rslView({ state: 'file', content });
  assert.ok(v.kind === 'offer' && v.mode === 'install');
  if (v.kind === 'offer') {
    assert.equal(unb64(v.expected!), content);
    assert.deepEqual(v.entry, { type: 'command', command: COMMAND }, 'the dialog shows the entry that is written');
  }
  // Someone else's: only a wrap is offered, and their command is shown.
  const o = rslView({ state: 'file', content: '{"statusLine": {"type": "command", "command": "~/bar.sh"}}' });
  assert.ok(o.kind === 'offer' && o.mode === 'wrap' && o.foreign === '~/bar.sh');
  // Ours and current: removal is offered; ours outdated: update.
  const inst = installStatusLine(content, false);
  assert.ok(inst.ok);
  const cur = rslView({ state: 'file', content: inst.text });
  assert.ok(cur.kind === 'installed' && !cur.wrapped);
  if (cur.kind === 'installed') assert.deepEqual(JSON.parse(unb64(cur.next)), { model: 'opus', x: 'ñ' });
  const old = rslView({ state: 'file', content: JSON.stringify({ statusLine: { type: 'command', command: `${MARK} v0; x` } }) });
  assert.ok(old.kind === 'offer' && old.mode === 'update');
  assert.equal(utf8B64('ñ'), 'w7E=');
});

test('review fixes: a newer Orchestra entry is not downgraded; an unrunnable statusLine is refused with its own reason', () => {
  const newer = JSON.stringify({ statusLine: { type: 'command', command: `${MARK} v9; echo future` } });
  assert.deepEqual(statusLineState(newer), { kind: 'ours', current: true, wrapped: false });
  assert.equal(rslView({ state: 'file', content: newer }).kind, 'installed', 'only removal is offered');
  assert.deepEqual(rslView({ state: 'file', content: '{"statusLine": "a string"}' }), { kind: 'refuse', why: 'notRunnable' });
});
