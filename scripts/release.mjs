#!/usr/bin/env node
// Prepares a signed Orchestra release. It publishes NOTHING: it prints the `gh release create`
// command so you can review it first.
//
// Usage: node scripts/release.mjs <version> [options]
//   --key <file>           updater private key (default <home>/.tauri/orchestra-updater.key;
//                          if <file>.password exists it is used as the password)
//   --out <folder>         where to put the artifacts (default <repo>/../Orchestra-release); they go in <out>/v<version>/
//   --target <folder>      CARGO_TARGET_DIR (default: the environment's or src-tauri/target)
//   --no-bump              do not touch the version (already bumped by hand)
//   --skip-build           do not build (reuses whatever is in the target)
//   --tauri-config <json>  extra config for `tauri build --config` (test builds only: local endpoint)
//   --url-base <url>       base of the installer URL in latest.json (tests); default: the GitHub release
//   --repo <owner/repo>    default Jonirulah/Orchestra
//   --product <name>       productName of the build (default Orchestra; test builds use another one so they don't overwrite the real install)
//   --binary <name>        exe name without .exe (default orchestra)
//   --skip-geoip           do not refresh the DB-IP Lite databases (they must still be in src-tauri/geoip/)

import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { FILES, bumpContents, currentVersion } from './bump-version.mjs';
import { buildLatestJson, githubAssetUrl, installerName, notesFromChangelog } from './latest-json.mjs';
import { FILES as GEOIP_FILES, missingFromExe, sourceProblem, testOnlyIn } from './geoip-update.mjs';

const ROOT = join(fileURLToPath(new URL('.', import.meta.url)), '..');
const argv = process.argv.slice(2);
const opt = (name, d) => { const i = argv.indexOf(`--${name}`); return i >= 0 ? argv[i + 1] : d; };
const flag = (name) => argv.includes(`--${name}`);
const die = (msg) => { console.error(`ERROR: ${msg}`); process.exit(1); };

const version = argv[0]; // the version always comes first
if (!version || !/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version)) die('usage: node scripts/release.mjs <X.Y.Z> [options] (see the script header)');

const repo = opt('repo', 'Jonirulah/Orchestra');
const product = opt('product', 'Orchestra');
const binary = opt('binary', 'orchestra');
const keyPath = opt('key', join(homedir(), '.tauri', 'orchestra-updater.key'));
const outDir = join(opt('out', join(ROOT, '..', 'Orchestra-release')), `v${version}`);
const target = opt('target', process.env.CARGO_TARGET_DIR || join(ROOT, 'src-tauri', 'target'));
const read = (f) => readFileSync(join(ROOT, f), 'utf8').replace(/^\uFEFF/, '');

// 1) Notes: the CHANGELOG section must exist before touching anything.
const notes = notesFromChangelog(read('CHANGELOG.md'), version);
if (notes == null) die(`CHANGELOG.md has no "## [${version}] - <date>" section. Write it first.`);
if (!existsSync(keyPath)) die(`private key not found at ${keyPath}`);

// 2) Version.
if (!flag('no-bump')) {
  const contents = Object.fromEntries(FILES.map((f) => [f, read(f)]));
  const oldV = currentVersion(contents['package.json']);
  if (oldV !== version) {
    const next = bumpContents(contents, oldV, version);
    for (const f of FILES) if (next[f] !== contents[f]) writeFileSync(join(ROOT, f), next[f], 'utf8');
    console.log(`Version ${oldV} -> ${version} in ${FILES.length} files.`);
    console.log('  Check by hand the «New in …» / «Novedades de la …» sentence in the status paragraph of the READMEs.');
  }
}
if (currentVersion(read('package.json')) !== version) die('package.json does not have the requested version (--no-bump without bumping it?)');

