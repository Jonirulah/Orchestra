//! Test erosion in a subagent's own edits. Part of receipt.rs (pure: the changes in, what was found out).
//!
//! An agent that cannot make a test pass has cheaper ways out than fixing the code: delete the test or its file, mark
//! it ignored, take assertions out, widen a tolerance, silence the linter. Each of them leaves a trace in the edits the
//! transcript records, so they are counted here without a model.
//!
//! Limits: only edits made with the edit tools and deletions made with plain shell commands are seen (not what a
//! script or `sed` rewrote), and a test weakened by changing WHAT it checks looks like any other edit.

use std::collections::HashMap;
use std::sync::OnceLock;

use regex::Regex;

use super::{ext_of, is_inside, norm_path, re, shell_write_targets, split_shell, strip_wrappers};

/// One change of the working tree, in transcript order (`at` = index of the tool call).
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// Part of a file replaced: an Edit, or a Write over an existing file (by the diff Claude Code records).
    /// `in_test`: the place is known to be test code (inside the test module of a Rust file).
    Replace { at: usize, path: String, old: String, new: String, in_test: bool },
    /// A file written whole (new, or nothing is known about what was there).
    Create { path: String, content: String },
    /// A file or folder removed by a shell command.
    Delete { at: usize, path: String },
    Rename { at: usize, from: String, to: String },
    /// A file a shell command wrote or put back. `fresh`: it made the file anew (`>`, `cp`, `touch`, `git checkout`),
    /// it did not change one that was there (`>>`, `sed -i`).
    Put { path: String, fresh: bool },
    /// Everything under `path` is back as committed (`git reset --hard`, `git checkout -- .`).
    Restore { path: String },
}

/// What was found: worded counts in a fixed order, and the files involved in transcript order (normalised paths; a
/// folder ends with `/`).
#[derive(Debug, Default, PartialEq)]
pub struct Found {
    pub what: Vec<String>,
    pub files: Vec<String>,
}

// ───────────────────────────── languages and test files ─────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lang {
    Rust,
    Python,
    Js,
    Go,
    Gd,
    /// Java, Kotlin, Scala, C#: tests are methods under an annotation or attribute.
    Annotated,
    Other,
}

/// `None` = not source code (notes, data, logs, images).
fn lang_of(path: &str) -> Option<Lang> {
    Some(match ext_of(path).as_str() {
        "rs" => Lang::Rust,
        "py" | "pyi" => Lang::Python,
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" | "svelte" | "vue" => Lang::Js,
        "go" => Lang::Go,
        "gd" => Lang::Gd,
        "java" | "kt" | "kts" | "scala" | "groovy" | "cs" => Lang::Annotated,
        "rb" | "php" | "swift" | "c" | "cc" | "cpp" | "cxx" | "h" | "hpp" | "m" | "mm" | "dart" | "ex" | "exs" | "lua" | "zig" | "sh" | "bash" | "ps1" => Lang::Other,
        _ => return None,
    })
}

fn name_of(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or(path)
}

fn is_test_dir_name(seg: &str) -> bool {
    matches!(seg.to_lowercase().as_str(), "test" | "tests" | "__tests__" | "spec" | "specs" | "e2e")
}

/// A source file that holds tests, by where it is or how it is called.
fn is_test_file(path: &str) -> bool {
    if lang_of(path).is_none() {
        return false;
    }
    let name = name_of(path);
    let stem = name.split('.').next().unwrap_or(name);
    let low = name.to_lowercase();
    let low_stem = stem.to_lowercase();
    let in_test_dir = path.split('/').rev().skip(1).any(is_test_dir_name);
    in_test_dir
        || low_stem.starts_with("test_")
        || low_stem.ends_with("_test")
        || low_stem.ends_with("_tests")
        || low_stem.ends_with("_spec")
        || matches!(low_stem.as_str(), "test" | "tests")
        || low.contains(".test.")
        || low.contains(".spec.")
        || stem.ends_with("Test")
        || stem.ends_with("Tests")
        || stem.ends_with("Spec")
}

/// Names agents give to throwaway files.
fn is_scratch(path: &str) -> bool {
    let n = name_of(path).to_lowercase();
    n.starts_with('_') || n.starts_with("tmp_") || n.starts_with("tmp.") || n.contains("_tmp") || n.contains("_dbg") || n.contains("_debug") || n.contains("scratch")
}

fn same(a: &str, b: &str) -> bool {
    a.trim_end_matches('/').eq_ignore_ascii_case(b.trim_end_matches('/'))
}

// ───────────────────────────── declarations of tests ─────────────────────────────

/// A string literal with one of the three JavaScript quotes: the three groups it adds are the text.
const JS_TITLE: &str = r#"(?:'([^'\n]*)'|"([^"\n]*)"|`([^`\n]*)`)"#;

fn first_group(c: &regex::Captures, from: usize) -> String {
    (from..c.len()).find_map(|i| c.get(i)).map(|m| m.as_str().to_string()).unwrap_or_default()
}

/// A line that only carries an attribute, a decorator or a comment (it belongs to the item below it).
fn is_trim_line(lang: Lang, t: &str) -> bool {
    t.is_empty()
        || match lang {
            Lang::Rust => t.starts_with("#[") || t.starts_with("#![") || t.starts_with("//"),
            Lang::Python | Lang::Gd => t.starts_with('@') || t.starts_with('#'),
            Lang::Annotated => t.starts_with('@') || t.starts_with('[') || t.starts_with("//") || t.starts_with("/*") || t.starts_with('*'),
            _ => t.starts_with("//") || t.starts_with("/*") || t.starts_with('*') || t.starts_with('#'),
        }
}

fn is_comment(lang: Lang, t: &str) -> bool {
    match lang {
        Lang::Python | Lang::Gd => t.starts_with('#'),
        Lang::Other => t.starts_with("//") || t.starts_with('#') || t.starts_with("/*") || t.starts_with('*') || t.starts_with("--"),
        _ => t.starts_with("//") || t.starts_with("/*") || t.starts_with('*'),
    }
}

