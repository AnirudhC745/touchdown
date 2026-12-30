//! `touchdown ref` as people and scripts start it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

struct Bed(PathBuf);

impl Bed {
    fn new(name: &str) -> Bed {
        let dir = std::env::temp_dir().join(format!("td-ref-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for d in ["app", "tmp"] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        let b = Bed(dir.canonicalize().unwrap());
        fs::write(b.app().join("a.txt"), "1").unwrap();
        for args in [&["init", "-q"][..], &["add", "-A"], &["commit", "-q", "-m", "first"]] {
            let o = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@localhost"])
                .args(args)
                .current_dir(b.app())
                .status();
            assert!(o.unwrap().success());
        }
        fs::write(b.app().join("a.txt"), "2").unwrap();
        b
    }

    fn app(&self) -> PathBuf {
        self.0.join("app")
    }

    fn start(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_touchdown"));
        c.arg("ref").args(args).current_dir(self.app()).stdin(Stdio::null());
        c.env("TOUCHDOWN_HOME", self.0.join("home")).env("TMPDIR", self.0.join("tmp"));
        // A made-up home folder, where only Cargo and Rust are the real ones.
        let real = std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        for (k, folder) in [("CARGO_HOME", ".cargo"), ("RUSTUP_HOME", ".rustup")] {
            if std::env::var_os(k).is_none() {
                c.env(k, real.join(folder));
            }
        }
        c.env("HOME", &self.0);
        c
    }

    /// Lets this check run on computers without a sandbox too.
    fn allow(&self, check: &str) {
        let home = touchdown_core::Home(self.0.join("home"));
        let name = touchdown_core::trust::open_check(&self.app());
        let print = touchdown_core::trust::fingerprint_text(check);
        touchdown_core::trust::Trust(&home).set(&name, Some(&print)).unwrap();
    }

    fn left(&self) -> usize {
        fs::read_dir(self.0.join("tmp"))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("touchdown-ref-"))
            .count()
    }
}

impl Drop for Bed {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// After npx there is no `touchdown`, so its own advice has to name what works.
#[test]
fn the_advice_works_for_people_who_used_npx() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let b = Bed::new("npx");
    let check = "test $(cat a.txt) = 1 || { echo 'FAILED a.py::b'; exit 1; }";
    b.allow(check);
    // As npx starts it: its own folder comes first in the PATH.
    let (npx, bin) = (b.0.join("_npx/1/node_modules/.bin"), b.0.join("bin"));
    fs::create_dir_all(&npx).unwrap();
    fs::create_dir_all(&bin).unwrap();
    symlink(env!("CARGO_BIN_EXE_touchdown"), npx.join("touchdown")).unwrap();
    let path = |d: &[&Path]| {
        let all = d.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(":");
        format!("{all}:/usr/bin:/bin:/usr/sbin:/sbin")
    };
    let say = |path: String, args: &[&str]| {
        let o = b.start(args).env("PATH", path).output().unwrap();
        let text = [o.stdout, o.stderr].concat();
        String::from_utf8(text).unwrap().split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let long = "npx @deepvariance/touchdown";
    for (args, words) in [
        (&["-q", "--check", check][..], "can fix this: {}"),
        (&["-q"], "say how: {} check \"npm test\""),
        (&["words"], "another check: {} ref --check"),
    ] {
        let text = say(path(&[&npx]), args);
        assert!(text.contains(&words.replace("{}", long)), "{text}");
    }
    fs::copy(env!("CARGO_BIN_EXE_touchdown"), bin.join("touchdown")).unwrap();
    fs::set_permissions(bin.join("touchdown"), fs::Permissions::from_mode(0o755)).unwrap();
    let text = say(path(&[&npx, &bin]), &["-q", "--check", check]);
    assert!(text.ends_with("can fix this: touchdown"), "{text}");
}

fn wait_for(p: &Path) {
    let end = Instant::now() + Duration::from_secs(20);
    while !p.exists() {
        assert!(Instant::now() < end, "{} never came", p.display());
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn needs_no_model_and_answers_scripts() {
    let b = Bed::new("scripts");
    let check = "test $(cat a.txt) = 1 || { echo 'FAILED a.py::b'; exit 1; }";
    b.allow(check);
    let index = fs::read(b.app().join(".git/index")).unwrap();
    // As inside a git hook, where git says which index is meant.
    let o = b
        .start(&["--json", "--check", check])
        .env("GIT_INDEX_FILE", b.app().join(".git/index"))
        .output()
        .unwrap();
    assert_eq!(fs::read(b.app().join(".git/index")).unwrap(), index);
    let text = String::from_utf8(o.stdout).unwrap();
    assert_eq!(o.status.code(), Some(2), "{text}");
    assert!(text.lines().all(|l| serde_json::from_str::<serde_json::Value>(l).is_ok()), "{text}");
    let v: serde_json::Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    assert_eq!((v["type"].as_str(), v["verdict"].as_str()), (Some("result"), Some("no_good")));
    assert_eq!((&v["failed"][0], &v["passed_before"]), (&"a.py::b".into(), &true.into()));

    let o = b.start(&["-q", "--check", check]).output().unwrap();
    let text = String::from_utf8(o.stdout).unwrap();
    assert!(text.contains("NO GOOD") && text.contains("✗ a.py::b"), "{text}");
    assert!(!text.contains('\x1b') && o.stderr.is_empty(), "no colours and no animation in a pipe");
    assert_eq!(b.start(&[]).output().unwrap().status.code(), Some(4));
    assert_eq!(b.start(&["words"]).output().unwrap().status.code(), Some(1));
    assert!(b.left() == 0 && !b.app().join(".brain").exists());
}

#[test]
fn ctrl_c_leaves_nothing_behind() {
    let b = Bed::new("stop");
    // It fails at once in the project, and hangs in the copy.
    let check = format!(
        "case $PWD in *touchdown-ref-*) touch {}/tmp/there; sleep 60;; *) echo 'FAILED a.py::b'; exit 1;; esac",
        b.0.display()
    );
    b.allow(&check);
    for signal in [libc::SIGINT, libc::SIGTERM] {
        let _ = fs::remove_file(b.0.join("tmp/there"));
        let mut c =
            b.start(&["--check", &check]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        wait_for(&b.0.join("tmp/there"));
        assert_eq!(b.left(), 1);
        unsafe { libc::kill(c.id() as i32, signal) };
        assert_eq!(c.wait().unwrap().code(), Some(130));
        assert_eq!(b.left(), 0);
    }
    // One that was killed cannot clean up. The next run does.
    let _ = fs::remove_file(b.0.join("tmp/there"));
    let mut c = b.start(&["--check", &check]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    wait_for(&b.0.join("tmp/there"));
    c.kill().unwrap();
    c.wait().unwrap();
    assert_eq!(b.left(), 1);
    b.start(&["--check", "true"]).output().unwrap();
    assert_eq!(b.left(), 0);
}

#[test]
fn the_record_of_the_last_commits() {
    let b = Bed::new("last");
    let check = "test $(cat a.txt) = 1 || { echo 'FAILED a.py::b'; echo '1 failed in 0.1s'; exit 1; }; echo '1 passed in 0.1s'";
    b.allow(check);
    let git = |args: &[&str]| {
        let mut c = Command::new("git");
        c.args(["-c", "user.name=Zaphod", "-c", "user.email=z@localhost"]).args(args);
        assert!(c.current_dir(b.app()).status().unwrap().success());
    };
    fs::write(b.app().join("a.py"), "def b(): pass\n").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-qam", "second"]);
    fs::write(b.app().join("a.txt"), "1").unwrap();
    git(&["commit", "-qam", "third"]);
    let o = b.start(&["--last", "20", "--check", check]).output().unwrap();
    let text = String::from_utf8(o.stdout).unwrap();
    assert_eq!(o.status.code(), Some(2), "{text}");
    assert!(text.contains("  app, the last 3 commits\n  T x T\n"), "{text}");
    assert!(text.contains("2 touchdowns, 1 no good (1 repaired). Longest streak: 1"), "{text}");
    assert!(text.contains("✗ a.py::b") && text.contains(", 1 commit later"), "{text}");
    let o = b.start(&["--json", "--last=20", "--check", check]).output().unwrap();
    let text = String::from_utf8(o.stdout).unwrap();
    let v: serde_json::Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    assert_eq!(
        (v["verdict"].as_str(), v["commits"][1]["verdict"].as_str()),
        (Some("no_good"), Some("no_good"))
    );
    assert_eq!(v["commits"][1]["repaired_by"], v["commits"][2]["commit"]);
    assert_eq!((v["longest_streak"].as_u64(), v["repaired"].as_u64()), (Some(1), Some(1)));
    assert!(!text.contains("Zaphod") && !text.contains("author"), "{text}");
    for wrong in
        [&["--last", "0"][..], &["--last", "x"], &["--last", "999"], &["--last", "2", "--since", "HEAD"]]
    {
        let o = b.start(wrong).output().unwrap();
        assert_eq!(o.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&o.stderr).contains("--last"));
    }
    assert_eq!(b.left(), 0);
    // Stopped in the middle, it leaves no copy either.
    let slow = format!("touch {}/tmp/there; sleep 60", b.0.display());
    b.allow(&slow);
    let mut c = b
        .start(&["--last", "3", "--check", &slow])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_for(&b.0.join("tmp/there"));
    unsafe { libc::kill(c.id() as i32, libc::SIGINT) };
    assert_eq!((c.wait().unwrap().code(), b.left()), (Some(130), 0));
}
