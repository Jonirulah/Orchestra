// Doble de «agy» para las pruebas de Second Opinion (lo lanza el servidor con node porque acaba en .mjs).
// Cuenta = USERPROFILE si es una carpeta de prueba (contiene "so-cuenta-"), si no FAKE_AGY_DEFAULT.
// Nombre con "agotada": `usage` da 0 % en las 5 h. Con "falla-cuota": usage bien, pero la llamada falla por cuota.
import fs from 'node:fs';
import path from 'node:path';
const up = process.env.USERPROFILE || '';
const cuenta = up.includes('so-cuenta-') ? path.basename(up) : process.env.FAKE_AGY_DEFAULT || 'default';
const args = process.argv.slice(2);
if (process.env.FAKE_AGY_LOG) fs.appendFileSync(process.env.FAKE_AGY_LOG, JSON.stringify({ cuenta, args: args.slice(0, 2), forced: process.env.AGY_CLI_FORCE_FILE_TOKEN_STORAGE || null }) + '\n');
if (args[0] === 'usage') {
  const f = cuenta.includes('agotada') ? 0 : 0.5;
  console.log(JSON.stringify({ status: 'SUCCESS', command: { name: 'usage', data: { groups: [{ name: 'Gemini Models', buckets: [{ id: 'gemini-weekly', window: 'weekly', remaining_fraction: 0.7 }, { id: 'gemini-5h', window: '5h', remaining_fraction: f, reset_time: '2099-01-01T00:00:00Z' }] }] } } }));
  process.exit(0);
}
let entrada = '';
process.stdin.on('data', (d) => (entrada += d));
process.stdin.on('end', () => {
  if (cuenta.includes('falla-cuota')) {
    console.log(JSON.stringify({ event: 'result', result: { status: 'ERROR', error: 'RESOURCE_EXHAUSTED: You have hit your 5-hour limit' } }));
    process.exit(1);
  }
  const m = args.includes('--model') ? args[args.indexOf('--model') + 1] : '?';
  console.log(JSON.stringify({ event: 'result', result: { status: 'SUCCESS', response: `respuesta de ${cuenta} con ${m} (${entrada.length} bytes)`, usage: { input_tokens: 10, output_tokens: 5 } } }));
});
