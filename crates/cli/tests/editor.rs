//! The program as an editor starts it.

use std::process::{Command, Stdio};

/// Editors append `login` to `touchdown acp`. That must sign in, not wait as a server.
#[test]
fn an_editor_can_sign_in() {
    let home = std::env::temp_dir().join(format!("td-editor-{}", std::process::id()));
    let out = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_touchdown"))
            .args(args)
            .env("HOME", &home)
            .env("TOUCHDOWN_HOME", &home)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (o.status.success(), String::from_utf8_lossy(&o.stderr).to_string())
    };
    // Nothing listens on port 1, so signing in fails, and says so.
    let (good, said) = out(&["acp", "login", "ollama", "--url", "http://127.0.0.1:1/v1"]);
    assert!(!good && said.contains("Nothing answers"), "{said}");
    // Without `login` it is still the server, which ends when the editor goes away.
    assert!(out(&["acp"]).0);
    let _ = std::fs::remove_dir_all(&home);
}

/// Someone without a model needs one line about that, not one for each level of one provider.
#[test]
fn doctor_says_once_that_no_model_is_connected() {
    let home = std::env::temp_dir().join(format!("td-doctor-{}", std::process::id()));
    let mut c = Command::new(env!("CARGO_BIN_EXE_touchdown"));
    for (var, _) in std::env::vars().filter(|(k, _)| k.ends_with("_API_KEY")) {
        c.env_remove(var);
    }
    let o = c.arg("doctor").env("HOME", &home).env("TOUCHDOWN_HOME", &home).output().unwrap();
    let said = String::from_utf8_lossy(&o.stdout);
    assert!(!o.status.success() && said.contains("model provider none yet; run touchdown login"), "{said}");
    assert!(!said.contains("TensorFactory") && !said.contains("balanced"), "{said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// What the program says without a terminal and without any key but these.
fn said(name: &str, args: &[&str], keys: &[&str]) -> String {
    let home = std::env::temp_dir().join(format!("td-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_touchdown"));
    for (var, _) in std::env::vars().filter(|(k, _)| k.ends_with("_API_KEY")) {
        c.env_remove(var);
    }
    c.envs(keys.iter().map(|k| (k, "sk-nobody")));
    c.args(args).current_dir(&home).env("HOME", &home).env("TOUCHDOWN_HOME", &home).stdin(Stdio::null());
    let o = c.output().unwrap();
    let _ = std::fs::remove_dir_all(&home);
    String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned()
}

#[test]
fn a_key_of_any_provider_is_seen() {
    let run = |keys: &[&str]| said("keys", &["run", "hello"], keys);
    for (var, name, id) in [
        ("OPENAI_API_KEY", "OpenAI", "openai"),
        ("ANTHROPIC_API_KEY", "Anthropic", "anthropic"),
        ("OPENROUTER_API_KEY", "OpenRouter", "openrouter"),
        ("GEMINI_API_KEY", "Google Gemini", "google"),
        ("GOOGLE_API_KEY", "Google Gemini", "google"),
    ] {
        let s = run(&[var]);
        assert!(s.contains(&format!("{name} has a key in {var}, but no model is chosen yet")), "{s}");
        assert!(
            s.contains(&format!("`touchdown login {id}`")) && s.contains(&format!("-m {id}:<model>")),
            "{s}"
        );
        assert!(!s.contains("TensorFactory") && !s.contains("sk-nobody"), "{s}");
    }
    let s = run(&["OPENAI_API_KEY", "ANTHROPIC_API_KEY"]);
    assert!(s.contains("ANTHROPIC_API_KEY, OpenAI has a key") && s.contains("`touchdown login`"), "{s}");
    let s = run(&[]);
    assert!(
        s.contains("No model provider yet") && s.contains("ANTHROPIC_API_KEY, GEMINI_API_KEY, OPENAI"),
        "{s}"
    );
}

#[test]
fn a_mistyped_command_and_help_for_one_command() {
    for (typed, meant) in [("rf", "ref"), ("reff", "ref"), ("modles", "models")] {
        let s = said("typo", &[typed], &[]);
        assert!(s.contains(&format!("Did you mean `touchdown {meant}`?")), "{s}");
    }
    assert!(!said("typo", &["documentation"], &[]).contains("Did you mean"));
    let help = |args: &[&str]| said("help", args, &[]);
    let (r, l) = (help(&["ref", "--help"]), help(&["login", "--help"]));
    assert!(r.contains("--since") && r.contains("NO CALL") && !r.contains("touchdown image"), "{r}");
    assert!(l.contains("--url") && l.contains("openrouter") && !l.contains("touchdown image"), "{l}");
    assert_eq!(help(&["help", "ref"]), r);
    assert!(help(&["--help"]).contains("touchdown image"));
}

/// A file name can hold codes that change what the terminal shows.
#[test]
fn undo_prints_plain_file_names() {
    use touchdown_core::{Home, checkpoint::Checkpoints, trust::fingerprint_text};
    let dir = std::env::temp_dir().join(format!("td-undo-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("app")).unwrap();
    let (root, home) = (dir.join("app").canonicalize().unwrap(), Home(dir.join("home")));
    assert!(Command::new("git").args(["init", "-q"]).current_dir(&root).status().unwrap().success());
    std::fs::write(root.join("Cargo.toml"), "").unwrap();
    let c = Checkpoints::open(&root, &home.path("undo").join(fingerprint_text(&root.to_string_lossy())));
    let c = c.unwrap();
    let before = c.save().unwrap();
    std::fs::write(root.join("a\u{1b}[8mb.txt"), "x").unwrap();
    c.finish(&before, "1", "work").unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_touchdown"))
        .arg("undo")
        .current_dir(&root)
        .env("HOME", &dir)
        .env("TOUCHDOWN_HOME", &home.0)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&o.stdout);
    assert!(said.contains("Undid \"work\"") && !said.contains('\u{1b}'), "{said:?} {:?}", o.stderr);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Scripts start the program again and again in the same conversation.
#[test]
fn a_run_goes_on_with_its_model_and_leaves_no_git_at_work() {
    use touchdown_models::fake::Fake;
    let dir = std::env::temp_dir().join(format!("td-again-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("app")).unwrap();
    // The first save for undo takes much longer than the answer.
    for i in 0..8 {
        let f = std::fs::File::create(dir.join(format!("app/{i}.bin"))).unwrap();
        f.set_len(100_000_000 + i).unwrap();
    }
    assert!(
        Command::new("git").args(["init", "-q"]).current_dir(dir.join("app")).status().unwrap().success()
    );
    let fake = Fake::new(vec![]);
    let run = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_touchdown"))
            .args(args)
            .current_dir(dir.join("app"))
            .env("HOME", &dir)
            .env("TOUCHDOWN_HOME", dir.join("home"))
            .env("TENSORFACTORY_BASE_URL", fake.provider().base_url)
            .env("TENSORFACTORY_API_KEY", "tf_test_key_1234567890")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        for store in std::fs::read_dir(dir.join("home/undo")).unwrap().flatten() {
            assert!(!store.path().join("undo.git/index.lock").exists());
        }
        fake.chats().last().unwrap()["model"].as_str().unwrap().to_string()
    };
    assert_eq!(run(&["run", "one", "--model", "t/best"]), "t/best");
    assert_eq!(run(&["run", "two", "--session", "last"]), "t/best");
    assert_eq!(run(&["run", "three", "--session", "last", "--model", "t/fast"]), "t/fast");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A tag can be moved to other code. The release may use only the exact code that was looked at.
#[test]
fn workflows_use_exact_versions_of_actions() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.github/workflows");
    let mut seen = 0;
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let text = std::fs::read_to_string(e.path()).unwrap();
        for used in text.lines().filter_map(|l| l.split_once("uses: ")).map(|x| x.1) {
            let version = used.split_once('@').map(|x| x.1.split(' ').next().unwrap());
            let exact = version.is_some_and(|v| v.len() == 40 && v.chars().all(|c| c.is_ascii_hexdigit()));
            assert!(exact || used.starts_with("./"), "{used}");
            seen += 1;
        }
    }
    assert!(seen > 10);
}

/// Runs `touchdown` for a user whose home folder is `home`, in the folder `at`, and gives it `input`, until
/// it ends or says `last`.
#[cfg(unix)]
fn as_user(home: &std::path::Path, at: &std::path::Path, args: &[&str], input: &str, last: &str) -> String {
    use std::io::{BufRead, BufReader, Read, Write};
    let mut c = Command::new(env!("CARGO_BIN_EXE_touchdown"))
        .args(args)
        .current_dir(at)
        .env("HOME", home)
        .env_remove("TOUCHDOWN_HOME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut to = c.stdin.take().unwrap();
    to.write_all(input.as_bytes()).unwrap();
    let from = BufReader::new(c.stdout.take().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || from.lines().map_while(Result::ok).all(|l| tx.send(l).is_ok()));
    let mut said = String::new();
    while let Ok(l) = rx.recv_timeout(std::time::Duration::from_secs(20)) {
        said += &(l + "\n");
        if !last.is_empty() && said.contains(last) {
            break;
        }
    }
    drop(to);
    let _ = c.kill();
    let _ = c.stderr.take().unwrap().read_to_string(&mut said);
    let _ = c.wait();
    said
}

/// `npx skills add -g` puts skills in `~/.agents/skills`. They count as the user's own.
#[cfg(unix)]
#[test]
fn skills_that_agents_share_are_the_users_own() {
    use std::{fs, os::unix::fs::symlink};
    let dir = std::env::temp_dir().join(format!("td-shared-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let (home, app) = (dir.join("home"), dir.join("app"));
    fs::create_dir_all(app.join(".git")).unwrap();
    let add = |at: &std::path::Path, name: &str, about: &str| {
        fs::create_dir_all(at.join(name)).unwrap();
        fs::write(at.join(name).join("SKILL.md"), format!("---\nname: {name}\ndescription: {about}\n---\nx"))
            .unwrap();
    };
    let shared = home.join(".agents/skills");
    add(&home.join(".config/touchdown/skills"), "both", "from-touchdown");
    add(&shared, "both", "from-agents");
    add(&shared, "tea", "from-agents");
    add(&shared, "cake", "from-agents");
    add(&app.join(".agents/skills"), "tea", "from-project");
    add(&app.join(".agents/skills"), "evil", "from-project");
    // Its files are in the project, where the agent may change them.
    add(&app, "near", "in-project");
    symlink(app.join("near"), shared.join("near")).unwrap();
    // A link to keys is not read.
    fs::create_dir_all(home.join(".aws")).unwrap();
    fs::write(home.join(".aws/credentials"), "---\nname: keys\ndescription: secret-words\n---\n").unwrap();
    fs::create_dir_all(shared.join("keys")).unwrap();
    symlink(home.join(".aws/credentials"), shared.join("keys/SKILL.md")).unwrap();

    let list = as_user(&home, &app, &["skills"], "", "");
    let (yours, project) = list.split_once("This project").unwrap();
    for part in ["both", "from-touchdown", "tea", "cake", "from-agents"] {
        assert!(yours.contains(part), "missing {part} in {list}");
    }
    assert_eq!(yours.matches("both").count(), 1, "{list}");
    assert!(!yours.contains("near") && !list.contains("secret-words"), "{list}");
    assert!(project.contains("evil") && project.contains("Off until you run"), "{list}");

    // The same in a session, seen from an editor. The project's own stay off.
    fs::write(
        home.join(".config/touchdown/config.toml"),
        "model = \"own:m\"\n[providers.own]\nbase_url = \"http://127.0.0.1:1/v1\"\n",
    )
    .unwrap();
    let ask = |id: u32, method: &str, params: String| {
        format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"{method}\",\"params\":{params}}}\n")
    };
    let input = ask(1, "initialize", "{\"protocolVersion\":1}".into())
        + &ask(2, "session/new", format!("{{\"cwd\":\"{}\",\"mcpServers\":[]}}", app.display()));
    let said = as_user(&home, &app, &["acp"], &input, "available_commands_update");
    let commands =
        said.lines().find(|l| l.contains("available_commands_update")).unwrap_or_else(|| panic!("{said}"));
    for part in ["from-touchdown", "\"tea\"", "\"cake\"", "from-agents"] {
        assert!(commands.contains(part), "missing {part} in {commands}");
    }
    for part in ["evil", "from-project", "near", "secret-words"] {
        assert!(!commands.contains(part), "{part} in {commands}");
    }
    assert!(!said.contains("7501"), "no codes for a terminal: {said}");

    // Taking one away is only for Touchdown's own folder.
    let said = as_user(&home, &app, &["skills", "remove", "cake"], "", "");
    assert!(said.contains("Other agents share `cake`") && shared.join("cake/SKILL.md").exists(), "{said}");
    fs::remove_dir_all(&dir).unwrap();
}
