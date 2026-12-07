// Live event files of the Second Opinion addon: while a model is being consulted, the server appends what it is doing
// (what was sent, tool steps, thinking notices, the answer as it arrives, account rotation, errors, the end) to
// <data>/live/<claude session id | pid-N>/<callMs>-<alias>.jsonl, one JSON object per line. Orchestra reads those files
// (second_opinion_live.rs) to show the consult in a read-only drawer. Everything here is best-effort: a write that fails
// is dropped and never changes what the tool returns. Kept in its own module so the tests can import the pure parts.
import fs from "node:fs";
import path from "node:path";

/** Claude Code session ids are UUIDs; without one, the calling process: pid-<ppid>. Anything else is not a folder name. */
export const LIVE_KEY_RE = /^(?:[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|pid-\d{1,10})$/;
/** Files older than this are deleted when the server starts. */
export const LIVE_MAX_AGE_MS = 24 * 3600 * 1000;
const TEXT_MAX = 400; // step texts
const QUESTION_MAX = 2000;
const ANSWER_MAX = 200_000;

const clip = (s, n) => { s = String(s ?? ""); return s.length > n ? s.slice(0, n) + "…" : s; };
const oneLine = (s) => String(s ?? "").replace(/\s+/g, " ").trim();

/** Folder of the live files of one calling session, or null if the key is not a valid folder name. */
export function liveDir(dataDir, key) {
  return typeof key === "string" && LIVE_KEY_RE.test(key) ? path.join(dataDir, "live", key) : null;
}

/** Path of the live file of one model in one call (`callMs` is shared by every model of an ask_panel call). */
export function liveFile(dataDir, key, callMs, alias) {
  const dir = liveDir(dataDir, key);
  // Same rule Orchestra checks when it reads the folder (so_live.rs): [A-Za-z0-9_.-], starting with a letter, digit or _.
  const safe = String(alias || "model").replace(/[^A-Za-z0-9_.-]/g, "_").replace(/^[.-]/, "_").slice(0, 60);
  return dir && Number.isSafeInteger(callMs) && callMs > 0 ? path.join(dir, `${callMs}-${safe}.jsonl`) : null;
}

export const NO_LIVE = Object.freeze({ file: null, ev() {} });

/** Appends events to `file` (one line each, written at once). Every string value goes through `scrub`. */
export function liveWriter(file, scrub = (s) => s) {
  if (!file) return NO_LIVE;
  try { fs.mkdirSync(path.dirname(file), { recursive: true }); } catch { return NO_LIVE; }
  const clean = (v) => (typeof v === "string" ? scrub(v) : Array.isArray(v) ? v.map(clean) : v && typeof v === "object" ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, clean(x)])) : v);
  return {
    file,
    ev(type, data = {}) {
      try { fs.appendFileSync(file, JSON.stringify({ t: Date.now(), type, ...clean(data) }) + "\n"); } catch {}
    },
  };
}

/** Deletes live files older than `maxAgeMs` (and the folders left empty). Returns how many files went. */
export function cleanLive(dataDir, maxAgeMs = LIVE_MAX_AGE_MS, now = Date.now()) {
  const root = path.join(dataDir, "live");
  let n = 0;
  let dirs = [];
  try { dirs = fs.readdirSync(root, { withFileTypes: true }); } catch { return 0; }
  for (const d of dirs) {
    if (!d.isDirectory()) continue;
    const dir = path.join(root, d.name);
    let files = [];
    try { files = fs.readdirSync(dir); } catch { continue; }
    let left = files.length;
    for (const f of files) {
      const p = path.join(dir, f);
      try { if (now - fs.statSync(p).mtimeMs > maxAgeMs) { fs.rmSync(p, { force: true }); n++; left--; } } catch {}
    }
    if (left === 0) { try { fs.rmdirSync(dir); } catch {} }
  }
  return n;
}

/** First part of the agent's question for the `start` event (scrub BEFORE clipping, so a cut never splits an e-mail). */
export const questionExcerpt = (q) => clip(q, QUESTION_MAX);
export const answerText = (t) => clip(t, ANSWER_MAX);

// ---------- tool steps → one short line ----------

function shortPath(p, folder) {
  const s = String(p || "").replace(/\\/g, "/");
  if (folder) {
    const f = String(folder).replace(/\\/g, "/").replace(/\/+$/, "");
    if (s.toLowerCase().startsWith(f.toLowerCase() + "/")) return s.slice(f.length + 1);
  }
  return s;
}

