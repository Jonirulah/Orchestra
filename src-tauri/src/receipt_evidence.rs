//! What the output of a run proves. Part of receipt.rs (pure: text in, verdict out).
//!
//! An exit code 0 says that the command did not fail. A filter that matches no test, an empty suite and a script that
//! tests nothing end with 0 too, so a TEST run is a pass only when its output shows that at least one test ran.

use std::sync::OnceLock;

use regex::Regex;

/// What the output of a test run shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    /// At least one test ran.
    Ran,
    /// It says that no test ran.
    Zero,
    /// Nothing about tests.
    Nothing,
}

fn re(cell: &'static OnceLock<Regex>, src: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(src).expect("static regex"))
}

/// Summary lines of the known runners that count at least one test. They are the only evidence accepted when the exit
/// code is hidden (`| tail`), because a failed run prints its own summary, which `shows_failure` reads first.
const SUMMARY: &str = concat!(
    r"(?m)",
    r"test result: ok\. [1-9]\d* passed",                                               // cargo test
    r"|\b[1-9]\d* passed\b",                                                            // vitest, jest, pytest, playwright, nextest, deno
    r"|^(?:\x{2139}|#) pass\s+[1-9]",                                                   // node:test (spec and TAP), tape
    r"|\b[1-9]\d* passing\b",                                                           // mocha
    r"|^Ran [1-9]\d* tests? in ",                                                       // unittest
    r"|\bPassed:\s+[1-9]",                                                              // dotnet test, Pester
    r"|tests passed, 0 tests failed out of [1-9]",                                      // ctest
    r"|Tests run: [1-9]\d*, Failures: 0, Errors: 0",                                    // surefire (maven, gradle)
    r"|^\s*Passing(?: [Tt]ests)?:?\s+[1-9]",                                            // GUT
    r"|Overall Summary: [1-9]\d* test cases",                                           // gdUnit4
    r"|\bAll (?:[1-9]\d* )?tests passed",                                               // GUT, Catch2, zig
    r"|^\s*[1-9]\d* pass\s*$",                                                          // bun test
    r"|Executed [1-9]\d* tests?, with 0 failures",                                      // XCTest
    r"|\b[1-9]\d* (?:tests?|examples?|runs|specs?), (?:\d+ assertions, )?0 failures",   // ExUnit, RSpec, minitest
    r"|^OK \([1-9]\d* tests?, ",                                                        // PHPUnit
    r"|\[\s+PASSED\s+\] [1-9]\d* tests?",                                               // GoogleTest
);

/// Lines that show a test running or passing, without a count of the whole run. Good enough next to a known exit code
/// 0 (a long output is kept as a preview of its START, where the summary is not).
const WEAK: &str = concat!(
    r"(?m)",
    r"^\s*running [1-9]\d* tests?\b",               // cargo test
    r"|^test\S* .*\.\.\. ok\s*$",                   // cargo test, unittest -v
    r"|^ok \d+\b",                                  // TAP
    r"|^\s*(?:\x{2714}|\x{2713}|\x{221A})\s",       // spec reporters: node, mocha, vitest
    r"|^\s*PASS(?:ED)?\b|\bPASSED\b",               // jest, pytest -v, test scripts
    r"|^\s*--- PASS:",                              // go test -v
);

/// The runner says that nothing ran.
const ZERO: &str = concat!(
    r"(?m)",
    r"\brunning 0 tests\b",
    r"|\b0 passed\b|\b0 passing\b",
    r"|(?i:\bno tests? (?:were |was |is |are |have been )?(?:ran|run|found|collected|executed|matched|to run|available|selected)\b)",
    r"|(?i:\bno test files?(?: were)? found\b)",
    r"|\bcollected 0 items\b",
    r"|^Ran 0 tests\b",
    r"|\bTests run: 0\b",
    r"|^(?:\x{2139}|#) (?:tests|pass)\s+0\b",
    r"|\bNothing was run\b",
    r"|\b0 test cases\b",
    r"|\bTotal tests: 0\b",
    r"|^Tests\s+0\s*$",
    r"|\[no test files\]|\[no tests to run\]",
    r"|\bStarting 0 tests\b",
    r"|\b0 tests? (?:ran|run|executed|collected|found|passed|total|in)\b|\b0 tests?\s*$",
);

