// Threads of the Second Opinion addon: every consult (ask: one model; ask_panel: several) can be continued later with
// `follow_up: "<thread id>"`. Only the new question and files are sent; each model keeps its own conversation:
//   agy    → { conv, account }: agy's conversation_id, resumed with --conversation in the SAME account (it lives there).
//   http   → { messages }: the whole chat history (text only), sent again on every turn (these APIs keep no state).
//   claude, codex → { history: [{ q, a }] }: the earlier questions and answers, sent again as text (their CLIs run with no
//            session saved, so there is nothing to resume; see server.mjs).
// Stored as <data>/threads/<id>.json (inside the data folder, which forbiddenFolder never lets a model read):
//   { id, created, updated, key, topic, folder, members: { <alias>: { provider, state, turns, last, folder, account } } }
// `key` = the calling session (same key as the live files) so `threads` can list the ones of this session.
// Pure helpers (no MCP, no providers) so the tests can import them directly, like live.mjs.
import fs from "node:fs";
import path from "node:path";
import crypto from "node:crypto";

export const THREAD_DAYS = 14;
/** Thread ids: lower-case letters, digits and "-" (no dots or slashes: never a path). */
export const THREAD_ID_RE = /^[a-z0-9][a-z0-9-]{2,40}$/;

export const threadsDir = (dataDir) => path.join(dataDir, "threads");

/** New id: a readable prefix (model alias or "panel") + 6 random hex characters. */
export function newThreadId(prefix) {
  const p = String(prefix || "t").toLowerCase().replace(/[^a-z0-9-]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 24) || "t";
  return `${p}-${crypto.randomBytes(3).toString("hex")}`;
}

export function readThread(dir, id) {
  if (typeof id !== "string" || !THREAD_ID_RE.test(id)) throw new Error(`"${String(id).slice(0, 60)}" is not a valid thread id`);
  let h;
  try { h = JSON.parse(fs.readFileSync(path.join(dir, id + ".json"), "utf8")); }
  catch { throw new Error(`there is no thread "${id}" (threads expire after ${THREAD_DAYS} days). List them with the threads tool or start a new consult.`); }
  if (!h || typeof h !== "object" || !h.members || typeof h.members !== "object") throw new Error(`thread "${id}" is damaged: start a new consult`);
  return h;
}

/** Atomic write (temporary file + rename): another process never reads half a file. */
export function saveThread(dir, h) {
  if (!THREAD_ID_RE.test(h?.id || "")) throw new Error("invalid thread id");
  fs.mkdirSync(dir, { recursive: true });
  h.updated = new Date().toISOString();
  const f = path.join(dir, h.id + ".json"), tmp = `${f}.${process.pid}.${crypto.randomBytes(3).toString("hex")}.tmp`;
  fs.writeFileSync(tmp, JSON.stringify(h));
  try { fs.renameSync(tmp, f); } catch (e) { try { fs.rmSync(tmp, { force: true }); } catch {} throw e; }
}

/** Deletes threads not touched for `days` (and temporary files left by a crash after a day). Returns how many went. */
export function cleanThreads(dir, days = THREAD_DAYS, now = Date.now()) {
  let names; try { names = fs.readdirSync(dir); } catch { return 0; }
  let n = 0;
  for (const f of names) {
    const p = path.join(dir, f);
    try {
      const age = now - fs.statSync(p).mtimeMs;
      if ((f.endsWith(".json") && age > days * 864e5) || (f.endsWith(".tmp") && age > 864e5)) { fs.rmSync(p, { force: true }); n++; }
    } catch {}
  }
  return n;
}

export function listThreads(dir) {
  let names; try { names = fs.readdirSync(dir); } catch { return []; }
  return names.filter((f) => f.endsWith(".json") && THREAD_ID_RE.test(f.slice(0, -5)))
    .map((f) => { try { return JSON.parse(fs.readFileSync(path.join(dir, f), "utf8")); } catch { return null; } })
    .filter((h) => h && h.members && typeof h.members === "object")
    .sort((a, b) => String(b.updated || b.created || "").localeCompare(String(a.updated || a.created || "")));
}

/**
 * Creates the thread of a first consult. `results` = [{ name, provider, ok, state, text, folder, account }]: only the
 * members that answered with a state to continue go in. Returns the id, or null if none can be continued (every model
 * failed) or it could not be saved.
 */
export function createThread(dir, { prefix, key, topic, folder, results }) {
  const members = {};
  for (const r of results) {
    if (!r.ok || !r.state) continue;
    members[r.name] = { provider: r.provider, state: r.state, turns: 1, last: r.text, folder: r.folder || null, account: r.account ?? null };
  }
  if (!Object.keys(members).length) return null;
  const h = { id: newThreadId(prefix), created: new Date().toISOString(), key: key || null, topic: String(topic || "").replace(/\s+/g, " ").trim().slice(0, 160), folder: folder || null, members };
  saveThread(dir, h);
  return h.id;
}

