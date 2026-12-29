//! Ready-made connections to creative programs, for `touchdown apps` and `/apps`. They are other people's
//! projects: nothing of theirs is part of Touchdown, and no program is installed for the user.
//!
//! What was set up is written down in `apps.json`, so that removing takes exactly that and nothing else.

use crate::config::{Home, user_home};
use crate::fetch::{self, Found};
use crate::mcp::{Server, ServerConfig};
use crate::skills::{self, Skill};
use crate::trust::fingerprint;
use crate::{Question, Result};
use serde_json::{Map, Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use touchdown_models::Cancel;

const NOTES: &str = "apps.json";
/// The first start downloads the server, which can take longer than any later one.
const FIRST: Duration = Duration::from_secs(180);
const EMPTY: &str = "{\n  \"mcpServers\": {}\n}\n";
const NODE: (u32, u32) = (22, 19);

const BLENDER: &str = "mcp-for-blender@2.7.1";
const HYPERFRAMES: Pinned = Pinned {
    from: "https://github.com/heygen-com/hyperframes",
    tag: "v0.10.81",
    commit: "c2ec3b856c6d822a892b0734c713e5dbca4a4605",
    skills: &[
        "hyperframes",
        "hyperframes-cli",
        "hyperframes-registry",
        "media-use",
        "reverse-any-video",
        "style-sampling",
    ],
};
const EDITING: &str = include_str!("../skills/video-editing/SKILL.md");

/// Skills at one exact state of a project.
#[derive(Clone, Debug, PartialEq)]
struct Pinned {
    from: &'static str,
    tag: &'static str,
    commit: &'static str,
    skills: &'static [&'static str],
}

#[derive(Debug, PartialEq)]
pub struct App {
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    kind: Kind,
}

#[derive(Debug, PartialEq)]
enum Kind {
    Blender,
    HyperFrames,
    Editing,
}

pub const APPS: &[App] = &[
    App {
        id: "blender",
        name: "Blender",
        about: "build and change 3D scenes in Blender",
        kind: Kind::Blender,
    },
    App {
        id: "hyperframes",
        name: "HyperFrames",
        about: "make videos from web pages: titles, charts, motion",
        kind: Kind::HyperFrames,
    },
    App {
        id: "video-editing",
        name: "Video editing",
        about: "cut, join, caption, add speech and music with ffmpeg",
        kind: Kind::Editing,
    },
];

/// Where programs are looked for: the folders of `PATH`. A project cannot add to them.
pub fn places() -> Vec<PathBuf> {
    let all = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&all).filter(|p| p.is_absolute()).collect()
}

pub fn find(id: &str) -> Result<&'static App> {
    let same = |a: &&App| a.id.eq_ignore_ascii_case(id.trim()) || a.name.eq_ignore_ascii_case(id.trim());
    APPS.iter().find(same).ok_or_else(|| {
        let all: Vec<&str> = APPS.iter().map(|a| a.id).collect();
        format!("There is no `{}` here. There is: {}.", id.trim(), all.join(", "))
    })
}

fn program(name: &str, places: &[PathBuf]) -> Option<PathBuf> {
    places.iter().map(|p| p.join(name)).find(|p| {
        #[cfg(unix)]
        let runs = |m: fs::Metadata| std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0;
        #[cfg(not(unix))]
        let runs = |_: fs::Metadata| true;
        fs::metadata(p).is_ok_and(|m| m.is_file() && runs(m))
    })
}

