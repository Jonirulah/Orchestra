// Depth of a consult in the Second Opinion addon: what changes when the agent asks at its highest effort (xhigh / max).
// At that depth an advisor is not told to be brief, may read and search more, and gets the real effort level its
// provider takes. Every limit still has a hard ceiling in code (a runaway advisor must not cost without bound), and
// whatever a limit stops is declared in the answer's header.
// Pure helpers (no MCP, no providers) so the tests can import them directly, like threads.mjs and live.mjs.

export const EFFORTS = ["low", "medium", "high", "xhigh", "max"];
export const isDeep = (effort) => effort === "xhigh" || effort === "max";

/** The ceilings no setting can pass. */
export const CEILING = Object.freeze({ rounds: 200, bytes: 8_000_000, cost: 20, searchCalls: 400, timeout_s: 3600, deltaBytes: 600_000, ownerChars: 60_000 });
const NORMAL = Object.freeze({ rounds: 20, bytes: 400_000, cost: 0.5, searchCalls: 40, timeout_s: 600, deltaBytes: 120_000, ownerChars: 12_000 });
const DEEP = Object.freeze({ rounds: 60, bytes: 1_200_000, cost: 2, searchCalls: 120, timeout_s: 1200, deltaBytes: 300_000, ownerChars: 30_000 });
const num = (v) => (typeof v === "number" && Number.isFinite(v) && v >= 0 ? v : null);

/**
 * Limits of one consult. Normal: what models.json says (http_tool_rounds, http_tool_bytes, http_cost_cap, timeout_s,
 * blind_delta_bytes) or the defaults. Deep: the deep_* keys (deep_tool_rounds, deep_tool_bytes, deep_cost_cap,
 * deep_search_calls, deep_timeout_s, deep_delta_bytes) or the deep defaults, never under the normal ones. Each value is
 * clamped to CEILING; `clamped` names the ones that were (so a setting above the ceiling is not a silent surprise).
 */
export function limitsFor(cfg = {}, deep = false) {
  const n = {
    rounds: num(cfg.http_tool_rounds) ?? NORMAL.rounds, bytes: num(cfg.http_tool_bytes) ?? NORMAL.bytes, cost: num(cfg.http_cost_cap) ?? NORMAL.cost,
    searchCalls: NORMAL.searchCalls, timeout_s: num(cfg.timeout_s) || NORMAL.timeout_s, deltaBytes: num(cfg.blind_delta_bytes) ?? NORMAL.deltaBytes, ownerChars: NORMAL.ownerChars,
  };
  const d = !deep ? n : {
    rounds: Math.max(n.rounds, num(cfg.deep_tool_rounds) ?? DEEP.rounds), bytes: Math.max(n.bytes, num(cfg.deep_tool_bytes) ?? DEEP.bytes),
    cost: Math.max(n.cost, num(cfg.deep_cost_cap) ?? DEEP.cost), searchCalls: Math.max(n.searchCalls, num(cfg.deep_search_calls) ?? DEEP.searchCalls),
    timeout_s: Math.max(n.timeout_s, num(cfg.deep_timeout_s) ?? DEEP.timeout_s), deltaBytes: Math.max(n.deltaBytes, num(cfg.deep_delta_bytes) ?? DEEP.deltaBytes), ownerChars: DEEP.ownerChars,
  };
  const out = { deep: !!deep, clamped: [] };
  for (const k of Object.keys(CEILING)) { out[k] = Math.min(d[k], CEILING[k]); if (d[k] > CEILING[k]) out.clamped.push(k); }
  return out;
}

// The line of the advisor's instructions about length. At depth there is no cap: the developer asked for everything.
export const LENGTH_BRIEF = "- Answer in the language of the question, in fewer than ~500 words unless the question asks for more.";
export const LENGTH_DEEP = "- Answer in the language of the question. There is NO length limit: this consult runs at maximum depth, so be as thorough as the problem needs (every defect you find, each with its evidence) and do not shorten the analysis to save words.";
/** The instructions with the length line that fits the depth. */
export const systemAt = (system, deep) => (deep ? String(system).replace(LENGTH_BRIEF, LENGTH_DEEP) : system);
/** "(~30 reads at most)" in normal consults; at depth, the room there really is. */
export const budgetHint = (what, deep, n = 30) => (deep ? `(as many ${what} as the problem needs)` : `(~${n} ${what} at most)`);
/** One line for a follow-up at depth: the conversation it continues may have been told to be brief. */
export const DEEP_FOLLOW_UP = "This turn runs at maximum depth: there is no length limit, be as thorough as the problem needs.";

