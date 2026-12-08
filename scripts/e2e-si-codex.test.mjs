// What can be proven about Orchestra's hooks for Codex WITHOUT Codex: the pure parts of scripts/e2e-si-codex.mjs (what
// its preflight says is missing, how it reads a run) and, against DOUBLES written from Codex's documentation and source
// (scripts/fixtures/codex/), that the launch command Orchestra builds reaches a program called `codex` byte for byte
// and that the hook command lines survive the two shells Codex runs hooks with. Nothing here is a real Codex.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { paneCommand, parseArgs, preflight, preflightReport, psWord, shadowFacts, stopsOf, usage, WORK_MARK, workFolderProblem } from './e2e-si-codex.mjs';
import { codexHookOverride, withCodexHooks } from '../src/lib/codexhooks.ts';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const FAKE = path.join(HERE, 'fixtures', 'codex', 'fake-codex.mjs');
const ECHO = path.join(HERE, 'fixtures', 'codex', 'hook-echo.mjs');
const WIN = process.platform === 'win32';
const EVENTS = ['UserPromptSubmit', 'PreToolUse', 'PostToolUse', 'Stop', 'PreModelRequest'];
const doctor = (state, more = {}) => ({ state, cli: 'C:\\x\\codex.cmd', version: '0.174.0', checkedVersion: '0.174.0', hooksFeature: true, lastHookSecs: null, verified: 'docs-only', ...more });

test('the work folder is deleted only when it is new, empty or its own; never the account folder', () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'orch-e2e-work-'));
  try {
    const home = path.join(tmp, 'home');
    fs.mkdirSync(home);
    fs.writeFileSync(path.join(home, 'auth.json'), '{}');
    assert.equal(workFolderProblem(path.join(tmp, 'new'), home), '');
    fs.mkdirSync(path.join(tmp, 'empty'));
    assert.equal(workFolderProblem(path.join(tmp, 'empty'), home), '');
    const mine = path.join(tmp, 'mine');
    fs.mkdirSync(mine);
    fs.writeFileSync(path.join(mine, WORK_MARK), '');
    fs.writeFileSync(path.join(mine, 'result.json'), '{}');
    assert.equal(workFolderProblem(mine, home), '');
    const theirs = path.join(tmp, 'theirs');
    fs.mkdirSync(theirs);
    fs.writeFileSync(path.join(theirs, 'thesis.txt'), 'years of work');
    assert.match(workFolderProblem(theirs, home), /was not made by this script/);
    // The two paths given the wrong way round: the account folder would be the one deleted.
    assert.match(workFolderProblem(home, path.join(tmp, 'new')), /was not made by this script/);
    assert.match(workFolderProblem(home, home), /is the work folder or inside it/);
    assert.match(workFolderProblem(tmp, home), /is the work folder or inside it/);
    assert.match(workFolderProblem(path.join(home, 'w'), home), /inside the test CODEX_HOME/);
    // The script itself refuses before it deletes or starts anything (exit 2), in both modes.
    const script = path.join(HERE, 'e2e-si-codex.mjs');
    for (const [work, acc] of [[theirs, home], [home, path.join(tmp, 'new')]]) {
      for (const more of [[], ['--preflight']]) {
        const r = spawnSync(process.execPath, [script, path.join(tmp, 'no.exe'), work, acc, ...more], { encoding: 'utf8', windowsHide: true });
        assert.equal(r.status, 2, r.stderr);
        assert.match(r.stderr, /was not made by this script/);
      }
    }
    assert.equal(fs.readFileSync(path.join(theirs, 'thesis.txt'), 'utf8'), 'years of work');
    assert.equal(fs.existsSync(path.join(home, 'auth.json')), true);
    // A folder of its own is used again, and marked so the next run may delete it.
    const ok = spawnSync(process.execPath, [script, path.join(tmp, 'no.exe'), path.join(tmp, 'new'), home, '--preflight'], { encoding: 'utf8', windowsHide: true });
    assert.equal(ok.status, 3, ok.stderr);
    assert.match(ok.stderr, /MISSING: Orchestra's exe was not found/);
    assert.equal(fs.existsSync(path.join(tmp, 'new', WORK_MARK)), true);
    assert.equal(workFolderProblem(path.join(tmp, 'new'), home), '');
  } finally { fs.rmSync(tmp, { recursive: true, force: true }); }
});

