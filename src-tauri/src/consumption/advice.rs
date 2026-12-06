//! Tips engine (C4). PURE: takes the facts of the period's files (or of one session) and returns
//! tips sorted by estimated saving. No I/O, no Tauri: tested with hand-built facts.
//!
//! Why in Rust and not in TS: the same list has to show up in the UI, in the Markdown report and in the
//! MCP tool `usage_report` (which lives in the backend). One engine, one number. The texts are in
//! English and Spanish right here (`Lang`), because the report and the MCP do not go through the UI's i18n.
//!
//! Units: `usd` at API price (to compare across models); `eq` = equivalent input tokens. The
//! denominator of ALL percentages is ONE: `Facts::total_usd()` (Σ of the cost of the period's files).
//! Every saving is an ESTIMATE and is labelled as such.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{price, BreakCause, Cat, CatAgg, Event, EventKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    Es,
}

impl Lang {
    pub fn parse(s: &str) -> Lang {
        if s.to_ascii_lowercase().starts_with("es") {
            Lang::Es
        } else {
            Lang::En
        }
    }
    pub fn pick<'a>(self, en: &'a str, es: &'a str) -> &'a str {
        match self {
            Lang::En => en,
            Lang::Es => es,
        }
    }
}

/// A large block (≥ 400 tokens) of a file, with its real cost.
#[derive(Debug, Clone, Default)]
pub struct FactBlock {
    pub cat: Cat,
    pub tool: Option<String>,
    pub detail: Option<String>,
    pub req: u32,
    pub chars: u64,
    pub t: u64,
    pub eq: f64,
    pub usd: f64,
    pub rereads: u32,
}

/// Facts of a file (main thread or subagent).
#[derive(Debug, Clone, Default)]
pub struct FileFacts {
    /// Transcript path (key; the report never shows it whole).
    pub session: String,
    pub project: String,
    /// None = main thread.
    pub agent: Option<String>,
    /// Model with the most requests.
    pub model: String,
    pub requests: u64,
    pub base: u64,
    pub max_context: u64,
    #[allow(dead_code)]
    pub first_ts: u64,
    pub last_ts: u64,
    pub eq: f64,
    pub usd: f64,
    pub cats: Vec<CatAgg>,
    pub blocks: Vec<FactBlock>,
    pub output: u64,
    pub thinking: u64,
    /// Cost of GENERATING (without later writes or rereads) the visible output and the thinking of the period's
    /// requests: (eq, usd). The "Output"/"Reasoning" item = this + what it costs to keep it in the context.
    pub gen_out: (f64, f64),
    pub gen_think: (f64, f64),
    /// Event and its extra cost in USD.
    pub events: Vec<(Event, f64)>,
    /// Visible parts of the base: (label, tokens ≈ characters/4).
    pub base_parts: Vec<(String, u64)>,
    /// Per request: (context, eq, usd).
    pub reqs: Vec<(u64, f64, f64)>,
    pub user_turns: Vec<u32>,
    pub perms: Vec<(String, u64)>,
}

impl FileFacts {
    pub fn cat(&self, c: Cat) -> CatAgg {
        self.cats.iter().find(|x| x.cat == c).cloned().unwrap_or(CatAgg { cat: c, ..Default::default() })
    }
    /// Tool calls (all tool categories, large and small).
    pub fn tool_calls(&self) -> u64 {
        self.cats.iter().filter(|c| matches!(c.cat, Cat::Read | Cat::Bash | Cat::Search | Cat::Mcp | Cat::OtherTool)).map(|c| c.count).sum()
    }
}

#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub files: Vec<FileFacts>,
    /// Bytes of the whole history on disk (all dates), if measured.
    pub history_bytes: Option<u64>,
    /// Facts of ONE session (the texts say "of the session").
    pub session: bool,
}

impl Facts {
    /// THE denominator of all percentages.
    pub fn total_usd(&self) -> f64 {
        self.files.iter().map(|f| f.usd).sum()
    }
    pub fn total_eq(&self) -> f64 {
        self.files.iter().map(|f| f.eq).sum()
    }
}

/// Thresholds (all adjustable; serde with defaults to accept partial objects).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Thresholds {
    /// 1. Bash output larger than this (tokens) unfiltered.
    pub bash_tokens: u64,
    /// What would remain after filtering (tokens).
    pub bash_keep: u64,
    /// 2. Read larger than this (bytes ≈ characters).
    pub read_bytes: u64,
    /// What reading just a range would cost (tokens).
    pub read_keep: u64,
    /// 2. Same file read at least this many times in the session.
    pub reread_times: u64,
    /// 3. Images in the main thread per session.
    pub images_main: u64,
    /// 4. Subagent resumed with more than this context.
    pub resume_context: u64,
    /// 4. Fork (or subagent) whose inherited base exceeds this.
    pub fork_context: u64,
    /// Context of a new subagent with the state (tokens).
    pub fresh_context: u64,
    /// 5. Mechanical subagent: at least this many tool calls…
    pub mech_tool_calls: u64,
    /// …and fewer than this many output tokens (no thinking) per request.
    pub mech_output_per_req: u64,
    /// 8. Session with a context larger than this.
    pub long_context: u64,
    /// 8. Or with more requests than this.
    pub long_requests: u64,
    /// 9. Thinking / visible output above this…
    pub thinking_ratio: f64,
    /// …with at least this many thinking tokens.
    pub thinking_min: u64,
    /// 6. Injected reminder/skill larger than this (tokens).
    pub skill_tokens: u64,
    /// 10. History on disk (GB).
    pub disk_gb: f64,
    /// Max cases per rule.
    pub per_rule: usize,
    /// C11 "after" for the fixed base and the skills: each trimmable part or whole skill ends up in an index of
    /// this size (tokens).
    pub index_keep: u64,
    /// C11 "after" for output and reasoning (ASSUMPTIONS, not measured; see `rule_gen`): reasoning removed with
    /// effort low (mechanical work) / medium (the rest), and visible output removed by asking for answers ≤ 20 lines.
    pub think_cut_low: f64,
    pub think_cut_medium: f64,
    pub out_cut: f64,
    /// C11 "after" for caches broken by prefix: fraction that can be avoided (ASSUMPTION: some prefix changes,
    /// e.g. an MCP that reconnects on its own, do not depend on whoever works).
    pub prefix_avoidable: f64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Thresholds {
            bash_tokens: 3000,
            bash_keep: 3000,
            read_bytes: 30_000,
            read_keep: 4000,
            reread_times: 3,
            images_main: 6,
            resume_context: 300_000,
            fork_context: 150_000,
            fresh_context: 40_000,
            mech_tool_calls: 25,
            mech_output_per_req: 150,
            long_context: 450_000,
            long_requests: 800,
            thinking_ratio: 3.0,
            thinking_min: 20_000,
            skill_tokens: 10_000,
            disk_gb: 10.0,
            per_rule: 3,
            index_keep: 2000,
            think_cut_low: 0.30,
            think_cut_medium: 0.15,
            out_cut: 0.20,
            prefix_avoidable: 0.5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    Info,
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Rule {
    BashOutput,
    BigRead,
    Reread,
    Images,
    Resume,
    Fork,
    MechModel,
    BaseFixed,
    SkillWhole,
    CacheExpired,
    CachePrefix,
    LongSession,
    /// No longer emitted (C9: it is inside `Output`, output + reasoning); kept for the saved ids.
    #[allow(dead_code)]
    Thinking,
    /// Long answers (visible output) in the agents that write the most.
    Output,
    Disk,
}

/// Evidence for a tip: where to look. `session` is the transcript path (the UI opens it; the report does not
/// show it); `label` is a description already shortened by whoever renders it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Evidence {
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub req: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub who: Option<String>,
    pub label: String,
    pub tokens: u64,
    pub rereads: u32,
    pub usd: f64,
    /// C10: label translatable in the UI (`consumption.adv.ev.<label_id>` with `lp`); `label` stays for the report.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub label_id: Option<String>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty", default)]
    pub lp: std::collections::BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Advice {
    /// Stable: rule + case (used for "I already know").
    pub id: String,
    pub rule: Rule,
    pub severity: Severity,
    pub title: String,
    pub why: String,
    pub action: String,
    pub evidence: Vec<Evidence>,
    /// Estimated saving.
    pub save_eq: f64,
    pub save_usd: f64,
    /// Over `Facts::total_usd()` (0..1).
    pub save_pct: f64,
    /// Screen card the tip comes from: `cat:<category>` (split by category) or
    /// `event:<expired|prefixChanged>` (events). None = no card of its own (compared with the total).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub card: Option<String>,
    /// Figures of that card, computed from the SAME facts of the period/session: cost USD and eq, and number of times or
    /// blocks. The saving never exceeds `card_usd`.
    #[serde(default)]
    pub card_usd: f64,
    #[serde(default)]
    pub card_eq: f64,
    #[serde(default)]
    pub card_n: u64,
    /// Named parameters of the figures the text quotes (to check them and translate them in the UI).
    #[serde(default)]
    pub nums: std::collections::BTreeMap<String, f64>,
    /// Origin or item the tip quotes (C9): key of `Origin::key` ("read|<project>|<path>", "bash|cargo
    /// test", "reminder|<skill>", "image|<session>"), "gen|<who>|<model>" (output and reasoning), the card
    /// ("cat:base", "event:expired") or "who|<type>". The saving never exceeds `origin_usd`/`origin_eq`, and neither does the sum of
    /// the savings of the tips with the same origin (the second one discounts what the first took).
    #[serde(default)]
    pub origin: String,
    /// What is shown of the origin (full path, normalized command, skill, "worker · Opus 5.5"…).
    #[serde(default)]
    pub origin_label: String,
    #[serde(default)]
    pub origin_usd: f64,
    #[serde(default)]
    pub origin_eq: f64,
    /// Count and tokens of the origin: = the "Most expensive blocks" row when the origin is a block.
    #[serde(default)]
    pub origin_n: u64,
    #[serde(default)]
    pub origin_t: u64,
    /// Total of the period/session (the "of Y" in "computed over X of Y").
    #[serde(default)]
    pub total_usd: f64,
    #[serde(default)]
    pub total_eq: f64,
    /// true = tip for one session (the texts say "of the session", not "of the period").
    #[serde(default)]
    pub session: bool,
    /// C10: the text by i18n key. The UI translates `consumption.adv.<text_id>.<title|why|action>` (with
    /// `<Variant>` if `params` has `titleV`/`whyV`/`actionV`) with `params`: names as they are, `…Tok` tokens,
    /// `…Pct` fraction, `…Dec` one decimal, number = integer, "@x" = fragment `consumption.adv.frag.x`. `title`, `why` and
    /// `action` stay in the requested language (report and fallback).
    #[serde(default)]
    pub text_id: String,
    #[serde(default)]
    pub params: std::collections::BTreeMap<String, Value>,
    /// C11: cost that WOULD REMAIN of the origin after applying the action (= origin − saving), with the assumption that models it:
    /// `consumption.adv.assume.<assume>` with `assume_p` (same conventions as `params`).
    #[serde(default)]
    pub after_usd: f64,
    #[serde(default)]
    pub after_eq: f64,
    #[serde(default)]
    pub assume: String,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub assume_p: std::collections::BTreeMap<String, Value>,
    /// C11: which parts of the cost the saving comes from (for the "total saving if you apply everything" without double counting). Not
    /// sent to the UI: the figure arrives ready-made in the report (`total_saving`).
    #[serde(skip)]
    pub cells: Vec<Cell>,
}

/// C11: one part of a tip's saving: file (index into `Facts::files`), item (`Cat` in camelCase or "*" =
/// all of the file's) and how much. `frac` = the action REDUCES that item by a fraction (it composes with others:
/// cheaper model, shorter session, cache…); otherwise the saving is from specific blocks of that item (blocks of
/// different origins do not overlap and are added up).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cell {
    pub file: usize,
    pub part: String,
    pub usd: f64,
    pub eq: f64,
    pub frac: bool,
}