/**
 * After a follow-up: adds one turn to each member that answered. Read again first (another call may have touched the
 * thread meanwhile). `done` = [{ name, text, state, folder }]. Nothing is written if `done` is empty (cancelled call or
 * every model failed: the agent never saw those answers, so the history stays as it saw it).
 */
export function recordTurns(dir, id, done, fallback = null) {
  if (!done.length) return null;
  let h;
  try { h = readThread(dir, id); } catch (e) { if (!fallback) throw e; h = fallback; }
  for (const d of done) {
    const m = h.members[d.name] || (fallback?.members?.[d.name] ? (h.members[d.name] = { ...fallback.members[d.name] }) : null);
    if (!m) continue;
    m.turns = (m.turns || 1) + 1;
    m.last = d.text;
    if (d.state) m.state = d.state;
    if (d.folder !== undefined) m.folder = d.folder;
  }
  saveThread(dir, h);
  return h;
}

/** Follow-ups running in this process: two at once to the same model of the same thread would start from the same state. */
export function inFlightGuard() {
  const busy = new Set();
  return {
    /** Claims (thread, model) for each name; returns the names already busy (and claims nothing) or [] if claimed. */
    claim(id, names) {
      const taken = names.filter((n) => busy.has(`${id}:${n}`));
      if (taken.length) return taken;
      names.forEach((n) => busy.add(`${id}:${n}`));
      return [];
    },
    release(id, names) { names.forEach((n) => busy.delete(`${id}:${n}`)); },
    size: () => busy.size,
  };
}

/** Members of the thread to resume: `names` (deduplicated) or all of them. Returns { list, missing }. */
export function pickMembers(h, names) {
  const list = names?.length ? [...new Set(names)] : Object.keys(h.members);
  return { list, missing: list.filter((n) => !h.members[n]) };
}

export const CROSS_INTRO = "Other advisors answered the same consult. Say where you disagree and why, what they missed, and whether anything of theirs changes your verdict. Judge their points on evidence, not on who said them.";

/**
 * Message of one follow-up turn for one member. `parts` (already built by the server, so this stays pure):
 *   newFolder: text that explains a folder it can read from now on (instructions + tree), or null;
 *   noFolder: true if it could read a folder before and cannot now;
 *   files: <files> body or ""; images: <attached_images> body or "";
 *   scrub: privacy filter applied to the question and to the other advisors' answers.
 */
export function followUpMessage({ question, cross }, h, name, parts = {}) {
  const scrub = parts.scrub || ((t) => t);
  const m = h.members[name];
  let u = `<follow_up turn="${(m.turns || 1) + 1}">\nThe agent answers you in the same conversation.\n\n`;
  if (parts.newFolder) u += `<new_folder>\nFrom now on you can read another folder:\n${parts.newFolder}\n</new_folder>\n\n`;
  else if (parts.noFolder) u += `<folder_access>\nIn this turn you can no longer read the project folder: answer with what you already read.\n</folder_access>\n\n`;
  if (cross) {
    const others = Object.entries(h.members).filter(([n]) => n !== name);
    if (others.length) u += `<other_advisors>\n${CROSS_INTRO}\n` + others.map(([n, o]) => `<advisor name="${n}" turn="${o.turns || 1}">\n${scrub(o.last || "")}\n</advisor>`).join("\n") + `\n</other_advisors>\n\n`;
  }
  if (parts.role) u += parts.role;
  if (parts.sessionDelta != null) {
    u += parts.sessionDelta
      ? `<session_since_last_consult>\nWhat happened in the agent's session since its last consult with you:\n${parts.sessionDelta}\n</session_since_last_consult>\n\n`
      : `<session_since_last_consult>\nNothing new in the agent's session since its last consult with you.\n</session_since_last_consult>\n\n`;
  }
  if (parts.files) u += `<files>${parts.files}</files>\n\n`;
  if (parts.images) u += `<attached_images>\n${parts.images}\n</attached_images>\n\n`;
  return u + `<agent_question>\n${scrub(question)}\n</agent_question>\n</follow_up>`;
}

/** Earlier turns, re-sent as text to the providers that keep no conversation of their own (claude, codex). */
export function historyText(history = [], scrub = (t) => t) {
  if (!history.length) return "";
  return `<conversation_so_far>\nThis continues an earlier conversation with you (turn 1 also had the session transcript and files, not repeated here). Your earlier answers are below; stand by them unless the new evidence changes them.\n` +
    history.map((x, i) => `<turn n="${i + 1}">\n<agent_question>\n${scrub(x.q || "")}\n</agent_question>\n<your_answer>\n${x.a || ""}\n</your_answer>\n</turn>`).join("\n") +
    `\n</conversation_so_far>\n\n`;
}

/** Chat messages to keep in an http thread: text only (images, base64, are replaced by a note). */
export function textOnlyMessages(messages) {
  return messages.map((m) => (typeof m.content === "string" ? m : {
    ...m,
    content: (Array.isArray(m.content) ? m.content : []).map((p) => (p?.type === "text" ? p.text : p?.type === "image_url" ? "[an image was attached here]" : "")).filter(Boolean).join("\n"),
  }));
}

