// Path guards of the Second Opinion addon: which folder may be shared with an advisor, and how an attached file is read.
// Pure helpers (no MCP, no providers) so the tests can import them directly, like threads.mjs and live.mjs.
import fs from "node:fs";
import path from "node:path";
import os from "node:os";
import { StringDecoder } from "node:string_decoder";
import { secretName } from "./privacy.mjs";

const WIN = process.platform === "win32";

/**
 * Other spellings of a LOCAL Windows path, undone so that the guards compare the place and not its name:
 *   \\?\C:\x and \\.\C:\x (long-path / device prefix)            → C:\x
 *   \\?\UNC\host\share\x                                         → \\host\share\x
 *   \\host\C$\x (administrative share of a drive, any host name) → C:\x
 *   \\wsl$\Distro\mnt\c\x and \\wsl.localhost\Distro\mnt\c\x     → c:\x
 * A share of another computer that happens to be called C$ is compared as the local drive too: the guard may then
 * refuse a folder it could have shared, never the other way round. Anything else comes back unchanged.
 */
export function localPath(p) {
  let s = String(p ?? "");
  if (!/^[\\/]{2}/.test(s)) return s;
  s = s.replace(/\//g, "\\");
  s = s.replace(/^\\\\[?.]\\UNC\\/i, "\\\\").replace(/^\\\\[?.]\\([A-Za-z]:)/, "$1");
  const admin = s.match(/^\\\\[^\\]+\\([A-Za-z])\$(\\.*)?$/);
  if (admin) return `${admin[1]}:${admin[2] || "\\"}`;
  const wsl = s.match(/^\\\\wsl(?:\$|\.localhost)\\[^\\]+\\mnt\\([A-Za-z])(\\.*)?$/i);
  if (wsl) return `${wsl[1]}:${wsl[2] || "\\"}`;
  return s;
}

const LOOPBACK = /^(localhost|127(?:\.\d{1,3}){3}|::1|\[::1\]|0--1\.ipv6-literal\.net)$/i;
/**
 * Why a path cannot be judged by the guards at all (null = it can): a device path (\\.\pipe\x, \\?\Volume{…}\x,
 * \\?\GLOBALROOT\…), or a network path to THIS computer through a share whose local folder is unknown
 * (\\localhost\share\x: it could be the user folder under another name).
 */
export function unjudgeable(p, hostname = os.hostname()) {
  const s = localPath(p).replace(/\//g, "\\");
  if (/^\\\\[?.]\\/.test(s)) return "it is a device path (pass the plain path of the folder)";
  const unc = s.match(/^\\\\([^\\]+)\\/);
  if (unc && (LOOPBACK.test(unc[1]) || unc[1].toLowerCase() === String(hostname || "").toLowerCase())) return "it is a network path to this same computer (pass the local path of the folder)";
  return null;
}

/** Comparable form of a path: absolute, "/" separators, no trailing "/", lower case, local spellings undone. */
export const norm = (p) => path.resolve(localPath(p)).replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();

/** The place a path really is (links, junctions, subst drives and 8.3 names resolved), or the path itself if it is gone. */
export function realOf(p) {
  try { return fs.realpathSync.native(p); } catch { return path.resolve(p); }
}

/**
 * Why `folder` must not be shared with an advisor, or null. `home` = the user folder; `guarded` = [{ path, inner }]:
 * the folder may not be inside one of them and, unless `inner` is true (only being INSIDE it matters), may not contain
 * one either. Every guarded path counts under its own name AND under the place it really is (a config folder that is
 * a junction to another drive is guarded there too).
 */
export function forbiddenIn(folder, { home, guarded = [], hostname } = {}) {
  const bad = unjudgeable(folder, hostname);
  if (bad) return bad;
  const n = norm(folder);
  if (/^[a-z]:$/.test(n) || n === "" || /^\/\/[^/]+\/[^/]+$/.test(n)) return "it is the root of a drive";
  const both = (x) => [...new Set([norm(x), norm(realOf(x))])];
  if (home) for (const h of both(home)) if (h === n || h.startsWith(n + "/")) return "it is your user folder or contains it";
  for (const g of guarded) {
    if (!g?.path) continue;
    for (const x of both(g.path)) if (n === x || n.startsWith(x + "/")) return `it is inside ${g.path}`;
  }
  for (const g of guarded) {
    if (!g?.path || g.inner) continue;
    for (const x of both(g.path)) if (x.startsWith(n + "/")) return `it contains ${g.path}`;
  }
  return null;
}

// Files that are not text (never listed in the tree, searched or shown as a new file of a delta).
export const BINARY = /\.(png|jpe?g|webp|gif|bmp|tga|exr|hdr|dds|ktx2?|psd|glb|gltf|fbx|obj|blend\d?|wav|ogg|mp3|flac|mp4|webm|mov|ttf|otf|woff2?|zip|7z|rar|exe|dll|so|dylib|pck|res|scn|import|ctex|mesh|bin|pdb|lib|a|o|ico|svg)$/i;

// ---------- attached files ----------
// An attached file is never loaded whole: it is read in chunks up to what will be sent (a line range is found by
// scanning, without keeping what comes before it), so a huge log or a device cannot take the server down.
export const ATTACH = { perFile: 80_000, total: 200_000, scanBytes: 256 << 20, chunk: 1 << 16 };

/**
 * Up to `maxChars` characters of a text file: lines start..end (1-based, inclusive) or, without a range, from the top.
 * Returns { text, cut, size } or { error }. `cut` = there was more than what is returned.
 */
export function readTextBounded(file, { start = null, end = null, maxChars = ATTACH.perFile, scanBytes = ATTACH.scanBytes } = {}) {
  if (typeof file !== "string" || !path.isAbsolute(file)) return { error: "not an absolute path" };
  const dev = unjudgeable(file, null);
  if (dev && /device/.test(dev)) return { error: "a device path, not a file" };
  let st; try { st = fs.statSync(file); } catch (e) { return { error: `could not be read: ${e.code || e.message}` }; }
  if (!st.isFile()) return { error: st.isDirectory() ? "it is a folder, not a file" : "not a regular file" };
  if (secretName(file)) return { error: "it looks like a key or credential file: not attached" };
  let fd; try { fd = fs.openSync(file, "r"); } catch (e) { return { error: `could not be read: ${e.code || e.message}` }; }
  try {
    const dec = new StringDecoder("utf8"), buf = Buffer.alloc(ATTACH.chunk);
    let out = "", line = 1, scanned = 0, cut = false, pos = 0;
    const from = start || 1, to = end || (start ? start + 400 : Infinity);
    for (;;) {
      const n = fs.readSync(fd, buf, 0, buf.length, pos);
      if (n <= 0) break;
      if (pos === 0 && buf.subarray(0, n).includes(0)) return { error: "it is a binary file: not attached" };
      pos += n; scanned += n;
      const text = dec.write(buf.subarray(0, n));
      let i = 0;
      while (i < text.length && !cut) {
        const nl = text.indexOf("\n", i);
        const stop = nl < 0 ? text.length : nl + 1;
        if (line > to) { cut = true; break; }
        if (line >= from) {
          const room = maxChars - out.length;
          if (stop - i > room) { out += text.slice(i, i + room); cut = true; break; }
          out += text.slice(i, stop);
        }
        if (nl >= 0) line++;
        i = stop;
      }
      if (cut) break;
      if (scanned >= scanBytes) { cut = true; break; }
    }
    // A range that ends before the file does is not a cut: it is what was asked for.
    const more = cut && !(line > to);
    return { text: out.replace(/\n$/, ""), cut: more, size: st.size, lines: line };
  } catch (e) { return { error: `could not be read: ${e.code || e.message}` }; }
  finally { try { fs.closeSync(fd); } catch {} }
}

const sizeText = (n) => (n >= 1 << 20 ? `${(n / (1 << 20)).toFixed(1)} MB` : `${Math.max(1, Math.round(n / 1024))} KB`);
/**
 * The <file> blocks of the `files` parameter ("path" or "path#L10-200"). Returns { text, cut, paths }: `cut` =
 * something was clipped or left out for size (the caller declares it); `paths` = the files whose text is really in the
 * blocks. `scrub` = the privacy filter (for the contents and for the path each block is headed with).
 */
export function readFiles(list = [], { maxTotal = ATTACH.total, perFile = ATTACH.perFile, scrub = (t) => t } = {}) {
  let out = "", used = 0, cut = false;
  const paths = [];
  for (const spec of list) {
    const m = String(spec).match(/^(.*?)(?:#L?(\d+)(?:-L?(\d+))?)?$/);
    const file = m[1], start = m[2] ? +m[2] : null, end = m[3] ? +m[3] : null;
    const left = maxTotal - used;
    if (left <= 0) { out += `\n<file path="${scrub(String(spec))}">[left out: total cap for files]</file>\n`; cut = true; continue; }
    const cap = Math.min(left, perFile);
    const r = readTextBounded(file, { start, end, maxChars: cap });
    if (r.error) { out += `\n<file path="${scrub(String(file))}">[${/^could not be read/.test(r.error) ? r.error : `not attached: ${r.error}`}]</file>\n`; continue; }
    let t = scrub(r.text);
    if (r.cut) { cut = true; t += `\n…[cut: the file is ${sizeText(r.size)}; only the first ${t.length} characters${start ? " of that range" : ""} are here. Pass a line range (path#L10-200) for another part]`; }
    used += t.length;
    out += `\n<file path="${scrub(String(spec))}">\n${t}\n</file>\n`;
    paths.push(file);
  }
  return { text: out, cut, paths };
}
