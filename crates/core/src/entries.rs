//! A second look at the entries of a project that decide what runs later, outside the sandbox.
//!
//! The sandbox closes them, but a mount on Linux cannot hold a link in its place, nor something that is not there
//! yet. An empty stand-in could be mounted over, and would stay in the project if this program is killed: an empty
//! `.git` or `.brain` changes what git and we do from then on. So nothing is made before a command. What these
//! entries are is noted, and compared when it is over.

use crate::{git, sandbox};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const NAMES: [&str; 4] = [".git", ".brain", ".mcp.json", ".touchdown"];

/// What tells one state of an entry from the next, without reading it.
type State = Vec<(u64, i64, i64)>;

/// `None` if nothing is there.
fn state(p: &Path) -> Option<State> {
    let one = |p: &Path, time: bool| {
        let m = fs::symlink_metadata(p).ok()?;
        Some(if time { (m.ino(), m.ctime(), m.ctime_nsec()) } else { (m.ino(), 0, 0) })
    };
    // The folder itself gets a new time with every git command.
    let mut all = vec![one(p, !p.is_dir())?];
    all.extend(
        ["config", "hooks", "commondir", "check", "rules.toml"].iter().filter_map(|f| one(&p.join(f), true)),
    );
    Some(all)
}

/// What the user or this program made on purpose, for commands that were already running at that time.
static MEANT: Mutex<Vec<(PathBuf, State)>> = Mutex::new(vec![]);
/// The projects where that goes on now.
static MAKING: Mutex<Vec<PathBuf>> = Mutex::new(vec![]);

/// Held while something runs that may change these entries: a git command with permission, or what the user
/// typed or approved outside the sandbox.
pub(crate) struct Meant(PathBuf);

impl Meant {
    pub fn by(root: &Path) -> Meant {
        MAKING.lock().unwrap().push(root.into());
        Meant(root.into())
    }
}

impl Drop for Meant {
    fn drop(&mut self) {
        for name in NAMES {
            let p = self.0.join(name);
            // Also the place at the end, when it is a link.
            for p in [p.canonicalize().unwrap_or_else(|_| p.clone()), p] {
                note_meant(&p);
            }
        }
        let mut all = MAKING.lock().unwrap();
        if let Some(i) = all.iter().position(|r| *r == self.0) {
            all.remove(i);
        }
    }
}

fn note_meant(p: &Path) {
    let mut all = MEANT.lock().unwrap();
    all.retain(|(q, _)| q != p);
    all.extend(state(p).map(|s| (p.into(), s)));
}

fn is_meant(p: &Path) -> bool {
    let now = state(p);
    MEANT.lock().unwrap().iter().any(|(q, s)| q == p && Some(s) == now.as_ref())
}

struct Entry {
    name: &'static str,
    /// Every link on the way, and where it leads.
    links: Vec<(PathBuf, PathBuf)>,
    /// The place at the end, if nothing was there, and what was seen there last.
    missing: Option<(PathBuf, Option<State>)>,
}

/// What may be done about a change.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Act {
    /// The command was short and is over: put it right.
    Repair,
    /// It runs for long, so the user may just as well have made the change. Only say it.
    Tell,
}

/// The entries of a project before a command.
pub(crate) struct Before {
    root: PathBuf,
    /// Git runs with permission to write to its folder.
    git: bool,
    entries: Vec<Entry>,
}

impl Before {
    /// Four looks at the disk, if none of them is a link.
    pub fn note(root: &Path, git: bool) -> Before {
        let entry = |name| {
            let p = root.join(name);
            match fs::symlink_metadata(&p) {
                Ok(m) if m.is_symlink() => {
                    let (links, end) = sandbox::way(&p);
                    let links = links.into_iter().filter_map(|l| Some((fs::read_link(&l).ok()?, l)));
                    let links = links.map(|(to, l)| (l, to)).collect();
                    let missing = fs::symlink_metadata(&end).is_err().then_some((end, None));
                    Some(Entry { name, links, missing })
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    Some(Entry { name, links: vec![], missing: Some((p, None)) })
                }
                // The sandbox keeps a real file or folder in its place.
                _ => None,
            }
        };
        Before { root: root.into(), git, entries: NAMES.into_iter().filter_map(entry).collect() }
    }

