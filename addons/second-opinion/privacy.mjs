// Privacy filters of the Second Opinion addon: what is stripped from anything that goes to a provider (transcript,
// files, diffs, tool outputs, questions) and which identifiers are safe to turn into a path.
// Pure helpers (no MCP, no providers) so the tests can import them directly, like threads.mjs and live.mjs.
import fs from "node:fs";
import os from "node:os";

/**
 * A session id that may become a file name (`<id>.jsonl`): letters, digits, "_" and "-" only. No dots, slashes,
 * backslashes or colons, so it can never leave the folder it is joined to ("..", "a/b", "C:x").
 */
export const SESSION_ID_RE = /^[A-Za-z0-9][A-Za-z0-9_-]{7,99}$/;
export const validSessionId = (id) => typeof id === "string" && SESSION_ID_RE.test(id);

// File names that usually hold keys ("clave" is Spanish for key: file names in Spanish projects). Shared by the folder
// tree, the read-only tools, the attached files and the blind delta, so that the exclusions are the same everywhere.
export const SECRET = /(^|\/)(\.env[^/]*|[^/]*clave[^/]*|[^/]*secret[^/]*|[^/]*credential[^/]*|[^/]*\.(pem|key|pfx|p12|p8|ppk|jks|keystore|kdbx)|id_(rsa|dsa|ecdsa|ed25519|xmss)[^/]*|[._]netrc|\.pgpass|\.git-credentials|\.htpasswd)$/i;
export const secretName = (p) => SECRET.test(String(p).replace(/\\/g, "/"));

// New files nobody has committed yet (a blind delta sends their CONTENTS): a wider list. Besides SECRET: local
// overrides (*.local.json), the files tools keep their tokens in, the variable and state files of deploy tools, an SSH
// key under any name (id_<x> without an extension) and whatever is named after a token, a password or an API key and
// is not source code (token.txt, passwords.csv, api_key: yes; token.rs, passwords.md: no, those are there to be read).
const SOURCE_EXT = /\.(c|h|cc|cpp|cxx|hpp|cs|go|rs|py|pyi|rb|php|java|kt|kts|swift|m|mm|js|mjs|cjs|jsx|ts|mts|cts|tsx|svelte|vue|astro|gd|gdshader|lua|sh|bash|zsh|fish|ps1|psm1|bat|cmd|sql|html?|css|scss|sass|less|md|mdx|rst|adoc|tex|proto|graphql|gql|dart|scala|clj|cljs|ex|exs|erl|hs|ml|mli|fs|fsx|r|jl|zig|nim|v|sv|vhd|vhdl|cmake|gradle|tf|pl|pm|tcl|el|lisp|scm|rkt|asm|s|wgsl|glsl|hlsl|shader)$/i;
const RISKY_NEW = /(^|\/)([^/]*\.local\.(json|ya?ml|toml|ini)|\.npmrc|\.pypirc|\.dockercfg|kubeconfig[^/]*|[^/]*\.(tfvars|tfstate)(\.[^/]*)?|id_[^/.]+)$/i;
const NAMED_AFTER_A_SECRET = /(^|\/)[^/]*(token|passwor[dt]|passwd|passphrase|api[_-]?key|private[_-]?key|access[_-]?key)[^/]*$/i;
/** Whether a new, uncommitted file is one whose contents are never sent (see above). */
export const riskyNewName = (p) => {
  const f = String(p).replace(/\\/g, "/");
  return SECRET.test(f) || RISKY_NEW.test(f) || (NAMED_AFTER_A_SECRET.test(f) && !SOURCE_EXT.test(f));
};

// ---------- the person: the home folder and the account folders ----------
const rx = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const SEP = "[\\\\/]+"; // one or more of either slash: "\\" (a backslash as JSON writes it) counts like "\" and "/"
const ACCOUNT_KINDS = "claude|codex|antigravity|opencode|gemini";
const ACCOUNT_DIR = new RegExp(`^\\.(${ACCOUNT_KINDS})-(.+)$`, "i");
// Where a folder name ends: not inside a longer name; a dot that only ends a sentence is not part of it.
const NAME_END = "(?![A-Za-z0-9_~-]|\\.[A-Za-z0-9])";

/**
 * Builds the filter of what names the person on this machine, for text that goes to a provider:
 *  - the home folder, in every spelling a tool writes it (C:\Users\x, C:/Users/x, "C:\\Users\\x" inside JSON,
 *    /c/Users/x, /mnt/c/Users/x; any case on Windows) → "~";
 *  - the same folder as Claude Code spells it in the name of a project folder (C--Users-x) → "[home]";
 *  - the account folders of the agents (.claude-<name>, .codex-<name>, .antigravity-<name>, .opencode-<name>,
 *    .gemini-<name>): the ones that exist (`accounts`, their names) → ".claude-[account-1]"… wherever they are
 *    written; any other one right under the home → ".claude-[account]".
 * The default folders (.claude, .codex) name nobody and stay; so does a ".claude-plugin" that is not under the home.
 * NOT covered: the user name on its own, outside a path.
 */