/// C11: total saving if ALL the tips are applied, without counting the same cost twice: in each file and item,
/// block savings are added (they are different blocks) and fractional reductions are composed
/// (1 − Π(1 − fᵢ)) over what is left. Always ≤ Σ savings and ≤ total. Returns (usd, eq).
pub fn total_saving(facts: &Facts, advice: &[Advice]) -> (f64, f64) {
    let cat_name = |c: Cat| serde_json::to_value(c).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
    let mut out = (0.0, 0.0);
    for (fi, f) in facts.files.iter().enumerate() {
        let cells: Vec<&Cell> = advice.iter().flat_map(|a| a.cells.iter()).filter(|c| c.file == fi).collect();
        if cells.is_empty() {
            continue;
        }
        for k in &f.cats {
            let name = cat_name(k.cat);
            for (unit, cost) in [(0usize, k.usd), (1, k.eq)] {
                if cost <= 0.0 {
                    continue;
                }
                let v = |c: &Cell| if unit == 0 { c.usd } else { c.eq };
                let base_cost = |c: &Cell| if unit == 0 { if c.part == "*" { f.usd } else { k.usd } } else if c.part == "*" { f.eq } else { k.eq };
                let blocks: f64 = cells.iter().filter(|c| !c.frac && c.part == name).map(|c| v(c)).sum();
                let mut keep = 1.0 - (blocks / cost).clamp(0.0, 1.0);
                for c in cells.iter().filter(|c| c.frac && (c.part == "*" || c.part == name)) {
                    let bc = base_cost(c);
                    if bc > 0.0 {
                        keep *= 1.0 - (v(c) / bc).clamp(0.0, 1.0);
                    }
                }
                let saved = cost * (1.0 - keep);
                if unit == 0 {
                    out.0 += saved;
                } else {
                    out.1 += saved;
                }
            }
        }
    }
    out
}

/// A block origin: THE aggregation used by the tips, "Most expensive blocks" (screen) and the report.
/// Read is grouped by project + FULL path (two `store.svelte.ts` from different projects are two origins);
/// Bash by normalized command (`command_key`); skills/reminders by name; images by session; the rest by
/// tool. It counts ALL the large blocks (≥ 400 tokens) of the period, not only those in the top list.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Origin {
    pub key: String,
    pub cat: Cat,
    /// Full path (Read, not anonymized: whoever renders it anonymizes it), normalized command, skill or tool.
    pub label: String,
    /// Project folder (Read; empty for the rest).
    #[serde(default)]
    pub project: String,
    pub n: u64,
    pub t: u64,
    pub eq: f64,
    pub usd: f64,
}

/// Key and label of a block's origin (see `Origin`).
pub fn origin_of(f: &FileFacts, b: &FactBlock) -> (String, String) {
    let what = b.detail.clone().or_else(|| b.tool.clone()).unwrap_or_default();
    match b.cat {
        Cat::Read => (format!("read|{}|{what}", f.project), what),
        Cat::Bash => {
            let k = command_key(&what);
            let k = if k.is_empty() { what } else { k };
            (format!("bash|{k}"), k)
        }
        Cat::Image => (format!("image|{}", f.session), "image".into()),
        _ => {
            let name = b.tool.clone().unwrap_or_else(|| what.clone());
            let cat = serde_json::to_value(b.cat).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
            (format!("{cat}|{name}"), name)
        }
    }
}

/// All the origins of the set, sorted by cost (USD) from highest to lowest.
pub fn origins(facts: &Facts) -> Vec<Origin> {
    let mut m: HashMap<String, Origin> = HashMap::new();
    for f in &facts.files {
        for b in &f.blocks {
            let (key, label) = origin_of(f, b);
            let o = m.entry(key.clone()).or_insert_with(|| Origin {
                key,
                cat: b.cat,
                label,
                project: if b.cat == Cat::Read { f.project.clone() } else { String::new() },
                ..Default::default()
            });
            o.n += 1;
            o.t += b.t;
            o.eq += b.eq;
            o.usd += b.usd;
        }
    }
    let mut v: Vec<Origin> = m.into_values().collect();
    v.sort_by(|a, b| b.usd.total_cmp(&a.usd).then(a.key.cmp(&b.key)));
    v
}

/// Adds to the screen list the origins that some tip quotes and were missing (each tip links to its row).
pub fn cover_origins(shown: &mut Vec<Origin>, facts: &Facts, advice: &[Advice]) {
    let block_origin = |k: &str| ["read|", "bash|", "image|", "reminder|"].iter().any(|p| k.starts_with(p));
    let missing: HashSet<&str> = advice.iter().map(|a| a.origin.as_str()).filter(|k| block_origin(k) && !shown.iter().any(|o| o.key == *k)).collect();
    if missing.is_empty() {
        return;
    }
    shown.extend(origins(facts).into_iter().filter(|o| missing.contains(o.key.as_str())));
    shown.sort_by(|a, b| b.usd.total_cmp(&a.usd).then(a.key.cmp(&b.key)));
}

/// The origins sent to the screen: the `n` most expensive in USD and in eq (the view sorts by its unit).
pub fn top_origins(facts: &Facts, n: usize) -> Vec<Origin> {
    let all = origins(facts);
    let mut by_eq: Vec<&Origin> = all.iter().collect();
    by_eq.sort_by(|a, b| b.eq.total_cmp(&a.eq));
    let keep: HashSet<&str> = all.iter().take(n).chain(by_eq.into_iter().take(n)).map(|o| o.key.as_str()).collect();
    all.iter().filter(|o| keep.contains(o.key.as_str())).cloned().collect()
}

/// Figure of a card computed from the facts: (usd, eq, n). `cat:<camelCase>` or `event:<type>`.
pub fn card_value(facts: &Facts, card: &str) -> (f64, f64, u64) {
    let (mut usd, mut eq, mut n) = (0.0, 0.0, 0u64);
    if let Some(list) = card.strip_prefix("cat:") {
        let want: Vec<&str> = list.split(',').collect();
        for f in &facts.files {
            for c in f.cats.iter().filter(|c| serde_json::to_value(c.cat).ok().and_then(|v| v.as_str().map(String::from)).is_some_and(|k| want.contains(&k.as_str()))) {
                usd += c.usd;
                eq += c.eq;
                n += c.count;
            }
        }
    } else if let Some(kind) = card.strip_prefix("event:") {
        for f in &facts.files {
            for (e, u) in &f.events {
                if event_kind(e) == kind {
                    usd += u;
                    eq += e.cost;
                    n += 1;
                }
            }
        }
    }
    (usd, eq, n)
}

/// Event type with the same key as `ScanReport::event_cost`.
pub fn event_kind(e: &Event) -> &'static str {
    match (e.kind, &e.cause) {
        (EventKind::Compaction, _) => "compaction",
        (EventKind::ColdStart, _) => "coldStart",
        (EventKind::CacheBroken, Some(BreakCause::Expired)) => "expired",
        (EventKind::CacheBroken, Some(BreakCause::ModelChanged)) => "modelChanged",
        (EventKind::CacheBroken, _) => "prefixChanged",
    }
}

/// Card of each rule.
fn card_of(rule: Rule) -> Option<&'static str> {
    Some(match rule {
        Rule::BashOutput => "cat:bash",
        Rule::BigRead | Rule::Reread => "cat:read",
        Rule::Images => "cat:image",
        Rule::BaseFixed | Rule::Fork => "cat:base",
        Rule::SkillWhole => "cat:reminder",
        Rule::CacheExpired => "event:expired",
        Rule::CachePrefix => "event:prefixChanged",
        Rule::Thinking | Rule::Output => "cat:output,thinking",
        _ => return None,
    })
}

// ───────────────────────────── helpers ─────────────────────────────

fn fnv(s: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:08x}", h as u32)
}

pub fn fmt_tok(n: f64) -> String {
    let n = n.max(0.0);
    if n >= 1e9 {
        format!("{:.1}G", n / 1e9)
    } else if n >= 1e6 {
        format!("{:.1}M", n / 1e6)
    } else if n >= 1e3 {
        format!("{:.0}k", n / 1e3)
    } else {
        format!("{n:.0}")
    }
}

/// Decimal comma in the Spanish texts ("18.0 %" → "18,0 %", "2.3M" → "2,3M"): only a dot between two digits.
fn es_decimals(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    (0..c.len()).map(|i| if c[i] == '.' && i > 0 && i + 1 < c.len() && c[i - 1].is_ascii_digit() && c[i + 1].is_ascii_digit() { ',' } else { c[i] }).collect()
}

/// Percentage with one decimal (as on screen).
pub fn fmt_pct(p: f64) -> String {
    format!("{:.1} %", p * 100.0)
}

/// Parts of a total rounded to tenths of a point that add up to exactly 100.0 (largest remainder method).
/// Returns fractions (0..1). Zero total → all zero.
pub fn round_shares(xs: &[f64]) -> Vec<f64> {
    let total: f64 = xs.iter().map(|x| x.max(0.0)).sum();
    if total <= 0.0 {
        return vec![0.0; xs.len()];
    }
    let raw: Vec<f64> = xs.iter().map(|x| x.max(0.0) / total * 1000.0).collect();
    let mut units: Vec<i64> = raw.iter().map(|r| r.floor() as i64).collect();
    let mut left = 1000 - units.iter().sum::<i64>();
    let mut order: Vec<usize> = (0..xs.len()).collect();
    order.sort_by(|&a, &b| (raw[b] - raw[b].floor()).total_cmp(&(raw[a] - raw[a].floor())).then(a.cmp(&b)));
    for &i in order.iter().cycle().take(xs.len() * 2) {
        if left <= 0 {
            break;
        }
        units[i] += 1;
        left -= 1;
    }
    units.into_iter().map(|u| u as f64 / 1000.0).collect()
}

fn who_label(f: &FileFacts) -> String {
    f.agent.clone().unwrap_or_else(|| "main".into())
}

/// Who, for a text: the agent type or "main thread" (never "main" in a text).
pub fn who_text(lang: Lang, who: &str) -> String {
    if who == "main" { lang.pick("main thread", "hilo principal").into() } else { who.into() }
}