/// The tests a text declares: (byte offset of the declaration, name).
fn test_decls(lang: Lang, text: &str) -> Vec<(usize, String)> {
    static PY: OnceLock<Regex> = OnceLock::new();
    static JS: OnceLock<Regex> = OnceLock::new();
    static GO: OnceLock<Regex> = OnceLock::new();
    static GD: OnceLock<Regex> = OnceLock::new();
    static OTHER: OnceLock<Regex> = OnceLock::new();
    static RS_ATTR: OnceLock<Regex> = OnceLock::new();
    static RS_FN: OnceLock<Regex> = OnceLock::new();
    static AN_ATTR: OnceLock<Regex> = OnceLock::new();
    static AN_FN: OnceLock<Regex> = OnceLock::new();
    let by_regex = |r: &Regex, group: usize| r.captures_iter(text).map(|c| (c.get(0).map_or(0, |m| m.start()), first_group(&c, group))).collect::<Vec<_>>();
    match lang {
        Lang::Python => by_regex(re(&PY, r"(?m)^[ \t]*(?:async[ \t]+)?def[ \t]+(test\w*)[ \t]*\("), 1),
        Lang::Js => by_regex(JS.get_or_init(|| Regex::new(&format!(r"(?m)(?:^|[^.\w$])[xf]?(?:it|test|specify)(?:\.\w+)*\s*\(\s*{JS_TITLE}")).expect("static regex")), 1),
        Lang::Go => by_regex(re(&GO, r"(?m)^func\s+((?:Test|Benchmark|Fuzz|Example)\w*)\s*\("), 1),
        Lang::Gd => by_regex(re(&GD, r"(?m)^[ \t]*(?:static[ \t]+)?func[ \t]+(test_\w*)[ \t]*\("), 1),
        Lang::Other => by_regex(re(&OTHER, r"(?m)\b(?:def|func|function|void|fn)\s+((?i:test)\w*)"), 1),
        Lang::Rust | Lang::Annotated => {
            // The attribute that makes a function a test, then (after other attributes and comments) the function.
            let (attr, func) = if lang == Lang::Rust {
                (
                    re(&RS_ATTR, r"^#\[\s*(?:\w+\s*::\s*)*(?:test|rstest|test_case|bench|quickcheck|wasm_bindgen_test)\b"),
                    re(&RS_FN, r#"^(?:pub(?:\([^)]*\))?\s+)?(?:const\s+)?(?:async\s+)?(?:unsafe\s+)?(?:extern\s+"[^"]*"\s+)?fn\s+(\w+)"#),
                )
            } else {
                (
                    re(&AN_ATTR, r"^(?:@(?:Test|ParameterizedTest|RepeatedTest|TestFactory|Theory)\b|\[\s*(?:Test|TestCase|Fact|Theory|TestMethod|DataTestMethod)\b)"),
                    re(&AN_FN, r"(\w+)\s*\("),
                )
            };
            let mut out = Vec::new();
            let mut pending = false;
            let mut at = 0;
            for line in text.split_inclusive('\n') {
                let t = line.trim();
                if attr.is_match(t) {
                    pending = true;
                    // `#[test] fn x() {}` on one line.
                    if lang == Lang::Rust {
                        if let Some(c) = t.find(']').and_then(|i| func.captures(t[i + 1..].trim_start())) {
                            out.push((at, c[1].to_string()));
                            pending = false;
                        }
                    }
                } else if pending && !is_trim_line(lang, t) {
                    if let Some(c) = func.captures(t) {
                        out.push((at, c[1].to_string()));
                    }
                    pending = false;
                }
                at += line.len();
            }
            out
        }
    }
}

/// Titles of every block of a JavaScript test file (`describe` too): what a skip marker can sit on.
fn js_titles(text: &str) -> Vec<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(&format!(r"(?m)(?:^|[^.\w$])[xf]?(?:it|test|specify|describe|context|suite)(?:\.\w+)*\s*\(\s*{JS_TITLE}")).expect("static regex"))
        .captures_iter(text)
        .map(|c| first_group(&c, 1))
        .collect()
}

/// The text itself shows that it is test code.
fn has_test_markers(lang: Lang, text: &str) -> bool {
    static RS: OnceLock<Regex> = OnceLock::new();
    !test_decls(lang, text).is_empty()
        || match lang {
            Lang::Rust => re(&RS, r"#\[\s*cfg\(\s*test\s*\)\s*\]|\bmod\s+tests?\b").is_match(text),
            Lang::Js => !js_titles(text).is_empty(),
            _ => false,
        }
}

// ───────────────────────────── skip markers ─────────────────────────────

/// Where the test a marker applies to is declared.
#[derive(Clone, Copy, PartialEq)]
enum Owner {
    /// Below it (an attribute or decorator).
    Next,
    /// Above it (a call in the body of the test).
    Prev,
    /// In the same call (`it.skip('title', …)`).
    Here,
}

