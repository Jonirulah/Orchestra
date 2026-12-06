//! C9: no figure in a tip may contradict the screen. Invariants on the demo's synthetic account
//! (today, 7 days, session) and on the REAL fixtures (genuine transcripts):
//! (a) saving ≤ cost of the quoted origin ≤ total;
//! (b) Σ savings of the tips with the same origin (or the same card) ≤ that cost; Σ of all ≤ total;
//! (c) what the tip quotes from a "Most expensive blocks" row (times, tokens, cost) = that row;
//! (d) the report repeats Context / Generated / total of the screen in eq, the same number of dates as the chart
//!     and only names models of the period;
//! (e) in the session view the texts say "of the session".
use super::demo_gen::cuenta_demo;
use super::*;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("orch-consumo-inv-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
}

/// 23:00 UTC yesterday, for the test accounts: with the real time, right after midnight "today" had no
/// sessions yet and these tests failed depending on the time (it happened to CI at 00:00:08).
fn test_clock() -> u64 {
    now() / 86400 * 86400 - 3600
}

const TOL: f64 = 1e-9;

fn le(a: f64, b: f64) -> bool {
    a <= b * (1.0 + TOL) + 1e-9
}

fn opts(lang: &str) -> AdviceOpts {
    AdviceOpts { lang: lang.into(), ..Default::default() }
}

