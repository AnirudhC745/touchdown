//! What a run of the project's tests says: how many passed, and which failed.

use crate::Result;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::OnceLock;

mod runs;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Checked {
    pub ok: bool,
    /// Unknown for tools whose output we cannot read.
    pub passed: Option<u32>,
    /// Skipped, ignored, still to do, or expected to fail. `None` when the output does not say.
    pub skipped: Option<u32>,
    /// Names, as the test tool writes them. May be empty although something failed.
    pub failed: Vec<String>,
    /// How many failed, as the test tool counts them.
    pub broken: Option<u32>,
    /// Where the failures are: classes, packages and files.
    #[serde(skip)]
    pub places: Vec<String>,
    /// The output was so long that a part of it was not read.
    #[serde(skip)]
    pub cut: bool,
    /// It stopped at a failure, so some tests did not run.
    #[serde(skip)]
    pub early: bool,
    /// Seconds since 1970.
    pub time: u64,
    /// Failed once and passed when the same code was tested again.
    pub flaky: Vec<String>,
    /// The files that were tested, as an id of the undo store. Known only for runs that failed.
    pub tree: Option<String>,
    /// How long the whole check took, the last time all of it ran.
    pub seconds: f64,
}

/// What the agent learns from one run of the project's check.
#[derive(Debug, Default)]
pub struct Check {
    pub ok: bool,
    /// It was stopped at the time limit, so nobody knows whether it would pass.
    pub timed_out: bool,
    /// A program that the check needs is not installed, so nothing was tested.
    pub missing: bool,
    pub text: String,
    /// What running it again showed about a failure, for the model.
    pub hint: String,
    pub failed: Vec<String>,
}

impl Check {
    /// Nobody knows whether the work passes: that is neither good nor bad.
    pub fn unknown(&self) -> bool {
        self.timed_out || self.missing
    }
}

/// The same check for these tests only, where the test tool can do that and the command is a plain one.
pub fn only(line: &str, failed: &[String]) -> Option<String> {
    static PYTEST: OnceLock<Regex> = OnceLock::new();
    let line = line.trim();
    if failed.is_empty() || failed.len() > 50 || line.contains(|c: char| ";&|<>$`#()\\\n".contains(c)) {
        return None;
    }
    let names = |f: &dyn Fn(&str) -> String| failed.iter().map(|n| f(n)).collect::<Vec<_>>();
    if PYTEST.get_or_init(|| Regex::new(r"^(\S*python[\d.]* -m )?pytest\b").unwrap()).is_match(line) {
        return Some(format!("{line} {}", names(&|n| crate::text::quote(n)).join(" ")));
    }
    let words: Vec<&str> = line.split_whitespace().collect();
    match words[..] {
        ["cargo", "test", ..] if !words.contains(&"--") => {
            Some(format!("{line} -- --exact {}", names(&|n| crate::text::quote(n)).join(" ")))
        }
        ["go", "test", ..] if !words.iter().any(|w| w.trim_start_matches('-').starts_with("run")) => {
            let mut tests = names(&|n| regex::escape(n.split('/').next().unwrap_or(n)));
            tests.dedup();
            Some(format!("{line} -count=1 -run {}", crate::text::quote(&format!("^({})$", tests.join("|")))))
        }
        _ => None,
    }
}

