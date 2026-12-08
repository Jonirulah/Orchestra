// Privacy filters of the Second Opinion addon: what is stripped from anything that goes to a provider (transcript,
// files, diffs, tool outputs, questions) and which identifiers are safe to turn into a path.
// Pure helpers (no MCP, no providers) so the tests can import them directly, like threads.mjs and live.mjs.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

/**
 * A session id that may become a file name (`<id>.jsonl`): letters, digits, "_" and "-" only. No dots, slashes,
 * backslashes or colons, so it can never leave the folder it is joined to ("..", "a/b", "C:x").
 */
export const SESSION_ID_RE = /^[A-Za-z0-9][A-Za-z0-9_-]{7,99}$/;
export const validSessionId = (id) => typeof id === "string" && SESSION_ID_RE.test(id);

// File names that usually hold keys ("clave" is Spanish for key: file names in Spanish projects). Shared by the folder
// tree, the read-only tools, the attached files and the blind delta (tracked files too), so that the exclusions are the
// same everywhere. Besides names: anything under .ssh/ or .gnupg/, the AWS, Docker and Kubernetes credential files.
export const SECRET = /(^|\/)(\.env[^/]*|[^/]+\.env|[^/]*clave[^/]*|[^/]*secret[^/]*|[^/]*credential[^/]*|[^/]*\.(pem|key|pfx|p12|p8|ppk|jks|keystore|kdbx)|id_(rsa|dsa|ecdsa|ed25519|xmss)[^/]*|[._]netrc|\.pgpass|\.git-credentials|\.htpasswd|\.dev\.vars|\.my\.cnf|service-account[^/]*\.json)$|(^|\/)(\.ssh|\.gnupg)\/|(^|\/)(\.aws\/(credentials|config)|\.docker\/config\.json|\.kube\/config)$/i;
export const secretName = (p) => SECRET.test(String(p).replace(/\\/g, "/"));

// New files nobody has committed yet (a blind delta sends their CONTENTS): a wider list. Besides SECRET: local
// overrides (*.local.json), the files tools keep their tokens in, the variable and state files of deploy tools, an SSH
// key under any name (id_<x> without an extension), certificates and key stores, database dumps, Godot's export presets
// (signing and notarization passwords), anything under a secrets/ folder, and whatever is named after a token, a
// password or an API key and is not source code (token.txt, passwords.md, set_api_key.ps1: yes; token.rs: no, that is
// there to be read). Scripts and docs do not count as source code here: they are where keys get pasted.
const SOURCE_EXT = /\.(c|h|cc|cpp|cxx|hpp|cs|go|rs|py|pyi|rb|php|java|kt|kts|swift|m|mm|js|mjs|cjs|jsx|ts|mts|cts|tsx|svelte|vue|astro|gd|gdshader|lua|html?|css|scss|sass|less|tex|proto|graphql|gql|dart|scala|clj|cljs|ex|exs|erl|hs|ml|mli|fs|fsx|r|jl|zig|nim|v|sv|vhd|vhdl|cmake|gradle|tf|pl|pm|tcl|el|lisp|scm|rkt|asm|s|wgsl|glsl|hlsl|shader)$/i;
const RISKY_NEW = /(^|\/)([^/]*\.local\.(json|ya?ml|toml|ini|env)|\.npmrc|\.pypirc|\.yarnrc\.yml|\.dockercfg|kubeconfig[^/]*|[^/]*\.(tfvars|tfstate)(\.[^/]*)?|id_[^/.]+|auth\.json|[^/]*-key\.json|[^/]*\.(ovpn|asc|der|p12|pfx|keystore|jks|gpg|age)|export_presets\.cfg|[^/]*dump[^/]*\.sql|[^/]*\.dump)$|(^|\/)secrets\//i;
const NAMED_AFTER_A_SECRET = /(^|\/)[^/]*(token|passwor[dt]|passwd|passphrase|api[_-]?key|private[_-]?key|access[_-]?key)[^/]*$/i;
/** Whether a new, uncommitted file is one whose contents are never sent (see above). */
export const riskyNewName = (p) => {
  const f = String(p).replace(/\\/g, "/");
  return SECRET.test(f) || RISKY_NEW.test(f) || (NAMED_AFTER_A_SECRET.test(f) && !SOURCE_EXT.test(f));
};

