use super::parse::{self, Fmt, Meta, Role};
use super::scrub::scrub;
use super::sources::{self, Source};
use super::*;
use std::io::Write;

const CLAUDE: &str = include_str!("fixtures/claude_session.jsonl");
const CODEX: &str = include_str!("fixtures/codex_rollout.jsonl");
const CODEX_OLD: &str = include_str!("fixtures/codex_rollout_old.jsonl");
const AGY: &str = include_str!("fixtures/agy_transcript_full.jsonl");

fn parse_all(fmt: Fmt, text: &str) -> (Vec<parse::Entry>, Meta) {
    let mut meta = Meta::default();
    let v = text.lines().flat_map(|l| parse::parse_line(fmt, l.as_bytes(), &mut meta)).collect();
    (v, meta)
}

/// Temporary folder removed on drop (declare it before the index that lives in it: drops run in reverse order).
struct TmpDir(PathBuf);
impl std::ops::Deref for TmpDir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}
impl AsRef<Path> for TmpDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}
impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tmp(name: &str) -> TmpDir {
    let d = std::env::temp_dir().join(format!("orch-hist-{name}-{}-{}", std::process::id(), now_secs()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    TmpDir(d)
}

// ---------- output redaction ----------

#[test]
fn the_index_can_be_switched_off_by_the_environment() {
    for v in ["off", "OFF", " 0 ", "false", "No"] {
        assert!(index_switched_off(Some(v)), "{v:?} must switch the index off");
    }
    for v in ["", "on", "1", "true", "yes", "offline"] {
        assert!(!index_switched_off(Some(v)), "{v:?} must leave the index on");
    }
    assert!(!index_switched_off(None));
}

#[test]
fn redact_hides_home_and_account_folders_in_every_spelling() {
    let d = tmp("redact");
    let idx = Index::open_with(&d.join("i.sqlite"), CAP_BYTES, Some(NOW)).unwrap();
    let home = PathBuf::from(r"C:\Users\Someone");
    let accounts = vec![
        sources::Account { fmt: Fmt::Claude, dir: home.join(".claude"), is_default: true },
        sources::Account { fmt: Fmt::Claude, dir: home.join(".claude-work"), is_default: false },
        sources::Account { fmt: Fmt::Agy, dir: home.join(".antigravity-alt").join(".gemini"), is_default: false },
        sources::Account { fmt: Fmt::Codex, dir: PathBuf::from(r"D:\tools\config"), is_default: false },
    ];
    idx.set_labels(sources::labels(&accounts, None));
    idx.set_redactions(Some(&home), &accounts);
    let raw = r#"cat C:/Users/Someone/.claude-work/x.md; dir C:\Users\someone\.claude\y; "C:\\Users\\Someone\\.antigravity-alt"; /c/Users/Someone/z; projects/C--Users-Someone/m; D:\tools\config ok"#;
    let out = idx.redact(raw);
    assert!(!out.to_lowercase().contains("someone"), "{out}");
    assert!(!out.contains(".claude-work") && !out.contains(".antigravity-alt"), "{out}");
    assert!(out.contains("~/[Claude · 2]/x.md"), "{out}");
    assert!(out.contains(r"~\.claude\y"), "default folder names stay: {out}");
    assert!(out.contains("[Antigravity · 1]"), "{out}");
    assert!(out.contains(r"D:\tools\config ok"), "a plain folder name is never redacted: {out}");
    // Non-ASCII text around a needle keeps its bytes.
    assert_eq!(idx.redact("ñ C:/Users/Someone ü"), "ñ ~ ü");
    let _ = std::fs::remove_dir_all(&d);
}

// ---------- parsers ----------

#[test]
fn claude_fixture_parses_user_assistant_tools_and_drops_noise() {
    let (v, meta) = parse_all(Fmt::Claude, CLAUDE);
    let roles: Vec<(Role, bool)> = v.iter().map(|e| (e.role, e.result)).collect();
    assert_eq!(roles, vec![(Role::User, false), (Role::Assistant, false), (Role::Tool, false), (Role::Tool, true)], "{v:#?}");
    let user = &v[0].text;
    assert!(user.starts_with("The export breaks with the MTU of 1200"), "system-reminder stripped: {user}");
    assert!(!user.contains("BD_GODOT_FIJO"), "injected CLAUDE.md is not indexed");
    assert!(!user.contains("sk-ant-api03") && user.contains("•••"), "key scrubbed: {user}");
    assert!(!user.contains("dev.person@example.com") && user.contains("•••@•••"), "e-mail scrubbed: {user}");
    assert_eq!(v[2].text, "Bash: godot --headless --export-release Windows build/game.exe");
    assert_eq!(v[2].tool.as_deref(), Some("Bash"));
    assert_eq!(v[3].tool.as_deref(), Some("Bash"), "result named after its call");
    assert!(v[3].text.contains("Export finished"));
    assert!(v.iter().all(|e| !e.text.contains("thinking") && !e.text.contains("skill body") && !e.text.contains("orchestra-history")));
    assert!(v.iter().all(|e| e.uid.is_some() && e.ts.is_some()));
    assert_eq!(meta.cwd.as_deref(), Some(r"C:\Users\demo\Projects\Game"));
    assert_eq!(meta.owner.as_deref(), Some("cccccccc-0000-0000-0000-000000000001"));
    assert_eq!(meta.title.as_deref(), Some("Fix the Godot export"));
    assert_eq!(meta.session_id.as_deref(), Some("11111111-2222-3333-4444-555555555555"));
}

#[test]
fn codex_fixture_parses_current_format() {
    let (v, meta) = parse_all(Fmt::Codex, CODEX);
    let got: Vec<(Role, bool, Option<&str>, &str)> = v.iter().map(|e| (e.role, e.result, e.tool.as_deref(), e.text.as_str())).collect();
    assert_eq!(
        got,
        vec![
            (Role::User, false, None, "Add a deploy key for the staging repo"),
            (Role::Tool, false, Some("shell"), "shell: ssh-keygen -t ed25519 -f deploy_staging"),
            (Role::Tool, true, Some("shell"), "Your identification has been saved in deploy_staging"),
            (Role::Tool, false, Some("apply_patch"), "apply_patch: *** Begin Patch *** Add File: docs/deploy.md +Use the staging deploy key *** End Patch"),
            (Role::Tool, true, Some("apply_patch"), "Success. Updated the following files:\nA docs/deploy.md"),
            (Role::Assistant, false, None, "Created the deploy key deploy_staging.pub; add it in the repo settings."),
        ],
        "environment_context, reasoning, event_msg duplicates and our own search_history call are skipped"
    );
    assert_eq!(meta.session_id.as_deref(), Some("0199aaaa-bbbb-7ccc-8ddd-eeeeeeeeeeee"));
    assert_eq!(meta.cwd.as_deref(), Some(r"C:\Users\demo\Projects\server"));
    assert_eq!(v[0].ts, parse::parse_ts("2025-09-10T08:00:01Z"));
}

#[test]
fn codex_fixture_parses_old_unwrapped_format() {
    let (v, meta) = parse_all(Fmt::Codex, CODEX_OLD);
    let got: Vec<(Role, bool, &str)> = v.iter().map(|e| (e.role, e.result, e.text.as_str())).collect();
    assert_eq!(
        got,
        vec![
            (Role::User, false, "why does the MTU check fail"),
            (Role::Tool, false, "shell: rg MTU"),
            (Role::Tool, true, "src/net.rs:12: const MTU: usize = 1200;"),
            (Role::Assistant, false, "The MTU constant is 1200 bytes."),
        ]
    );
    assert_eq!(meta.session_id.as_deref(), Some("5973b6c0-94b8-487b-a530-2aeb6098ae0e"));
}

#[test]
fn antigravity_fixture_parses_steps() {
    let mut meta = Meta { session_id: Some("conv1".into()), ..Default::default() };
    let v: Vec<parse::Entry> = AGY.lines().flat_map(|l| parse::parse_line(Fmt::Agy, l.as_bytes(), &mut meta)).collect();
    let got: Vec<(Role, bool, &str)> = v.iter().map(|e| (e.role, e.result, e.text.as_str())).collect();
    assert_eq!(
        got,
        vec![
            (Role::User, false, "Revisa la carpeta padre que te paso, Neon: ¿está bien la programación del servidor?"),
            (Role::Tool, false, r"read_file: E:\demo\server\net\src\transport.rs"),
            (Role::Tool, true, "Showing lines 1-300 of 644\n1: //! THE TRANSPORT SEAM: how datagrams reach the server"),
            (Role::Assistant, false, "La carpeta padre está bien; el transporte separa UDP y SDR."),
        ],
        "USER_REQUEST unwrapped, ADDITIONAL_METADATA and SYSTEM_MESSAGE dropped, result header removed"
    );
    assert_eq!(v[0].uid.as_deref(), Some("agy:conv1:0#0"));
}

#[test]
fn own_tool_names_are_recognized() {
    for n in ["search_history", "read_history", "mcp__orchestra__search_history", "orchestra.read_history"] {
        assert!(parse::is_own_tool(n), "{n}");
    }
    for n in ["history", "Bash", "search", "my_history_tool"] {
        assert!(!parse::is_own_tool(n), "{n}");
    }
}

#[test]
fn dates_parse_and_format() {
    assert_eq!(parse::parse_ts("1970-01-01"), Some(0));
    assert_eq!(parse::parse_ts("2026-12-07T07:01:39Z"), Some(1796626899));
    assert_eq!(parse::parse_ts("2026-12-07T08:01:39+01:00"), Some(1796626899));
    assert_eq!(parse::parse_ts("2026-12-07T07:01:39.123Z"), Some(1796626899));
    assert_eq!(parse::parse_ts("nope"), None);
    assert_eq!(parse::parse_ts("2026-13-01"), None);
    assert_eq!(parse::fmt_ts(1796626899), "2026-12-07 07:01");
    let now = 1_000_000;
    assert_eq!(parse_when("7d", now), Some(now - 7 * 86400));
    assert_eq!(parse_when("12h", now), Some(now - 12 * 3600));
    assert_eq!(parse_when("2w", now), Some(now - 14 * 86400));
    assert_eq!(parse_when("7x", now), None);
    assert_eq!(parse_when("", now), None);
}

// ---------- scrubbing ----------

#[test]
fn scrub_removes_keys_tokens_emails_and_private_keys() {
    let cases = [
        ("export ANTHROPIC_API_KEY=sk-ant-api03-aaaaaaaaaaaaaaaaaaaaaaaaaaaa", "sk-ant"),
        ("token ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ012345 here", "ghp_"),
        ("Authorization: Bearer abc.def.ghi-very-secret", "abc.def"),
        ("{\"api_key\": \"hunter2hunter2\"}", "hunter2"),
        ("{\"client_secret\":\"s3cr3t-value\"}", "s3cr3t"),
        ("mysql --password hunter2 -u root", "hunter2"),
        ("password=hunter2", "hunter2"),
        ("mail me at someone.real@gmail.com please", "someone.real"),
        ("git clone https://user:pa55word@github.com/x/y.git", "pa55word"),
        ("GET https://api.example.org/v1?access_token=AAAA1111BBBB2222&x=1", "AAAA1111"),
        ("aws AKIAIOSFODNN7EXAMPLE1 key", "AKIAIOSFODNN7"),
        ("jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.abc", "eyJhbGci"),
        ("blob Zm9vYmFyYmF6cXV4MTIzNDU2Nzg5MGFiY2RlZmdoaWprbG1u end", "Zm9vYmFy"),
        ("-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAA\nmore\n-----END OPENSSH PRIVATE KEY-----\nafter", "b3BlbnNz"),
    ];
    for (input, secret) in cases {
        let out = scrub(input);
        assert!(!out.contains(secret), "{input:?} → {out:?}");
    }
    assert!(scrub("-----BEGIN RSA PRIVATE KEY-----\nAAA\n-----END RSA PRIVATE KEY-----\nafter").ends_with("[private key removed]\nafter"));
    assert_eq!(scrub("mail someone.real@gmail.com."), "mail •••@•••");
}

#[test]
fn scrub_keeps_ordinary_text_ids_and_paths() {
    let keep = [
        "session 8b2816a7-21b0-436f-8d49-d8cfbcbddae4 resumed",
        "commit 1852858 and 9f2c3b1a4d5e6f708192a3b4c5d6e7f8091a2b3c",
        r"E:\Orchestra-wt\history-search\src-tauri\src\history_search.rs",
        "BD_GODOT_FIJO=1 and MTU 1200 with PackedByteArray",
        "the token budget is 200k; key: press F5",
        "C:/Users/demo/project: done at 12:30",
        "npm i @types/node",
        "https://github.com/owner/repo/pull/12?tab=files",
    ];
    for k in keep {
        assert_eq!(scrub(k), k);
    }
}

// ---------- index helpers ----------

fn src(path: &Path, key: &str, fmt: Fmt, account: &str) -> Source {
    Source {
        path: path.to_path_buf(),
        fmt,
        key: key.into(),
        session_id: key.rsplit(':').next().unwrap().into(),
        account: account.into(),
        sub: false,
        parent: None,
    }
}

fn claude_line(uuid: &str, role: &str, text: &str, ts: &str) -> String {
    json!({"type": role, "uuid": uuid, "sessionId": "s", "cwd": "C:/Users/demo/Projects/Game", "timestamp": ts,
           "message": {"role": role, "content": text}})
    .to_string()
        + "\n"
}

fn codex_lines(id: &str, items: &[(&str, &str)], ts: &str) -> String {
    let mut out = json!({"timestamp": ts, "type": "session_meta", "payload": {"id": id, "cwd": "D:/other"}}).to_string() + "
";
    for (role, text) in items {
        let kind = if *role == "user" { "input_text" } else { "output_text" };
        out += &(json!({"timestamp": ts, "type": "response_item",
                        "payload": {"type": "message", "role": role, "content": [{"type": kind, "text": text}]}})
        .to_string()
            + "
");
    }
    out
}

fn write(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
}

fn append(path: &Path, text: &str) {
    std::fs::OpenOptions::new().append(true).open(path).unwrap().write_all(text.as_bytes()).unwrap();
}

/// mtime is compared in ms: make sure a rewrite looks different.
fn bump_mtime(path: &Path, secs_ago: u64) {
    let f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(secs_ago)).unwrap();
}

fn q(text: &str) -> Query {
    Query { query: text.into(), limit: 10, include_current: true, ..Default::default() }
}

const NOW: i64 = 1_796_626_899; // 2026-12-07 07:01:39

fn index(dir: &Path) -> Index {
    Index::open_with(&dir.join("index.sqlite"), CAP_BYTES, Some(NOW)).unwrap()
}

#[test]
fn incremental_reads_only_new_complete_lines_and_restarts_on_shrink() {
    let d = tmp("incr");
    let f = d.join("a.jsonl");
    write(&f, &claude_line("u1", "user", "first apple message", "2026-12-01T10:00:00Z"));
    let idx = index(&d);
    let s = [src(&f, "claude:a", Fmt::Claude, "acc")];
    let p1 = idx.index_sources(&s);
    assert_eq!((p1.files_read, p1.entries_added), (1, 1));
    // Unchanged: not read.
    let p2 = idx.index_sources(&s);
    assert_eq!((p2.files_read, p2.bytes_read), (0, 0));
    // Append one full line and half of another: only the full one, from the offset.
    let line2 = claude_line("u2", "assistant", "second banana reply", "2026-12-01T10:01:00Z");
    let line3 = claude_line("u3", "user", "third cherry", "2026-12-01T10:02:00Z");
    append(&f, &line2);
    append(&f, &line3[..10]);
    let p3 = idx.index_sources(&s);
    assert_eq!(p3.entries_added, 1);
    assert_eq!(p3.bytes_read, line2.len() as u64, "read from the stored offset, the half line is left");
    append(&f, &line3[10..]);
    let p4 = idx.index_sources(&s);
    assert_eq!(p4.entries_added, 1);
    assert_eq!(idx.status().entries, 3);
    assert_eq!(idx.search(&q("cherry")).unwrap().hits.len(), 1);
    // Rewritten smaller: the session is reindexed from scratch.
    write(&f, &claude_line("u9", "user", "only durian now", "2026-12-02T10:00:00Z"));
    bump_mtime(&f, 5);
    idx.index_sources(&s);
    assert_eq!(idx.status().entries, 1);
    assert!(idx.search(&q("apple")).unwrap().hits.is_empty());
    assert_eq!(idx.search(&q("durian")).unwrap().hits[0].seq, 0);
}

#[test]
fn same_message_in_two_files_is_indexed_once() {
    let d = tmp("dedup");
    let (a, b) = (d.join("a.jsonl"), d.join("b.jsonl"));
    let shared = claude_line("same-uuid", "user", "forked elderberry question", "2026-12-01T10:00:00Z");
    write(&a, &shared);
    write(&b, &(shared.clone() + &claude_line("new", "user", "fig after the fork", "2026-12-01T11:00:00Z")));
    let idx = index(&d);
    idx.index_sources(&[src(&a, "claude:a", Fmt::Claude, "acc"), src(&b, "claude:b", Fmt::Claude, "acc")]);
    assert_eq!(idx.status().entries, 2);
    let h = idx.search(&q("elderberry")).unwrap().hits;
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].session, "claude:a");
}