export function identityScrubber({ home = "", accounts = [] } = {}) {
  const steps = [];
  // 1. The account folders that exist, numbered per kind, the longest name first (".claude-work-2" before ".claude-work").
  const kinds = new Map();
  for (const a of [...new Set(accounts.map(String))].sort()) {
    const k = (a.match(ACCOUNT_DIR) || [])[1]?.toLowerCase();
    if (k) kinds.set(k, [...(kinds.get(k) || []), a]);
  }
  const known = [...kinds].flatMap(([k, list]) => list.map((name, i) => ({ name, k, to: `.${k}-[account-${i + 1}]` }))).sort((x, y) => y.name.length - x.name.length);
  for (const a of known) steps.push([new RegExp(`(?<![A-Za-z0-9_])${rx(a.name)}(?![A-Za-z0-9_-])`, "gi"), a.to]);
  // 2. The home folder.
  const h = String(home || "").replace(/[\\/]+$/, "");
  const win = h.match(/^([A-Za-z]):[\\/]+(.+)$/);
  let encoded = "";
  if (win) {
    const tail = win[2].split(/[\\/]+/).filter(Boolean).map(rx).join(SEP);
    if (tail) {
      steps.push([new RegExp(`(?:\\b${win[1]}:|(?<![A-Za-z0-9_.~-])(?:/mnt|/cygdrive)?/${win[1]}(?=[\\\\/]))${SEP}${tail}${NAME_END}`, "gi"), "~"]);
      encoded = h.replace(/[^A-Za-z0-9]/g, "-");
    }
  } else if (h.startsWith("/")) {
    const segs = h.split("/").filter(Boolean);
    // "/root" or "/app" is nobody's name, and a word a path may hold for other reasons: only a home two levels deep.
    if (segs.length >= 2) {
      steps.push([new RegExp(`(?<![A-Za-z0-9_.~-])/${segs.map(rx).join("/+")}${NAME_END}`, "g"), "~"]);
      encoded = h.replace(/[^A-Za-z0-9]/g, "-");
    }
  }
  if (encoded) {
    steps.push([new RegExp(`(?<![A-Za-z0-9])${rx(encoded)}(?![A-Za-z0-9])`, "gi"), "[home]"]);
    for (const a of known) steps.push([new RegExp(`\\[home\\]-${rx(a.name.replace(/[^A-Za-z0-9]/g, "-"))}(?![A-Za-z0-9])`, "gi"), `[home]--${a.k}-[account-${a.to.match(/\d+/)[0]}]`]);
  }
  // 3. Any other account folder right under the home, however the home is written.
  steps.push([new RegExp(`((?:~|\\$HOME|\\$\\{HOME\\}|%USERPROFILE%|\\$env:USERPROFILE)${SEP}\\.(?:${ACCOUNT_KINDS})-)[A-Za-z0-9_@+-]+(?:\\.[A-Za-z0-9_@+-]+)*`, "gi"), "$1[account]"]);
  return (t) => { let s = String(t); for (const [re, to] of steps) s = s.replace(re, to); return s; };
}

let own = null;
/** The filter for this machine: its home folder and the account folders found in it (their names only, listed once). */
function ownIdentity() {
  if (own) return own;
  let home = ""; try { home = os.homedir(); } catch {}
  let accounts = [];
  try { accounts = fs.readdirSync(home).filter((n) => ACCOUNT_DIR.test(n)); } catch {}
  for (const v of [process.env.CLAUDE_CONFIG_DIR, process.env.CODEX_HOME]) {
    const b = String(v || "").replace(/[\\/]+$/, "").split(/[\\/]/).pop();
    if (b && ACCOUNT_DIR.test(b)) accounts.push(b);
  }
  return (own = identityScrubber({ home, accounts }));
}
/** A path as an advisor was shown it ("~\proj\a.js") back to the real one. Anything else comes back as it is. */
export const expandHome = (p, home = os.homedir()) => (typeof p === "string" && /^~(?=$|[\\/])/.test(p) ? home + p.slice(1) : p);

