// Threads of the Second Opinion addon: every consult (ask: one model; ask_panel: several) can be continued later with
// `follow_up: "<thread id>"`. Only the new question and files are sent; each model keeps its own conversation:
//   agy    → { conv, account }: agy's conversation_id, resumed with --conversation in the SAME account (it lives there).
//   http   → { messages }: the whole chat history (text only), sent again on every turn (these APIs keep no state).
//   claude, codex → { history: [{ q, a }] }: the earlier questions and answers, sent again as text (their CLIs run with no
//            session saved, so there is nothing to resume; see server.mjs).
// Stored as <data>/threads/<id>.json (inside the data folder, which forbiddenFolder never lets a model read):
//   { id, created, updated, key, topic, folder, base, members: { <alias>: { provider, backend, state, turns, last, folder, account } } }
// `key` = the calling session (same key as the live files) so `threads` can list the ones of this session.
// `backend` = { type, url, id }: where that member's conversation lives (a thread is refused if the alias now points
// elsewhere). `base` = { folder, head }: the repository's HEAD at that consult (the base of a later blind review).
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

/** Whether a thread was last used more than THREAD_DAYS ago (by its own dates; `mtimeMs` when it has none). */
export function expired(h, now = Date.now(), mtimeMs = NaN) {
  const t = Date.parse(h?.updated || h?.created || "");
  const when = Number.isFinite(t) ? t : mtimeMs;
  return Number.isFinite(when) && now - when > THREAD_DAYS * 864e5;
}

/**
 * Reads a thread. An expired one is refused HERE, on every read (the clean-up only runs when a server starts, so a
 * long-lived server would otherwise keep answering on threads that should be gone).
 */
export function readThread(dir, id, now = Date.now()) {
  if (typeof id !== "string" || !THREAD_ID_RE.test(id)) throw new Error(`"${String(id).slice(0, 60)}" is not a valid thread id`);
  const file = path.join(dir, id + ".json");
  let h;
  try { h = JSON.parse(fs.readFileSync(file, "utf8")); }
  catch { throw new Error(`there is no thread "${id}" (threads expire after ${THREAD_DAYS} days). List them with the threads tool or start a new consult.`); }
  if (!h || typeof h !== "object" || !h.members || typeof h.members !== "object") throw new Error(`thread "${id}" is damaged: start a new consult`);
  let mtime = NaN; try { mtime = fs.statSync(file).mtimeMs; } catch {}
  if (expired(h, now, mtime)) throw new Error(`thread "${id}" expired (not used for more than ${THREAD_DAYS} days): start a new consult`);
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
      if ((f.endsWith(".json") && age > days * 864e5) || ((f.endsWith(".tmp") || f.endsWith(".lock")) && age > 864e5)) { fs.rmSync(p, { force: true }); n++; }
    } catch {}
  }
  return n;
}

export function listThreads(dir, now = Date.now()) {
  let names; try { names = fs.readdirSync(dir); } catch { return []; }
  return names.filter((f) => f.endsWith(".json") && THREAD_ID_RE.test(f.slice(0, -5)))
    .map((f) => { try { return JSON.parse(fs.readFileSync(path.join(dir, f), "utf8")); } catch { return null; } })
    .filter((h) => h && h.members && typeof h.members === "object" && !expired(h, now))
    .sort((a, b) => String(b.updated || b.created || "").localeCompare(String(a.updated || a.created || "")));
}

