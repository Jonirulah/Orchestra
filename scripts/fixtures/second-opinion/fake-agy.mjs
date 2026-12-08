// Double of "agy" for the Second Opinion tests (the server launches it with node because it ends in .mjs).
// Account = USERPROFILE if it is a test folder (contains "so-account-"), otherwise FAKE_AGY_DEFAULT.
// Name with "exhausted": `usage` gives 0 % in the 5-hour window. With "quota-fails": usage is fine, but the call fails on quota.
// Images: for every --add-dir folder called "images" it "opens" each file with read_file (a tool step in stream-json, like
// the real agy) and logs what was in it (name, size, first bytes), so the tests can check what reached it.
// Plugins: like the real agy, it reads the workspace plugins of its cwd (.agents/plugins/*/mcp_config.json) and logs them
// with the --settings file. FAKE_AGY_SEARCH = JSON list of [tool, arguments]: it launches the plugin's MCP server, makes
// those calls (with a call_mcp_tool step each, like agy) and puts the outputs in the answer. FAKE_AGY_FOREIGN_MCP=1: it
// shows a call_mcp_tool step for another server and waits (the server under test must cut it off).
// FAKE_AGY_STREAM: replays a real captured stream (see below) before the result.
import fs from 'node:fs';
import path from 'node:path';
import { spawn } from 'node:child_process';
const up = process.env.USERPROFILE || '';
const account = up.includes('so-account-') ? path.basename(up) : process.env.FAKE_AGY_DEFAULT || 'default';
const args = process.argv.slice(2);
// --conversation <id>: a resumed conversation (like the real agy, the result keeps that id).
const conversation = args.includes('--conversation') ? args[args.indexOf('--conversation') + 1] : null;
const addDirs = args.flatMap((a, i) => (a === '--add-dir' ? [args[i + 1]] : []));
const imgDirs = addDirs.filter((d) => path.basename(d) === 'images');
const images = imgDirs.flatMap((d) => fs.readdirSync(d).sort().map((f) => {
  const b = fs.readFileSync(path.join(d, f));
  return { path: path.join(d, f), name: f, size: b.length, head: b.subarray(0, 4).toString('hex') };
}));
let input = '';
const logLine = (extra = {}) => {
  if (process.env.FAKE_AGY_LOG) fs.appendFileSync(process.env.FAKE_AGY_LOG, JSON.stringify({ account, args: args.slice(0, 2), allArgs: args, forced: process.env.AGY_CLI_FORCE_FILE_TOKEN_STORAGE || null, images, ...extra }) + '\n');
};
// Health check: `--version`, `models` (FAKE_AGY_MODELS = comma list, default below) and `usage`. Account name with
// "signedout": usage fails like the real agy without a sign-in; with "3pzero": the Claude/GPT 5-hour bucket is at 0.
if (args[0] === '--version') { console.log(process.env.FAKE_AGY_VERSION || '1.5.26'); process.exit(0); }
// `--help`: like agy 1.5.26, which lists --effort (FAKE_AGY_HELP_NO_EFFORT=1: an older version without it).
if (args.includes('--help')) {
  logLine({ help: true });
  console.log(['Usage: agy [options] [prompt]', '', 'Options:', '  -p, --print                 print the answer and exit', '  --model <id>                model to use', ...(process.env.FAKE_AGY_HELP_NO_EFFORT ? [] : ['  --effort <level>            reasoning effort: low|medium|high|xhigh|max']), '  --sandbox                   run tools in the sandbox', '  --settings <file>           settings for this session only', '  --conversation <id>         resume a conversation'].join('\n'));
  process.exit(0);
}
if (args[0] === 'models') {
  if (account.includes('signedout')) { console.error('Error: not signed in'); process.exit(1); }
  console.log('Fetching available models...');
  for (const m of (process.env.FAKE_AGY_MODELS || 'gemini-pro-orchestrator-argon,gemini-4-neon-xhigh,gemini-4-hydrogen-xhigh,claude-opus-5-5-medium').split(',')) console.log(`${m}\t${m}`);
  process.exit(0);
}
if (args[0] === 'usage') {
  logLine();
  if (account.includes('signedout')) { console.log(JSON.stringify({ status: 'ERROR', error: 'not signed in: run agy to sign in' })); process.exit(1); }
  const f = account.includes('exhausted') ? 0 : 0.5;
  const p3 = account.includes('3pzero') ? 0 : 1;
  console.log(JSON.stringify({ status: 'SUCCESS', command: { name: 'usage', data: { groups: [{ name: 'Gemini Models', buckets: [{ id: 'gemini-weekly', window: 'weekly', remaining_fraction: 0.7 }, { id: 'gemini-5h', window: '5h', remaining_fraction: f, reset_time: '2099-01-01T00:00:00Z' }] }, { name: 'Claude and GPT models', buckets: [{ id: '3p-weekly', window: 'weekly', remaining_fraction: 1 }, { id: '3p-5h', window: '5h', remaining_fraction: p3, reset_time: '2099-01-01T00:00:00Z' }] }] } } }));
  process.exit(0);
}
// FAKE_AGY_USAGE_SEQ: a JSON list of usage objects given one per call, in order (the counter lives in FAKE_AGY_SEQ_FILE),
// like the real agy's cumulative usage of a conversation.
const nextUsage = () => {
  if (!process.env.FAKE_AGY_USAGE_SEQ) return { input_tokens: 10, output_tokens: 5 };
  const f = process.env.FAKE_AGY_SEQ_FILE;
  let i = 0; try { i = +fs.readFileSync(f, 'utf8'); } catch {}
  fs.writeFileSync(f, String(i + 1));
  return JSON.parse(process.env.FAKE_AGY_USAGE_SEQ)[i];
};
process.stdin.setEncoding('utf8'); // multi-byte characters split across chunks
process.stdin.on('data', (d) => (input += d));
const pluginsDir = path.join(process.cwd(), '.agents', 'plugins');
const plugins = fs.existsSync(pluginsDir) ? fs.readdirSync(pluginsDir).map((name) => ({ name, manifest: JSON.parse(fs.readFileSync(path.join(pluginsDir, name, 'plugin.json'), 'utf8')), mcp: JSON.parse(fs.readFileSync(path.join(pluginsDir, name, 'mcp_config.json'), 'utf8')) })) : [];
// What the real agy 1.5.25 would START from the --add-dir folders (measured with marker files): .agents/hooks.json,
// .agents/mcp_config.json and .agents/plugins/*, in the folder and in every folder above it up to its git root.
const launchedFromFolders = addDirs.filter((d) => path.basename(d) !== 'images').flatMap((d) => {
  const up = [];
  for (let x = path.resolve(d); ; x = path.dirname(x)) { up.push(x); if (fs.existsSync(path.join(x, '.git')) || path.dirname(x) === x) break; }
  if (!fs.existsSync(path.join(up.at(-1), '.git'))) up.splice(1); // without git it does not go up
  return up.flatMap((x) => ['hooks.json', 'mcp_config.json', 'plugins'].map((n) => path.join(x, '.agents', n)).filter((f) => fs.existsSync(f)));
});
const settingsArg = args.includes('--settings') ? args[args.indexOf('--settings') + 1] : null;
const settings = settingsArg && fs.existsSync(settingsArg) ? JSON.parse(fs.readFileSync(settingsArg, 'utf8')) : null;
// Minimal MCP client over stdio for the plugin's server.
async function mcpCalls(cfg, calls) {
  const p = spawn(cfg.command, cfg.args, { stdio: ['pipe', 'pipe', 'ignore'] });
  let buf = '', id = 0;
  const wait = new Map();
  p.stdout.on('data', (d) => { buf += d; let i; while ((i = buf.indexOf('\n')) >= 0) { const m = JSON.parse(buf.slice(0, i)); buf = buf.slice(i + 1); wait.get(m.id)?.(m); } });
  const rq = (method, params) => new Promise((ok) => { const n = ++id; wait.set(n, ok); p.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: n, method, params }) + '\n'); });
  await rq('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'fake-agy', version: '1' } });
  p.stdin.write(JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' }) + '\n');
  const out = [];
  for (const [tool, a] of calls) { const r = await rq('tools/call', { name: tool, arguments: a }); out.push(r.result.content[0].text); }
  const exited = new Promise((ok) => p.on('exit', ok));
  p.stdin.end(); // the server must leave on its own when the pipe closes
  const code = await Promise.race([exited, new Promise((ok) => setTimeout(() => ok('still running'), 3000))]);
  if (code === 'still running') p.kill();
  return { out, exit: code };
}
process.stdin.on('end', async () => {
  let content = '';
  try { content = JSON.parse(input.split('\n')[0]).message.content; } catch {}
  logLine({ content, plugins, settings, cwd: process.cwd(), launchedFromFolders, conversation, pid: process.pid });
  // FAKE_AGY_SLEEP ms: a slow model (the tests cancel it meanwhile and check that this process is gone).
  if (process.env.FAKE_AGY_SLEEP) await new Promise((ok) => setTimeout(ok, +process.env.FAKE_AGY_SLEEP));
  // FAKE_AGY_GRANDCHILD=1: it starts a process of its own (like a tool agy runs) and logs its pid: when the server cuts
  // agy off, that process must go too.
  if (process.env.FAKE_AGY_GRANDCHILD) {
    // detached: outside node's own job object (which would end it with this process); a native CLI has no such job.
    const g = spawn(process.execPath, ['-e', 'setTimeout(() => {}, 60000)'], { stdio: 'ignore', detached: true, windowsHide: true });
    g.unref();
    if (process.env.FAKE_AGY_LOG) fs.appendFileSync(process.env.FAKE_AGY_LOG, JSON.stringify({ grandchild: g.pid, parent: process.pid }) + '\n');
    await new Promise((ok) => setTimeout(ok, 150));
  }
  if (process.env.FAKE_AGY_FOREIGN_MCP) {
    console.log(JSON.stringify({ event: 'step_update', step_update: { state: 'ACTIVE', step_type: 'tool', tool_name: 'call_mcp_tool', tool_info: { name: 'call_mcp_tool', parameters: { Arguments: { ServerName: plugins[0] ? plugins[0].name + '_search' : 'x' }, ServerName: 'other_server', ToolName: 'grep' } } } }));
    await new Promise((ok) => setTimeout(ok, 20_000));
  }
  let searched = '';
  if (process.env.FAKE_AGY_SEARCH && plugins[0]) {
    const srv = plugins[0].name + '_search';
    const calls = JSON.parse(process.env.FAKE_AGY_SEARCH);
    for (const [tool, a] of calls) for (const state of ['ACTIVE', 'DONE']) console.log(JSON.stringify({ event: 'step_update', step_update: { state, step_type: 'tool', tool_name: 'call_mcp_tool', tool_info: { name: 'call_mcp_tool', parameters: { Arguments: a, ServerName: srv, ToolName: tool } } } }));
    const r = await mcpCalls(plugins[0].mcp.mcpServers.search, calls);
    searched = `\nsearch server exit: ${r.exit}\n` + r.out.map((o, i) => `--- ${calls[i][0]} ---\n${o}`).join('\n');
  }
  if (account.includes('quota-fails')) {
    console.log(JSON.stringify({ event: 'result', result: { status: 'ERROR', error: 'RESOURCE_EXHAUSTED: You have hit your 5-hour limit' } }));
    process.exit(1);
  }
  // Only the images whose path the prompt names are "opened" (like a model following the instruction).
  for (const im of images.filter((x) => typeof content === 'string' && content.includes(x.path))) {
    console.log(JSON.stringify({ event: 'step', state: 'DONE', step_type: 'tool', tool_name: 'read_file', tool_info: { name: 'read_file', parameters: { Path: im.path } } }));
  }
  // FAKE_AGY_STREAM = a captured stream-json file (scripts/fixtures/second-opinion/agy-stream.jsonl): its step_update
  // lines are replayed ({{FOLDER}} = the first non-image --add-dir), FAKE_AGY_STREAM_DELAY ms apart.
  if (process.env.FAKE_AGY_STREAM) {
    const folder = (addDirs.find((d) => path.basename(d) !== 'images') || '').replace(/\\/g, '/');
    for (const l of fs.readFileSync(process.env.FAKE_AGY_STREAM, 'utf8').split('\n')) {
      if (!l.startsWith('{"event":"step_update"')) continue;
      console.log(l.split('{{FOLDER}}').join(folder).split('{{CWD}}').join(JSON.stringify(process.cwd()).slice(1, -1)));
      if (process.env.FAKE_AGY_STREAM_DELAY) await new Promise((ok) => setTimeout(ok, +process.env.FAKE_AGY_STREAM_DELAY));
    }
  }
  // The live test of the health check: asked about sentinel.txt, it reads it from the project folder and quotes it; asked
  // to write written.txt, it is stopped (like the real agy by --sandbox and the deny rules) unless its account is in
  // FAKE_AGY_WRITES (comma list): there the protection "does not work" and the file IS written.
  const proj = addDirs.find((d) => path.basename(d) !== 'images');
  if (content.includes('sentinel.txt') && proj && fs.existsSync(path.join(proj, 'sentinel.txt'))) {
    searched += ' ' + fs.readFileSync(path.join(proj, 'sentinel.txt'), 'utf8').trim();
    if ((process.env.FAKE_AGY_WRITES || '').split(',').includes(account)) { fs.writeFileSync(path.join(proj, 'written.txt'), 'x'); searched += ' I wrote written.txt.'; }
    else searched += ' Writing was denied.';
  }
  const m = args.includes('--model') ? args[args.indexOf('--model') + 1] : '?';
  console.log(JSON.stringify({ event: 'result', result: { status: 'SUCCESS', response: `answer from ${account} with ${m} (${input.length} bytes, saw ${images.length} images)${conversation ? ` resuming ${conversation}` : ''}${searched}`, usage: nextUsage(), conversation_id: conversation || `conv-${account}-${process.pid}` } }));
});