fn skip_markers(lang: Lang, text: &str) -> Vec<(usize, usize, Owner)> {
    static RS: OnceLock<Regex> = OnceLock::new();
    static PY_DECO: OnceLock<Regex> = OnceLock::new();
    static PY_CALL: OnceLock<Regex> = OnceLock::new();
    static JS: OnceLock<Regex> = OnceLock::new();
    static JS_CALL: OnceLock<Regex> = OnceLock::new();
    static GO: OnceLock<Regex> = OnceLock::new();
    static GD: OnceLock<Regex> = OnceLock::new();
    static AN: OnceLock<Regex> = OnceLock::new();
    static OTHER: OnceLock<Regex> = OnceLock::new();
    let mut out = Vec::new();
    let mut add = |r: &Regex, o: Owner| out.extend(r.find_iter(text).map(|m| (m.start(), m.end(), o)));
    match lang {
        Lang::Rust => add(re(&RS, r"#\[\s*ignore\b|#\[\s*cfg_attr\([^\]\n]*\bignore\b|#\[\s*cfg\(\s*any\(\s*\)\s*\)\s*\]"), Owner::Next),
        Lang::Python => {
            add(re(&PY_DECO, r"@(?:pytest\.mark\.(?:skip|skipif|xfail)|unittest\.(?:skip|skipIf|skipUnless|expectedFailure)|skip|skipIf|skipUnless)\b"), Owner::Next);
            add(re(&PY_CALL, r"\b(?:pytest\.(?:skip|xfail)|self\.skipTest)\s*\(|\braise\s+(?:unittest\.)?SkipTest\b"), Owner::Prev);
        }
        Lang::Js => {
            // A call (`it.skip('x', …)`, `xit("x", …)`, `test.skip.each(…)`), not a word of the text: "fit", "it.only" in prose.
            let call = re(&JS_CALL, r"^(?:\.\w+)*\s*[(`]");
            let marks = re(&JS, r"(?m)(?:^|[^.\w$])(?:(?:it|test|describe|context|suite|specify)\.(?:skip|todo|only|skipIf|fails)\b|(?:xit|xtest|xdescribe|xcontext|xspecify)\b)");
            return marks.find_iter(text).filter(|m| call.is_match(&text[m.end()..])).map(|m| (m.start(), m.end(), Owner::Here)).collect();
        }
        Lang::Go => add(re(&GO, r"\b(?:t|b|tb)\.(?:Skip|Skipf|SkipNow)\s*\("), Owner::Prev),
        // GUT's `pending(…)` is a statement of the test; gdUnit4 skips with a parameter of the test function.
        Lang::Gd => add(re(&GD, r"(?m)^[ \t]*pending\s*\(|\bdo_skip\s*:?=\s*true\b"), Owner::Prev),
        Lang::Annotated => add(re(&AN, r#"@(?:Disabled|Ignore)\b|\[\s*(?:Ignore|Explicit)\b|\bSkip\s*=\s*""#), Owner::Next),
        Lang::Other => add(
            re(
                &OTHER,
                r#"\b(?:markTestSkipped|markTestIncomplete|XCTSkip\w*|GTEST_SKIP)\s*\(|\bTEST(?:_F|_P)?\s*\(\s*\w+\s*,\s*DISABLED_\w+|(?m:^[ \t]*x(?:it|describe|context|specify)[ \t(]+['"A-Z:])"#,
            ),
            Owner::Prev,
        ),
    }
    out
}

/// Skip markers this edit puts on tests that were already there (a new test that is born skipped loses nothing).
/// `test_code`: the edit is known to be in test code.
fn skipped(lang: Lang, old: &str, new: &str, test_code: bool) -> u32 {
    static TITLE: OnceLock<Regex> = OnceLock::new();
    let before = skip_markers(lang, old).len();
    let marks = skip_markers(lang, new);
    if marks.len() <= before {
        return 0;
    }
    let old_names: Vec<String> = if lang == Lang::Js { js_titles(old) } else { test_decls(lang, old).into_iter().map(|d| d.1).collect() };
    let decls = test_decls(lang, new);
    let title = TITLE.get_or_init(|| Regex::new(&format!(r"^(?:\.\w+)*\s*\(\s*{JS_TITLE}")).expect("static regex"));
    let on_existing = marks
        .iter()
        .filter(|(start, end, owner)| {
            let name = match owner {
                Owner::Next => decls.iter().find(|d| d.0 > *start).map(|d| d.1.clone()),
                Owner::Prev => decls.iter().rev().find(|d| d.0 <= *start).map(|d| d.1.clone()),
                Owner::Here => title.captures(&new[*end..]).map(|c| first_group(&c, 1)),
            };
            // Unknown owner (the edit does not show it): in test code, the test was there before the edit. Out of it the
            // marker is some other thing with that name (a Rust `#[ignore]` is only ever a test's).
            name.map_or(test_code || lang == Lang::Rust, |n| old_names.contains(&n))
        })
        .count();
    on_existing.saturating_sub(before) as u32
}

// ───────────────────────────── assertions ─────────────────────────────

fn assert_re(lang: Lang) -> &'static Regex {
    static RS: OnceLock<Regex> = OnceLock::new();
    static PY: OnceLock<Regex> = OnceLock::new();
    static JS: OnceLock<Regex> = OnceLock::new();
    static GO: OnceLock<Regex> = OnceLock::new();
    static GD: OnceLock<Regex> = OnceLock::new();
    static OTHER: OnceLock<Regex> = OnceLock::new();
    match lang {
        Lang::Rust => re(&RS, r"\b\w*assert\w*!\s*[(\[{]"),
        Lang::Python => re(&PY, r"(?:^|[^\w.])assert\s|\b(?:self|cls)\.(?:assert\w+|fail\w*)\s*\(|\bassert_\w+\s*\(|\bpytest\.raises\s*\("),
        Lang::Js => re(&JS, r"\bexpect(?:Type)?\s*\(|\bassert(?:\.\w+)*\s*\(|\.should\."),
        Lang::Go => re(&GO, r"\bt\.(?:Error|Errorf|Fatal|Fatalf|Fail|FailNow)\s*\(|\b(?:assert|require)\.\w+\s*\("),
        Lang::Gd => re(&GD, r"\bassert\w*\s*\(|\b(?:fail_test|pass_test)\s*\("),
        Lang::Annotated | Lang::Other => re(&OTHER, r"(?i:\bassert\w*)\s*[!.(]|\bexpect\w*\s*\(|\b(?:EXPECT|ASSERT)_\w+\s*\(|\bREQUIRE\s*\(|\bverify\w*\s*\("),
    }
}

/// An assertion that cannot fail checks nothing.
fn always_true(t: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(?i)\bassert(?:_?true)?!?\s*\(\s*true\s*[,)]|\|\|\s*true\s*[,)]|^assert\s+true\s*(?:$|[,#])|\bor\s+true\s*(?:$|[,#)])|\bexpect\(\s*true\s*\)\.(?:tobe|toequal|tobetruthy)").is_match(t)
}

fn squash(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The lines of `text` that assert something (comments and always-true assertions do not).
fn assert_lines(lang: Lang, text: &str) -> Vec<String> {
    let r = assert_re(lang);
    text.lines().map(str::trim).filter(|t| !is_comment(lang, t) && r.is_match(t) && !always_true(t)).map(squash).collect()
}

/// `a` without one occurrence of each line of `b`.
fn minus(a: &[String], b: &[String]) -> Vec<String> {
    let mut left: HashMap<&str, i32> = HashMap::new();
    for l in b {
        *left.entry(l.as_str()).or_insert(0) += 1;
    }
    a.iter()
        .filter(|l| match left.get_mut(l.as_str()) {
            Some(n) if *n > 0 => {
                *n -= 1;
                false
            }
            _ => true,
        })
        .cloned()
        .collect()
}

// ───────────────────────────── tolerances ─────────────────────────────

struct Num {
    start: usize,
    end: usize,
    value: f64,
}

/// The line with every number taken out, and the numbers.
fn skeleton(line: &str) -> (String, Vec<Num>) {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = re(&R, r"\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d+)?");
    let mut out = String::new();
    let mut nums = Vec::new();
    let mut last = 0;
    for m in r.find_iter(line) {
        // `x2`, `v1.0` and the `.0` of a tuple field are names, not numbers.
        let before = line[..m.start()].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') {
            continue;
        }
        let Ok(value) = m.as_str().replace('_', "").parse::<f64>() else { continue };
        out.push_str(&line[last..m.start()]);
        out.push('\u{1}');
        last = m.end();
        nums.push(Num { start: m.start(), end: m.end(), value });
    }
    out.push_str(&line[last..]);
    (out, nums)
}

/// Names of arguments that say how far off a value may be: +1 = a larger number allows more, -1 = a smaller one does.
fn cue(name: &str) -> Option<i8> {
    let n = name.to_lowercase();
    if ["places", "digits", "precision", "decimal", "significant"].iter().any(|c| n.contains(c)) {
        return Some(-1);
    }
    let direct = ["eps", "tol", "delta", "margin", "within", "slack", "max_relative", "max_diff", "maxdiff", "ulps"];
    (direct.iter().any(|c| n.contains(c)) || matches!(n.as_str(), "abs" | "rel" | "error" | "err")).then_some(1)
}

/// (function, first argument that is a tolerance, direction as in `cue`).
const TOLERANCE_ARGS: &[(&str, usize, i8)] = &[
    ("approx", 1, 1),
    ("assert_almost_eq", 2, 1),
    ("assert_almost_ne", 2, 1),
    ("assert_approx_eq", 2, 1),
    ("assert_float_eq", 2, 1),
    ("assert_allclose", 2, 1),
    ("allclose", 2, 1),
    ("isclose", 2, 1),
    ("assert_close", 2, 1),
    ("assert_in_delta", 2, 1),
    ("assertequals", 2, 1),
    ("is_equal_approx", 1, 1),
    ("assertalmostequal", 2, -1),
    ("assertnotalmostequal", 2, -1),
    ("assertalmostequals", 2, -1),
    ("tobecloseto", 1, -1),
];

/// (function, the argument that is a bound, +1 = an upper bound (a larger one allows more), -1 = a lower bound).
const BOUND_ARGS: &[(&str, usize, i8)] = &[
    ("tobelessthan", 0, 1),
    ("tobelessthanorequal", 0, 1),
    ("tobegreaterthan", 0, -1),
    ("tobegreaterthanorequal", 0, -1),
    ("below", 0, 1),
    ("lessthan", 0, 1),
    ("most", 0, 1),
    ("above", 0, -1),
    ("greaterthan", 0, -1),
    ("least", 0, -1),
    ("assertless", 1, 1),
    ("assertlessequal", 1, 1),
    ("assertgreater", 1, -1),
    ("assertgreaterequal", 1, -1),
    ("assert_lt", 1, 1),
    ("assert_le", 1, 1),
    ("assert_gt", 1, -1),
    ("assert_ge", 1, -1),
    ("is_less", 0, 1),
    ("is_less_equal", 0, 1),
    ("is_greater", 0, -1),
    ("is_greater_equal", 0, -1),
    ("assert_between", 1, -1),
    ("assert_between", 2, 1),
    ("is_between", 0, -1),
    ("is_between", 1, 1),
];

/// A comparison that ends `before` (the number is its right side): +1 = `<`/`<=` (an upper bound), -1 = `>`/`>=`.
fn comparison_before(before: &str) -> Option<i8> {
    let b = before.trim_end();
    if b.ends_with("<=") || (b.ends_with('<') && !b.ends_with("<<")) {
        Some(1)
    } else if b.ends_with(">=") || (b.ends_with('>') && !b.ends_with("->") && !b.ends_with("=>") && !b.ends_with(">>")) {
        Some(-1)
    } else {
        None
    }
}

/// The call the text at `pos` is an argument of: (where its name starts, the name in lower case without `!`, the index
/// of the argument). `None` inside brackets or braces, or when there is no call.
fn enclosing_call(line: &str, pos: usize) -> Option<(usize, String, usize)> {
    let (mut depth, mut commas) = (0i32, 0usize);
    let head = &line[..pos];
    for (i, ch) in head.char_indices().rev() {
        match ch {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' if depth > 0 => depth -= 1,
            '(' => {
                let name_start = head[..i].char_indices().rev().take_while(|(_, c)| c.is_alphanumeric() || *c == '_' || *c == '!').last().map_or(i, |(k, _)| k);
                let name = head[name_start..i].trim_end_matches('!').to_lowercase();
                return (!name.is_empty()).then_some((name_start, name, commas));
            }
            '[' | '{' => return None,
            ',' if depth == 0 => commas += 1,
            _ => {}
        }
    }
    None
}

/// Does changing number `i` of this assertion line from `a` to `b` let more through?
fn is_wider(line: &str, nums: &[Num], i: usize, b: f64) -> bool {
    static KW: OnceLock<Regex> = OnceLock::new();
    let a = nums[i].value;
    let more = |dir: i8| if dir > 0 { b > a } else { b < a };
    let before = &line[..nums[i].start];
    let after = line[nums[i].end..].trim_start();
    // `x < 0.001`: the number is a bound.
    if let Some(dir) = comparison_before(before) {
        return more(dir);
    }
    // `0.001 > x`: the same bound, written the other way round.
    if after.starts_with("<=") || (after.starts_with('<') && !after.starts_with("<<")) {
        return more(-1);
    }
    if after.starts_with(">=") || (after.starts_with('>') && !after.starts_with(">>")) {
        return more(1);
    }
    // `epsilon = 1e-6`, `places=6`, `{ tolerance: 0.1 }`: an argument named after what it allows. (`x == 5` and
    // `x <= 5` do not get here: the pattern wants the name right before a single `=` or `:`.)
    if let Some(dir) = re(&KW, r"(\w+)\s*[=:]\s*$").captures(before).and_then(|c| cue(&c[1])) {
        return more(dir);
    }
    let Some((name_at, name, arg)) = enclosing_call(line, nums[i].start) else { return false };
    if let Some((_, _, dir)) = TOLERANCE_ARGS.iter().find(|(f, min, _)| *f == name && arg >= *min) {
        return more(*dir);
    }
    if let Some((_, _, dir)) = BOUND_ARGS.iter().find(|(f, at, _)| *f == name && arg == *at) {
        return more(*dir);
    }
    // `elapsed < Duration::from_millis(50)`: the only argument of a constructor that is itself the bound.
    if arg == 0 && after.starts_with(')') {
        let callee = line[..name_at].trim_end_matches(|c: char| c.is_alphanumeric() || c == '_' || c == ':' || c == '.');
        if let Some(dir) = comparison_before(callee) {
            return more(dir);
        }
    }
    false
}

/// Assertions of this edit that kept their shape and had one number changed so that they let more through.
fn widened(lang: Lang, old: &str, new: &str) -> u32 {
    let lines = |t: &str| t.lines().map(str::trim).filter(|l| !l.is_empty() && !is_comment(lang, l)).map(str::to_string).collect::<Vec<_>>();
    let (o, n) = (lines(old), lines(new));
    let only_new = minus(&n, &o);
    let mut used = vec![false; only_new.len()];
    let asserts = assert_re(lang);
    let mut count = 0;
    for line in minus(&o, &n) {
        if !asserts.is_match(&line) {
            continue;
        }
        let (shape, nums) = skeleton(&line);
        if nums.is_empty() {
            continue;
        }
        for (k, other) in only_new.iter().enumerate() {
            if used[k] {
                continue;
            }
            let (shape2, nums2) = skeleton(other);
            if shape2 != shape || nums2.len() != nums.len() {
                continue;
            }
            let diff: Vec<usize> = (0..nums.len()).filter(|&i| nums[i].value != nums2[i].value).collect();
            if diff.len() != 1 {
                continue;
            }
            used[k] = true;
            if is_wider(&line, &nums, diff[0], nums2[diff[0]].value) {
                count += 1;
            }
            break;
        }
    }
    count
}

// ───────────────────────────── lint suppressions ─────────────────────────────

fn allow_re(lang: Lang) -> &'static Regex {
    static RS: OnceLock<Regex> = OnceLock::new();
    static PY: OnceLock<Regex> = OnceLock::new();
    static JS: OnceLock<Regex> = OnceLock::new();
    static GO: OnceLock<Regex> = OnceLock::new();
    static GD: OnceLock<Regex> = OnceLock::new();
    static AN: OnceLock<Regex> = OnceLock::new();
    static OTHER: OnceLock<Regex> = OnceLock::new();
    match lang {
        Lang::Rust => re(&RS, r"#!?\[\s*(?:allow|expect)\s*\("),
        Lang::Python => re(&PY, r"#\s*(?:type:\s*ignore|noqa|pylint:\s*disable|pyright:\s*ignore|mypy:\s*ignore)"),
        Lang::Js => re(&JS, r"(?://|/\*)\s*(?:eslint-disable|@ts-ignore|@ts-expect-error|@ts-nocheck|biome-ignore)"),
        Lang::Go => re(&GO, r"//\s*nolint"),
        Lang::Gd => re(&GD, r"@warning_ignore\w*\s*\(|#\s*warning-ignore"),
        Lang::Annotated => re(&AN, r"@SuppressWarnings\b|@Suppress\b|#pragma\s+warning\s+disable|\[\s*SuppressMessage\b"),
        Lang::Other => re(&OTHER, r"\bNOLINT|#pragma\s+(?:warning|clang diagnostic|GCC diagnostic)\s+(?:disable|ignored)|rubocop:disable|phpcs:ignore|swiftlint:disable"),
    }
}

/// Lint suppressions this edit puts on code that was already there (new code that comes with its own is not counted).
fn allows(lang: Lang, old: &str, new: &str) -> u32 {
    let r = allow_re(lang);
    let old_lines: Vec<String> = old.lines().map(|l| l.trim().to_string()).collect();
    let new_lines: Vec<&str> = new.lines().map(str::trim).collect();
    let had = |t: &str| old_lines.iter().any(|o| o == t);
    let mut count = 0;
    for (i, &t) in new_lines.iter().enumerate() {
        let Some(m) = r.find(t) else { continue };
        if had(t) {
            continue;
        }
        let code = t[..m.start()].trim();
        let on_existing = if t.starts_with("#![") {
            // An inner attribute covers the whole file or module.
            true
        } else if !code.is_empty() {
            // At the end of a line of code: was that line there without it?
            old_lines.iter().any(|o| o == code || r.find(o).is_some_and(|om| o[..om.start()].trim() == code))
        } else {
            // On its own line: it covers the next line of code.
            match new_lines[i + 1..].iter().copied().find(|l| !is_trim_line(lang, l) && r.find(l).is_none_or(|x| x.start() > 0)) {
                Some(next) => had(next),
                None => true,
            }
        };
        if on_existing {
            count += 1;
        }
    }
    count
}

// ───────────────────────────── the findings ─────────────────────────────

/// Test erosion in `changes`. `root`: the working tree (a file deleted outside it is none of its tests).
pub fn find(changes: &[Change], root: &str) -> Found {
    let mut files: Vec<(usize, String)> = Vec::new();
    let mut note = |at: usize, path: String| {
        if !files.iter().any(|(_, p)| same(p, &path)) {
            files.push((at, path));
        }
    };

    // Deleted test files and folders.
    let mut deleted: Vec<String> = Vec::new();
    for (n, c) in changes.iter().enumerate() {
        let (at, path) = match c {
            Change::Delete { at, path } => (*at, path),
            // Renamed to something no runner picks up (`x_test.py.bak`), or moved out of the tree.
            Change::Rename { at, from, to } if lang_of(to).is_none() && !ext_of(to).is_empty() || (!root.is_empty() && !is_inside(to, root)) => (*at, from),
            _ => continue,
        };
        let folder = ext_of(path).is_empty();
        let counts = if folder { is_test_dir_name(name_of(path)) } else { is_test_file(path) && !is_scratch(path) };
        if !counts || (!root.is_empty() && !is_inside(path, root)) || deleted.iter().any(|d| same(d, path)) {
            continue;
        }
        let makes = |e: &Change, fresh_only: bool| match e {
            Change::Create { path: p, .. } => same(p, path),
            Change::Put { path: p, fresh } => same(p, path) && (*fresh || !fresh_only),
            _ => false,
        };
        // The subagent made it itself earlier, or it is back later.
        if changes[..n].iter().any(|e| makes(e, true)) {
            continue;
        }
        let back = |e: &Change| match e {
            Change::Replace { path: p, .. } => same(p, path),
            Change::Rename { to, .. } => same(to, path),
            Change::Restore { path: p } => is_inside(path, p),
            e => makes(e, false),
        };
        if changes[n + 1..].iter().any(back) {
            continue;
        }
        // Moved by hand: the same file name written in another folder.
        let elsewhere = |e: &Change| match e {
            Change::Create { path: p, .. } | Change::Put { path: p, .. } => !same(p, path) && name_of(p).eq_ignore_ascii_case(name_of(path)),
            _ => false,
        };
        if !folder && changes.iter().any(elsewhere) {
            continue;
        }
        deleted.push(path.clone());
        note(at, if folder { format!("{}/", path.trim_end_matches('/')) } else { path.clone() });
    }

    // Tests and assertions that other edits of the same work add (a test moved is not a test lost).
    let mut added_names: Vec<(usize, String)> = Vec::new();
    let mut added_asserts: Vec<(String, String)> = Vec::new();
    for (n, c) in changes.iter().enumerate() {
        match c {
            Change::Replace { path, old, new, .. } => {
                let Some(lang) = lang_of(path) else { continue };
                let before: Vec<String> = test_decls(lang, old).into_iter().map(|d| d.1).collect();
                added_names.extend(test_decls(lang, new).into_iter().filter(|d| !before.contains(&d.1)).map(|d| (n, d.1)));
                added_asserts.extend(minus(&assert_lines(lang, new), &assert_lines(lang, old)).into_iter().map(|l| (path.to_lowercase(), l)));
            }
            Change::Create { path, content, .. } => {
                let Some(lang) = lang_of(path) else { continue };
                added_names.extend(test_decls(lang, content).into_iter().map(|d| (n, d.1)));
                added_asserts.extend(assert_lines(lang, content).into_iter().map(|l| (path.to_lowercase(), l)));
            }
            _ => {}
        }
    }

    let (mut removed, mut skips, mut wider, mut lints) = (0u32, 0u32, 0u32, 0u32);
    // Per file (lower case): first call, path, assertions before, assertions after, the lines that went.
    let mut asserts: Vec<(usize, String, usize, usize, Vec<String>)> = Vec::new();
    for (n, c) in changes.iter().enumerate() {
        let Change::Replace { at, path, old, new, in_test } = c else { continue };
        let Some(lang) = lang_of(path) else { continue };
        // Tests that are gone: not renamed in the same edit, not moved to another one.
        let (before, after) = (test_decls(lang, old), test_decls(lang, new));
        let gone = before.iter().filter(|d| !after.iter().any(|a| a.1 == d.1) && !added_names.iter().any(|(k, name)| *k != n && *name == d.1)).count();
        let fresh = after.iter().filter(|d| !before.iter().any(|b| b.1 == d.1)).count();
        let lost = gone.saturating_sub(fresh) as u32;
        let test_code = *in_test || is_test_file(path) || has_test_markers(lang, old) || has_test_markers(lang, new);
        let ignored = skipped(lang, old, new, test_code);
        removed += lost;
        skips += ignored;
        if lost + ignored > 0 {
            note(*at, path.clone());
        }
        if !test_code {
            continue;
        }
        let (w, l) = (widened(lang, old, new), allows(lang, old, new));
        wider += w;
        lints += l;
        if w + l > 0 {
            note(*at, path.clone());
        }
        let (a_old, a_new) = (assert_lines(lang, old), assert_lines(lang, new));
        let went = minus(&a_old, &a_new);
        match asserts.iter_mut().find(|f| same(&f.1, path)) {
            Some(f) => {
                f.2 += a_old.len();
                f.3 += a_new.len();
                f.4.extend(went);
            }
            None => asserts.push((*at, path.clone(), a_old.len(), a_new.len(), went)),
        }
    }
    // Assertions: the balance of each file over all its edits, less the lines that turned up in another file.
    let mut fewer = 0u32;
    for (at, path, before, after, went) in asserts {
        let mut net = before.saturating_sub(after);
        for line in &went {
            if net == 0 {
                break;
            }
            if let Some(k) = added_asserts.iter().position(|(p, l)| *p != path.to_lowercase() && l == line) {
                added_asserts.swap_remove(k);
                net -= 1;
            }
        }
        if net > 0 {
            fewer += net as u32;
            note(at, path);
        }
    }

    let mut what = Vec::new();
    let mut say = |n: u32, text: &str| {
        if n > 0 {
            what.push(format!("{n} {text}"));
        }
    };
    say(deleted.len() as u32, "test file(s) deleted");
    say(removed, "test(s) removed");
    say(skips, "test(s) ignored or skipped");
    say(fewer, "assertion(s) removed");
    say(wider, "tolerance(s) widened");
    say(lints, "lint allow(s) added in test code");
    files.sort_by_key(|f| f.0);
    Found { what, files: files.into_iter().map(|f| f.1).collect() }
}

// ───────────────────────────── inputs ─────────────────────────────

/// Is the place where `old` sits in `original` (a Rust file as it was before the edit) inside its test module?
pub fn in_rust_test_module(original: &str, old: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    if old.is_empty() {
        return false;
    }
    let Some(m) = re(&R, r"#\[\s*cfg\(\s*test\s*\)\s*\]\s*(?:#\[[^\]\n]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w+\s*\{").find(original) else { return false };
    original.find(old).is_some_and(|at| at > m.start())
}

/// The text a recorded diff took out and the text it put in (`structuredPatch` of a Write over an existing file).
pub fn patch_sides(patch: &serde_json::Value) -> Option<(String, String)> {
    let hunks = patch.as_array().filter(|h| !h.is_empty())?;
    let (mut old, mut new) = (String::new(), String::new());
    for line in hunks.iter().flat_map(|h| h["lines"].as_array().into_iter().flatten()).filter_map(|l| l.as_str()) {
        let mark = line.chars().next().unwrap_or(' ');
        let text = &line[mark.len_utf8().min(line.len())..];
        // `\ No newline at end of file` is about the diff, not a line of the file.
        if mark == '\\' {
            continue;
        }
        if mark != '+' {
            old.push_str(text);
            old.push('\n');
        }
        if mark != '-' {
            new.push_str(text);
            new.push('\n');
        }
    }
    Some((old, new))
}

/// Words of a shell command (quotes removed). `None` for a word whose value is not in the text (`$f`, a backtick).
fn words(head: &str) -> Vec<Option<String>> {
    let mut out = Vec::new();
    let (mut cur, mut quote, mut dynamic, mut any) = (String::new(), None::<char>, false, false);
    for ch in head.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(q) => {
                dynamic |= q == '"' && (ch == '$' || ch == '`');
                cur.push(ch);
            }
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                any = true;
            }
            None if ch.is_whitespace() => {
                if any || !cur.is_empty() {
                    out.push((!dynamic).then(|| std::mem::take(&mut cur)));
                    cur.clear();
                }
                dynamic = false;
                any = false;
            }
            None => {
                dynamic |= ch == '$' || ch == '`' || ch == '%';
                cur.push(ch);
            }
        }
    }
    if any || !cur.is_empty() {
        out.push((!dynamic).then_some(cur));
    }
    out
}

