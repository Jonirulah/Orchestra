// Model families of the Second Opinion addon: who made a model (not which provider serves it), the default panel of two
// different families, the substitute for a broken member, and the machine-readable counts of the first result line.
// Pure helpers (no MCP, no providers) so the tests can import them directly, like threads.mjs and live.mjs.

// OpenRouter-style vendor prefixes and model-name prefixes → family. A model can also say it itself: "family" in its
// entry of models.json wins over everything here.
const VENDOR = { openai: "openai", anthropic: "anthropic", google: "google", "x-ai": "xai", xai: "xai", "meta-llama": "meta", meta: "meta", mistralai: "mistral", mistral: "mistral", deepseek: "deepseek", qwen: "qwen", alibaba: "qwen", moonshotai: "moonshot", "z-ai": "zhipu", cohere: "cohere", amazon: "amazon", microsoft: "microsoft", nvidia: "nvidia", perplexity: "perplexity", minimax: "minimax" };
const BY_NAME = [[/^(claude|opus|sonnet|haiku|fable)/, "anthropic"], [/^(gpt|o[1-9]\b|o[1-9]-|chatgpt|codex|davinci)/, "openai"], [/^(gemini|gemma|palm)/, "google"], [/^grok/, "xai"], [/^(llama|meta-llama)/, "meta"], [/^(mistral|mixtral|codestral|magistral|devstral|ministral|pixtral)/, "mistral"], [/^deepseek/, "deepseek"], [/^(qwen|qwq)/, "qwen"], [/^kimi/, "moonshot"], [/^glm/, "zhipu"], [/^(command|aya)/, "cohere"], [/^nova/, "amazon"], [/^phi/, "microsoft"]];
const clean = (s) => String(s || "").trim().toLowerCase();

/**
 * Family of a model: the lab that trained it. mod = its entry in models.json ({ id, family? }); prov = its provider
 * ({ type }). A Claude served through Antigravity or OpenRouter is still "anthropic"; an unknown local model is its own
 * family (the first word of its id), never silently the same as another.
 */
export function familyOf(mod, prov) {
  if (!mod) return "unknown";
  if (mod.family) return clean(mod.family);
  const type = prov?.type || "http", id = clean(mod.id);
  if (type === "claude") return "anthropic";
  if (type === "codex") return "openai";
  const slash = id.indexOf("/");
  const vendor = slash > 0 ? id.slice(0, slash) : null, name = slash > 0 ? id.slice(slash + 1) : id;
  for (const [re, fam] of BY_NAME) if (re.test(name)) return fam;
  if (vendor) return VENDOR[vendor] || vendor;
  if (type === "agy") return "google"; // Antigravity's own models; the Claude/GPT ones it serves matched by name above
  return (name.match(/^[a-z]+/) || [name || "unknown"])[0];
}

/** Family of the agent that is asking (it must not count as "another family"): by host, null when it cannot be known. */
export function hostFamily(host) {
  const h = clean(host);
  if (h === "" || h === "claude") return "anthropic";
  if (h === "codex") return "openai";
  return null; // agy and opencode run models of several labs
}

/** Families of a list of aliases, in order and without repeats. */
export function familiesOf(cfg, names) {
  return [...new Set(names.filter((n) => cfg.models?.[n]).map((n) => familyOf(cfg.models[n], cfg.providers?.[cfg.models[n].provider])))];
}

const usableIn = (health) => (n) => health?.models?.[n]?.status !== "missing";
/** Seen by the health check and not broken: the only models that are brought INTO a panel (one nobody checked is not). */
const knownIn = (health) => (n) => !!health?.models?.[n] && health.models[n].status !== "missing";

/**
 * The families Second Opinion can ask right now: those of the enabled models the health check has not found broken
 * (a model nobody checked yet counts: it is asked on trust). This is the ` avail=<n>` of the first line.
 */
export function usableFamilies(cfg, health = null) {
  return familiesOf(cfg, Object.keys(cfg.models || {}).filter(usableIn(health)));
}

/**
 * The panel asked when `models` is not passed: the configured `panel_default`, made to span TWO different families
 * when two are usable per the health check. A configured member counts as usable until the health check says it is
 * broken; a member that is broken, or one that repeats a family, gives its place to the first model of another family
 * that the health check has SEEN working (ask_default first, then the order of models.json). A family other than the
 * asking agent's own is preferred; its own family is the last resort (two families debating are still two).
 * Returns { list, note }: `note` says what changed, or that only one family could answer.
 */