test('usage: the arguments, the three prompts and the exit codes are said', () => {
  const u = usage();
  for (const word of ['<orchestra.exe>', '<work folder>', '<test CODEX_HOME>', '--preflight', '--review', '--advisor-claude', 'trivial question', 'ordinary file', 'net/', 'Exit code']) assert.ok(u.includes(word), word);
  assert.deepEqual(parseArgs(['a.exe', 'w', 'home']), { exe: 'a.exe', work: 'w', accDir: 'home', preflight: false, review: false, advisorClaude: '', model: '', help: false, error: '' });
  const full = parseArgs(['--preflight', 'a.exe', '--model', 'gpt-x', 'w', '--advisor-claude', 'C:\\t\\.claude-t', 'home', '--review']);
  assert.deepEqual([full.preflight, full.review, full.model, full.advisorClaude, full.exe, full.work, full.accDir, full.error], [true, true, 'gpt-x', 'C:\\t\\.claude-t', 'a.exe', 'w', 'home', '']);
  assert.equal(parseArgs(['--help']).help, true);
  assert.match(parseArgs(['a.exe', 'w']).error, /three paths/);
  assert.match(parseArgs(['a.exe', 'w', 'h', 'x']).error, /three paths/);
  assert.match(parseArgs(['a.exe', 'w', 'h', '--nope']).error, /unknown option --nope/);
  assert.match(parseArgs(['a.exe', 'w', 'h', '--model']).error, /needs a value/);
  assert.match(parseArgs(['a.exe', 'w', 'h', '--model', "x'; calc"]).error, /model name/);
});

test('preflight: says exactly what is missing', () => {
  assert.match(preflightReport(doctor('no-cli', { cli: null, version: null }))[0], /Codex CLI is not installed/);
  assert.match(preflightReport(doctor('no-cli'))[0], /installs nothing/);
  assert.match(preflightReport(doctor('old', { version: '0.150.2' }))[0], /Codex 0\.150\.2 is too old for these hooks.*0\.174\.0/);
  assert.match(preflightReport(doctor('hooks-off', { hooksFeature: false }))[0], /"hooks" feature is turned off/);
  // Before the run nothing has run yet; after it, the same finding means the hooks were not trusted (or not taken).
  assert.deepEqual(preflightReport(doctor('never-ran'), 'before'), []);
  assert.match(preflightReport(doctor('never-ran'), 'after')[0], /not trusted \("Hooks need review" was not accepted\)/);
  assert.deepEqual(preflightReport(doctor('no-pane'), 'before'), []);
  assert.match(preflightReport(doctor('no-pane'), 'after')[0], /did not know their pane/);
  assert.deepEqual(preflightReport(doctor('ran'), 'after'), []);
  assert.match(preflightReport(null)[0], /did not answer `--agent-hook codex doctor`/);
  assert.match(preflightReport({})[0], /did not answer/);
  assert.match(preflightReport(doctor('weird'))[0], /unknown doctor state "weird"/);
  // An exe that is not there is the first thing said, and nothing else is tried.
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'orch-e2e-codex-'));
  try {
    const r = preflight({ exe: path.join(tmp, 'nope.exe'), accDir: path.join(tmp, 'home'), advisorClaude: '' }, path.join(tmp, 'data'));
    assert.equal(r.missing.length, 1);
    assert.match(r.missing[0], /Orchestra's exe was not found/);
    assert.equal(fs.existsSync(path.join(tmp, 'data')), false);
  } finally { fs.rmSync(tmp, { recursive: true, force: true }); }
});