/// (a), (b) and (c). `shown` = origins the screen shows ("Most expensive blocks").
pub fn check_advice(tag: &str, facts: &consejos::Facts, shown: &[consejos::Origen], advice: &[consejos::Consejo]) -> Result<(), String> {
    let (tu, te) = (facts.total_usd(), facts.total_eq());
    let all = consejos::origins(facts);
    let mut by_origin: HashMap<&str, (f64, f64, f64, f64)> = HashMap::new();
    let mut by_card: HashMap<&str, (f64, f64, f64, f64)> = HashMap::new();
    let (mut su, mut se) = (0.0, 0.0);
    for a in advice {
        let id = &a.id;
        // (a)
        if !le(a.save_usd, a.origin_usd) || !le(a.save_eq, a.origin_eq) {
            return Err(format!("{tag} (a) {id}: saving {:.4} USD / {:.0} eq > origin \"{}\" {:.4} / {:.0}", a.save_usd, a.save_eq, a.origin, a.origin_usd, a.origin_eq));
        }
        if !le(a.origin_usd, tu) || !le(a.origin_eq, te) {
            return Err(format!("{tag} (a) {id}: origen {:.4} > total {tu:.4}", a.origin_usd));
        }
        if (a.total_usd - tu).abs() > 1e-6 * tu.max(1.0) {
            return Err(format!("{tag} (a) {id}: total citado {} ≠ total {tu}", a.total_usd));
        }
        let o = by_origin.entry(a.origin.as_str()).or_insert((0.0, 0.0, a.origin_usd, a.origin_eq));
        o.0 += a.save_usd;
        o.1 += a.save_eq;
        if let Some(c) = a.card.as_deref() {
            let x = by_card.entry(c).or_insert((0.0, 0.0, a.card_usd, a.card_eq));
            x.0 += a.save_usd;
            x.1 += a.save_eq;
        }
        su += a.save_usd;
        se += a.save_eq;
        // (c) block origins: the screen row exists and is the same figure.
        if ["read|", "bash|", "image|", "reminder|"].iter().any(|p| a.origin.starts_with(p)) {
            let Some(row) = shown.iter().find(|o| o.key == a.origin) else {
                return Err(format!("{tag} (c) {id}: origin \"{}\" has no row in \"Most expensive blocks\"", a.origin));
            };
            let full = all.iter().find(|o| o.key == a.origin).ok_or(format!("{tag} (c) {id}: origen desconocido"))?;
            if row != full {
                return Err(format!("{tag} (c) {id}: row {row:?} ≠ aggregation {full:?}"));
            }
            if a.origin_n != row.n || a.origin_t != row.t || (a.origin_usd - row.usd).abs() > 1e-9 || (a.origin_eq - row.eq).abs() > 1e-6 {
                return Err(format!("{tag} (c) {id}: tip quotes {}×/{} tok/{:.4} USD, the row {}×/{} tok/{:.4}", a.origin_n, a.origin_t, a.origin_usd, row.n, row.t, row.usd));
            }
            if let Some(&n) = a.nums.get("rowN") {
                if n as u64 != row.n || !has_num(&a.title, &row.n.to_string()) {
                    return Err(format!("{tag} (c) {id}: the text quotes {n} times, the row {} (\"{}\")", row.n, a.title));
                }
            }
            if let Some(&t) = a.nums.get("rowT") {
                let ft = consejos::fmt_tok(row.t as f64);
                if t as u64 != row.t || !(a.title.contains(&ft) || a.title.contains(&ft.replace('.', ","))) {
                    return Err(format!("{tag} (c) {id}: the text quotes {t} tokens, the row {} (\"{}\")", row.t, a.title));
                }
            }
        }
    }
    // (b)
    for (k, (u, e, ou, oe)) in &by_origin {
        if !le(*u, *ou) || !le(*e, *oe) {
            return Err(format!("{tag} (b): Σ savings of origin \"{k}\" {u:.4} USD > its cost {ou:.4}"));
        }
    }
    for (k, (u, e, cu, ce)) in &by_card {
        if !le(*u, *cu) || !le(*e, *ce) {
            return Err(format!("{tag} (b): Σ savings of card \"{k}\" {u:.4} USD > the card {cu:.4}"));
        }
    }
    if !le(su, tu) || !le(se, te) {
        return Err(format!("{tag} (b): Σ of all savings {su:.4} > total {tu:.4}"));
    }
    // (g) C10: each tip carries its i18n key (the UI translates it into its language, not the scan's).
    if let Some(a) = advice.iter().find(|a| a.text_id.is_empty()) {
        return Err(format!("{tag} (g) {}: no text_id: \"{}\"", a.id, a.title));
    }
    // C11 (i): before → after. Saving STRICTLY less than the origin, after = origin − saving, with an assumption.
    // (j): saving/origin ≤ 0.9 except for the rules in `may_exceed_90` (removing almost everything is real; justified there).
    for a in advice.iter().filter(|a| a.rule != consejos::Regla::Disk) {
        if a.save_usd >= a.origin_usd || a.save_eq >= a.origin_eq {
            return Err(format!("{tag} (i) {}: saving {:.4} ≥ origin {:.4} (\"{}\")", a.id, a.save_usd, a.origin_usd, a.origin));
        }
        if (a.after_usd - (a.origin_usd - a.save_usd)).abs() > 1e-9 || (a.after_eq - (a.origin_eq - a.save_eq)).abs() > 1e-3 {
            return Err(format!("{tag} (i) {}: after {:.4} ≠ origin − saving {:.4}", a.id, a.after_usd, a.origin_usd - a.save_usd));
        }
        if a.assume.is_empty() {
            return Err(format!("{tag} (i) {}: no \"after\" assumption", a.id));
        }
        let r = a.save_eq / a.origin_eq.max(1e-9);
        if r > 0.9 && !consejos::may_exceed_90(a.rule) {
            return Err(format!("{tag} (j) {}: saves {:.0} % of its origin \"{}\"", a.id, r * 100.0, a.origin));
        }
    }
    // (k): total saving without double counting ≤ period total and ≤ Σ savings (and ≥ the largest of them).
    let (xu, xe) = consejos::total_saving(facts, advice);
    let mx = advice.iter().map(|a| a.save_eq).fold(0.0, f64::max);
    if !le(xu, tu) || !le(xe, te) || !le(xu, su) || !le(xe, se) || (xe + 1e-6 * te.max(1.0) < mx * 0.999) {
        return Err(format!("{tag} (k): total saving {xu:.4} USD / {xe:.0} eq; Σ {su:.4} / {se:.0}; total {tu:.4} / {te:.0}; largest {mx:.0}"));
    }
    Ok(())
}