/// Whether a command the agent runs is the project's check. How much it prints makes no difference, but
/// only where `-v` is known to mean that: `npm test -v` and `make test -v` print a version and test nothing.
pub fn same(check: &str, line: &str, root: &Path) -> bool {
    let words = |l: &str| -> Vec<String> {
        let here = format!("cd {} && ", root.display());
        let l = l.trim();
        let l = l.strip_prefix(&here).unwrap_or(l).trim_end_matches("2>&1").trim();
        static SAFE: OnceLock<Regex> = OnceLock::new();
        let safe = r"^(cargo test|go test|(\S*python[\d.]* -m )?pytest|\S*python[\d.]* -m unittest)( |$)";
        let safe = SAFE.get_or_init(|| Regex::new(safe).expect("built-in pattern")).is_match(l);
        let quiet = |w: &&str| !safe || !matches!(*w, "-q" | "--quiet" | "-v" | "-vv" | "--verbose");
        // `npm run test` is `npm test`.
        let mut w: Vec<String> = l.split_whitespace().filter(quiet).map(String::from).collect();
        if w.len() > 2 && matches!(w[0].as_str(), "npm" | "pnpm" | "yarn") && w[1] == "run" {
            w.remove(1);
        }
        w
    };
    let odd = |l: &str| l.contains(['"', '\'']);
    check.trim() == line.trim() || !odd(check) && !odd(line) && words(check) == words(line)
}

/// A test file, by the usual names.
pub fn is_test(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let stem = name.split('.').next().unwrap_or(name);
    let folder = path.split('/').rev().skip(1).any(|d| matches!(d, "tests" | "test" | "__tests__" | "spec"));
    stem.starts_with("test_")
        || ["_test", "_spec", "Test", "Tests"].iter().any(|e| stem.ends_with(e))
        || name.contains(".test.")
        || name.contains(".spec.")
        || folder && !name.ends_with(".md")
}

/// The check for only what is close to `files`, where the test tool can do that. `tests` are the
/// closest test files. A changed build file or shared setup can break anything, so then there is none.
pub fn near(line: &str, root: &Path, files: &[String], tests: &[String]) -> Option<String> {
    const SHARED: &[&str] = &[
        "conftest.py",
        "pytest.ini",
        "pyproject.toml",
        "setup.cfg",
        "setup.py",
        "tox.ini",
        "Cargo.toml",
        "Cargo.lock",
        "build.rs",
        "go.mod",
        "go.sum",
    ];
    let name = |f: &str| f.rsplit('/').next().unwrap_or(f).to_string();
    if files.is_empty() || files.iter().any(|f| SHARED.contains(&name(f).as_str())) {
        return None;
    }
    let words: Vec<&str> = line.split_whitespace().collect();
    if line.contains(|c: char| ";&|<>$`#()\\\n\"'".contains(c)) {
        return None;
    }
    let mut parts: Vec<String> = match words[..] {
        ["cargo", "test", ..] => {
            let all = std::fs::read_to_string(root.join("Cargo.toml")).ok()?;
            if !all.contains("[workspace]") || words[2..].iter().any(|w| !matches!(*w, "-q" | "--quiet")) {
                return None;
            }
            let of = |f: &String| {
                let dir = root
                    .join(f)
                    .ancestors()
                    .skip(1)
                    .take_while(|d| d.starts_with(root))
                    .find_map(|d| std::fs::read_to_string(d.join("Cargo.toml")).ok())?;
                let v: toml::Value = toml::from_str(&dir).ok()?;
                Some(format!("-p {}", v.get("package")?.get("name")?.as_str()?))
            };
            // A file outside every package can matter to all of them.
            files.iter().map(of).collect::<Option<_>>()?
        }
        ["go", "test", ref rest @ ..] if rest.contains(&"./...") => {
            let mut dirs: Vec<String> = files
                .iter()
                .chain(tests)
                .filter(|f| f.ends_with(".go"))
                .map(|f| f.rsplit_once('/').map_or(".".into(), |(d, _)| format!("./{d}")))
                .collect();
            dirs.sort();
            dirs.dedup();
            let few = line.replace("./...", &dirs.join(" "));
            return (!dirs.is_empty()).then_some(few);
        }
        _ => {
            let at = words.iter().position(|w| *w == "pytest")?;
            if words[at + 1..].iter().any(|w| !w.starts_with('-')) {
                return None;
            }
            tests.iter().filter(|t| t.ends_with(".py")).map(|t| crate::text::quote(t)).collect()
        }
    };
    parts.sort();
    parts.dedup();
    (!parts.is_empty()).then(|| format!("{line} {}", parts.join(" ")))
}

