//! Many people keep their settings and caches somewhere else and only link to them. The sandbox works there too,
//! and closes the same. One test and one process, because it needs a home folder of its own.
#![cfg(unix)]

use std::fs;
use std::path::Path;
use touchdown_core::config::use_made_up_home;
use touchdown_core::sandbox::{Limits, available, wrap};

#[test]
fn the_sandbox_works_when_folders_in_the_home_folder_are_links() {
    let home = use_made_up_home();
    let moved = home.join(".moved");
    if std::env::var_os("HYPERFRAMES_CONFIG_DIR").is_none_or(|d| d != *moved) {
        // Once more in a process of its own, as if the user had moved HyperFrames' settings.
        let mut again = std::process::Command::new(std::env::current_exe().unwrap());
        let end = again.arg("--nocapture").env("HYPERFRAMES_CONFIG_DIR", &moved).status().unwrap();
        return assert!(end.success());
    }
    let _ = fs::remove_dir_all(home);
    for d in [
        "app",
        "dot/config/touchdown/apps/blender",
        "dot/config/touchdown/skills/a",
        "dot/cache",
        "dot/hf/dev",
        "dot/moved/dev",
        "dot/empty",
    ] {
        fs::create_dir_all(home.join(d)).unwrap();
    }
    fs::create_dir_all(home.join("dot/m2")).unwrap();
    fs::create_dir_all(home.join(".m2")).unwrap();
    let link = |to: &str, at: &str| std::os::unix::fs::symlink(home.join(to), home.join(at)).unwrap();
    link("dot/config", ".config");
    link("dot/cache", ".cache");
    link("dot/hf", ".hyperframes");
    link("dot/moved", ".moved");
    link("dot/m2", ".m2/repository");
    for f in ["keys.toml", "apps/blender/uvx", "skills/a/run"] {
        fs::write(home.join("dot/config/touchdown").join(f), "needle").unwrap();
    }
    for f in ["credentials", "dev/credentials"] {
        fs::write(home.join("dot/hf").join(f), "needle").unwrap();
        fs::write(home.join("dot/moved").join(f), "needle").unwrap();
    }
    fs::write(home.join("dot/moved/memory.json"), "always 9:16").unwrap();
    fs::write(home.join("dot/hf/config.json"), "settings").unwrap();
    if !available() {
        return eprintln!("not tested: no sandbox here");
    }
    let root = home.join("app");
    let run = |line: String| {
        let argv = ["/bin/sh".to_string(), "-c".into(), line];
        let o =
            wrap(&argv, &Limits::project(&root, false, false)).unwrap().current_dir(&root).output().unwrap();
        String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned()
    };
    let at = |p: &str| home.join(p).display().to_string();
    assert_eq!(run("echo works > here && cat here".into()), "works\n");
    // The caches are open, by either name.
    for d in [".cache/touchdown/box", "dot/cache/touchdown/box", ".m2/repository", "dot/m2"] {
        assert_eq!(run(format!("echo works > '{0}/x' && cat '{0}/x'", at(d))), "works\n", "{d}");
    }
    assert_eq!(run("echo works > \"$XDG_CACHE_HOME/y\" && cat \"$XDG_CACHE_HOME/y\"".into()), "works\n");
    // The rest is as closed as without links.
    for settings in [".config/touchdown", "dot/config/touchdown"] {
        for f in ["keys.toml", "apps/blender/uvx"] {
            let said = run(format!("cat '{0}'; echo changed > '{0}'", at(&format!("{settings}/{f}"))));
            assert!(!said.contains("needle"), "{settings}/{f}: {said}");
        }
        let skill = at(&format!("{settings}/skills/a/run"));
        assert!(run(format!("cat '{skill}'; echo changed > '{skill}'")).starts_with("needle"), "{skill}");
    }
    for f in ["credentials", "dev/credentials"] {
        for folder in [".hyperframes", "dot/hf", ".moved", "dot/moved"] {
            let said = run(format!("cat '{}'", at(&format!("{folder}/{f}"))));
            assert!(!said.contains("needle"), "{folder}/{f}: {said}");
        }
    }
    assert_eq!(run(format!("cat '{}'", at(".hyperframes/config.json"))), "settings");
    // HyperFrames has other settings there. It counts as not signed in, and nobody can sign in there.
    let ours = home.join(".cache/touchdown/box/hyperframes-settings");
    assert_eq!(run("echo \"$HYPERFRAMES_CONFIG_DIR\"".into()).trim(), ours.to_string_lossy());
    assert_eq!(
        run("cd \"$HYPERFRAMES_CONFIG_DIR\" && cat memory.json && echo x > new && cat new".into()),
        "always 9:16x\n"
    );
    for f in ["credentials", "dev/credentials"] {
        let line = format!(
            "cd \"$HYPERFRAMES_CONFIG_DIR\" && cat {f} && echo read; echo a > {f}; echo b > t; mv -f t {f}"
        );
        assert!(run(line).starts_with("read\n"), "{f}");
        assert_eq!(fs::read_to_string(ours.join(f)).unwrap(), "", "{f}");
    }
    // One that an earlier command left as a link makes nothing where it leads.
    fs::remove_dir_all(&ours).unwrap();
    link("dot/empty", ".cache/touchdown/box/hyperframes-settings");
    run("true".into());
    assert_eq!(fs::read_dir(home.join("dot/empty")).unwrap().count(), 0);
    fs::remove_file(&ours).unwrap();
    run(format!("touch '{}' '{}'", at("dot/cache/new"), at("dot/new")));
    assert!(!home.join("dot/cache/new").exists() && !home.join("dot/new").exists());
    for f in ["keys.toml", "apps/blender/uvx", "skills/a/run"] {
        assert_eq!(fs::read_to_string(home.join("dot/config/touchdown").join(f)).unwrap(), "needle", "{f}");
    }
    assert!(Path::new(&at(".cache")).is_symlink());
    // A folder that was not there when the command began cannot be made into a door by it.
    let said = run(format!("rm -rf '{0}' && ln -s / '{0}' && echo changed", at("dot/cache/touchdown/box")));
    assert!(!said.contains("changed") && home.join("dot/cache/touchdown/box").is_dir(), "{said}");
}