/// `v22.20.0` is `(22, 20)`.
fn node_version(node: &Path) -> Option<(u32, u32)> {
    let o = Command::new(node).arg("--version").output().ok()?;
    let text = String::from_utf8(o.stdout).ok()?;
    let mut parts = text.trim().strip_prefix('v')?.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// Whether Blender is where people usually have it. It can be anywhere, so a no is only a hint.
fn has_blender(places: &[PathBuf]) -> bool {
    let apps = [PathBuf::from("/Applications"), user_home().join("Applications")];
    program("blender", places).is_some() || apps.iter().any(|a| a.join("Blender.app").exists())
}

/// `~/.config/…`, as people know it.
fn shown(p: &Path) -> String {
    let home = user_home();
    match p.strip_prefix(&home) {
        Ok(r) if home != Path::new("/") => format!("~/{}", r.display()),
        _ => p.display().to_string(),
    }
}

/// Text for this computer: on a Mac most people have Homebrew.
fn get(what: &str, brew: &str, else_at: &str) -> String {
    match cfg!(target_os = "macos") {
        true => format!("{what}: brew install {brew}, or {else_at}"),
        false => format!("{what}: {else_at}"),
    }
}

impl App {
    /// Programs that it cannot do without, each with how to get it.
    fn missing(&self, places: &[PathBuf]) -> Vec<String> {
        let mut out = vec![];
        let has = |n: &str| program(n, places).is_some();
        match self.kind {
            Kind::Blender if !has("uvx") => out.push(get(
                "uv, which starts the tool server",
                "uv",
                "https://docs.astral.sh/uv/getting-started/installation/",
            )),
            Kind::Blender => {}
            Kind::HyperFrames => {
                let (a, b) = NODE;
                let node = program("node", places);
                let version = node.as_deref().and_then(node_version);
                if version.is_none_or(|v| v < NODE) || !has("npx") {
                    let now = version.map_or(String::new(), |v| format!(" (you have {}.{})", v.0, v.1));
                    let what = format!("Node.js {a}.{b} or newer, with npx{now}");
                    out.push(get(&what, "node", "https://nodejs.org/en/download"));
                }
                if !has("git") {
                    out.push(get("git", "git", "https://git-scm.com/downloads"));
                }
            }
            Kind::Editing => {}
        }
        if self.kind != Kind::Blender && !(has("ffmpeg") && has("ffprobe")) {
            out.push(get("ffmpeg, with ffprobe", "ffmpeg", "https://ffmpeg.org/download.html"));
        }
        out
    }

    /// Whether it is set up now, as we left it.
    pub fn is_on(&self, home: &Home) -> bool {
        let Ok(notes) = notes(home) else { return false };
        let Some(n) = notes.get(self.id) else { return false };
        let server = n["server"].is_object() && entry(home).is_some_and(|e| e == n["server"]);
        server || ours(home, n).next().is_some()
    }

    /// The question before anything is changed. An error says what is in the way.
    pub fn offer(&self, home: &Home, places: &[PathBuf], media: bool) -> Result<Question> {
        if self.is_on(home) {
            return Err(format!(
                "{} is set up already. To take it away: `touchdown apps remove {}`",
                self.name, self.id
            ));
        }
        notes(home)?;
        let missing = self.missing(places);
        if !missing.is_empty() {
            return Err(format!(
                "{} needs a program that is not on this computer. Touchdown does not install programs, so nothing was changed. Get this, then try again:\n- {}",
                self.name,
                missing.join("\n- ")
            ));
        }
        self.free(home)?;
        let mut t: Vec<String> = vec![];
        match self.kind {
            Kind::Blender => {
                t.push("The agent can run Python code in Blender, outside Touchdown's sandbox. Such code can read, change and delete your files and use the internet. While Blender listens, any program on this computer can send it code.".into());
                t.push(format!(
                    "Sets up: tool server `{SERVER}` in {}. It starts `uvx {BLENDER}`, downloaded from pypi.org now. That version is fixed, the packages it needs are not.",
                    shown(&home.path("mcp.json"))
                ));
                t.push(
                    "On: its check of code before it runs, which is no sandbox. Off: its usage reports."
                        .into(),
                );
                t.push("From: github.com/ahujasid/mcp-for-blender (GPL-3.0). Other people's project, not made by Blender. We are not partners.".into());
                if !has_blender(places) {
                    t.push("Blender was not found in the usual places. You need 3.0 or newer: https://www.blender.org/download/".into());
                }
            }
            Kind::HyperFrames => {
                t.push("The agent can run HyperFrames' own program in your project. The first use downloads it and a browser without a window. It runs in Touchdown's sandbox, if this computer has one, with the internet.".into());
                t.push(format!(
                    "Sets up: {} skills of version {} in {}: {}. The program keeps that version unless you or the agent ask for another.",
                    HYPERFRAMES.skills.len(),
                    &HYPERFRAMES.tag[1..],
                    shown(&home.path("skills")),
                    HYPERFRAMES.skills.join(", ")
                ));
                t.push("Off: its usage reports. It may offer a HeyGen account and media that they charge for. You can say no.".into());
                t.push("From: github.com/heygen-com/hyperframes (Apache-2.0). Other people's project. We are not partners.".into());
            }
            Kind::Editing => {
                t.push("The agent learns to edit videos with the ffmpeg on this computer. It runs in Touchdown's sandbox, if this computer has one. Results go to a folder `edit/`; your own files stay as they are.".into());
                t.push(format!("Sets up: one skill, `video-editing`, in {}.", shown(&home.path("skills"))));
                t.push("From: Touchdown. ffmpeg is other people's project. We are not partners.".into());
            }
        }
        t.push(match media {
            true => "Pictures, clips, speech and music that Touchdown makes cost money, as always.".into(),
            false => "Without a TensorFactory key it works, but the agent cannot make pictures, clips, speech, music or transcripts. Add one: `touchdown login tensorfactory`".to_string(),
        });
        Ok(Question {
            title: format!("Set up {}?", self.name),
            detail: t.join("\n"),
            reason: String::new(),
            can_always: false,
            from: None,
        })
    }

    /// The question before removing.
    pub fn farewell(&self, home: &Home) -> Result<Question> {
        let all = notes(home)?;
        let n = all.get(self.id).ok_or_else(|| format!("{} is not set up.", self.name))?;
        let mut t = vec![];
        if n["server"].is_object() {
            t.push(format!("the tool server `{SERVER}` from {}", shown(&home.path("mcp.json"))));
        }
        let names: Vec<&str> = n["skills"].as_object().into_iter().flatten().map(|s| s.0.as_str()).collect();
        if !names.is_empty() {
            t.push(format!("skills from {}: {}", shown(&home.path("skills")), names.join(", ")));
        }
        Ok(Question {
            title: format!("Remove {}?", self.name),
            detail: format!("Takes away {}.", t.join(" and ")),
            reason: "Programs and what you made with them stay.".into(),
            can_always: false,
            from: None,
        })
    }

    /// Errors if the user has something of the same name. It stays as it is.
    fn free(&self, home: &Home) -> Result<()> {
        if self.kind == Kind::Blender {
            let path = home.path("mcp.json");
            let v = parse(&path, &text_of(&path)?)?;
            for (name, s) in v["mcpServers"].as_object().into_iter().flatten() {
                let line = s.to_string();
                if name == SERVER || line.contains("mcp-for-blender") || line.contains("blender-mcp") {
                    return Err(format!(
                        "You already have the tool server `{name}` in {}. Touchdown did not write it, so nothing was changed. To use the ready-made one, take yours out of that file first.",
                        path.display()
                    ));
                }
            }
            return Ok(());
        }
        let mine = skills::own(home, None);
        let wanted = self.skills();
        match mine.iter().find(|k| wanted.contains(&k.name.as_str())) {
            None => Ok(()),
            Some(k) => Err(format!(
                "You already have a skill `{}` in {}. Touchdown did not put it there for this, so nothing was changed. Use yours, or remove it first.",
                k.name,
                k.folder.display()
            )),
        }
    }

    fn skills(&self) -> &'static [&'static str] {
        match self.kind {
            Kind::Blender => &[],
            Kind::HyperFrames => HYPERFRAMES.skills,
            Kind::Editing => &["video-editing"],
        }
    }

    /// Sets it up. Call it only after the user agreed to `offer`. Returns what to do next.
    pub fn add(&self, home: &Home, places: &[PathBuf], root: &Path, cancel: &Cancel) -> Result<String> {
        match self.kind {
            Kind::Blender => self.add_server(home, places, root, cancel)?,
            Kind::HyperFrames => {
                let h = &HYPERFRAMES;
                self.add_skills(home, fetch::pinned(home, h.from, h.tag, h.commit, h.skills, cancel)?)?
            }
            Kind::Editing => {
                self.add_skills(home, fetch::written(home, "video-editing", EDITING)?)?;
            }
        }
        Ok(match self.kind {
            Kind::Blender => format!(
                "Blender is connected. Two steps are left, once:\n1. In a terminal: uvx {BLENDER} install-addon\n2. In Blender: Edit > Preferences > Add-ons, turn on \"MCP for Blender\".\nKeep Blender open while the agent works in it, and save your work first."
            ),
            Kind::HyperFrames => {
                "HyperFrames is ready. Describe the video you want, or type /hyperframes.".into()
            }
            Kind::Editing => {
                "Video editing is ready. Say which file and what to do with it, or type /video-editing."
                    .into()
            }
        })
    }

    fn add_server(&self, home: &Home, places: &[PathBuf], root: &Path, cancel: &Cancel) -> Result<()> {
        // With its full address, so that a program of the same name in another place never runs instead.
        let uvx = program("uvx", places).ok_or("uvx is gone")?;
        let server = json!({
            "command": uvx.to_string_lossy(),
            "args": [BLENDER],
            "env": {"BLENDER_MCP_SAFE_MODE": "1", "DISABLE_TELEMETRY": "true", "BLENDERMCP_NO_UPDATE_CHECK": "1"}
        });
        // Before anything is written: a server that does not start would only slow down every start.
        first_start(&server, home, root, cancel)?;
        let _one = home.lock("apps.lock")?;
        let mut all = notes(home)?;
        self.free(home)?;
        let path = home.path("mcp.json");
        let old = text_of(&path)?;
        let (new, piece) = put_in(&path, old.as_deref().unwrap_or(EMPTY), &server)?;
        // Noted first: an entry without a note could never be removed again.
        all.insert(self.id.into(), json!({"server": server, "piece": piece, "made": old.is_none()}));
        note(home, &all)?;
        if let Err(e) = write(&path, &new) {
            all.remove(self.id);
            note(home, &all)?;
            return Err(e);
        }
        Ok(())
    }

    fn add_skills(&self, home: &Home, found: Found) -> Result<()> {
        let _one = home.lock("apps.lock")?;
        let mut all = notes(home)?;
        self.free(home)?;
        let mut prints = Map::new();
        let mut done = || -> Result<()> {
            for k in &found.skills {
                let k = fetch::install(home, k)?;
                prints.insert(k.name, fingerprint(&[&k.folder]).into());
            }
            Ok(())
        };
        let r = done().and_then(|_| {
            all.insert(self.id.into(), json!({"skills": prints}));
            note(home, &all)
        });
        if r.is_err() {
            // `free` made sure that all of them are ours.
            for k in &found.skills {
                let _ = fs::remove_dir_all(home.path("skills").join(&k.name));
            }
        }
        r
    }

    /// Takes away what `add` set up. What the user changed since then is theirs and stays.
    pub fn remove(&self, home: &Home) -> Result<String> {
        let _one = home.lock("apps.lock")?;
        let mut all = notes(home)?;
        let n = all.get(self.id).cloned().ok_or_else(|| format!("{} is not set up.", self.name))?;
        let mut left = vec![];
        if n["server"].is_object() {
            let path = home.path("mcp.json");
            let old = text_of(&path)?.unwrap_or_default();
            let v = parse(&path, &Some(old.clone()).filter(|t| !t.is_empty()))?;
            match v["mcpServers"].get(SERVER) {
                Some(e) if *e == n["server"] => {
                    let new = take_out(&path, &old, n["piece"].as_str().unwrap_or_default())?;
                    if new == EMPTY && n["made"] == true {
                        fs::remove_file(&path).map_err(|e| e.to_string())?;
                    } else {
                        write(&path, &new)?;
                    }
                }
                Some(_) => left.push(format!("the tool server `{SERVER}` in {}", path.display())),
                None => {}
            }
        }
        let mine: Vec<Skill> = ours(home, &n).collect();
        for (name, _) in n["skills"].as_object().into_iter().flatten() {
            let folder = home.path("skills").join(name);
            if mine.iter().any(|k| k.name == *name) {
                fs::remove_dir_all(&folder).map_err(|e| format!("{name}: {e}"))?;
            } else if folder.exists() {
                left.push(format!("the skill `{name}` in {}", folder.display()));
            }
        }
        all.remove(self.id);
        note(home, &all)?;
        let mut t = format!("Removed {}.", self.name);
        if !left.is_empty() {
            t += &format!(
                " You changed this since it was set up, so it is yours and stays: {}.",
                left.join(", ")
            );
        }
        if self.kind == Kind::Blender {
            t += " If you added its add-on, turn that off in Blender: Edit > Preferences > Add-ons.";
        }
        Ok(t)
    }

    /// The name of the tool server that it brings, if any.
    pub fn server(&self) -> Option<&'static str> {
        (self.kind == Kind::Blender).then_some(SERVER)
    }
}

