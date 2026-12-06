// Double of "agy" for the Second Opinion tests (the server launches it with node because it ends in .mjs).
// Account = USERPROFILE if it is a test folder (contains "so-account-"), otherwise FAKE_AGY_DEFAULT.
// Name with "exhausted": `usage` gives 0 % in the 5-hour window. With "quota-fails": usage is fine, but the call fails on quota.
// Images: for every --add-dir folder called "images" it "opens" each file with read_file (a tool step in stream-json, like
// the real agy) and logs what was in it (name, size, first bytes), so the tests can check what reached it.
import fs from 'node:fs';
import path from 'node:path';
const up = process.env.USERPROFILE || '';
const account = up.includes('so-account-') ? path.basename(up) : process.env.FAKE_AGY_DEFAULT || 'default';
const args = process.argv.slice(2);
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
if (args[0] === 'usage') {
  logLine();
  const f = account.includes('exhausted') ? 0 : 0.5;
  console.log(JSON.stringify({ status: 'SUCCESS', command: { name: 'usage', data: { groups: [{ name: 'Gemini Models', buckets: [{ id: 'gemini-weekly', window: 'weekly', remaining_fraction: 0.7 }, { id: 'gemini-5h', window: '5h', remaining_fraction: f, reset_time: '2099-01-01T00:00:00Z' }] }] } } }));
  process.exit(0);
}
process.stdin.on('data', (d) => (input += d));
process.stdin.on('end', () => {
  let content = '';
  try { content = JSON.parse(input.split('\n')[0]).message.content; } catch {}
  logLine({ content });
  if (account.includes('quota-fails')) {
    console.log(JSON.stringify({ event: 'result', result: { status: 'ERROR', error: 'RESOURCE_EXHAUSTED: You have hit your 5-hour limit' } }));
    process.exit(1);
  }
  // Only the images whose path the prompt names are "opened" (like a model following the instruction).
  for (const im of images.filter((x) => typeof content === 'string' && content.includes(x.path))) {
    console.log(JSON.stringify({ event: 'step', state: 'DONE', step_type: 'tool', tool_name: 'read_file', tool_info: { name: 'read_file', parameters: { Path: im.path } } }));
  }
  const m = args.includes('--model') ? args[args.indexOf('--model') + 1] : '?';
  console.log(JSON.stringify({ event: 'result', result: { status: 'SUCCESS', response: `answer from ${account} with ${m} (${input.length} bytes, saw ${images.length} images)`, usage: { input_tokens: 10, output_tokens: 5 } } }));
});