fn corpus(d: &Path) -> Index {
    let a = d.join("a.jsonl");
    let b = d.join("b.jsonl");
    let c = d.join("c.jsonl");
    write(
        &a,
        &[
            claude_line("a1", "user", "How do we set BD_GODOT_FIJO for the 4.8 engine?", "2026-12-06T10:00:00Z"),
            claude_line("a2", "assistant", "Set BD_GODOT_FIJO=1 before running godotq.", "2026-12-06T10:01:00Z"),
            claude_line("a3", "user", "La programación del servidor está mal", "2026-12-06T10:02:00Z"),
        ]
        .concat(),
    );
    write(&b, &codex_lines("cx-b", &[("assistant", "old note: BD_GODOT_FIJO was renamed"), ("user", "deploy key for staging")], "2025-01-01T10:00:00Z"));
    write(
        &c,
        &(1..=6).map(|i| claude_line(&format!("c{i}"), "assistant", &format!("The BD_GODOT_FIJO variable came up again, repeat number {i} of the engine notes"), "2026-12-06T09:00:00Z")).collect::<String>(),
    );
    let idx = index(d);
    idx.index_sources(&[src(&a, "claude:a", Fmt::Claude, "work"), src(&b, "codex:b", Fmt::Codex, "codexacc"), src(&c, "claude:c", Fmt::Claude, "home")]);
    idx.set_labels(HashMap::from([
        ("work".to_string(), "Claude · Work".to_string()),
        ("home".to_string(), "Claude · Home".to_string()),
        ("codexacc".to_string(), "Codex · default".to_string()),
    ]));
    idx
}

