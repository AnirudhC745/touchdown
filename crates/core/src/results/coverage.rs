//! Limits for coverage. A run can miss one although every test passes, or next to a test that fails.

use regex::Regex;
use std::sync::OnceLock;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Coverage {
    /// The limits that were missed: each line without the number that was reached, and the whole line.
    pub missed: Vec<(String, String)>,
    /// The same words, but indented, or before other tests. Then they can come from a test that prints them.
    pub unsure: Vec<(String, String)>,
    /// The output shows that coverage was measured to the end.
    pub measured: bool,
}

/// The wordings come from the source of Jest 24 to 30 and the one after them, Vitest 0.34 to 5, nyc 12 to 15
/// and later, c8 5 to 10 and later, and pytest-cov 2.12 to 7.
pub(crate) fn read(text: &str) -> Coverage {
    static MISSED: OnceLock<Regex> = OnceLock::new();
    static MEASURED: OnceLock<Regex> = OnceLock::new();
    let missed = MISSED.get_or_init(|| {
        Regex::new(concat!(
            r#"^(?:(Jest: ".+" coverage threshold for \w+ \(.+%\) not met): .*"#,
            r"|((?:Jest|ERROR): (?:Coverage|Uncovered count) for \S+|ERROR: Uncovered \S+) \([^()]*\)",
            r" ?((?:does not meet|exceeds?) .*threshold \(.+)",
            r"|(FAIL Required test coverage of \S+% not reached)\..*)$",
        ))
        .expect("built-in pattern")
    });
    // The table and the summary of Istanbul, which all four tools for JavaScript use, and pytest-cov.
    let measured = MEASURED.get_or_init(|| {
        let shown = r"^\s*(?:All files\s*\||Statements\s*: .*%|Required test coverage of \S+% reached\.)";
        Regex::new(shown).expect("built-in pattern")
    });
    let text = &*super::runs::unmixed(text);
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Coverage::default();
    for (i, l) in lines.iter().enumerate() {
        if let Some(c) = missed.captures(l.trim()) {
            let limit: Vec<&str> = c.iter().skip(1).flatten().map(|m| m.as_str()).collect();
            let sure = !l.starts_with(char::is_whitespace) && at_the_end(&lines[i..]);
            let list = if sure { &mut out.missed } else { &mut out.unsure };
            list.push((limit.join(" "), l.trim().to_string()));
        } else if !out.measured {
            out.measured = measured.is_match(l) && at_the_end(&lines[i..]);
        }
    }
    out.measured |= !out.missed.is_empty();
    out
}

/// All tools speak about coverage when the tests are over. If the same run goes on with tests after the first
/// of these lines, a test printed it.
fn at_the_end(lines: &[&str]) -> bool {
    static TESTS: OnceLock<Regex> = OnceLock::new();
    static START: OnceLock<Regex> = OnceLock::new();
    let tests = TESTS.get_or_init(|| {
        Regex::new(concat!(
            // Jest, Vitest, Mocha, Node, TAP and AVA.
            r"^(?: ?(?:PASS|FAIL) +(?:\S+ +)?\S+\.\w+(?: \(.+\))?$| *Test Files  |std(?:out|err) \| ",
            r"|  \d+ passing\b|(?:#|ℹ) tests \d|(?:not )?ok \d+ - |  \d+ tests? (?:passed|failed)$",
            // Pytest shows what a test printed under the name of the test, before it speaks about coverage.
            r"|_{3,} .+ _{3,}$|-{3,} (?:Captured|coverage: )|=+ tests coverage )",
        ))
        .expect("built-in pattern")
    });
    // Another run, such as the next package. Jest lists all failures again after the coverage.
    let start = START.get_or_init(|| {
        Regex::new(r"^(?:> \S| RUN  v|=+ test session starts |Summary of all failing tests$)")
            .expect("built-in pattern")
    });
    let jests = lines[0].starts_with("Jest: ") || lines[0].starts_with("All files");
    let own = |l: &&&str| tests.is_match(l) || !jests && l.starts_with("Tests: ");
    !lines[1..].iter().take_while(|l| !start.is_match(l)).any(|l| own(&l))
}

#[cfg(test)]
mod tests {
    use super::read;

