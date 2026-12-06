use super::*;
use serde_json::json;
use std::io::Write;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("consumption").join("fixtures").join(name)
}

const FIXTURES: [&str; 2] = ["agent-reading.jsonl", "agent-search.jsonl"];

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("orch-consumption-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Assistant request with usage.
#[allow(clippy::too_many_arguments)]
fn asst(id: &str, ts: &str, model: &str, inp: u64, cc: u64, cr: u64, out: u64, content: Value) -> String {
    json!({"type":"assistant","timestamp":ts,"message":{"id":id,"model":model,"content":content,
        "usage":{"input_tokens":inp,"cache_creation_input_tokens":cc,"cache_read_input_tokens":cr,"output_tokens":out,
        "cache_creation":{"ephemeral_5m_input_tokens":0,"ephemeral_1h_input_tokens":cc},
        "output_tokens_details":{"thinking_tokens":out/4}}}})
    .to_string()
}

fn user_result(ts: &str, id: &str, chars: usize) -> String {
    json!({"type":"user","timestamp":ts,"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":id,"content":"y".repeat(chars)}]}}).to_string()
}

fn read_call(id: &str, path: &str) -> Value {
    json!([{"type":"tool_use","id":id,"name":"Read","input":{"file_path":path}}])
}

/// JSON equality with tolerance on numbers (serde_json does not round-trip an f64 bit for bit).
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0)
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w))),
        _ => a == b,
    }
}

fn feed_all(a: &mut Analysis, lines: &[String]) {
    for l in lines {
        assert!(a.feed_line(l));
    }
}

// (a) The sum of usage per request is the same as tokens.rs gives.
#[test]
fn usage_same_as_tokens_rs() {
    for f in FIXTURES {
        let p = fixture(f);
        let a = analyze_file(&p).unwrap();
        let s = a.summary(5);
        let t = crate::tokens::session_tokens(&p, false);
        assert!(s.requests >= 3, "{f}: pocas peticiones");
        assert_eq!(
            (s.usage.input, s.usage.output, s.usage.cache_read, s.usage.cache_create, s.usage.thinking),
            (t.input, t.output, t.cache_read, t.cache_create, t.thinking),
            "{f}"
        );
        assert_eq!(a.bad_lines, 0);
    }
}

// (b) Σ t of blocks (base and outputs included) matches the context of the last request.
#[test]
fn blocks_add_up_to_the_context() {
    for f in FIXTURES {
        let a = analyze_file(&fixture(f)).unwrap();
        assert_eq!(a.seg, 0, "{f}: no compaction");
        let s = a.summary(5);
        let att = a.attributed_tokens(0);
        let last = s.last_context;
        // Exact when counting what shrank; and ±5 % without counting it.
        assert_eq!(att, last + a.shrink, "{f}");
        let dev = (att as f64 - last as f64).abs() / last as f64;
        assert!(dev <= 0.05, "{f}: deviation {dev:.3}");
        let has = |c: Cat| s.cats.iter().any(|x| x.cat == c && x.t > 0);
        assert!(has(Cat::Base) && has(Cat::Read) && has(Cat::Output), "{f}: {:?}", s.cats);
        assert!(s.top.iter().all(|b| b.cat != Cat::Base));
        let tot_eq: f64 = s.cats.iter().map(|c| c.eq).sum();
        assert!(tot_eq > 0.0);
        eprintln!(
            "{f}: {} req., base {}, last ctx {last}, shrunk {}, top {:?}",
            s.requests,
            s.base,
            a.shrink,
            s.top.first().map(|b| (&b.tool, b.t, b.eq.round()))
        );
    }
    let s = analyze_file(&fixture("agent-search.jsonl")).unwrap().summary(5);
    assert!(s.cats.iter().any(|x| x.cat == Cat::Search && x.t > 0));
}

