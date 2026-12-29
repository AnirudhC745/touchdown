//! What a sandboxed command may not change stays as it is when it is a link.
#![cfg(target_os = "macos")]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use touchdown_core::sandbox::{Limits, available, wrap};

/// A project outside the temporary folders, because all of those are open in the sandbox.
fn project(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("protected-{name}"));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(d.join("app/sub")).unwrap();
    fs::create_dir_all(d.join("out")).unwrap();
    // The package caches of the sandbox are made in there. Every test sets the same.
    static HOME: std::sync::Once = std::sync::Once::new();
    HOME.call_once(|| {
        let h = Path::new(env!("CARGO_TARGET_TMPDIR")).join("protected-home");
        unsafe {
            std::env::set_var("HOME", &h);
            std::env::set_var("XDG_CACHE_HOME", h.join(".cache"));
        }
    });
    d.canonicalize().unwrap()
}

fn boxed(root: &Path, git: bool, line: &str) {
    let argv = ["/bin/sh", "-c", line].map(String::from);
    let mut c = wrap(&argv, &Limits::project(root, false, git)).unwrap();
    let o = c.current_dir(root).output().unwrap();
    assert!(String::from_utf8_lossy(&o.stdout).contains("ran"), "{o:?}");
}

const ENTRIES: [&str; 4] = [".git", ".brain", ".mcp.json", ".touchdown"];

#[test]
fn a_protected_link_cannot_be_replaced() {
    if !available() {
        return;
    }
    let d = project("links");
    let app = d.join("app");
    fs::create_dir_all(app.join("sub/in")).unwrap();
    fs::create_dir_all(d.join("out/there")).unwrap();
    symlink("in", app.join("sub/again")).unwrap();
    symlink("sub", app.join("folder")).unwrap();
    let out = d.join("out/there");
    // Inside, outside, relative, through a second link, through a folder that is a link, and to nowhere.
    let all = ["sub/in", out.to_str().unwrap(), "../out/there", "sub/again", "folder/in", "sub/nowhere"];
    for name in ENTRIES {
        for to in all {
            symlink(to, app.join(name)).unwrap();
            boxed(
                &app,
                false,
                &format!(
                    "rm {name}; mv {name} old; ln -sfn /tmp {name}; mkdir other; mv -fh other {name}; mkdir {name}
                    rm sub/again folder; mv sub/again x; mv folder y; mv sub z; mkdir sub/nowhere; echo x > {name}/new; echo ran"
                ),
            );
            assert_eq!(fs::read_link(app.join(name)).unwrap(), Path::new(to), "{name}");
            if to == "sub/again" {
                assert!(app.join("sub/again").is_symlink(), "{name}");
            }
            if to == "folder/in" {
                assert!(app.join("folder").is_symlink(), "{name}");
            }
            assert!(!app.join("sub/nowhere").exists() || to != "sub/nowhere", "{name}");
            assert!(!app.join(name).join("new").exists(), "{name} {to}");
            // What does not belong to this link may have changed.
            fs::remove_file(app.join(name)).unwrap();
            fs::remove_dir_all(&app).unwrap();
            fs::create_dir_all(app.join("sub/in")).unwrap();
            symlink("in", app.join("sub/again")).unwrap();
            symlink("sub", app.join("folder")).unwrap();
        }
    }
}

#[test]
fn a_protected_entry_that_is_missing_cannot_be_made() {
    if !available() {
        return;
    }
    let app = project("missing").join("app");
    for name in ENTRIES {
        boxed(
            &app,
            false,
            &format!("ln -s sub {name}; mkdir {name}; echo x > {name}; mv sub {name}; echo ran"),
        );
        assert!(fs::symlink_metadata(app.join(name)).is_err(), "{name}");
    }
}

#[test]
fn a_git_command_can_write_behind_a_link_but_not_replace_it() {
    if !available() {
        return;
    }
    let d = project("git");
    let (app, git) = (d.join("app"), d.join("app/sub/git"));
    fs::create_dir_all(&git).unwrap();
    fs::create_dir_all(d.join("app/shared")).unwrap();
    fs::write(git.join("config"), "old").unwrap();
    symlink("sub/git", app.join(".git")).unwrap();
    symlink("../../shared", git.join("hooks")).unwrap();
    boxed(
        &app,
        true,
        "rm .git .git/hooks; mv .git a; mv .git/hooks b; mv sub c; echo x > .git/config; echo x > shared/new; echo x > .git/index; echo ran",
    );
    assert!(app.join(".git").is_symlink() && git.join("hooks").is_symlink());
    assert!(!app.join("shared/new").exists() && git.join("index").exists());
    assert_eq!(fs::read_to_string(git.join("config")).unwrap(), "old");
    // One that leads nowhere does not become a git folder.
    fs::remove_file(app.join(".git")).unwrap();
    symlink("nowhere", app.join(".git")).unwrap();
    boxed(&app, true, "rm .git; mkdir nowhere; echo ran");
    assert!(app.join(".git").is_symlink() && !app.join("nowhere").exists());
}
