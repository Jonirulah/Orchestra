#!/usr/bin/env node
// Bumps the version everywhere it appears (used by scripts/release.mjs).
//
// Usage: node scripts/bump-version.mjs <new version> [--dry]
// Touches: package.json, package-lock.json, src-tauri/tauri.conf.json, src-tauri/Cargo.toml,
// src-tauri/Cargo.lock, src/lib/settings.ts (APP_VERSION) and README.md / README.es.md
// (badge, installer name and status paragraph). Writes UTF-8 without BOM and keeps the line endings.

import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(fileURLToPath(new URL('.', import.meta.url)), '..');
const esc = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

/** Replacements per file: [regex with the old version, substitute]. `count` = how many times it must match. */
function rules(oldV, newV) {
  const o = esc(oldV);
  return {
    'package.json': [[new RegExp(`^(  "version": ")${o}(")`, 'm'), `$1${newV}$2`, 1]],
    // The root and packages[""] (the first two), never the dependencies.
    'package-lock.json': [
      [new RegExp(`^(  "name": "orchestra",\\r?\\n  "version": ")${o}(")`, 'm'), `$1${newV}$2`, 1],
      [new RegExp(`^(    "": \\{\\r?\\n      "name": "orchestra",\\r?\\n      "version": ")${o}(")`, 'm'), `$1${newV}$2`, 1],
    ],
    'src-tauri/tauri.conf.json': [[new RegExp(`^(  "version": ")${o}(")`, 'm'), `$1${newV}$2`, 1]],
    'src-tauri/Cargo.toml': [[new RegExp(`^(\\[package\\]\\r?\\nname = "orchestra"\\r?\\nversion = ")${o}(")`, 'm'), `$1${newV}$2`, 1]],
    'src-tauri/Cargo.lock': [[new RegExp(`^(name = "orchestra"\\r?\\nversion = ")${o}(")`, 'm'), `$1${newV}$2`, 1]],
    'src/lib/settings.ts': [[new RegExp(`^(export const APP_VERSION = ')${o}(';)`, 'm'), `$1${newV}$2`, 1]],
    'README.md': readmeRules(o, newV, 'Version'),
    'README.es.md': readmeRules(o, newV, 'Versión'),
  };
}

function readmeRules(o, newV, word) {
  return [
    [new RegExp(`(alt="${word} )${o}(")`, 'g'), `$1${newV}$2`, 1],
    [new RegExp(`(badge/version-)${o}(-)`, 'g'), `$1${newV}$2`, 1],
    [new RegExp(`(Orchestra_)${o}(_x64-(?:setup|portable)\\.exe)`, 'g'), `$1${newV}$2`, -1], // -1 = at least one
    [new RegExp(`^(Orchestra )${o}( \\()`, 'gm'), `$1${newV}$2`, 1],
  ];
}

export const FILES = Object.keys(rules('0.0.0', '0.0.1'));

/**
 * Applies the bump to the given contents ({ path: text }). Returns the new texts and
 * throws if any pattern does not appear the expected number of times (so a half-bumped version is never published).
 */
export function bumpContents(contents, oldV, newV) {
  if (!/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(newV)) throw new Error(`invalid version: ${newV}`);
  if (oldV === newV) throw new Error(`the version is already ${newV}`);
  const out = {};
  for (const [file, list] of Object.entries(rules(oldV, newV))) {
    let text = contents[file];
    if (text === undefined) throw new Error(`missing ${file}`);
    for (const [re, sub, count] of list) {
      const n = (text.match(new RegExp(re.source, re.flags.includes('g') ? re.flags : `${re.flags}g`)) ?? []).length;
      if (count === -1 ? n < 1 : n !== count) throw new Error(`${file}: ${re} matches ${n} times (expected ${count === -1 ? '≥1' : count})`);
      text = text.replace(re, sub);
    }
    out[file] = text;
  }
  return out;
}

/** Current version (the one in package.json). */
export const currentVersion = (pkgText) => JSON.parse(pkgText).version;

function main(argv) {
  const newV = argv.find((a) => !a.startsWith('--'));
  if (!newV) { console.error('usage: bump-version.mjs <version> [--dry]'); process.exit(2); }
  const read = (f) => readFileSync(join(ROOT, f), 'utf8').replace(/^﻿/, '');
  const contents = Object.fromEntries(FILES.map((f) => [f, read(f)]));
  const oldV = currentVersion(contents['package.json']);
  const next = bumpContents(contents, oldV, newV);
  for (const f of FILES) {
    if (next[f] === contents[f]) continue;
    if (!argv.includes('--dry')) writeFileSync(join(ROOT, f), next[f], 'utf8');
    console.log(`${argv.includes('--dry') ? '(dry) ' : ''}${f}: ${oldV} -> ${newV}`);
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) main(process.argv.slice(2));