/// Simple plural: "1 file" / "3 files".
pub fn pl(lang: Lang, n: u64, en: (&str, &str), es: (&str, &str)) -> String {
    let (one, other) = if lang == Lang::Es { es } else { en };
    format!("{n} {}", if n == 1 { one } else { other })
}

/// Does the command already filter its output?
fn filtered(cmd: &str) -> bool {
    let c = cmd.to_ascii_lowercase();
    ["| grep", "|grep", "| tail", "|tail", "| head", "|head", "| wc", "| rg", "| select-object", "| select-string", "| findstr", "-first ", "-last ", "--quiet", " -q "]
        .iter()
        .any(|p| c.contains(p))
}

/// Grouping key of a command: drops `cd x &&`, leading `A=b` variables, paths (keeps the name)
/// and keeps the first two words ("cargo test", "npm run", "runbench.sh").
pub fn command_key(cmd: &str) -> String {
    let mut s = cmd.trim();
    loop {
        let lower = s.to_ascii_lowercase();
        if lower.starts_with("cd ") {
            match s.find("&&").map(|i| (i, 2)).or_else(|| s.find(';').map(|i| (i, 1))) {
                Some((i, n)) => s = s[i + n..].trim(),
                None => break,
            }
        } else {
            break;
        }
    }
    let mut words = s.split_whitespace().skip_while(|w| w.contains('=') && !w.starts_with('-') && !w.contains('/'));
    let base = |w: &str| w.trim_matches(['"', '\'']).rsplit(['/', '\\']).next().unwrap_or(w).to_string();
    let Some(w1) = words.next() else { return String::new() };
    let mut key = base(w1);
    if let Some(w2) = words.next() {
        let w2c = w2.trim_matches(['"', '\'']);
        if !w2c.starts_with('-') && !w2c.contains(['/', '\\', '.', '|', '>', '<', '$']) && w2c.len() <= 24 {
            key.push(' ');
            key.push_str(w2c);
        }
    }
    key
}

fn severity_of(pct: f64) -> Severity {
    if pct >= 0.05 {
        Severity::High
    } else if pct >= 0.01 {
        Severity::Medium
    } else {
        Severity::Low
    }
}

struct Ctx<'a> {
    facts: &'a Facts,
    total_usd: f64,
    eq_per_usd: f64,
    lang: Lang,
    u: &'a Thresholds,
    out: Vec<Advice>,
}

impl Ctx<'_> {
    #[allow(clippy::too_many_arguments)]
    fn push(&mut self, rule: Rule, case: &str, save_usd: f64, save_eq: Option<f64>, title: String, why: String, action: String, evidence: Vec<Evidence>) {
        let card = card_of(rule);
        let (card_usd, card_eq, card_n) = card.map(|k| card_value(self.facts, k)).unwrap_or((self.total_usd, self.total_usd * self.eq_per_usd, 0));
        // The saving never exceeds the cost of its item.
        let ratio = if save_usd > card_usd && save_usd > 0.0 { card_usd / save_usd } else { 1.0 };
        let save_usd = save_usd * ratio;
        let save_eq = save_eq.map(|e| e * ratio);
        let pct = if self.total_usd > 0.0 { save_usd / self.total_usd } else { 0.0 };
        let (title, why) = if self.lang == Lang::Es { (es_decimals(&title), es_decimals(&why)) } else { (title, why) };
        let sev = if rule == Rule::Disk { Severity::Info } else { severity_of(pct) };
        self.out.push(Advice {
            id: format!("{}:{}", serde_json::to_value(rule).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default(), fnv(case)),
            rule,
            severity: sev,
            title,
            why,
            action,
            evidence,
            save_eq: save_eq.unwrap_or(save_usd * self.eq_per_usd),
            save_usd,
            save_pct: pct,
            card: card.map(String::from),
            card_usd,
            card_eq,
            card_n,
            nums: Default::default(),
            origin: card.map(String::from).unwrap_or_default(),
            origin_label: card.map(String::from).unwrap_or_default(),
            origin_usd: card_usd,
            origin_eq: card_eq,
            origin_n: card_n,
            origin_t: 0,
            total_usd: self.total_usd,
            total_eq: self.total_usd * self.eq_per_usd,
            session: self.facts.session,
            text_id: String::new(),
            params: Default::default(),
            after_usd: 0.0,
            after_eq: 0.0,
            assume: String::new(),
            assume_p: Default::default(),
            cells: Vec::new(),
        });
    }
    /// Sets the origin of the last tip and trims its saving to what that origin costs.
    fn at(&mut self, key: &str, label: &str, usd: f64, eq: f64, n: u64, t: u64) {
        if let Some(c) = self.out.last_mut() {
            c.origin = key.into();
            c.origin_label = label.into();
            c.origin_usd = usd;
            c.origin_eq = eq;
            c.origin_n = n;
            c.origin_t = t;
            cap(c, usd, eq);
            c.save_pct = if self.total_usd > 0.0 { c.save_usd / self.total_usd } else { 0.0 };
        }
    }
    /// "in the period" / "in the session".
    fn scope_in(&self) -> &'static str {
        match (self.lang, self.facts.session) {
            (Lang::En, false) => "in the period",
            (Lang::En, true) => "in the session",
            (Lang::Es, false) => "en el periodo",
            (Lang::Es, true) => "en la sesión",
        }
    }
    /// Text by scope: "of the period" or "of the session".
    fn scope(&self) -> &'static str {
        match (self.lang, self.facts.session) {
            (Lang::En, false) => "of the period",
            (Lang::En, true) => "of the session",
            (Lang::Es, false) => "del periodo",
            (Lang::Es, true) => "de la sesión",
        }
    }
    /// i18n key and parameters of the last tip's text (the UI translates it).
    fn tx(&mut self, id: &str, p: Value) {
        if let Some(c) = self.out.last_mut() {
            c.text_id = id.into();
            if let Value::Object(m) = p {
                c.params = m.into_iter().collect();
            }
        }
    }
    /// "@inPeriod" / "@ofSession"…: scope fragment for `params`.
    fn scope_frag(&self, of: bool) -> String {
        format!("@{}{}", if of { "of" } else { "in" }, if self.facts.session { "Session" } else { "Period" })
    }
    /// Records a figure quoted in the last tip's text.
    fn num(&mut self, k: &str, v: f64) {
        if let Some(c) = self.out.last_mut() {
            c.nums.insert(k.into(), v);
        }
    }
    fn l<'a>(&self, en: &'a str, es: &'a str) -> &'a str {
        self.lang.pick(en, es)
    }
    /// C11: assumption that models the "after" of the last tip.
    fn assume(&mut self, id: &str, p: Value) {
        if let Some(c) = self.out.last_mut() {
            c.assume = id.into();
            if let Value::Object(m) = p {
                c.assume_p = m.into_iter().collect();
            }
        }
    }
    /// C11: parts of the last tip's saving (see `Cell`).
    fn cells(&mut self, cells: Vec<Cell>) {
        if let Some(c) = self.out.last_mut() {
            c.cells = cells;
        }
    }
}

/// C11: the saving of a whole file spread as a fraction of all its items.
fn whole(fi: usize, usd: f64, eq: f64) -> Vec<Cell> {
    vec![Cell { file: fi, part: "*".into(), usd, eq, frac: true }]
}

fn cell(fi: usize, cat: Cat, usd: f64, eq: f64, frac: bool) -> Cell {
    let part = serde_json::to_value(cat).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
    Cell { file: fi, part, usd, eq, frac }
}

/// C11: cheaper model for mechanical work (the same generation, one step down).
pub fn cheaper_model(model: &str) -> &'static str {
    let m = model.to_ascii_lowercase();
    if m.contains("opus-5") || m.contains("fable") || m.contains("mythos") {
        "claude-sonnet-5-5"
    } else {
        "claude-sonnet"
    }
}

/// C11: rules whose saving can exceed 90 % of their origin because removing almost all of it is real:
/// - Bash: a 100 k output trimmed to 3 k leaves 3 %; what goes is log nobody reads.
/// - Read: a reread in the same session goes entirely (the content is already in the context).
/// - Resume/fork: a new agent with a ~40 k brief does not drag the old one's hundreds of k.
/// - Images: with 4 per session, 40 images leave 10 %.
/// - Expired caches: the origin is ONLY the extra cost of rewriting cold and the "after" is the modelled
///   alternative (read warm + rewrite the summary, with the fraction measured on compactions, C8); with
///   small summaries, the alternative costs less than 10 % of the extra cost.
pub fn may_exceed_90(rule: Rule) -> bool {
    matches!(rule, Rule::BashOutput | Rule::BigRead | Rule::Reread | Rule::Resume | Rule::Fork | Rule::Images | Rule::CacheExpired)
}

/// Caps the saving (usd and eq, in the same proportion).
fn cap(c: &mut Advice, usd: f64, eq: f64) {
    let ru = if c.save_usd > usd.max(0.0) && c.save_usd > 0.0 { usd.max(0.0) / c.save_usd } else { 1.0 };
    let re = if c.save_eq > eq.max(0.0) && c.save_eq > 0.0 { eq.max(0.0) / c.save_eq } else { 1.0 };
    let r = ru.min(re);
    c.save_usd *= r;
    c.save_eq *= r;
}

fn ev(f: &FileFacts, req: Option<u32>, label: String, tokens: u64, rereads: u32, usd: f64) -> Evidence {
    Evidence { session: Some(f.session.clone()), req, who: Some(who_label(f)), label, tokens, rereads, usd, ..Default::default() }
}

// ───────────────────────────── rules ─────────────────────────────