// Cost of a block: t·w_write + t·(later requests)·w_read.
#[test]
fn cost_by_rereads() {
    let m = "claude-opus-5-5";
    let mut a = Analysis::new(false);
    let mut l = vec![asst("m1", "2026-11-07T10:00:00Z", m, 10, 20_000, 0, 100, read_call("r1", "src/a.rs"))];
    l.push(user_result("2026-11-07T10:00:01Z", "r1", 40_000));
    // 100 of output + 10 000 of the Read come in.
    l.push(asst("m2", "2026-11-07T10:00:05Z", m, 10, 10_100, 20_000, 50, json!([{"type":"text","text":"ok"}])));
    for i in 3..=6u64 {
        // No new blocks: only the previous output.
        l.push(asst(&format!("m{i}"), "2026-11-07T10:00:09Z", m, 10, 50, 30_100 + (i - 3) * 50, 50, json!([])));
    }
    feed_all(&mut a, &l);
    let s = a.summary(5);
    let b = &s.top[0];
    assert_eq!((b.cat, b.tool.as_deref(), b.detail.as_deref(), b.t), (Cat::Read, Some("Read"), Some("src/a.rs"), 10_000));
    assert_eq!(b.rereads, 4);
    let p = price(m, 0);
    // Write of m2: 10 of input + 10 100 at 1 h.
    let w = (10.0 + 10_100.0 * 2.0) / 10_110.0;
    let expect = 10_000.0 * w + 10_000.0 * 4.0 * (p.read / p.input);
    assert!((b.eq - expect).abs() < 1e-6, "{} vs {expect}", b.eq);
    assert_eq!(s.base, 20_010);
    assert_eq!(a.attributed_tokens(0), s.last_context);
}

// (c) Compaction, expired cache, model change and cold start in a built case.
#[test]
fn compaction_and_cache_events() {
    let m = "claude-opus-5-5";
    let mut a = Analysis::new(false);
    let mut l = vec![asst("m1", "2026-11-07T10:00:00Z", m, 5, 30_000, 0, 100, read_call("r1", "x.rs"))];
    l.push(user_result("2026-11-07T10:00:02Z", "r1", 4000));
    l.push(asst("m2", "2026-11-07T10:00:05Z", m, 5, 1100, 30_000, 100, read_call("r2", "y.rs")));
    // Two hours of nothing: the 1 h cache has expired and everything is rewritten.
    l.push(user_result("2026-11-07T12:00:05Z", "r2", 4000));
    l.push(asst("m3", "2026-11-07T12:00:09Z", m, 5, 32_300, 0, 100, json!([])));
    // Model change right away: it is also rewritten.
    l.push(json!({"type":"user","timestamp":"2026-11-07T12:00:20Z","message":{"role":"user","content":"go on"}}).to_string());
    l.push(asst("m4", "2026-11-07T12:00:25Z", "claude-sonnet-5-5", 5, 32_500, 0, 100, json!([])));
    // Compaction.
    l.push(
        json!({"type":"system","subtype":"compact_boundary","timestamp":"2026-11-07T12:05:00Z",
        "compactMetadata":{"trigger":"auto","preTokens":32_600,"postTokens":9000}})
        .to_string(),
    );
    l.push(json!({"type":"user","isCompactSummary":true,"timestamp":"2026-11-07T12:05:01Z","message":{"role":"user","content":"z".repeat(20_000)}}).to_string());
    l.push(asst("m5", "2026-11-07T12:05:10Z", "claude-sonnet-5-5", 5, 39_000, 0, 100, json!([])));
    feed_all(&mut a, &l);
    let ev: Vec<(EventKind, u32, Option<BreakCause>)> = a.events.iter().map(|e| (e.kind, e.req, e.cause.clone())).collect();
    assert_eq!(
        ev,
        vec![
            (EventKind::ColdStart, 0, None),
            (EventKind::CacheBroken, 2, Some(BreakCause::Expired)),
            (EventKind::CacheBroken, 3, Some(BreakCause::ModelChanged)),
            (EventKind::Compaction, 4, None),
        ]
    );
    let c = a.events.iter().find(|e| e.kind == EventKind::Compaction).unwrap();
    assert_eq!((c.tokens, c.extra), (32_600, 9000));
    let gap = a.events.iter().find(|e| e.cause == Some(BreakCause::Expired)).unwrap().extra;
    assert_eq!(gap, 7200);
    // After compacting: new segment with the rewritten base and the summary.
    assert_eq!(a.requests[4].seg, 1);
    let s = a.summary(5);
    assert!(s.cats.iter().any(|x| x.cat == Cat::Compact && x.t > 0));
    assert_eq!(a.attributed_tokens(1), 39_005);
    // A normal request (m2) is not a broken cache.
    assert!(!a.events.iter().any(|e| e.req == 1));
}

