//! What makes a run fail although no test does: errors outside of the tests in Vitest, and snapshots in Jest
//! that no test uses any more.

use regex::Regex;
use std::sync::OnceLock;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extras {
    /// Unhandled errors of Vitest: what they say, and the file that ran.
    pub errors: Vec<String>,
    /// Obsolete snapshots of Jest: the file and the name.
    pub obsolete: Vec<String>,
    /// Vitest or Jest got as far as its summary, so nothing that is not here happened.
    pub summed: bool,
}

impl Extras {
    pub fn is_empty(&self) -> bool {
        self.errors.is_empty() && self.obsolete.is_empty()
    }

    pub fn names(&mut self) -> impl Iterator<Item = &mut String> {
        self.errors.iter_mut().chain(&mut self.obsolete)
    }
}

/// The wordings come from the source of Vitest 0.34 to 5 and Jest 24 to 30. The numbers in the summary
/// decide. Where the names do not add up to them, each one is only "without a name".
pub(crate) fn read(text: &str) -> Extras {
    static BANNER: OnceLock<Regex> = OnceLock::new();
    static FILE: OnceLock<Regex> = OnceLock::new();
    static ERRORS: OnceLock<Regex> = OnceLock::new();
    static HEAD: OnceLock<Regex> = OnceLock::new();
    static OBSOLETE: OnceLock<Regex> = OnceLock::new();
    let re = |cell: &'static OnceLock<Regex>, p: &str| {
        cell.get_or_init(|| Regex::new(p).expect("built-in pattern"))
    };
    let banner = re(&BANNER, r"^⎯+ (.+?) ⎯+$");
    let file = re(&FILE, r#"^This error originated in "(.+?)" test file"#);
    let errors = re(&ERRORS, r"^ *Errors  (\d+) errors?$");
    // Jest names each one below its file too. Only the list at the end counts.
    let head = re(&HEAD, r"^ › \d+ snapshots?( files?)? (obsolete from )?");
    let obsolete = re(&OBSOLETE, r"(\d+) (?:files? )?obsolete\b");

    let text = &*super::runs::unmixed(text);
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    let mut out = Extras::default();
    let (mut caught, mut unused) = (0, 0);
    // Whether the lines are in the list of unhandled errors, and whether the next one says what went wrong.
    let (mut inside, mut next) = (false, false);
    // In the list of obsolete snapshots, and the file that the next names belong to.
    let (mut listed, mut at) = (false, "");
    for (i, l) in lines.iter().enumerate() {
        let before = |n: usize, start: &str| {
            lines[i.saturating_sub(n)..i].iter().any(|b| b.trim_start().starts_with(start))
        };
        if let Some(c) = banner.captures(l) {
            next = inside;
            inside |= &c[1] == "Unhandled Errors";
        } else if inside && !l.is_empty() && l.chars().all(|c| c == '⎯') {
            (inside, next) = (false, false);
        } else if next && !l.is_empty() {
            out.errors.push(l.trim().into());
            next = false;
        } else if let Some(c) = file.captures(l).filter(|_| inside) {
            if let Some(e) = out.errors.last_mut() {
                *e += &format!(" ({})", &c[1]);
            }
        } else if l.trim_start().starts_with("Test Files  ") || l.starts_with("Test Suites: ") {
            (out.summed, inside, listed) = (true, false, false);
        } else if let Some(c) = errors.captures(l).filter(|_| before(4, "Test Files  ")) {
            caught += c[1].parse::<usize>().unwrap_or(0);
        } else if let Some(c) = head.captures(l) {
            (listed, at) = (c.get(2).is_some(), "");
        } else if let Some(l) = l.trim_start().strip_prefix('↳').filter(|_| listed) {
            match l.trim_start().strip_prefix("• ") {
                // The first of the files that belong to no test any more.
                Some(file) => out.obsolete.push(file.into()),
                None => at = l.trim(),
            }
        } else if let Some(name) = l.trim_start().strip_prefix("• ").filter(|_| listed) {
            out.obsolete.push(format!("{at} {name}").trim().into());
        } else if l.starts_with("Snapshots: ") && before(2, "Tests: ") {
            unused += obsolete.captures_iter(l).filter_map(|c| c[1].parse::<usize>().ok()).sum::<usize>();
        }
    }
    let nameless = |list: &mut Vec<String>, n: usize| {
        if list.len() != n {
            *list = vec!["without a name".into(); n.min(1000)];
        }
    };
    nameless(&mut out.errors, caught);
    nameless(&mut out.obsolete, unused);
    out
}