/// Does `s` contain the whole number `n` (not as part of another)?
fn has_num(s: &str, n: &str) -> bool {
    s.match_indices(n).any(|(i, _)| {
        let b = s[..i].chars().next_back().is_none_or(|c| !c.is_ascii_digit() && c != '.' && c != ',');
        let a = s[i + n.len()..].chars().next().is_none_or(|c| !c.is_ascii_digit());
        b && a
    })
}

/// Number as the report writes it in "X M eq" (one decimal, the language's separator).
fn m1(x: f64, l: consejos::Lang) -> String {
    let s = format!("{:.1}", (x / 1e6).max(0.0));
    if l == consejos::Lang::Es {
        let (i, d) = s.split_once('.').unwrap();
        let mut g = String::new();
        for (k, ch) in i.chars().enumerate() {
            if k > 0 && (i.len() - k) % 3 == 0 {
                g.push('.');
            }
            g.push(ch);
        }
        format!("{g},{d} M")
    } else {
        let (i, d) = s.split_once('.').unwrap();
        let mut g = String::new();
        for (k, ch) in i.chars().enumerate() {
            if k > 0 && (i.len() - k) % 3 == 0 {
                g.push(',');
            }
            g.push(ch);
        }
        format!("{g}.{d} M")
    }
}

/// (d) report against the screen.
pub fn check_report(tag: &str, md: &str, rep: &ScanReport, l: consejos::Lang) -> Result<(), String> {
    let gen = |c: Cat| matches!(c, Cat::Output | Cat::Thinking);
    let ctx: f64 = rep.cats.iter().filter(|c| !gen(c.cat)).map(|c| c.eq).sum();
    let g: f64 = rep.cats.iter().filter(|c| gen(c.cat)).map(|c| c.eq).sum();
    let (lc, lg) = match l {
        consejos::Lang::Es => ("Contexto que entra", "Generado por el modelo"),
        consejos::Lang::En => ("Context that enters", "Generated by the model"),
    };
    let line = md.lines().find(|x| x.contains(lc)).ok_or(format!("{tag} (d): no line \"{lc}\""))?;
    for (name, v) in [(lc, ctx), (lg, g)] {
        let want = format!("{name}: {} eq", m1(v, l));
        if !line.contains(&want) {
            return Err(format!("{tag} (d): missing \"{want}\" in \"{line}\""));
        }
    }
    if !line.contains(&format!("{} eq", m1(rep.total.0, l))) {
        return Err(format!("{tag} (d): the total {} is not in \"{line}\"", m1(rep.total.0, l)));
    }
    if !line.contains(&format!(": {} eq", m1(rep.total.0, l))) {
        return Err(format!("{tag} (d): line total ≠ screen total ({})", m1(rep.total.0, l)));
    }
    // Unit weights: only models of the period, and all of them.
    let unit = md.lines().find(|x| x.contains("1 eq =")).ok_or(format!("{tag} (d): no unit line"))?;
    for fam in ["Opus", "Sonnet", "Haiku", "Fable"] {
        let present = rep.by_model.iter().any(|(m, ..)| m.to_lowercase().contains(&fam.to_lowercase()));
        if unit.contains(fam) != present {
            return Err(format!("{tag} (d): \"{fam}\" {} in the unit and {} in \"By model\"", if unit.contains(fam) { "shown" } else { "not shown" }, if present { "present" } else { "absent" }));
        }
    }
    // Period: as many dates as days in the chart.
    if rep.days > 1 {
        let per = md.lines().find(|x| x.starts_with(l.pick("- Period:", "- Periodo:"))).ok_or(format!("{tag} (d): no period"))?;
        let dates: Vec<&str> = per.split(|c: char| !(c.is_ascii_digit() || c == '-')).filter(|w| w.len() == 10 && w.matches('-').count() == 2).collect();
        if dates.len() != 2 {
            return Err(format!("{tag} (d): period without two dates: \"{per}\""));
        }
        let day = |s: &str| {
            let p: Vec<i64> = s.split('-').map(|x| x.parse().unwrap()).collect();
            // days since 1970 (Howard Hinnant, inverse)
            let (y, m, d) = (if p[1] <= 2 { p[0] - 1 } else { p[0] }, p[1], p[2]);
            let era = y.div_euclid(400);
            let yoe = y - era * 400;
            let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
            era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
        };
        let n = day(dates[1]) - day(dates[0]) + 1;
        if n != rep.days as i64 {
            return Err(format!("{tag} (d): the report covers {n} dates ({} to {}), the chart {}", dates[0], dates[1], rep.days));
        }
    }
    // (h) C10: tips that quote a card name it, they do not show its key ("event:expired", "cat:base").
    if let Some(x) = md.lines().find(|x| x.contains("«event:") || x.contains("«cat:")) {
        return Err(format!("{tag} (h): raw card key in the report: \"{x}\""));
    }
    // (l) C11: every tip with "from X → ~Y" and its assumption; in ES neither "thinking" nor "permissionMode" nor "main"; no
    // ": -" from a missing value; token numbers like the screen ("16,6 M", not "16.6M").
    let advice_lines: Vec<&str> = md.lines().filter(|x| x.starts_with(|c: char| c.is_ascii_digit()) && x.contains("**") && !x.contains("informativ")).collect();
    if let Some(x) = advice_lines.iter().find(|x| !x.contains(" → ~") || !(x.contains("suponiendo") || x.contains("assuming"))) {
        return Err(format!("{tag} (l): tip without \"before → after\" or without an assumption: \"{x}\""));
    }
    if l == consejos::Lang::Es {
        for w in ["thinking", "permissionmode", "«main»", "(main)"] {
            if let Some(x) = md.lines().find(|x| x.to_lowercase().contains(w)) {
                return Err(format!("{tag} (l): \"{w}\" in the Spanish report: \"{x}\""));
            }
        }
    }
    if let Some(x) = md.lines().find(|x| x.trim_end().ends_with(": -")) {
        return Err(format!("{tag} (l): empty value \"{x}\""));
    }
    let re_mixed = md.lines().filter(|_| l == consejos::Lang::Es).find(|x| {
        let b = x.as_bytes();
        (1..b.len()).any(|i| (b[i] == b'M' || b[i] == b'k') && b[i - 1].is_ascii_digit() && b.get(i + 1).is_none_or(|c| !c.is_ascii_alphabetic()))
    });
    if let Some(x) = re_mixed {
        return Err(format!("{tag} (l): English-style number in ES (\"16.6M\", the screen says \"16,6 M\"): \"{x}\""));
    }
    informe::check_tables(md).map_err(|e| format!("{tag} (d) tables: {e}"))
}