/// Tips of the period/session, without the dismissed ones, sorted by saving (USD) from highest to lowest.
pub fn advise(facts: &Facts, u: &Thresholds, lang: Lang, dismissed: &HashSet<String>) -> Vec<Advice> {
    let total_usd = facts.total_usd();
    let eq_per_usd = if total_usd > 0.0 { facts.total_eq() / total_usd } else { 0.0 };
    let mut c = Ctx { facts, total_usd, eq_per_usd, lang, u, out: Vec::new() };
    rule_bash(facts, &mut c);
    rule_reads(facts, &mut c);
    rule_images(facts, &mut c);
    rule_resume_fork(facts, &mut c);
    rule_mech(facts, &mut c);
    rule_base(facts, &mut c);
    rule_skills(facts, &mut c);
    rule_cache(facts, &mut c);
    rule_long(facts, &mut c);
    rule_gen(facts, &mut c);
    rule_disk(facts, &mut c);
    let mut out = c.out;
    out.sort_by(|a, b| b.save_usd.total_cmp(&a.save_usd).then(a.id.cmp(&b.id)));
    // No double counting: the tips that quote the same origin or the same card do not add up to more than that origin or
    // that card, and all together do not exceed the total. In saving order: the second one discounts what the first took.
    let total_eq = facts.total_eq();
    let mut used: HashMap<String, (f64, f64)> = HashMap::new();
    let mut used_t = (0.0, 0.0);
    for x in out.iter_mut() {
        let (ou, oe) = used.get(&format!("o:{}", x.origin)).copied().unwrap_or_default();
        let card = x.card.clone().unwrap_or_default();
        let (cu, ce) = used.get(&format!("c:{card}")).copied().unwrap_or_default();
        let mut lim_u = (total_usd - used_t.0).min(x.origin_usd - ou);
        let mut lim_e = (total_eq - used_t.1).min(x.origin_eq - oe);
        if !card.is_empty() {
            lim_u = lim_u.min(x.card_usd - cu);
            lim_e = lim_e.min(x.card_eq - ce);
        }
        cap(x, lim_u, lim_e);
        x.save_pct = if total_usd > 0.0 { x.save_usd / total_usd } else { 0.0 };
        if x.rule != Rule::Disk {
            x.severity = severity_of(x.save_pct);
        }
        for k in [format!("o:{}", x.origin), format!("c:{card}")] {
            let e = used.entry(k).or_default();
            e.0 += x.save_usd;
            e.1 += x.save_eq;
        }
        used_t.0 += x.save_usd;
        used_t.1 += x.save_eq;
    }
    for x in out.iter_mut() {
        // C11: what remains of the origin after applying it, and the saving parts scaled to what was left after the caps.
        x.after_usd = (x.origin_usd - x.save_usd).max(0.0);
        x.after_eq = (x.origin_eq - x.save_eq).max(0.0);
        let (cu, ce) = x.cells.iter().fold((0.0, 0.0), |a, c| (a.0 + c.usd, a.1 + c.eq));
        for c in x.cells.iter_mut() {
            c.usd = if cu > 0.0 { c.usd * x.save_usd / cu } else { 0.0 };
            c.eq = if ce > 0.0 { c.eq * x.save_eq / ce } else { 0.0 };
        }
    }
    let mut out: Vec<Advice> = out.into_iter().filter(|x| !dismissed.contains(&x.id) && (x.save_usd > 1e-9 || x.rule == Rule::Disk)).collect();
    out.sort_by(|a, b| b.save_usd.total_cmp(&a.save_usd).then(a.id.cmp(&b.id)));
    out
}

/// Origins of a category, by key.
fn origins_of(facts: &Facts, cat: Cat) -> HashMap<String, Origin> {
    origins(facts).into_iter().filter(|o| o.cat == cat).map(|o| (o.key.clone(), o)).collect()
}

/// 1. Large unfiltered Bash outputs, by ORIGIN (normalized command, = row of "Most expensive blocks").
fn rule_bash(facts: &Facts, c: &mut Ctx) {
    let u = c.u;
    let all = origins_of(facts, Cat::Bash);
    // origin → (saving usd, saving eq, count, tokens, examples, parts)
    // "After" (C11): each output larger than `bash_tokens` trimmed to `bash_keep` tokens: its cost × min(t, N)/t.
    let mut groups: HashMap<String, (f64, f64, u64, u64, Vec<Evidence>, Vec<Cell>)> = HashMap::new();
    for (fi, f) in facts.files.iter().enumerate() {
        for b in f.blocks.iter().filter(|b| b.cat == Cat::Bash && b.t > u.bash_tokens) {
            let cmd = b.detail.clone().unwrap_or_default();
            if filtered(&cmd) {
                continue;
            }
            let keep = 1.0 - (u.bash_keep as f64 / b.t as f64).min(1.0);
            let g = groups.entry(origin_of(f, b).0).or_default();
            g.0 += b.usd * keep;
            g.1 += b.eq * keep;
            g.2 += 1;
            g.3 += b.t;
            g.4.push(ev(f, Some(b.req), cmd, b.t, b.rereads, b.usd));
            g.5.push(cell(fi, Cat::Bash, b.usd * keep, b.eq * keep, false));
        }
    }
    let mut v: Vec<_> = groups.into_iter().filter(|(k, _)| all.contains_key(k) && k != "bash|").collect();
    v.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0).then(a.0.cmp(&b.0)));
    for (okey, (usd, eq, n, t, mut exs, cells)) in v.into_iter().take(u.per_rule) {
        let o = &all[&okey];
        let key = o.label.clone();
        exs.sort_by(|a, b| b.usd.total_cmp(&a.usd));
        exs.truncate(3);
        // cat/sed/head/Get-Content: this is reading files through Bash, not a log.
        let reads = matches!(key.split(' ').next().unwrap_or(""), "cat" | "sed" | "head" | "type" | "less" | "more" | "Get-Content" | "gc" | "awk" | "nl");
        let lim = fmt_tok(u.bash_tokens as f64);
        let (rn, rt) = (o.n, fmt_tok(o.t as f64));
        let title = match (c.lang, reads) {
            (Lang::En, false) => format!("Filter the output of «{key}»: {n} of its {rn} outputs ({rt} tokens) are over {lim} tokens"),
            (Lang::Es, false) => format!("Filtra la salida de «{key}»: {n} de sus {rn} salidas ({rt} tokens) pasan de {lim} tokens"),
            (Lang::En, true) => format!("Read less with «{key}»: {n} of its {rn} dumps ({rt} tokens) are over {lim} tokens"),
            (Lang::Es, true) => format!("Lee menos con «{key}»: {n} de sus {rn} volcados ({rt} tokens) pasan de {lim} tokens"),
        };
        let why = match c.lang {
            Lang::En => format!("Those {n} outputs put {} tokens into the context unfiltered and were re-read in every later request. Cutting each one to ~{} tokens saves the rest.", fmt_tok(t as f64), u.bash_keep),
            Lang::Es => format!("Esas {n} salidas metieron {} tokens al contexto sin filtrar y se releyeron en cada petición posterior. Recortar cada una a ~{} tokens ahorra el resto.", fmt_tok(t as f64), u.bash_keep),
        };
        let action = if reads {
            c.l(
                "Find the place first with grep -n and print short ranges (sed -n 'a,bp' of tens of lines, not hundreds); do not cat whole files.",
                "Busca antes el sitio con grep -n e imprime rangos cortos (sed -n 'a,bp' de decenas de líneas, no cientos); no hagas cat de ficheros enteros.",
            )
        } else {
            c.l(
                "Pipe it through grep/tail/head (or Select-Object -Last N), or write the log to a file and search it.",
                "Pásala por grep/tail/head (o Select-Object -Last N), o escribe el log a un fichero y busca en él.",
            )
        };
        c.push(Rule::BashOutput, &key, usd, Some(eq), title, why, action.into(), exs);
        c.at(&o.key, &o.label, o.usd, o.eq, o.n, o.t);
        c.num("rowN", o.n as f64);
        c.num("rowT", o.t as f64);
        c.num("big", n as f64);
        let v = if reads { "read" } else { "filter" };
        c.tx("bash", json!({ "titleV": v, "actionV": v, "key": key, "n": n, "nPl": n, "rn": rn, "rnPl": rn, "rtTok": o.t, "limTok": u.bash_tokens, "tTok": t, "keepTok": u.bash_keep }));
        c.assume("bash", json!({ "keepTok": u.bash_keep }));
        c.cells(cells);
    }
}

/// 2. Read by ORIGIN (project + full path, = row of "Most expensive blocks"). A single tip per file that
/// combines "read whole" and "read several times in one session" without counting a block twice: a reread in the
/// same session saves the whole block; the read that stays, if large, saves what exceeds a range.
fn rule_reads(facts: &Facts, c: &mut Ctx) {
    let u = c.u;
    let all = origins_of(facts, Cat::Read);
    // origin → (saving usd, saving eq, large whole reads, repeated, examples, parts)
    // "After" (C11): in each session, a single read (the FIRST, the most expensive: it is the one reread the most) and, if
    // the file exceeds `read_bytes`, by a range of ~`read_keep` tokens; the repeated ones (≥ `reread_times` in the
    // session) go entirely; the rest stays as it is.
    let mut g: HashMap<String, (f64, f64, u64, u64, Vec<Evidence>, Vec<Cell>)> = HashMap::new();
    for (fi, f) in facts.files.iter().enumerate() {
        let mut per: HashMap<String, Vec<&FactBlock>> = HashMap::new();
        for b in f.blocks.iter().filter(|b| b.cat == Cat::Read && b.detail.is_some()) {
            per.entry(origin_of(f, b).0).or_default().push(b);
        }
        for (key, bs) in per {
            let again = bs.len() as u64 >= u.reread_times;
            let keep_i = bs.iter().enumerate().max_by(|a, b| a.1.usd.total_cmp(&b.1.usd)).map(|x| x.0).unwrap_or(0);
            let e = g.entry(key).or_default();
            for (i, b) in bs.iter().enumerate() {
                let big = b.chars > u.read_bytes;
                if big {
                    e.2 += 1;
                }
                let (su, se) = if again && i != keep_i {
                    e.3 += 1;
                    (b.usd, b.eq)
                } else if big {
                    let keep = 1.0 - (u.read_keep as f64 / b.t as f64).min(1.0);
                    (b.usd * keep, b.eq * keep)
                } else {
                    (0.0, 0.0)
                };
                if su > 0.0 {
                    e.0 += su;
                    e.1 += se;
                    e.4.push(ev(f, Some(b.req), b.detail.clone().unwrap_or_default(), b.t, b.rereads, b.usd));
                    e.5.push(cell(fi, Cat::Read, su, se, false));
                }
            }
        }
    }
    let mut v: Vec<_> = g.into_iter().filter(|x| x.1 .0 > 0.0 && all.contains_key(&x.0)).collect();
    v.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0).then(a.0.cmp(&b.0)));
    for (key, (usd, eq, whole, again, mut exs, cells)) in v.into_iter().take(u.per_rule) {
        let o = &all[&key];
        exs.sort_by(|a, b| b.usd.total_cmp(&a.usd));
        exs.truncate(3);
        let name = o.label.rsplit(['/', '\\']).next().unwrap_or(&o.label).to_string();
        let kb = u.read_bytes / 1000;
        let (rn, rt) = (o.n, fmt_tok(o.t as f64));
        let parts = match c.lang {
            Lang::En => [(whole, format!("{whole} whole (over {kb} KB)")), (again, format!("{again} repeated in the same session"))],
            Lang::Es => [(whole, format!("{whole} enteras (de más de {kb} KB)")), (again, format!("{again} repetidas en la misma sesión"))],
        };
        let parts: Vec<String> = parts.into_iter().filter(|p| p.0 > 0).map(|p| p.1).collect();
        let title = match c.lang {
            Lang::En => format!("Read «{name}» in ranges and once: {rn} reads ({rt} tokens), {}", parts.join(" and ")),
            Lang::Es => format!("Lee «{name}» por rangos y una vez: {rn} lecturas ({rt} tokens), {}", parts.join(" y ")),
        };
        let why = c.l(
            "Each read adds another copy to the context and stays there, re-read on every request. The saving counts each read once: a repeated read saves all of it; the read you keep saves what goes beyond a range.",
            "Cada lectura añade otra copia al contexto y se queda ahí, releída en cada petición. El ahorro cuenta cada lectura una vez: una repetida ahorra entera; la que se queda ahorra lo que pasa de un rango.",
        );
        let action = c.l(
            "Use grep -n to find the place and Read with offset/limit (a few hundred lines); read it once per session and note what you need.",
            "Usa grep -n para encontrar el sitio y Read con offset/limit (unos cientos de líneas); léelo una vez por sesión y apunta lo que necesitas.",
        );
        let rule = if whole > 0 { Rule::BigRead } else { Rule::Reread };
        c.push(rule, &key, usd, Some(eq), title, why.into(), action.into(), exs);
        c.at(&o.key, &o.label, o.usd, o.eq, o.n, o.t);
        c.num("rowN", o.n as f64);
        c.num("rowT", o.t as f64);
        c.num("whole", whole as f64);
        c.num("again", again as f64);
        let v = match (whole > 0, again > 0) { (true, true) => "both", (true, false) => "whole", _ => "again" };
        c.tx("read", json!({ "titleV": v, "name": name, "rn": rn, "rnPl": rn, "rtTok": o.t, "whole": whole, "wholePl": whole, "again": again, "againPl": again, "kb": kb }));
        c.assume("read", json!({ "keepTok": u.read_keep }));
        c.cells(cells);
    }
}