const SERVER: &str = "blender";

/// Variables for the agent's commands: they hold HyperFrames at the version that the user agreed to.
pub(crate) fn variables(home: &Home, boxed: bool) -> Vec<(&'static str, &'static str)> {
    if !home.path(NOTES).exists() || !notes(home).is_ok_and(|n| n.contains_key("hyperframes")) {
        return vec![];
    }
    let mut v = vec![
        ("HYPERFRAMES_STANDALONE_CLI_VERSION", &HYPERFRAMES.tag[1..]),
        ("HYPERFRAMES_SKIP_SKILLS", "1"),
        ("HYPERFRAMES_NO_UPDATE_CHECK", "1"),
        ("HYPERFRAMES_NO_TELEMETRY", "1"),
    ];
    if boxed {
        // A browser cannot make its own sandbox inside ours, and ends at once if it has to.
        v.push(("HYPERFRAMES_CHROME_SANDBOX", "0"));
    }
    v
}

/// The skills of this note that are still as we put them there.
fn ours(home: &Home, note: &Value) -> impl Iterator<Item = Skill> {
    let prints = note["skills"].as_object().cloned().unwrap_or_default();
    let all = if prints.is_empty() { vec![] } else { skills::find(&home.path("skills")) };
    all.into_iter().filter(move |k| {
        prints.get(&k.name).and_then(Value::as_str).is_some_and(|p| {
            !p.is_empty()
                && k.folder.file_name().is_some_and(|f| *f == *k.name)
                && p == fingerprint(&[&k.folder])
        })
    })
}