/// What is in `now` and not in `then`. The same thing twice counts twice.
pub(crate) fn new<'a>(now: &'a [String], then: &[String]) -> Vec<&'a String> {
    let mut left: Vec<&String> = then.iter().collect();
    let known = |n: &&String| left.iter().position(|o| o == n).map(|i| left.swap_remove(i)).is_some();
    let mut known = known;
    now.iter().filter(|n| !known(n)).collect()
}

#[cfg(test)]
mod tests {
    use super::{new, read};

    // From a run of Vitest 5.1.2. Lines in between are left out.
    const VITEST: &str = "⎯⎯⎯⎯⎯⎯⎯⎯[1/1]⎯

⎯⎯⎯⎯⎯⎯ Unhandled Errors ⎯⎯⎯⎯⎯⎯

Vitest caught 2 unhandled errors during the test run.
This might cause false positive tests. Resolve unhandled errors to make sure your tests are not affected.

⎯⎯⎯⎯ Unhandled Rejection ⎯⎯⎯⎯⎯
Error: later
 ❯ go a.js:1:92

This error originated in \"a.test.js\" test file. It doesn't mean the error was thrown inside the file itself, but while it was running.

⎯⎯⎯⎯⎯ Uncaught Exception ⎯⎯⎯⎯⎯
TypeError: boom 12
 ❯ Timeout._onTimeout a.js:1:46

This error originated in \"a.test.js\" test file. It doesn't mean the error was thrown inside the file itself, but while it was running.
⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯⎯


 Test Files  1 failed (1)
      Tests  1 failed | 1 passed (2)
     Errors  2 errors
";
    // As Jest 24 to 30 write it: the texts of `getSnapshotSummary` and `getSummary` in its source.
    const JEST: &str = "PASS src/a.test.js
 › 1 snapshot obsolete.
   • shows the page 1
Snapshot Summary
 › 1 snapshot failed from 1 test suite. Inspect your code changes or run `npm test -- -u` to update them.
 › 2 snapshot files obsolete from 2 test suites. To remove them all, run `npm test -- -u`.
   ↳ • src/__snapshots__/gone.test.js.snap
       • src/__snapshots__/lost.test.js.snap
 › 1 snapshot obsolete from 1 test suite. To remove it, run `npm test -- -u`.
   ↳ src/a.test.js
       • shows the page 1

Test Suites: 1 failed, 1 passed, 2 total
Tests:       1 failed, 4 passed, 5 total
Snapshots:   1 failed, 1 obsolete, 2 files obsolete, 1 passed, 2 total
";

    #[test]
    fn reads_what_no_test_is_to_blame_for() {
        let v = read(VITEST);
        assert_eq!(v.errors, ["Error: later (a.test.js)", "TypeError: boom 12 (a.test.js)"]);
        assert!(v.summed && v.obsolete.is_empty());
        let j = read(JEST);
        assert_eq!(
            j.obsolete,
            [
                "src/__snapshots__/gone.test.js.snap",
                "src/__snapshots__/lost.test.js.snap",
                "src/a.test.js shows the page 1"
            ]
        );
        assert!(j.summed && j.errors.is_empty());
    }

    #[test]
    fn the_summary_decides() {
        // Without the lines above it, only the numbers are known.
        let v = read(" Test Files  1 passed (1)\n      Tests  2 passed (2)\n     Errors  1 error\n");
        assert_eq!(v.errors, ["without a name"]);
        assert!(read(&VITEST.replace("     Errors  2 errors\n", "")).is_empty());
        assert!(read("Tests: 1\nSnapshots:   3 passed, 3 total\n").is_empty());
        assert!(!read("Errors  2 errors\n1 passed\n").summed);
        let list = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(new(&list(&["a", "a", "b"]), &list(&["b", "a", "c"])), ["a"]);
    }
}