/// `ok  <package>  0.012s` of `go test` (also `(cached)`), which prints no count: a package whose filter matched
/// nothing says `[no tests to run]` on the same line.
fn go_ok(text: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = re(&R, r"^ok\s+\S+\s+(?:\d[\d.]*m?s|\(cached\))");
    text.lines().any(|l| r.is_match(l) && !l.contains("[no tests to run]"))
}

/// What `text`, the output of a test run, shows.
///
/// `weak`: per-test lines count as well. Only right when the exit code is known to be 0, since they say that tests ran,
/// not that every one passed. `own`: the evidence patterns the project's owner gave for this command; a match is
/// evidence, and when its first group captures a number, that number is how many tests ran (0 = none). `alone`: the
/// test commands are the only ones of the call whose output is in `text`. When another command printed into it too,
/// the runner's own "0 tests" is not overridden by a count that could be that command's text.
///
/// Order: the owner's pattern, then (with `alone`) a summary that counts tests, then "no test ran", then per-test lines.
/// A runner that prints one summary per part (cargo: one per test binary, an empty doc-test target says "0 passed";
/// go: `[no test files]` per package) is not "0 tests" when another of its parts ran tests.
pub fn of(text: &str, weak: bool, own: &[&Regex], alone: bool) -> Evidence {
    static S: OnceLock<Regex> = OnceLock::new();
    static W: OnceLock<Regex> = OnceLock::new();
    let mut zero = false;
    for r in own {
        for c in r.captures_iter(text).take(500) {
            match c.get(1).map(|g| g.as_str().trim().parse::<u64>()) {
                Some(Ok(0)) => zero = true,
                _ => return Evidence::Ran,
            }
        }
    }
    let summary = || re(&S, SUMMARY).is_match(text) || go_ok(text);
    if alone && summary() {
        return Evidence::Ran;
    }
    if zero || shows_zero(text) {
        return Evidence::Zero;
    }
    if !alone && summary() {
        return Evidence::Ran;
    }
    if weak && re(&W, WEAK).is_match(text) {
        return Evidence::Ran;
    }
    Evidence::Nothing
}

/// The output says that no test ran. The empty parts of a runner that ran tests in another part do not count.
fn shows_zero(text: &str) -> bool {
    static Z: OnceLock<Regex> = OnceLock::new();
    static CARGO_RAN: OnceLock<Regex> = OnceLock::new();
    static CARGO_EMPTY: OnceLock<Regex> = OnceLock::new();
    let zero = re(&Z, ZERO);
    if !zero.is_match(text) {
        return false;
    }
    let cargo_ran = re(&CARGO_RAN, r"test result: ok\. [1-9]\d* passed").is_match(text);
    let go_ran = go_ok(text);
    if !cargo_ran && !go_ran {
        return true;
    }
    let empty = re(&CARGO_EMPTY, r"^\s*running 0 tests\s*$|test result: ok\. 0 passed");
    text.lines().any(|l| zero.is_match(l) && !(cargo_ran && empty.is_match(l)) && !(go_ran && (l.contains("[no test files]") || l.contains("[no tests to run]"))))
}

/// What the output says about a failure (for runs whose exit code is hidden by a pipe or an `||`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// A runner's summary or the build says that it failed.
    Summary,
    /// Words that also show up in green runs: `panicked at` (a `#[should_panic]` test with its output shown), Godot's
    /// `SCRIPT ERROR` for an error a test expects, "2 errors" in a log line, a traceback that a test printed. A summary
    /// that counts passed tests wins over them.
    Incidental,
    None,
}

