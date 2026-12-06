import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { FILES, bumpContents, currentVersion } from './bump-version.mjs';

const ROOT = join(fileURLToPath(new URL('.', import.meta.url)), '..');
const real = () => Object.fromEntries(FILES.map((f) => [f, readFileSync(join(ROOT, f), 'utf8')]));

test('bumpContents on the real files: changes only the Orchestra version in each place', () => {
  const before = real();
  const oldV = currentVersion(before['package.json']);
  const after = bumpContents(before, oldV, '9.8.7');
  assert.equal(JSON.parse(after['package.json']).version, '9.8.7');
  const lock = JSON.parse(after['package-lock.json']);
  assert.equal(lock.version, '9.8.7');
  assert.equal(lock.packages[''].version, '9.8.7');
  assert.equal(JSON.parse(after['src-tauri/tauri.conf.json']).version, '9.8.7');
  assert.match(after['src-tauri/Cargo.toml'], /^\[package\]\r?\nname = "orchestra"\r?\nversion = "9\.8\.7"/m);
  assert.match(after['src-tauri/Cargo.lock'], /^name = "orchestra"\r?\nversion = "9\.8\.7"/m);
  assert.match(after['src/lib/settings.ts'], /APP_VERSION = '9\.8\.7'/);
  for (const r of ['README.md', 'README.es.md']) {
    assert.ok(after[r].includes('badge/version-9.8.7-orange'));
    assert.ok(after[r].includes('Orchestra_9.8.7_x64-setup.exe'));
    assert.ok(after[r].includes('Orchestra_9.8.7_x64-portable.exe'));
    assert.ok(!after[r].includes(`Orchestra_${oldV}_x64-setup.exe`));
    assert.match(after[r], /^Orchestra 9\.8\.7 \(/m);
  }
  // Nothing else changes: same lines except the version ones.
  for (const f of FILES) {
    const a = before[f].split('\n'), b = after[f].split('\n');
    assert.equal(a.length, b.length, f);
    const changed = a.filter((l, i) => l !== b[i]);
    assert.ok(changed.length >= 1 && changed.length <= 4, `${f}: ${changed.length} lines changed`);
    for (const l of changed) assert.ok(l.includes(oldV), `${f}: changed a line without the version: ${l}`);
  }
});

test('bumpContents fails if a pattern is missing (never leaves a half-bumped version)', () => {
  const c = real();
  const oldV = currentVersion(c['package.json']);
  assert.throws(() => bumpContents({ ...c, 'src/lib/settings.ts': '// no version' }, oldV, '9.8.7'), /settings\.ts/);
  assert.throws(() => bumpContents(c, oldV, oldV), /already/);
  assert.throws(() => bumpContents(c, oldV, 'v1'), /invalid version/);
  const { 'README.md': _, ...withoutReadme } = c;
  assert.throws(() => bumpContents(withoutReadme, oldV, '9.8.7'), /missing README\.md/);
});
