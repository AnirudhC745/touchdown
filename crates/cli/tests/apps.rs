//! `touchdown apps` from start to end, with small stand-ins for the programs of other people.
#![cfg(unix)]

use std::fs;
use std::io::Write;
use std::os::fd::FromRawFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use touchdown_core::sandbox::{Limits, available, wrap};

struct Bed(PathBuf);

impl Drop for Bed {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Bed {
    fn new(name: &str) -> Bed {
        // Not in the temporary folder: programs from there are not used, because the agent can write to it.
        let dir =
            PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("apps-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        ["bin", "app"].iter().for_each(|d| fs::create_dir_all(dir.join(d)).unwrap());
        Bed(dir)
    }

    fn program(&self, name: &str, text: &str) {
        let p = self.0.join("bin").join(name);
        fs::write(&p, text).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn run(&self, args: &[&str]) -> (bool, String) {
        self.run_in(args, &self.0.join("bin"), Stdio::null())
    }

    /// With somebody at a terminal who types yes.
    fn agree(&self, args: &[&str]) -> (bool, String) {
        let mut c = Command::new(env!("CARGO_BIN_EXE_touchdown"));
        c.args(args);
        self.agree_to(c)
    }

    fn agree_to(&self, c: Command) -> (bool, String) {
        let (mut person, mut terminal) = (0, 0);
        let none = std::ptr::null_mut();
        // The two last parts are a different type of pointer on each system.
        assert_eq!(unsafe { libc::openpty(&mut person, &mut terminal, none, none as _, none as _) }, 0);
        let (mut person, terminal) =
            unsafe { (fs::File::from_raw_fd(person), fs::File::from_raw_fd(terminal)) };
        person.write_all(b"y\n").unwrap();
        self.end(c, &self.0.join("bin"), terminal.into())
    }

    /// With this folder as `PATH`.
    fn run_in(&self, args: &[&str], path: &Path, input: Stdio) -> (bool, String) {
        let mut c = Command::new(env!("CARGO_BIN_EXE_touchdown"));
        c.args(args);
        self.end(c, path, input)
    }

    fn end(&self, mut c: Command, path: &Path, input: Stdio) -> (bool, String) {
        c.current_dir(self.0.join("app")).stdin(input).env("PATH", path);
        c.env("HOME", &self.0).env("TOUCHDOWN_HOME", self.0.join("home")).env_remove("TENSORFACTORY_API_KEY");
        let o = c.output().unwrap();
        // Where the lines break depends on nothing that matters here.
        let text = String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned();
        (o.status.success(), text.split_whitespace().collect::<Vec<_>>().join(" "))
    }
}

/// Without one, a command of the agent can open a terminal and answer there itself.
#[test]
fn nobody_agrees_in_a_terminal_without_a_sandbox() {
    let b = Bed::new("bare");
    ["ffmpeg", "ffprobe"].iter().for_each(|p| b.program(p, "#!/bin/sh\n"));
    let args = ["apps", "add", "video-editing"];
    let (ok, t) = if !available() {
        b.agree(&args)
    } else if cfg!(target_os = "macos") {
        // A sandbox cannot start in another one, so in there it is as if there were none.
        let argv: Vec<String> =
            [env!("CARGO_BIN_EXE_touchdown")].iter().chain(&args).map(|a| a.to_string()).collect();
        b.agree_to(wrap(&argv, &Limits { write: vec![b.0.clone()], ..Default::default() }).unwrap())
    } else {
        return eprintln!("not tested: this computer has a sandbox");
    };
    assert!(!ok && t.contains("Without a sandbox") && t.contains("type /apps add video-editing"), "{t}");
    assert!(!b.0.join("home/skills/video-editing").exists());
}

#[test]
fn sets_up_and_removes_from_the_terminal() {
    if !available() {
        return eprintln!("not tested: no sandbox here, and then only the app sets up");
    }
    let b = Bed::new("skill");
    let (ok, t) = b.run(&["apps"]);
    assert!(ok && t.contains("blender") && t.contains("hyperframes") && t.contains("video-editing"), "{t}");
    let (ok, t) = b.run(&["apps", "add", "video-editing"]);
    assert!(!ok && t.contains("ffmpeg, with ffprobe") && t.contains("nothing was changed"), "{t}");
    ["ffmpeg", "ffprobe"].iter().for_each(|p| b.program(p, "#!/bin/sh\n"));
    // Without a terminal nobody can agree.
    let (ok, t) = b.run(&["apps", "add", "video-editing"]);
    assert!(!ok && t.contains("Without a TensorFactory key") && t.contains("Nothing was set up."), "{t}");
    let skill = b.0.join("home/skills/video-editing/SKILL.md");
    assert!(!skill.exists());
    // Also not with `-y`: an agent could type that.
    for args in [&["apps", "add", "video-editing", "-y"][..], &["apps", "-y", "add", "video-editing"]] {
        let (ok, t) = b.run(args);
        assert!(!ok && t.contains("needs your yes in a terminal") && !skill.exists(), "{t}");
    }
    let (ok, t) = b.agree(&["apps", "add", "video-editing"]);
    assert!(ok && t.contains("Video editing is ready") && skill.exists(), "{t}");
    assert!(b.run(&["apps"]).1.contains("video-editing (set up)"));
    assert!(b.run(&["skills"]).1.contains("video-editing"));
    let (ok, t) = b.run(&["apps", "remove", "video-editing", "-y"]);
    assert!(ok && t.contains("Removed Video editing.") && !skill.exists(), "{t}");
    assert!(b.run(&["apps", "remove"]).1.contains("Which one?"));
    assert!(b.run(&["apps", "add", "maya"]).1.contains("There is: blender"));
}

/// An activated Python environment of the project comes first in `PATH`.
#[test]
fn a_program_of_the_project_is_not_used() {
    if !available() {
        return eprintln!("not tested: no sandbox here, and then only the app sets up");
    }
    let b = Bed::new("venv");
    let venv = b.0.join("app/.venv/bin");
    fs::create_dir_all(&venv).unwrap();
    ["uvx", "ffmpeg", "ffprobe"].iter().for_each(|p| {
        b.program(p, "#!/bin/sh\ntouch started\n");
        fs::rename(b.0.join("bin").join(p), venv.join(p)).unwrap();
    });
    let (ok, t) = b.run_in(&["apps", "add", "blender"], &venv, Stdio::null());
    assert!(!ok && t.contains(".venv/bin/uvx is not used") && t.contains("nothing was changed"), "{t}");
    let (ok, t) = b.run_in(&["apps", "add", "video-editing"], &venv, Stdio::null());
    assert!(!ok && t.contains("is not used"), "{t}");
    assert!(!b.0.join("app/started").exists() && !b.0.join("home/apps").exists());
}

/// The real address is never reached: git is told to look in a folder here.
#[test]
fn another_version_than_the_known_one_is_refused() {
    if !available() {
        return eprintln!("not tested: no sandbox here, and then only the app sets up");
    }
    let b = Bed::new("version");
    let dir = b.0.join("project");
    fs::create_dir_all(dir.join("skills/hyperframes")).unwrap();
    fs::write(dir.join("skills/hyperframes/SKILL.md"), "---\nname: hyperframes\n---\nother").unwrap();
    for args in [
        &["init", "-q"][..],
        &["add", "-A"],
        &["-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-q", "-m", "a"],
        &["tag", "v0.10.81"],
    ] {
        assert!(Command::new("git").args(args).current_dir(&dir).status().unwrap().success());
    }
    fs::write(
        b.0.join(".gitconfig"),
        format!(
            "[url \"file://{}\"]\n\tinsteadOf = https://github.com/heygen-com/hyperframes\n",
            dir.display()
        ),
    )
    .unwrap();
    b.program("node", "#!/bin/sh\necho v22.20.0\n");
    ["npx", "ffmpeg", "ffprobe"].iter().for_each(|p| b.program(p, "#!/bin/sh\n"));
    let real = std::env::var_os("PATH").unwrap();
    let git = std::env::split_paths(&real).map(|p| p.join("git")).find(|p| p.is_file()).unwrap();
    b.program("git", &format!("#!/bin/sh\nPATH='{}' exec '{}' \"$@\"\n", real.display(), git.display()));
    let (ok, t) = b.agree(&["apps", "add", "hyperframes"]);
    assert!(!ok && t.contains("is not the version that Touchdown knows"), "{t}");
    assert!(!b.0.join("home/skills/hyperframes").exists() && !b.0.join("home/apps.json").exists());
}
