import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  CODEX_DOCTOR_STATES, codexDoctorKey, codexDoctorText, codexHookOverride, codexHookedPane, codexHooksMissing, codexHooksSource, codexHooksUsable, codexOffMenu,
  codexPane, psWord, withCodexHooks, CODEX_POST_MATCHER, codexHooksProblem, type CodexDoctor, type CodexHooksInfo,
} from './codexhooks.ts';
import { siAvailable, siExperimental } from './simode.ts';
import { DEFAULTS, clampSettings } from './settings.ts';
import { codexSpec } from './model.ts';
import en from './locales/en/codexhooks.ts';
import es from './locales/es/codexhooks.ts';

const EVENTS = ['UserPromptSubmit', 'PreToolUse', 'PostToolUse', 'Stop', 'PreModelRequest'];
// The two forms the backend writes (hooks_codex.rs `hook_command`): bare for plain paths, through cmd for the others.
const plain: CodexHooksInfo = { commands: EVENTS.map((e) => [e, `C:\\Apps\\Orchestra\\orchestra.exe --agent-hook codex ${e} C:\\Data\\orchestra`]), timeout: 20 };
const spaced: CodexHooksInfo = { commands: EVENTS.map((e) => [e, `cmd /c call "C:\\Program Files\\Orchestra\\orchestra.exe" --agent-hook codex ${e} "C:\\Users\\u\\App Data\\orchestra"`]), timeout: 20 };
const ps = (cmd: string) => ['-NoLogo', '-NoExit', '-Command', cmd];
const pane = (cmd: string, kind = 'agent') => ({ kind, spec: { args: ps(cmd) } });
const last = (a: string[]) => a[a.length - 1];

test('which panes run Codex itself', () => {
  for (const cmd of ['& codex', '&codex', '& codex resume 019b2c4e-7a10-7d43-9c1e-5f2a6b7c8d90', '& codex resume --last', '& codex fork x', '& codex --model gpt-x', '& codex --no-daemon']) {
    assert.equal(codexPane(pane(cmd)), true, cmd);
  }
  for (const cmd of ['& codex login', '& codex logout', "& codex mcp login 'linear'", '& codex exec "do it"', '& codex features list', '& codex --remote ws://127.0.0.1:1', '& codex resume --last --remote=ws://x',
    '& codexx', '& codex-helper', '& claude', '& opencode', 'codex', '']) {
    assert.equal(codexPane(pane(cmd)), false, cmd);
  }
  assert.equal(codexPane(pane('& codex', 'shell')), false);
  assert.equal(codexPane({ kind: 'agent', spec: {} }), false);
  assert.equal(codexPane({ kind: 'agent', spec: codexSpec() }), true);
});

test('with the setting off, or hooks that cannot be written, the launch is byte for byte the one of today', () => {
  const args = ps('& codex resume --last');
  assert.deepEqual(withCodexHooks(args, null), args);
  assert.deepEqual(withCodexHooks(args, undefined), args);
  assert.deepEqual(withCodexHooks(args, { commands: [], timeout: 20 }), args);
  assert.notEqual(withCodexHooks(args, null), args, 'a copy: the spec is never edited');
  // Programs and sub-commands the hooks are not for.
  for (const cmd of ['& codex login', "& codex mcp login 'x'", '& codex exec "x"', '& codex --remote ws://x', '& claude', '& opencode', '']) {
    assert.deepEqual(withCodexHooks(ps(cmd), plain), ps(cmd), cmd);
  }
  assert.deepEqual(withCodexHooks([], plain), []);
});