/// (e) session.
pub fn check_session(tag: &str, advice: &[consejos::Consejo]) -> Result<(), String> {
    for a in advice {
        let txt = format!("{} {} {}", a.title, a.why, a.action);
        if !a.session || txt.contains("del periodo") || txt.contains("of the period") || txt.contains("en el periodo") || txt.contains("in the period") {
            return Err(format!("{tag} (e) {}: the session quotes the period: \"{txt}\"", a.id));
        }
    }
    Ok(())
}

/// Runs (a)-(e) on an account: today and 7 days (global) and the session `best`.
fn run_account(tag: &str, acc: &Path, best: &Path, t: u64, d: &Path) -> Result<usize, String> {
    let idx = d.join("index.json");
    let cancel = AtomicBool::new(false);
    let env = informe::Entorno { home: "C:\\Users\\demo".into(), users: vec!["demo".into()], accounts: 1, mcp_servers: vec![] };
    let mut n = 0;
    for (p, days, since) in [("today", 1u64, t / 86400 * 86400), ("7d", 7, (t / 86400 - 6) * 86400)] {
        let (mut rep, facts) = scan_period(&[acc.to_path_buf()], days, Some(since), &idx, &cancel, |_, _| {});
        for lang in ["es", "en"] {
            let advice = opts(lang).run(&facts);
            consejos::cover_origins(&mut rep.origins, &facts, &advice);
            check_advice(&format!("{tag} {p} {lang}"), &facts, &rep.origins, &advice)?;
            if lang == "es" {
                println!("{tag} {p}: {}", advice.iter().map(|a| format!("{:?} {:.2}/{:.2}", a.rule, a.save_usd, a.origin_usd)).collect::<Vec<_>>().join(" · "));
            }
            let l = consejos::Lang::parse(lang);
            for det in [informe::Detalle::Summary, informe::Detalle::Full] {
                let md = informe::markdown(&facts, &rep, &advice, &env, l, det);
                check_report(&format!("{tag} {p} {lang} {det:?}"), &md, &rep, l)?;
            }
            n += advice.len();
        }
    }
    let (mut sess, facts) = session_with_facts(best, 10).map_err(|e| e.to_string())?;
    for lang in ["es", "en"] {
        let advice = opts(lang).run(&facts);
        consejos::cover_origins(&mut sess.origins, &facts, &advice);
        check_advice(&format!("{tag} session {lang}"), &facts, &sess.origins, &advice)?;
        check_session(&format!("{tag} session {lang}"), &advice)?;
        n += advice.len();
    }
    Ok(n)
}

