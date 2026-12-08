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
    r"|^Passing(?: Tests)?:?\s+[1-9]",                                                  // GUT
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
/// evidence, and when its first group captures a number, that number is how many tests ran (0 = none).
pub fn of(text: &str, weak: bool, own: &[&Regex]) -> Evidence {
    static S: OnceLock<Regex> = OnceLock::new();
    static W: OnceLock<Regex> = OnceLock::new();
    static Z: OnceLock<Regex> = OnceLock::new();
    let mut zero = false;
    for r in own {
        for c in r.captures_iter(text).take(500) {
            match c.get(1).map(|g| g.as_str().trim().parse::<u64>()) {
                Some(Ok(0)) => zero = true,
                _ => return Evidence::Ran,
            }
        }
    }
    if re(&S, SUMMARY).is_match(text) || go_ok(text) || (weak && re(&W, WEAK).is_match(text)) {
        return Evidence::Ran;
    }
    if zero || re(&Z, ZERO).is_match(text) {
        return Evidence::Zero;
    }
    Evidence::Nothing
}

/// The output shows a failure (for runs whose exit code is hidden by a pipe or an `||`).
pub fn shows_failure(text: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(
        &R,
        r"(?m)test result: FAILED|error: could not compile|^error(?:\[E\d+\])?:|\b[1-9]\d* (?:failed|failing|failures?|errors?)\b|^FAILED\b|^\s*FAIL\b|npm ERR!|Traceback \(most recent call last\)|SCRIPT ERROR|panicked at|\bfailures:\s*$",
    )
    .is_match(text)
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
            assert_ne!(of(text, true, &[]), Evidence::Zero, "{text}");
        }
        // "0 tests failed" is about failures, not about how many ran.
        assert_eq!(of("100% tests passed, 0 tests failed out of 9", false, &[]), Evidence::Ran);
        assert_eq!(of("0 tests failed", false, &[]), Evidence::Nothing);
    }

    #[test]
    fn the_owners_pattern_counts_what_its_group_captures() {
        let r = Regex::new(r"failures: 0 of (\d+)").unwrap();
        assert_eq!(of("failures: 0 of 14", false, &[&r]), Evidence::Ran);
        assert_eq!(of("failures: 0 of 0", false, &[&r]), Evidence::Zero);
        assert_eq!(of("net: failures: 0 of 0\nui: failures: 0 of 3", false, &[&r]), Evidence::Ran);
        assert_eq!(of("failures: 2 of 14", false, &[&r]), Evidence::Nothing);
        // Without a group, or with one that is not a number, the match itself is the evidence.
        let plain = Regex::new(r"(?m)^(PASS)\b").unwrap();
        assert_eq!(of("PASS join", false, &[&plain]), Evidence::Ran);
        assert_eq!(of("nothing", false, &[&plain]), Evidence::Nothing);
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