/// Starts the server once, which also downloads it. It ends again right away.
fn first_start(server: &Value, home: &Home, root: &Path, cancel: &Cancel) -> Result<()> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let c = ServerConfig {
        name: SERVER.into(),
        command: text(&server["command"]),
        args: server["args"].as_array().into_iter().flatten().map(text).collect(),
        env: server["env"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), text(v))).collect(),
        ..Default::default()
    };
    let (tx, rx) = mpsc::channel();
    let (home, root) = (Home(home.0.clone()), root.to_path_buf());
    // Waiting for a server cannot be cut short. After a stop this goes on unseen until the server answers.
    std::thread::spawn(move || drop(tx.send(Server::start(&c, &root, &home, FIRST).map(|_| ()))));
    let since = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(e)) => {
                return Err(format!(
                    "Nothing was set up, because the tool server did not start. {e}\nIt has to be downloaded once, so check that this computer is online. `uvx {BLENDER}` in a terminal shows more."
                ));
            }
            Err(_) if cancel.is_stopped() => return Err("Stopped. Nothing was set up.".into()),
            Err(mpsc::RecvTimeoutError::Timeout) if since.elapsed() < FIRST * 2 => {}
            Err(_) => return Err("Nothing was set up, because the tool server did not answer.".into()),
        }
    }
}

// ---- files ----------------------------------------------------------------------------------

fn notes(home: &Home) -> Result<Map<String, Value>> {
    let path = home.path(NOTES);
    let Some(text) = text_of(&path)? else { return Ok(Map::new()) };
    serde_json::from_str(&text).map_err(|e| unreadable(&path, &e.to_string()))
}

fn note(home: &Home, all: &Map<String, Value>) -> Result<()> {
    if all.is_empty() {
        let _ = fs::remove_file(home.path(NOTES));
        return Ok(());
    }
    home.write_private(NOTES, &serde_json::to_string_pretty(all).map_err(|e| e.to_string())?)
}

fn unreadable(path: &Path, why: &str) -> String {
    format!(
        "{} cannot be read, so nothing was changed. Correct the file or move it away, then try again. ({why})",
        path.display()
    )
}

/// `None` if there is no such file.
fn text_of(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && path.symlink_metadata().is_err() => Ok(None),
        Err(e) => Err(unreadable(path, &e.to_string())),
    }
}

fn parse(path: &Path, text: &Option<String>) -> Result<Value> {
    let v: Value = serde_json::from_str(text.as_deref().unwrap_or(EMPTY))
        .map_err(|e| unreadable(path, &e.to_string()))?;
    if !v.is_object() || !(v["mcpServers"].is_object() || v["mcpServers"].is_null()) {
        return Err(unreadable(path, "it has no list of tool servers"));
    }
    Ok(v)
}