/// A fast check of the whole project that says one problem in each line.
pub fn quick(root: &Path) -> Option<&'static str> {
    let has = |f: &str| root.join(f).exists();
    if has("Cargo.toml") {
        Some("cargo check -q --message-format short")
    } else if has("tsconfig.json") && has("node_modules/.bin/tsc") {
        Some("node_modules/.bin/tsc --noEmit --pretty false")
    } else {
        has("go.mod").then_some("go vet ./...")
    }
}

/// The lines that name a problem: without numbers, to know them again after lines moved, and whole.
pub fn problems(text: &str) -> Vec<(String, String)> {
    static PLACE: OnceLock<Regex> = OnceLock::new();
    let place = PLACE.get_or_init(|| Regex::new(r"^(?:vet: )?\S*\.\w+[:(]\d+").expect("built-in pattern"));
    text.lines()
        .filter(|l| place.is_match(l) && !l.contains(": warning"))
        .map(|l| (l.chars().filter(|c| !c.is_ascii_digit()).collect(), crate::text::one_line(l, 400)))
        .collect()
}

fn number(re: &'static str, text: &str, cell: &'static OnceLock<Regex>) -> Option<u32> {
    let re = cell.get_or_init(|| Regex::new(re).expect("built-in pattern"));
    let mut found = re.captures_iter(text).filter_map(|c| c.get(1)?.as_str().parse::<u32>().ok()).peekable();
    found.peek()?;
    Some(found.sum())
}

/// How many passed, in the words of the common tools.
fn passed(text: &str) -> Option<u32> {
    static CARGO: OnceLock<Regex> = OnceLock::new();
    static JEST: OnceLock<Regex> = OnceLock::new();
    static NODE: OnceLock<Regex> = OnceLock::new();
    static PYTEST: OnceLock<Regex> = OnceLock::new();
    static UNITTEST: OnceLock<Regex> = OnceLock::new();
    static BROKEN: OnceLock<Regex> = OnceLock::new();
    number(r"(?m)^test result: .*?\b(\d+) passed;", text, &CARGO)
        .or_else(|| number(r"(?m)^\s*Tests:?\s+.*?\b(\d+) passed", text, &JEST))
        .or_else(|| number(r"(?m)^(?:#|ℹ) pass (\d+)", text, &NODE))
        .or_else(|| number(r"(?m)^=*\s*(?:\d+ \w+, )*(\d+) passed\b.* in [\d.]+s", text, &PYTEST))
        .or_else(|| {
            let ran = number(r"(?m)^Ran (\d+) tests? in", text, &UNITTEST)?;
            Some(ran - number(r"(?:failures|errors|skipped)=(\d+)", text, &BROKEN).unwrap_or(0).min(ran))
        })
}

/// How many failed, in the words of the common tools.
fn broken(text: &str) -> Option<u32> {
    static CARGO: OnceLock<Regex> = OnceLock::new();
    static JEST: OnceLock<Regex> = OnceLock::new();
    static NODE: OnceLock<Regex> = OnceLock::new();
    static PYTEST: OnceLock<Regex> = OnceLock::new();
    static PYTEST_ERROR: OnceLock<Regex> = OnceLock::new();
    static UNITTEST: OnceLock<Regex> = OnceLock::new();
    number(r"(?m)^test result: .*?\b(\d+) failed;", text, &CARGO)
        .or_else(|| number(r"(?m)^\s*Tests:?\s+.*?\b(\d+) failed", text, &JEST))
        .or_else(|| number(r"(?m)^(?:#|ℹ) (?:fail|cancelled) (\d+)", text, &NODE))
        .or_else(|| {
            let failed = number(r"(?m)^=*\s*(\d+) failed\b.* in [\d.]+s", text, &PYTEST);
            let errors = number(r"(?m)^=*\s*(?:\d+ \w+, )*(\d+) errors?\b.* in [\d.]+s", text, &PYTEST_ERROR);
            failed.into_iter().chain(errors).reduce(|a, b| a + b)
        })
        .or_else(|| number(r"(?m)^FAILED \(.*?(?:failures|errors)=(\d+)", text, &UNITTEST))
}