/** "read_file src/main.rs", "grep 'fn main' (*.rs)", "glob **\/*.json"… for the tool of a step. */
export function toolSummary(name, params = {}, folder = null) {
  const p = params && typeof params === "object" ? params : {};
  const str = (...ks) => { for (const k of ks) if (typeof p[k] === "string" && p[k]) return p[k]; return ""; };
  let out;
  switch (name) {
    case "read_file": case "view_file": case "Read":
      out = `read ${shortPath(str("Path", "AbsolutePath", "file_path", "path"), folder)}`; break;
    case "list_dir": case "LS":
      out = `list ${shortPath(str("DirectoryPath", "Path", "path"), folder) || "."}`; break;
    case "grep_search": case "Grep":
      out = `grep '${str("Query", "pattern")}'${str("SearchPath", "path") ? ` in ${shortPath(str("SearchPath", "path"), folder)}` : ""}${str("glob", "Includes") ? ` (${str("glob", "Includes")})` : ""}`; break;
    case "find_by_name": case "Glob":
      out = `find ${str("Pattern", "pattern")}`; break;
    case "call_mcp_tool": {
      const a = p.Arguments && typeof p.Arguments === "object" ? p.Arguments : {};
      const tool = String(p.ToolName || "?");
      out = tool === "grep" ? `grep '${a.pattern ?? ""}'${a.path ? ` in ${shortPath(a.path, folder)}` : ""}${a.glob ? ` (${a.glob})` : ""}`
        : tool === "glob" ? `glob ${a.pattern ?? ""}` : `${tool} ${oneLine(JSON.stringify(a))}`;
      break;
    }
    default: {
      const first = Object.values(p).find((v) => typeof v === "string");
      out = `${name}${first ? " " + shortPath(first, folder) : ""}`;
    }
  }
  return clip(oneLine(out), TEXT_MAX);
}

// ---------- answer text arrives in pieces ----------

/** Buffers streamed text and hands out only whole words (so that the scrub of an e-mail or a key never sees half of it). */
function textBuffer(emit) {
  let buf = "", part = null;
  const flush = (all) => {
    if (!buf) return;
    let cut = all ? buf.length : Math.max(buf.lastIndexOf(" "), buf.lastIndexOf("\n"), buf.lastIndexOf("\t")) + 1;
    if (!all && cut < 1) return;
    const piece = buf.slice(0, cut);
    buf = buf.slice(cut);
    emit("answer", { text: piece, part });
  };
  return {
    add(p, text) {
      if (part !== null && p !== part) flush(true);
      part = p;
      buf += text;
      flush(false);
      if (buf.length > 4000) flush(true); // one huge word: no boundary to wait for
    },
    end() { flush(true); },
  };
}

// ---------- agy (Antigravity CLI) stream-json ----------
// Real shapes (agy 1.5.x, captured 2026-12-07): {"event":"step_update","step_update":{step_index, state: ACTIVE|DONE,
// step_type: user_input|agent_response|tool, tool_name, tool_info:{parameters, output}, text_delta, usage:{thinking_tokens}}},
// then {"event":"result",...}. agy does not expose the thinking text, only how many tokens it took.

/** Parser of agy's stdout lines; `emit(type, data)` gets step/answer events. */
export function agyLive(emit, folder = null) {
  const text = textBuffer(emit);
  const seenTools = new Set();
  const textSteps = new Set();
  return {
    line(l) {
      if (!l || l[0] !== "{") return;
      let j; try { j = JSON.parse(l); } catch { return; }
      if (j.event !== "step_update") return;
      const s = j.step_update || {};
      if (s.step_type === "tool") {
        const key = `${s.step_index}`;
        if (seenTools.has(key)) return;
        seenTools.add(key);
        text.end();
        emit("step", { kind: "tool", text: toolSummary(s.tool_name || s.tool_info?.name || "?", s.tool_info?.parameters, folder) });
      } else if (s.step_type === "agent_response") {
        if (typeof s.text_delta === "string" && s.text_delta) { textSteps.add(s.step_index); text.add(s.step_index, s.text_delta); }
        if (s.state === "DONE") {
          text.end();
          const th = s.usage?.thinking_tokens;
          if (!textSteps.has(s.step_index) && th > 0) emit("step", { kind: "thinking", tokens: th });
        }
      }
    },
    end() { text.end(); },
  };
}

// ---------- Claude Code (claude -p --output-format stream-json --verbose) ----------
// {"type":"assistant","message":{"id","content":[{type:"text",text}|{type:"tool_use",name,input}|{type:"thinking",thinking}]}}

export function claudeLive(emit, folder = null) {
  let n = 0;
  return {
    line(l) {
      if (!l || l[0] !== "{") return;
      let j; try { j = JSON.parse(l); } catch { return; }
      if (j.type !== "assistant" || !Array.isArray(j.message?.content)) return;
      n++;
      for (const b of j.message.content) {
        if (b?.type === "tool_use") emit("step", { kind: "tool", text: toolSummary(b.name, b.input, folder) });
        else if (b?.type === "thinking" && typeof b.thinking === "string" && b.thinking.trim()) emit("step", { kind: "thinking", text: clip(oneLine(b.thinking), TEXT_MAX) });
        else if (b?.type === "text" && typeof b.text === "string" && b.text) emit("answer", { text: b.text, part: n });
      }
    },
    end() {},
  };
}

/** Splits a stream into whole lines and hands each one to `onLine`. */
export function lineSplitter(onLine) {
  let pending = "";
  return {
    push(d) {
      const lines = (pending + d).split("\n");
      pending = lines.pop();
      for (const l of lines) onLine(l.replace(/\r$/, ""));
    },
    end() { if (pending) onLine(pending.replace(/\r$/, "")); pending = ""; },
  };
}