/// 3. Many images in the main thread.
fn rule_images(facts: &Facts, c: &mut Ctx) {
    let u = c.u;
    let images = origins_of(facts, Cat::Image);
    let mut v: Vec<(f64, f64, &FileFacts, u64, Vec<Evidence>, usize)> = Vec::new();
    for (fi, f) in facts.files.iter().enumerate().filter(|f| f.1.agent.is_none()) {
        let imgs: Vec<&FactBlock> = f.blocks.iter().filter(|b| b.cat == Cat::Image).collect();
        let n = imgs.len() as u64;
        if n <= u.images_main {
            continue;
        }
        let frac = (n - u.images_main.min(4)) as f64 / n as f64;
        let usd = imgs.iter().map(|b| b.usd).sum::<f64>() * frac;
        let eq = imgs.iter().map(|b| b.eq).sum::<f64>() * frac;
        let mut exs: Vec<Evidence> = imgs.iter().map(|b| ev(f, Some(b.req), b.tool.clone().unwrap_or_else(|| "image".into()), b.t, b.rereads, b.usd)).collect();
        exs.sort_by(|a, b| b.usd.total_cmp(&a.usd));
        exs.truncate(3);
        v.push((usd, eq, f, n, exs, fi));
    }
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (usd, eq, f, n, exs, fi) in v.into_iter().take(u.per_rule) {
        let title = match c.lang {
            Lang::En => format!("{n} images in the main thread of one session"),
            Lang::Es => format!("{n} imágenes en el hilo principal de una sesión"),
        };
        let why = match c.lang {
            Lang::En => format!("Every image stays in the main context (~1.6k tokens each) and is re-read until the session ends or compacts; more than {} per session adds up.", u.images_main),
            Lang::Es => format!("Cada imagen se queda en el contexto principal (~1,6k tokens) y se relee hasta que la sesión acaba o compacta; más de {} por sesión suma mucho.", u.images_main),
        };
        let action = c.l(
            "Let a reviewer subagent look at the screenshots and return text, or look at 4-6 at most, small or as a contact sheet.",
            "Deja que un subagente revisor mire las capturas y te devuelva texto, o mira 4-6 como mucho, pequeñas o en lámina.",
        );
        c.push(Rule::Images, &f.session, usd, Some(eq), title, why, action.into(), exs);
        if let Some(o) = images.get(&format!("image|{}", f.session)) {
            c.at(&o.key, &o.label, o.usd, o.eq, o.n, o.t);
            c.num("rowN", o.n as f64);
        }
        c.tx("images", json!({ "n": n, "nPl": n, "max": u.images_main }));
        c.assume("images", json!({ "keep": u.images_main.min(4) }));
        c.cells(vec![cell(fi, Cat::Image, usd, eq, false)]);
    }
}

/// 4. Subagent resumed with a huge context and forks that inherit a large context.
fn rule_resume_fork(facts: &Facts, c: &mut Ctx) {
    let u = c.u;
    let mut resumes: Vec<(f64, f64, &FileFacts, u64, u32, usize)> = Vec::new();
    let mut forks: Vec<(f64, f64, &FileFacts, usize)> = Vec::new();
    for (fi, f) in facts.files.iter().enumerate().filter(|f| f.1.agent.is_some()) {
        // First typed message (not the task) that arrives with the context above the threshold.
        let hit = f.user_turns.iter().skip(1).copied().find(|&k| {
            let prev = (k as usize).checked_sub(1).and_then(|i| f.reqs.get(i)).map(|r| r.0).unwrap_or(0);
            prev > u.resume_context
        });
        if let Some(k) = hit {
            let (mut usd, mut eq) = (0.0, 0.0);
            for &(ctx, req_eq, req_usd) in f.reqs.iter().skip(k as usize) {
                if ctx > 0 {
                    let fr = 1.0 - (u.fresh_context as f64 / ctx as f64).min(1.0);
                    usd += req_usd * fr;
                    eq += req_eq * fr;
                }
            }
            let ctx = f.reqs.get(k.saturating_sub(1) as usize).map(|r| r.0).unwrap_or(0);
            resumes.push((usd, eq, f, ctx, k, fi));
        }
        if f.base > u.fork_context {
            let base = f.cat(Cat::Base);
            let fr = 1.0 - (u.fresh_context as f64 / f.base as f64).min(1.0);
            forks.push((base.usd * fr, base.eq * fr, f, fi));
        }
    }
    resumes.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (usd, eq, f, ctx, k, fi) in resumes.into_iter().take(u.per_rule) {
        let who = who_label(f);
        let title = match c.lang {
            Lang::En => format!("Subagent «{who}» resumed with {} of context", fmt_tok(ctx as f64)),
            Lang::Es => format!("Subagente «{who}» reanudado con {} de contexto", fmt_tok(ctx as f64)),
        };
        let why = match c.lang {
            Lang::En => format!("A message reached it (SendMessage) with more than {} already in context: every later request re-reads all of it.", fmt_tok(u.resume_context as f64)),
            Lang::Es => format!("Le llegó un mensaje (SendMessage) con más de {} ya en el contexto: cada petición posterior lo relee entero.", fmt_tok(u.resume_context as f64)),
        };
        let action = c.l(
            "Do not resume a loaded agent: write a state file (done / how it was checked / pending / files) and launch a new one with it.",
            "No reanudes un agente cargado: deja un archivo de estado (hecho / cómo se comprobó / pendiente / archivos) y lanza otro con él.",
        );
        let e = vec![ev(f, Some(k), f.agent.clone().unwrap_or_default(), ctx, 0, usd)];
        c.push(Rule::Resume, &f.session, usd, Some(eq), title, why, action.into(), e);
        c.at(&format!("session|{}", f.session), &who, f.usd, f.eq, f.requests, f.max_context);
        c.tx("resume", json!({ "who": who, "ctxTok": ctx, "limTok": u.resume_context }));
        c.assume("fresh", json!({ "freshTok": u.fresh_context }));
        c.cells(whole(fi, usd, eq));
    }
    forks.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (usd, eq, f, fi) in forks.into_iter().take(u.per_rule) {
        let title = match c.lang {
            Lang::En => format!("Subagent «{}» started with {} inherited", who_label(f), fmt_tok(f.base as f64)),
            Lang::Es => format!("Subagente «{}» arrancó con {} heredados", who_label(f), fmt_tok(f.base as f64)),
        };
        let why = match c.lang {
            Lang::En => format!("A fork inherits the whole parent context; above {} that is paid again in every request of the fork.", fmt_tok(u.fork_context as f64)),
            Lang::Es => format!("Un fork hereda todo el contexto del padre; por encima de {} se vuelve a pagar en cada petición del fork.", fmt_tok(u.fork_context as f64)),
        };
        let action = c.l(
            "When the parent context is large, write a short brief and launch a fresh agent instead of a fork.",
            "Cuando el contexto del padre es grande, escribe un brief corto y lanza un agente nuevo en vez de un fork.",
        );
        let e = vec![ev(f, Some(0), "base".into(), f.base, f.requests.saturating_sub(1) as u32, usd)];
        c.push(Rule::Fork, &f.session, usd, Some(eq), title, why, action.into(), e);
        c.tx("fork", json!({ "who": who_label(f), "baseTok": f.base, "limTok": u.fork_context }));
        let b = f.cat(Cat::Base);
        c.at(&format!("base|{}", f.session), &who_label(f), b.usd, b.eq, f.requests, f.base);
        c.assume("fresh", json!({ "freshTok": u.fresh_context }));
        c.cells(vec![cell(fi, Cat::Base, usd, eq, true)]);
    }
}

/// 5. Mechanical-work subagents on an expensive model (Opus): many tools and little output.
fn rule_mech(facts: &Facts, c: &mut Ctx) {
    let u = c.u;
    // "After" (C11): the same work at the cheaper model's prices (`cheaper_model`): cost × cheap input /
    // expensive input (the context items dominate: tools and rereads).
    let mut groups: HashMap<String, (f64, u64, u64, u64, Vec<Evidence>, Vec<Cell>)> = HashMap::new();
    let mut cheap_name = String::new();
    for (fi, f) in facts.files.iter().enumerate().filter(|f| f.1.agent.is_some() && f.1.model.contains("opus") && f.1.requests > 0) {
        let calls = f.tool_calls();
        let out_per = f.output.saturating_sub(f.thinking) / f.requests;
        if calls < u.mech_tool_calls || out_per >= u.mech_output_per_req {
            continue;
        }
        let p_opus = price(&f.model, 0);
        let p_cheap = price(cheaper_model(&f.model), 0);
        cheap_name = model_name(cheaper_model(&f.model));
        let save = f.usd * (1.0 - p_cheap.input / p_opus.input).max(0.0);
        let save_eq = f.eq * (1.0 - p_cheap.input / p_opus.input).max(0.0);
        let g = groups.entry(who_label(f)).or_default();
        g.0 += save;
        g.1 += 1;
        g.2 += calls;
        g.3 += out_per;
        let mut e = ev(f, None, format!("{calls} tools, {out_per} out/req"), f.max_context, 0, f.usd);
        e.label_id = Some("mech".into());
        e.lp = [("calls".to_string(), json!(calls)), ("outPer".to_string(), json!(out_per))].into_iter().collect();
        g.4.push(e);
        g.5.extend(whole(fi, save, save_eq));
    }
    let mut v: Vec<_> = groups.into_iter().collect();
    v.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0));
    for (who, (usd, n, calls, out_sum, mut exs, cells)) in v.into_iter().take(u.per_rule) {
        exs.sort_by(|a, b| b.usd.total_cmp(&a.usd));
        exs.truncate(3);
        let title = match c.lang {
            Lang::En => format!("{n} «{who}» subagents doing mechanical work on Opus"),
            Lang::Es => format!("{n} subagentes «{who}» haciendo trabajo mecánico en Opus"),
        };
        let why = match c.lang {
            Lang::En => format!("{calls} tool calls and ~{} output tokens per request on average: running commands and reading, little writing. The saving is computed with Sonnet prices (Haiku saves more).", out_sum / n.max(1)),
            Lang::Es => format!("{calls} llamadas a herramientas y ~{} tokens de salida por petición de media: ejecutar y leer, poca escritura. El ahorro se calcula con precios de Sonnet (Haiku ahorra más).", out_sum / n.max(1)),
        };
        let action = c.l(
            "Give mechanical agents (batteries of tests, bakes, captures, measuring with an existing probe) a cheaper model in their definition (model: haiku or sonnet).",
            "Pon a los agentes mecánicos (baterías de tests, horneados, capturas, medir con una sonda que ya existe) un modelo más barato en su definición (model: haiku o sonnet).",
        );
        let eq = cells.iter().map(|x| x.eq).sum::<f64>();
        c.push(Rule::MechModel, &who, usd, Some(eq), title, why, action.into(), exs);
        let (ou, oe, on) = facts
            .files
            .iter()
            .filter(|f| f.agent.is_some() && who_label(f) == who && f.model.contains("opus"))
            .fold((0.0, 0.0, 0u64), |a, f| (a.0 + f.usd, a.1 + f.eq, a.2 + 1));
        c.at(&format!("who|{who}"), &who, ou, oe, on, 0);
        c.tx("mech", json!({ "n": n, "nPl": n, "who": who, "calls": calls, "outPer": out_sum / n.max(1) }));
        c.assume("mech", json!({ "model": cheap_name }));
        c.cells(cells);
    }
}