/** Short age: "5 min", "3 h", "2 d". */
export function age(iso, now = Date.now()) {
  const m = (now - Date.parse(iso)) / 60000;
  if (!Number.isFinite(m)) return "?";
  return m < 90 ? `${Math.max(0, Math.round(m))} min` : m < 2880 ? `${Math.round(m / 60)} h` : `${Math.round(m / 1440)} d`;
}

// agy's `usage` in the result is CUMULATIVE for the whole conversation (measured 2026-12-08, neon, 100 KB first message:
// input 32,383 / cache_read 0 → 35,028 / 30,326 → 37,363 / 61,248). A turn's own usage is the difference with the totals
// after the previous turn, kept in the thread (`tot`). cum = { input (uncached), cached, output }; prev = earlier `tot`.
export function turnUsage(cum, prev) {
  const tot = { input: cum.input || 0, cached: cum.cached || 0, output: cum.output || 0 };
  const p = prev || { input: 0, cached: 0, output: 0 };
  return { input: Math.max(0, tot.input - (p.input || 0)), cached: Math.max(0, tot.cached - (p.cached || 0)), output: Math.max(0, tot.output - (p.output || 0)), tot };
}

// ---------- session threads: one per calling session + model (or panel set) ----------
// Without follow_up, a consult continues the calling session's thread with those models (agy reads the earlier turns
// from its cache; a new conversation never does): the first one sends the transcript, later ones only what happened in
// the session since the previous consult. The thread keeps `session: { key, last }` (last = id of the newest transcript
// part already sent).

export const CONTEXT_MODES = ["continue", "fresh", "blind"];
export const ROLES = ["red_team", "oracle"];

/** Key of a session thread: the session + the sorted models (+ "panel" for ask_panel). */
export function sessionKey(sessionId, models, panel = false) {
  return `${sessionId}|${[...new Set(models)].sort().join(",")}${panel ? "|panel" : ""}`;
}

/** Newest thread that is the session thread of `key` (null if none). */
export function findSessionThread(dir, key, now = Date.now()) {
  if (!key) return null;
  const h = listThreads(dir).find((t) => t.session?.key === key) || null;
  const age = h ? now - Date.parse(h.updated || h.created || 0) : 0;
  return h && age < THREAD_DAYS * 86400e3 ? h : null;
}

/** Marks thread `id` as the session thread of `session.key` (from what was sent up to `session.last`). */
export function setSession(dir, id, session) {
  const h = readThread(dir, id);
  h.session = session;
  h.updated = new Date().toISOString();
  saveThread(dir, h);
}

/**
 * What happened in the session since the last consult. parts = [{ id, text }] (whole active transcript, in order);
 * last = id of the newest part already sent. { ok: false, reason } when that part is gone (compacted or rewound).
 * skip(part): parts left out (the consults of this same thread: the model already has its own answers).
 */
export function transcriptDelta(parts, last, skip = () => false) {
  if (!last) return { ok: false, reason: "no mark of what was sent before" };
  const i = parts.findIndex((p) => p.id === last);
  if (i < 0) return { ok: false, reason: "the session was compacted or rewound since the last consult" };
  const after = parts.slice(i + 1).filter((p) => !skip(p));
  return { ok: true, text: after.map((p) => p.text).join("\n\n"), count: after.length, last: parts.length ? parts[parts.length - 1].id : last };
}

/**
 * Context mode of a consult without follow_up. explicit (the agent's `context`) always wins; otherwise the caller's
 * effort decides: low/medium/high (or unknown) → continue; xhigh → continue unless the session thread already has
 * `freshAfter` turns or more; max → fresh, and on a panel one member blind. Returns { mode, why, blindOne }.
 */
export function pickMode({ explicit, effort, turns = 0, freshAfter = 6, panel = false }) {
  if (explicit && CONTEXT_MODES.includes(explicit)) return { mode: explicit, why: "chosen by the agent", blindOne: false };
  const e = String(effort || "").toLowerCase();
  if (e === "max") return { mode: "fresh", why: `effort max: an independent answer${panel ? ", one member blind" : ""}`, blindOne: panel };
  if (e === "xhigh" && turns >= freshAfter) return { mode: "fresh", why: `effort xhigh and the session thread already has ${turns} turns`, blindOne: false };
  return { mode: "continue", why: e ? `default for effort ${e}` : "default", blindOne: false };
}

/** Role prompt for an advisor (ask: role; ask_panel: roles). */
export function roleText(role) {
  if (role === "red_team") return `<your_role>\nRED TEAM. Your job is to break what the agent proposes: find the smallest concrete counter-example (an input, a sequence of events, a state, a configuration) that makes it fail, and say exactly how it fails. Ignore style. If you cannot break it, say what you tried.\n</your_role>\n\n`;
  if (role === "oracle") return `<your_role>\nORACLE. Before you look at the agent's code or solution, write down the invariants and edge cases a correct solution must satisfy (numbered). Only then check the solution against each one and say which hold, which break and which you cannot tell.\n</your_role>\n\n`;
  return "";
}
