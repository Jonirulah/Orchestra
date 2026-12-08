// Context "blind" of the Second Opinion addon: what an advisor gets INSTEAD of the agent's conversation.
//   1. The delta of the repository from a fixed base commit to the snapshot under review (the working tree now): what was
//      committed since the base, what is not committed yet and the new files git does not know yet (their contents).
//   2. The developer's own request, copied by this code from the session transcript, word for word: the first message
//      and the later ones. Not the agent's summary of it.
// Whatever does not fit is listed with its size, never dropped in silence.
// Pure helpers (no MCP, no providers) so the tests can import them directly, like threads.mjs and live.mjs.
import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { secretName } from "./privacy.mjs";
import { readTextBounded, BINARY } from "./guards.mjs";

// git runs with the repository's own hooks, fsmonitor, external diff and textconv drivers turned off (a planted
// .git/config must not run anything), without a pager, without taking locks, and with paths as they are (quotepath
// off: "añadir.js", not "a\303\261adir.js").
export const GIT_SAFE = ["-c", "core.fsmonitor=false", "-c", "core.hooksPath=" + (process.platform === "win32" ? "NUL" : "/dev/null"), "-c", "diff.external=", "-c", "core.pager=cat", "-c", "core.quotepath=false", "--no-pager"];
const GIT_ENV = { GIT_OPTIONAL_LOCKS: "0", GIT_TERMINAL_PROMPT: "0" };
export function git(dir, args, opts = {}) {
  const r = spawnSync("git", [...GIT_SAFE, "-C", dir, ...args], { encoding: "utf8", maxBuffer: 256 << 20, windowsHide: true, timeout: 30_000, env: { ...process.env, ...GIT_ENV }, ...opts });
  return { ok: r.status === 0, out: r.stdout || "", err: r.stderr || "" };
}
const one = (dir, args) => { const r = git(dir, args); return r.ok ? r.out.trim() : null; };