// 3) IP databases of the SSH country flags (build.rs embeds them): this month's DB-IP Lite, and never a release without
//    them, built or reused (--skip-build). After the build the exe itself is checked (step 5).
const geoipPath = (f) => join(ROOT, 'src-tauri', 'geoip', f.local);
const refreshGeoip = !flag('skip-build') && !flag('skip-geoip');
if (refreshGeoip) {
  const g = spawnSync(process.execPath, [join(ROOT, 'scripts', 'geoip-update.mjs'), '--keep-current'], { cwd: ROOT, stdio: 'inherit' });
  if (g.status !== 0) die('could not refresh the GeoIP databases (scripts/geoip-update.mjs); --skip-geoip to reuse the ones in src-tauri/geoip/');
}
for (const f of GEOIP_FILES) if (!existsSync(geoipPath(f))) die(`missing src-tauri/geoip/${f.local}: run node scripts/geoip-update.mjs`);
{
  // Exit code 0 is not enough: the update must really have run and left this month's files (SOURCE.json + hashes).
  const sourcePath = join(ROOT, 'src-tauri', 'geoip', 'SOURCE.json');
  let source = null;
  try { source = JSON.parse(readFileSync(sourcePath, 'utf8')); } catch { /* checked below */ }
  const problem = sourceProblem(source, Object.fromEntries(GEOIP_FILES.map((f) => [f.local, readFileSync(geoipPath(f))])));
  if (problem && refreshGeoip) die(`GeoIP databases after the update: ${problem}`);
  if (problem) console.warn(`WARNING: GeoIP databases (reused): ${problem}`);
}

// 4) Build and sign (tauri build signs the installer if it sees TAURI_SIGNING_PRIVATE_KEY).
if (!flag('skip-build')) {
  const pwFile = `${keyPath}.password`;
  const env = {
    ...process.env,
    CARGO_TARGET_DIR: target,
    TAURI_SIGNING_PRIVATE_KEY: readFileSync(keyPath, 'utf8').trim(),
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD: existsSync(pwFile) ? readFileSync(pwFile, 'utf8').trim() : '',
  };
  // A single command line (npx is a .cmd on Windows and needs a shell); the path is quoted.
  const extra = opt('tauri-config');
  const cmd = `npx tauri build${extra ? ` --config "${extra.replace(/"/g, '')}"` : ''}`;
  console.log(`> ${cmd}  (CARGO_TARGET_DIR=${target})`);
  const r = spawnSync(cmd, { cwd: ROOT, env, stdio: 'inherit', shell: true });
  if (r.status !== 0) die(`tauri build exited with code ${r.status}`);
}

// 5) Artifacts.
const nsisDir = join(target, 'release', 'bundle', 'nsis');
const setup = installerName(version, product);
const setupPath = join(nsisDir, setup);
const sigPath = `${setupPath}.sig`;
const exePath = join(target, 'release', `${binary}.exe`);
for (const p of [setupPath, sigPath, exePath]) if (!existsSync(p)) die(`missing ${p}`);
const notEmbedded = missingFromExe(readFileSync(exePath), Object.fromEntries(GEOIP_FILES.map((f) => [f.local, readFileSync(geoipPath(f))])));
if (notEmbedded.length) die(`${exePath} does not embed ${notEmbedded.join(', ')} (built without them, or with other copies): rebuild`);
const testOnly = testOnlyIn(readFileSync(exePath));
if (testOnly.length) die(`${exePath} carries the test-only ${testOnly.join(', ')} (built with the e2e-ssh-config feature or as a debug build): rebuild`);
mkdirSync(outDir, { recursive: true });
const portable = `${product}_${version}_x64-portable.exe`;
copyFileSync(setupPath, join(outDir, setup));
copyFileSync(sigPath, join(outDir, `${setup}.sig`));
copyFileSync(exePath, join(outDir, portable));

const urlBase = opt('url-base');
const url = urlBase ? `${urlBase.replace(/\/$/, '')}/${setup}` : githubAssetUrl(repo, version, setup);
const latest = buildLatestJson({ version, notes, signature: readFileSync(sigPath, 'utf8'), url });
writeFileSync(join(outDir, 'latest.json'), `${JSON.stringify(latest, null, 2)}\n`, 'utf8');
writeFileSync(join(outDir, 'notes.md'), `${notes}\n`, 'utf8');

console.log(`\nArtifacts in ${outDir}:\n  ${setup}\n  ${setup}.sig\n  ${portable}\n  latest.json\n  notes.md`);
if (urlBase) {
  console.log('\n(Test build with --url-base: do NOT publish.)');
} else {
  const q = (s) => `"${s}"`;
  console.log('\nReview and, if everything is fine, publish with (not executed):\n');
  console.log(`gh release create v${version} --repo ${repo} --title ${q(`Orchestra ${version}`)} --notes-file ${q(join(outDir, 'notes.md'))} ${q(join(outDir, setup))} ${q(join(outDir, `${setup}.sig`))} ${q(join(outDir, portable))} ${q(join(outDir, 'latest.json'))}`);
  console.log('\nlatest.json must go in the release marked «latest» (not a prerelease): the endpoint is releases/latest/download/latest.json.');
}