test('the hooks go on the command line: no daemon, one -c per event, the rest where it was', () => {
  const out = withCodexHooks(ps('& codex'), plain);
  assert.deepEqual(out.slice(0, 3), ['-NoLogo', '-NoExit', '-Command']);
  const matcher = (e: string) => (e === 'PostToolUse' ? `matcher=''${CODEX_POST_MATCHER}'',` : '');
  assert.equal(last(out), '& codex --no-daemon ' + EVENTS.map((e) =>
    `-c 'hooks.${e}=[{${matcher(e)}hooks=[{type=''command'',command=''C:\\Apps\\Orchestra\\orchestra.exe --agent-hook codex ${e} C:\\Data\\orchestra'',timeout=20}]}]'`).join(' '));
  // What followed `& codex` stays last, untouched.
  const resumed = last(withCodexHooks(ps('& codex resume 019b2c4e-7a10-7d43-9c1e-5f2a6b7c8d90'), plain));
  assert.ok(resumed.startsWith("& codex --no-daemon -c 'hooks.UserPromptSubmit="), resumed);
  assert.ok(resumed.endsWith("}]' resume 019b2c4e-7a10-7d43-9c1e-5f2a6b7c8d90"), resumed);
  assert.equal(resumed.split(' -c ').length - 1, EVENTS.length);
  // A path with spaces: the quotes of the command are escaped for the program PowerShell 5.1 starts.
  const quoted = last(withCodexHooks(ps('& codex'), spaced));
  assert.ok(quoted.includes(`command=''cmd /c call \\"C:\\Program Files\\Orchestra\\orchestra.exe\\" --agent-hook codex Stop \\"C:\\Users\\u\\App Data\\orchestra\\"'',timeout=20`), quoted);
  // Nothing of the pane in it: Codex trusts a hook by the hash of its declaration, so it must not change per pane.
  assert.equal(last(withCodexHooks(ps('& codex'), plain)), last(out));
  assert.ok(!/p-[0-9a-z]/.test(last(out)) && !last(out).includes('ORCHESTRA_PANE'));
  // An option already there is not repeated (Codex refuses a flag given twice); hooks already given are left alone.
  const own = last(withCodexHooks(ps('& codex --no-daemon --model x'), plain));
  assert.equal(own.split('--no-daemon').length - 1, 1, own);
  assert.ok(own.endsWith("}]' --no-daemon --model x"), own);
  const given = ps("& codex -c 'hooks.Stop=[]'");
  assert.deepEqual(withCodexHooks(given, plain), given);
});

test("Codex's review of new hooks is skipped only in a launch the user already runs without approvals", () => {
  for (const cmd of ['& codex', '& codex resume --last', '& codex --full-auto', '& codex --model yolo']) {
    assert.ok(!last(withCodexHooks(ps(cmd), plain)).includes('--dangerously-bypass-hook-trust'), cmd);
  }
  for (const cmd of ['& codex --yolo', '& codex --dangerously-bypass-approvals-and-sandbox', '& codex resume --last --yolo']) {
    const out = last(withCodexHooks(ps(cmd), plain));
    assert.ok(out.startsWith('& codex --no-daemon --dangerously-bypass-hook-trust -c '), out);
  }
  const twice = last(withCodexHooks(ps('& codex --yolo --dangerously-bypass-hook-trust'), plain));
  assert.equal(twice.split('--dangerously-bypass-hook-trust').length - 1, 1);
});

test('one word of a PowerShell 5.1 command line', () => {
  assert.equal(psWord('plain'), "'plain'");
  assert.equal(psWord("it's"), "'it''s'");
  assert.equal(psWord('say "hi"'), `'say \\"hi\\"'`);
  // Backslashes before a quote are doubled, the others are not.
  assert.equal(psWord('C:\\a\\b "x\\"'), `'C:\\a\\b \\"x\\\\\\"'`);
  assert.equal(psWord('$env:X `n %PATH%'), "'$env:X `n %PATH%'");
  assert.equal(codexHookOverride('Stop', 'x.exe a', 5), "hooks.Stop=[{hooks=[{type='command',command='x.exe a',timeout=5}]}]");
});

test('what the backend says is not passed on blindly', () => {
  assert.equal(codexHooksUsable(plain), true);
  assert.equal(codexHooksUsable(spaced), true);
  const bad = (commands: unknown, timeout: unknown = 20) => assert.equal(codexHooksUsable({ commands, timeout } as CodexHooksInfo), false, JSON.stringify(commands));
  bad([]);
  bad([['Stop', "C:\\it's\\orchestra.exe --agent-hook codex Stop C:\\d"]]); // a TOML literal string cannot hold a quote
  bad([['Stop', 'a\nb']]);
  bad([['Stop', '']]);
  bad([['Stop', 'x'.repeat(1001)]]);
  bad([["Stop=[]\nx", 'x.exe']]);
  bad([['Stop', 7]]);
  bad([['Stop']]);
  bad('x');
  bad(plain.commands, 0);
  bad(plain.commands, 601);
  bad(plain.commands, '20');
  assert.equal(codexHooksUsable(null), false);
  for (const info of [{ commands: [['Stop', "a'b"]], timeout: 20 }, { commands: [['Stop', 'ok'], ['Pre Tool', 'ok']], timeout: 20 }] as CodexHooksInfo[]) {
    assert.deepEqual(withCodexHooks(ps('& codex'), info), ps('& codex'));
  }
});

