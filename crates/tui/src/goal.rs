//! The goal line and the list of changed files: what the panel beside the conversation shows.

use crate::style::*;
use std::path::{Path, PathBuf};
use touchdown_core::checkpoint::{Old, ROOM, fits};
use touchdown_core::diff::{DiffLine, counts, diff};
use touchdown_core::results::{Checked, short};

/// How far the project's tests are from passing.
#[derive(Default)]
pub struct Goal {
    /// Every test that failed since the work began; the ball moves as they pass.
    needs: Vec<String>,
    last: Option<Checked>,
}

impl Goal {
    pub fn see(&mut self, c: Checked) {
        for f in &c.failed {
            if !self.needs.contains(f) {
                self.needs.push(f.clone());
            }
        }
        self.last = Some(c);
    }

    /// A new request: only what fails now still counts.
    pub fn begin(&mut self) {
        self.needs = self.last.as_ref().map_or(vec![], |l| l.failed.clone());
    }

    /// The code changed, so tests that passed prove nothing any more.
    pub fn changed(&mut self) {
        if self.last.as_ref().is_some_and(|l| l.ok) {
            *self = Goal::default();
        }
    }

    /// The files went back, so nothing that was tested counts any more.
    pub fn forget(&mut self) {
        *self = Goal::default();
    }

    pub fn is_known(&self) -> bool {
        self.last.is_some()
    }

    pub fn last(&self) -> Option<&Checked> {
        self.last.as_ref()
    }

    /// How many are known to fail.
    pub fn open(&self) -> usize {
        self.last.as_ref().map_or(0, |l| l.failed.len())
    }

    fn fixed(&self) -> usize {
        let failed = self.last.as_ref().map_or(&[][..], |l| &l.failed);
        self.needs.iter().filter(|n| !failed.contains(n)).count()
    }

    pub fn words(&self) -> String {
        let n = self.needs.len();
        match &self.last {
            None => "not tested yet".into(),
            Some(_) if n > 0 => format!("{} of {n} fixed", self.fixed()),
            Some(l) if l.ok => passed(l),
            Some(_) => "tests fail".into(),
        }
    }

    pub fn heading(&self) -> String {
        match &self.last {
            None => dim(&self.words()),
            Some(l) if l.ok => bold(&green(&self.words())),
            Some(_) => bold(&self.words()),
        }
    }

    pub fn field(&self, cols: usize) -> String {
        field(self.fixed(), self.needs.len(), self.last.as_ref().is_some_and(|l| l.ok), cols)
    }

    /// Each test that had to be fixed, the open ones first.
    pub fn tests(&self, max: usize) -> Vec<String> {
        if max == 0 {
            return vec![];
        }
        let Some(l) = &self.last else { return vec![] };
        let (open, done): (Vec<_>, Vec<_>) = self.needs.iter().partition(|n| l.failed.contains(n));
        let open = open.iter().map(|n| format!("{} {}", red("✗"), clean(short(n))));
        let done = done.iter().map(|n| format!("{} {}", green("✓"), dim(&clean(short(n)))));
        let mut all: Vec<String> = open.chain(done).collect();
        if all.len() > max {
            let more = all.len() + 1 - max;
            all.truncate(max - 1);
            all.push(dim(&format!("{more} more")));
        }
        all
    }
}

/// The field: a ball on its way to the goal line at the right.
pub fn field(done: usize, of: usize, over: bool, cols: usize) -> String {
    let n = cols.saturating_sub(1).max(2);
    if over {
        return green(&("━".repeat(n) + "┃"));
    }
    let at = (done * (n - 1)).checked_div(of).unwrap_or(0).min(n - 2);
    format!("{}{}{}", accent(&"━".repeat(at)), bold("●"), dim(&("─".repeat(n - at - 1) + "┃")))
}

pub fn passed(c: &Checked) -> String {
    match c.passed {
        Some(1) => "1 test passes".into(),
        Some(n) if n > 0 => format!("{n} tests pass"),
        _ => "tests pass".into(),
    }
}

pub struct File {
    pub name: String,
    path: PathBuf,
    /// Before the first change. `None` for a new file. Without a diff it only says that there was one.
    old: Option<String>,
    /// Unknown when a command changed it.
    pub diff: Option<Vec<DiffLine>>,
}

/// What changed in this conversation, each file against how it was at the start.
#[derive(Default)]
pub struct Files(pub Vec<File>);

impl Files {
    pub fn edited(&mut self, root: &Path, c: &touchdown_core::ui::Change) {
        let at = self.0.iter().position(|f| f.path == c.path && f.diff.is_some());
        let old = match at {
            Some(i) => self.0.remove(i).old,
            None => c.old.clone(),
        };
        self.0.retain(|f| f.path != c.path);
        let lines = diff(old.as_deref().unwrap_or(""), &c.new);
        let name = c.path.strip_prefix(root).unwrap_or(&c.path).to_string_lossy().into_owned();
        if !lines.is_empty() || old.is_none() {
            self.0.push(File { name, path: c.path.clone(), old, diff: Some(lines) });
        }
    }

    /// Files as they were before work that was cut off, or before a conversation that goes on.
    pub fn since(&mut self, root: &Path, files: Vec<(String, Old)>) {
        let mut room = ROOM;
        for (name, old) in files {
            let path = root.join(&name);
            let (old, known) = match old {
                Old::New => (None, true),
                Old::Text(t) => {
                    String::from_utf8(t).map_or((Some(String::new()), false), |t| (Some(t), true))
                }
                Old::Large => (Some(String::new()), false),
            };
            // What is there now can be too large as well, and a new picture is not text either.
            let can_compare = known
                && std::fs::metadata(&path)
                    .map_or(true, |m| fits(m.len(), &mut room) && std::fs::read_to_string(&path).is_ok());
            self.0.push(File { name, path, old, diff: can_compare.then(Vec::new) });
        }
        self.look_again();
    }

