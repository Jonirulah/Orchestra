// Double of "claude" (Claude Code CLI) for the Second Opinion tests: `claude -p --output-format stream-json|json ...` with the prompt on stdin.
// Account = basename of CLAUDE_CONFIG_DIR, or "default" without it. Name with "limited": answers like a subscription that
// hit its usage limit (is_error + the CLI message, exit 1). Logs the arguments, the account, the depth variable, the
// profile folder and agy's file-token variable (what a Default account must not inherit from its caller), and the prompt.
import fs from 'node:fs';
import path from 'node:path';
const args = process.argv.slice(2);
const account = process.env.CLAUDE_CONFIG_DIR ? path.basename(process.env.CLAUDE_CONFIG_DIR) : 'default';
let input = '';
process.stdin.on('data', (d) => (input += d));
process.stdin.on('end', () => {
  if (process.env.FAKE_CLAUDE_LOG) fs.appendFileSync(process.env.FAKE_CLAUDE_LOG, JSON.stringify({ account, args, depth: process.env.SECOND_OPINION_DEPTH || null, profile: process.env.USERPROFILE || null, forced: process.env.AGY_CLI_FORCE_FILE_TOKEN_STORAGE || null, input }) + '\n');
  if (account.includes('limited')) {
    console.log(JSON.stringify({ type: 'result', subtype: 'success', is_error: true, result: "You've hit your usage limit · resets 6pm (Europe/Madrid)", usage: { input_tokens: 0, output_tokens: 0 } }));
    process.exit(1);
  }
  const m = args.includes('--model') ? args[args.indexOf('--model') + 1] : '?';
  // stream-json (what the server asks for): assistant events first, like the real CLI, then the same result object.
  if (args[args.indexOf('--output-format') + 1] === 'stream-json') {
    const dir = args.includes('--add-dir') ? args[args.indexOf('--add-dir') + 1] : 'C:/x';
    console.log(JSON.stringify({ type: 'system', subtype: 'init', model: m }));
    console.log(JSON.stringify({ type: 'assistant', message: { id: 'msg_1', content: [{ type: 'thinking', thinking: 'Let me look at the file.' }, { type: 'tool_use', id: 'tu_1', name: 'Read', input: { file_path: dir + '/note.txt' } }] } }));
    console.log(JSON.stringify({ type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: 'tu_1', content: 'x' }] } }));
    console.log(JSON.stringify({ type: 'assistant', message: { id: 'msg_2', content: [{ type: 'text', text: `claude answer from ${account} with ${m}` }] } }));
  }
  console.log(JSON.stringify({ type: 'result', subtype: 'success', is_error: false, result: `claude answer from ${account} with ${m}`, usage: { input_tokens: 12, cache_read_input_tokens: 100, output_tokens: 7 }, total_cost_usd: 0.01 }));
});
