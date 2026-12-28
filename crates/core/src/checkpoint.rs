//! Undo. Each turn is saved in a separate git store outside the project, so the project's own
//! history is never touched.

use crate::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use touchdown_models::Cancel;

const SKIP: &str = ".env\n.env.*\n.brain\nnode_modules\ntarget/\n.venv\nvenv/\n__pycache__/\ndist/\nbuild/\n.next/\n.gradle/\n*.pem\n*.key\n.DS_Store\n";

pub struct Checkpoints {
    root: PathBuf,
    store: PathBuf,
    /// Git allows one save at a time.
    saving: Mutex<()>,
    /// Names this window, because another one may be open in the same project.
    me: String,
    opened: u64,
}

/// Held while the store changes. Other windows wait. It ends by itself, also after a crash.
struct Hold<'a> {
    _here: MutexGuard<'a, ()>,
    everywhere: fs::File,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Turn {
    /// The same id as in the conversation, so both can go back together.
    #[serde(default)]
    pub id: String,
    pub before: String,
    pub after: String,
    pub title: String,
    /// The window it happened in, and when it ended, in milliseconds.
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub at: u64,
    /// Files that changed meanwhile, but in another window.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub others: BTreeSet<String>,
}

pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn claimed(file: &Path) -> BTreeSet<String> {
    let text = fs::read_to_string(file).unwrap_or_default();
    text.split('\0').filter(|p| !p.is_empty()).map(String::from).collect()
}

/// Whether the program with this number is still there. If nobody can say, it is.
fn runs(pid: &str) -> bool {
    #[cfg(unix)]
    if let Ok(p) = pid.parse::<i32>() {
        let gone = unsafe { libc::kill(p, 0) } != 0
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        return !gone;
    }
    let _ = pid;
    true
}

