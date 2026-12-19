// Double of "codex" for the Second Opinion tests: `codex exec [--image <file>]... --sandbox read-only ... -`.
// Logs the arguments, the images it got (name, size, first bytes, checked while the call is running) and the prompt
// from stdin, then writes the answer to --output-last-message like the real one.
//
// It behaves like what is KNOWN of the real CLI. Nobody could run a real Codex when this was written, so every Codex
// test is a test against this double and nothing more:
// - `--version`: "codex-cli <FAKE_CODEX_VERSION or 0.174.0>".
// - `exec --help`: lists --ephemeral unless FAKE_CODEX_OLD=1 (an older CLI, which fails when given that flag).
// - `login status`: exit 0 when $CODEX_HOME holds auth.json or keyring.marker (a sign-in kept in the OS keyring leaves
//   no auth.json), exit 1 "Not logged in" otherwise. FAKE_CODEX_OLD=1 has no such subcommand (exit 2).
// - exec: the usage goes to STDERR ("tokens used" and, on the next line, the number with separators); stdout carries
//   the final message only. Without --ephemeral the session is kept in $CODEX_HOME/sessions. The MCP servers of
//   $CODEX_HOME/config.toml are "started" (logged as `mcp`). FAKE_CODEX_REJECT_MAX=1: model_reasoning_effort=max is
//   refused, like a CLI that does not know that level.
// It never looks at the real ~/.codex: without CODEX_HOME there is no home at all.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
const args = process.argv.slice(2);
const home = process.env.CODEX_HOME || null;
// Tripwire: a test that let the developer's own Codex home through fails here, before anything is read or written.
{
  let own = null; try { own = path.join(os.userInfo().homedir, '.codex'); } catch {}
  const norm = (p) => path.resolve(p).replace(/[\\/]+$/, '').toLowerCase();
  if (home && own && norm(home) === norm(own)) { console.error('fake-codex: CODEX_HOME is the real ~/.codex; refusing'); process.exit(97); }
}
const old = !!process.env.FAKE_CODEX_OLD;
if (args[0] === '--version') { console.log(`codex-cli ${process.env.FAKE_CODEX_VERSION || '0.174.0'}`); process.exit(0); }
if (args[0] === 'exec' && args.includes('--help')) {
  console.log(['Run Codex non-interactively', '', 'Usage: codex exec [OPTIONS] [PROMPT]', '', 'Options:',
    '  -c, --config <key=value>      Override a configuration value',
    '  -i, --image <FILE>...         Optional image(s) to attach',
    '  -m, --model <MODEL>           Model the agent should use',
    '  -s, --sandbox <SANDBOX_MODE>  [possible values: read-only, workspace-write, danger-full-access]',
    '  -C, --cd <DIR>                Tell the agent to use the specified directory as its working root',
    '      --skip-git-repo-check     Allow running Codex outside a Git repository',
    ...(old ? [] : ['      --ephemeral               Run without persisting session files to disk']),
    '      --color <COLOR>           [possible values: always, never, auto]',
    '  -o, --output-last-message <FILE>  Specifies file where the last message from the agent should be written'].join('\n'));
  process.exit(0);
}
if (args[0] === 'login' && args[1] === 'status') {
  if (old) { console.error("error: unrecognized subcommand 'status'"); process.exit(2); }
  const signedIn = home && (fs.existsSync(path.join(home, 'auth.json')) || fs.existsSync(path.join(home, 'keyring.marker')));
  // The real one names the kind of sign-in (and, for an API key, a masked key): the caller must use the exit code only.
  if (signedIn) { console.error('Logged in using an API key - sk-FAKE***MASKED'); process.exit(0); }
  console.error('Not logged in'); process.exit(1);
}
const images = args.flatMap((a, i) => (a === '--image' || a === '-i' ? [args[i + 1]] : [])).map((p) => {
  const b = fs.readFileSync(p);
  return { path: p, name: path.basename(p), size: b.length, head: b.subarray(0, 4).toString('hex') };
});
let input = '';
process.stdin.on('data', (d) => (input += d));
process.stdin.on('end', () => {
  const effort = (args.find((a) => a.startsWith('model_reasoning_effort=')) || '').split('=')[1] || null;
  let conf = ''; try { conf = fs.readFileSync(path.join(home, 'config.toml'), 'utf8'); } catch {}
  const mcp = [...conf.matchAll(/^\[mcp_servers\.([A-Za-z0-9_-]+)\]/gm)].map((m) => m[1]);
  const log = (extra = {}) => { if (process.env.FAKE_CODEX_LOG) fs.appendFileSync(process.env.FAKE_CODEX_LOG, JSON.stringify({ args, images, input, effort, mcp, home, ...extra }) + '\n'); };
  if (old && args.includes('--ephemeral')) { log({ refused: '--ephemeral' }); console.error("error: unexpected argument '--ephemeral' found"); process.exit(2); }
  if (effort === 'max' && process.env.FAKE_CODEX_REJECT_MAX) {
    log({ refused: 'max' });
    console.error('Error loading configuration: unknown variant `max`, expected one of `minimal`, `low`, `medium`, `high`, `xhigh` in `model_reasoning_effort`');
    process.exit(1);
  }
  // FAKE_CODEX_FAIL=<message>: fails like the real one (seen with codex-cli 0.178.0): the whole prompt echoed on
  // stderr, then "ERROR: <message>" twice, exit 1, no last message.
  if (process.env.FAKE_CODEX_FAIL) {
    log({ failed: true });
    console.error(`sandbox: read-only\nuser\n${input}\nERROR: ${process.env.FAKE_CODEX_FAIL}\nERROR: ${process.env.FAKE_CODEX_FAIL}`);
    process.exit(1);
  }
  let persisted = null;
  if (home && !args.includes('--ephemeral')) {
    fs.mkdirSync(path.join(home, 'sessions'), { recursive: true });
    persisted = path.join(home, 'sessions', `rollout-${process.pid}.jsonl`);
    fs.writeFileSync(persisted, JSON.stringify({ prompt: input }) + '\n');
  }
  log({ persisted });
  const answer = `codex answer (saw ${images.length} images)`;
  fs.writeFileSync(args[args.indexOf('--output-last-message') + 1], answer);
  console.log(answer);
  console.error(`tokens used\n${process.env.FAKE_CODEX_TOKENS || '1,234'}`);
});
