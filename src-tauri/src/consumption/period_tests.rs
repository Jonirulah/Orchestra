//! A single total per period: every split (category, who, model, project, hour, tips) adds up to the same,
//! and the hourly slicing matches the cost by blocks.
use super::*;
use serde_json::json;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("consumption").join("fixtures").join(name)
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("orch-consumption-per-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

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

/// 3-hour session (10:00 → 12:05 UTC on 7-Nov-2026) with rereads, an expired cache, a model change and a compaction.
fn session_lines(day: &str) -> Vec<String> {
    let m = "claude-opus-5-5";
    let t = |hm: &str| format!("2026-11-{day}T{hm}Z");
    let mut l = vec![asst("m1", &t("10:00:00"), m, 5, 30_000, 0, 400, read_call("r1", "x.rs"))];
    l.push(user_result(&t("10:00:02"), "r1", 40_000));
    l.push(asst("m2", &t("10:00:05"), m, 5, 10_500, 30_000, 300, read_call("r2", "y.rs")));
    l.push(user_result(&t("10:20:00"), "r2", 8000));
    l.push(asst("m2b", &t("10:20:05"), m, 5, 2400, 40_500, 300, read_call("r3", "z.rs")));
    l.push(user_result(&t("12:00:05"), "r3", 4000));
    l.push(asst("m3", &t("12:00:09"), m, 5, 44_300, 0, 100, json!([])));
    l.push(json!({"type":"user","timestamp":t("12:00:20"),"message":{"role":"user","content":"go on"}}).to_string());
    l.push(asst("m4", &t("12:00:25"), "claude-sonnet-5-5", 5, 44_500, 0, 100, json!([])));
    l.push(
        json!({"type":"system","subtype":"compact_boundary","timestamp":t("12:05:00"),
        "compactMetadata":{"trigger":"auto","preTokens":44_600,"postTokens":9000}})
        .to_string(),
    );
    l.push(json!({"type":"user","isCompactSummary":true,"timestamp":t("12:05:01"),"message":{"role":"user","content":"z".repeat(20_000)}}).to_string());
    l.push(asst("m5", &t("12:05:10"), "claude-sonnet-5-5", 5, 39_000, 0, 100, read_call("r4", "w.rs")));
    l.push(user_result(&t("12:05:20"), "r4", 6000));
    l.push(asst("m6", &t("12:05:30"), "claude-sonnet-5-5", 5, 1600, 39_100, 200, json!([])));
    l
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / a.abs().max(b.abs()).max(1e-12)
}

fn analyzed(lines: &[String]) -> Analysis {
    let mut a = Analysis::new(false);
    for l in lines {
        assert!(a.feed_line(l));
    }
    a
}

/// The cells (cost per hour) add up per category to exactly the same as the cost by blocks, in the built
/// session and in the real fixtures; and the block cost sliced to "everything" is the block cost.
#[test]
fn cells_add_up_to_the_blocks() {
    let mut cases = vec![analyzed(&session_lines("07"))];
    for f in ["agent-reading.jsonl", "agent-search.jsonl"] {
        cases.push(analyze_file(&fixture(f)).unwrap());
    }
    for a in &cases {
        let slow = a.cats_from_blocks();
        let fast = a.slice(0).cats;
        assert_eq!(slow.len(), fast.len());
        for (x, y) in slow.iter().zip(&fast) {
            assert_eq!((x.cat, x.count, x.t), (y.cat, y.count, y.t));
            assert!(rel(x.eq, y.eq) < 1e-9 && rel(x.usd, y.usd) < 1e-9, "{:?}: {} vs {}", x.cat, x.eq, y.eq);
        }
        let ends = a.seg_end();
        for (b, (e, u)) in a.blocks.iter().zip(a.block_costs_in(0)) {
            let (e0, u0) = a.block_cost(b, &ends);
            assert!(rel(e, e0) < 1e-9 && rel(u, u0) < 1e-9);
        }
    }
}

/// Slicing by hours: what came before + what is in the period = everything, in total, per category and in each block;
/// and the split by hours adds up to the total.
#[test]
fn slicing_by_hours_is_additive() {
    let a = analyzed(&session_lines("07"));
    let full = a.slice(0);
    let h12 = 1_794_052_800u64; // 2026-11-07T12:00:00Z
    assert_eq!(h12 % 3600, 0);
    let afternoon = a.slice(h12);
    assert!(afternoon.eq > 0.0 && afternoon.eq < full.eq);
    // What falls in 10-11 h: hours < 12.
    let morning: f64 = full.by_hour.iter().filter(|h| h.0 < h12 / 3600).map(|h| h.1).sum();
    assert!(rel(morning + afternoon.eq, full.eq) < 1e-9);
    assert!(rel(full.by_hour.iter().map(|h| h.1).sum::<f64>(), full.eq) < 1e-9);
    assert!(rel(afternoon.by_hour.iter().map(|h| h.1).sum::<f64>(), afternoon.eq) < 1e-9);
    assert!(rel(afternoon.by_model.iter().map(|m| m.1).sum::<f64>(), afternoon.eq) < 1e-9);
    assert_eq!(afternoon.requests, 4);
    // Each big block: afternoon cost ≤ whole cost; is the Read of x.rs (enters at 10) reread at 12?
    // No: the cache expired but the segment goes on, so it is reread in m3/m4 (before compacting).
    let whole = a.block_costs_in(0);
    let part = a.block_costs_in(h12);
    for ((b, t), p) in a.blocks.iter().zip(&whole).zip(&part) {
        assert!(p.0 <= t.0 + 1e-9, "{:?}", b);
    }
    let x = a.blocks.iter().position(|b| b.detail.as_deref() == Some("x.rs")).unwrap();
    assert!(part[x].0 > 0.0 && part[x].0 < whole[x].0);
    // The one for w.rs (enters at 12:05) costs the same in both.
    let w = a.blocks.iter().position(|b| b.detail.as_deref() == Some("w.rs")).unwrap();
    assert!(rel(part[w].0, whole[w].0) < 1e-9);
}

fn account(d: &Path) -> PathBuf {
    let acc = d.join(".claude");
    let proj_a = acc.join("projects").join("C--proj-a");
    let proj_b = acc.join("projects").join("C--proj-b");
    std::fs::create_dir_all(&proj_a).unwrap();
    std::fs::create_dir_all(&proj_b).unwrap();
    let id = "11111111-2222-3333-4444-555555555555";
    std::fs::write(proj_a.join(format!("{id}.jsonl")), session_lines("07").join("\n") + "\n").unwrap();
    let sub = proj_a.join(id).join("subagents");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(sub.join("agent-a1.jsonl"), std::fs::read_to_string(fixture("agent-reading.jsonl")).unwrap()).unwrap();
    std::fs::write(sub.join("agent-a1.meta.json"), r#"{"agentType":"Explore","description":"search"}"#).unwrap();
    std::fs::write(proj_b.join("99999999-2222-3333-4444-555555555555.jsonl"), session_lines("06").join("\n") + "\n").unwrap();
    acc
}

/// Σ parts = total in every split of the global scan, for several cuts (everything, since 7-Nov, since
/// 12 h on 7-Nov) — and the tips use that same total.
#[test]
fn period_adds_up_in_every_split() {
    let d = tmp("adds-up");
    let acc = account(&d);
    let idx = d.join("index.json");
    let cancel = AtomicBool::new(false);
    let mut totals = Vec::new();
    for since in [1u64, 1_794_009_600, 1_794_052_800] {
        let (r, facts) = scan_period(&[acc.clone()], 3650, Some(since), &idx, &cancel, |_, _| {});
        let (te, tu) = r.total;
        assert!(te > 0.0, "since {since}");
        let sums: Vec<(&str, f64, f64)> = vec![
            ("categories", r.cats.iter().map(|c| c.eq).sum(), r.cats.iter().map(|c| c.usd).sum()),
            ("who", r.by_who.iter().map(|x| x.1).sum(), r.by_who.iter().map(|x| x.2).sum()),
            ("model", r.by_model.iter().map(|x| x.1).sum(), r.by_model.iter().map(|x| x.2).sum()),
            ("project", r.by_project.iter().map(|x| x.1).sum(), r.by_project.iter().map(|x| x.2).sum()),
            ("hours", r.by_hour.iter().map(|x| x.1).sum(), r.by_hour.iter().map(|x| x.2).sum()),
            ("hours per category", r.by_hour_cat.iter().map(|x| x.2).sum(), r.by_hour_cat.iter().map(|x| x.3).sum()),
            ("tips", facts.files.iter().map(|f| f.eq).sum(), facts.total_usd()),
        ];
        for (k, e, u) in sums {
            assert!(rel(e, te) < 0.005 && rel(u, tu) < 0.005, "since {since}: {k} {e} / {u} ≠ total {te} / {tu}");
        }
        // Each hour stacked by category adds up to the same as the hour (stacked columns = column).
        for &(h, e, _, _) in &r.by_hour {
            let sc: f64 = r.by_hour_cat.iter().filter(|x| x.0 == h).map(|x| x.2).sum();
            assert!(rel(sc, e) < 1e-9, "hour {h}: {sc} ≠ {e}");
        }
        let reqs: u64 = r.by_hour.iter().map(|x| x.3).sum();
        assert_eq!(reqs, r.requests);
        assert_eq!(r.by_who.iter().map(|x| x.3).sum::<u64>(), r.requests);
        // The top and the events do not exceed the total.
        assert!(r.top.iter().map(|b| b.eq).sum::<f64>() <= te * 1.000001);
        totals.push((since, te, r.prev_total.0, r.compactions, r.files));
    }
    // Slicing later gives less; and the 12 h cut leaves out the session of the 6th and the morning of the 7th.
    assert!(totals[0].1 > totals[1].1 && totals[1].1 > totals[2].1, "{totals:?}");
    assert_eq!(totals[2].3, 1, "only the compaction of the 7th");
    // Previous period (same hours, just before): since 12 h → [00 h, 12 h) of the 7th = the morning of the 7th.
    let full = analyzed(&session_lines("07")).slice(0).eq;
    let afternoon = analyzed(&session_lines("07")).slice(1_794_052_800).eq;
    // (the previous period depends on the current time: at least the morning of the 7th, at most everything before 12 h)
    assert!(totals[2].2 >= (full - afternoon) * (1.0 - 1e-6), "prev {} vs {}", totals[2].2, full - afternoon);
    assert!(totals[2].2 <= (totals[0].1 - totals[2].1) * (1.0 + 1e-6));
    let _ = std::fs::remove_dir_all(&d);
}

/// REAL data (all accounts): Σ parts = total in every view (today, 7 days, session). Prints figures without paths.
/// `cargo test --release --bin orchestra period_real_data_adds_up -- --ignored --nocapture`
#[test]
#[ignore]
fn period_real_data_adds_up() {
    let dirs: Vec<PathBuf> = crate::accounts::scan().into_iter().map(|p| PathBuf::from(p.dir)).collect();
    let idx = std::env::temp_dir().join("orch-consumption-real").join("index.json");
    let _ = std::fs::create_dir_all(idx.parent().unwrap());
    let cancel = AtomicBool::new(false);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let mut biggest: Option<(f64, String)> = None;
    for (name, days, since) in [("today (since 00 h UTC)", 1u64, Some(now - now % 86400)), ("7 days", 7, None), ("30 days", 30, None)] {
        let t0 = std::time::Instant::now();
        let (r, facts) = scan_period(&dirs, days, since, &idx, &cancel, |_, _| {});
        let (te, tu) = r.total;
        let sums: Vec<(&str, f64, f64)> = vec![
            ("categories", r.cats.iter().map(|c| c.eq).sum(), r.cats.iter().map(|c| c.usd).sum()),
            ("who", r.by_who.iter().map(|x| x.1).sum(), r.by_who.iter().map(|x| x.2).sum()),
            ("model", r.by_model.iter().map(|x| x.1).sum(), r.by_model.iter().map(|x| x.2).sum()),
            ("project", r.by_project.iter().map(|x| x.1).sum(), r.by_project.iter().map(|x| x.2).sum()),
            ("hours", r.by_hour.iter().map(|x| x.1).sum(), r.by_hour.iter().map(|x| x.2).sum()),
            ("tips", facts.files.iter().map(|f| f.eq).sum(), facts.total_usd()),
        ];
        let worst = sums.iter().map(|(_, e, u)| rel(*e, te).max(rel(*u, tu))).fold(0.0, f64::max);
        let main: f64 = r.by_who.iter().filter(|x| x.0 == "main").map(|x| x.2).sum();
        eprintln!(
            "REAL {name}: total {:.1} M eq · {:.2} USD · previous {:.2} USD · {} requests · {} files · {} ms · worst Σ deviation {:.2e} · main {:.1} % · events {:?}",
            te / 1e6, tu, r.prev_total.1, r.requests, r.files, t0.elapsed().as_millis(), worst, 100.0 * main / tu,
            r.event_cost.iter().map(|e| format!("{} {}× {:.2} USD", e.0, e.3, e.2)).collect::<Vec<_>>()
        );
        assert!(worst < 0.005, "{name}: {sums:?} vs {te} / {tu}");
        assert_eq!(r.by_hour.iter().map(|x| x.3).sum::<u64>(), r.requests);
        if days == 7 {
            biggest = facts.files.iter().filter(|f| f.agent.is_none()).max_by(|a, b| a.usd.total_cmp(&b.usd)).map(|f| (f.usd, f.session.clone()));
        }
    }
    // Session view: the most expensive main session of the 7 days, with its subagents.
    let (_, path) = biggest.expect("no sessions");
    let (rep, facts) = session_with_facts(Path::new(&path), 10).unwrap();
    let main = rep.main.summary.cats.iter().map(|c| c.usd).sum::<f64>();
    let subs: f64 = rep.subagents.iter().map(|s| s.summary.cats.iter().map(|c| c.usd).sum::<f64>()).sum();
    let total = main + subs;
    eprintln!(
        "REAL most expensive session: {:.2} USD · main {:.1} % · {} subagents {:.1} % · Σ tips {:.2} USD",
        total, 100.0 * main / total, rep.subagents.len(), 100.0 * subs / total, facts.total_usd()
    );
    assert!(rel(facts.total_usd(), total) < 0.005);
}

/// A.4: the cost of each top row is reproduced with its formula t × w + t × n × r (real weights), on 2 rows:
/// z.rs (enters at 12 h on Opus and is reread once on Sonnet: r = 0.1) and x.rs sliced at 12 h (it entered earlier:
/// w = 0; reread in m3 Opus 0.05 and m4 Sonnet 0.1 → r = 0.075).
#[test]
fn cost_formula_reproduces_the_rows() {
    let a = analyzed(&session_lines("07"));
    let row = |since: u64, d: &str| a.top_in(since, 50).into_iter().find(|b| b.detail.as_deref() == Some(d)).unwrap();
    let z = row(0, "z.rs");
    let t = z.t as f64;
    assert!((z.eq - (t * z.w + t * z.n as f64 * z.r)).abs() < 1e-6 * z.eq, "{z:?}");
    assert_eq!(z.n, 1);
    assert!((z.r - 0.1).abs() < 1e-12, "r {}", z.r);
    assert!((z.w - 2.0).abs() < 0.001, "w {}", z.w);
    let x = row(1_794_052_800, "x.rs");
    let t = x.t as f64;
    assert!((x.eq - (t * x.w + t * x.n as f64 * x.r)).abs() < 1e-6 * x.eq, "{x:?}");
    assert_eq!((x.w, x.n), (0.0, 2));
    assert!((x.r - 0.075).abs() < 1e-12, "r {}", x.r);
}

/// TOOL: writes `src/lib/fixtures/consumption_fixture.json` (global scan of the built account and the view of
/// its main session) so the UI tests check Σ parts = total with data that comes from Rust.
/// `cargo test --bin orchestra export_fixture_ts -- --ignored`
#[test]
#[ignore]
fn export_fixture_ts() {
    let d = tmp("fixture");
    let acc = account(&d);
    let cancel = AtomicBool::new(false);
    let (mut scan, facts) = scan_period(&[acc.clone()], 3650, Some(1), &d.join("index.json"), &cancel, |_, _| {});
    let main = acc.join("projects").join("C--proj-a").join("11111111-2222-3333-4444-555555555555.jsonl");
    let (mut sess, sfacts) = session_with_facts(&main, 10).unwrap();
    // C9: with tips (from the real session "agent-reading" as a subagent) and origins, for the UI invariants.
    let run = |l: &str| AdviceOpts { lang: l.into(), ..Default::default() };
    scan.advice = run("es").run(&facts);
    advice::cover_origins(&mut scan.origins, &facts, &scan.advice);
    sess.advice = run("es").run(&sfacts);
    advice::cover_origins(&mut sess.origins, &sfacts, &sess.advice);
    scan.advice_total = advice::total_saving(&facts, &scan.advice);
    sess.advice_total = advice::total_saving(&sfacts, &sess.advice);
    let json = serde_json::to_string_pretty(&json!({ "scan": scan, "session": sess })).unwrap();
    let json = json.replace(&acc.to_string_lossy().replace('\\', "\\\\"), "C:\\\\Users\\\\demo\\\\.claude");
    assert!(!json.contains("Temp") && !json.contains("orch-consumption"), "path not masked");
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("src").join("lib").join("fixtures").join("consumption_fixture.json");
    std::fs::write(&out, json + "\n").unwrap();
    let _ = std::fs::remove_dir_all(&d);
}

/// C10: the Δ % is only valid if the previous period is whole. With a 10-year period there is no data from before the
/// previous one → incomplete; with 1 day since the last hour of data, there is → complete.
#[test]
fn previous_period_complete() {
    let d = tmp("prevcomplete");
    let acc = account(&d);
    let cancel = AtomicBool::new(false);
    let (long_scan, _) = scan_period(&[acc.clone()], 3650, None, &d.join("i1.json"), &cancel, |_, _| {});
    assert!(long_scan.total.0 > 0.0);
    assert!(!long_scan.prev_complete, "10 years: the previous one cannot be whole");
    // An old transcript (outside the 2-day window that is listed) = there was usage before the previous period.
    let old = acc.join("projects").join("C--proj-b").join("99999999-2222-3333-4444-555555555555.jsonl");
    let year = std::time::SystemTime::now() - std::time::Duration::from_secs(365 * 86400);
    std::fs::File::options().write(true).open(&old).unwrap().set_modified(year).unwrap();
    let (short_scan, _) = scan_period(&[acc.clone()], 1, None, &d.join("i2.json"), &cancel, |_, _| {});
    assert!(short_scan.prev_complete, "there is data from before the previous day");
    let _ = std::fs::remove_dir_all(&d);
}