/// Breakdown of the fixed base of the set: (label, average tokens, files, cost usd, cost eq).
/// The part not visible in the transcript (system, tools, MCP) goes as "system+tools".
pub fn base_breakdown(facts: &Facts) -> Vec<(String, u64, u64, f64, f64)> {
    let mut m: HashMap<String, (u64, u64, f64, f64)> = HashMap::new();
    for f in facts.files.iter().filter(|f| f.base > 0) {
        let base = f.cat(Cat::Base);
        let visible: u64 = f.base_parts.iter().map(|p| p.1).sum::<u64>().min(f.base);
        let mut parts: Vec<(String, u64)> = f.base_parts.clone();
        parts.push(("system+tools".into(), f.base - visible));
        let scale = if visible > f.base { f.base as f64 / visible as f64 } else { 1.0 };
        for (k, t) in parts {
            let t = if k == "system+tools" { t } else { (t as f64 * scale) as u64 };
            if t == 0 {
                continue;
            }
            let share = t as f64 / f.base as f64;
            let e = m.entry(k).or_default();
            e.0 += t;
            e.1 += 1;
            e.2 += base.usd * share;
            e.3 += base.eq * share;
        }
    }
    let mut v: Vec<_> = m.into_iter().map(|(k, (t, n, usd, eq))| (k, t / n.max(1), n, usd, eq)).collect();
    v.sort_by(|a, b| b.3.total_cmp(&a.3));
    v
}

/// Parts of the base that can be trimmed (memory, listings, instructions) versus those that cannot (system,
/// tools, the task).
fn trimmable(label: &str) -> bool {
    !matches!(label, "system+tools" | "user" | "base")
}

/// 6. High fixed base: how much what is always injected costs × number of sessions and subagents.
fn rule_base(facts: &Facts, c: &mut Ctx) {
    let parts = base_breakdown(facts);
    let base_usd: f64 = facts.files.iter().map(|f| f.cat(Cat::Base).usd).sum();
    let n = facts.files.iter().filter(|f| f.base > 0).count();
    if n == 0 || base_usd <= 0.0 || base_usd < 0.10 * c.total_usd {
        return;
    }
    // "After" (C11): each trimmable part larger than `index_keep` tokens ends up in an index of `index_keep`
    // (CLAUDE.md/MEMORY.md with links, short skill and agent listings); the rest of the base does not change.
    let keep = c.u.index_keep;
    let cut: Vec<_> = parts.iter().filter(|p| trimmable(&p.0) && p.1 > keep).take(4).collect();
    let frac = |t: u64| 1.0 - (keep as f64 / t.max(1) as f64).min(1.0);
    let usd: f64 = cut.iter().map(|p| p.3 * frac(p.1)).sum::<f64>();
    let eq: f64 = cut.iter().map(|p| p.4 * frac(p.1)).sum::<f64>();
    if cut.is_empty() {
        return;
    }
    // Parts per file: the base saving in proportion to each file's base.
    let base_eq: f64 = facts.files.iter().map(|f| f.cat(Cat::Base).eq).sum();
    let cells: Vec<Cell> = facts
        .files
        .iter()
        .enumerate()
        .filter(|(_, f)| f.base > 0)
        .map(|(fi, f)| {
            let b = f.cat(Cat::Base);
            cell(fi, Cat::Base, usd * b.usd / base_usd, if base_eq > 0.0 { eq * b.eq / base_eq } else { 0.0 }, false)
        })
        .collect();
    // The same averages as the "Fixed base" card (ScanReport::base_mean_main/sub): files with requests in the
    // period, main thread and subagents separately.
    let mean_of = |sub: bool| {
        let v: Vec<u64> = facts.files.iter().filter(|f| f.requests > 0 && f.agent.is_some() == sub).map(|f| f.base).collect();
        (if v.is_empty() { 0 } else { v.iter().sum::<u64>() / v.len() as u64 }, v.len() as u64)
    };
    let ((m_main, n_main), (m_sub, n_sub)) = (mean_of(false), mean_of(true));
    let exs: Vec<Evidence> = parts
        .iter()
        .take(5)
        .map(|p| Evidence { label: format!("{} ×{}", p.0, p.2), tokens: p.1, usd: p.3, ..Default::default() })
        .collect();
    let title = match c.lang {
        Lang::En => format!("Fixed base: ~{} per main session ({n_main}) and ~{} per subagent ({n_sub})", fmt_tok(m_main as f64), fmt_tok(m_sub as f64)),
        Lang::Es => format!("Base fija: ~{} por sesión principal ({n_main}) y ~{} por subagente ({n_sub})", fmt_tok(m_main as f64), fmt_tok(m_sub as f64)),
    };
    let why = match c.lang {
        Lang::En => format!("The fixed base is the context of the first request of every file, paid again in each one. The biggest parts you can trim: {}. ", cut.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(", ")),
        Lang::Es => format!("La base fija es el contexto de la primera petición de cada fichero, que se vuelve a pagar en cada uno. Las partes más grandes que se pueden recortar: {}. ", cut.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(", ")),
    };
    let action = c.l(
        "Trim CLAUDE.md and MEMORY.md to an index with links, keep nested CLAUDE.md files short, disable MCP servers and skills a project does not use, and give subagents only the tools they need.",
        "Recorta CLAUDE.md y MEMORY.md a un índice con enlaces, deja cortos los CLAUDE.md anidados, desactiva los MCP y skills que el proyecto no usa y da a los subagentes solo las herramientas que necesitan.",
    );
    c.push(Rule::BaseFixed, "base", usd, Some(eq), title, why, action.into(), exs);
    c.num("baseMain", m_main as f64);
    c.num("baseSub", m_sub as f64);
    c.num("nMain", n_main as f64);
    c.num("nSub", n_sub as f64);
    c.num("share", base_usd / c.total_usd);
    let names: Vec<&str> = cut.iter().map(|p| p.0.as_str()).collect();
    c.tx("base", json!({ "mainTok": m_main, "subTok": m_sub, "nMain": n_main, "nSub": n_sub, "parts": names.join(", ") }));
    c.assume("base", json!({ "keepTok": keep }));
    c.cells(cells);
}

/// 6b. Large skills and reminders injected whole mid-session.
fn rule_skills(facts: &Facts, c: &mut Ctx) {
    let u = c.u;
    // "After" (C11): the whole skill becomes an index of `index_keep` tokens (the rest, in per-topic files that are
    // read when needed).
    let mut groups: HashMap<String, (f64, f64, u64, u64, Vec<Evidence>, Vec<Cell>)> = HashMap::new();
    for (fi, f) in facts.files.iter().enumerate() {
        for b in f.blocks.iter().filter(|b| b.cat == Cat::Reminder && b.t > u.skill_tokens) {
            let key = origin_of(f, b).0;
            let fr = 1.0 - (u.index_keep as f64 / b.t as f64).min(1.0);
            let g = groups.entry(key.clone()).or_default();
            g.0 += b.usd * fr;
            g.1 += b.eq * fr;
            g.5.push(cell(fi, Cat::Reminder, b.usd * fr, b.eq * fr, false));
            g.2 += 1;
            g.3 += b.t;
            g.4.push(ev(f, Some(b.req), b.tool.clone().unwrap_or_else(|| "reminder".into()), b.t, b.rereads, b.usd));
        }
    }
    let all = origins_of(facts, Cat::Reminder);
    let mut v: Vec<_> = groups.into_iter().filter(|x| all.contains_key(&x.0)).collect();
    v.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0).then(a.0.cmp(&b.0)));
    for (okey, (usd, eq, n, t, mut exs, cells)) in v.into_iter().take(u.per_rule) {
        let o = &all[&okey];
        let key = o.label.clone();
        exs.sort_by(|a, b| b.usd.total_cmp(&a.usd));
        exs.truncate(3);
        let title = match c.lang {
            Lang::En => format!("«{key}» injected whole {n} of its {} times (≈{} tokens each)", o.n, fmt_tok((t / n.max(1)) as f64)),
            Lang::Es => format!("«{key}» inyectado entero {n} de sus {} veces (≈{} tokens cada vez)", o.n, fmt_tok((t / n.max(1)) as f64)),
        };
        let why = c.l(
            "Large skills, memories or reminders enter the context in full and are re-read until the end.",
            "Las skills, memorias o recordatorios grandes entran enteros al contexto y se releen hasta el final.",
        );
        let action = c.l(
            "Split big skills into a short index plus topic files read on demand; avoid loading reference skills in agents that do not need them.",
            "Parte las skills grandes en un índice corto y archivos por tema que se leen cuando hacen falta; no cargues skills de referencia en agentes que no las necesitan.",
        );
        c.push(Rule::SkillWhole, &key, usd, Some(eq), title, why.into(), action.into(), exs);
        c.at(&o.key, &o.label, o.usd, o.eq, o.n, o.t);
        c.num("rowN", o.n as f64);
        c.num("big", n as f64);
        c.tx("skill", json!({ "key": key, "n": n, "rn": o.n, "rnPl": o.n, "eachTok": t / n.max(1) }));
        c.assume("skill", json!({ "keepTok": u.index_keep }));
        c.cells(cells);
    }
}