// ---------- which backend a member's conversation belongs to ----------
// A member keeps its conversation for one backend: the provider type, the address (http) and the model id. If the alias
// is later pointed somewhere else in models.json, continuing the thread would send that conversation (the transcript of
// the session included, for http) to a provider that never had it. So the identity is stored and compared.
/** Comparable address of an http provider: scheme, host and path, without credentials, query or a trailing "/". */
export function backendUrl(base) {
  const s = String(base || "").trim();
  if (!s) return "";
  try { const u = new URL(s); return `${u.protocol}//${u.host}${u.pathname}`.replace(/\/+$/, "").toLowerCase(); }
  catch { return s.replace(/[?#].*$/, "").replace(/\/\/[^@/]*@/, "//").replace(/\/+$/, "").toLowerCase(); }
}
/** Identity of the backend that serves `mod` through `prov`: { type, url, id }. */
export function backendOf(type, prov, mod) {
  return { type: type || "http", url: (type || "http") === "http" ? backendUrl(prov?.base) : "", id: String(mod?.id || "") };
}
/**
 * Why the conversation stored for a member cannot go on with the backend the alias has NOW (null = it can).
 * A thread from before the identity was stored only has the provider type: that is compared as before.
 */
export function backendChanged(member, now) {
  const was = member?.backend;
  if (!was) return member?.provider && member.provider !== now.type ? `its provider changed (${member.provider} then, ${now.type} now)` : null;
  if (was.type !== now.type) return `its provider changed (${was.type} then, ${now.type} now)`;
  if ((was.url || "") !== (now.url || "")) return "its provider's address changed";
  if ((was.id || "") !== (now.id || "")) return `its model changed (${was.id || "default"} then, ${now.id || "default"} now)`;
  return null;
}

/**
 * Creates the thread of a first consult. `results` = [{ name, provider, backend, ok, state, text, folder, account,
 * turns }]: only the members that answered with a state to continue go in. `base` = { folder, head }: where the
 * repository was at this consult (the base of a later blind review). Returns the id, or null if none can be continued
 * (every model failed) or it could not be saved.
 */
export function createThread(dir, { prefix, key, topic, folder, results, base = null }) {
  const members = {};
  for (const r of results) {
    if (!r.ok || !r.state) continue;
    members[r.name] = { provider: r.provider, backend: r.backend ?? null, state: r.state, turns: r.turns || 1, last: r.text, folder: r.folder || null, account: r.account ?? null };
  }
  if (!Object.keys(members).length) return null;
  const h = { id: newThreadId(prefix), created: new Date().toISOString(), key: key || null, topic: String(topic || "").replace(/\s+/g, " ").trim().slice(0, 160), folder: folder || null, ...(base?.head ? { base } : {}), members };
  saveThread(dir, h);
  return h.id;
}

// ---------- two processes on the same thread ----------
// Several servers share one data folder (one per agent session). A lock file taken with "wx" (create or fail) is the
// only thing two processes cannot both do. A lock whose process is gone, or older than any consult can last, is stale.
const LOCK_STALE_MS = 2 * 3600e3;
const pidAlive = (pid) => { if (!Number.isInteger(pid) || pid <= 0) return false; try { process.kill(pid, 0); return true; } catch (e) { return e.code === "EPERM"; } };
const lockFile = (dir, id, what) => path.join(dir, `${id}.${crypto.createHash("sha1").update(String(what)).digest("hex").slice(0, 12)}.lock`);
function takeLock(file) {
  for (let attempt = 0; attempt < 2; attempt++) {
    try { fs.mkdirSync(path.dirname(file), { recursive: true }); const fd = fs.openSync(file, "wx"); try { fs.writeSync(fd, JSON.stringify({ pid: process.pid, t: Date.now() })); } finally { fs.closeSync(fd); } return true; }
    catch (e) {
      if (e.code !== "EEXIST") return true; // the folder cannot be written at all: saving will say so; do not block here
      let cur = null, ageMs = Infinity;
      try { cur = JSON.parse(fs.readFileSync(file, "utf8")); } catch {}
      try { ageMs = Date.now() - fs.statSync(file).mtimeMs; } catch { continue; } // released meanwhile: try again
      // Unreadable = being written right now (young) or junk (old).
      const stale = cur ? !pidAlive(cur.pid) || ageMs > LOCK_STALE_MS : ageMs > 10_000;
      if (!stale) return false;
      try { fs.rmSync(file, { force: true }); } catch { return false; }
    }
  }
  return false;
}
const dropLock = (file) => { try { fs.rmSync(file, { force: true }); } catch {} };
const pause = (ms) => { try { Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms); } catch {} };
/** Runs `fn` holding the short lock of a thread's file (read, change, save as one step for every process). */
export function withThreadLock(dir, id, fn) {
  const file = lockFile(dir, id, "\u0000file");
  let held = false;
  for (let i = 0; i < 150 && !(held = takeLock(file)); i++) pause(20); // up to ~3 s; a save takes milliseconds
  try { return fn(); } finally { if (held) dropLock(file); }
}

/**
 * After a follow-up: adds one turn to each member that answered. Read again first, under the thread's lock (another
 * call or another process may have touched the thread meanwhile). `done` = [{ name, text, state, folder, backend,
 * expect }]. `expect` = the member's turns when this call started: if the thread has moved on since (another process
 * answered the same member), that answer is NOT written over the newer one; it comes back in `h.conflicts`.
 * Nothing is written if `done` is empty (cancelled call or every model failed: the agent never saw those answers, so
 * the history stays as it saw it).
 */
export function recordTurns(dir, id, done, fallback = null) {
  if (!done.length) return null;
  return withThreadLock(dir, id, () => {
    let h;
    try { h = readThread(dir, id); } catch (e) { if (!fallback) throw e; h = fallback; }
    const conflicts = [];
    for (const d of done) {
      const m = h.members[d.name] || (fallback?.members?.[d.name] ? (h.members[d.name] = { ...fallback.members[d.name] }) : null);
      if (!m) continue;
      if (d.expect != null && (m.turns || 1) !== d.expect) { conflicts.push(d.name); continue; }
      m.turns = (m.turns || 1) + 1;
      m.last = d.text;
      if (d.state) m.state = d.state;
      if (d.folder !== undefined) m.folder = d.folder;
      if (d.backend) m.backend = d.backend;
    }
    if (conflicts.length < done.length) saveThread(dir, h);
    Object.defineProperty(h, "conflicts", { value: conflicts, enumerable: false });
    return h;
  });
}

/**
 * Follow-ups in flight: two at once to the same model of the same thread would start from the same state, and the
 * second to finish would erase the first one's turn. In this process a set is enough; with `dir` (the threads folder)
 * each claim also takes a lock file, so another server on the same data folder is refused too.
 */
export function inFlightGuard(dir = null) {
  const busy = new Set();
  return {
    /** Claims (thread, model) for each name; returns the names already busy (and claims nothing) or [] if claimed. */
    claim(id, names) {
      const taken = names.filter((n) => busy.has(`${id}:${n}`));
      if (taken.length) return taken;
      if (dir) {
        const got = [];
        for (const n of names) {
          if (takeLock(lockFile(dir, id, n))) { got.push(n); continue; }
          got.forEach((g) => dropLock(lockFile(dir, id, g)));
          return [n];
        }
      }
      names.forEach((n) => busy.add(`${id}:${n}`));
      return [];
    },
    release(id, names) { names.forEach((n) => { if (busy.delete(`${id}:${n}`) && dir) dropLock(lockFile(dir, id, n)); }); },
    size: () => busy.size,
  };
}

/** Members of the thread to resume: `names` (deduplicated) or all of them. Returns { list, missing }. */
export function pickMembers(h, names) {
  const list = names?.length ? [...new Set(names)] : Object.keys(h.members);
  return { list, missing: list.filter((n) => !h.members[n]) };
}

// ---------- crossing: each advisor reads the others' answers ----------
// Anonymous on purpose: an advisor that knows which model wrote an answer tends to defer to the name. They are
// "Advisor A", "Advisor B"… by their order in the thread (which never changes), so a label means the same advisor in
// every round. And the question never invites agreement: it asks what is wrong, what is missing and what evidence
// would change the reader's mind.
export const CROSS_INTRO = "Other advisors answered the same consult. Their answers are below without names, so judge each point on its evidence, not on who might have written it. For each answer say what is WRONG in it (quote the claim, then the evidence against it: a file and line, a counter-example, a measurement) and what it MISSED. Then say what you withdraw or change in your own answer because of theirs, and, where you still disagree, what evidence would change your mind. Do not repeat what you already said and do not spend words on what you agree with.";

/** Anonymous label of each member, by its order in the thread: { alias: "Advisor A" }. */
export function advisorLabels(h) {
  const names = Object.keys(h?.members || {});
  const letter = (i) => (i < 26 ? String.fromCharCode(65 + i) : `${String.fromCharCode(65 + Math.floor(i / 26) - 1)}${String.fromCharCode(65 + (i % 26))}`);
  return Object.fromEntries(names.map((n, i) => [n, `Advisor ${letter(i)}`]));
}

/** The question of crossing round `k` of `n` (ask_panel `rounds`). */
export function crossQuestion(k, n) {
  return `Crossing round ${k} of ${n}: read what the other advisors said (in <other_advisors>). What is wrong in each answer, with the evidence? What did each one miss? What do you now withdraw or change in your own answer, and what evidence would change your mind where you still disagree? End with your verdict in one line.`;
}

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
    const label = advisorLabels(h);
    if (others.length) u += `<other_advisors>\n${CROSS_INTRO}\nYou are ${label[name]}.\n` + others.map(([n, o]) => `<advisor label="${label[n]}" turn="${o.turns || 1}">\n${scrub(o.last || "")}\n</advisor>`).join("\n") + `\n</other_advisors>\n\n`;
  }
  if (parts.deep) u += `${parts.deep}\n\n`;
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
  return messages.map((m) => (!Array.isArray(m.content) ? m : {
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
  withThreadLock(dir, id, () => {
    const h = readThread(dir, id);
    h.session = session;
    saveThread(dir, h);
  });
}

/**
 * Where the repository was at this session's FIRST consult: the `base` ({ folder, head, when }) of the oldest thread of
 * `key` (the calling session) recorded for the repository `sameRepo(folder)` accepts. null when there is none.
 */
export function firstBase(dir, key, sameRepo = () => true, now = Date.now()) {
  if (!key) return null;
  const mine = listThreads(dir, now).filter((t) => t.key === key && t.base?.head && sameRepo(t.base.folder))
    .sort((a, b) => String(a.created || "").localeCompare(String(b.created || "")));
  return mine.length ? { ...mine[0].base, when: mine[0].created } : null;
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
  if (role === "oracle:1") return ORACLE_FIRST;
  if (role === "oracle:2") return ORACLE_SECOND;
  return "";
}

// The oracle works in TWO calls of the same conversation, so that its invariants cannot be bent to fit the solution:
// the first call carries the problem only (no transcript, no diff, no files, no folder), the second one the solution.
export const ORACLE_FIRST = `<your_role>\nORACLE, step 1 of 2. You get ONLY the problem statement below: no code, no diff, no conversation and no solution, and in this step you cannot read the project. Write down, numbered, the invariants and edge cases that ANY correct solution to this problem must satisfy (inputs, states, orderings, failure modes, limits), each one concrete enough to be checked. Do not guess how it was solved and do not ask for the code: in step 2 you get the solution and check it against this list.\n</your_role>\n\n`;
export const ORACLE_SECOND = `<your_role>\nORACLE, step 2 of 2. Now you get the solution (the context below). Check it against EACH invariant of your list from step 1, by its number: holds / breaks (say how: the concrete input or sequence of events) / cannot tell (say what you would need). Do not drop or reword an invariant because the solution fails it. After the list, add the invariants you only see now, marked NEW, and end with your verdict in one line.\n</your_role>\n\n`;
/** The oracle's first message: the developer's request (when the server could copy it) and the agent's question. Nothing else. */
export function oracleFirstMessage(question, ownerRequest = "", scrub = (t) => t) {
  return `${ORACLE_FIRST}${ownerRequest ? ownerRequest + "\n\n" : ""}<agent_question>\nThe agent's own statement of the problem (it may describe its solution: ignore that part in this step).\n${scrub(question)}\n</agent_question>`;
}