/// The failure words of a run's output, `Summary` before `Incidental`.
pub fn failure(text: &str) -> Failure {
    static H: OnceLock<Regex> = OnceLock::new();
    static I: OnceLock<Regex> = OnceLock::new();
    static E: OnceLock<Regex> = OnceLock::new();
    static P: OnceLock<Regex> = OnceLock::new();
    static PASS_LINE: OnceLock<Regex> = OnceLock::new();
    // A spec reporter's pass lines name tests ("\u{2714} retries after 3 failed requests"): never a failure summary.
    let pass_line = re(&PASS_LINE, r"^\s*(?:\x{2714}|\x{2713}|\x{221A})\s");
    let kept;
    let text = if text.lines().any(|l| pass_line.is_match(l)) {
        kept = text.lines().filter(|l| !pass_line.is_match(l)).collect::<Vec<_>>().join("\n");
        kept.as_str()
    } else {
        text
    };
    let hard = re(
        &H,
        concat!(
            r"(?m)test result: FAILED|error: could not compile|error: test failed|\b[1-9]\d* (?:failed|failing|failures?)\b",
            r"|\b[1-9]\d* tests? failed\b|^(?:\x{2139}|#) fail\s+[1-9]|\bFailed:\s+[1-9]|\bFailures: [1-9]",
            r"|^FAILED\b|^\s*FAIL\b|npm ERR!|\bfailures:\s*$",
            // vitest's summary block (unhandled errors fail the run), GUT's totals.
            r"|^\s*Errors\s+[1-9]\d* errors?\b|^\s*Failing(?: [Tt]ests)?:?\s+[1-9]",
            // node:test counts a cancelled test as a failure (exit 1 with "fail 0"); nextest's "1 timed out".
            r"|^(?:\x{2139}|#) cancelled\s+[1-9]|\b[1-9]\d* timed out\b",
        ),
    );
    if hard.is_match(text) {
        return Failure::Summary;
    }
    // "5 passed, 2 errors" (pytest), "Overall Summary: 8 test cases | 1 errors" (gdUnit4): errors on the summary line.
    let errors = re(&E, r"\b[1-9]\d* errors?\b");
    let passed = re(&P, r"\b\d+ passed\b|Overall Summary:");
    if text.lines().any(|l| errors.is_match(l) && passed.is_match(l)) {
        return Failure::Summary;
    }
    let incidental = re(&I, r"(?m)^error(?:\[E\d+\])?:|\b[1-9]\d* errors?\b|Traceback \(most recent call last\)|SCRIPT ERROR|panicked at");
    if incidental.is_match(text) {
        Failure::Incidental
    } else {
        Failure::None
    }
}

/// The output shows a failure of any kind (builds, linters and type checkers whose exit code is hidden).
pub fn shows_failure(text: &str) -> bool {
    failure(text) != Failure::None
}

/// The output of a build, linter or type checker says that it went well (same use as `shows_failure`).
pub fn shows_build_ok(text: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    static S: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(?m)\b0 errors\b|^\s*Finished\b.*\bprofile\b|\bBuild succeeded\b|\bBUILD SUCCESSFUL\b|\bbuilt in \d|\bCompiled successfully\b").is_match(text)
        || re(&S, SUMMARY).is_match(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_of_ten_and_more_are_not_read_as_zero() {
        for text in ["10 passed", "running 10 tests", "20 passing (3ms)", "Tests run: 10, Failures: 0, Errors: 0", "Ran 10 tests in 0.1s", "100 tests ran"] {
            assert_ne!(of(text, true, &[], true), Evidence::Zero, "{text}");
        }
        // "0 tests failed" is about failures, not about how many ran.
        assert_eq!(of("100% tests passed, 0 tests failed out of 9", false, &[], true), Evidence::Ran);
        assert_eq!(of("0 tests failed", false, &[], true), Evidence::Nothing);
    }

    #[test]
    fn the_owners_pattern_counts_what_its_group_captures() {
        let r = Regex::new(r"failures: 0 of (\d+)").unwrap();
        assert_eq!(of("failures: 0 of 14", false, &[&r], true), Evidence::Ran);
        assert_eq!(of("failures: 0 of 0", false, &[&r], true), Evidence::Zero);
        assert_eq!(of("net: failures: 0 of 0\nui: failures: 0 of 3", false, &[&r], true), Evidence::Ran);
        assert_eq!(of("failures: 2 of 14", false, &[&r], true), Evidence::Nothing);
        // Without a group, or with one that is not a number, the match itself is the evidence.
        let plain = Regex::new(r"(?m)^(PASS)\b").unwrap();
        assert_eq!(of("PASS join", false, &[&plain], true), Evidence::Ran);
        assert_eq!(of("nothing", false, &[&plain], true), Evidence::Nothing);
    }

    #[test]
    fn failures_and_builds_are_read_from_their_own_lines() {
        assert!(shows_failure("test result: FAILED. 2 passed; 1 failed"));
        assert!(shows_failure("12 examples, 2 failures"));
        assert!(!shows_failure("12 examples, 0 failures"));
        assert!(!shows_failure("test parse_error_is_reported ... ok"));
        assert!(shows_build_ok("svelte-check found 0 errors and 0 warnings"));
        assert!(shows_build_ok("\u{2713} built in 4.21s"));
        assert!(!shows_build_ok("Compiling orchestra v0.6.0"));
    }
}
