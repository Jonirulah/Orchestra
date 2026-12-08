// Privacy filters of the Second Opinion addon: what is stripped from anything that goes to a provider (transcript,
// files, diffs, tool outputs, questions) and which identifiers are safe to turn into a path.
// Pure helpers (no MCP, no providers) so the tests can import them directly, like threads.mjs and live.mjs.

/**
 * A session id that may become a file name (`<id>.jsonl`): letters, digits, "_" and "-" only. No dots, slashes,
 * backslashes or colons, so it can never leave the folder it is joined to ("..", "a/b", "C:x").
 */
export const SESSION_ID_RE = /^[A-Za-z0-9][A-Za-z0-9_-]{7,99}$/;
export const validSessionId = (id) => typeof id === "string" && SESSION_ID_RE.test(id);

// File names that usually hold keys ("clave" is Spanish for key: file names in Spanish projects). Shared by the folder
// tree, the read-only tools, the attached files and the blind delta, so that the exclusions are the same everywhere.
export const SECRET = /(^|\/)(\.env[^/]*|[^/]*clave[^/]*|[^/]*secret[^/]*|[^/]*credential[^/]*|[^/]*\.(pem|key|pfx|p12)|id_rsa[^/]*|id_ed25519[^/]*|id_ecdsa[^/]*)$/i;
export const secretName = (p) => SECRET.test(String(p).replace(/\\/g, "/"));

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

export function scrub(t) {
  return scrubPem(String(t)
    .replace(/<system-reminder>[\s\S]*?<\/system-reminder>/g, ""))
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