test('the mode is offered in a Codex pane only while Orchestra launches it with the hooks, and as experimental', () => {
  const codex = pane('& codex');
  try {
    // Out of the box: the setting is off.
    assert.equal(DEFAULTS.codexHooks, false);
    assert.equal(clampSettings({ codexHooks: 'yes' }).codexHooks, false);
    assert.equal(clampSettings({ codexHooks: true }).codexHooks, true);
    assert.deepEqual([codexHookedPane(codex), siAvailable(codex), codexHooksMissing(codex)], [false, false, 'off']);
    codexHooksSource(() => ({ on: true, info: null }));
    assert.deepEqual([codexHookedPane(codex), siAvailable(codex), codexHooksMissing(codex)], [false, false, 'unsupported']);
    codexHooksSource(() => ({ on: true, info: { commands: [], timeout: 20 } }));
    assert.deepEqual([siAvailable(codex), codexHooksMissing(codex)], [false, 'unsupported']);
    codexHooksSource(() => ({ on: true, info: plain }));
    assert.deepEqual([codexHookedPane(codex), siAvailable(codex), siExperimental(codex), codexHooksMissing(codex)], [true, true, true, null]);
    // Its sign-in, another agent and a plain terminal: no.
    for (const other of [pane('& codex login'), pane("& codex mcp login 'x'"), pane('& codex exec "x"'), pane('& codex', 'shell')]) {
      assert.deepEqual([codexHookedPane(other), siAvailable(other), codexHooksMissing(other)], [false, false, null]);
    }
    assert.equal(codexHooksMissing(pane('& claude')), null);
    codexHooksSource(() => ({ on: false, info: plain }));
    assert.deepEqual([codexHookedPane(codex), siAvailable(codex)], [false, false]);
  } finally {
    codexHooksSource(() => ({ on: false, info: null }));
  }
});

test('the menu of a Codex pane without the hooks says where they are turned on', () => {
  let opened = 0;
  for (const why of ['off', 'unsupported'] as const) {
    const m = codexOffMenu(why, () => { opened += 1; });
    assert.deepEqual(m.map((i) => [i.id, !!i.disabled]), [['codex-hooks', true], ['settings', false]]);
    assert.equal(m[0].label, en[`codexhooks.menu.${why}`].replace('{code}', 'cx-unknown'));
    m[1].run?.();
  }
  assert.equal(opened, 2);
});

test('every finding of the doctor has its sentence, in both languages, and none claims a live verification', () => {
  const d = (state: CodexDoctor['state']): CodexDoctor => ({ state, cli: null, version: '0.170.1', checkedVersion: '0.174.0', hooksFeature: null, lastHookSecs: null, verified: 'docs-only' });
  for (const s of CODEX_DOCTOR_STATES) {
    const key = codexDoctorKey(s) as keyof typeof en;
    assert.match(key, /^codexhooks\.doctor\.[a-z][A-Za-z]*$/, 'camelCase, as the i18n check asks');
    assert.ok(en[key] && es[key], key);
    assert.equal(codexDoctorText(d(s)), en[key].replace('{version}', '0.170.1').replace('{checked}', '0.174.0'));
  }
  assert.ok(codexDoctorText(d('old')).includes('0.170.1') && codexDoctorText(d('old')).includes('0.174.0'));
  assert.equal(codexDoctorText({ ...d('ran'), state: 'bogus' as CodexDoctor['state'] }), en['codexhooks.doctor.neverRan']);
  // "ran" proves the wiring, not the behaviour: the text keeps saying experimental.
  assert.match(en['codexhooks.doctor.ran'], /experimental/i);
  assert.match(es['codexhooks.doctor.ran'], /experimental/i);
  assert.match(en['codexhooks.settings.experimental'], /not verified live/);
  assert.deepEqual(Object.keys(en).sort(), Object.keys(es).sort());
});

// ───────────── codex-b ─────────────