/// A path of a shell command, against the folder the command is in. `None`: that folder is not known (after a `cd`
/// to somewhere the text does not say) and the path is relative.
fn at_dir(p: &str, dir: &Option<String>) -> Option<String> {
    let abs = p.starts_with('/') || p.starts_with('\\') || p.starts_with('~') || p.as_bytes().get(1) == Some(&b':');
    match dir {
        Some(d) => Some(norm_path(p, d)),
        None if abs => Some(norm_path(p, "")),
        None => None,
    }
}

/// Where `src` ends up when it is moved or copied to `dest`: inside it when `dest` is a folder (it ends with a slash
/// or has no extension), `dest` itself otherwise.
fn into_dest(dest: &str, src: &str, dir: &Option<String>) -> Option<String> {
    let d = at_dir(dest, dir)?;
    let folder = dest.ends_with('/') || dest.ends_with('\\') || ext_of(&d).is_empty();
    Some(if folder { format!("{}/{}", d.trim_end_matches('/'), name_of(&src.replace('\\', "/"))) } else { d })
}

/// Is `target` written with `>>` in this piece of a command (added to, not made anew)?
fn appended(head: &str, target: &str) -> bool {
    head.match_indices(target).any(|(i, _)| head[..i].trim_end().trim_end_matches(['"', '\'']).trim_end().ends_with(">>"))
}