    #[test]
    fn knows_a_limit_again_whatever_was_reached() {
        for (line, other) in [
            (r#"Jest: "global" coverage threshold for lines (100%) not met: 99.95%"#, "99.95%"),
            (r#"Jest: "./src/" coverage threshold for lines (90%) not met: 12%"#, "12%"),
            (r#"Jest: Coverage for lines (99.95%) does not meet "global" threshold (100%)"#, "99.95%"),
            ("Jest: Uncovered count for branches (12) exceeds global threshold (10)", "(12"),
            ("Jest: Uncovered count for branches (12)exceeds global threshold (10)", "(12"),
            ("ERROR: Coverage for lines (90.12%) does not meet global threshold (95%)", "90.12%"),
            ("ERROR: Coverage for lines (90.12%) does not meet threshold (95%) for src/a.js", "90.12%"),
            (r#"ERROR: Coverage for MC/DC (1%) does not meet "src/**" threshold (95%)"#, "(1%"),
            ("ERROR: Uncovered statements (33) exceed threshold (30) for src/math.ts", "(33"),
            ("FAIL Required test coverage of 95.5% not reached. Total coverage: 90.10%", "90.10%"),
        ] {
            let a = read(&format!("5 passed\n{line}\n"));
            assert_eq!((a.missed.len(), a.measured), (1, true), "{line}");
            assert_eq!(a.missed[0].1, line);
            let now = other.replace(|c: char| c.is_ascii_digit(), "7");
            let b = read(&line.replacen(other, &now, 1));
            assert_ne!(b.missed[0].1, line);
            assert_eq!(a.missed[0].0, b.missed[0].0, "{line}");
        }
        let limit = |n: &str| {
            read(&format!("ERROR: Coverage for lines (90%) does not meet global threshold ({n}%)")).missed[0]
                .0
                .clone()
        };
        assert_ne!(limit("95"), limit("99"), "a higher limit is another one");
    }

    #[test]
    fn a_test_can_print_the_same_words() {
        let jest = "Jest: \"global\" coverage threshold for lines (100%) not met: 12%";
        let error = "ERROR: Coverage for lines (90%) does not meet global threshold (95%)";
        let pytest = "FAIL Required test coverage of 95% not reached. Total coverage: 90.00%";
        for printed in [
            format!(
                "PASS b.test.js\n  ● Console\n\n    console.log\n      {jest}\n\nTests: 1 passed, 1 total"
            ),
            format!("{jest}\nFAIL a.test.js (5.1 s)\nTests: 1 failed, 1 total"),
            format!("stdout | a.test.js > ok\n{jest}\n\n Test Files  1 failed (1)"),
            format!("{error}\n\n  2 passing (3ms)"),
            format!("{error}\nTests:       2 passed, 2 total"),
            format!("----- Captured stdout call -----\n{pytest}\n_____ test_b _____\n"),
        ] {
            let c = read(&printed);
            assert_eq!((c.missed.len(), c.unsure.len(), c.measured), (0, 1, false), "{printed}");
        }
        for real in [
            format!(
                "PASS b.test.js\nAll files | 12 |\n{jest}\n\nTest Suites: 1 passed\nTests: 1 passed, 1 total"
            ),
            format!(
                "PASS b.test.js\n{jest}\nSummary of all failing tests\nFAIL a.test.js\nTests: 1 failed, 1 total"
            ),
            format!(" Test Files  1 passed (1)\n      Tests  1 passed (1)\n{error}"),
            format!("{error}\n> b@1.0.0 test\n> vitest run\n\n RUN  v3.2.4 /b\n Test Files  1 passed (1)"),
            format!(
                "_____ test_b _____\n----- coverage: x -----\n{pytest}\n=== short test summary info ===\nFAILED a.py::b"
            ),
        ] {
            let c = read(&real);
            assert_eq!((c.missed.len(), c.unsure.len(), c.measured), (1, 0, true), "{real}");
        }
    }

    #[test]
    fn sees_whether_coverage_was_measured() {
        for good in [
            "All files      |   99.95 |      100 |     100 |   99.95 |                   ",
            "Statements   : 99.95% ( 2047/2048 )",
            "Required test coverage of 95% reached. Total coverage: 97.00%",
        ] {
            let c = read(good);
            assert!(c.measured && c.missed.is_empty(), "{good}");
        }
        assert!(!read("All files | 100 |\n Test Files  1 passed (1)\n").measured);
        assert!(!read("Tests:       1 failed, 4 passed, 5 total\n").measured);
    }
}