/**
 * The effort to send to an OpenAI-style API. `top` = the highest level that API takes ("max_effort" of the provider in
 * models.json; "xhigh" by default: neither OpenAI nor OpenRouter has a "max"). Returns { send, note }: `note` is not
 * empty when what is sent is not what was asked.
 */
export function httpEffort(effort, prov = {}) {
  if (!effort) return { send: null, note: "" };
  const top = EFFORTS.includes(prov.max_effort) ? prov.max_effort : "xhigh";
  const i = EFFORTS.indexOf(effort), t = EFFORTS.indexOf(top);
  if (i < 0 || i <= t) return { send: effort, note: "" };
  return { send: top, note: `effort ${effort} sent as ${top}, the highest level this API takes` };
}
/** An HTTP error that is the API refusing the effort level (then: one retry at "high", declared in the header). */
export const effortRejected = (message) => /^HTTP 4(00|04|22)\b/.test(String(message)) && /reasoning|effort/i.test(String(message));

const ver = (s) => (String(s || "").match(/(\d+)\.(\d+)\.(\d+)/) || []).slice(1).map(Number);
/** Compares two "a.b.c" versions: <0, 0, >0 (NaN when one is not a version). */
export function cmpVersion(a, b) {
  const x = ver(a), y = ver(b);
  if (x.length < 3 || y.length < 3) return NaN;
  for (let i = 0; i < 3; i++) if (x[i] !== y[i]) return x[i] - y[i];
  return 0;
}
// Codex CLI: model_reasoning_effort takes "max" from this version on (before it, "xhigh" was the top).
export const CODEX_MAX_FROM = "0.174.0";
/**
 * The model_reasoning_effort for `codex exec`. version = "0.174.0" (from `codex --version`) or null when unknown;
 * help = text of `codex exec --help` when known (a version that lists the levels is believed over the number).
 */
export function codexEffort(effort, version = null, help = "") {
  if (!effort) return { send: null, note: "" };
  if (effort !== "max") return { send: effort, note: "" };
  const listed = /\bxhigh\b[^\n]{0,40}\bmax\b|\bmax\b[^\n]{0,40}\bxhigh\b/.test(help);
  const c = cmpVersion(version, CODEX_MAX_FROM);
  if (listed || c >= 0) return { send: "max", note: "" };
  return { send: "xhigh", note: Number.isNaN(c) ? "effort max sent as xhigh (the Codex version could not be read, and older ones do not take max)" : `effort max sent as xhigh (Codex ${ver(version).join(".")} does not take max; ${CODEX_MAX_FROM} or later does)` };
}

/** The effort a model id already carries ("gemini-4-neon-xhigh" → "xhigh"), or null. */
export const idEffort = (id) => (String(id || "").toLowerCase().match(/[-_:@](low|medium|high|xhigh|max)$/) || [])[1] || null;
/** Whether a CLI's --help text lists a flag (as a flag, not inside a word). */
export const helpHasFlag = (help, flag) => new RegExp(`(^|[\\s,\\[|])${flag.replace(/[-]/g, "\\-")}(?=[\\s,=\\]|<]|$)`, "m").test(String(help || ""));
/**
 * The effort for an Antigravity (agy) consult: { flag, note }. `flag` = the level to pass with --effort, or null.
 * A model id that names its level keeps it (the flag is not passed on top); a CLI without the flag cannot take one.
 */
export function agyEffort(effort, modelId, help = "") {
  if (!effort) return { flag: null, note: "" };
  const own = idEffort(modelId);
  if (own) return { flag: null, note: own === effort ? "" : `effort ${own} set by the model id (${effort} was asked)` };
  if (!helpHasFlag(help, "--effort")) return { flag: null, note: `effort ${effort} not passed: this agy version has no --effort flag` };
  return { flag: effort, note: "" };
}