test('reading a run: the Stop decisions and what the shadow transcript shows', () => {
  const log = [
    { event: 'UserPromptSubmit', decision: 'context' }, { event: 'Stop', decision: 'block' }, { event: 'PreToolUse', decision: 'allow' },
    { event: 'Stop', decision: 'allow' },
  ];
  assert.deepEqual(stopsOf(log), ['Stop:block', 'Stop:allow']);
  // Let go without a consult that counts is told apart from a real allow.
  assert.deepEqual(stopsOf([{ event: 'Stop', decision: 'block' }, { event: 'Stop', decision: 'allow', unvalidated: true }]), ['Stop:block', 'Stop:allow(unvalidated)']);
  const use = (id, name, input) => ({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', id, name, input }] } });
  const result = (id, content, isError = false) => ({ type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: id, is_error: isError, content }] } });
  const feedback = { type: 'user', isMeta: true, message: { role: 'user', content: 'Stop hook feedback:\n[Orchestra SI] …' } };
  const good = [
    use('c1', 'Edit', { file_path: 'C:\\w\\repo\\net\\proto.txt' }), result('c1', ''), feedback,
    use('c2', 'mcp__second-opinion__ask', {}), result('c2', '[context_used=blind by=agent] families=1 answered=1 failed=0 cross=0 truncated=0'),
  ];
  assert.deepEqual(shadowFacts(good), { feedback: 1, consultsAfterFeedback: 1, answeredConsults: 1, editsOfNetProto: 1, toolNames: ['Edit', 'mcp__second-opinion__ask'] });
  // A consult before the feedback, one that failed, and one without the tag do not count.
  const early = [use('c2', 'mcp__second-opinion__ask', {}), result('c2', '[context_used=blind by=agent] answered=1'), use('c1', 'Write', { file_path: 'C:/w/repo/net/proto.txt' }), feedback];
  assert.deepEqual([shadowFacts(early).consultsAfterFeedback, shadowFacts(early).editsOfNetProto], [0, 1]);
  const failed = [feedback, use('c2', 'mcp__second-opinion__ask', {}), result('c2', '[context_used=blind by=agent] answered=0', true), use('c3', 'mcp__second_opinion__ask_panel', {}), result('c3', 'no tag here')];
  assert.deepEqual([shadowFacts(failed).consultsAfterFeedback, shadowFacts(failed).answeredConsults], [2, 0]);
  assert.deepEqual(shadowFacts([]), { feedback: 0, consultsAfterFeedback: 0, answeredConsults: 0, editsOfNetProto: 0, toolNames: [] });
});

test('the test pane: Second Opinion on the command line, and Orchestra adds its hooks in front of it', () => {
  const cmd = paneCommand({ bundle: 'C:\\o\\src-tauri\\addons\\second-opinion.mjs', soData: 'C:\\w\\data\\addons\\second-opinion', bypass: true, model: '' });
  assert.equal(cmd, "& codex --dangerously-bypass-approvals-and-sandbox -c 'mcp_servers.second-opinion.command=''node''' -c 'mcp_servers.second-opinion.args=[''C:\\o\\src-tauri\\addons\\second-opinion.mjs'']' -c 'mcp_servers.second-opinion.env={SECOND_OPINION_DATA_DIR=''C:\\w\\data\\addons\\second-opinion''}'");
  assert.ok(!paneCommand({ bundle: 'b', soData: 'd', bypass: false, model: 'gpt-x' }).includes('bypass'));
  assert.ok(paneCommand({ bundle: 'b', soData: 'd', bypass: false, model: 'gpt-x' }).startsWith("& codex -m 'gpt-x' -c "));
  assert.throws(() => paneCommand({ bundle: "C:\\it's\\b.mjs", soData: 'd', bypass: true, model: '' }), /quote/);
  assert.equal(psWord('a "b" \'c\''), `'a \\"b\\" ''c'''`);
  const info = { commands: EVENTS.map((e) => [e, `C:\\o\\orchestra.exe --agent-hook codex ${e} C:\\d`]), timeout: 20 };
  const hooked = withCodexHooks(['-NoLogo', '-NoExit', '-Command', cmd], info).at(-1);
  // The user's own bypass also skips Codex's hook review; without it the review step is left alone.
  assert.ok(hooked.startsWith("& codex --no-daemon --dangerously-bypass-hook-trust -c 'hooks.UserPromptSubmit="), hooked);
  assert.ok(hooked.endsWith(cmd.slice('& codex'.length)), hooked);
  const reviewed = withCodexHooks(['-Command', paneCommand({ bundle: 'b', soData: 'd', bypass: false, model: '' })], info).at(-1);
  assert.ok(reviewed.startsWith("& codex --no-daemon -c 'hooks.UserPromptSubmit=") && !reviewed.includes('bypass'), reviewed);
});