test('PostToolUse starts a hook only for the tools whose result the mode reads; PreToolUse for every tool', () => {
  const post = codexHookOverride('PostToolUse', 'x.exe a', 5);
  assert.equal(post, `hooks.PostToolUse=[{matcher='${CODEX_POST_MATCHER}',hooks=[{type='command',command='x.exe a',timeout=5}]}]`);
  // The guard rules hold for every tool (a rule may name no tool): no matcher on PreToolUse, as in Claude Code.
  assert.equal(codexHookOverride('PreToolUse', 'x.exe a', 5), "hooks.PreToolUse=[{hooks=[{type='command',command='x.exe a',timeout=5}]}]");
  // Codex reads a matcher of only letters, digits, `_` and `|` as exact names; anything else is a regex, unanchored
  // (codex-rs/hooks/src/engine/matcher.rs). This one must be a regex, so that `mcp__…` names match.
  assert.ok(/[^A-Za-z0-9_|]/.test(CODEX_POST_MATCHER));
  const runs = (tool: string) => new RegExp(CODEX_POST_MATCHER).test(tool);
  for (const tool of ['Bash', 'apply_patch', 'spawn_agent', 'agents__spawn_agent', 'mcp__second-opinion__ask', 'mcp__second-opinion__ask_panel', 'mcp__x__y']) assert.ok(runs(tool), tool);
  for (const tool of ['update_plan', 'view_image', 'wait_agent', 'wait', 'list_mcp_resources', 'read_mcp_resource', 'tool_search', 'request_user_input']) assert.ok(!runs(tool), tool);
  // The matcher survives the PowerShell word as it is (no quote, no `%`, no `^` in it).
  assert.ok(!/['"%^`$]/.test(CODEX_POST_MATCHER));
});

test('hooks already on the command line, in any spelling Codex takes, are never given a second time', () => {
  for (const given of [
    "-c 'hooks.Stop=[]'", '-c "hooks.Stop=[]"', '-c hooks.Stop=[]', "--config 'hooks.Stop=[]'", '--config "hooks.Stop=[]"', '--config hooks.Stop=[]',
    "--config='hooks.Stop=[]'", '--config=hooks.Stop=[]', '-c=hooks.Stop=[]', '-chooks.Stop=[]', "-c 'hooks={Stop=[]}'", '-c "hooks = {}"',
    "-c ' hooks.Stop=[]'", '-c " hooks.Stop=[]"',
  ]) {
    for (const cmd of [`& codex ${given}`, `& codex --model x ${given}`, `& codex resume --last ${given}`]) {
      assert.deepEqual(withCodexHooks(ps(cmd), plain), ps(cmd), cmd);
    }
  }
  // Other settings that merely mention hooks are not hooks.
  for (const other of ["-c 'mcp_servers.x.hooks=1'", '-c features.hooks=true', '-c model=hooks', '--config notify=hooks.sh']) {
    assert.ok(last(withCodexHooks(ps(`& codex ${other}`), plain)).includes('--no-daemon -c '), other);
  }
});

test('a Codex pane whose install cannot carry the hooks says so with a code, in both languages', () => {
  assert.equal(codexHooksProblem({ commands: [], timeout: 20, problem: 'cx-path-chars' }), 'cx-path-chars');
  assert.equal(codexHooksProblem({ commands: [], timeout: 20, problem: 'cx-path-form' }), 'cx-path-form');
  assert.equal(codexHooksProblem(null), 'cx-no-answer');
  // Only known codes are shown: anything else the backend says is not passed on.
  assert.equal(codexHooksProblem({ commands: [], timeout: 20, problem: 'C:\\Users\\x' } as unknown as CodexHooksInfo), 'cx-unknown');
  assert.equal(codexHooksProblem({ commands: [], timeout: 20 } as CodexHooksInfo), 'cx-unknown');
  assert.equal(codexHooksProblem(plain), null);
  const m = codexOffMenu('unsupported', () => {}, 'cx-path-chars');
  assert.ok(m[0].label.includes('cx-path-chars'), m[0].label);
  for (const dict of [en, es] as Record<string, string>[]) {
    for (const k of ['codexhooks.menu.unsupported', 'codexhooks.settings.unsupported']) {
      assert.ok(dict[k].includes('{code}'), k);
      // Generic: it does not try to list characters (the code says which case it is).
      assert.ok(!/[%^$`]/.test(dict[k]), k);
    }
  }
});