#[test]
fn ranking_prefers_user_words_recent_and_caps_hits_per_session() {
    let d = tmp("rank");
    let idx = corpus(&d);
    let h = idx.search(&q("BD_GODOT_FIJO")).unwrap().hits;
    assert_eq!(h[0].session, "claude:a");
    assert_eq!(h[0].role, "user", "the user's own words rank first: {h:#?}");
    assert!(h[0].snippet.contains("«BD»_«GODOT»_«FIJO»") || h[0].snippet.contains("«BD_GODOT_FIJO»"), "{}", h[0].snippet);
    assert_eq!(h.iter().filter(|x| x.session == "claude:c").count(), PER_SESSION, "one session does not fill the list");
    let old = h.iter().position(|x| x.session == "codex:b").unwrap();
    assert!(old > 0, "the 2025 mention ranks below the recent ones");
    assert_eq!(h[0].account, "Claude · Work");
    assert_eq!(h[0].project.as_deref(), Some("C:/Users/demo/Projects/Game"));
    assert_eq!(h[0].after.as_deref(), Some("assistant: Set BD_GODOT_FIJO=1 before running godotq."));
    assert_eq!(h[0].date.as_deref(), Some("2026-12-06 10:00"));
}

#[test]
fn all_words_first_then_any_word() {
    let d = tmp("andor");
    let idx = corpus(&d);
    let h = idx.search(&q("deploy staging")).unwrap().hits;
    assert_eq!(h.len(), 1);
    assert!(!h[0].partial);
    // «deploy godotq»: no entry has both → falls back to entries with either word, marked partial.
    let h = idx.search(&q("deploy godotq")).unwrap().hits;
    assert_eq!(h.len(), 2, "{h:#?}");
    assert!(h.iter().all(|x| x.partial));
    assert!(idx.search(&q("\"godotq BD_GODOT_FIJO\"")).unwrap().hits.is_empty(), "a quoted phrase must match in order");
    assert_eq!(idx.search(&q("rena*")).unwrap().hits.len(), 1, "prefix");
}