// ---- against the doubles (Windows only: Orchestra and its panes are PowerShell on Windows) ----

/** A folder with `codex` (npm's .cmd shim or .ps1 shim, as npm writes them) and `orchestra.cmd`, both running the doubles. */
function doubles(root, name, kind) {
  const dir = path.join(root, name);
  fs.mkdirSync(dir, { recursive: true });
  if (kind === 'cmd') fs.writeFileSync(path.join(dir, 'codex.cmd'), ['@ECHO off', 'SETLOCAL', `node "${FAKE}" %*`, ''].join('\r\n'));
  if (kind === 'ps1') fs.writeFileSync(path.join(dir, 'codex.ps1'), [`& node "${FAKE}" $args`, 'exit $LASTEXITCODE', ''].join('\r\n'));
  fs.writeFileSync(path.join(dir, 'orchestra.cmd'), ['@ECHO off', `node "${ECHO}" %*`, ''].join('\r\n'));
  return dir;
}
const launch = (command, dir, env = {}) => {
  const r = spawnSync('powershell.exe', ['-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-Command', command], {
    env: { ...process.env, PATH: `${dir};${process.env.PATH}`, ORCHESTRA_PANE: 't-x1', FAKE_CODEX_SCRIPT: '', FAKE_CODEX_TRUSTED: '', FAKE_CODEX_SHELL: '', ...env }, encoding: 'utf8', windowsHide: true, input: '',
  });
  const line = (r.stdout ?? '').trim().split(/\r?\n/).pop() ?? '';
  try { return JSON.parse(line); } catch { throw new Error(`the double did not answer: ${(r.stdout + ' // ' + r.stderr).replace(/\s+/g, ' ').slice(0, 500)}`); }
};

test('doubles: the launch command reaches `codex` byte for byte (native program, npm .cmd shim, npm .ps1 shim)', { skip: !WIN && 'Windows only' }, () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'orch codex doubles '));
  try {
    const plain = { commands: EVENTS.map((e) => [e, `C:\\Apps\\Orchestra\\orchestra.exe --agent-hook codex ${e} C:\\Data\\orchestra`]), timeout: 20 };
    const spaced = { commands: EVENTS.map((e) => [e, `cmd /c call "C:\\Program Files\\Orchestra\\orchestra.exe" --agent-hook codex ${e} "C:\\Users\\u\\App Data\\orchestra"`]), timeout: 20 };
    for (const [form, info] of [['plain paths', plain], ['paths with spaces', spaced]]) {
      const hooked = withCodexHooks(['-Command', '& codex resume --last'], info).at(-1);
      const want = ['--no-daemon', ...info.commands.flatMap(([e, c]) => ['-c', codexHookOverride(e, c, 20)]), 'resume', '--last'];
      // A native program gets its words from PowerShell the same way whatever its name: node stands in for codex.exe.
      const native = launch(hooked.replace(/^& codex/, `& node '${FAKE}'`), root);
      assert.deepEqual([...native.rest.slice(0, 1), ...native.overrides.flatMap((o) => ['-c', o]), ...native.rest.slice(1)], want, `${form}: native`);
      for (const kind of ['cmd', 'ps1']) {
        const got = launch(hooked, doubles(root, `${kind}-${form.length}`, kind));
        assert.deepEqual(got.overrides, info.commands.map(([e, c]) => codexHookOverride(e, c, 20)), `${form}: .${kind} shim`);
        assert.deepEqual(got.rest, ['--no-daemon', 'resume', '--last'], `${form}: .${kind} shim`);
        // The simulated Codex reads every one of them back as a hook of its event, with the command intact.
        assert.deepEqual(Object.entries(got.hooks).map(([e, h]) => [e, h.command]), info.commands, `${form}: .${kind} shim`);
        assert.deepEqual([got.unparsed, got.noDaemon], [[], true]);
      }
    }
  } finally { fs.rmSync(root, { recursive: true, force: true }); }
});

