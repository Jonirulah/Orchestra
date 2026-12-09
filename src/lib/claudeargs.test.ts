import { test } from 'node:test';
import assert from 'node:assert/strict';
import { BYPASS_FLAG, argIssue, argsText, cleanClaudeArgs, hasFlag, parseClaudeArgs, toggleFlag } from './claudeargs.ts';

test('ordinary arguments pass, as a list', () => {
  const r = parseClaudeArgs('  --dangerously-skip-permissions   --model=opus --effort=high -d --add-dir=/srv/app,~x ');
  assert.equal(r.issue?.kind, 'chars', 'a tilde is refused (it would not expand inside quotes anyway)');
  const ok = parseClaudeArgs('--dangerously-skip-permissions --model=claude-opus-4.1 --effort=high -d --add-dir=/srv/app --allowedTools=Read,Grep');
  assert.equal(ok.issue, null);
  assert.deepEqual(ok.args, ['--dangerously-skip-permissions', '--model=claude-opus-4.1', '--effort=high', '-d', '--add-dir=/srv/app', '--allowedTools=Read,Grep']);
  assert.deepEqual(parseClaudeArgs('').args, []);
});

test('anything a shell reads inside double quotes, a space or a glob is refused', () => {
  for (const a of ['$(reboot)', '`id`', 'a"b', "a'b", 'a\\b', 'a!b', 'a;b', 'a|b', 'a&b', 'a*', 'a?', '[a]', '{a}', '(a)', 'a<b', 'a>b', '%x%', '~', 'é', 'a\u0007']) {
    assert.equal(argIssue(`--x=${a}`)?.kind, 'chars', a);
  }
});

test('a bare word (a subcommand or a prompt) is refused: values go after =', () => {
  for (const a of ['update', 'mcp', 'setup-token', 'opus', '/review', '@/etc/passwd']) assert.equal(argIssue(a)?.kind, 'bare', a);
  assert.equal(parseClaudeArgs('--model opus').issue?.kind, 'bare');
});

test('flags Orchestra manages are refused, also with a value or a group', () => {
  for (const a of ['--resume', '--resume=x', '-r', '--continue', '-c', '--session-id', '--session-id=1', '--fork-session', '-p', '--print', '--settings=x', '--', '--worktree', '-w', '--tmux', '--bg', '--output-format=json', '--bare', '--no-session-persistence', '--environment=e']) {
    assert.equal(argIssue(a)?.kind, 'reserved', a);
  }
  // Grouped short flags (`-pc` = print + continue) and an attached value (`-rID`) are not single flags.
  for (const a of ['-pc', '-cd', '-rabc', '-dX']) assert.equal(argIssue(a)?.kind, 'short', a);
  assert.equal(argIssue('-d'), null);
  assert.equal(argIssue('--model'), null);
});

test('limits: 32 arguments of 200 characters', () => {
  assert.equal(parseClaudeArgs(Array(33).fill('-d').join(' ')).issue?.kind, 'tooMany');
  assert.equal(argIssue(`--${'a'.repeat(199)}`)?.kind, 'tooLong');
  assert.equal(argIssue(`--${'a'.repeat(198)}`), null);
});

test('saved lists are kept only when every argument is valid', () => {
  assert.deepEqual(cleanClaudeArgs(['--model=opus', '-d']), ['--model=opus', '-d']);
  assert.equal(cleanClaudeArgs(['--model', 'opus']), undefined, 'a bare word');
  assert.equal(cleanClaudeArgs(['--model=opus; rm -rf ~']), undefined);
  assert.equal(cleanClaudeArgs(['--resume=x']), undefined);
  assert.equal(cleanClaudeArgs([1]), undefined);
  assert.equal(cleanClaudeArgs('--model opus'), undefined);
  assert.equal(cleanClaudeArgs([]), undefined);
});

test('the skip-permissions checkbox toggles its flag in the text', () => {
  assert.equal(toggleFlag('--model=opus', BYPASS_FLAG, true), `${BYPASS_FLAG} --model=opus`);
  assert.equal(toggleFlag(`--model=opus  ${BYPASS_FLAG}`, BYPASS_FLAG, false), '--model=opus');
  assert.ok(hasFlag(`--model=opus ${BYPASS_FLAG}`, BYPASS_FLAG));
  assert.ok(!hasFlag('--model=opus', BYPASS_FLAG));
  assert.equal(argsText(['a', 'b']), 'a b');
  assert.equal(argsText(undefined), '');
});