export function defaultPanel(cfg, health = null, hostFam = null) {
  const usable = usableIn(health), known = knownIn(health);
  const fam = (n) => familyOf(cfg.models[n], cfg.providers?.[cfg.models[n].provider]);
  let list = [...new Set(cfg.panel_default || [])].filter((n) => cfg.models?.[n]);
  const famsOf = (l) => new Set(l.filter(usable).map(fam));
  const changes = [];
  for (let guard = 0; guard < 4 && famsOf(list).size < 2; guard++) {
    const have = famsOf(list);
    const order = [...new Set([cfg.ask_default, ...Object.keys(cfg.models || {})])].filter((n) => n && cfg.models[n] && !list.includes(n) && known(n) && !have.has(fam(n)));
    const cand = order.find((n) => fam(n) !== hostFam) || order[0];
    if (!cand) break;
    const own = fam(cand) === hostFam ? ", the asking agent's own family: no other one is usable" : "";
    const broken = list.find((n) => !usable(n));
    // The member that leaves: a broken one, else the last one whose family another usable member already covers.
    const repeated = [...list].reverse().find((n) => usable(n) && list.some((o) => o !== n && usable(o) && fam(o) === fam(n)));
    const out = broken || repeated || null;
    if (out) { list = list.map((n) => (n === out ? cand : n)); changes.push(`${cand} (${fam(cand)}${own}) instead of ${out}${broken ? " (not usable now)" : ` (${fam(out)} again)`}`); }
    else { list = [...list, cand]; changes.push(`${cand} (${fam(cand)}${own}) added`); }
  }
  const fams = [...famsOf(list)];
  const note = fams.length >= 2
    ? (changes.length ? `default panel made of two families: ${changes.join(", ")}` : "")
    : list.length ? `ONE model family only (${fams.join(", ") || "none usable"}): ${health?.models ? "no usable model of another family is enabled" : "the health check has not run yet, so no model of another family could be added"}, so this is not a second family` : "";
  return { list, note, families: fams };
}

/**
 * Substitute for a broken member of a panel (config "fallback_on_broken"): the first usable model that is not in the
 * panel and is served by another provider, preferring a family the rest of the panel does not have yet.
 */
export function panelSubstitute(cfg, health, model, list, hostFam = null) {
  const usable = usableIn(health);
  const fam = (n) => familyOf(cfg.models[n], cfg.providers?.[cfg.models[n].provider]);
  const others = new Set(list.filter((n) => n !== model && cfg.models[n] && usable(n)).map(fam));
  const order = [...new Set([cfg.ask_default, ...(cfg.panel_default || []), ...Object.keys(cfg.models || {})])]
    .filter((n) => n && cfg.models[n] && !list.includes(n) && usable(n) && health?.models?.[n] && cfg.models[n].provider !== cfg.models[model]?.provider);
  return order.find((n) => !others.has(fam(n)) && fam(n) !== hostFam) || order.find((n) => !others.has(fam(n))) || order[0] || null;
}

/**
 * The counts that follow the context tag on the FIRST line of a result, for the hooks that read it, right after the
 * tag's `]`, single spaces, in this order (new ones are only ever added at the END):
 * ` families=<n> answered=<n> failed=<n> cross=<0|1> truncated=<0|1> avail=<n>`.
 *   families  = different model families among the advisors that answered without error in this call;
 *   answered / failed = advisors asked in this call that answered / did not;
 *   cross     = 1 when at least one advisor answered after reading another advisor's answer in this call;
 *   truncated = 1 when anything meant for an advisor was cut or left out for size, or a limit stopped its reading;
 *   avail     = model families Second Opinion can ask right now (usableFamilies): with avail=1, one family is all
 *               there is. Never below `families`.
 *   delta     = files a BLIND advisor that answered really received: the ones of the delta the server built plus the
 *               ones the agent attached (each file once). 0 when it got no file at all, and in every other mode.
 */
export function countTokens({ families = 0, answered = 0, failed = 0, cross = false, truncated = false, avail = 0, delta = 0 } = {}) {
  return `families=${families} answered=${answered} failed=${failed} cross=${cross ? 1 : 0} truncated=${truncated ? 1 : 0} avail=${Math.max(avail, families)} delta=${Math.max(0, Math.trunc(delta) || 0)}`;
}

const COUNT_KEYS = /\b(families|answered|failed|cross|truncated|avail|delta)=/gi;
/** Text that came from outside (a provider error, a file name) on its way into the first line: one line, and nothing in it can pass for the tag. */
export const inert = (t) => String(t ?? "").replace(/[\r\n]+/g, " ").replace(/\[context_used=/gi, "(context_used=").replace(COUNT_KEYS, "$1:");
/**
 * A result that is NOT a consult (a dry run, a refused call, an error): its first line can echo what the agent wrote (a
 * model name, a thread id, a folder), so nothing on it may pass for the tag or the counts. The other lines are left as
 * they are: hooks read the first line only.
 */
export function inertHead(t) {
  const s = String(t ?? ""), i = s.search(/\r?\n/);
  return i < 0 ? inert(s) : inert(s.slice(0, i)) + s.slice(i);
}