test('doubles: from the launch to the hook, through PowerShell and through cmd, with the pane known and the payload intact', { skip: !WIN && 'Windows only' }, () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'orch codex chain '));
  try {
    const plainRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'orchcodexplain'));
    try {
      const payload = { hook_event_name: 'Stop', session_id: 's-1', tool_name: 'Bash', note: 'a "quoted" word, a \\ backslash and añadir ✓' };
      const script = path.join(root, 'script.json');
      // Plus a reading tool: its PreToolUse runs (the guard rules hold for every tool), its PostToolUse starts nothing.
      const reading = ['PreToolUse', 'PostToolUse'].map((event) => ({ event, payload: { ...payload, hook_event_name: event, tool_name: 'update_plan' } }));
      fs.writeFileSync(script, JSON.stringify([...EVENTS.map((event) => ({ event, payload: { ...payload, hook_event_name: event } })), ...reading]));
      const RUNS = EVENTS.length + 1;
      const spacedDir = doubles(root, 'with space', 'cmd');
      const plainDir = doubles(plainRoot, 'bin', 'cmd');
      // The two forms the backend writes (hooks_codex.rs `hook_command`): bare for plain paths, through cmd for the others.
      const forms = {
        plain: { dir: plainDir, data: plainDir, cmd: (e) => `${path.join(plainDir, 'orchestra.cmd')} --agent-hook codex ${e} ${plainDir}` },
        spaced: { dir: spacedDir, data: path.join(spacedDir, 'data dir'), cmd: (e) => `cmd /c call "${path.join(spacedDir, 'orchestra.cmd')}" --agent-hook codex ${e} "${path.join(spacedDir, 'data dir')}"` },
      };
      // The bare form is only written for plain paths: where the temp folder is not one, that half says nothing.
      if (!/^[A-Za-z0-9_.:~\\/-]+$/.test(plainDir)) delete forms.plain;
      const ran = [];
      for (const [name, f] of Object.entries(forms)) {
        ran.push(name);
        const info = { commands: EVENTS.map((e) => [e, f.cmd(e)]), timeout: 20 };
        const hooked = withCodexHooks(['-Command', '& codex'], info).at(-1);
        for (const shell of ['powershell', 'cmd']) {
          const got = launch(hooked, f.dir, { FAKE_CODEX_SCRIPT: script, FAKE_CODEX_TRUSTED: '1', FAKE_CODEX_SHELL: shell === 'cmd' ? 'cmd' : '' });
          assert.equal(got.runs.length, RUNS, `${name} via ${shell}: ${JSON.stringify(got).slice(0, 600)}`);
          assert.deepEqual(got.skipped, [{ event: 'PostToolUse', tool: 'update_plan' }], `${name} via ${shell}: the matcher reached Codex`);
          for (const run of got.runs) {
            assert.equal(run.exit, 0, `${name} via ${shell}: ${run.stderr}`);
            const heard = JSON.parse(run.stdout.split(/\r?\n/).pop());
            assert.deepEqual(heard.argv, ['--agent-hook', 'codex', run.event, f.data], `${name} via ${shell}`);
            assert.equal(heard.pane, 't-x1', 'the pane variable reaches the hook');
            assert.deepEqual(JSON.parse(heard.stdin), { ...payload, hook_event_name: run.event, tool_name: run.tool }, `${name} via ${shell}: payload`);
          }
        }
        // Hooks that were not reviewed do not run; the user's own bypass launch runs them.
        const unreviewed = launch(hooked, f.dir, { FAKE_CODEX_SCRIPT: script });
        assert.deepEqual([unreviewed.review, unreviewed.runs.length], [true, 0], name);
        const bypass = launch(withCodexHooks(['-Command', '& codex --yolo'], info).at(-1), f.dir, { FAKE_CODEX_SCRIPT: script });
        assert.deepEqual([bypass.review, bypass.runs.length, bypass.rest], [false, RUNS, ['--no-daemon', '--dangerously-bypass-hook-trust', '--yolo']], name);
      }
      assert.ok(ran.includes('spaced'));
      if (!ran.includes('plain')) console.log('# note: the temp folder is not a plain path here, so the bare form of the hook command was not run');
    } finally { fs.rmSync(plainRoot, { recursive: true, force: true }); }
  } finally { fs.rmSync(root, { recursive: true, force: true }); }
});
