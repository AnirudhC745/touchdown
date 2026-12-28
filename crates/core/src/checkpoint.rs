//! Undo. Each turn is saved in a separate git store outside the project, so the project's own
//! history is never touched.

use crate::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

const SKIP: &str = ".env\n.env.*\n.brain\nnode_modules\ntarget/\n.venv\nvenv/\n__pycache__/\ndist/\nbuild/\n.next/\n.gradle/\n*.pem\n*.key\n.DS_Store\n";

pub struct Checkpoints {
    root: PathBuf,
    store: PathBuf,
    /// Git allows one save at a time.
    saving: Mutex<()>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Turn {
    /// The same id as in the conversation, so both can go back together.
    #[serde(default)]
    pub id: String,
    pub before: String,
    pub after: String,
    pub title: String,
}

impl Checkpoints {
    /// `None` when git is missing.
    pub fn open(root: &Path, folder: &Path) -> Option<Checkpoints> {
        let c = Checkpoints { root: root.into(), store: folder.join("undo.git"), saving: Mutex::new(()) };
        if !c.store.join("HEAD").exists() {
            fs::create_dir_all(&c.store).ok()?;
            c.git(&["init", "-q"]).ok()?;
        }
        fs::create_dir_all(c.store.join("info")).ok()?;
        fs::write(c.store.join("info/exclude"), SKIP).ok()?;
        Some(c)
    }

    fn git(&self, args: &[&str]) -> Result<Vec<u8>> {
        self.git_on(None, args)
    }

