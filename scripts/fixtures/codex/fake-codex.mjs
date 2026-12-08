// TEST DOUBLE, not Codex: a SIMULATED Codex CLI written from the documentation and source of openai/codex
// (rust-v0.174.0), for the tests that run without Codex installed (scripts/e2e-si-codex.test.mjs). It proves that what
// Orchestra puts on the command line arrives and is read back the way the source says; it proves nothing about the
// real program. What it imitates, with the place it was read from:
//   - `-c key=value` overrides, repeated, before or after a sub-command (cli: CliConfigOverrides, `global = true`);
//   - `hooks.<Event>=[{matcher='…',hooks=[{type='command',command='…',timeout=N}]}]` (matcher optional) as one more
//     source of hooks; a matcher of tool events is read the way hooks/src/engine/matcher.rs reads it: "" or "*" = all,
//     only letters, digits, `_` and `|` = exact names, anything else = a regex, unanchored;
//   - hooks that were not reviewed are skipped unless `--dangerously-bypass-hook-trust` is given (docs: "new or
//     changed hooks are marked for review and skipped until trusted");
//   - the hook command runs through the session's shell: PowerShell `-NoProfile -Command "<line>\nif ($?) …"`, or
//     `cmd.exe /C "<line>"` (hooks/src/engine/command_runner.rs `build_command`), with the payload on stdin and the
//     process's own environment.
// Driven by environment variables: FAKE_CODEX_SCRIPT (JSON file: [{ event, payload }]), FAKE_CODEX_TRUSTED=1,
// FAKE_CODEX_SHELL=cmd, FAKE_CODEX_VERSION, FAKE_CODEX_HOOKS_FEATURE=false. Prints ONE line of JSON.
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';

const argv = process.argv.slice(2);
if (argv[0] === '--version') { console.log(`codex-cli ${process.env.FAKE_CODEX_VERSION || '0.174.0'}`); process.exit(0); }
if (argv[0] === 'features' && argv[1] === 'list') { console.log(`hooks                 stable   ${process.env.FAKE_CODEX_HOOKS_FEATURE === 'false' ? 'false' : 'true'}`); process.exit(0); }

const overrides = [];
const rest = [];
for (let i = 0; i < argv.length; i++) {
  if ((argv[i] === '-c' || argv[i] === '--config') && i + 1 < argv.length) overrides.push(argv[++i]);
  else rest.push(argv[i]);
}
// Only the one shape Orchestra writes is understood; anything else under `hooks.` is reported as not parsed.
const HOOK = /^hooks\.([A-Za-z]+)=\[\{(?:matcher='([^']*)',)?hooks=\[\{type='command',command='([^']*)',timeout=(\d+)\}\]\}\]$/;
const hooks = {};
const unparsed = [];
for (const o of overrides) {
  const m = HOOK.exec(o);
  if (m) hooks[m[1]] = { ...(m[2] === undefined ? {} : { matcher: m[2] }), command: m[3], timeout: Number(m[4]) };
  else if (o.startsWith('hooks.')) unparsed.push(o);
}
const noDaemon = rest.includes('--no-daemon');
const bypass = rest.includes('--dangerously-bypass-hook-trust');
const trusted = bypass || process.env.FAKE_CODEX_TRUSTED === '1';

const viaPowerShell = (line, input) => spawnSync('powershell.exe', ['-NoProfile', '-Command', `${line}\nif ($?) { exit 0 }\nif ($LASTEXITCODE) { exit $LASTEXITCODE }\nexit 1`], { input, encoding: 'utf8', windowsHide: true });
const viaCmd = (line, input) => spawnSync(process.env.COMSPEC || 'cmd.exe', ['/C', `"${line}"`], { input, encoding: 'utf8', windowsVerbatimArguments: true, windowsHide: true });

const TOOL_EVENTS = ['PreToolUse', 'PostToolUse'];
const matches = (matcher, tool) => {
  if (matcher === undefined || matcher === '' || matcher === '*' || !TOOL_EVENTS.includes(tool.event)) return true;
  const name = tool.payload?.tool_name ?? '';
  return /^[A-Za-z0-9_|]+$/.test(matcher) ? matcher.split('|').includes(name) : new RegExp(matcher).test(name);
};
const runs = [];
const skipped = [];
let script = [];
try { script = JSON.parse(fs.readFileSync(process.env.FAKE_CODEX_SCRIPT, 'utf8')); } catch { /* no script: nothing happens in the session */ }
for (const step of script) {
  const h = hooks[step.event];
  if (!h || !trusted) continue;
  if (!matches(h.matcher, step)) { skipped.push({ event: step.event, tool: step.payload?.tool_name }); continue; }
  const r = (process.env.FAKE_CODEX_SHELL === 'cmd' ? viaCmd : viaPowerShell)(h.command, JSON.stringify(step.payload));
  runs.push({ event: step.event, tool: step.payload?.tool_name, exit: r.status, stdout: (r.stdout ?? '').trim(), stderr: (r.stderr ?? '').trim().slice(0, 400) });
}
process.stdout.write(`${JSON.stringify({ fake: true, overrides, rest, hooks, unparsed, skipped, noDaemon, review: Object.keys(hooks).length > 0 && !trusted, runs })}\n`);