    /// Files that a command changed, known only by name.
    pub fn named(&mut self, root: &Path, names: &[String]) {
        for n in names.iter().filter(|n| !self.0.iter().any(|f| f.name == **n)).collect::<Vec<_>>() {
            self.0.push(File { name: n.clone(), path: root.join(n), old: None, diff: None });
        }
    }

    /// Compares with what is on disk, after a command, an undo or a step back.
    pub fn look_again(&mut self) {
        self.0.retain_mut(|f| {
            // Pictures and files that are too large have no diff.
            if f.diff.is_none() {
                return f.old.is_some() || f.path.exists();
            }
            let now = std::fs::read_to_string(&f.path).ok();
            if now == f.old {
                return false;
            }
            f.diff = Some(diff(f.old.as_deref().unwrap_or(""), now.as_deref().unwrap_or("")));
            true
        });
    }

    pub fn list(&self, cols: usize) -> Vec<String> {
        self.0
            .iter()
            .map(|f| ends(&tail(&clean(&f.name), cols.saturating_sub(10)), &f.size(), cols))
            .collect()
    }
}

impl File {
    pub fn size(&self) -> String {
        let Some((plus, minus)) = self.diff.as_deref().map(counts) else { return String::new() };
        let plus = if plus > 0 { green(&format!("+{plus}")) } else { String::new() };
        let minus = if minus > 0 { red(&format!("-{minus}")) } else { String::new() };
        format!("{plus} {minus}").trim().to_string()
    }
}

/// The end of a path says more than its start.
pub fn tail(s: &str, max: usize) -> String {
    let long = s.chars().count().saturating_sub(max);
    if long == 0 { s.into() } else { format!("…{}", s.chars().skip(long + 1).collect::<String>()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(ok: bool, failed: &[&str]) -> Checked {
        Checked {
            ok,
            passed: Some(9),
            failed: failed.iter().map(|s| s.to_string()).collect(),
            time: 1,
            ..Checked::default()
        }
    }
    fn ball(g: &Goal) -> usize {
        let f = cut(&g.field(21), 0, 99).1;
        f.chars().position(|c| c == '●').unwrap_or(99)
    }

    #[test]
    fn the_ball_counts_only_what_needs_fixing() {
        let mut g = Goal::default();
        assert_eq!((g.words().as_str(), ball(&g), g.tests(5).len()), ("not tested yet", 0, 0));
        g.see(run(false, &["t::a", "t::b"]));
        assert_eq!((g.words().as_str(), ball(&g)), ("0 of 2 fixed", 0));
        g.see(run(false, &["t::b"]));
        assert_eq!((g.words().as_str(), ball(&g)), ("1 of 2 fixed", 9));
        assert!(g.tests(5)[0].contains("b") && g.tests(5)[1].contains("✓"));
        g.see(run(true, &[]));
        assert_eq!((g.words().as_str(), ball(&g)), ("2 of 2 fixed", 99));
        g.begin();
        assert_eq!(g.words(), "9 tests pass");
        g.changed();
        assert!(!g.is_known());
        g.see(run(false, &[]));
        assert_eq!(g.words(), "tests fail");
        g.see(run(false, &["a", "b", "c", "d"]));
        assert_eq!(g.tests(3).len(), 3);
    }

    #[test]
    fn tests_fit_even_when_only_the_summary_has_room() {
        let mut g = Goal::default();
        g.see(run(false, &["a", "b"]));
        assert!(g.tests(0).is_empty());
        assert_eq!(g.tests(1), [dim("2 more")]);
    }

    #[test]
    fn files_are_compared_with_how_they_were() {
        let dir = std::env::temp_dir().join(format!("td-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.txt");
        let change = |old: Option<&str>, new: &str| touchdown_core::ui::Change {
            path: path.clone(),
            old: old.map(String::from),
            new: new.into(),
        };
        let mut f = Files::default();
        f.edited(&dir, &change(Some("1\n2\n"), "1\n3\n"));
        f.edited(&dir, &change(Some("1\n3\n"), "1\n4\n5\n"));
        assert_eq!((f.0.len(), f.0[0].name.as_str()), (1, "a.txt"));
        assert_eq!(cut(&f.0[0].size(), 0, 99).1, "+2 -1");
        std::fs::write(&path, "1\n2\n").unwrap();
        f.look_again();
        assert!(f.0.is_empty());
        std::fs::write(&path, [0xff, 0xfe]).unwrap();
        f.named(&dir, &["a.txt".into()]);
        f.look_again();
        assert_eq!(f.list(20), ["a.txt"]);
        assert_eq!(tail("src/deep/file.rs", 8), "…file.rs");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn files_that_are_too_large_are_listed_without_lines() {
        let dir = std::env::temp_dir().join(format!("td-large-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, size) in [("grown", ROOM), ("log", 9), ("new", ROOM), ("small", 0)] {
            std::fs::File::create(dir.join(name)).unwrap().set_len(size).unwrap();
        }
        let text = || Old::Text("1\n".into());
        let old = [
            ("gone", text()),
            ("gone log", Old::Large),
            ("gone new", Old::New),
            ("grown", text()),
            ("log", Old::Large),
            ("new", Old::New),
            ("small", text()),
        ];
        let mut f = Files::default();
        f.since(&dir, old.map(|(n, o)| (n.to_string(), o)).into());
        let list: Vec<String> =
            f.0.iter().map(|f| format!("{} {}", f.name, cut(&f.size(), 0, 99).1)).collect();
        assert_eq!(list, ["gone -1", "gone log ", "grown ", "log ", "new ", "small -1"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