// ---------- the person: the home folder and the account folders ----------
const rx = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
// One or more separators: "\" and "/" in any number ("\\" is a backslash as JSON writes it), and their URL encodings.
const SEP = "(?:[\\\\/]|%5[Cc]|%2[Ff])+";
const ACCOUNT_KINDS = "claude|codex|antigravity|opencode|gemini";
const ACCOUNT_DIR = new RegExp(`^\\.(${ACCOUNT_KINDS})-(.+)$`, "i");
// Where a folder name ends: not inside a longer name; a dot that only ends a sentence is not part of it.
const NAME_END = "(?![A-Za-z0-9_~-]|\\.[A-Za-z0-9])";

/** One character of a folder name as written or URL-encoded ("%20" or "+" for a space). */
const encChar = (c) => {
  if (/[A-Za-z0-9]/.test(c)) return c;
  const alts = [rx(c)];
  let e = c; try { e = encodeURIComponent(c); } catch {}
  if (e !== c) alts.push(rx(e));
  if (c === " ") alts.push("\\+");
  return alts.length > 1 ? `(?:${alts.join("|")})` : alts[0];
};
/**
 * The 8.3 short name Windows gives a folder whose name is not a valid 8.3 name ("Maria Lopez" → MARIAL~1, or the hashed
 * form MA1B2C~1 after four of them), as a regex; null when the name has no short form. Derived from the real name at
 * run time, never written anywhere.
 */