/// How many were left out or do not count, in the words of the common tools.
fn skipped(text: &str) -> Option<u32> {
    static CARGO: OnceLock<Regex> = OnceLock::new();
    static JEST: OnceLock<Regex> = OnceLock::new();
    static JEST_TODO: OnceLock<Regex> = OnceLock::new();
    static NODE: OnceLock<Regex> = OnceLock::new();
    static PYTEST: OnceLock<Regex> = OnceLock::new();
    static PYTEST_XFAIL: OnceLock<Regex> = OnceLock::new();
    static UNITTEST: OnceLock<Regex> = OnceLock::new();
    let both = |a: Option<u32>, b: Option<u32>| match (a, b) {
        (None, None) => None,
        _ => Some(a.unwrap_or(0) + b.unwrap_or(0)),
    };
    number(r"(?m)^test result: .*?\b(\d+) ignored;", text, &CARGO)
        .or_else(|| {
            both(
                number(r"(?m)^\s*Tests:?\s+.*?\b(\d+) skipped", text, &JEST),
                number(r"(?m)^\s*Tests:?\s+.*?\b(\d+) todo", text, &JEST_TODO),
            )
        })
        .or_else(|| number(r"(?m)^(?:#|ℹ) (?:skipped|todo) (\d+)", text, &NODE))
        .or_else(|| {
            both(
                number(r"(?m)^=*\s*(?:\d+ \w+, )*(\d+) skipped\b.* in [\d.]+s", text, &PYTEST),
                number(r"(?m)^=*\s*(?:\d+ \w+, )*(\d+) xfailed\b.* in [\d.]+s", text, &PYTEST_XFAIL),
            )
        })
        .or_else(|| number(r"(?m)^(?:OK|FAILED) \(.*?(?:skipped|expected failures)=(\d+)", text, &UNITTEST))
}

fn failed(text: &str) -> Vec<String> {
    static LINE: OnceLock<Regex> = OnceLock::new();
    let re = LINE.get_or_init(|| {
        Regex::new(concat!(
            r"^(?:(?:FAILED|ERROR|SUBFAILED[(\[].*[)\]]) (?P<pytest>\S+?::.+?)(?: - .*)?",
            r"|ERROR (?P<file>\S+\.py)(?: - .*)?",
            r"|(?:FAIL|ERROR): (?P<unittest>\S+) \(.*\).*",
            r"|\s*--- FAIL: (?P<go>\S+) \(.*",
            r"|test (?P<cargo>\S.*?) (?:- should panic )?\.\.\. FAILED",
            r"|(?P<quiet>\S.*?) --- FAILED",
            r"|\s*● (?P<jest>\S.* › .+)",
            r"|\s*FAIL\s+(?P<vitest>(?:\S+\s+)?\S+\.\w+ > .+?)",
            r"|\s*not ok \d+ - (?P<tap>.+?)(?: # .*)?",
            r"|\s*✖ (?P<node>.+?) \(\d[\d.]*ms\))\s*$"
        ))
        .expect("built-in pattern")
    });
    let lines: Vec<&str> = text.lines().collect();
    // Jest's own reader knows its headings from its tests, and which file a test is in.
    let jest = runs::jest(text);
    let mut out = jest.clone().unwrap_or_default();
    // Pytest names a file that it could not load only in its last part. Before that, it can be a log line.
    let last = lines.iter().position(|l| l.contains(" short test summary info ")).unwrap_or(lines.len());
    let mut go: Vec<String> = vec![];
    // Node lists the failed tests again at the end, without the groups around them.
    let list = lines.iter().position(|l| *l == "✖ failing tests:").unwrap_or(0);
    for (i, c) in lines.iter().enumerate().filter_map(|(i, l)| Some((i, re.captures(l)?))) {
        let Some(name) = c.iter().skip(1).flatten().next() else { continue };
        let group = |l: &&str| l.trim() == "failureType: 'subtestsFailed'";
        let about = lines[i + 1..].iter().take_while(|l| l.trim() != "...").take(12);
        if c.name("node").is_some() && i < list
            || c.name("tap").is_some() && about.into_iter().any(group)
            || c.name("jest").is_some() && jest.is_some()
            || c.name("file").is_some() && i < last
        {
            continue;
        }
        let name = name.as_str().split_whitespace().collect::<Vec<_>>().join(" ");
        if c.name("go").is_some() {
            go.push(name.clone());
        }
        if !out.contains(&name) && out.len() < 1000 {
            out.push(name);
        }
    }
    // Go repeats the outer test of a failing part.
    let part = |n: &String| go.iter().any(|o| o.strip_prefix(n.as_str()).is_some_and(|r| r.starts_with('/')));
    let outer: Vec<String> = go.iter().filter(|n| part(n)).cloned().collect();
    out.retain(|n| !outer.contains(n));
    out
}