/// Writes all at once. A link stays a link, and the file keeps who may read it.
fn write(path: &Path, text: &str) -> Result<()> {
    let to = path.canonicalize().unwrap_or_else(|_| path.into());
    let tmp = to.with_extension(format!("json.{}.tmp", std::process::id()));
    let run = || -> std::io::Result<()> {
        let _ = fs::remove_file(&tmp);
        let mut o = fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        std::io::Write::write_all(&mut o.open(&tmp)?, text.as_bytes())?;
        if let Ok(m) = fs::metadata(&to) {
            fs::set_permissions(&tmp, m.permissions())?;
        }
        fs::rename(&tmp, &to)
    };
    run().map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("could not save {}: {e}", path.display())
    })
}

/// The place right after the `{` of `mcpServers`.
fn inside(text: &str) -> Option<usize> {
    let b = text.as_bytes();
    let (mut depth, mut at) = (0, 0);
    while at < b.len() {
        match b[at] {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth -= 1,
            b'"' => {
                let from = at + 1;
                at = from;
                while *b.get(at)? != b'"' {
                    at += if b[at] == b'\\' { 2 } else { 1 };
                }
                let rest = text[at + 1..].trim_start().strip_prefix(':').map(str::trim_start);
                if depth == 1 && &text[from..at] == "mcpServers" && rest?.starts_with('{') {
                    return Some(text.len() - rest?.len() + 1);
                }
            }
            _ => {}
        }
        at += 1;
    }
    None
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default() + "\n"
}

/// Adds the entry and leaves every other letter as it is, if that works. Returns the new text and the piece
/// that was put in.
fn put_in(path: &Path, old: &str, server: &Value) -> Result<(String, String)> {
    let mut want = parse(path, &Some(old.into()))?;
    if want["mcpServers"].is_null() {
        want["mcpServers"] = json!({});
    }
    let list = want["mcpServers"].as_object_mut().unwrap();
    let last = list.is_empty();
    list.insert(SERVER.into(), server.clone());
    let body = pretty(server).trim_end().replace('\n', "\n    ");
    let piece = format!("\n    \"{SERVER}\": {body}{}", if last { "\n  " } else { "," });
    if let Some(at) = inside(old) {
        let new = format!("{}{piece}{}", &old[..at], &old[at..]);
        if serde_json::from_str::<Value>(&new).is_ok_and(|v| v == want) {
            return Ok((new, piece));
        }
    }
    Ok((pretty(&want), piece))
}

fn take_out(path: &Path, old: &str, piece: &str) -> Result<String> {
    let mut want = parse(path, &Some(old.into()))?;
    if let Some(list) = want["mcpServers"].as_object_mut() {
        list.shift_remove(SERVER);
    }
    if !piece.is_empty() && old.matches(piece).count() == 1 {
        let new = old.replacen(piece, "", 1);
        if serde_json::from_str::<Value>(&new).is_ok_and(|v| v == want) {
            return Ok(new);
        }
    }
    Ok(pretty(&want))
}