impl Checkpoints {
    /// `None` when git is missing.
    pub fn open(root: &Path, folder: &Path) -> Option<Checkpoints> {
        static N: AtomicU64 = AtomicU64::new(0);
        let me = format!("{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
        let (store, opened) = (folder.join("undo.git"), now());
        let c = Checkpoints { root: root.into(), store, saving: Mutex::new(()), me, opened };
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

    fn command(&self, index: Option<&Path>, args: &[&str]) -> Command {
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
        cmd
    }

    /// With its own `index`, git leaves the one for undo alone.
    fn git_on(&self, index: Option<&Path>, args: &[&str]) -> Result<Vec<u8>> {
        let o = self.command(index, args).output().map_err(|e| format!("git: {e}"))?;
        if o.status.success() {
            Ok(o.stdout)
        } else {
            Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
        }
    }

    fn text(&self, args: &[&str]) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.git(args)?).trim().to_string())
    }

    fn hold(&self, cancel: &Cancel) -> Result<Hold<'_>> {
        let here = self.saving.lock().unwrap();
        let file = fs::File::create(self.store.join("window.lock")).map_err(|e| format!("undo: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            while unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
                let e = std::io::Error::last_os_error();
                if !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted) {
                    // Some network disks have no locks. Then it is as with a single window.
                    return Ok(Hold { _here: here, everywhere: file });
                }
                cancel.sleep(Duration::from_millis(20)).map_err(|e| e.message)?;
            }
        }
        #[cfg(not(unix))]
        let _ = cancel;
        // Nobody else is at work, so this is from a git that was stopped. Git would refuse to go on.
        let _ = fs::remove_file(self.store.join("index.lock"));
        Ok(Hold { _here: here, everywhere: file })
    }

    /// Saves the project as it is now and returns its id.
    pub fn save(&self) -> Result<String> {
        self.save_unless(&Cancel::default())
    }

    /// As `save`, but gives up at once when the user stops. The next save then starts anew.
    pub fn save_unless(&self, cancel: &Cancel) -> Result<String> {
        let hold = self.hold(cancel)?;
        self.take(&hold, cancel)
    }

    /// Waits a moment for a save that was told to stop, so that no git goes on after the program.
    pub fn settle(&self) {
        let end = std::time::Instant::now() + Duration::from_secs(2);
        while self.saving.try_lock().is_err() && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn take(&self, hold: &Hold, cancel: &Cancel) -> Result<String> {
        // The first save takes in every file of the project. A "big" file goes straight into one pack,
        // and that is many times faster than one small file for each. Later saves are small, and each
        // would leave a pack of its own.
        let first = !self.store.join("index").exists();
        let packed = first && self.add(hold, &["-c", "core.bigFileThreshold=1"], cancel).is_ok();
        let added = if packed { Ok(()) } else { self.add(hold, &[], cancel) };
        if cancel.is_stopped() && added.is_err() {
            self.sweep();
            return Err("stopped".into());
        }
        added.or_else(|e| {
            // One unreadable file should not turn undo off.
            if e.contains("adding files failed") || e.contains("Permission denied") { Ok(()) } else { Err(e) }
        })?;
        self.text(&["write-tree"])
    }

    fn add(&self, hold: &Hold, how: &[&str], cancel: &Cancel) -> Result<()> {
        cancel.check().map_err(|e| e.message)?;
        let args = [how, &["add", "-A", "--ignore-errors", "."]].concat();
        let long = Duration::from_secs(24 * 3600);
        let mut cmd = self.command(None, &args);
        #[cfg(unix)]
        {
            use std::os::{fd::AsRawFd, unix::process::CommandExt};
            let fd = hold.everywhere.as_raw_fd();
            // Git keeps the lock as well. If this program ends first, others wait until git is done.
            unsafe {
                cmd.pre_exec(move || {
                    if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                        Err(std::io::Error::last_os_error())
                    } else {
                        Ok(())
                    }
                })
            };
        }
        #[cfg(not(unix))]
        let _ = hold;
        let o = crate::shell::run(cmd, None, long, cancel, &mut |_| {}).map_err(|e| format!("git: {e}"))?;
        if o.code == Some(0) { Ok(()) } else { Err(o.text.trim().to_string()) }
    }

    /// Half of a pack is of no use to anybody, and it can be as large as the project.
    fn sweep(&self) {
        let _ = fs::remove_file(self.store.join("index.lock"));
        for e in fs::read_dir(self.store.join("objects/pack")).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with("tmp_") {
                let _ = fs::remove_file(e.path());
            }
        }
    }

    fn claims(&self, who: &str) -> PathBuf {
        self.store.join(format!("window-{who}.txt"))
    }

    /// Says that this window changed the file, so that no other takes it for its own.
    pub(crate) fn claim(&self, path: &str) {
        use std::io::Write;
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(self.claims(&self.me)) {
            let _ = f.write_all(format!("{path}\0").as_bytes());
        }
    }

    /// Files that other windows changed since `then`, in work that has ended or still goes on.
    fn others(&self, turns: &[Turn], then: u64) -> BTreeSet<String> {
        let mut all = BTreeSet::new();
        for t in turns.iter().filter(|t| t.by != self.me && t.at >= then) {
            let theirs = self.changed(&t.before, &t.after).unwrap_or_default();
            all.extend(theirs.into_iter().map(|c| c.1).filter(|p| !t.others.contains(p)));
        }
        for e in fs::read_dir(&self.store).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(who) = name.strip_prefix("window-").and_then(|n| n.strip_suffix(".txt")) else {
                continue;
            };
            if who == self.me {
                continue;
            }
            if runs(who.split('-').next().unwrap_or("")) {
                all.extend(claimed(&e.path()));
            } else {
                let _ = fs::remove_file(e.path());
            }
        }
        all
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
        self.finish_since(before, id, title, u64::MAX)
    }

    /// As `finish`, for a turn that began at `then`. What another window changed since is not part of it,
    /// unless this one claimed it as well.
    pub(crate) fn finish_since(&self, before: &str, id: &str, title: &str, then: u64) -> Result<Vec<String>> {
        let hold = self.hold(&Cancel::default())?;
        let files = self.record(&hold, before, id, title, then);
        let _ = fs::remove_file(self.claims(&self.me));
        files
    }

    fn record(&self, hold: &Hold, before: &str, id: &str, title: &str, then: u64) -> Result<Vec<String>> {
        let after = self.take(hold, &Cancel::default())?;
        if after == before {
            return Ok(vec![]);
        }
        let mut turns = self.turns();
        let (others, mine) = (self.others(&turns, then), claimed(&self.claims(&self.me)));
        let changed = self.changed(before, &after)?.into_iter().map(|c| c.1);
        let (others, files): (BTreeSet<String>, BTreeSet<String>) =
            changed.partition(|p| others.contains(p) && !mine.contains(p));
        if files.is_empty() {
            return Ok(vec![]);
        }
        let (id, before, title, by) = (id.into(), before.into(), title.into(), self.me.clone());
        turns.push(Turn { id, before, after, title, by, at: now(), others });
        let extra = turns.len().saturating_sub(1000);
        self.write_turns(&turns[extra..])?;
        Ok(files.into_iter().collect())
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
        let hold = self.hold(&Cancel::default())?;
        let now = self.take(&hold, &Cancel::default())?;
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
        let hold = self.hold(&Cancel::default())?;
        let mut turns = self.turns();
        // What another window did since this one opened is not what the user sees here.
        let at = turns.iter().rposition(|t| t.by == self.me || t.at < self.opened);
        let at = at.ok_or(match turns.is_empty() {
            true => "There is nothing to undo.",
            false => "There is nothing to undo here. The last change was made in another window.",
        })?;
        let turn = turns.remove(at);
        let now = self.take(&hold, &Cancel::default())?;
        let files = self.take_back(std::slice::from_ref(&turn), &now)?;
        self.write_turns(&turns)?;
        Ok((turn.title, files))
    }

    /// Takes back all of these turns together. `undo` brings the files forward again.
    pub fn rewind(&self, ids: &[String]) -> Result<Vec<String>> {
        let hold = self.hold(&Cancel::default())?;
        let (mut back, kept): (Vec<Turn>, Vec<Turn>) =
            self.turns().into_iter().partition(|t| !t.id.is_empty() && ids.contains(&t.id));
        if back.is_empty() {
            return Ok(vec![]);
        }
        let now = self.take(&hold, &Cancel::default())?;
        let files = self.take_back(&back, &now)?;
        self.write_turns(&kept)?;
        let title = format!("going back before \"{}\"", back.remove(0).title);
        self.record(&hold, &now, "", &title, u64::MAX)?;
        Ok(files)
    }

    /// Puts files back to how they were before the first of `turns` (oldest first) that changed them.
    /// All or nothing: one file that somebody else edited in between stops everything.
    fn take_back(&self, turns: &[Turn], now: &str) -> Result<Vec<String>> {
        let mut first: BTreeMap<String, (char, String)> = BTreeMap::new();
        let mut clash = BTreeSet::new();
        for (i, t) in turns.iter().enumerate() {
            for (kind, path) in self.changed(&t.before, &t.after)? {
                if t.others.contains(&path) {
                    continue;
                }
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

    #[test]
    fn a_stopped_first_save_leaves_a_good_store() {
        let t = Temp::new("stopped");
        let root = t.0.join("project");
        for i in 0..8 {
            let f = fs::File::create(root.join(format!("{i}.bin"))).unwrap();
            f.set_len(100_000_000 + i).unwrap();
        }
        let c = Checkpoints::open(&root, &t.0).unwrap();
        let cancel = Cancel::default();
        let took = std::thread::scope(|s| {
            let job = s.spawn(|| c.save_unless(&cancel));
            while !c.store.join("index.lock").exists() {
                assert!(!job.is_finished());
                std::thread::sleep(Duration::from_millis(1));
            }
            let since = std::time::Instant::now();
            cancel.stop();
            assert!(job.join().unwrap().is_err());
            since.elapsed()
        });
        assert!(took < Duration::from_millis(500), "{took:?}");
        let left = fs::read_dir(c.store.join("objects/pack")).unwrap().count();
        assert!(left == 0 && !c.store.join("index.lock").exists());
        for i in 0..8 {
            fs::write(root.join(format!("{i}.bin")), "small").unwrap();
        }
        // Also when the computer went off, and nobody could tidy up.
        fs::write(c.store.join("index.lock"), "").unwrap();
        let before = c.save().unwrap();
        fs::write(root.join("1.bin"), "new").unwrap();
        assert_eq!(c.finish(&before, "", "turn").unwrap(), ["1.bin"]);
        c.undo().unwrap();
        assert_eq!(fs::read_to_string(root.join("1.bin")).unwrap(), "small");
    }

    #[test]
    fn two_windows_undo_only_their_own() {
        let t = Temp::new("windows");
        let root = t.0.join("project");
        let write = |f: &str, text: &str| fs::write(root.join(f), text).unwrap();
        let read = |f: &str| fs::read_to_string(root.join(f)).unwrap();
        for f in ["a", "b", "c"] {
            write(f, "old");
        }
        let one = Checkpoints::open(&root, &t.0).unwrap();
        let two = Checkpoints::open(&root, &t.0).unwrap();
        let (began, before) = (now(), one.save().unwrap());
        // The other window works meanwhile: one turn ends, the next is still going on.
        write("b", "two");
        two.claim("b");
        assert_eq!(two.finish_since(&before, "", "two", began).unwrap(), ["b"]);
        write("c", "two");
        two.claim("c");
        // This one only answered a question.
        assert!(one.finish_since(&before, "", "one", began).unwrap().is_empty());
        assert!(one.undo().unwrap_err().contains("another window"));
        write("a", "one");
        one.claim("a");
        assert_eq!(one.finish_since(&before, "", "one", began).unwrap(), ["a"]);
        assert_eq!(two.undo().unwrap(), ("two".into(), vec!["b".into()]));
        assert_eq!((read("a"), read("b"), read("c")), ("one".into(), "old".into(), "two".into()));
        assert_eq!(one.undo().unwrap(), ("one".into(), vec!["a".into()]));
        assert_eq!((read("a"), read("c")), ("old".into(), "two".into()));
        // The next day everything from before can be undone, in any window.
        let before = two.save().unwrap();
        write("c", "three");
        two.finish(&before, "", "late").unwrap();
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(Checkpoints::open(&root, &t.0).unwrap().undo().unwrap().0, "late");
        // Both changed the same file: then it belongs to both.
        let (began, before) = (now(), one.save().unwrap());
        write("b", "both");
        two.claim("b");
        one.claim("b");
        assert_eq!(one.finish_since(&before, "", "one", began).unwrap(), ["b"]);
        assert_eq!(two.finish_since(&before, "", "two", began).unwrap(), ["b"]);
        fs::remove_file(two.store.join("turns.jsonl")).unwrap();
        // A window that crashed holds nothing back.
        write("a", "one");
        fs::write(one.claims("999999999-0"), "a\0").unwrap();
        let before = one.turns();
        assert!(before.is_empty());
        let last = one.text(&["rev-parse", &two.save().unwrap()]).unwrap();
        write("a", "again");
        assert_eq!(one.finish_since(&last, "", "one", began).unwrap(), ["a"]);
        assert!(!one.claims("999999999-0").exists());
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