#[test]
fn accents_are_ignored() {
    let d = tmp("accents");
    let idx = corpus(&d);
    let h = idx.search(&q("programacion servidor")).unwrap().hits;
    assert_eq!(h.len(), 1);
    assert!(h[0].snippet.contains("«programación»"), "{}", h[0].snippet);
}

#[test]
fn filters_role_account_project_and_dates() {
    let d = tmp("filters");
    let idx = corpus(&d);
    let run = |f: &dyn Fn(&mut Query)| {
        let mut x = q("BD_GODOT_FIJO");
        x.limit = 50;
        f(&mut x);
        idx.search(&x).unwrap().hits
    };
    assert!(run(&|x| x.role = Some(Role::User)).iter().all(|h| h.role == "user"));
    assert_eq!(run(&|x| x.role = Some(Role::User)).len(), 1);
    assert!(run(&|x| x.account = Some("work".into())).iter().all(|h| h.session == "claude:a"));
    assert!(run(&|x| x.account = Some("codex".into())).iter().all(|h| h.provider == "codex"));
    assert_eq!(run(&|x| x.account = Some("codex".into())).len(), 1);
    assert!(run(&|x| x.account = Some("nobody".into())).is_empty());
    assert!(run(&|x| x.project = Some("projects/game".into())).len() >= 2);
    assert!(run(&|x| x.project = Some("100%_x".into())).is_empty(), "LIKE wildcards are literal");
    assert!(run(&|x| x.since = parse_when("2026-01-01", NOW)).iter().all(|h| h.session != "codex:b"));
    assert!(run(&|x| x.until = parse_when("2026-01-01", NOW)).iter().all(|h| h.session == "codex:b"));
    assert_eq!(run(&|x| x.since = parse_when("7d", NOW)).len(), 4, "2 of a + 2 of c");
}