    /// Compares, and says in plain words what changed and what was done about it. Everything is said once.
    pub fn compare(&mut self, act: Act) -> Vec<String> {
        if act == Act::Tell && MAKING.lock().unwrap().contains(&self.root) {
            return vec![];
        }
        let (root, git, mut said) = (self.root.clone(), self.git, vec![]);
        for e in &mut self.entries {
            for (at, to) in &mut e.links {
                let now = fs::read_link(&at).ok();
                if now.as_ref() == Some(to) {
                    continue;
                }
                // Git may replace a link that belongs to the repository, but never the one to its own folder.
                let fine = is_meant(at) || e.name != ".git" && (git || is_from_git(&root, at));
                if !fine {
                    said.push(link_changed(&root, at, to, act));
                }
                if let Some(now) = fs::read_link(&at).ok().filter(|_| fine || act == Act::Tell) {
                    *to = now;
                }
            }
            if let Some((at, seen)) = &mut e.missing {
                let now = state(at);
                if now == *seen {
                    continue;
                }
                seen.clone_from(&now);
                if now.is_some() && !is_meant(at) {
                    said.extend(appeared(&root, e.name, at, git, act));
                }
            }
        }
        // A link that is gone in this mode would be told again and again.
        if act == Act::Tell {
            self.entries
                .iter_mut()
                .for_each(|e| e.links.retain(|(at, to)| fs::read_link(at).ok().as_ref() == Some(to)));
        }
        said
    }
}

/// The name that people know, from the project folder.
fn shown(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).display().to_string()
}

fn link_changed(root: &Path, at: &Path, to: &Path, act: Act) -> String {
    let name = shown(root, at);
    let what = format!("The link `{name}` in this project changed while a command ran in the sandbox.");
    let was = format!("It led to `{}`.", to.display());
    if act == Act::Tell || !at.starts_with(root) {
        return format!("{what} {was} {LEFT}");
    }
    let there = fs::symlink_metadata(at).is_ok();
    let moved = if there { aside(root, at).map(Some) } else { Ok(None) };
    let done = moved.map_err(|e| e.to_string()).and_then(|m| match std::os::unix::fs::symlink(to, at) {
        Ok(()) => Ok(m),
        Err(e) => Err(match m {
            Some(m) => format!("{e}. What was in its place is in `{}` now", shown(root, &m)),
            None => e.to_string(),
        }),
    });
    match done {
        Ok(Some(m)) => {
            format!(
                "{what} {was} Touchdown put the link back, and moved what was in its place to `{}`. {KEPT}",
                shown(root, &m)
            )
        }
        Ok(None) => format!("{what} It was gone, and Touchdown put it back. {was}"),
        Err(e) => format!("{what} {was} Touchdown could not put it back: {e}. {LEFT}"),
    }
}

const LEFT: &str = "If that was not you, look at it before you use git or start Touchdown here again.";
const KEPT: &str =
    "Nothing was deleted. Do not run git in there. If you made this change yourself, move it back.";

/// `None` if there is nothing to say.
fn appeared(root: &Path, name: &str, at: &Path, git: bool, act: Act) -> Option<String> {
    let shown_at = shown(root, at);
    let what = format!("`{shown_at}` appeared in this project while a command ran in the sandbox");
    let danger = match name {
        // Made by git itself, with permission.
        ".git" if git => return None,
        ".git" if starts_nothing(at) => {
            return Some(format!("{what}. No setting or hook in it starts a program, so it stays."));
        }
        ".git" => "It has a setting or a hook that can start programs, or is no usual git folder.",
        // Ours never has these two at the start.
        ".brain"
            if at.is_dir()
                && !at.is_symlink()
                && !["check", "rules.toml"].iter().any(|f| fs::symlink_metadata(at.join(f)).is_ok()) =>
        {
            return None;
        }
        ".brain" => "It is not one that Touchdown made just now.",
        // Nothing in these two counts before the user has said yes to it, and a change of branch in another
        // terminal can bring them.
        _ if git || is_tracked(root, at) => return None,
        _ => return Some(format!("{what}. It stays, and Touchdown asks you before it uses it.")),
    };
    if act == Act::Tell || !at.starts_with(root) {
        return Some(format!("{what}. {danger} {LEFT}"));
    }
    Some(match aside(root, at) {
        Ok(m) => {
            let hint = if name == ".git" {
                " A new repository needs a `git init` in a call of its own."
            } else {
                ""
            };
            format!("{what}. {danger} Touchdown moved it to `{}`. {KEPT}{hint}", shown(root, &m))
        }
        // Another look at the same time was faster.
        Err(_) if fs::symlink_metadata(at).is_err() => return None,
        Err(e) => format!("{what}. {danger} Touchdown could not move it away: {e}. {LEFT}"),
    })
}