// (d) Processing in two chunks (cutting mid-line and saving the state) == all at once.
#[test]
fn incremental_two_chunks_same_as_whole() {
    for f in FIXTURES {
        let src = std::fs::read(fixture(f)).unwrap();
        let whole = analyze_file(&fixture(f)).unwrap();
        for cut in [src.len() / 3, src.len() / 2 + 7, src.len() - 5] {
            let d = tmp(&format!("inc{cut}"));
            let p = d.join("agent-s.jsonl");
            std::fs::write(&p, &src[..cut]).unwrap();
            let mut a = Analysis::new(true);
            a.feed_file(&p, None).unwrap();
            // As in the index: it is saved and restored.
            let mut a: Analysis = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
            let mut fh = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
            fh.write_all(&src[cut..]).unwrap();
            drop(fh);
            a.feed_file(&p, None).unwrap();
            assert_eq!(a.offset, src.len() as u64);
            let (x, y) = (serde_json::to_value(a.summary(20)).unwrap(), serde_json::to_value(whole.summary(20)).unwrap());
            assert!(same(&x, &y), "{f} cut at {cut}:
{x}
{y}");
            let _ = std::fs::remove_dir_all(&d);
        }
    }
}

// (e) A malformed line is skipped and counted; nothing else changes.
#[test]
fn malformed_line_does_not_break() {
    let src = std::fs::read_to_string(fixture("agent-reading.jsonl")).unwrap();
    let lines: Vec<&str> = src.lines().collect();
    let mid = lines.len() / 2;
    let mut bad = lines[..mid].join("\n");
    bad.push_str("\n{\"type\":\"assistant\",\"message\":{\"usage\":\n\u{0}garbage no json\n");
    bad.push_str(&lines[mid..].join("\n"));
    bad.push('\n');
    let d = tmp("bad");
    let p = d.join("agent-x.jsonl");
    std::fs::write(&p, bad).unwrap();
    let a = analyze_file(&p).unwrap();
    let ok = analyze_file(&fixture("agent-reading.jsonl")).unwrap();
    assert_eq!(a.bad_lines, 2);
    let mut s = serde_json::to_value(a.summary(20)).unwrap();
    s["badLines"] = json!(0);
    assert!(same(&s, &serde_json::to_value(ok.summary(20)).unwrap()));
    // Bytes that are not UTF-8 do not break it either.
    let mut raw = std::fs::read(&p).unwrap();
    raw.extend_from_slice(b"\xff\xfe\n");
    std::fs::write(&p, raw).unwrap();
    assert_eq!(analyze_file(&p).unwrap().bad_lines, 3);
    let _ = std::fs::remove_dir_all(&d);
}

// Scan with index: the second time it reads nothing; when it grows, only the new part; accounts sharing `projects` do not duplicate.
#[test]
fn incremental_scan_with_index() {
    let d = tmp("scan");
    let acc = d.join(".claude");
    let proj = acc.join("projects").join("C--proj");
    let sess = proj.join("11111111-2222-3333-4444-555555555555");
    let subs = sess.join("subagents");
    std::fs::create_dir_all(&subs).unwrap();
    let main = proj.join("11111111-2222-3333-4444-555555555555.jsonl");
    let src = std::fs::read_to_string(fixture("agent-reading.jsonl")).unwrap();
    // The main file has the same lines but without sidechain.
    let main_txt = src.replace("\"isSidechain\":true", "\"isSidechain\":false");
    let half = main_txt.len() / 2;
    std::fs::write(&main, &main_txt.as_bytes()[..half]).unwrap();
    std::fs::copy(fixture("agent-search.jsonl"), subs.join("agent-abc.jsonl")).unwrap();
    std::fs::write(subs.join("agent-abc.meta.json"), r#"{"agentType":"Explore","description":"search"}"#).unwrap();
    let idx = d.join("data").join("consumption").join("index.json");
    let cancel = AtomicBool::new(false);
    // The fixtures have a fixed date (2026-11-04): with a 7-day window the test expired by itself. 100 years.
    const DIAS: u64 = 36_500;
    // Two "accounts" with the same projects folder.
    let dirs = vec![acc.clone(), acc.clone()];
    let mut n = 0;
    let r1 = scan(&dirs, DIAS, &idx, &cancel, |_, _| n += 1);
    assert_eq!((r1.files, r1.main_files, r1.sub_files, r1.files_read), (2, 1, 1, 2));
    assert_eq!(n, 2);
    assert!(r1.by_who.iter().any(|w| w.0 == "sub:Explore"));
    let r2 = scan(&dirs, DIAS, &idx, &cancel, |_, _| {});
    assert_eq!(r2.files_read, 0);
    assert!(same(&serde_json::to_value(&r2.cats).unwrap(), &serde_json::to_value(&r1.cats).unwrap()));
    // The main file grows: only what was added is read.
    let mut fh = std::fs::OpenOptions::new().append(true).open(&main).unwrap();
    fh.write_all(&main_txt.as_bytes()[half..]).unwrap();
    drop(fh);
    let r3 = scan(&dirs, DIAS, &idx, &cancel, |_, _| {});
    assert_eq!(r3.files_read, 1);
    assert!(r3.bytes_read < main_txt.len() as u64);
    let direct = analyze_file(&main).unwrap().summary(5);
    let sub = analyze_file(&subs.join("agent-abc.jsonl")).unwrap().summary(5);
    assert_eq!(r3.requests, direct.requests + sub.requests);
    assert!(direct.requests >= 3);
    let eq3: f64 = r3.cats.iter().map(|c| c.eq).sum();
    let eqd: f64 = direct.cats.iter().chain(sub.cats.iter()).map(|c| c.eq).sum();
    assert!((eq3 - eqd).abs() < 1e-6 * eqd.max(1.0), "{eq3} vs {eqd}");
    // Session report with its subagents.
    let rep = session_report(&main, 10).unwrap();
    assert_eq!(rep.subagents.len(), 1);
    assert_eq!(rep.subagents[0].who.agent_type.as_deref(), Some("Explore"));
    assert_eq!(rep.context_line.len() as u64, direct.requests);
    // The index stores no content: the fixtures' padding (long "xxxx…") is not there.
    let txt = std::fs::read_to_string(&idx).unwrap();
    assert!(!txt.contains(&"x".repeat(81)));
    // Cancelled: processes nothing.
    cancel.store(true, Ordering::Relaxed);
    assert!(scan(&dirs, DIAS, &idx, &cancel, |_, _| {}).cancelled);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn prices_per_model() {
    let o = price("claude-opus-5-5[1m]", 0);
    assert_eq!((o.input, o.read, o.output), (4.0, 0.20, 20.0));
    assert_eq!((o.write_5m, o.write_1h), (5.0, 8.0));
    assert_eq!(price("claude-fable-5-1", 0).read, 0.25);
    assert_eq!(price("claude-fable-5", 0).read, 1.0);
    assert_eq!(price("claude-sonnet-5-5", 0).input, 2.0);
    assert_eq!(price("claude-haiku-5-5", 50_000).input, 0.10);
    assert_eq!(price("claude-haiku-5-5", 150_000).input, 0.50);
    assert_eq!(price("claude-haiku-4-5-20251001", 0).input, 1.0);
}

/// Real measurement: `cargo test --bin orchestra real_usage_7_days -- --ignored --nocapture`.
/// Index in %TEMP% (does not touch Orchestra's data). Only reads ~/.claude*.
/// Weight table pinned against the `claude-api` skill (shared/prompt-caching.md § Economics and models.md, 2026-11-07):
/// cache read 0.1× input except Opus 5.5 (0.05×) and Fable 5.1 (0.025×); write 1.25× (5 min) and 2× (1 h);
/// output 5× input. If a price changes, this test has to change together with the table.
#[test]
fn official_weights_table() {
    let table: &[(&str, f64, f64)] = &[
        // (model, input $/M, read / input)
        ("claude-opus-5-5", 4.0, 0.05),
        ("claude-opus-5", 5.0, 0.1),
        ("claude-opus-4-8", 5.0, 0.1),
        ("claude-opus-4-7", 5.0, 0.1),
        ("claude-opus-4-6", 5.0, 0.1),
        ("claude-sonnet-5-5", 2.0, 0.1),
        ("claude-sonnet-5", 2.0, 0.1),
        ("claude-sonnet-4-6", 3.0, 0.1),
        ("claude-haiku-5-5", 0.10, 0.1),
        ("claude-haiku-4-5", 1.0, 0.1),
        ("claude-fable-5-1", 10.0, 0.025),
        ("claude-fable-5", 10.0, 0.1),
    ];
    for &(m, input, r) in table {
        let p = price(m, 0);
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(close(p.input, input), "{m}: input {} ≠ {input}", p.input);
        assert!(close(p.read / p.input, r), "{m}: read {}× ≠ {r}×", p.read / p.input);
        assert!(close(p.write_5m / p.input, 1.25) && close(p.write_1h / p.input, 2.0), "{m}: escritura");
        assert!(close(p.output / p.input, 5.0), "{m}: output {}× ≠ 5×", p.output / p.input);
    }
}

#[test]
#[ignore]
fn real_usage_7_days() {
    let dirs: Vec<PathBuf> = crate::accounts::scan().into_iter().map(|p| PathBuf::from(p.dir)).collect();
    let idx = std::env::temp_dir().join("orch-consumption-real").join("index.json");
    let _ = std::fs::remove_file(&idx);
    let cancel = AtomicBool::new(false);
    let r = scan(&dirs, 7, &idx, &cancel, |_, _| {});
    // 7-day global view with a warm index: scan + JSON that goes to the UI.
    let t_view = std::time::Instant::now();
    let r2 = scan(&dirs, 7, &idx, &cancel, |_, _| {});
    let json_len = serde_json::to_string(&r2).unwrap().len();
    let view_ms = t_view.elapsed().as_millis();
    eprintln!("GLOBAL VIEW 7 days (warm index): {view_ms} ms · JSON {:.1} KB · {} hours · {} projects · pruned {}",
        json_len as f64 / 1e3, r2.by_hour.len(), r2.by_project.len(), r2.pruned);
    assert!(view_ms < 2000, "vista global {view_ms} ms ≥ 2 s");
    let tot: f64 = r.cats.iter().map(|c| c.usd).sum();
    let tot_eq: f64 = r.cats.iter().map(|c| c.eq).sum();
    eprintln!(
        "accounts {} · files {} ({} main, {} subagents) · {:.2} GB read · {} ms · 2nd pass {} ms ({} read) · index {:.1} MB · bad lines {}",
        dirs.len(), r.files, r.main_files, r.sub_files, r.bytes_read as f64 / 1e9, r.elapsed_ms, r2.elapsed_ms, r2.files_read,
        r.index_bytes as f64 / 1e6, r.bad_lines
    );
    eprintln!(
        "requests {} · usage: input {} · write {} (5m {} / 1h {}) · read {} · output {} (thinking {})",
        r.requests, r.usage.input, r.usage.cache_create, r.usage.cache_5m, r.usage.cache_1h, r.usage.cache_read, r.usage.output, r.usage.thinking
    );
    eprintln!("total cost: {:.1} M eq · {:.0} USD at API price · context shrunk without compacting {}", tot_eq / 1e6, tot, r.shrink);
    let mut cats = r.cats.clone();
    cats.sort_by(|a, b| b.usd.total_cmp(&a.usd));
    for c in &cats {
        eprintln!(
            "  {:<13} {:>5.1} %  t {:>12}  bloques {:>8}  {:>8.1} M eq",
            format!("{:?}", c.cat), 100.0 * c.usd / tot, c.t, c.count, c.eq / 1e6
        );
    }
    eprintln!("base media: principal {} · subagente {}", r.base_mean_main, r.base_mean_sub);
    eprintln!(
        "events: compactions {} · broken cache {} (expired {}, model {}, prefix {}) · cold starts {}",
        r.compactions, r.cache_breaks, r.break_causes.0, r.break_causes.1, r.break_causes.2, r.cold_starts
    );
    for w in r.by_who.iter().take(8) {
        eprintln!("  who {:<22} {:>5.1} %  req. {}", w.0, 100.0 * w.2 / tot, w.3);
    }
    for m in r.by_model.iter().take(6) {
        eprintln!("  modelo {:<24} {:>5.1} %  pet. {}", m.0, 100.0 * m.2 / tot, m.3);
    }
    for b in r.top.iter().take(5) {
        eprintln!(
            "  top {:?} {} {:?} · {} tok · relecturas {} · {:.2} M eq · {:.2} USD · {}",
            b.cat, b.tool.as_deref().unwrap_or("-"), b.detail.as_deref().unwrap_or(""), b.t, b.rereads, b.eq / 1e6, b.usd,
            b.who.as_deref().unwrap_or("")
        );
    }
}

#[test]
fn index_pruning_by_age_and_deletions() {
    let d = tmp("prune");
    let alive = d.join("alive.jsonl");
    let old = d.join("old.jsonl");
    std::fs::write(&alive, "").unwrap();
    std::fs::write(&old, "").unwrap();
    let now = 1_800_000_000u64;
    let entry = |mtime: u64| IndexEntry { size: 0, mtime, who: Who::default(), analysis: Analysis::new(false) };
    let mut idx = Index { version: INDEX_VERSION, files: HashMap::new() };
    idx.files.insert(alive.to_string_lossy().into_owned(), entry(now - 3 * 86400));
    idx.files.insert(old.to_string_lossy().into_owned(), entry(now - 91 * 86400));
    idx.files.insert(d.join("deleted.jsonl").to_string_lossy().into_owned(), entry(now));
    // Exactly at the 90-day limit it stays.
    let edge = d.join("edge.jsonl");
    std::fs::write(&edge, "").unwrap();
    idx.files.insert(edge.to_string_lossy().into_owned(), entry(now - 90 * 86400));
    assert_eq!(prune_index(&mut idx, now, INDEX_MAX_AGE_DAYS), 2);
    let mut keys: Vec<&String> = idx.files.keys().collect();
    keys.sort();
    assert_eq!(keys, vec![&alive.to_string_lossy().into_owned(), &edge.to_string_lossy().into_owned()]);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn scan_prunes_and_splits_by_hour_and_project() {
    let d = tmp("prune-scan");
    let acc = d.join(".claude");
    let proj = acc.join("projects").join("C--proj");
    std::fs::create_dir_all(&proj).unwrap();
    let main = proj.join("11111111-2222-3333-4444-555555555555.jsonl");
    let src = std::fs::read_to_string(fixture("agent-reading.jsonl")).unwrap().replace("\"isSidechain\":true", "\"isSidechain\":false");
    std::fs::write(&main, &src).unwrap();
    let idx_path = d.join("index.json");
    let cancel = AtomicBool::new(false);
    // The fixtures are from November 2026: with 3650 days all their requests come in.
    let r = scan(&[acc.clone()], 3650, &idx_path, &cancel, |_, _| {});
    let direct = analyze_file(&main).unwrap();
    let bill: f64 = direct.requests.iter().map(|q| q.bill().1).sum();
    // The hours come from the same attributed cost as the categories (a single total); ≈ bill ±5 %.
    let hours: f64 = r.by_hour.iter().map(|h| h.2).sum();
    assert!(bill > 0.0 && (hours - r.total.1).abs() < 1e-9, "{hours} vs {}", r.total.1);
    assert!((hours - bill).abs() / bill < 0.05, "{hours} vs {bill}");
    assert_eq!(r.by_project.len(), 1);
    assert_eq!(r.by_project[0].0, "C--proj");
    assert_eq!(r.by_project[0].3, direct.requests.len() as u64);
    // Bill ≈ cost attributed by blocks (same money, another split).
    let cats: f64 = r.cats.iter().map(|c| c.usd).sum();
    assert!((cats - bill).abs() / bill < 0.05, "bloques {cats} vs factura {bill}");
    // An old entry of another file in the index is pruned when scanning.
    let mut idx = load_index(&idx_path);
    let other = d.join("other.jsonl");
    std::fs::write(&other, "").unwrap();
    idx.files.insert(other.to_string_lossy().into_owned(), IndexEntry { size: 0, mtime: 1, who: Who::default(), analysis: Analysis::new(false) });
    save_index(&idx_path, &idx).unwrap();
    let r2 = scan(&[acc.clone()], 3650, &idx_path, &cancel, |_, _| {});
    assert_eq!(r2.pruned, 1);
    assert_eq!(r2.files_read, 0);
    assert_eq!(load_index(&idx_path).files.len(), 1);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn scan_at_low_priority_and_restores_it() {
    let d = tmp("prio");
    let acc = d.join(".claude");
    let proj = acc.join("projects").join("C--p");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::copy(fixture("agent-reading.jsonl"), proj.join("11111111-2222-3333-4444-555555555555.jsonl")).unwrap();
    let before = LowPriority::current();
    let mut during = i32::MIN;
    let cancel = AtomicBool::new(false);
    scan(&[acc], 3650, &d.join("index.json"), &cancel, |_, _| during = LowPriority::current());
    if cfg!(windows) {
        assert_eq!(during, -1, "THREAD_PRIORITY_BELOW_NORMAL during the scan");
    }
    assert_eq!(LowPriority::current(), before, "when done it goes back to the previous priority");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn project_of_a_path() {
    assert_eq!(project_of(Path::new(r"C:\Users\x\.claude\projects\E--app\s.jsonl")), "E--app");
    assert_eq!(project_of(Path::new(r"C:\Users\x\.claude\projects\E--app\s\subagents\agent-a.jsonl")), "E--app");
    assert_eq!(project_of(Path::new(r"C:\other\s.jsonl")), "");
}

/// Tips and report with the real 7-day data. The report is written to %TEMP%\orch-consumption-real\ (never into the repo).
/// `cargo test --release --bin orchestra real_tips_7_days -- --ignored --nocapture`
#[test]
#[ignore]
fn real_tips_7_days() {
    let dirs: Vec<PathBuf> = crate::accounts::scan().into_iter().map(|p| PathBuf::from(p.dir)).collect();
    let idx = std::env::temp_dir().join("orch-consumption-real").join("index.json");
    let t0 = std::time::Instant::now();
    let opts = AdviceOpts { lang: "es".into(), ..Default::default() };
    let cancel = AtomicBool::new(false);
    let (rep, mut facts) = scan_full(&dirs, 7, &idx, &cancel, |_, _| {});
    facts.history_bytes = Some(history_bytes(&dirs));
    let advice = opts.run(&facts);
    let ms = t0.elapsed().as_millis();
    let total = facts.total_usd();
    let cats: f64 = rep.cats.iter().map(|c| c.usd).sum();
    assert!((total - cats).abs() / cats < 1e-9, "a single total: facts {total} vs categories {cats}");
    eprintln!("TIPS: {} in {ms} ms · total {:.0} USD · history {:.1} GB", advice.len(), total, facts.history_bytes.unwrap() as f64 / 1e9);
    for a in advice.iter().take(30) {
        eprintln!("  [{:?}] {:<5} {} · saving {:.1} % ({:.1} M eq)", a.severity, format!("{:?}", a.rule), a.title, a.save_pct * 100.0, a.save_eq / 1e6);
    }
    let env = report_env(&dirs);
    let user = std::env::var("USERNAME").unwrap_or_default().to_lowercase();
    for (d, name) in [(report::Detail::Summary, "report_summary.md"), (report::Detail::Full, "report_full.md")] {
        let md = report::markdown(&facts, &rep, &advice, &env, advice::Lang::Es, d);
        let low = md.to_lowercase();
        assert!(user.len() < 3 || !low.contains(&user), "{name}: the user name shows");
        assert!(!low.contains("users\\") && !low.contains("users/"), "{name}: a home folder shows");
        assert!(!md.contains(".jsonl"), "{name}: a transcript path shows");
        let sections: Vec<&str> = md.lines().filter(|l| l.starts_with("## ")).collect();
        eprintln!("REPORT {name}: {} bytes ≈ {} tokens · sections: {}", md.len(), md.len().div_ceil(4), sections.join(" | "));
        let _ = std::fs::write(idx.with_file_name(name), &md);
    }
}

#[test]
fn only_account_transcripts_are_opened() {
    let tmp = std::env::temp_dir().join(format!("orch-consumption-acc-{}", std::process::id()));
    let acc = tmp.join("acc");
    let proj = acc.join("projects").join("C--x");
    std::fs::create_dir_all(&proj).unwrap();
    let ok = proj.join("s.jsonl");
    std::fs::write(&ok, "").unwrap();
    let outside = tmp.join("other.jsonl");
    std::fs::write(&outside, "").unwrap();
    let not_jsonl = proj.join("s.txt");
    std::fs::write(&not_jsonl, "").unwrap();
    let dirs = vec![acc.clone()];
    assert!(is_account_transcript(&ok, &dirs));
    assert!(!is_account_transcript(&outside, &dirs));
    assert!(!is_account_transcript(&not_jsonl, &dirs));
    assert!(!is_account_transcript(&proj.join("..").join("..").join("..").join("other.jsonl"), &dirs));
    assert!(!is_account_transcript(&proj.join("nope.jsonl"), &dirs));
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn index_folder_migrates_from_legacy_name() {
    // Only the old `consumo/` folder (data dirs from before the English rename): it is renamed and kept.
    let base = tmp("idxmig-old");
    std::fs::create_dir_all(base.join("consumo")).unwrap();
    std::fs::write(base.join("consumo").join("index.json"), "{\"v\":1}").unwrap();
    let p = index_path_in(&base);
    assert_eq!(p, base.join("consumption").join("index.json"));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "{\"v\":1}");
    assert!(!base.join("consumo").exists(), "old folder left behind");
    // Neither folder: the new path, nothing created.
    let empty = tmp("idxmig-none");
    assert_eq!(index_path_in(&empty), empty.join("consumption").join("index.json"));
    assert!(!empty.join("consumo").exists() && !empty.join("consumption").exists());
    // Both present: the new one wins and the old one is not touched.
    let both = tmp("idxmig-both");
    for (d, s) in [("consumo", "old"), ("consumption", "new")] {
        std::fs::create_dir_all(both.join(d)).unwrap();
        std::fs::write(both.join(d).join("index.json"), s).unwrap();
    }
    assert_eq!(std::fs::read_to_string(index_path_in(&both)).unwrap(), "new");
    assert_eq!(std::fs::read_to_string(both.join("consumo").join("index.json")).unwrap(), "old");
    for d in [base, empty, both] {
        let _ = std::fs::remove_dir_all(d);
    }
}
