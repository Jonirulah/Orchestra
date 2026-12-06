// Double of "codex" for the Second Opinion tests: `codex exec [--image <file>]... --sandbox read-only ... -`.
// Logs the arguments, the images it got (name, size, first bytes, checked while the call is running) and the prompt
// from stdin, then writes the answer to --output-last-message like the real one.
import fs from 'node:fs';
import path from 'node:path';
const args = process.argv.slice(2);
const images = args.flatMap((a, i) => (a === '--image' || a === '-i' ? [args[i + 1]] : [])).map((p) => {
  const b = fs.readFileSync(p);
  return { path: p, name: path.basename(p), size: b.length, head: b.subarray(0, 4).toString('hex') };
});
let input = '';
process.stdin.on('data', (d) => (input += d));
process.stdin.on('end', () => {
  if (process.env.FAKE_CODEX_LOG) fs.appendFileSync(process.env.FAKE_CODEX_LOG, JSON.stringify({ args, images, input }) + '\n');
  const out = args[args.indexOf('--output-last-message') + 1];
  fs.writeFileSync(out, `codex answer (saw ${images.length} images)`);
  console.log('tokens used: 42');
});