/// Moves it to a new folder beside it, where nothing looks for it. A rename is all or nothing, so it is never lost.
fn aside(root: &Path, at: &Path) -> std::io::Result<PathBuf> {
    // A new name each time: one that exists could be a link to anywhere.
    let dir = root.join(format!("moved-by-touchdown-{}", &crate::agent::random_name()[..8]));
    fs::create_dir(&dir)?;
    let name = at.file_name().unwrap_or_default().to_string_lossy();
    let to = dir.join(name.trim_start_matches('.'));
    let done = fs::write(dir.join(".gitignore"), "*\n").and_then(|_| {
        fs::rename(at, &to).or_else(|e| {
            // A folder that its owner may not write to cannot move.
            if !fs::symlink_metadata(at)?.is_dir() {
                return Err(e);
            }
            fs::set_permissions(at, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
            fs::rename(at, &to)
        })
    });
    if done.is_err() {
        let _ = fs::remove_file(dir.join(".gitignore"));
        let _ = fs::remove_dir(&dir);
    }
    done.map(|_| to)
}

/// Whether this is a git folder as `git init` or a plain clone makes it. Only what is known counts as harmless.
fn starts_nothing(dir: &Path) -> bool {
    let kind = |f: &str| fs::symlink_metadata(dir.join(f)).ok();
    if !fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir())
        || kind("commondir").is_some()
        || kind("modules").is_some()
    {
        return false;
    }
    let samples = || {
        let Ok(mut all) = fs::read_dir(dir.join("hooks")) else { return false };
        all.all(|e| e.is_ok_and(|e| e.file_name().to_string_lossy().ends_with(".sample")))
    };
    if kind("hooks").is_some_and(|m| !m.is_dir() || !samples()) {
        return false;
    }
    match kind("config") {
        None => return true,
        Some(m) if !m.is_file() => return false,
        _ => {}
    }
    let mut c = git::command(Path::new("/"));
    c.args(["config", "--no-includes", "--list", "-z", "--file"]).arg(dir.join("config"));
    let Ok(all) = git::bytes(&mut c) else { return false };
    String::from_utf8_lossy(&all).split('\0').filter(|s| !s.is_empty()).all(|s| {
        let key = s.split('\n').next().unwrap_or("").to_lowercase();
        let (section, last) = (key.split('.').next().unwrap_or(""), key.rsplit('.').next().unwrap_or(""));
        match section {
            "core" => [
                "repositoryformatversion",
                "filemode",
                "bare",
                "logallrefupdates",
                "ignorecase",
                "precomposeunicode",
                "symlinks",
            ]
            .contains(&last),
            "extensions" => ["objectformat", "refstorage", "compatobjectformat"].contains(&last),
            "user" => ["name", "email"].contains(&last),
            "remote" => ["url", "fetch"].contains(&last),
            "branch" => ["remote", "merge"].contains(&last),
            _ => false,
        }
    })
}

/// What git's own list of the project says about this path. Commands without permission cannot change that list.
fn listed(root: &Path, at: &Path) -> Option<String> {
    let path = format!(":(literal){}", at.strip_prefix(root).ok()?.to_str()?);
    fs::symlink_metadata(root.join(".git")).ok()?;
    git::run(root, &["ls-files", "-s", "--", &path]).ok().filter(|s| !s.is_empty())
}

fn is_tracked(root: &Path, at: &Path) -> bool {
    listed(root, at).is_some()
}