#[test]
fn current_session_is_excluded_by_its_own_call() {
    let d = tmp("current");
    let a = d.join("a.jsonl");
    let b = d.join("b.jsonl");
    write(&a, &claude_line("x1", "user", "kiwi in the current chat", "2026-12-07T07:00:00Z"));
    write(&b, &claude_line("y1", "user", "kiwi in an older chat", "2026-12-01T07:00:00Z"));
    let idx = Index::open_with(&d.join("i.sqlite"), CAP_BYTES, None).unwrap();
    idx.index_sources(&[src(&a, "claude:a", Fmt::Claude, "w"), src(&b, "claude:b", Fmt::Claude, "w")]);
    // The current session calls the tool (the call is written to its transcript before it runs).
    append(
        &a,
        &(json!({"type": "assistant", "uuid": "x2", "message": {"content": [
            {"type": "tool_use", "id": "t1", "name": "mcp__orchestra__search_history", "input": {"query": "kiwi \"chat\""}}]}})
        .to_string()
            + "\n"),
    );
    let mut query = q("kiwi \"chat\"");
    query.include_current = false;
    let out = idx.search(&query).unwrap();
    assert_eq!(out.excluded_current, vec!["claude:a".to_string()]);
    assert_eq!(out.hits.iter().map(|h| h.session.as_str()).collect::<Vec<_>>(), vec!["claude:b"]);
    query.include_current = true;
    assert_eq!(idx.search(&query).unwrap().hits.len(), 2);
    // Another session that merely mentions the words is NOT excluded; an old file with the call is not either.
    query.include_current = false;
    bump_mtime(&a, 3600);
    assert!(idx.search(&query).unwrap().excluded_current.is_empty());
}

#[test]
fn read_returns_a_window_of_one_session() {
    let d = tmp("read");
    let idx = corpus(&d);
    let v = idx.read("claude:c", 3, 1, 1).unwrap();
    let seqs: Vec<i64> = v["entries"].as_array().unwrap().iter().map(|e| e["seq"].as_i64().unwrap()).collect();
    assert_eq!(seqs, vec![2, 3, 4]);
    assert_eq!(v["account"], "Claude · Home");
    let v = idx.read("claude:c", 0, 5, 100).unwrap();
    assert_eq!(v["entries"].as_array().unwrap().len(), 6);
    assert!(idx.read("claude:zzz", 0, 1, 1).is_err());
}