// PEM blocks that are public by nature stay (a certificate in a diff is not a secret); every other block goes whole.
const PEM_PUBLIC = /^(CERTIFICATE|TRUSTED CERTIFICATE|CERTIFICATE REQUEST|NEW CERTIFICATE REQUEST|X509 CRL|PUBLIC KEY|RSA PUBLIC KEY|EC PUBLIC KEY|PGP PUBLIC KEY BLOCK|PGP SIGNATURE|SSH2 PUBLIC KEY)$/;
const PEM_BEGIN = "-----BEGIN ", PEM_END = "-----END ";
/**
 * Replaces PEM blocks (-----BEGIN X PRIVATE KEY----- … -----END …-----) with "[key]". One forward pass with indexOf
 * (no regex over the body): a text full of BEGIN lines without an END cannot make it quadratic. A block cut short
 * (no END line: a clipped tool output) loses everything up to the first line that is not base64 or a PEM header.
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
        const nl = t.indexOf("\n", stop);
        const line = t.slice(stop, nl < 0 ? t.length : nl);
        if (line.length > 200 || !/^\s*([A-Za-z0-9+\/=]*|[A-Za-z-]{1,30}: .{0,120})\s*$/.test(line)) break;
        if (nl < 0) { stop = t.length; break; }
        stop = nl + 1;
      }
    }
    out += t.slice(from, i) + "[key]";
    from = stop;
    i = t.indexOf(PEM_BEGIN, stop);
  }
  return out + t.slice(from);
}

// name = value pairs. Two rules, both bounded so that a long run without spaces stays linear (see the e-mail rule):
//  - ENV style (UPPER_CASE names with KEY/TOKEN/SECRET/PASSWORD/PASSWD), also as a JSON key ("API_KEY": "…");
//  - any case, for names that say what they hold (password, secret, token, apiKey, api_key, access-key, privateKey,
//    credential…), also JSON-quoted. A quoted value goes whole; an unquoted one only when it looks like a literal
//    (it has a digit or a symbol): `password = user_password` or `token = crypto.randomBytes(32)` is code under
//    review, not a secret, and stays readable.
const ENV_PAIR = /\b([A-Z0-9_]*(?:KEY|TOKEN|SECRET|PASSWORD|PASSWD)[A-Z0-9_]*)(["']?\s*[=:]\s*)["']?[^\s"']{8,}/g;
const NAMED_PAIR = /\b([A-Za-z0-9_.-]{0,40}?(?:password|passwd|passphrase|secret|token|api[_-]?key|access[_-]?key|private[_-]?key|auth[_-]?key|signing[_-]?key|credentials?)[A-Za-z0-9_-]{0,40})(["']?\s*[=:]\s*)(?:(["'])([^"'\n]{8,})\3|([^\s"'`,;(){}\[\]<>]{8,}))/gi;
const LITERAL = /\d|[!@#$%^&*+\/=~]/;
// .netrc: "machine <host> login <user> password <value>", on one line or several: there is no "=" for the pair rules
// to find. Bounded like the rest; a value that does not look like a literal stays ("login the password must…").
const NETRC = /\b((?:machine|login)\s{1,8}\S{1,256}\s{1,8}(?:login\s{1,8}\S{1,256}\s{1,8})?password\s{1,8})(\S{1,256})/gi;

export function scrub(t) {
  return scrubPem(ownIdentity()(String(t))
    .replace(/<system-reminder>[\s\S]*?<\/system-reminder>/g, ""))
    .replace(NETRC, (all, head, v) => (v !== "[key]" && LITERAL.test(v) ? `${head}[key]` : all))
    // Bounded (RFC 5321: local part ≤ 64, domain ≤ 253): an unbounded [..]+@ is quadratic on a long run without spaces
    // (measured: 60k characters 3.2 s, 180k ~30 s, which hung the consult; bounded 13 ms).
    .replace(/([a-z][a-z0-9+.-]{1,20}:\/\/[^\s:\/@]{1,64}):[^\s@\/]{3,128}@/gi, "$1:[key]@") // scheme://user:password@host
    .replace(/[A-Za-z0-9._%+-]{1,64}@[A-Za-z0-9.-]{1,253}\.[A-Za-z]{2,24}/g, "[email]")
    .replace(/\b(sk|rk|pk)[-_][A-Za-z0-9_-]{16,}/g, "[key]")
    .replace(/\b(gh[pousr]_|github_pat_|xox[abprs]-|AIza|glpat-|AKIA|ASIA)[A-Za-z0-9_-]{16,}/g, "[key]")
    .replace(/\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}/g, "[key]") // JWT
    .replace(/\b(Bearer|Basic)\s+[A-Za-z0-9._~+\/=-]{12,}/gi, "$1 [key]")
    .replace(ENV_PAIR, "$1$2[key]")
    .replace(NAMED_PAIR, (all, name, sep, q, quoted, bare) => {
      if (quoted != null) return quoted === "[key]" ? all : `${name}${sep}${q}[key]${q}`;
      return bare === "[key]" || !LITERAL.test(bare) ? all : `${name}${sep}[key]`;
    });
}