/// Where the failures are: classes, packages and files. Two of them can have a test of the same name.
/// A file or a project that the names of its tests start with says nothing new.
fn places(text: &str, failed: &[String]) -> Vec<String> {
    static PLACE: OnceLock<Regex> = OnceLock::new();
    let re = PLACE.get_or_init(|| {
        Regex::new(concat!(
            r"^(?:(?:FAIL|ERROR): (\S+ \(.+)",
            r"|error: test failed, to rerun pass (.+)",
            r"|\s*FAIL\s+(\S+).*",
            r"|\s*location: '(.+?)(?::\d+)*'",
            r"|test at (.+?)(?::\d+)+)\s*$"
        ))
        .expect("built-in pattern")
    });
    let mut out: Vec<String> = vec![];
    for c in text.lines().filter_map(|l| re.captures(l)) {
        let Some(place) = c.iter().skip(1).flatten().next().map(|m| m.as_str()) else { continue };
        let named = |n: &String| n.strip_prefix(place).is_some_and(|r| r.starts_with(' '));
        if !out.iter().any(|o| o == place) && !failed.iter().any(named) {
            out.push(place.into());
        }
    }
    out
}

/// Cargo runs no more test programs after one that fails, and other tools can be asked to do the same.
fn stopped_early(text: &str) -> bool {
    let cargo = text.contains("test failed, to rerun pass");
    let all = text.contains(" target failed:") || text.contains(" targets failed:");
    cargo && !all || text.contains("! stopping after ")
}

/// The exit code decides; the text only adds details.
pub fn read(ok: bool, text: &str) -> Checked {
    let text = &*runs::unmixed(text);
    let mut runs = runs::read(text);
    let sum = |first: Option<u32>, more: fn(&runs::Runs) -> u32| {
        first.into_iter().chain(runs.iter().map(more)).reduce(u32::saturating_add)
    };
    let (passed, skipped) = (sum(passed(text), |r| r.passed), sum(skipped(text), |r| r.skipped));
    let (mut names, mut spots, mut count) = (vec![], vec![], None);
    if !ok {
        count = sum(broken(text), |r| r.broken);
        names = failed(text);
        // With one name missing, the others would say that nothing else failed.
        if !runs.iter().all(runs::Runs::complete) {
            names.clear();
        } else {
            names.extend(runs::once(runs.iter_mut().flat_map(|r| std::mem::take(&mut r.failed)).collect()));
        }
        spots = places(text, &names);
        spots.extend(runs.iter_mut().flat_map(|r| std::mem::take(&mut r.places)));
    }
    Checked {
        ok,
        passed,
        skipped,
        failed: names,
        places: spots,
        broken: count,
        early: !ok && stopped_early(text),
        time: crate::session::now(),
        ..Checked::default()
    }
}