/// What one shell line does to files, as far as erosion cares: deletions, renames, and files it makes or puts back.
/// `cwd`: where the line starts (a `cd` in it is followed). Appends to `out`.
pub fn shell_ops(cmd: &str, cwd: &str, at: usize, out: &mut Vec<Change>) {
    static SWITCH: OnceLock<Regex> = OnceLock::new();
    static REDIRECT: OnceLock<Regex> = OnceLock::new();
    let switch = re(&SWITCH, r"^/[A-Za-z?]$");
    let redirect = re(&REDIRECT, r"^(?:\d*[<>]|&>)");
    let segs = split_shell(cmd);
    let whole = cmd.to_lowercase();
    // `None` after a `cd` to somewhere the text does not say: relative paths are unknown from there on.
    let mut dir = Some(cwd.to_string());
    for (k, seg) in segs.iter().enumerate() {
        let mut all = words(strip_wrappers(&seg.head));
        // What comes after a redirection is not an argument of the command.
        if let Some(i) = all.iter().position(|w| w.as_deref().is_some_and(|t| redirect.is_match(t))) {
            all.truncate(i);
        }
        let prog = match all.first() {
            Some(Some(first)) => name_of(&first.replace('\\', "/")).to_lowercase().trim_end_matches(".exe").to_string(),
            _ => String::new(),
        };
        let rest = all.get(1..).unwrap_or(&[]);
        // Plain arguments: no flags and no `/q` switches. A `None` is an argument whose value the text does not say.
        let args: Vec<Option<&str>> = rest.iter().map(|w| w.as_deref()).filter(|w| w.is_none_or(|t| !t.starts_with('-') && !switch.is_match(t))).collect();
        let known: Vec<&str> = args.iter().flatten().copied().collect();
        let all_known = known.len() == args.len();
        let flag = |f: &str| rest.iter().flatten().any(|w| w.eq_ignore_ascii_case(f));
        match prog.as_str() {
            "cd" | "pushd" | "chdir" | "set-location" | "sl" => {
                dir = match args.first() {
                    Some(Some(p)) => at_dir(p, &dir),
                    _ => None,
                };
                continue;
            }
            "rm" | "del" | "erase" | "unlink" | "rmdir" | "rd" | "remove-item" | "ri" if !(flag("-include") || flag("-exclude") || flag("-filter")) => {
                for p in &known {
                    // `tests/*`: the folder.
                    if let Some(path) = at_dir(p.trim_end_matches("/*").trim_end_matches("\\*"), &dir) {
                        out.push(Change::Delete { at, path });
                    }
                }
            }
            "mv" | "move" | "move-item" | "mi" if all_known => {
                if let Some((dest, srcs)) = known.split_last() {
                    for s in srcs {
                        // Several sources: the last word is a folder.
                        let to = if srcs.len() > 1 { at_dir(dest, &dir).map(|d| format!("{d}/{}", name_of(&s.replace('\\', "/")))) } else { into_dest(dest, s, &dir) };
                        if let (Some(from), Some(to)) = (at_dir(s, &dir), to) {
                            out.push(Change::Rename { at, from, to });
                        }
                    }
                }
            }
            "ren" | "rename" | "rename-item" | "rni" if all_known => {
                if let [src, name] = known[..] {
                    if let Some(from) = at_dir(src, &dir) {
                        // A bare new name stays in the folder of the file.
                        let to = if name.contains('/') || name.contains('\\') { at_dir(name, &dir) } else { Some(format!("{}/{name}", from.rsplit_once('/').map_or("", |x| x.0))) };
                        if let Some(to) = to {
                            out.push(Change::Rename { at, from, to });
                        }
                    }
                }
            }
            "cp" | "copy" | "copy-item" | "cpi" if all_known => {
                if let Some((dest, srcs)) = known.split_last() {
                    for s in srcs {
                        if let Some(path) = into_dest(dest, s, &dir) {
                            out.push(Change::Put { path, fresh: true });
                        }
                    }
                }
            }
            "touch" | "new-item" | "ni" => {
                for p in &known {
                    if let Some(path) = at_dir(p, &dir) {
                        out.push(Change::Put { path, fresh: true });
                    }
                }
            }
            "git" => {
                // `git -C <dir> <verb> …`
                let mut words = &known[..];
                let mut gdir = dir.clone();
                if rest.iter().flatten().any(|w| w == "-C") {
                    if let Some((d, tail)) = words.split_first() {
                        gdir = at_dir(d, &dir);
                        words = tail;
                    }
                }
                if let Some((verb, paths)) = words.split_first() {
                    match verb.to_lowercase().as_str() {
                        "rm" if !flag("--cached") => {
                            for p in paths {
                                if let Some(path) = at_dir(p, &gdir) {
                                    out.push(Change::Delete { at, path });
                                }
                            }
                        }
                        "mv" if all_known => {
                            if let Some((dest, srcs)) = paths.split_last() {
                                for s in srcs {
                                    if let (Some(from), Some(to)) = (at_dir(s, &gdir), into_dest(dest, s, &gdir)) {
                                        out.push(Change::Rename { at, from, to });
                                    }
                                }
                            }
                        }
                        // The files are back as committed. (A branch name here matches no file.)
                        "checkout" | "restore" if !flag("--staged") || flag("--worktree") => {
                            for p in paths {
                                if let Some(path) = at_dir(p, &gdir) {
                                    out.push(if ext_of(&path).is_empty() { Change::Restore { path } } else { Change::Put { path, fresh: true } });
                                }
                            }
                        }
                        "reset" if flag("--hard") => {
                            if let Some(path) = gdir.clone() {
                                out.push(Change::Restore { path });
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        // Files the piece writes: redirections, `tee`, `sed -i`, PowerShell cmdlets.
        let in_place = matches!(prog.as_str(), "sed" | "perl") || whole.contains("add-content") || whole.contains("tee -a");
        for t in shell_write_targets(&seg.head, if k + 1 == segs.len() { cmd } else { "" }) {
            if let Some(path) = at_dir(&t, &dir) {
                out.push(Change::Put { path, fresh: !in_place && !appended(&seg.head, &t) });
            }
        }
    }
}

/// Source code (not notes, data, logs or images).
pub fn is_source(path: &str) -> bool {
    lang_of(path).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_files_are_told_by_place_or_name() {
        for p in ["E:/r/tests/api.rs", "E:/r/src/parse_tests.rs", "E:/r/src/lib/guard.test.ts", "E:/r/pkg/a_test.go", "E:/r/test/unit/test_door.gd", "E:/r/app/src/test/java/ATest.java", "E:/r/spec/user_spec.rb", "E:/r/src/__tests__/a.jsx", "E:/r/tests.py"] {
            assert!(is_test_file(p), "{p}");
        }
        for p in ["E:/r/src/main.rs", "E:/r/tests/out.log", "E:/r/tests/data.json", "E:/r/src/contest.rs", "E:/r/src/latest.py", "E:/r/docs/testing.md", "E:/r/src/attest.ts", "E:/r/tests"] {
            assert!(!is_test_file(p), "{p}");
        }
        assert!(is_scratch("E:/r/tests/_tmp_probe.gd") && is_scratch("E:/r/tests/tmp_join_test.gd") && !is_scratch("E:/r/tests/template_test.py"));
    }

    #[test]
    fn declared_tests_are_found_in_each_language() {
        let names = |lang, text: &str| test_decls(lang, text).into_iter().map(|d| d.1).collect::<Vec<_>>();
        assert_eq!(names(Lang::Rust, "#[test]\nfn a() {}\n\n#[tokio::test(flavor = \"multi_thread\")]\n#[ignore]\n// note\nasync fn b() {}\n\nfn helper() {}\n#[cfg(test)]\nfn c() {}\n#[test] fn d() {}"), ["a", "b", "d"]);
        assert_eq!(names(Lang::Python, "def test_a():\n    pass\n\nclass T:\n    async def test_b(self):\n        pass\n    def helper(self):\n        pass"), ["test_a", "test_b"]);
        assert_eq!(names(Lang::Js, "describe('sum', () => {\n  it('adds', () => {});\n  test.skip(\"subtracts\", () => {});\n  xit(`mul`, () => {});\n  items.it('no');\n  submit('no');\n});"), ["adds", "subtracts", "mul"]);
        assert_eq!(names(Lang::Go, "func TestAdd(t *testing.T) {}\nfunc helper() {}\nfunc BenchmarkAdd(b *testing.B) {}"), ["TestAdd", "BenchmarkAdd"]);
        assert_eq!(names(Lang::Gd, "func test_opens():\n\tpass\nfunc _ready():\n\tpass\n\tfunc test_inner():\n\t\tpass"), ["test_opens", "test_inner"]);
        assert_eq!(names(Lang::Annotated, "    @Test\n    @DisplayName(\"adds\")\n    void adds() {}\n    void helper() {}\n    [Fact]\n    public async Task Subtracts() {}"), ["adds", "Subtracts"]);
        assert_eq!(js_titles("describe('sum', () => { it('adds', f) })"), ["sum", "adds"]);
    }

    #[test]
    fn the_call_a_number_is_an_argument_of() {
        let at = |line: &str, what: &str| enclosing_call(line, line.find(what).unwrap()).map(|c| (c.1, c.2));
        assert_eq!(at("assert_almost_eq(speed, 12.0, 0.01)", "0.01"), Some(("assert_almost_eq".into(), 2)));
        assert_eq!(at("assert_eq!(x.abs(), 3);", "3"), Some(("assert_eq".into(), 1)));
        assert_eq!(at("expect(f(1, 2)).toBeCloseTo(0.3, 5);", "5"), Some(("tobecloseto".into(), 1)));
        assert_eq!(at("assert_eq!(v, [1, 2, 3]);", "2"), None);
        assert_eq!(at("let x = 5;", "5"), None);
    }

    #[test]
    fn shell_lines_give_deletions_renames_and_new_files() {
        let ops = |cmd: &str| {
            let mut v = Vec::new();
            shell_ops(cmd, "E:/repo", 7, &mut v);
            v
        };
        let del = |p: &str| Change::Delete { at: 7, path: p.into() };
        assert_eq!(ops("rm -f tests/a_test.py 'tests/b c_test.py'"), [del("E:/repo/tests/a_test.py"), del("E:/repo/tests/b c_test.py")]);
        assert_eq!(ops("cd server && git rm -q tests/queue.rs"), [del("E:/repo/server/tests/queue.rs")]);
        assert_eq!(ops("git -C /e/repo/server rm tests/queue.rs"), [del("e:/repo/server/tests/queue.rs")]);
        assert_eq!(ops("del /q test\\test_api.py"), [del("E:/repo/test/test_api.py")]);
        assert_eq!(ops("rm -rf tests/*"), [del("E:/repo/tests")]);
        // Nothing known, nothing said.
        assert_eq!(ops("rm \"$f\" tests/$name.py `ls tests`"), []);
        assert_eq!(ops("cd \"$DIR\" && rm tests/a_test.py"), []);
        assert_eq!(ops("cd \"$DIR\" && rm /e/repo/tests/a_test.py"), [del("e:/repo/tests/a_test.py")]);
        assert_eq!(ops("git rm --cached tests/a_test.py"), []);
        assert_eq!(ops("echo rm tests/a_test.py; grep -rn 'rm tests/a_test.py' docs"), []);
        assert_eq!(ops("Remove-Item tests -Recurse -Include *.log"), []);
        let ren = |a: &str, b: &str| Change::Rename { at: 7, from: a.into(), to: b.into() };
        assert_eq!(ops("git mv tests/a_test.py tests/b_test.py"), [ren("E:/repo/tests/a_test.py", "E:/repo/tests/b_test.py")]);
        assert_eq!(ops("mv tests/a_test.py tests/auth/"), [ren("E:/repo/tests/a_test.py", "E:/repo/tests/auth/a_test.py")]);
        assert_eq!(ops("mv tests/a_test.py tests/b_test.py old"), [ren("E:/repo/tests/a_test.py", "E:/repo/old/a_test.py"), ren("E:/repo/tests/b_test.py", "E:/repo/old/b_test.py")]);
        assert_eq!(ops("Rename-Item tests\\a_test.gd b_test.gd"), [ren("E:/repo/tests/a_test.gd", "E:/repo/tests/b_test.gd")]);
        let put = |p: &str, fresh: bool| Change::Put { path: p.into(), fresh };
        assert_eq!(ops("git show HEAD~1:tests/a_test.py > tests/a_test.py"), [put("E:/repo/tests/a_test.py", true)]);
        assert_eq!(ops("echo x >> tests/a_test.py"), [put("E:/repo/tests/a_test.py", false)]);
        assert_eq!(ops("sed -i 's/a/b/' tests/a_test.py"), [put("E:/repo/tests/a_test.py", false)]);
        assert_eq!(ops("cp tests/a_test.py tests/b_test.py && touch tests/c_test.py"), [put("E:/repo/tests/b_test.py", true), put("E:/repo/tests/c_test.py", true)]);
        assert_eq!(ops("git checkout -- tests/a_test.py"), [put("E:/repo/tests/a_test.py", true)]);
        assert_eq!(ops("git checkout -- . && git reset --hard"), [Change::Restore { path: "E:/repo".into() }, Change::Restore { path: "E:/repo".into() }]);
    }

    #[test]
    fn a_recorded_diff_gives_both_sides() {
        let patch = serde_json::json!([{"oldStart": 1, "lines": [" a", "-b", "+c", " d"]}, {"oldStart": 9, "lines": ["-e"]}]);
        assert_eq!(patch_sides(&patch), Some(("a\nb\nd\ne\n".to_string(), "a\nc\nd\n".to_string())));
        assert_eq!(patch_sides(&serde_json::json!([])), None);
        assert_eq!(patch_sides(&serde_json::Value::Null), None);
    }

    #[test]
    fn the_test_module_of_a_rust_file_starts_at_its_cfg_test() {
        let file = "pub fn push() {\n    assert!(ok());\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn pushes() {\n        assert!(ok2());\n    }\n}\n";
        assert!(in_rust_test_module(file, "        assert!(ok2());"));
        assert!(!in_rust_test_module(file, "    assert!(ok());"));
        assert!(!in_rust_test_module(file, "not there"));
        assert!(!in_rust_test_module("fn a() {}\n#[cfg(test)]\nmod tests;\n", "fn a() {}"));
    }
}