#[test]
fn cap_drops_oldest_sessions() {
    let d = tmp("cap");
    let a = d.join("old.jsonl");
    let b = d.join("new.jsonl");
    let big = "lorem ipsum dolor sit amet ".repeat(150);
    write(&a, &(0..200).map(|i| claude_line(&format!("o{i}"), "user", &format!("old {i} {big}"), "2025-01-01T00:00:00Z")).collect::<String>());
    write(&b, &(0..200).map(|i| claude_line(&format!("n{i}"), "user", &format!("new {i} {big}"), "2026-12-01T00:00:00Z")).collect::<String>());
    let idx = Index::open_with(&d.join("i.sqlite"), 1_500_000, Some(NOW)).unwrap();
    let st = idx.index_sources(&[src(&a, "claude:old", Fmt::Claude, "w"), src(&b, "claude:new", Fmt::Claude, "w")]);
    assert!(st.sessions_evicted >= 1, "{st:?}");
    assert!(idx.search(&q("old")).unwrap().hits.is_empty());
    assert!(!idx.search(&q("new")).unwrap().hits.is_empty());
    // An evicted, unchanged file is not read again.
    assert_eq!(idx.index_sources(&[src(&a, "claude:old", Fmt::Claude, "w")]).files_read, 0);
}

#[test]
fn cap_is_enforced_during_a_pass_not_only_at_the_end() {
    // 60 sessions of ~0.8 MB of text each against a 1.5 MB cap: evicting only at the end would leave a ~50 MB file
    // (SQLite does not shrink); evicting every few files keeps it near the cap.
    let d = tmp("capmid");
    let big = "lorem ipsum dolor sit amet ".repeat(150);
    let mut srcs = Vec::new();
    for s in 0..60 {
        let f = d.join(format!("s{s}.jsonl"));
        write(&f, &(0..200).map(|i| claude_line(&format!("s{s}m{i}"), "user", &format!("s{s} {i} {big}"), "2026-12-01T00:00:00Z")).collect::<String>());
        srcs.push(src(&f, &format!("claude:s{s}"), Fmt::Claude, "w"));
    }
    let cap = 1_500_000;
    let idx = Index::open_with(&d.join("i.sqlite"), cap, Some(NOW)).unwrap();
    let st = idx.index_sources(&srcs);
    assert!(st.sessions_evicted >= 30, "{st:?}");
    let size = std::fs::metadata(d.join("i.sqlite")).unwrap().len();
    assert!(size < 6 * cap, "index file grew to {size} bytes with a {cap} cap");
    drop(idx);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn low_disk_pauses_indexing_and_max_age_skips_old_files() {
    let d = tmp("guards");
    let old = d.join("old.jsonl");
    let new = d.join("new.jsonl");
    write(&old, &claude_line("o1", "user", "ancient words here", "2025-01-01T00:00:00Z"));
    write(&new, &claude_line("n1", "user", "fresh words here", "2026-12-06T00:00:00Z"));
    let month_ago = SystemTime::now() - Duration::from_secs(40 * 86_400);
    File::options().write(true).open(&old).unwrap().set_modified(month_ago).unwrap();
    let srcs = [src(&old, "claude:old", Fmt::Claude, "w"), src(&new, "claude:new", Fmt::Claude, "w")];

    let mut idx = Index::open_with(&d.join("a.sqlite"), CAP_BYTES, None).unwrap();
    idx.min_free = u64::MAX;
    let st = idx.index_sources(&srcs);
    assert_eq!(st.files_read, 0, "{st:?}");
    assert!(idx.status().error.unwrap_or_default().contains("paused"));

    let mut idx = Index::open_with(&d.join("b.sqlite"), CAP_BYTES, None).unwrap();
    idx.max_age_days = Some(14);
    let st = idx.index_sources(&srcs);
    assert_eq!(st.files_read, 1, "{st:?}");
    assert!(idx.search(&q("ancient")).unwrap().hits.is_empty());
    assert_eq!(idx.search(&q("fresh")).unwrap().hits.len(), 1);
    drop(idx);
    let _ = std::fs::remove_dir_all(&d);
}

// ---------- query & arguments ----------

#[test]
fn fts_query_quotes_every_word() {
    assert_eq!(fts_query("BD_GODOT_FIJO 4.8", false).unwrap(), "\"BD_GODOT_FIJO\" \"4.8\"");
    assert_eq!(fts_query("\"deploy key\" github", false).unwrap(), "\"deploy key\" \"github\"");
    assert_eq!(fts_query("a OR b", false).unwrap(), "\"a\" OR \"b\"");
    assert_eq!(fts_query("x y", true).unwrap(), "\"x\" OR \"y\"");
    assert_eq!(fts_query("godo*", false).unwrap(), "\"godo\"*");
    assert_eq!(fts_query("say \"hi", false).unwrap(), "\"say\" \"hi\"");
    assert_eq!(fts_query("NEAR( -x AND *", false).unwrap(), "\"NEAR(\" \"-x\" \"AND\"");
    assert_eq!(fts_query("a\"b", false).unwrap(), "\"a\"\"b\"");
    assert!(fts_query("  ** -- ", false).is_none());
    assert!(fts_query("OR", false).is_none());
}

#[test]
fn hostile_queries_do_not_break_sqlite() {
    let d = tmp("hostile");
    let idx = corpus(&d);
    for s in ["\"", "a\"b", "NEAR(a b)", "x:y", "col:text", "^start", "a AND", "'; DROP TABLE entries; --", "(((", "🙂 emoji"] {
        let r = idx.search(&q(s));
        assert!(r.is_ok() || r.as_ref().unwrap_err().contains("no words"), "{s}: {r:?}");
    }
    assert_eq!(idx.status().entries, 11);
}

#[test]
fn arguments_are_validated() {
    let ok = query_from_args(&json!({"query": "x", "role": "user", "since": "7d", "limit": 5, "account": "codex"}), NOW).unwrap();
    assert_eq!((ok.role, ok.limit, ok.since), (Some(Role::User), 5, Some(NOW - 7 * 86400)));
    assert!(!ok.include_current);
    for bad in [
        json!({}),
        json!({"query": ""}),
        json!({"query": 5}),
        json!({"query": "x", "role": "system"}),
        json!({"query": "x", "limit": 0}),
        json!({"query": "x", "limit": 51}),
        json!({"query": "x", "since": "yesterday"}),
        json!({"query": "x", "path": "C:/"}),
        json!({"query": "x\u{0}"}),
        json!({"query": "x".repeat(501)}),
        json!({"query": "x", "include_current": "yes"}),
        json!([1]),
    ] {
        assert!(query_from_args(&bad, NOW).is_err(), "{bad}");
    }
    for good in ["claude:8b2816a7-21b0-436f-8d49-d8cfbcbddae4", "claude:abc/agent-a1b2", "codex:x", "antigravity:0b27f883"] {
        assert!(valid_session_key(good), "{good}");
    }
    for bad in ["C:/Users/x/.claude/projects/a.jsonl", "claude:../../etc", "foo:x", "claude:a b", &format!("claude:{}", "a".repeat(200))] {
        assert!(!valid_session_key(bad), "{bad}");
    }
}

#[test]
fn read_json_validates_and_marks_output() {
    let d = tmp("readjson");
    let idx = corpus(&d);
    let s = read_json(&idx, &json!({"session": "claude:a", "around": 0})).unwrap();
    assert!(s.contains(parse::OWN_MARKER) && s.contains(NOTICE));
    for bad in [json!({"session": "claude:a"}), json!({"around": 1}), json!({"session": "/etc/passwd", "around": 0}), json!({"session": "claude:a", "around": -1}), json!({"session": "claude:a", "around": 0, "after": 41}), json!({"session": "claude:a", "around": 0, "x": 1})] {
        assert!(read_json(&idx, &bad).is_err(), "{bad}");
    }
    let out = search_json(&idx, &q("BD_GODOT_FIJO")).unwrap();
    assert!(out.contains(parse::OWN_MARKER), "the marker keeps our own results out of the index");
}

#[test]
fn mcp_defs_and_unavailable_index() {
    let defs = mcp_tool_defs();
    let names: Vec<&str> = defs.iter().map(|d| d["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["search_history", "read_history"]);
    assert!(defs.iter().all(|d| d["annotations"]["readOnlyHint"] == true));
    assert!(mcp_call("list_hosts", &json!({})).is_none());
    if global().is_none() {
        let (text, err, _) = mcp_call("search_history", &json!({"query": "x"})).unwrap();
        assert!(err && text.contains("not available"));
    }
}

#[test]
fn tilde_hides_the_home_folder() {
    assert_eq!(tilde(r"C:\Users\Someone\Projects\x", Some(r"C:\Users\Someone")), "~/Projects/x");
    assert_eq!(tilde("c:/users/someone", Some(r"C:\Users\Someone")), "~");
    assert_eq!(tilde(r"C:\Users\SomeoneElse\x", Some(r"C:\Users\Someone")), "C:/Users/SomeoneElse/x");
    assert_eq!(tilde("E:/Game", Some(r"C:\Users\Someone")), "E:/Game");
}

// ---------- sources ----------

#[test]
fn sources_find_all_three_providers_and_label_without_folder_names() {
    let home = tmp("home");
    // Claude: default + one more account whose `projects` is a copy (no junction in tests) of another root.
    let p = home.join(".claude").join("projects").join("C--proj");
    std::fs::create_dir_all(p.join("s1").join("subagents")).unwrap();
    write(&p.join("s1.jsonl"), CLAUDE);
    write(&p.join("s1").join("subagents").join("agent-a1.jsonl"), &claude_line("sa", "user", "sub brief", "2026-12-01T00:00:00Z"));
    write(&p.join("s2.jsonl"), &claude_line("s2", "user", "hello", "2026-12-01T00:00:00Z"));
    let work = home.join(".claude-work");
    std::fs::create_dir_all(work.join("session-env").join("s2")).unwrap();
    write(&work.join(".claude.json"), r#"{"oauthAccount":{"accountUuid":"cccccccc-0000-0000-0000-000000000001","emailAddress":"x@example.com"}}"#);
    // Codex
    let cx = home.join(".codex").join("sessions").join("2025").join("09").join("10");
    std::fs::create_dir_all(&cx).unwrap();
    write(&cx.join("rollout-2025-09-10T08-00-00-0199aaaa-bbbb-7ccc-8ddd-eeeeeeeeeeee.jsonl"), CODEX);
    // Antigravity (second account)
    let ag = home.join(".antigravity-two").join(".gemini").join("antigravity-cli");
    let logs = ag.join("brain").join("conv-1").join(".system_generated").join("logs");
    std::fs::create_dir_all(&logs).unwrap();
    write(&logs.join("transcript_full.jsonl"), AGY);
    write(&logs.join("transcript.jsonl"), "{}\n");

    let accs = sources::accounts(&home, None);
    let kinds: Vec<(Fmt, bool)> = accs.iter().map(|a| (a.fmt, a.is_default)).collect();
    assert_eq!(kinds, vec![(Fmt::Claude, true), (Fmt::Claude, false), (Fmt::Codex, true), (Fmt::Agy, false)]);
    let map = sources::claude_session_accounts(&accs);
    assert_eq!(map.get("s2"), Some(&accs[1].key()));
    let srcs = sources::discover(&accs, &map);
    let keys: Vec<&str> = srcs.iter().map(|s| s.key.as_str()).collect();
    assert_eq!(keys, vec!["claude:s1", "claude:s2", "claude:s1/agent-a1", "codex:0199aaaa-bbbb-7ccc-8ddd-eeeeeeeeeeee", "antigravity:conv-1"]);
    assert!(srcs[4].path.ends_with("transcript_full.jsonl"));
    assert_eq!(srcs[1].account, accs[1].key(), "session-env says s2 is from the second account");
    assert_eq!(srcs[2].parent.as_deref(), Some("claude:s1"));
    assert!(srcs[2].sub);

    // Labels: Orchestra's names when known, otherwise neutral; never the folder name.
    let state = json!({"accounts": [{"dir": work.to_string_lossy(), "name": "Job", "provider": "claude"}]}).to_string();
    let labels = sources::labels(&accs, Some(&state));
    assert_eq!(labels[&accs[0].key()], "Claude · default");
    assert_eq!(labels[&accs[1].key()], "Claude · Job");
    assert_eq!(labels[&accs[3].key()], "Antigravity · 1");
    assert!(labels.values().all(|l| !l.contains("two") && !l.contains(".claude")));
    // A name that only repeats the folder (what Orchestra gives detected accounts) is not used as a label.
    let agy_dir = accs[3].dir.to_string_lossy().into_owned();
    for name in ["two", "antigravity-two", ".antigravity-two", "TWO"] {
        let st2 = json!({"accounts": [{"dir": agy_dir, "name": name, "provider": "antigravity"}]}).to_string();
        assert_eq!(sources::labels(&accs, Some(&st2))[&accs[3].key()], "Antigravity · 1", "name {name}");
    }

    // Full pass: the session-owner line moves s1 to the account with that accountUuid.
    let d = tmp("pass");
    let idx = index(&d);
    let st = idx.pass(&home, None, Some(&state));
    assert_eq!(st.files_read, 5);
    let h = idx.search(&q("PackedByteArray")).unwrap().hits;
    assert_eq!(h[0].account, "Claude · Job", "{h:#?}");
    assert_eq!(h[0].title.as_deref(), Some("Fix the Godot export"));
    let h = idx.search(&q("carpeta padre")).unwrap().hits;
    assert_eq!(h[0].provider, "antigravity");
    assert_eq!(h[0].account, "Antigravity · 1");
    let h = idx.search(&q("deploy key")).unwrap().hits;
    assert_eq!(h[0].provider, "codex");
    assert_eq!(h[0].project.as_deref(), Some("C:/Users/demo/Projects/server"));
    let h = idx.search(&q("sub brief")).unwrap().hits;
    assert!(h[0].subagent);
}

#[test]
fn agy_workspace_prefers_non_temp_uri() {
    let blob = b"\x0a\x20file:///C:/Users/x/AppData/Local/Temp/consejo-1\x12\x10file:///E:/Game%20Dev/server\x1a";
    assert_eq!(sources::workspace_from_blob(blob).as_deref(), Some("E:/Game Dev/server"));
    assert_eq!(sources::workspace_from_blob(b"none").as_deref(), None);
}

/// Real run over this PC's transcripts (read-only). Run by hand:
/// `HIST_REAL_DIR=E:\...\dev-data cargo test --bins real_corpus -- --ignored --nocapture`
#[test]
#[ignore]
fn real_corpus() {
    let dir = PathBuf::from(std::env::var("HIST_REAL_DIR").expect("HIST_REAL_DIR"));
    let idx = Index::open(&dir.join("history").join("index.sqlite")).unwrap();
    let home = PathBuf::from(std::env::var("USERPROFILE").unwrap());
    let state = std::fs::read_to_string(dir.join("state.json")).ok();
    let st = idx.pass(&home, None, state.as_deref());
    println!("PASS {st:?}");
    println!("STATUS {:?}", idx.status());
    let queries = std::env::var("HIST_QUERIES").unwrap_or_else(|_| "BD_GODOT_FIJO".into());
    for qq in queries.split('|') {
        let mut x = q(qq);
        x.limit = 5;
        x.include_current = false;
        let out = idx.search(&x).unwrap();
        println!("\nQUERY {qq:?} → {} hits in {} ms (excluded current: {:?})", out.hits.len(), out.ms, out.excluded_current);
        for h in &out.hits {
            println!("  {} | {} | {} | {} | {}{} | seq {} | {}", h.date.as_deref().unwrap_or("?"), h.account, h.project.as_deref().unwrap_or("-"), h.session, h.role, if h.subagent { " (sub)" } else { "" }, h.seq, parse::clip(&h.snippet, 220));
        }
    }
}