function shortName(seg) {
  const dot = seg.lastIndexOf(".");
  const base = dot > 0 ? seg.slice(0, dot) : seg, ext = dot > 0 ? seg.slice(dot + 1) : "";
  const ok83 = /^[A-Za-z0-9!#$%&'()@^_`{}~-]{1,8}$/;
  if (ok83.test(base) && (!ext || /^[A-Za-z0-9!#$%&'()@^_`{}~-]{1,3}$/.test(ext))) return null;
  const clean = (s) => [...s.toUpperCase().replace(/[\s.]/g, "")].map((c) => (/[A-Z0-9!#$%&'()@^_`{}~-]/.test(c) ? rx(c) : (/[+,;=[\]]/.test(c) ? "_" : "."))).filter(Boolean);
  const b = clean(base), e = clean(ext).slice(0, 3);
  if (!b.length) return null;
  const tail = `~\\d{1,6}${e.length ? `\\.${e.join("")}` : ""}`;
  return `(?:${b.slice(0, 6).join("")}${tail}|${b.slice(0, 2).join("")}[0-9A-Fa-f]{4}${tail})`;
}
const segment = (seg) => { const s = shortName(seg); const full = [...seg].map(encChar).join(""); return s ? `(?:${full}|${s})` : full; };

/**
 * A regex source for a local folder in every spelling a tool writes it:
 *  Windows "X:\a\b": X:\a\b, X:/a/b, "X:\\a\\b" (JSON), any case, URL-encoded (X%3A%5Ca%5Cb, file:///X:/a%20b),
 *  8.3 short names (A~1), /x/a/b and /mnt/x/a/b, UNC shares (\\localhost\x$\a\b, \\?\X:\a\b, \\?\UNC\host\x$\…),
 *  and without the drive (\a\b: what %HOMEPATH% holds);
 *  POSIX "/a/b": /a/b, URL-encoded.
 * null for a path that is not absolute or too short to be anybody's ("/root", "C:\x").
 */
export function pathPattern(p) {
  const h = String(p || "").replace(/[\\/]+$/, "");
  const win = h.match(/^([A-Za-z]):[\\/]+(.+)$/);
  if (win) {
    const segs = win[2].split(/[\\/]+/).filter(Boolean);
    if (!segs.length) return null;
    const d = `[${win[1].toUpperCase()}${win[1].toLowerCase()}]`;
    const host = "[^\\\\/\\s\"'<>|]{1,63}[\\\\/]+";
    const drive = [
      `\\b${d}(?::|%3[Aa])`, // C: C%3A, also after \\?\ and file:///
      `(?<![A-Za-z0-9_.~-])(?:/mnt|/cygdrive)?/${d}(?=[\\\\/])`, // /c/… /mnt/c/…
      `[\\\\/]{2}(?:${host}){1,3}${d}(?:\\$|%24)`, // \\localhost\c$\…  \\?\UNC\host\c$\…
      `(?<![A-Za-z0-9_.~:$%\\\\/-])(?=[\\\\/][A-Za-z])`, // \Users\x (no drive)
    ];
    return `(?:${drive.join("|")})${SEP}${segs.map(segment).join(SEP)}${NAME_END}`;
  }
  if (h.startsWith("/")) {
    const segs = h.split("/").filter(Boolean);
    // "/root" or "/app" is nobody's name, and a word a path may hold for other reasons: only a path two levels deep.
    if (segs.length < 2) return null;
    return `(?<![A-Za-z0-9_.~-])(?:/|%2[Ff])${segs.map(segment).join(SEP)}${NAME_END}`;
  }
  return null;
}
/** How Claude Code spells a folder in the name of a project folder: every character that is not a letter or digit → "-". */
const encodedName = (p) => String(p || "").replace(/[\\/]+$/, "").replace(/[^A-Za-z0-9]/g, "-");

/**
 * Builds the filter of what names the person on this machine, for text that goes to a provider:
 *  - the home folder (`home`: one path or several, e.g. the profile and the HOME an agent was given), in every
 *    spelling of pathPattern() → "~";
 *  - the same folder as Claude Code spells it in the name of a project folder (C--Users-x) → "[home]";
 *  - the account folders of the agents (.claude-<name>, .codex-<name>, .antigravity-<name>, .opencode-<name>,
 *    .gemini-<name>): the ones that exist (`accounts`, their names) → ".claude-[account-1]"… wherever they are
 *    written; any other one right under the home, however the home is written (~, $HOME, ${HOME}, %HOME%,
 *    %USERPROFILE%, $env:USERPROFILE, %HOMEDRIVE%%HOMEPATH%…) → ".claude-[account]";
 *  - the configuration folders of accounts that live anywhere (`dirs`, full paths: Orchestra's accounts, CLAUDE_CONFIG_DIR,
 *    CODEX_HOME…) in every spelling → "[account-dir-1]"…
 * The default folders (.claude, .codex) name nobody and stay; so does a ".claude-plugin" that is not under the home.
 * NOT covered: the user name on its own, outside a path.
 */
export function identityScrubber({ home = "", accounts = [], dirs = [] } = {}) {
  const steps = [];
  const homes = [...new Set((Array.isArray(home) ? home : [home]).map((h) => String(h || "").replace(/[\\/]+$/, "")).filter(Boolean))].sort((a, b) => b.length - a.length);
  // 0. Account folders that live anywhere: the whole path, before the home (one may be inside it).
  const names = accounts.map(String);
  const outside = [];
  for (const d of [...new Set(dirs.map((x) => String(x || "").replace(/[\\/]+$/, "")).filter(Boolean))]) {
    const base = d.split(/[\\/]/).pop();
    if (ACCOUNT_DIR.test(base)) names.push(base); // its name goes wherever it is written, like the others
    if (!homes.some((h) => path.dirname(d) === h)) outside.push(d); // right under the home: the name is enough
  }
  outside.sort((a, b) => b.length - a.length).forEach((d, i) => {
    const src = pathPattern(d);
    if (src) steps.push([new RegExp(src, "gi"), `[account-dir-${i + 1}]`]);
    const enc = encodedName(d);
    if (enc.length >= 8) steps.push([new RegExp(`(?<![A-Za-z0-9])${rx(enc)}(?![A-Za-z0-9])`, "gi"), `[account-dir-${i + 1}]`]);
  });
  // 1. The account folders that exist, numbered per kind, the longest name first (".claude-work-2" before ".claude-work").
  const kinds = new Map();
  for (const a of [...new Set(names)].sort()) {
    const k = (a.match(ACCOUNT_DIR) || [])[1]?.toLowerCase();
    if (k) kinds.set(k, [...(kinds.get(k) || []), a]);
  }
  const known = [...kinds].flatMap(([k, list]) => list.map((name, i) => ({ name, k, to: `.${k}-[account-${i + 1}]` }))).sort((x, y) => y.name.length - x.name.length);
  for (const a of known) steps.push([new RegExp(`(?<![A-Za-z0-9_])${rx(a.name)}(?![A-Za-z0-9_-])`, "gi"), a.to]);
  // 2. The home folder(s).
  for (const h of homes) {
    const src = pathPattern(h);
    if (!src) continue;
    steps.push([new RegExp(src, "gi"), "~"]);
    const encoded = encodedName(h);
    steps.push([new RegExp(`(?<![A-Za-z0-9])${rx(encoded)}(?![A-Za-z0-9])`, "gi"), "[home]"]);
    for (const a of known) steps.push([new RegExp(`\\[home\\]-${rx(a.name.replace(/[^A-Za-z0-9]/g, "-"))}(?![A-Za-z0-9])`, "gi"), `[home]--${a.k}-[account-${a.to.match(/\d+/)[0]}]`]);
  }
  // 3. Any other account folder right under the home, however the home is written.
  const HOME_WORD = "(?:~|\\$\\{?(?:HOME|USERPROFILE)\\}?|%(?:HOME|USERPROFILE)%|%HOMEDRIVE%%HOMEPATH%|\\$env:(?:HOME|USERPROFILE))";
  steps.push([new RegExp(`(${HOME_WORD}${SEP}\\.(?:${ACCOUNT_KINDS})-)[A-Za-z0-9_@+-]+(?:\\.[A-Za-z0-9_@+-]+)*`, "gi"), "$1[account]"]);
  return (t) => { let s = String(t); for (const [re, to] of steps) s = s.replace(re, to); return s; };
}

// The filter for this machine. Rebuilt when what it is made of changes (checked at most every IDENTITY_CHECK_MS): the
// home folder or the folders holding account folders got a new entry (their modification time), the environment
// names another account folder, or the accounts Orchestra configured changed (setAccountDirs, re-read every 30 s).
const IDENTITY_CHECK_MS = 250, CONFIG_CHECK_MS = 30_000;
const ENV_DIRS = ["CLAUDE_CONFIG_DIR", "CODEX_HOME", "GEMINI_CLI_HOME", "OPENCODE_CONFIG_DIR", "OPENCODE_DATA_DIR"];
let own = null, ownKey = "", ownAt = 0;
let accountDirsOf = null, cfgDirs = [], cfgAt = 0;
/** The server passes how to list the account folders Orchestra configured (they may live anywhere, under any name). */
export function setAccountDirs(fn) { accountDirsOf = typeof fn === "function" ? fn : null; cfgAt = 0; ownAt = 0; }
const mtime = (p) => { try { return fs.statSync(p).mtimeMs; } catch { return 0; } };
function ownIdentity() {
  const now = Date.now();
  if (own && now - ownAt < IDENTITY_CHECK_MS) return own;
  ownAt = now;
  const homes = [];
  try { homes.push(os.homedir()); } catch {}
  for (const v of ["HOME", "USERPROFILE"]) if (process.env[v]) homes.push(process.env[v]);
  const clean = (list) => [...new Set(list.filter((h) => typeof h === "string" && path.isAbsolute(h)).map((h) => h.replace(/[\\/]+$/, "")))];
  const looked = clean(homes);
  // The profile of the OS account too, as a path only: an agent may run the server with USERPROFILE/HOME pointing
  // at an account folder.
  try { homes.push(os.userInfo().homedir); } catch {}
  const home = clean(homes);
  if (accountDirsOf && now - cfgAt > CONFIG_CHECK_MS) { cfgAt = now; try { cfgDirs = (accountDirsOf() || []).filter((d) => typeof d === "string" && path.isAbsolute(d)); } catch {} }
  const envDirs = ENV_DIRS.map((v) => process.env[v]).filter((d) => typeof d === "string" && path.isAbsolute(d));
  const dirs = [...new Set([...envDirs, ...cfgDirs])];
  const scan = [...new Set([...looked, ...dirs.map((d) => path.dirname(d.replace(/[\\/]+$/, "")))])];
  const key = JSON.stringify([home, dirs, scan.map(mtime)]);
  if (own && key === ownKey) return own;
  // The account folders: the ones right under the home and next to the configured ones (their names only).
  const accounts = [];
  for (const d of scan) { try { accounts.push(...fs.readdirSync(d).filter((n) => ACCOUNT_DIR.test(n))); } catch {} }
  ownKey = key;
  return (own = identityScrubber({ home, accounts, dirs }));
}
/** A path as an advisor was shown it ("~\proj\a.js") back to the real one. Anything else comes back as it is. */
export const expandHome = (p, home = os.homedir()) => (typeof p === "string" && /^~(?=$|[\\/])/.test(p) ? home + p.slice(1) : p);

// PEM blocks that are public by nature stay (a certificate in a diff is not a secret); every other block goes whole.
const PEM_PUBLIC = /^(CERTIFICATE|TRUSTED CERTIFICATE|CERTIFICATE REQUEST|NEW CERTIFICATE REQUEST|X509 CRL|PUBLIC KEY|RSA PUBLIC KEY|EC PUBLIC KEY|PGP PUBLIC KEY BLOCK|PGP SIGNATURE|SSH2 PUBLIC KEY)$/;
const PEM_BEGIN = "-----BEGIN ", PEM_END = "-----END ";
// A line of key material: base64 or a "Proc-Type: …" header, after an optional diff mark ("+", "-", " ").
const KEY_LINE = /^\s*[+ -]?\s*([A-Za-z0-9+\/=]*|[A-Za-z-]{1,30}: .{0,120})\s*$/;
/**
 * Replaces PEM blocks (-----BEGIN X PRIVATE KEY----- … -----END …-----) with "[key]". One forward pass with indexOf
 * (no regex over the body): a text full of BEGIN lines without an END cannot make it quadratic. A block cut short
 * (no END line: a clipped tool output, a cut diff) loses everything up to the first line that is not key material;
 * lines end at a newline or at an escaped one ("\n" inside a JSON string), and a diff mark before them does not count.
 */
export function scrubPem(t) {
  let i = t.indexOf(PEM_BEGIN);
  if (i < 0) return t;
  let out = "", from = 0, noEndFrom = Infinity;
  while (i >= 0) {
    const labelEnd = t.indexOf("-----", i + PEM_BEGIN.length);
    const label = labelEnd > 0 && labelEnd - i < 80 ? t.slice(i + PEM_BEGIN.length, labelEnd) : null;
    if (label == null || !/^[A-Z0-9 ]+$/.test(label) || PEM_PUBLIC.test(label)) { i = t.indexOf(PEM_BEGIN, i + PEM_BEGIN.length); continue; }
    let stop = -1;
    if (i < noEndFrom) {
      const e = t.indexOf(PEM_END, labelEnd);
      if (e < 0) noEndFrom = i; // no END anywhere after this point: later blocks need not look for one again
      else { const close = t.indexOf("-----", e + PEM_END.length); stop = close < 0 || close - e > 80 ? e + PEM_END.length : close + 5; }
    }
    if (stop < 0) {
      // Cut short: eat the following lines while they look like key material (base64, "Proc-Type: …", blank).
      stop = labelEnd + 5;
      for (;;) {
        const nl = t.indexOf("\n", stop), esc = t.indexOf("\\n", stop);
        const real = nl >= 0 && (esc < 0 || nl < esc);
        const end = real ? nl : esc;
        let line = t.slice(stop, end < 0 ? t.length : end);
        if (!real && line.endsWith("\\r")) line = line.slice(0, -2);
        if (line.length > 200 || !KEY_LINE.test(line)) break;
        if (end < 0) { stop = t.length; break; }
        stop = end + (real ? 1 : 2);
      }
    }
    out += t.slice(from, i) + "[key]";
    from = stop;
    i = t.indexOf(PEM_BEGIN, stop);
  }
  return out + t.slice(from);
}

// name = value pairs. Bounded everywhere, so that a long run without spaces stays linear (see the e-mail rule).
//  - ENV style (UPPER_CASE names with KEY/TOKEN/SECRET/PASSWORD/PASSWD/PASSPHRASE/CREDENTIAL, or ending in _PASS/_PWD),
//    also as a JSON key ("API_KEY": "…") or in PowerShell ($env:API_KEY = "…");
//  - any case, for names that say what they hold (password, secret, token, apiKey, api_key, access-key, privateKey,
//    credential…), also JSON-quoted, YAML (name: value) or a command-line option (--password value).
// A quoted value goes WHOLE, whatever quotes it has ("…", '…', `…`, \"…\" inside a JSON string), and so does the rest
// of the line after a quote that does not close. An unquoted one goes when it looks like a literal (a digit or a
// symbol; for ENV names, any 8 characters that are not only digits): `password = user_password` or
// `token = crypto.randomBytes(32)` is code under review, not a secret, and stays readable.
const PAIR_SEP = String.raw`(\\?["'\`]?\s{0,8}(?::=|=>|[=:])\s{0,8})`;
// The value: \"…\" (inside a JSON string), "…" (with its escapes), '…', `…`, a quote that does not close before the
// end of the line, or a bare word. Eleven groups (the replacer below counts on their order).
const VALUE = String.raw`(?:(\\")((?:(?!\\")[^\n]){1,512})\\"|(")((?:[^"\\\n]|\\.){1,512})"|(')([^'\n]{1,512})'|(\`)([^\`\n]{1,512})\`|(?<oq>["'\`])((?:(?!\k<oq>)[^\n]){1,512})(?=\r?\n|$)|([^\s"'\`,;(){}\[\]<>]{1,256}))`;
const ENV_NAME = "[A-Z0-9_]*(?:KEY|TOKEN|SECRET|PASSWORD|PASSWD|PASSPHRASE|CREDENTIALS?)[A-Z0-9_]*|[A-Z0-9_]*_(?:PASS|PWD)";
const NAMED = "[A-Za-z0-9_.-]{0,40}?(?:password|passwd|passphrase|secret|token|api[_-]?key|access[_-]?key|private[_-]?key|auth[_-]?key|signing[_-]?key|credentials?)[A-Za-z0-9_-]{0,40}";
const ENV_PAIR = new RegExp(`(?<![A-Za-z0-9_])(${ENV_NAME})(?![A-Za-z0-9_])${PAIR_SEP}${VALUE}`, "g");
const NAMED_PAIR = new RegExp(`\\b(${NAMED})${PAIR_SEP}${VALUE}`, "gi");
const CLI_PAIR = new RegExp(`((?<![A-Za-z0-9_-])--?[A-Za-z0-9_-]{0,30}(?:password|passwd|passphrase|token|secret|api[_-]?key|access[_-]?key))(\\s{1,4})${VALUE}`, "gi");
const LITERAL = /\d|[!@#$%^&*+\/=~]/;
/** The replacer of the three pair rules; `bare(v)` says whether an unquoted value goes. */
const pairReplacer = (bare) => (all, name, sep, ...g) => {
  const [eq, ev, dq, dv, sq, sv, bq, bv, oq, ov, raw] = g;
  const q = eq ?? dq ?? sq ?? bq;
  if (q != null) { const v = ev ?? dv ?? sv ?? bv; return v === "[key]" ? all : `${name}${sep}${q}[key]${q}`; }
  if (oq != null) return `${name}${sep}${oq}[key]`; // a quote that does not close on this line: the rest of it goes
  return raw === "[key]" || raw.startsWith("[key]") || !bare(raw) ? all : `${name}${sep}[key]`;
};
// .netrc: "machine <host> login <user> password <value>", on one line or several: there is no "=" for the pair rules
// to find. Bounded like the rest; a value that does not look like a literal stays ("login the password must…").
const NETRC = /\b((?:machine|login)\s{1,8}\S{1,256}\s{1,8}(?:login\s{1,8}\S{1,256}\s{1,8})?password\s{1,8})(\S{1,256})/gi;
// Tokens recognised by their prefix. The generic sk-/rk-/pk- needs a digit in it, so that "mask-sk-overlay-component"
// (an identifier) stays.
const PREFIXED = /\b(gh[pousr]_|github_pat_|xox[abprs]-|xapp-|AIza|glpat-|AKIA|ASIA|whsec_|shpat_|dop_v1_)[A-Za-z0-9_-]{16,}|\b(npm_|hf_)[A-Za-z0-9]{20,}|\bpypi-[A-Za-z0-9_-]{16,}|\bya29\.[A-Za-z0-9_-]{16,}|\bAGE-SECRET-KEY-1[A-Z0-9]{16,}|\bSG\.[A-Za-z0-9_-]{16,}\.[A-Za-z0-9_-]{16,}/g;

// E-mail addresses, found from their "@" (a regex that starts with the local part is tried at every character: 0.85 s
// on 10 MB; this, a few ms). Bounded like RFC 5321: local part ≤ 64, domain ≤ 253 (an unbounded [..]+@ was quadratic
// on a long run without spaces: 60k characters 3.2 s, 180k ~30 s, which hung the consult).
const EMAIL_DOMAIN = /@[A-Za-z0-9.-]{1,253}\.[A-Za-z]{2,24}/g, EMAIL_LOCAL = /[A-Za-z0-9._%+-]/;
function scrubEmails(t) {
  if (!t.includes("@")) return t;
  let out = "", from = 0;
  EMAIL_DOMAIN.lastIndex = 0;
  for (let m; (m = EMAIL_DOMAIN.exec(t)); ) {
    let s = m.index;
    const min = Math.max(from, m.index - 64);
    while (s > min && EMAIL_LOCAL.test(t[s - 1])) s--;
    if (s === m.index) continue;
    out += t.slice(from, s) + "[email]";
    from = m.index + m[0].length;
  }
  return out + t.slice(from);
}

export function scrub(t) {
  const s = scrubPem(ownIdentity()(String(t))
    .replace(/<system-reminder>[\s\S]*?<\/system-reminder>/g, ""))
    .replace(NETRC, (all, head, v) => (v !== "[key]" && LITERAL.test(v) ? `${head}[key]` : all))
    // scheme://user:password@host (anchored on "://": a rule that starts with the scheme is tried at every letter).
    .replace(/(:\/\/[^\s:\/@]{0,64}):[^\s@\/]{3,128}@/g, "$1:[key]@");
  return scrubEmails(s)
    .replace(/\b(sk|rk|pk)[-_][A-Za-z0-9_-]{16,}/g, (m) => (/\d/.test(m) ? "[key]" : m))
    .replace(PREFIXED, "[key]")
    .replace(/\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}/g, "[key]") // JWT
    .replace(/\b(Bearer|Basic)\s+[A-Za-z0-9._~+\/=-]{12,}/gi, "$1 [key]")
    // Authorization: <scheme> <credentials>, any scheme (Token, Digest, Bot…) and a value of any length.
    .replace(/(\bAuthorization\\?["']?\s{0,8}[:=]\s{0,8}\\?["']?)(?:([A-Za-z]{2,20})\s+)?([^\s"'\\,;]{4,512})/gi, (all, head, scheme, v) => (v === "[key]" ? all : `${head}${scheme ? scheme + " " : ""}[key]`))
    // cmd's set "NAME=value": the quotes hold the whole assignment.
    .replace(/(\bset\s{1,4}")([A-Z0-9_]*(?:KEY|TOKEN|SECRET|PASSWORD|PASSWD|PASSPHRASE|CREDENTIALS?)[A-Z0-9_]*=)([^"\n]{1,512})"/gi, (all, a, b, v) => (v === "[key]" ? all : `${a}${b}[key]"`))
    .replace(ENV_PAIR, pairReplacer((v) => v.length >= 8 && !/^\d+$/.test(v)))
    .replace(NAMED_PAIR, pairReplacer((v) => v.length >= 8 && LITERAL.test(v)))
    .replace(CLI_PAIR, (all, name, sp, ...g) => pairReplacer((v) => v.length >= 6 && LITERAL.test(v))(all, name, sp, ...g));
}