/// `tests/test_a.py::TestLogin::test_logout[1]` is `logout[1]` in a list where room is short.
pub fn short(name: &str) -> &str {
    let last = [" › ", " > ", "::"].iter().fold(name, |n, s| n.rsplit(s).next().unwrap_or(n));
    let bare = last.strip_prefix("test_").or_else(|| last.strip_prefix("Test")).unwrap_or(last);
    if bare.is_empty() { last } else { bare }
}

const FILE: &str = "last_check.json";

impl Checked {
    pub fn load(brain: &Path) -> Option<Checked> {
        serde_json::from_slice(&std::fs::read(brain.join(FILE)).ok()?).ok()
    }

    pub fn save(&self, brain: &Path) -> Result<()> {
        let text = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        std::fs::write(brain.join(FILE), text).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_only_the_tests_that_failed() {
        let one = |line: &str, n: &str| only(line, &[n.to_string()]);
        let id = "tests/test_a.py::test_x[a b]";
        assert_eq!(
            one(".venv/bin/python -m pytest -q", id).unwrap(),
            format!(".venv/bin/python -m pytest -q {}", crate::text::quote(id))
        );
        assert_eq!(
            one("cargo test -q", "a::bad").unwrap(),
            format!("cargo test -q -- --exact {}", crate::text::quote("a::bad"))
        );
        assert_eq!(
            one("go test ./...", "TestA/big").unwrap(),
            format!("go test ./... -count=1 -run {}", crate::text::quote("^(TestA)$"))
        );
        // Where that is not sure to work, the whole check runs instead.
        for line in ["npm test", "pytest && ruff check", "cargo test -- --nocapture", "go test -run A ./..."]
        {
            assert_eq!(one(line, "a"), None, "{line}");
        }
        assert_eq!(only("pytest", &[]), None);
    }

    #[test]
    fn knows_the_check_in_other_words() {
        let root = Path::new("/work/app");
        for (check, line) in [
            ("cargo test -q", "cargo test"),
            ("cargo test -q", "cd /work/app && cargo test 2>&1"),
            ("npm test", "npm run test"),
            ("python3 -m pytest -q", "python3 -m pytest -v"),
        ] {
            assert!(same(check, line, root), "{line}");
        }
        for (check, line) in [
            ("cargo test -q", "cargo test login"),
            ("cargo test -q", "cargo test | tail -5"),
            ("cargo test -q", "cd sub && cargo test"),
            ("npm test", "npm run test:unit"),
            ("make test", "make"),
        ] {
            assert!(!same(check, line, root), "{line}");
        }
    }

    #[test]
    fn finds_the_closest_tests() {
        let root = std::env::temp_dir().join(format!("td-near-{}", std::process::id()));
        for (f, t) in [
            ("Cargo.toml", "[workspace]\nmembers = [\"a\"]\n"),
            ("a/Cargo.toml", "[package]\nname = \"first\"\n"),
            ("a/src/lib.rs", ""),
        ] {
            std::fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
            std::fs::write(root.join(f), t).unwrap();
        }
        let n = |line: &str, files: &[&str], tests: &[&str]| {
            let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            near(line, &root, &v(files), &v(tests))
        };
        assert_eq!(
            n("cargo test -q", &["a/src/lib.rs", "a/src/x.rs"], &[]).unwrap(),
            "cargo test -q -p first"
        );
        assert_eq!(n("cargo test -q", &["a/src/lib.rs", "README.md"], &[]), None);
        assert_eq!(n("go test ./...", &["b/x.go", "main.go"], &[]).unwrap(), "go test . ./b");
        let py = "python3 -m pytest -q";
        assert_eq!(n(py, &["a.py"], &["tests/test_a.py"]).unwrap(), format!("{py} 'tests/test_a.py'"));
        // Without a sure answer everything runs at once.
        assert_eq!(n(py, &["a.py"], &[]), None);
        assert_eq!(n(py, &["a.py", "tests/conftest.py"], &["tests/test_a.py"]), None);
        assert_eq!(n("npm test", &["a.js"], &["a.test.js"]), None);
        std::fs::remove_dir_all(&root).unwrap();
        for t in ["tests/a.py", "a/test_x.py", "x_test.go", "src/a.test.ts", "src/FooTest.java"] {
            assert!(is_test(t), "{t}");
        }
        for t in ["src/latest.py", "contest.js", "src/testing_tools.rs", "tests/README.md"] {
            assert!(!is_test(t), "{t}");
        }
    }

    #[test]
    fn reads_problems() {
        let p = problems(
            "src/a.rs:3:5: error[E0308]: mismatched\nsrc/a.rs:1:1: warning: unused\nerror: could not compile\nsrc/b.ts(4,2): error TS2322: no\n",
        );
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].0, "src/a.rs::: error[E]: mismatched");
    }

    #[test]
    fn knows_two_tests_of_the_same_name_apart() {
        let places = |text: &str| places(text, &[]);
        let a = places(
            "FAIL: test_x (m.A.test_x)\nFAIL\tapp/a\t0.1s\nerror: test failed, to rerun pass `-p a --lib`",
        );
        let b = places(
            "FAIL: test_x (m.B.test_x)\nFAIL\tapp/b\t0.1s\nerror: test failed, to rerun pass `-p b --lib`",
        );
        assert!(a.len() == 3 && a.iter().all(|p| !b.contains(p)), "{a:?}");
        let line = |n: u32| places(&format!("  location: '/w/a.test.js:{n}:1'"));
        assert!(line(3) == line(4) && line(3).len() == 1);
        assert_eq!(places("test at tests/a.test.js:3:1\n"), ["tests/a.test.js"]);
    }

    #[test]
    fn counts_what_failed() {
        for (text, n) in [
            (
                "test result: FAILED. 3 passed; 1 failed; 0 ignored\ntest result: FAILED. 0 passed; 2 failed;\n",
                3,
            ),
            ("Tests:       2 failed, 3 passed, 5 total\n", 2),
            ("      Tests  2 failed | 3 passed (5)\n", 2),
            ("# pass 9\n# fail 4\n# cancelled 1\n", 5),
            ("== 2 failed, 3 passed, 1 error in 0.1s ==\n", 3),
            ("1 error in 0.1s\n", 1),
            ("Ran 5 tests in 0.1s\n\nFAILED (failures=2, skipped=1)\n", 2),
        ] {
            assert_eq!(read(false, text).broken, Some(n), "{text}");
        }
        assert_eq!(read(false, "Killed\n").broken, None);
        let one = "error: test failed, to rerun pass `--lib`\n";
        assert!(read(false, one).early && !read(false, &format!("{one}error: 1 target failed:\n")).early);
    }

    #[test]
    fn counts_what_was_skipped() {
        for (text, n) in [
            (
                "test result: ok. 3 passed; 0 failed; 2 ignored; 0 measured\ntest result: ok. 1 passed; 0 failed; 1 ignored;",
                Some(3),
            ),
            ("Tests:       1 skipped, 2 todo, 3 passed, 6 total", Some(3)),
            ("      Tests  3 passed | 1 skipped (4)", Some(1)),
            ("# pass 3\n# fail 0\n# skipped 1\n# todo 0", Some(1)),
            ("==== 1 failed, 3 passed, 2 skipped, 1 xfailed, 4 warnings in 0.10s ====", Some(3)),
            ("Ran 2 tests in 0.0s\n\nOK (skipped=1)", Some(1)),
            ("3 passed in 0.10s", None),
            ("I skipped 4 lunches", None),
        ] {
            assert_eq!(read(true, text).skipped, n, "{text}");
        }
    }

    #[test]
    fn reads_the_common_test_tools() {
        for (name, text, n, bad) in [
            (
                "pytest",
                "..F\nFAILED tests/test_a.py::test_logout - assert 1 == 2\nERROR tests/test_b.py::T::test_x[a b]\n1 failed, 12 passed, 1 error in 0.12s\n",
                Some(12),
                vec!["tests/test_a.py::test_logout", "tests/test_b.py::T::test_x[a b]"],
            ),
            (
                "pytest, parts of a test",
                "SUBFAILED(code='a b') tests/a.py::T::test_x - AssertionError: 'a' != 'b (c) d'\nSUBFAILED[odd] (i=1) tests/a.py::T::test_x - assert 1\n1 failed, 10 passed, 41 subtests passed in 0.06s\n",
                Some(10),
                vec!["tests/a.py::T::test_x"],
            ),
            ("pytest, all bad", "FAILED a.py::test_x\n1 failed in 0.02s\n", None, vec!["a.py::test_x"]),
            (
                "unittest",
                "FAIL: test_a (m.C.test_a)\n---\nRan 5 tests in 0.1s\n\nFAILED (failures=1, errors=1)\n",
                Some(3),
                vec!["test_a"],
            ),
            (
                "cargo",
                "test a::ok ... ok\ntest a::bad ... FAILED\ntest result: FAILED. 3 passed; 1 failed; 0 ignored\ntest result: ok. 4 passed; 0 failed;\n",
                Some(7),
                vec!["a::bad"],
            ),
            (
                "node 24",
                "▶ outer\n  ✖ bad (0.2ms)\n✖ outer (1.5ms)\nℹ tests 3\nℹ pass 1\nℹ fail 2\n\n✖ failing tests:\n\ntest at a.test.js:3:1\n✖ bad (0.2ms)\n",
                Some(1),
                vec!["bad"],
            ),
            (
                "node 22, to a pipe",
                "    not ok 2 - bad\n      ---\n      failureType: 'testCodeFailure'\n      ...\nnot ok 1 - outer\n  ---\n  type: 'suite'\n  failureType: 'subtestsFailed'\n  ...\n# pass 1\n# fail 1\n",
                Some(1),
                vec!["bad"],
            ),
            ("cargo -q", "a::bad --- FAILED\n", None, vec!["a::bad"]),
            (
                "cargo, an example in the docs",
                "src/lib.rs - Either<L,R>::is_left (line 233) --- FAILED\ntest src/lib.rs - b (line 2) ... FAILED\ntest result: FAILED. 59 passed; 2 failed; 0 ignored\n",
                Some(59),
                vec!["src/lib.rs - Either<L,R>::is_left (line 233)", "src/lib.rs - b (line 2)"],
            ),
            (
                "go",
                "--- FAIL: TestA (0.00s)\n    --- FAIL: TestA/big (0.00s)\nFAIL\nFAIL\tx 0.1s\n",
                None,
                vec!["TestA/big"],
            ),
            (
                "jest",
                "  ● login › sends mail\n\nTests:       1 failed, 13 passed, 14 total\n",
                Some(13),
                vec!["login › sends mail"],
            ),
            (
                "vitest",
                " FAIL  src/a.test.ts > login > sends mail\n      Tests  1 failed | 13 passed (14)\n",
                Some(13),
                vec!["src/a.test.ts > login > sends mail"],
            ),
            ("node", "not ok 2 - adds\n# pass 3\n# fail 1\n", Some(3), vec!["adds"]),
            ("other", "BUILD FAILED\nmake: *** [test] Error 1\n", None, vec![]),
        ] {
            let c = read(false, text);
            assert_eq!((c.passed, c.failed), (n, bad.iter().map(|s| s.to_string()).collect()), "{name}");
        }
        assert!(read(true, "FAILED a.py::test_x\n").failed.is_empty());
        assert_eq!(short("tests/test_a.py::T::test_logout[1]"), "logout[1]");
        assert_eq!(short("login › sends mail"), "sends mail");
        assert_eq!((short("a::bad"), short("TestA/big"), short("test_")), ("bad", "A/big", "test_"));
    }
}