    /// With its own `index`, git leaves the one for undo alone.
    fn git_on(&self, index: Option<&Path>, args: &[&str]) -> Result<Vec<u8>> {
        let mut cmd = Command::new("git");
        cmd.args(["-c", "core.autocrlf=false", "-c", "core.quotepath=false", "-c", "gc.auto=0"])
            .args(args)
            .current_dir(&self.root)
            .env("GIT_DIR", &self.store)
            .env("GIT_WORK_TREE", &self.root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_INDEX_FILE");
        if let Some(i) = index {
            cmd.env("GIT_INDEX_FILE", i);
        }
        let o = cmd.output().map_err(|e| format!("git: {e}"))?;
        if o.status.success() {
            Ok(o.stdout)
        } else {
            Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
        }
    }

    fn text(&self, args: &[&str]) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.git(args)?).trim().to_string())
    }

    /// Saves the project as it is now and returns its id.
    pub fn save(&self) -> Result<String> {
        let _one = self.saving.lock().unwrap();
        // The first save takes in every file of the project. A "big" file goes straight into one pack,
        // and that is many times faster than one small file for each. Later saves are small, and each
        // would leave a pack of its own.
        let packed = !self.store.join("index").exists()
            && self.git(&["-c", "core.bigFileThreshold=1", "add", "-A", "--ignore-errors", "."]).is_ok();
        let added = if packed { Ok(vec![]) } else { self.git(&["add", "-A", "--ignore-errors", "."]) };
        added.or_else(|e| {
            // One unreadable file should not turn undo off.
            if e.contains("adding files failed") || e.contains("Permission denied") {
                Ok(vec![])
            } else {
                Err(e)
            }
        })?;
        self.text(&["write-tree"])
    }

    fn turns(&self) -> Vec<Turn> {
        let text = fs::read_to_string(self.store.join("turns.jsonl")).unwrap_or_default();
        text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
    }

    fn write_turns(&self, turns: &[Turn]) -> Result<()> {
        let lines: Vec<String> = turns.iter().map(|t| serde_json::to_string(t).unwrap()).collect();
        fs::write(self.store.join("turns.jsonl"), lines.join("\n") + "\n").map_err(|e| e.to_string())
    }

    /// Records a finished turn. Returns the changed files.
    pub fn finish(&self, before: &str, id: &str, title: &str) -> Result<Vec<String>> {
        let after = self.save()?;
        if after == before {
            return Ok(vec![]);
        }
        let mut turns = self.turns();
        turns.push(Turn { id: id.into(), before: before.into(), after: after.clone(), title: title.into() });
        let extra = turns.len().saturating_sub(1000);
        self.write_turns(&turns[extra..])?;
        Ok(self.changed(before, &after)?.into_iter().map(|c| c.1).collect())
    }

    /// Turns `dir`, a copy of the project as it is `now`, into the project as it was `before`. Git does
    /// the writing, because it replaces a link instead of writing through it to a file somewhere else.
    pub(crate) fn turn_back(&self, dir: &Path, before: &str, now: &str) -> Result<()> {
        let (new, old): (Vec<_>, Vec<_>) =
            self.changed(before, now)?.into_iter().partition(|(kind, _)| *kind == 'A');
        for (_, path) in new {
            let _ = fs::remove_file(dir.join(path));
        }
        let index = self.store.join(format!("look-{}.index", std::process::id()));
        let result = self.git_on(Some(&index), &["read-tree", before]).and_then(|_| {
            let prefix = format!("--prefix={}/", dir.display());
            for some in old.chunks(200) {
                let mut args = vec!["checkout-index", "-f", "-q", &prefix, "--"];
                args.extend(some.iter().map(|c| c.1.as_str()));
                self.git_on(Some(&index), &args)?;
            }
            Ok(())
        });
        let _ = fs::remove_file(&index);
        result
    }

    /// The content of a file at `then`, if it was there.
    pub(crate) fn content(&self, then: &str, path: &str) -> Option<Vec<u8>> {
        self.git(&["cat-file", "blob", &format!("{then}:{path}")]).ok()
    }

    /// Files that lost or altered lines since `before`, or are gone. Pure additions do not count.
    pub(crate) fn altered(&self, before: &str, now: &str) -> Result<Vec<String>> {
        let out = self.git(&["diff", "--numstat", "-z", "--no-renames", before, now])?;
        let text = String::from_utf8_lossy(&out).into_owned();
        let lines = text.split('\0').filter_map(|l| {
            let mut parts = l.splitn(3, '\t');
            let (_, minus, path) = (parts.next()?, parts.next()?, parts.next()?);
            (minus != "0").then(|| path.to_string())
        });
        Ok(lines.collect())
    }

    /// The difference as text, for a model to read.
    pub(crate) fn patch(&self, before: &str, now: &str) -> Result<String> {
        let out = self.git(&["diff", "--no-color", "--no-ext-diff", "--no-textconv", before, now])?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    /// Puts the project back to how it was at `then`, if every difference is `ours`. Otherwise nothing
    /// is touched: half of it would be neither the one state nor the other. Returns the files.
    pub(crate) fn put_back(&self, then: &str, ours: impl Fn(&str) -> bool) -> Result<Vec<String>> {
        let now = self.save()?;
        let mut done = vec![];
        let list = self.changed(then, &now)?;
        if !list.iter().all(|c| ours(&c.1)) {
            return Ok(done);
        }
        for (kind, path) in list {
            match kind {
                'A' => fs::remove_file(self.root.join(&path)).map_err(|e| format!("{path}: {e}"))?,
                _ => drop(self.git(&["checkout", then, "--", &path])?),
            }
            done.push(path);
        }
        Ok(done)
    }

    pub(crate) fn changed(&self, a: &str, b: &str) -> Result<Vec<(char, String)>> {
        let out = self.git(&["diff-tree", "-r", "-z", "--no-renames", "--name-status", a, b])?;
        let text = String::from_utf8_lossy(&out).into_owned();
        let parts: Vec<&str> = text.split('\0').filter(|s| !s.is_empty()).collect();
        Ok(parts
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| (p[0].chars().next().unwrap_or('M'), p[1].to_string()))
            .collect())
    }

    /// Takes back the last turn. Files the user edited since then are never overwritten.
    pub fn undo(&self) -> Result<(String, Vec<String>)> {
        let turn = self.turns().pop().ok_or("There is nothing to undo.")?;
        let now = self.save()?;
        let files = self.take_back(std::slice::from_ref(&turn), &now)?;
        let mut turns = self.turns();
        turns.pop();
        self.write_turns(&turns)?;
        Ok((turn.title, files))
    }

    /// Takes back all of these turns together. `undo` brings the files forward again.
    pub fn rewind(&self, ids: &[String]) -> Result<Vec<String>> {
        let (mut back, kept): (Vec<Turn>, Vec<Turn>) =
            self.turns().into_iter().partition(|t| !t.id.is_empty() && ids.contains(&t.id));
        if back.is_empty() {
            return Ok(vec![]);
        }
        let now = self.save()?;
        let files = self.take_back(&back, &now)?;
        self.write_turns(&kept)?;
        let title = format!("going back before \"{}\"", back.remove(0).title);
        self.finish(&now, "", &title)?;
        Ok(files)
    }

    /// Puts files back to how they were before the first of `turns` (oldest first) that changed them.
    /// All or nothing: one file that somebody else edited in between stops everything.
    fn take_back(&self, turns: &[Turn], now: &str) -> Result<Vec<String>> {
        let mut first: BTreeMap<String, (char, String)> = BTreeMap::new();
        let mut clash = BTreeSet::new();
        for (i, t) in turns.iter().enumerate() {
            for (kind, path) in self.changed(&t.before, &t.after)? {
                first.entry(path).or_insert((kind, t.before.clone()));
            }
            let next = turns.get(i + 1).map_or(now, |n| n.before.as_str());
            let between = self.changed(&t.after, next)?;
            clash.extend(between.into_iter().map(|c| c.1).filter(|p| first.contains_key(p)));
        }
        if !clash.is_empty() {
            return Err(format!(
                "Nothing was undone: these files were edited after the agent finished, and undoing would lose that: {}",
                clash.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
        for (path, (kind, before)) in &first {
            let full = self.root.join(path);
            if *kind == 'A' {
                match fs::remove_file(&full) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{path}: {e}")),
                    _ => {}
                }
                // Leaves no empty folders behind.
                let mut dir = full.parent();
                while let Some(d) = dir.filter(|d| *d != self.root && fs::remove_dir(d).is_ok()) {
                    dir = d.parent();
                }
            } else {
                self.git(&["checkout", before, "--", path])?;
            }
        }
        Ok(first.into_keys().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Temp {
            let d = std::env::temp_dir().join(format!("td-undo-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(d.join("project")).unwrap();
            Temp(d)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn count(c: &Checkpoints, what: &str) -> usize {
        let text = c.text(&["count-objects", "-v"]).unwrap();
        text.lines().find_map(|l| l.strip_prefix(what)?.strip_prefix(": ")).unwrap().parse().unwrap()
    }

    #[test]
    fn the_first_save_makes_one_pack_and_undo_works_from_it() {
        let t = Temp::new("pack");
        let root = t.0.join("project");
        fs::create_dir_all(root.join("in")).unwrap();
        for i in 0..200 {
            fs::write(root.join(format!("in/{i}.txt")), format!("file {i}\n")).unwrap();
        }
        fs::write(root.join("empty"), "").unwrap();
        fs::write(root.join("windows.txt"), "one\r\ntwo\r\n").unwrap();
        let c = Checkpoints::open(&root, &t.0).unwrap();
        let before = c.save().unwrap();
        assert_eq!(count(&c, "packs"), 1);
        // Only the lists of files are on their own.
        assert!(count(&c, "count") < 10, "{}", count(&c, "count"));

        fs::write(root.join("in/7.txt"), "changed\n").unwrap();
        fs::write(root.join("windows.txt"), "one\r\n").unwrap();
        fs::remove_file(root.join("empty")).unwrap();
        fs::write(root.join("new.txt"), "new\n").unwrap();
        assert_eq!(c.finish(&before, "", "turn").unwrap().len(), 4);
        assert_eq!(count(&c, "packs"), 1, "small saves make no packs");
        assert!(c.patch(&before, &c.save().unwrap()).unwrap().contains("-file 7\n+changed"));
        assert_eq!(c.altered(&before, &c.save().unwrap()).unwrap(), ["in/7.txt", "windows.txt"]);

        c.undo().unwrap();
        assert_eq!(fs::read_to_string(root.join("in/7.txt")).unwrap(), "file 7\n");
        assert_eq!(fs::read_to_string(root.join("windows.txt")).unwrap(), "one\r\ntwo\r\n");
        assert_eq!(fs::read_to_string(root.join("empty")).unwrap(), "");
        assert!(!root.join("new.txt").exists());
        assert_eq!(c.save().unwrap(), before);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_read_does_not_stop_the_first_save() {
        use std::os::unix::fs::PermissionsExt;
        let t = Temp::new("closed");
        let root = t.0.join("project");
        for name in ["a", "closed", "z"] {
            fs::write(root.join(name), name).unwrap();
        }
        fs::set_permissions(root.join("closed"), fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(root.join("closed")).is_ok() {
            return; // The administrator can read everything.
        }
        let c = Checkpoints::open(&root, &t.0).unwrap();
        let saved = c.save().unwrap();
        assert_eq!(c.content(&saved, "a").unwrap(), b"a");
        assert_eq!(c.content(&saved, "z").unwrap(), b"z");
    }
}