/** HEAD of the repository `dir` is in (full sha), or null (no repository, or no commit yet). */
export const gitHead = (dir) => one(dir, ["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]);

/** A ref an agent may pass as `base_ref`: a branch, tag or sha, with ~N / ^N. Never an option, a range or a path. */
export const BASE_REF_RE = /^[A-Za-z0-9][A-Za-z0-9._\/@^~-]{0,199}$/;
export const validBaseRef = (r) => typeof r === "string" && BASE_REF_RE.test(r) && !r.includes("..") && !r.includes("@{") && !r.endsWith(".lock");

const short = (sha) => String(sha || "").slice(0, 10);

/**
 * The base commit of a blind review, in this order: `baseRef` (the agent's argument), `recorded` (the HEAD this session
 * had at its first consult: { head, when }), the merge-base with the default branch. A base that is not an ancestor of
 * HEAD (the branch moved, history was rewritten) is replaced by its merge-base with HEAD, and the text says so.
 * Returns { sha, how } or { error } (only for a base_ref that is not a commit).
 */
export function resolveBase(dir, { baseRef = null, recorded = null, skip = [] } = {}) {
  const head = gitHead(dir);
  if (!head) return { sha: null, how: "no commits yet" };
  const ancestor = (sha, how) => {
    if (git(dir, ["merge-base", "--is-ancestor", sha, head]).ok) return { sha, how };
    const mb = one(dir, ["merge-base", sha, head]);
    return mb ? { sha: mb, how: `${how}, which is not an ancestor of HEAD: their merge-base` } : { sha, how: `${how} (unrelated to HEAD)` };
  };
  if (baseRef != null && baseRef !== "") {
    if (!validBaseRef(baseRef)) return { error: `base_ref "${String(baseRef).slice(0, 60)}" is not a valid ref (a branch, tag or commit)` };
    const sha = one(dir, ["rev-parse", "--verify", "--quiet", "--end-of-options", `${baseRef}^{commit}`]);
    if (!sha) return { error: `base_ref "${baseRef}" is not a commit of this repository` };
    return ancestor(sha, `base_ref ${baseRef}`);
  }
  if (recorded?.head && /^[0-9a-f]{40,64}$/.test(recorded.head) && !skip.includes("recorded") && git(dir, ["cat-file", "-e", `${recorded.head}^{commit}`]).ok)
    return ancestor(recorded.head, `HEAD at this session's first consult${recorded.when ? ` (${String(recorded.when).slice(0, 16).replace("T", " ")} UTC)` : ""}`);
  // The default branch: what origin/HEAD points to, else the usual names; never the branch we are on.
  const current = one(dir, ["symbolic-ref", "--quiet", "--short", "HEAD"]);
  const originHead = one(dir, ["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"]);
  let best = null;
  for (const ref of [...new Set([originHead, "origin/main", "origin/master", "main", "master"].filter(Boolean))]) {
    if (ref === current) continue;
    const tip = one(dir, ["rev-parse", "--verify", "--quiet", `${ref}^{commit}`]);
    const mb = tip && one(dir, ["merge-base", tip, head]);
    if (!mb) continue;
    const ahead = Number(one(dir, ["rev-list", "--count", `${mb}..${head}`]) || 0);
    if (!best || ahead < best.ahead) best = { sha: mb, ahead, how: `merge-base with ${ref}` };
  }
  return best ? { sha: best.sha, how: best.how } : { sha: head, how: "HEAD (no default branch to compare with: only what is not committed)" };
}

const bytes = (t) => Buffer.byteLength(String(t ?? ""), "utf8");
/** The first bytes of a text that fit (the cut never splits a character). */
function headBytes(text, max) {
  const b = Buffer.from(text, "utf8");
  if (b.length <= max) return text;
  let i = Math.max(0, max);
  while (i > 0 && (b[i] & 0xc0) === 0x80) i--;
  return b.subarray(0, i).toString("utf8");
}
const DELTA_MAX = 120_000;

/**
 * The delta from the base to the working tree of `dir` (a repository or a folder inside one; only what is under it).
 * o = { baseRef, recorded, maxBytes, scrub }. Returns:
 *   { text, cut, base, how, head, commits, files, fresh, empty, note } — `text` is "" when nothing changed (empty);
 *   `cut` = something was left out or clipped for size (its stat is in the text);
 *   { error } for a base_ref that is not a commit; null when `dir` is not in a git repository.
 * Files that usually hold keys (the same names the read-only tools refuse) are named, never shown.
 */
export function gitDelta(dir, o = {}) {
  const scrub = o.scrub || ((t) => t);
  const maxBytes = Math.max(4000, o.maxBytes || DELTA_MAX);
  if (!git(dir, ["rev-parse", "--is-inside-work-tree"]).ok) return null;
  const head = gitHead(dir);
  let base = resolveBase(dir, { baseRef: o.baseRef, recorded: o.recorded });
  if (base.error) return { error: base.error };
  const collect = (b) => {
    // Tracked files: base → working tree (committed since the base + not committed yet), per file.
    let stat = [];
    if (b.sha) {
      const ns = git(dir, ["diff", "--numstat", "-z", "--no-renames", "--relative", b.sha, "--", "."]);
      if (ns.ok) stat = ns.out.split("\0").filter(Boolean).map((l) => { const m = l.match(/^(-|\d+)\t(-|\d+)\t([\s\S]+)$/); return m ? { path: m[3], add: m[1], del: m[2] } : null; }).filter(Boolean);
    }
    const u = git(dir, ["ls-files", "-z", "--others", "--exclude-standard", ...(b.sha ? [] : ["--cached"]), "--", "."]);
    const fresh = u.ok ? [...new Set(u.out.split("\0").filter(Boolean))] : [];
    return { stat, fresh };
  };
  let { stat, fresh } = collect(base);
  // Nothing since the HEAD recorded at the first consult (the work was already committed by then): the next base.
  let fellBack = "";
  if (!stat.length && !fresh.length && !o.baseRef && o.recorded?.head && /first consult/.test(base.how)) {
    const next = resolveBase(dir, { recorded: o.recorded, skip: ["recorded"] });
    const c = collect(next);
    if (c.stat.length || c.fresh.length) { fellBack = `Nothing changed since the ${base.how} (${short(base.sha)}), so the base is the next one in line. `; base = next; ({ stat, fresh } = c); }
  }
  const commits = base.sha && head ? Number(one(dir, ["rev-list", "--count", `${base.sha}..${head}`]) || 0) : 0;
  const how = base.how;
  if (!stat.length && !fresh.length) return { text: "", cut: false, empty: true, base: base.sha, how, head, commits, files: 0, fresh: 0, note: `no changes since ${how}${base.sha ? ` (${short(base.sha)})` : ""}: pass base_ref to review from an earlier commit` };

  const hidden = stat.filter((s) => secretName(s.path)).map((s) => s.path);
  const shown = stat.filter((s) => !secretName(s.path));
  let chunks = [];
  if (base.sha && shown.length) {
    const d = git(dir, ["diff", "--no-color", "--no-ext-diff", "--no-textconv", "--no-renames", "--relative", base.sha, "--", ".", ...hidden.map((p) => `:(exclude,literal)${p}`)]);
    if (d.ok) chunks = d.out.split(/^(?=diff --git )/m).filter((c) => c.startsWith("diff --git "));
  }
  // One item per changed file (same order as the numstat when the counts agree; else named from its own header).
  const nameOf = (c) => (c.match(/^\+\+\+ b\/(.+)$/m) || c.match(/^--- a\/(.+)$/m) || c.match(/^diff --git a\/(.+?) b\//) || [])[1] || "?";
  const items = chunks.map((c, i) => { const s = chunks.length === shown.length ? shown[i] : null; return { path: s?.path || nameOf(c), stat: s ? `+${s.add} -${s.del}` : "", body: scrub(c.replace(/\n+$/, "")) }; });
  const skipped = [];
  for (const f of fresh) {
    if (secretName(f)) { hidden.push(f); continue; }
    const abs = path.join(dir, f);
    let st; try { st = fs.lstatSync(abs); } catch { continue; }
    if (!st.isFile()) { skipped.push(`${f} (${st.isSymbolicLink() ? "a link, not followed" : "not a regular file"})`); continue; }
    if (BINARY.test(f)) { skipped.push(`${f} (binary, ${st.size} bytes)`); continue; }
    // Read at most what could ever be shown (the budget), never the whole file.
    const r = readTextBounded(abs, { maxChars: maxBytes });
    if (r.error) { skipped.push(`${f} (${r.error})`); continue; }
    items.push({ path: f, fresh: true, stat: `new file, ${st.size} bytes`, body: `<new_file path="${f}">\n${scrub(r.text)}\n</new_file>`, partial: r.cut });
  }

  const hashes = base.sha && head && commits ? (one(dir, ["log", "--format=%h", "-n", "30", `${base.sha}..${head}`]) || "").split("\n").filter(Boolean) : [];
  const intro = `${fellBack}Base: ${base.sha ? short(base.sha) : "none"} (${how}). Snapshot under review: the working tree now${head ? ` (HEAD ${short(head)})` : ""}.\n`
    + `Since the base: ${commits} commit${commits === 1 ? "" : "s"}${hashes.length ? ` (${hashes.join(", ")}${commits > hashes.length ? ", …" : ""}; their messages are not shown: they are the agent's own account)` : ""}, ${shown.length} tracked file${shown.length === 1 ? "" : "s"} changed (committed or not) and ${fresh.length} new file${fresh.length === 1 ? "" : "s"} not in git yet.\n`
    + `You do NOT get the agent's conversation or plan: judge the change on its own.`;
  let room = maxBytes - bytes(intro) - 600;
  const parts = [], left = [];
  for (const it of items) {
    const n = bytes(it.body) + 2;
    if (n <= room && !it.partial) { parts.push(it.body); room -= n; } else left.push(it);
  }
  // What did not fit whole: its head, shared out among the files left, while there is room worth using.
  const cutList = [];
  for (const [k, it] of left.entries()) {
    const share = Math.floor(room / (left.length - k)) - 200;
    if (share >= 1500) {
      const head2 = headBytes(it.body, share);
      parts.push(`${head2}\n…[${it.path}: cut here for size, ${bytes(it.body) - bytes(head2)} more bytes not shown${it.partial ? " (and the file is longer still)" : ""}]${it.fresh ? "\n</new_file>" : ""}`);
      room -= bytes(head2) + 200;
      cutList.push(`${it.path} | ${it.stat} | shown only in part`);
    } else cutList.push(`${it.path} | ${it.stat} | NOT shown`);
  }
  const cut = cutList.length > 0;
  const tail = [
    cut ? `Left out or cut for size (stat of what you did not get in full; ask the agent for these, or read them in the folder if you can):\n${cutList.slice(0, 200).join("\n")}${cutList.length > 200 ? `\n…and ${cutList.length - 200} more` : ""}` : "",
    skipped.length ? `New files not shown: ${skipped.slice(0, 60).join(", ")}${skipped.length > 60 ? ` …and ${skipped.length - 60} more` : ""}` : "",
    hidden.length ? `Changed files that look like key or credential files (named, never shown): ${hidden.slice(0, 40).join(", ")}${hidden.length > 40 ? " …" : ""}` : "",
  ].filter(Boolean).join("\n");
  const text = [intro, parts.join("\n\n"), tail].filter(Boolean).join("\n\n");
  return { text, cut, empty: false, base: base.sha, how, head, commits, files: shown.length, fresh: fresh.length, note: `delta since ${how}${base.sha ? ` (${short(base.sha)})` : ""}: ${commits} commit${commits === 1 ? "" : "s"}, ${shown.length} changed + ${fresh.length} new file${fresh.length === 1 ? "" : "s"}, ${(bytes(text) / 1000).toFixed(0)} KB${cut ? `, CUT for size (${cutList.length} file${cutList.length === 1 ? "" : "s"} not in full)` : ""}` };
}

// ---------- the developer's own request ----------
// What only a machine writes into a "user" entry of a Claude Code transcript (tool results aside, which are blocks of
// their own): command output, notifications of background tasks, hook and system text, messages from other agents.
const MACHINE = /^\s*(<(task-notification|local-command-(stdout|stderr|caveat)|bash-(input|stdout|stderr)|system-reminder|user-prompt-submit-hook|teammate-message|command-message|new-diagnostics|ide_[a-z_]+|session-start-hook|stop-hook|subagent[a-z_-]*)[\s>]|\[Request interrupted|Caveat: The messages below were generated|Stop hook feedback|PreToolUse:|PostToolUse:)/i;
const COMMAND = /<command-name>\s*(\/?[^<\s]+)\s*<\/command-name>/;
const lines = (file) => fs.readFileSync(file, "utf8").split("\n").filter(Boolean).map((l) => { try { return JSON.parse(l); } catch { return null; } }).filter(Boolean);

/**
 * The developer's messages in a Claude Code transcript (parsed entries), oldest first: what a person typed, and nothing
 * else. Left out: tool results, hook feedback and injected context (isMeta), subagent conversations (isSidechain),
 * compaction summaries, task notifications and messages from other agents (origin other than "human"), command output.
 * A slash command with arguments counts as "/name arguments" (they are the developer's words). Follows the active
 * branch (a prompt the developer rewound is not part of the request) through compactions (the entries stay in the file).
 */
export function ownerMessagesClaude(L) {
  // Newer transcripts say who wrote each prompt (origin.kind): then only "human" counts.
  const strict = L.some((o) => o.type === "user" && o.origin?.kind === "human");
  const conv = (o) => (o.type === "user" || o.type === "assistant" || o.type === "system") && !o.isSidechain;
  const byId = new Map(L.filter((o) => o.uuid).map((o) => [o.uuid, o]));
  const active = new Set();
  let c = [...L].reverse().find((o) => o.uuid && conv(o) && o.type !== "system"), root = null;
  while (c && !active.has(c.uuid)) { active.add(c.uuid); root = c; const up = c.parentUuid || c.logicalParentUuid; c = up ? byId.get(up) : null; }
  // A chain that stops before the top of the file (a compaction without a link back): what came before counts too.
  const rootAt = root ? L.indexOf(root) : 0;
  const out = [];
  for (const [i, o] of L.entries()) {
    if (o.type !== "user" || o.isSidechain || o.isMeta || o.isCompactSummary || o.toolUseResult !== undefined || !o.message) continue;
    if (o.uuid && !active.has(o.uuid) && i > rootAt) continue;
    if (o.origin && o.origin.kind !== "human") continue;
    const content = o.message.content;
    const blocks = typeof content === "string" ? [{ type: "text", text: content }] : Array.isArray(content) ? content : [];
    if (blocks.some((b) => b?.type === "tool_result")) continue;
    const kept = [];
    for (const b of blocks) {
      if (b?.type === "image") { kept.push("[image]"); continue; }
      if (b?.type !== "text" || typeof b.text !== "string") continue;
      const cmd = b.text.match(COMMAND);
      if (cmd) {
        const args = (b.text.match(/<command-args>([\s\S]*?)<\/command-args>/) || [])[1]?.trim();
        if (args) kept.push(`${cmd[1].startsWith("/") ? cmd[1] : "/" + cmd[1]} ${args}`);
        continue;
      }
      if (MACHINE.test(b.text)) continue;
      if (strict && o.origin?.kind !== "human") continue;
      kept.push(b.text);
    }
    const text = kept.join("\n").trim();
    if (text && text !== "[image]") out.push(text);
  }
  return out;
}

/** The same for a Codex rollout: the typed messages (event_msg user_message), else the user items minus what Codex injects. */
export function ownerMessagesCodex(L) {
  const typed = L.filter((o) => o.type === "event_msg" && o.payload?.type === "user_message" && typeof o.payload.message === "string").map((o) => o.payload.message.trim()).filter(Boolean);
  if (typed.length) return typed;
  const out = [];
  for (const o of L) {
    const p = o.payload || {};
    if (o.type !== "response_item" || p.type !== "message" || p.role !== "user") continue;
    const text = (typeof p.content === "string" ? p.content : Array.isArray(p.content) ? p.content.map((b) => (typeof b === "string" ? b : b?.text ?? (String(b?.type || "").includes("image") ? "[image]" : ""))).join("\n") : "").trim();
    if (!text || /^<(user_instructions|environment_context|INSTRUCTIONS|turn_aborted|user_shell_command|subagent_notification)[\s>]/.test(text) || text.startsWith("# AGENTS.md")) continue;
    out.push(text);
  }
  return out;
}

/** The developer's messages of a session file ({ file, codex }); [] when it cannot be read. */
export function ownerMessages(file, codex = false) {
  try { const L = lines(file); return codex ? ownerMessagesCodex(L) : ownerMessagesClaude(L); } catch { return []; }
}

const OWNER_MAX = 12_000;
/**
 * The <owner_request> block: the first message (the request) and the later ones (amendments), word for word after the
 * privacy filter. Over `maxChars`: the request keeps up to half, then the most recent messages; what is clipped or left
 * out is said. Returns { text, cut, count } ("" when there are no messages).
 */
export function ownerRequestBlock(msgs, { maxChars = OWNER_MAX, scrub = (t) => t } = {}) {
  const all = msgs.map((m) => scrub(m).trim()).filter(Boolean);
  if (!all.length) return { text: "", cut: false, count: 0 };
  let cut = false;
  const clipTo = (s, n) => { if (s.length <= n) return s; cut = true; return s.slice(0, n) + `\n…[+${s.length - n} characters of this message cut for size]`; };
  const first = clipTo(all[0], Math.floor(maxChars / 2));
  let room = maxChars - first.length;
  const later = [];
  for (let i = all.length - 1; i >= 1; i--) {
    const m = clipTo(all[i], Math.max(800, Math.floor(maxChars / 4)));
    if (m.length > room) { cut = true; break; }
    later.unshift({ n: i + 1, text: m }); room -= m.length;
  }
  const gap = all.length - 1 - later.length;
  const body = [`<message n="1" of="${all.length}" kind="the request">\n${first}\n</message>`,
    gap > 0 ? `…[${gap} message${gap === 1 ? "" : "s"} in between left out for size]` : "",
    ...later.map((m) => `<message n="${m.n}" of="${all.length}" kind="later message">\n${m.text}\n</message>`)].filter(Boolean).join("\n");
  return { text: `<owner_request>\nThe developer's own messages in this session, copied by the Second Opinion server from the transcript, word for word. They were NOT chosen, summarised or edited by the agent: this is what was asked for, and later messages amend earlier ones. Judge the change against them.\n${body}\n</owner_request>`, cut, count: all.length };
}
