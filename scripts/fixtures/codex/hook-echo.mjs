// TEST DOUBLE of `orchestra.exe --agent-hook …`: says what reached it (arguments, the pane variable, stdin), so a test
// can tell whether a hook command line survives the shell Codex runs it with. See scripts/e2e-si-codex.test.mjs.
let stdin = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', (d) => { stdin += d; });
process.stdin.on('end', () => {
  process.stdout.write(`${JSON.stringify({ argv: process.argv.slice(2), pane: process.env.ORCHESTRA_PANE ?? '', stdin })}\n`);
});
