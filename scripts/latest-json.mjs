#!/usr/bin/env node
// Generates the latest.json read by tauri-plugin-updater.
//
// Usage: node scripts/latest-json.mjs --version 0.3.1 --sig <.sig file> --url <installer URL>
//                                     [--changelog CHANGELOG.md] [--date <ISO>] [--out latest.json]
// The notes come from the `## [<version>]` section of the CHANGELOG. Without --out it prints the JSON.

import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

/** Release platform: the plugin looks for `windows-x86_64-nsis` first and then `windows-x86_64`. */
export const PLATFORMS = ['windows-x86_64-nsis', 'windows-x86_64'];

/** Text of the CHANGELOG section `## [version] - date` (without the heading), or null if it is missing. */
export function notesFromChangelog(changelog, version) {
  const lines = changelog.replace(/\r\n/g, '\n').split('\n');
  const esc = version.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const head = new RegExp(`^## \\[v?${esc}\\]`);
  const start = lines.findIndex((l) => head.test(l));
  if (start < 0) return null;
  let end = lines.findIndex((l, i) => i > start && /^## /.test(l));
  if (end < 0) end = lines.length;
  // The reference links at the end (`[0.3.0]: https://…`) are not notes.
  const body = lines.slice(start + 1, end).filter((l) => !/^\[[^\]]+\]:\s*\S+/.test(l));
  return body.join('\n').trim();
}

/** Download URL of the installer in the GitHub release. */
export function githubAssetUrl(repo, version, file) {
  return `https://github.com/${repo}/releases/download/v${version}/${file}`;
}

/** Name of the NSIS installer produced by tauri build. */
export const installerName = (version, product = 'Orchestra') => `${product}_${version}_x64-setup.exe`;

/**
 * latest.json for the `releases/latest/download/latest.json` endpoint.
 * `signature` = contents of the .sig that tauri build leaves next to the installer.
 */
export function buildLatestJson({ version, notes, pubDate, signature, url }) {
  if (!/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version ?? '')) throw new Error(`invalid version: ${version}`);
  const sig = String(signature ?? '').trim();
  if (!sig) throw new Error('missing signature (.sig)');
  if (!/^https?:\/\//.test(url ?? '')) throw new Error(`invalid URL: ${url}`);
  const date = new Date(pubDate ?? Date.now());
  if (Number.isNaN(date.getTime())) throw new Error(`invalid date: ${pubDate}`);
  const entry = { signature: sig, url };
  return {
    version,
    notes: notes ?? '',
    // RFC 3339 without milliseconds (the plugin requires it).
    pub_date: date.toISOString().replace(/\.\d{3}Z$/, 'Z'),
    platforms: Object.fromEntries(PLATFORMS.map((p) => [p, { ...entry }])),
  };
}

function arg(argv, name) {
  const i = argv.indexOf(`--${name}`);
  return i >= 0 ? argv[i + 1] : undefined;
}

function main(argv) {
  const version = arg(argv, 'version');
  const sigFile = arg(argv, 'sig');
  const url = arg(argv, 'url');
  if (!version || !sigFile || !url) {
    console.error('usage: latest-json.mjs --version X.Y.Z --sig <file.sig> --url <url> [--changelog CHANGELOG.md] [--date ISO] [--out file]');
    process.exit(2);
  }
  const changelog = readFileSync(arg(argv, 'changelog') ?? 'CHANGELOG.md', 'utf8');
  const notes = notesFromChangelog(changelog, version);
  if (notes == null) {
    console.error(`The CHANGELOG has no «## [${version}]» section.`);
    process.exit(1);
  }
  const json = buildLatestJson({ version, notes, pubDate: arg(argv, 'date'), signature: readFileSync(sigFile, 'utf8'), url });
  const text = `${JSON.stringify(json, null, 2)}\n`;
  const out = arg(argv, 'out');
  if (out) writeFileSync(out, text, 'utf8');
  else process.stdout.write(text);
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) main(process.argv.slice(2));
