//! Limits for coverage. A run can miss one although every test passes, or next to a test that fails.

use regex::Regex;
use std::sync::OnceLock;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Coverage {
    /// The limits that were missed: each line without the number that was reached, and the whole line.
    pub missed: Vec<(String, String)>,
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
        let shown = r"(?m)^\s*(?:All files\s*\||Statements\s*: .*%|Required test coverage of \S+% reached\.)";
        Regex::new(shown).expect("built-in pattern")
    });
    let text = &*super::runs::unmixed(text);
    let lines = text.lines().map(str::trim).filter_map(|l| {
        let limit: Vec<&str> = missed.captures(l)?.iter().skip(1).flatten().map(|m| m.as_str()).collect();
        Some((limit.join(" "), l.to_string()))
    });
    let missed: Vec<(String, String)> = lines.collect();
    Coverage { measured: !missed.is_empty() || measured.is_match(text), missed }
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
            let a = read(&format!("5 passed\n  {line}\n"));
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
    fn sees_whether_coverage_was_measured() {
        for good in [
            "All files      |   99.95 |      100 |     100 |   99.95 |                   ",
            "Statements   : 99.95% ( 2047/2048 )",
            "Required test coverage of 95% reached. Total coverage: 97.00%",
        ] {
            let c = read(good);
            assert!(c.measured && c.missed.is_empty(), "{good}");
        }
        assert!(!read("Tests:       1 failed, 4 passed, 5 total\n").measured);
    }
}
