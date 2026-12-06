#!/usr/bin/env node
// Empaqueta el addon Second Opinion (addons/second-opinion/server.mjs + SDK de MCP + zod + plantilla de modelos)
// en UN solo archivo JS sin node_modules: src-tauri/addons/second-opinion.mjs. Orchestra lo lleva incrustado
// (include_bytes!) y lo extrae a su carpeta de datos al activarlo. El archivo generado se versiona para que
// `cargo build` funcione en un clon limpio; `--check` falla si no coincide con lo que saldría ahora.
// Uso: npm run addon:second-opinion [-- --check]
import { build } from 'esbuild';
import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';

const ROOT = join(fileURLToPath(new URL('.', import.meta.url)), '..');
const OUT = join(ROOT, 'src-tauri', 'addons', 'second-opinion.mjs');
const r = await build({
  entryPoints: [join(ROOT, 'addons', 'second-opinion', 'server.mjs')],
  bundle: true,
  platform: 'node',
  format: 'esm',
  target: 'node20',
  minify: true,
  legalComments: 'eof',
  charset: 'utf8',
  write: false,
  // El SDK de MCP es ESM con algún require() de CommonJS dentro (ajv): esto se lo da al bundle ESM.
  banner: { js: '// Second Opinion: addon de Orchestra (MIT). Generado por scripts/build-second-opinion.mjs; no editar a mano.\nimport { createRequire as __cr } from "node:module"; const require = __cr(import.meta.url);' },
  logLevel: 'warning',
});
const code = r.outputFiles[0].text.replace(/\r\n/g, '\n');
if (process.argv.includes('--check')) {
  let cur = '';
  try { cur = readFileSync(OUT, 'utf8'); } catch {}
  if (cur !== code) { console.error(`src-tauri/addons/second-opinion.mjs is stale: run npm run addon:second-opinion`); process.exit(1); }
  console.log('second-opinion bundle up to date');
} else {
  writeFileSync(OUT, code);
  console.log(`src-tauri/addons/second-opinion.mjs: ${(code.length / 1024).toFixed(0)} KB`);
}