/// Fraction of the context that remains after compacting (tokens after / before), measured on the period's
/// compactions; without compactions, `POST_COMPACT_DEFAULT`. Returns (fraction, compactions measured).
pub fn post_compact_ratio(facts: &Facts) -> (f64, u64) {
    let (mut pre, mut post, mut n) = (0u64, 0u64, 0u64);
    for f in &facts.files {
        for (e, _) in f.events.iter().filter(|(e, _)| e.kind == EventKind::Compaction && e.tokens > 0 && e.extra > 0) {
            pre += e.tokens;
            post += e.extra.min(e.tokens);
            n += 1;
        }
    }
    if n == 0 { (POST_COMPACT_DEFAULT, 0) } else { (post as f64 / pre as f64, n) }
}
pub const POST_COMPACT_DEFAULT: f64 = 0.35;

/// Realistic saving (in eq) of ONE expired cache: the extra cost of rewriting cold (`cost_eq` = U·(w − r))
/// MINUS what the alternative would cost, compacting before the pause: reading the context warm (U·r) and
/// rewriting only the summary after the pause (post·U·w). `r_eq` = cache read / model input.
pub fn expired_saving(tokens: u64, cost_eq: f64, r_eq: f64, post: f64) -> f64 {
    if tokens == 0 || cost_eq <= 0.0 {
        return 0.0;
    }
    let u = tokens as f64;
    let w = cost_eq / u + r_eq;
    (cost_eq - (u * r_eq + post * u * w)).max(0.0)
}

/// 7. Expired caches and caches broken by a changed prefix.
fn rule_cache(facts: &Facts, c: &mut Ctx) {
    let mut exp: (f64, f64, u64, Vec<Evidence>) = Default::default();
    let mut pre: (f64, f64, u64, Vec<Evidence>) = Default::default();
    // Expired: realistic saving (eq, usd) and whole extra cost (usd), to label it.
    let (post, n_comp) = post_compact_ratio(facts);
    let (mut exp_save_eq, mut exp_save_usd) = (0.0, 0.0);
    let mut model: u64 = 0;
    let (mut exp_cells, mut pre_cells) = (Vec::new(), Vec::new());
    let avoid = c.u.prefix_avoidable;
    for (fi, f) in facts.files.iter().enumerate() {
        for (e, usd) in f.events.iter().filter(|(e, _)| e.kind == EventKind::CacheBroken) {
            let slot = match e.cause {
                Some(BreakCause::Expired) => &mut exp,
                Some(BreakCause::ModelChanged) => {
                    model += 1;
                    continue;
                }
                _ => &mut pre,
            };
            if e.cause == Some(BreakCause::Expired) {
                let p = price(&f.model, e.tokens);
                let s = expired_saving(e.tokens, e.cost, p.read / p.input, post);
                let su = if e.cost > 0.0 { s * usd / e.cost } else { 0.0 };
                exp_save_eq += s;
                exp_save_usd += su;
                exp_cells.extend(whole(fi, su, s));
            } else {
                pre_cells.extend(whole(fi, usd * avoid, e.cost * avoid));
            }
            slot.0 += usd;
            slot.1 += e.cost;
            slot.2 += 1;
            let expired = e.cause == Some(BreakCause::Expired);
            let gap = if expired { format!("{} min", e.extra / 60) } else { c.l("prefix changed", "prefijo cambiado").to_string() };
            let mut p = ev(f, Some(e.req), gap, e.tokens, 0, *usd);
            if !expired {
                p.label_id = Some("prefix".into());
            }
            slot.3.push(p);
        }
    }
    let _ = model;
    for (rule, (usd, eq, n, mut exs)) in [(Rule::CacheExpired, exp), (Rule::CachePrefix, pre)] {
        if n == 0 {
            continue;
        }
        exs.sort_by(|a, b| b.usd.total_cmp(&a.usd));
        exs.truncate(3);
        let pc = (post * 100.0).round();
        let measured = match (c.lang, n_comp) {
            (Lang::En, 0) => format!("{pc:.0} % of the context, no compactions {} to measure it", c.scope_in()),
            (Lang::Es, 0) => format!("{pc:.0} % del contexto, sin compactaciones {} para medirlo", c.scope_in()),
            (Lang::En, k) => format!("{pc:.0} % of the context, measured in {k} compactions {}", c.scope()),
            (Lang::Es, k) => format!("{pc:.0} % del contexto, medido en {k} compactaciones {}", c.scope()),
        };
        let (title, why, action) = if rule == Rule::CacheExpired {
            (
                match c.lang {
                    Lang::En => format!("{n} expired caches: the whole context was written again"),
                    Lang::Es => format!("{n} cachés caducadas: se volvió a escribir el contexto entero"),
                },
                match c.lang {
                    Lang::En => format!("After a pause longer than the cache lifetime (5 min or 1 h), the next request rewrites the whole context instead of reading it. The saving is that extra cost minus what compacting before the pause would cost (reading the context once and writing a summary of ≈{measured})."),
                    Lang::Es => format!("Tras una pausa más larga que la vida de la caché (5 min o 1 h), la siguiente petición reescribe el contexto entero en vez de leerlo. El ahorro es ese sobrecoste menos lo que costaría compactar antes de la pausa (leer el contexto una vez y escribir un resumen de ≈{measured})."),
                },
                c.l(
                    "Come back before the cache expires, compact (/compact) or start a new session before a long pause, and lower the auto-compact threshold so the context you leave idle is small.",
                    "Vuelve antes de que caduque, compacta (/compact) o abre sesión nueva antes de una pausa larga, y baja el umbral de auto-compact para que lo que dejas parado sea pequeño.",
                )
                .to_string(),
            )
        } else {
            (
                match c.lang {
                    Lang::En => format!("{n} caches broken because the prefix changed"),
                    Lang::Es => format!("{n} cachés rotas porque cambió el prefijo"),
                },
                c.l(
                    "The cache was written again without a pause or a model change. The transcript does not say what changed; usual causes: an MCP server connecting or disconnecting, tools or permissions changed mid-session, CLAUDE.md or memory edited, effort or settings switched.",
                    "La caché se reescribió sin pausa ni cambio de modelo. El transcript no dice qué cambió; causas habituales: un MCP que se conecta o desconecta, herramientas o permisos que cambian a mitad de sesión, CLAUDE.md o la memoria editados, esfuerzo o ajustes cambiados.",
                )
                .to_string(),
                c.l(
                    "Keep MCP servers, tools and instructions stable during a session; make those changes between sessions.",
                    "Mantén estables los MCP, herramientas e instrucciones durante una sesión; haz esos cambios entre sesiones.",
                )
                .to_string(),
            )
        };
        let case = if rule == Rule::CacheExpired { "expired" } else { "prefix" };
        // "After" (C11) for those broken by prefix: the part that cannot be avoided remains (`prefix_avoidable`).
        let (save_usd, save_eq) = if rule == Rule::CacheExpired { (exp_save_usd, exp_save_eq) } else { (usd * avoid, eq * avoid) };
        c.push(rule, case, save_usd, Some(save_eq), title, why, action, exs);
        if rule == Rule::CacheExpired {
            c.assume("compact", json!({ "pc": pc }));
            c.cells(std::mem::take(&mut exp_cells));
        } else {
            c.assume("prefix", json!({ "avoidPct": avoid }));
            c.cells(std::mem::take(&mut pre_cells));
        }
        c.num("n", n as f64);
        if rule == Rule::CacheExpired {
            c.num("post", post);
            c.num("compactions", n_comp as f64);
            let sc = c.scope_frag(n_comp > 0);
            c.tx("cacheExpired", json!({ "whyV": if n_comp == 0 { "none" } else { "measured" }, "n": n, "nPl": n, "pc": pc, "k": n_comp, "kPl": n_comp, "scope": sc }));
        } else {
            c.tx("cachePrefix", json!({ "n": n, "nPl": n }));
        }
    }
}

/// 8. Sessions with a huge context or very many requests.
fn rule_long(facts: &Facts, c: &mut Ctx) {
    let u = c.u;
    let mut v: Vec<(f64, f64, &FileFacts, usize)> = Vec::new();
    for (fi, f) in facts.files.iter().enumerate() {
        if f.max_context <= u.long_context && f.requests <= u.long_requests {
            continue;
        }
        let (mut usd, mut eq) = (0.0, 0.0);
        for &(ctx, req_eq, req_usd) in &f.reqs {
            if ctx > u.long_context {
                let fr = (ctx - u.long_context) as f64 / ctx as f64;
                usd += req_usd * fr;
                eq += req_eq * fr;
            }
        }
        v.push((usd, eq, f, fi));
    }
    v.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.2.requests.cmp(&a.2.requests)));
    for (usd, eq, f, fi) in v.into_iter().take(u.per_rule) {
        let title = match c.lang {
            Lang::En => format!("Long session ({}): {} of context, {} requests", who_text(c.lang, &who_label(f)), fmt_tok(f.max_context as f64), f.requests),
            Lang::Es => format!("Sesión larga ({}): {} de contexto, {} peticiones", who_text(c.lang, &who_label(f)), fmt_tok(f.max_context as f64), f.requests),
        };
        let why = match c.lang {
            Lang::En => format!("Everything above {} is re-read in every request. The estimate is what was paid above that line.", fmt_tok(u.long_context as f64)),
            Lang::Es => format!("Todo lo que pasa de {} se relee en cada petición. La estimación es lo pagado por encima de esa raya.", fmt_tok(u.long_context as f64)),
        };
        let action = c.l(
            "Open a new session when the topic changes or the context passes the line; memory and state files carry what matters.",
            "Abre otra sesión cuando cambie el tema o el contexto pase la raya; la memoria y los archivos de estado guardan lo importante.",
        );
        let e = vec![ev(f, None, who_label(f), f.max_context, 0, f.usd)];
        c.push(Rule::LongSession, &f.session, usd, Some(eq), title, why, action.into(), e);
        c.at(&format!("session|{}", f.session), &who_label(f), f.usd, f.eq, f.requests, f.max_context);
        c.tx("long", json!({ "who": who_label(f), "ctxTok": f.max_context, "reqs": f.requests, "limTok": u.long_context }));
        c.assume("long", json!({ "limTok": u.long_context }));
        c.cells(whole(fi, usd, eq));
    }
}

/// "claude-opus-5-5" → "Opus 5.5" (for the texts).
pub fn model_name(m: &str) -> String {
    let s = m.strip_prefix("claude-").unwrap_or(m);
    let mut it = s.split('-').filter(|p| !(p.len() >= 8 && p.chars().all(|c| c.is_ascii_digit())));
    let Some(fam) = it.next() else { return m.to_string() };
    let mut name: String = fam.chars().take(1).flat_map(|c| c.to_uppercase()).chain(fam.chars().skip(1)).collect();
    let ver: Vec<&str> = it.collect();
    if !ver.is_empty() {
        name.push(' ');
        name.push_str(&ver.join("."));
    }
    name
}