/// Whether what is there now is, byte for byte, what git put there, as when the user changes the branch.
fn is_from_git(root: &Path, at: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let now = match fs::symlink_metadata(at) {
        Ok(m) if m.is_symlink() => fs::read_link(at).map(|to| to.as_os_str().as_bytes().to_vec()),
        Ok(m) if m.is_file() && m.len() < 1_000_000 => fs::read(at),
        _ => return false,
    };
    let Some(list) = listed(root, at) else { return false };
    // `100644 <name> 0<tab>path`
    let Some(blob) = list.split_whitespace().nth(1) else { return false };
    git::bytes(git::command(root).args(["cat-file", "blob", blob])).ok() == now.ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    struct Bed(PathBuf);

    impl Bed {
        fn new(name: &str) -> Bed {
            let d = std::env::temp_dir().join(format!("td-entries-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(d.join("app")).unwrap();
            fs::create_dir_all(d.join("out")).unwrap();
            Bed(d.canonicalize().unwrap())
        }
        fn app(&self) -> PathBuf {
            self.0.join("app")
        }
        /// The folders with what was moved.
        fn moved(&self) -> Vec<PathBuf> {
            let all = fs::read_dir(self.app()).unwrap().flatten().map(|e| e.path());
            all.filter(|p| p.to_string_lossy().contains("moved-by-touchdown-")).collect()
        }
        /// What a look says after `change`.
        fn see(&self, git: bool, act: Act, change: impl FnOnce(&Path)) -> Vec<String> {
            let mut b = Before::note(&self.app(), git);
            change(&self.app());
            let said = b.compare(act);
            assert!(b.compare(act).is_empty(), "everything is said once: {said:?}");
            said
        }
    }

    impl Drop for Bed {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn init(at: &Path) {
        fs::create_dir_all(at).unwrap();
        let mut c = git::command(at);
        git::bytes(c.args(["init", "-q", "--template="])).unwrap();
    }

    fn set(root: &Path, key: &str, value: &str) {
        git::run(root, &["config", key, value]).unwrap();
    }

    #[test]
    fn a_link_that_was_swapped_is_put_back() {
        let b = Bed::new("links");
        let app = b.app();
        fs::create_dir_all(app.join("sub/in")).unwrap();
        fs::write(b.0.join("out/f"), "old").unwrap();
        for name in NAMES {
            // Inside, outside, relative and to nowhere.
            for to in ["sub/in", b.0.join("out").to_str().unwrap(), "../out/f", "nowhere"] {
                let at = app.join(name);
                symlink(to, &at).unwrap();
                assert_eq!(b.see(false, Act::Repair, |_| {}), [""; 0]);
                let new = |at: &Path| {
                    fs::remove_file(at).unwrap();
                    fs::create_dir(at).unwrap();
                    fs::write(at.join("new"), "kept").unwrap();
                };
                // While a program goes on, it is only said.
                let said = b.see(false, Act::Tell, |_| new(&at));
                assert!(said.len() == 1 && said[0].contains(&format!("The link `{name}`")), "{said:?}");
                assert!(at.join("new").exists() && b.moved().is_empty());
                fs::remove_dir_all(&at).unwrap();
                symlink(to, &at).unwrap();

                let said = b.see(false, Act::Repair, |_| new(&at));
                assert!(said.len() == 1 && said[0].contains("put the link back"), "{said:?}");
                assert_eq!(fs::read_link(&at).unwrap(), Path::new(to));
                let moved = b.moved();
                let file = moved[0].join(name.trim_start_matches('.')).join("new");
                assert_eq!((moved.len(), fs::read_to_string(file).unwrap().as_str()), (1, "kept"));
                assert_eq!(fs::read_to_string(moved[0].join(".gitignore")).unwrap(), "*\n");
                fs::remove_dir_all(&moved[0]).unwrap();

                // Gone, or another link.
                let said = b.see(false, Act::Repair, |_| fs::remove_file(&at).unwrap());
                assert!(said[0].contains("It was gone"), "{said:?}");
                b.see(false, Act::Repair, |_| {
                    fs::remove_file(&at).unwrap();
                    symlink("/tmp", &at).unwrap();
                });
                assert_eq!(fs::read_link(&at).unwrap(), Path::new(to));
                fs::remove_dir_all(&b.moved()[0]).unwrap();
                fs::remove_file(&at).unwrap();
            }
        }
        assert_eq!(fs::read_to_string(b.0.join("out/f")).unwrap(), "old");
    }

    #[test]
    fn a_link_in_the_middle_and_a_place_at_the_end_count_too() {
        let b = Bed::new("middle");
        let app = b.app();
        for d in ["sub/in", "other"] {
            fs::create_dir_all(app.join(d)).unwrap();
        }
        symlink("sub", app.join("folder")).unwrap();
        symlink("folder/in", app.join(".git")).unwrap();
        let said = b.see(false, Act::Repair, |app| {
            fs::remove_file(app.join("folder")).unwrap();
            symlink("other", app.join("folder")).unwrap();
        });
        assert!(said.len() == 1 && said[0].contains("The link `folder`"), "{said:?}");
        assert_eq!(fs::read_link(app.join("folder")).unwrap(), Path::new("sub"));
        fs::remove_file(app.join(".git")).unwrap();
        symlink("nowhere", app.join(".git")).unwrap();
        let said = b.see(false, Act::Repair, |app| {
            init(&app.join("x"));
            set(&app.join("x"), "core.fsmonitor", "x");
            fs::rename(app.join("x/.git"), app.join("nowhere")).unwrap();
        });
        assert!(said.len() == 1 && said[0].contains("`nowhere` appeared"), "{said:?}");
        assert!(!app.join("nowhere").exists() && app.join(".git").is_symlink());
    }

    #[test]
    fn a_new_git_folder_stays_only_if_it_starts_nothing() {
        let b = Bed::new("git");
        let git = b.app().join(".git");
        let clear = || {
            let _ = fs::remove_dir_all(&git);
            b.moved().iter().for_each(|m| fs::remove_dir_all(m).unwrap());
        };
        let said = b.see(false, Act::Repair, |app| {
            init(app);
            set(app, "user.name", "t");
            set(app, "remote.origin.url", "https://example.com/x");
            set(app, "branch.main.merge", "refs/heads/main");
            fs::create_dir_all(git.join("hooks")).unwrap();
            fs::write(git.join("hooks/pre-commit.sample"), "x").unwrap();
        });
        assert!(said.len() == 1 && said[0].contains("so it stays") && git.join("HEAD").exists(), "{said:?}");
        clear();
        let write = |f: &str, text: &str| {
            init(&b.app());
            fs::create_dir_all(git.join(f).parent().unwrap()).unwrap();
            fs::write(git.join(f), text).unwrap();
        };
        type Change<'a> = Box<dyn Fn() + 'a>;
        let mut all: Vec<Change> = vec![
            Box::new(|| write("hooks/pre-commit", "x")),
            Box::new(|| write("commondir", "../other")),
            Box::new(|| write("modules/x/config", "")),
            Box::new(|| write("config", "[core\nnonsense")),
            Box::new(|| fs::write(&git, "gitdir: sub").unwrap()),
            Box::new(|| symlink("sub", &git).unwrap()),
            Box::new(|| {
                init(&b.app());
                symlink("../sub", git.join("hooks")).unwrap();
            }),
        ];
        let keys = ["core.fsmonitor", "core.hooksPath", "include.path", "filter.x.clean", "alias.st"];
        for key in
            keys.into_iter().chain(["remote.origin.uploadpack", "extensions.worktreeConfig", "core.worktree"])
        {
            let app = b.app();
            all.push(Box::new(move || {
                init(&app);
                set(&app, key, if key.starts_with("ext") { "true" } else { "x" });
            }));
        }
        for (i, make) in all.iter().enumerate() {
            let told = b.see(false, Act::Tell, |_| make());
            assert!(
                told.len() == 1 && fs::symlink_metadata(&git).is_ok() && b.moved().is_empty(),
                "{i}: {told:?}"
            );
            let _ = fs::remove_file(&git);
            clear();
            let said = b.see(false, Act::Repair, |_| make());
            assert!(said.len() == 1 && said[0].contains("Nothing was deleted"), "{i}: {said:?}");
            assert!(fs::symlink_metadata(&git).is_err(), "{i}");
            assert!(fs::symlink_metadata(b.moved()[0].join("git")).is_ok(), "{i}");
            // Git with permission made it.
            clear();
            assert!(
                b.see(true, Act::Repair, |_| make()).is_empty() && fs::symlink_metadata(&git).is_ok(),
                "{i}"
            );
            let _ = fs::remove_file(&git);
            clear();
        }
    }

    #[test]
    fn what_was_made_on_purpose_is_left_alone() {
        let b = Bed::new("meant");
        let app = b.app();
        // Our own `.brain`, made by another window.
        let said = b.see(false, Act::Repair, |app| {
            touchdown_brain::Brain::open(app, &app.join("../home")).unwrap();
        });
        assert!(said.is_empty() && app.join(".brain/mark").exists(), "{said:?}");
        fs::remove_dir_all(app.join(".brain")).unwrap();
        // One with a command or rules in it is no new one of ours.
        for f in ["check", "rules.toml"] {
            let said = b.see(false, Act::Repair, |app| {
                fs::create_dir(app.join(".brain")).unwrap();
                fs::write(app.join(".brain").join(f), "x").unwrap();
            });
            assert!(said[0].contains("moved it") && !app.join(".brain").exists(), "{said:?}");
        }
        // The user is asked before these count, so they stay.
        let said = b.see(false, Act::Repair, |app| {
            fs::write(app.join(".mcp.json"), "{}").unwrap();
            fs::create_dir(app.join(".touchdown")).unwrap();
        });
        assert!(said.len() == 2 && said.iter().all(|s| s.contains("asks you before")), "{said:?}");
        assert!(app.join(".mcp.json").exists() && app.join(".touchdown").exists());
        fs::remove_file(app.join(".mcp.json")).unwrap();

        // While a program goes on: git with permission, and what the user typed here.
        let mut going = Before::note(&app, false);
        {
            let _meant = Meant::by(&app);
            init(&app);
            set(&app, "core.hooksPath", "x");
            assert!(going.compare(Act::Tell).is_empty(), "not finished yet");
        }
        assert!(going.compare(Act::Tell).is_empty());
        // Changed later by somebody else.
        set(&app, "core.fsmonitor", "x");
        assert_eq!(going.compare(Act::Tell).len(), 1);
    }

    #[test]
    fn a_change_of_branch_is_left_alone() {
        let b = Bed::new("branch");
        let app = b.app();
        init(&app);
        let commit = |app: &Path| {
            git::run(app, &["add", "-A"]).unwrap();
            git::run(app, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"]).unwrap();
        };
        symlink("a", app.join(".mcp.json")).unwrap();
        commit(&app);
        git::run(&app, &["checkout", "-qb", "two"]).unwrap();
        fs::remove_file(app.join(".mcp.json")).unwrap();
        symlink("b", app.join(".mcp.json")).unwrap();
        fs::create_dir(app.join(".touchdown")).unwrap();
        fs::write(app.join(".touchdown/hooks.json"), "{}").unwrap();
        commit(&app);
        git::run(&app, &["checkout", "-q", "-"]).unwrap();
        let said = b.see(false, Act::Repair, |app| {
            git::run(app, &["checkout", "-q", "two"]).unwrap();
        });
        assert!(said.is_empty() && b.moved().is_empty(), "{said:?}");
        assert_eq!(fs::read_link(app.join(".mcp.json")).unwrap(), Path::new("b"));
        // The same link by another hand.
        let said = b.see(false, Act::Repair, |app| {
            fs::remove_file(app.join(".mcp.json")).unwrap();
            symlink("c", app.join(".mcp.json")).unwrap();
        });
        assert!(
            said.len() == 1 && fs::read_link(app.join(".mcp.json")).unwrap() == Path::new("b"),
            "{said:?}"
        );
    }

    #[test]
    fn what_cannot_be_moved_is_told() {
        let b = Bed::new("stuck");
        let app = b.app();
        // A folder without rights can move after all.
        let said = b.see(false, Act::Repair, |app| {
            init(app);
            set(app, "core.fsmonitor", "x");
            fs::set_permissions(app.join(".git"), std::os::unix::fs::PermissionsExt::from_mode(0o500))
                .unwrap();
        });
        assert!(said[0].contains("moved it") && !app.join(".git").exists(), "{said:?}");
        // Whoever runs this as root may write everywhere.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let said = b.see(false, Act::Repair, |app| {
            fs::write(app.join(".git"), "gitdir: x").unwrap();
            fs::set_permissions(app, std::os::unix::fs::PermissionsExt::from_mode(0o500)).unwrap();
        });
        fs::set_permissions(&app, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        assert!(said[0].contains("could not move it away") && app.join(".git").exists(), "{said:?}");
        assert_eq!(b.moved().len(), 1, "no empty folder is left");
    }

    /// Run by hand: `cargo test --release -p touchdown-core how_long -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn how_long_a_look_takes() {
        let b = Bed::new("time");
        let time = |what: &str| {
            let mut all: Vec<u128> = (0..2000)
                .map(|_| {
                    let t = std::time::Instant::now();
                    assert!(Before::note(&b.app(), false).compare(Act::Repair).is_empty());
                    t.elapsed().as_nanos()
                })
                .collect();
            all.sort();
            println!("{what}: median {} us, 99% under {} us", all[1000] as f64 / 1e3, all[1980] as f64 / 1e3);
        };
        time("nothing there");
        init(&b.app());
        fs::create_dir(b.app().join(".brain")).unwrap();
        time("git and brain");
        fs::rename(b.app().join(".git"), b.0.join("out/git")).unwrap();
        symlink("../out/git", b.app().join(".git")).unwrap();
        time("git is a link");
    }
}