#[test]
fn invariants_demo() {
    let d = tmp("demo");
    let t = test_clock();
    let (acc, best) = cuenta_demo(&d, t, 8, 7);
    let n = run_account("demo", &acc, &best, t, &d).unwrap();
    assert!(n >= 20, "too few tips: {n}");
    let _ = std::fs::remove_dir_all(&d);
}

/// REAL fixtures (two genuine transcripts, with their genuine times): they become today's sessions by changing
/// only the date of each line so they fall in today and in 7 days.
#[test]
fn invariants_real_fixture() {
    let d = tmp("real");
    let t = test_clock();
    let acc = d.join(".claude");
    let pdir = acc.join("projects").join("C--real-project");
    let id = "11111111-2222-3333-4444-555555555555";
    let sub = pdir.join(id).join("subagents");
    std::fs::create_dir_all(&sub).unwrap();
    // Minimal main thread; the two real transcripts are its subagents (they are subagent files: isSidechain).
    let best = pdir.join(format!("{id}.jsonl"));
    let ts = secs_iso(t as i64 - 4 * 3600);
    std::fs::write(&best, format!("{{\"type\":\"user\",\"timestamp\":\"{ts}\",\"message\":{{\"role\":\"user\",\"content\":\"hola\"}}}}
")).unwrap();
    for (i, name) in ["agent-lectura.jsonl", "agent-busqueda.jsonl"].iter().enumerate() {
        let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/consumo/fixtures").join(name)).unwrap();
        // Shift the times to today (same offset for every line: real intervals and pauses).
        let first = src.lines().find_map(|l| serde_json::from_str::<serde_json::Value>(l).ok().and_then(|v| v["timestamp"].as_str().map(String::from)));
        let shift = first.map(|f| (t - 3600 * (i as u64 + 1)) as i64 - iso_secs(&f)).unwrap_or(0);
        let out: String = src
            .lines()
            .map(|l| match serde_json::from_str::<serde_json::Value>(l) {
                Ok(mut v) if v["timestamp"].is_string() => {
                    let s = iso_secs(v["timestamp"].as_str().unwrap()) + shift;
                    v["timestamp"] = serde_json::json!(secs_iso(s));
                    v.to_string() + "\n"
                }
                _ => l.to_string() + "\n",
            })
            .collect();
        std::fs::write(sub.join(format!("agent-a{i}.jsonl")), out).unwrap();
        std::fs::write(sub.join(format!("agent-a{i}.meta.json")), if i == 0 { r#"{"agentType":"peon"}"# } else { r#"{"agentType":"Explore"}"# }).unwrap();
    }
    let n = run_account("real", &acc, &best, t, &d).unwrap();
    assert!(n >= 4, "too few tips in the real fixture: {n}");
    let _ = std::fs::remove_dir_all(&d);
}

fn iso_secs(s: &str) -> i64 {
    let y: i64 = s[0..4].parse().unwrap();
    let m: i64 = s[5..7].parse().unwrap();
    let d: i64 = s[8..10].parse().unwrap();
    let (hh, mm, ss): (i64, i64, i64) = (s[11..13].parse().unwrap(), s[14..16].parse().unwrap(), s[17..19].parse().unwrap());
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468;
    days * 86400 + hh * 3600 + mm * 60 + ss
}

fn secs_iso(s: i64) -> String {
    let day = informe::day_of(s as u64);
    let r = s.rem_euclid(86400);
    format!("{day}T{:02}:{:02}:{:02}.000Z", r / 3600, r % 3600 / 60, r % 60)
}

/// REAL account data, 7 days: (a)-(d) and top 5 with "out of X of Y". No personal paths.
/// `cargo test --release --bin orchestra invariants_real_data -- --ignored --nocapture`
#[test]
#[ignore]
fn invariants_real_data() {
    let dirs: Vec<PathBuf> = crate::accounts::scan().into_iter().map(|p| PathBuf::from(p.dir)).collect();
    let d = tmp("account");
    let cancel = AtomicBool::new(false);
    let t = now();
    // Like the UI: 7 days = from local midnight 6 days ago (here UTC+1 in winter).
    let since = (t / 86400 - 6) * 86400 - 3600;
    let (mut rep, mut facts) = scan_period(&dirs, 7, Some(since), &d.join("index.json"), &cancel, |_, _| {});
    facts.history_bytes = Some(history_bytes(&dirs));
    let advice = opts("es").run(&facts);
    consejos::cover_origins(&mut rep.origins, &facts, &advice);
    check_advice("real", &facts, &rep.origins, &advice).unwrap();
    let env = report_env(&dirs);
    println!("REAL 7 d: total {:.1} M eq · {:.2} USD · {} req. · {} tips", rep.total.0 / 1e6, rep.total.1, rep.requests, advice.len());
    let (xu, xe) = consejos::total_saving(&facts, &advice);
    let (su, se) = advice.iter().fold((0.0, 0.0), |a, x| (a.0 + x.save_usd, a.1 + x.save_eq));
    println!("  total saving without double counting {:.1} M eq ({:.2} USD, {:.1} %) · Σ tips {:.1} M eq ({:.2} USD)", xe / 1e6, xu, xe / rep.total.0 * 100.0, se / 1e6, su);
    let mut by_eq: Vec<&consejos::Consejo> = advice.iter().collect();
    by_eq.sort_by(|a, b| b.save_eq.total_cmp(&a.save_eq));
    for a in by_eq.into_iter().take(5) {
        println!(
            "  from {:.1} M → ~{:.1} M (≈ {:.1} M eq · {:.1} %) [{} {:?}] of \"{}\" of {:.1} M eq · {}",
            a.origin_eq / 1e6,
            a.after_eq / 1e6,
            a.save_eq / 1e6,
            a.save_eq / rep.total.0 * 100.0,
            a.assume,
            a.assume_p,
            informe::anon(&a.origin_label, "", &env, 60),
            rep.total.0 / 1e6,
            informe::anon(&a.title, "", &env, 100)
        );
    }
    for det in [informe::Detalle::Summary, informe::Detalle::Full] {
        let md = informe::markdown(&facts, &rep, &advice, &env, consejos::Lang::Es, det);
        check_report(&format!("real {det:?}"), &md, &rep, consejos::Lang::Es).unwrap();
        let home = env.home.to_lowercase();
        assert!(!home.is_empty() && !md.to_lowercase().contains(&home), "personal path in the report");
        for u in &env.users {
            assert!(!md.contains(&format!("\\{u}\\")) && !md.contains(&format!("/{u}/")), "user name in the report");
        }
        println!("report {det:?}: {} KB, {} lines", md.len() / 1024, md.lines().count());
        if det == informe::Detalle::Full {
            for l in md.lines().filter(|l| l.contains("Contexto que entra") || l.contains("Periodo:") || l.contains("1 eq =")) {
                println!("  {}", l.chars().take(400).collect::<String>());
            }
        }
    }
    let _ = std::fs::remove_dir_all(&d);
}