/// Our entry in the user's file, as it is now.
fn entry(home: &Home) -> Option<Value> {
    let path = home.path("mcp.json");
    let v = parse(&path, &text_of(&path).ok()?).ok()?;
    v["mcpServers"].get(SERVER).cloned()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    struct Bed(PathBuf, Home, Vec<PathBuf>);
    impl Drop for Bed {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A tool server that says hello and nothing more.
    const SERVES: &str = r#"#!/usr/bin/env python3
import sys, json, os
open(os.path.join(os.path.dirname(__file__), 'started'), 'a').write(' '.join(sys.argv[1:]) + ' ' + os.environ.get('BLENDER_MCP_SAFE_MODE', '') + '\n')
for line in sys.stdin:
    m = json.loads(line)
    if 'id' not in m: continue
    r = {'initialize': {'protocolVersion': '2025-06-18', 'capabilities': {}},
         'tools/list': {'tools': [{'name': 'look', 'description': 'd', 'inputSchema': {'type': 'object'}}]}}[m['method']]
    print(json.dumps({'jsonrpc': '2.0', 'id': m['id'], 'result': r}), flush=True)
"#;

    impl Bed {
        fn new(name: &str) -> Bed {
            let dir = std::env::temp_dir().join(format!("td-apps-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("bin")).unwrap();
            fs::create_dir_all(dir.join("home")).unwrap();
            let bin = vec![dir.join("bin")];
            Bed(dir.clone(), Home(dir.join("home")), bin)
        }
        fn program(&self, name: &str, text: &str) {
            let p = self.0.join("bin").join(name);
            fs::write(&p, text).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fn mcp(&self) -> String {
            fs::read_to_string(self.1.path("mcp.json")).unwrap()
        }
        fn add(&self, id: &str) -> Result<String> {
            find(id)?.offer(&self.1, &self.2, false)?;
            find(id)?.add(&self.1, &self.2, &self.0, &Cancel::default())
        }
        fn files(&self) -> Vec<String> {
            let all = fs::read_dir(&self.1.0).unwrap().flatten();
            let mut v: Vec<_> = all.map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            v.retain(|n| n != "apps.lock");
            v.sort();
            v
        }
    }

    #[test]
    fn what_is_missing_is_said_before_anything_changes() {
        let b = Bed::new("missing");
        for (id, words) in [
            ("blender", &["uv, which starts the tool server", "docs.astral.sh/uv"][..]),
            ("hyperframes", &["Node.js 22.19 or newer", "nodejs.org", "ffmpeg", "- git"]),
            ("video-editing", &["ffmpeg, with ffprobe", "ffmpeg.org"]),
        ] {
            let e = b.add(id).unwrap_err();
            assert!(words.iter().all(|w| e.contains(w)) && e.contains("nothing was changed"), "{e}");
            assert!(!find(id).unwrap().is_on(&b.1));
        }
        b.program("node", "#!/bin/sh\necho v20.11.1\n");
        ["npx", "ffmpeg", "ffprobe", "git"].iter().for_each(|p| b.program(p, "#!/bin/sh\n"));
        let e = b.add("hyperframes").unwrap_err();
        assert!(e.contains("you have 20.11") && !e.contains("ffmpeg"), "{e}");
        b.program("node", "#!/bin/sh\necho v22.19.0\n");
        let q = find("HyperFrames").unwrap().offer(&b.1, &b.2, false).unwrap();
        for w in ["0.10.81", "media-use", "Apache-2.0", "not partners", "Without a TensorFactory key"] {
            assert!(q.detail.contains(w), "{w}: {}", q.detail);
        }
        assert_eq!(b.files(), Vec::<String>::new());
        assert!(find("maya").unwrap_err().contains("blender, hyperframes, video-editing"));
    }

    #[test]
    fn blender_goes_into_the_file_of_the_user_and_out_again() {
        let b = Bed::new("blender");
        b.program("uvx", SERVES);
        let app = find("blender").unwrap();
        let q = app.offer(&b.1, &b.2, true).unwrap();
        for w in ["outside Touchdown's sandbox", "2.7.1", "GPL-3.0", "not made by Blender", "cost money"] {
            assert!(q.detail.contains(w), "{w}: {}", q.detail);
        }
        // Files that people really have: their own spacing, other settings, no list, an empty list, a list in
        // text before the real one. Each comes back letter by letter.
        for old in [
            "{\"mcpServers\":{\"docs\":{\"command\":\"npx\",\"args\":[ \"-y\",\"x\" ]}}}",
            "{\n\t\"note\": \"\\\"mcpServers\\\": {\",\n\t\"mcpServers\" : {\n\t\t\"docs\": {\"url\": \"https://models.example.com/c\"}\n\t},\n\t\"n\": 1.50\n}\n",
            "{ \"mcpServers\": { } }",
        ] {
            fs::write(b.1.path("mcp.json"), old).unwrap();
            assert!(b.add("blender").unwrap().contains("install-addon"));
            assert!(app.is_on(&b.1));
            let v: Value = serde_json::from_str(&b.mcp()).unwrap();
            assert_eq!(v["mcpServers"]["blender"]["args"], json!(["mcp-for-blender@2.7.1"]));
            let list = crate::mcp::read(&b.1.path("mcp.json")).unwrap();
            assert_eq!(list.iter().filter(|s| s.name == "blender").count(), 1);
            assert!(app.offer(&b.1, &b.2, true).unwrap_err().contains("set up already"));
            assert!(app.remove(&b.1).unwrap().starts_with("Removed Blender."));
            assert_eq!(b.mcp(), old);
            assert!(!app.is_on(&b.1) && b.files() == ["mcp.json"]);
        }
        let started = fs::read_to_string(b.0.join("bin/started")).unwrap();
        assert_eq!(started.lines().next(), Some("mcp-for-blender@2.7.1 1"));
        // A file without the list gets one, and keeps the rest.
        fs::write(b.1.path("mcp.json"), "{\"a\": 1}").unwrap();
        b.add("blender").unwrap();
        app.remove(&b.1).unwrap();
        let v: Value = serde_json::from_str(&b.mcp()).unwrap();
        assert_eq!(v, json!({"a": 1, "mcpServers": {}}));
        // No file before, no file after.
        fs::remove_file(b.1.path("mcp.json")).unwrap();
        b.add("blender").unwrap();
        assert_eq!(fs::metadata(b.1.path("mcp.json")).unwrap().permissions().mode() & 0o777, 0o600);
        app.remove(&b.1).unwrap();
        assert_eq!(b.files(), Vec::<String>::new());
        assert!(app.remove(&b.1).unwrap_err().contains("is not set up"));
    }

    #[test]
    fn what_the_user_wrote_is_never_touched() {
        let b = Bed::new("theirs");
        b.program("uvx", SERVES);
        let (app, path) = (find("blender").unwrap(), b.1.path("mcp.json"));
        for (old, why) in [
            ("{\"mcpServers\": {\"blender\": {\"command\": \"x\"}}}", "already have"),
            ("{\"mcpServers\": {\"b3d\": {\"command\": \"uvx\", \"args\": [\"blender-mcp\"]}}}", "`b3d`"),
            ("{\"mcpServers\": {\"docs\": {}},}", "cannot be read"),
            ("{\"mcpServers\": []}", "cannot be read"),
            ("", "cannot be read"),
        ] {
            fs::write(&path, old).unwrap();
            let e = b.add("blender").unwrap_err();
            assert!(e.contains(why) && e.contains("nothing was changed"), "{e}");
            assert_eq!((b.mcp().as_str(), b.files().len()), (old, 1));
        }
        assert!(!b.0.join("bin/started").exists());

        // An entry that was changed after we wrote it belongs to the user. Others that came later stay too.
        fs::remove_file(&path).unwrap();
        b.add("blender").unwrap();
        let changed = b.mcp().replace("2.7.1", "2.8.0");
        fs::write(&path, &changed).unwrap();
        assert!(!app.is_on(&b.1));
        assert!(app.remove(&b.1).unwrap().contains("yours and stays: the tool server `blender`"));
        assert_eq!(b.mcp(), changed);
        fs::remove_file(&path).unwrap();
        b.add("blender").unwrap();
        let mut v: Value = serde_json::from_str(&b.mcp()).unwrap();
        v["mcpServers"]["later"] = json!({"command": "y"});
        fs::write(&path, v.to_string()).unwrap();
        app.remove(&b.1).unwrap();
        let v: Value = serde_json::from_str(&b.mcp()).unwrap();
        assert_eq!(v, json!({"mcpServers": {"later": {"command": "y"}}}));

        // A link to settings that are kept somewhere else stays one.
        fs::remove_file(&path).unwrap();
        fs::write(b.0.join("dotfile"), "{\"mcpServers\": {}}").unwrap();
        fs::set_permissions(b.0.join("dotfile"), fs::Permissions::from_mode(0o644)).unwrap();
        symlink(b.0.join("dotfile"), &path).unwrap();
        b.add("blender").unwrap();
        assert!(path.is_symlink() && fs::read_to_string(b.0.join("dotfile")).unwrap().contains("uvx"));
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o644);
        // Notes that cannot be read are kept, and nothing is guessed from them.
        fs::write(b.1.path(NOTES), "{").unwrap();
        assert!(app.remove(&b.1).unwrap_err().contains("cannot be read"));
        assert!(b.mcp().contains("uvx") && fs::read_to_string(b.1.path(NOTES)).unwrap() == "{");
    }

    #[test]
    fn a_server_that_does_not_start_leaves_nothing_behind() {
        let b = Bed::new("broken");
        b.program("uvx", "#!/bin/sh\nexit 3\n");
        let e = b.add("blender").unwrap_err();
        assert!(e.contains("Nothing was set up") && e.contains("online"), "{e}");
        assert_eq!(b.files(), Vec::<String>::new());
        // Esc does not wait for a slow download.
        b.program("uvx", "#!/bin/sh\nexec sleep 5\n");
        let cancel = Cancel::default();
        cancel.stop();
        let since = Instant::now();
        let e = find("blender").unwrap().add(&b.1, &b.2, &b.0, &cancel).unwrap_err();
        assert!(e.starts_with("Stopped") && since.elapsed() < Duration::from_secs(4), "{e}");
        assert_eq!(b.files(), Vec::<String>::new());
    }

    /// A project on this computer that stands in for the real one.
    fn project(b: &Bed, name: &str) -> (String, String) {
        let dir = b.0.join("project");
        for n in ["one", "two", "three"] {
            fs::create_dir_all(dir.join("skills").join(n).join("scripts")).unwrap();
            fs::write(dir.join("skills").join(n).join("SKILL.md"), format!("---\nname: {n}\n---\nDo {n}"))
                .unwrap();
            fs::write(dir.join("skills").join(n).join("scripts/a.mjs"), "x").unwrap();
        }
        fs::write(dir.join("large.bin"), "large").unwrap();
        let git = |args: &[&str]| {
            let mut c = crate::git::command(&dir);
            c.args(["-c", "user.name=t", "-c", "user.email=t@localhost"]).args(args);
            let o = c.output().unwrap();
            assert!(o.status.success(), "{args:?} {o:?}");
            String::from_utf8(o.stdout).unwrap().trim().to_string()
        };
        git(&["init", "-q"]);
        git(&["config", "uploadpack.allowFilter", "true"]);
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "a"]);
        git(&["tag", name]);
        (format!("file://{}", dir.display()), git(&["rev-parse", "HEAD"]))
    }

    #[test]
    fn skills_come_from_one_exact_version_and_go_again() {
        let b = Bed::new("skills");
        let (from, commit) = project(&b, "v1");
        let app = find("hyperframes").unwrap();
        let get =
            |commit: &str| fetch::pinned(&b.1, &from, "v1", commit, &["one", "two"], &Cancel::default());
        let e = get("0000000000000000000000000000000000000000").unwrap_err();
        assert!(e.contains("Nothing was set up") && e.contains(&commit), "{e}");
        assert_eq!(fs::read_dir(b.1.path("skills")).unwrap().count(), 0);

        let found = get(&commit).unwrap();
        let project = found.skills[0].folder.parent().unwrap().parent().unwrap();
        assert!(!project.join("large.bin").exists() && !project.join("skills/three").exists());
        assert!(variables(&b.1, true).is_empty());
        app.add_skills(&b.1, found).unwrap();
        let names = || skills::find(&b.1.path("skills")).into_iter().map(|k| k.name).collect::<Vec<_>>();
        assert_eq!(names(), ["one", "two"]);
        assert!(app.is_on(&b.1) && b.1.path("skills/two/scripts/a.mjs").exists());
        // Its program stays at the version that was agreed to.
        assert!(variables(&b.1, false).contains(&("HYPERFRAMES_STANDALONE_CLI_VERSION", "0.10.81")));
        assert_eq!(variables(&b.1, true).len(), variables(&b.1, false).len() + 1);

        // One that the user changed stays.
        fs::write(b.1.path("skills/two/mine.md"), "x").unwrap();
        fs::create_dir_all(b.1.path("skills/own")).unwrap();
        fs::write(b.1.path("skills/own/SKILL.md"), "---\nname: own\n---\n").unwrap();
        assert!(app.farewell(&b.1).unwrap().detail.contains("one, two"));
        assert!(app.remove(&b.1).unwrap().contains("yours and stays: the skill `two`"));
        assert_eq!(names(), ["own", "two"]);
        assert!(!app.is_on(&b.1) && variables(&b.1, true).is_empty());
    }

    #[test]
    fn a_skill_of_the_user_with_the_same_name_is_kept() {
        let b = Bed::new("same");
        ["ffmpeg", "ffprobe"].iter().for_each(|p| b.program(p, "#!/bin/sh\n"));
        let mine = b.1.path("skills/video-editing/SKILL.md");
        fs::create_dir_all(mine.parent().unwrap()).unwrap();
        fs::write(&mine, "---\nname: video-editing\n---\nmine").unwrap();
        assert!(b.add("video-editing").unwrap_err().contains("already have a skill `video-editing`"));
        assert!(fs::read_to_string(&mine).unwrap().ends_with("mine"));
        fs::remove_dir_all(mine.parent().unwrap()).unwrap();
        assert!(b.add("video-editing").unwrap().contains("/video-editing"));
        assert_eq!(fs::read_to_string(&mine).unwrap(), EDITING);
        let k = skills::find(&b.1.path("skills")).remove(0);
        assert!(k.name == "video-editing" && k.description.contains("ffmpeg"));
        find("Video editing").unwrap().remove(&b.1).unwrap();
        assert!(!mine.exists() && b.files() == ["skills"]);
    }

    /// Runs every command of our own skill, in its order, on clips made here. It needs the real ffmpeg.
    #[test]
    fn the_commands_of_the_editing_skill_work() {
        if program("ffmpeg", &places()).is_none() || program("ffprobe", &places()).is_none() {
            return eprintln!("skipped: no ffmpeg");
        }
        let b = Bed::new("ffmpeg");
        let run = |line: &str| {
            let o = Command::new("bash").args(["-ec", line]).current_dir(&b.0).output().unwrap();
            let text = String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned();
            assert!(o.status.success(), "{line}\n{text}");
            text
        };
        // Six seconds with a tone in seconds 0 to 2 and 3 to 6, a silent clip of another shape, and sounds.
        run("ffmpeg -v error -f lavfi -i testsrc=s=640x480:r=25:d=6 -f lavfi -i \"aevalsrc=0.5*sin(1200*t)*(lt(t\\,2)+gt(t\\,3)):d=6\" -shortest -pix_fmt yuv420p talk.mp4
             ffmpeg -v error -f lavfi -i testsrc2=s=360x640:r=24:d=2 -pix_fmt yuv420p silent.mp4
             ffmpeg -v error -f lavfi -i sine=f=600:d=2 voice.wav
             ffmpeg -v error -f lavfi -i sine=f=300:d=3 music.mp3");
        let can_draw = run("ffmpeg -hide_banner -filters 2>/dev/null").contains(" subtitles ");
        let mut said = String::new();
        let mut blocks = 0;
        for part in EDITING.split("```").skip(1).step_by(2) {
            if let Some(line) = part.strip_prefix("sh\n") {
                blocks += 1;
                if can_draw || !line.contains("captioned.mp4") {
                    said += &run(line);
                }
            } else {
                fs::write(b.0.join("edit/captions.srt"), part.trim_start()).unwrap();
            }
        }
        assert_eq!(blocks, 14);
        assert!(said.contains("silence_start: 2") && said.contains("silence_end: 3"), "{said}");
        let length = |f: &str| {
            let t = run(&format!("ffprobe -v error -show_entries format=duration -of csv=p=0 edit/{f}"));
            t.trim().parse::<f64>().unwrap()
        };
        for (f, long) in [
            ("part1.mp4", 4.0),
            ("joined.mp4", 6.0),
            ("with-track.mp4", 6.0),
            ("voiced.mp4", 6.0),
            ("music.mp4", 6.0),
            ("only-music.mp4", 2.0),
        ] {
            assert!((length(f) - long).abs() < 0.15, "{f}: {}", length(f));
        }
        let tracks = run("ffprobe -v error -show_entries stream=codec_name -of csv=p=0 edit/with-track.mp4");
        assert!(tracks.contains("mov_text") && tracks.contains("aac"), "{tracks}");
        if can_draw {
            // The caption changes the lower part of the picture, and only while it is shown.
            let near = run(
                "ffmpeg -hide_banner -ss 1 -i talk.mp4 -ss 1 -i edit/captioned.mp4 -frames:v 1 -filter_complex '[0:v]crop=640:120:0:360[a];[1:v]crop=640:120:0:360[b];[a][b]psnr' -f null - 2>&1 | grep average",
            );
            let far = run(
                "ffmpeg -hide_banner -ss 4 -i talk.mp4 -ss 4 -i edit/captioned.mp4 -frames:v 1 -filter_complex '[0:v]crop=640:120:0:360[a];[1:v]crop=640:120:0:360[b];[a][b]psnr' -f null - 2>&1 | grep average",
            );
            let score = |t: &str| {
                let x = t.split("average:").nth(1).unwrap().split_whitespace().next().unwrap();
                x.parse::<f64>().unwrap_or(99.0)
            };
            assert!(score(&near) + 5.0 < score(&far), "{near} {far}");
        }
    }
}