/// 9. Output and reasoning (what the model GENERATES, ≈ a third of the spend), by agent type and model. The quoted
/// cost is its share of the "Output" + "Reasoning" items of the same view (generating + keeping it in the context
/// afterwards), and it says how much is generation and how much rereads. Saving: reasoning halved if the work is
/// mechanical (or it thinks ≥ `thinking_ratio`× what it writes), a quarter if not; visible output a third shorter.
fn rule_gen(facts: &Facts, c: &mut Ctx) {
    #[derive(Default)]
    struct G {
        o: (f64, f64),
        th: (f64, f64),
        gen: (f64, f64),
        out_t: u64,
        th_t: u64,
        n: u64,
        mech: u64,
        exs: Vec<Evidence>,
        files: Vec<(usize, CatAgg, CatAgg)>,
    }
    let u = c.u;
    let mut groups: HashMap<(String, String), G> = HashMap::new();
    for (fi, f) in facts.files.iter().enumerate() {
        let (o, th) = (f.cat(Cat::Output), f.cat(Cat::Thinking));
        if o.usd + th.usd <= 0.0 {
            continue;
        }
        let g = groups.entry((who_label(f), f.model.clone())).or_default();
        g.files.push((fi, o.clone(), th.clone()));
        g.o.0 += o.usd;
        g.o.1 += o.eq;
        g.th.0 += th.usd;
        g.th.1 += th.eq;
        // Generation cannot exceed the item (period edge: the output enters the next request).
        g.gen.0 += (f.gen_out.1 + f.gen_think.1).min(o.usd + th.usd);
        g.gen.1 += (f.gen_out.0 + f.gen_think.0).min(o.eq + th.eq);
        let vis = f.output.saturating_sub(f.thinking);
        g.out_t += vis;
        g.th_t += f.thinking;
        g.n += 1;
        // Mechanical = the SAME definition as `rule_mech` (many tools and little output per request) or a mechanical
        // agent type; C11: it used to take just 12 tools and almost every "obrero" came out mechanical.
        let out_per = vis / f.requests.max(1);
        if (f.agent.is_some() && f.tool_calls() >= u.mech_tool_calls && out_per < u.mech_output_per_req) || matches!(f.agent.as_deref(), Some("peon") | Some("Explore")) {
            g.mech += 1;
        }
        let mut e = ev(f, None, match c.lang {
            Lang::En => format!("output {} / thinking {}", fmt_tok(vis as f64), fmt_tok(f.thinking as f64)),
            Lang::Es => format!("salida {} / razonamiento {}", fmt_tok(vis as f64), fmt_tok(f.thinking as f64)),
        }, vis + f.thinking, 0, o.usd + th.usd);
        e.label_id = Some("gen".into());
        e.lp = [("outTok".to_string(), json!(vis)), ("thinkTok".to_string(), json!(f.thinking))].into_iter().collect();
        g.exs.push(e);
    }
    let mut v: Vec<_> = groups.into_iter().collect();
    v.sort_by(|a, b| (b.1.o.0 + b.1.th.0).total_cmp(&(a.1.o.0 + a.1.th.0)).then(a.0.cmp(&b.0)));
    for ((who, model), mut g) in v.into_iter().take(u.per_rule) {
        let (usd, eq) = (g.o.0 + g.th.0, g.o.1 + g.th.1);
        if c.total_usd <= 0.0 || usd < 0.03 * c.total_usd {
            continue;
        }
        // The main thread has no agent definition: its tip is to lower the session effort and delegate.
        let main = who == "main";
        let mech = !main && g.mech * 2 >= g.n;
        let heavy = g.th_t as f64 >= u.thinking_ratio * g.out_t.max(1) as f64 && g.th_t >= u.thinking_min;
        let opus = model.contains("opus");
        // "After" (C11). ASSUMPTIONS (not measured; adjustable in Thresholds): effort low removes `think_cut_low` of the
        // reasoning (mechanical, or thinking ≥ `thinking_ratio`× what it writes), medium `think_cut_medium`; asking for
        // answers ≤ 20 lines removes `out_cut` of the visible output. Mechanical on Opus: also, everything at the
        // cheaper model's output price (`cheaper_model`, `price` table): Opus 5.5 → Sonnet 5.5 = $10/20 per M.
        let th_cut = if mech || heavy { u.think_cut_low } else { u.think_cut_medium };
        let pr = if mech && opus { price(cheaper_model(&model), 0).output / price(&model, 0).output } else { 1.0 };
        let keep_th = (1.0 - th_cut) * pr;
        let keep_o = (1.0 - u.out_cut) * pr;
        let (su, se) = (g.th.0 * (1.0 - keep_th) + g.o.0 * (1.0 - keep_o), g.th.1 * (1.0 - keep_th) + g.o.1 * (1.0 - keep_o));
        let cells: Vec<Cell> = g
            .files
            .iter()
            .flat_map(|(fi, o, th)| [cell(*fi, Cat::Output, o.usd * (1.0 - keep_o), o.eq * (1.0 - keep_o), true), cell(*fi, Cat::Thinking, th.usd * (1.0 - keep_th), th.eq * (1.0 - keep_th), true)])
            .collect();
        g.exs.sort_by(|a, b| b.usd.total_cmp(&a.usd));
        g.exs.truncate(3);
        let mn = model_name(&model);
        let gen_share = if usd > 0.0 { (g.gen.0 / usd).min(1.0) } else { 0.0 };
        let n = g.n;
        let title = match c.lang {
            Lang::En if main => format!("The main thread on {mn} generates {} of output and {} of thinking ({})", fmt_tok(g.out_t as f64), fmt_tok(g.th_t as f64), pl(c.lang, n, ("session", "sessions"), ("", ""))),
            Lang::Es if main => format!("El hilo principal en {mn} genera {} de salida y {} de razonamiento ({})", fmt_tok(g.out_t as f64), fmt_tok(g.th_t as f64), pl(c.lang, n, ("", ""), ("sesión", "sesiones"))),
            Lang::En => format!("«{who}» on {mn} generates {} of output and {} of thinking ({})", fmt_tok(g.out_t as f64), fmt_tok(g.th_t as f64), pl(c.lang, n, ("file", "files"), ("", ""))),
            Lang::Es => format!("«{who}» en {mn} genera {} de salida y {} de razonamiento ({})", fmt_tok(g.out_t as f64), fmt_tok(g.th_t as f64), pl(c.lang, n, ("", ""), ("fichero", "ficheros"))),
        };
        let (gs, rs) = (fmt_pct(gen_share), fmt_pct(1.0 - gen_share));
        let why = match c.lang {
            Lang::En => format!(
                "It is billed at output price (5× the input). Of its cost, {gs} is generating it and {rs} is re-reading it in the following requests{}.",
                if mech { " (mechanical work)" } else { "" }
            ),
            Lang::Es => format!(
                "Se cobra a precio de salida (5× la entrada). De su coste, el {gs} es generarlo y el {rs} releerlo en las peticiones siguientes{}.",
                if mech { " (trabajo mecánico)" } else { "" }
            ),
        };
        let action = match (c.lang, mech, opus) {
            _ if main => c.l(
                "In the main thread: lower the session effort for routine work (/effort medium or low), delegate long reads and command runs to a cheaper subagent, and ask for short answers (≤ 20 lines).",
                "En el hilo principal: baja el esfuerzo de la sesión para lo rutinario (/effort medium o low), delega las lecturas y los comandos largos a un subagente más barato y pide respuestas cortas (≤ 20 líneas).",
            )
            .to_string(),
            (Lang::En, true, true) => format!("Set effort: low and model: sonnet (or haiku) in the definition of «{who}», and ask it for reports of ≤ 20 lines."),
            (Lang::Es, true, true) => format!("Pon effort: low y model: sonnet (o haiku) en la definición de «{who}», y pídele informes de ≤ 20 líneas."),
            (Lang::En, true, false) => format!("Set effort: low in the definition of «{who}» and ask it for reports of ≤ 20 lines."),
            (Lang::Es, true, false) => format!("Pon effort: low en la definición de «{who}» y pídele informes de ≤ 20 líneas."),
            (Lang::En, false, _) => format!("Ask «{who}» for shorter answers (≤ 20 lines, no code or whole files pasted back, edits instead of rewrites) and use effort: medium for routine work."),
            (Lang::Es, false, _) => format!("Pide a «{who}» respuestas más cortas (≤ 20 líneas, sin pegar código ni ficheros enteros, editar en vez de reescribir) y effort: medium para lo rutinario."),
        };
        let key = format!("gen|{who}|{model}");
        c.push(Rule::Output, &key, su, Some(se), title, why, action, g.exs);
        c.at(&key, &format!("{who} · {mn}"), usd, eq, n, g.out_t + g.th_t);
        if let Some(x) = c.out.last_mut() {
            // "Opus 5.5" is a name, not a decimal.
            x.title = x.title.replace(&es_decimals(&mn), &mn);
        }
        c.num("outT", g.out_t as f64);
        c.num("thinkT", g.th_t as f64);
        c.num("files", n as f64);
        c.num("genShare", gen_share);
        c.num("genUsd", g.gen.0);
        c.num("genEq", g.gen.1);
        let av = match (main, mech, opus) { (true, ..) => "main", (_, true, true) => "mechOpus", (_, true, false) => "mech", _ => "other" };
        c.tx("gen", json!({ "actionV": av, "titleV": if main { "main" } else { "agent" }, "who": who, "mn": mn, "outTok": g.out_t, "thinkTok": g.th_t, "n": n, "nPl": n, "gsPct": gen_share, "rsPct": 1.0 - gen_share,
            "whyV": if mech { "mech" } else { "plain" }, "nMainPl": n }));
        let cheap = if pr < 1.0 { model_name(cheaper_model(&model)) } else { String::new() };
        c.assume(if pr < 1.0 { "genCheap" } else { "gen" }, json!({ "thinkPct": th_cut, "outPct": u.out_cut, "model": cheap }));
        c.cells(cells);
    }
}

/// 10. Large history on disk.
fn rule_disk(facts: &Facts, c: &mut Ctx) {
    let Some(b) = facts.history_bytes else { return };
    let gb = b as f64 / 1e9;
    if gb < c.u.disk_gb {
        return;
    }
    let title = match c.lang {
        Lang::En => format!("{gb:.1} GB of session history on disk"),
        Lang::Es => format!("{gb:.1} GB de historial de sesiones en disco"),
    };
    let why = c.l(
        "Claude Code keeps every transcript under projects/. It does not cost tokens, but it fills the disk and slows down scans.",
        "Claude Code guarda cada transcript en projects/. No cuesta tokens, pero llena el disco y hace más lentos los escaneos.",
    );
    let action = c.l(
        "Set cleanupPeriodDays in settings.json (for example 30) so old transcripts are deleted.",
        "Pon cleanupPeriodDays en settings.json (por ejemplo 30) para que se borren los transcripts viejos.",
    );
    let e = vec![Evidence { label: "projects/".into(), tokens: 0, usd: 0.0, ..Default::default() }];
    c.push(Rule::Disk, "disk", 0.0, Some(0.0), title, why.into(), action.into(), e);
    c.tx("disk", json!({ "gbDec": gb }));
}

#[cfg(test)]
#[path = "advice_tests.rs"]
mod tests;
