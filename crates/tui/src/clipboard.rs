//! Reads a picture from the clipboard, with programs that the system has. It comes through a pipe, so no
//! file is written.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use touchdown_models::Cancel;

/// The largest picture that is read. It is made smaller before it is sent.
const MOST: usize = 40 << 20;
/// macOS may ask the user first, so this is longer than any copying takes.
const WAIT: Duration = Duration::from_secs(20);
const TYPES: [&str; 3] = ["image/png", "image/jpeg", "image/webp"];
const NONE: &str = "There is no picture on the clipboard. Ctrl+V is only for pictures; paste text as usual.";
const FAR: &str = "Over SSH, Touchdown cannot reach the clipboard of your computer. Copy the picture to this machine and add it with @file.";

/// Answers with a word on the first line: `picture` and its bytes, `file` and a path, or `none`.
/// A copied file also offers its icon as a picture, so files come first.
const MAC: &str = r#"
ObjC.import("AppKit");
function run() {
  const board = $.NSPasteboard.generalPasteboard, out = $.NSFileHandle.fileHandleWithStandardOutput;
  const has = t => board.types.containsObject(t);
  const say = s => out.writeData($(s + "\n").dataUsingEncoding($.NSUTF8StringEncoding));
  if (has("public.file-url")) {
    say("file");
    say($.NSURL.URLWithString(board.stringForType("public.file-url")).path.js);
    return;
  }
  const same = ["public.png", "public.jpeg"].find(has);
  let data = same ? board.dataForType(same) : null;
  if (!same && has("public.tiff")) {
    data = $.NSBitmapImageRep.imageRepWithData(board.dataForType("public.tiff")).representationUsingTypeProperties(4, $());
  }
  if (!data || data.isNil()) return say("none");
  say("picture");
  out.writeData(data);
}
"#;

/// Where the program runs, and so how to reach a clipboard.
#[derive(Clone, Default)]
pub struct Desk {
    mac: bool,
    far: bool,
    wayland: bool,
    x11: bool,
    /// A folder with stand-ins for the system's programs, in tests.
    stand_ins: Option<PathBuf>,
}

#[derive(Debug, PartialEq)]
enum Fail {
    Missing,
    /// It ended with an error, which is also how these programs say that there is nothing.
    Error,
    Slow,
    Large,
    Stopped,
}

impl Fail {
    fn words(self) -> String {
        match self {
            Fail::Missing | Fail::Error => {
                "The clipboard could not be read. Add the picture with @file.".into()
            }
            Fail::Slow => format!("The clipboard gave no answer in {} seconds.", WAIT.as_secs()),
            Fail::Large => format!("That picture is larger than {} MB.", MOST >> 20),
            Fail::Stopped => String::new(),
        }
    }
}

impl Desk {
    pub fn here() -> Desk {
        let has = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
        Desk {
            mac: cfg!(target_os = "macos"),
            far: has("SSH_TTY") || has("SSH_CONNECTION"),
            wayland: has("WAYLAND_DISPLAY"),
            x11: has("DISPLAY"),
            stand_ins: None,
        }
    }

    /// The bytes of the picture, or what to tell the user.
    pub fn picture(&self, cancel: &Cancel) -> Result<Vec<u8>, String> {
        match self {
            Desk { far: true, .. } => Err(FAR.into()),
            Desk { mac: true, .. } => self.read_mac(cancel),
            _ => self.read_linux(cancel),
        }
    }

    fn read_mac(&self, cancel: &Cancel) -> Result<Vec<u8>, String> {
        let args = ["-l", "JavaScript", "-e", MAC];
        let mut out = self.run("/usr/bin/osascript", &args, cancel, WAIT).map_err(Fail::words)?;
        let line = out.iter().position(|b| *b == b'\n').unwrap_or(out.len());
        let rest = out.split_off((line + 1).min(out.len()));
        match &out[..line] {
            b"picture" => Ok(rest),
            b"none" => Err(NONE.into()),
            b"file" => {
                let path = PathBuf::from(String::from_utf8_lossy(&rest).trim_end_matches('\n'));
                match std::fs::metadata(&path) {
                    Ok(m) if m.is_file() && m.len() > MOST as u64 => Err(Fail::Large.words()),
                    Ok(m) if m.is_file() => std::fs::read(&path).map_err(|_| Fail::Error.words()),
                    _ => Err(NONE.into()),
                }
            }
            _ => Err(Fail::Error.words()),
        }
    }

    fn read_linux(&self, cancel: &Cancel) -> Result<Vec<u8>, String> {
        type Way = (bool, &'static str, &'static str, &'static [&'static str], &'static [&'static str]);
        let ways: [Way; 2] = [
            (self.wayland, "wl-paste", "wl-clipboard", &["--list-types"], &["--no-newline", "--type"]),
            (
                self.x11,
                "xclip",
                "xclip",
                &["-selection", "clipboard", "-o", "-t", "TARGETS"],
                &["-selection", "clipboard", "-o", "-t"],
            ),
        ];
        let mut install = None;
        for (_, program, package, list, get) in ways.into_iter().filter(|w| w.0) {
            let types = match self.run(program, list, cancel, WAIT) {
                Ok(t) => t,
                Err(Fail::Missing) => {
                    install = install.or(Some(package));
                    continue;
                }
                Err(Fail::Error) => return Err(NONE.into()),
                Err(f) => return Err(f.words()),
            };
            let types = String::from_utf8_lossy(&types);
            let Some(kind) = TYPES.iter().find(|k| types.lines().any(|l| l.trim() == **k)) else {
                return Err(NONE.into());
            };
            return self.run(program, &[get, &[*kind]].concat(), cancel, WAIT).map_err(Fail::words);
        }
        Err(match install {
            Some(package) => format!("To paste pictures, install {package} with your package manager."),
            None => "There is no desktop here with a clipboard. Add the picture with @file.".into(),
        })
    }

    fn run(&self, program: &str, args: &[&str], cancel: &Cancel, wait: Duration) -> Result<Vec<u8>, Fail> {
        let mut c = match &self.stand_ins {
            None => Command::new(program),
            Some(dir) => {
                let script = dir.join(program.rsplit('/').next().unwrap_or(program));
                if !script.exists() {
                    return Err(Fail::Missing);
                }
                let mut c = Command::new("/bin/sh");
                c.arg(script);
                c
            }
        };
        c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        // A group of its own, so that stopping it also stops what it started.
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
        let mut child = c.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Fail::Missing,
            _ => Fail::Error,
        })?;
        let out = child.stdout.take().expect("piped");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut b = vec![];
            let r = out.take(MOST as u64 + 1).read_to_end(&mut b);
            let _ = tx.send(r.map(|_| b));
        });
        let end = Instant::now() + wait;
        let got = loop {
            match rx.recv_timeout(Duration::from_millis(20)) {
                Ok(Ok(b)) if b.len() > MOST => break Err(Fail::Large),
                Ok(Ok(b)) => break Ok(b),
                _ if cancel.is_stopped() => break Err(Fail::Stopped),
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < end => {}
                Err(mpsc::RecvTimeoutError::Timeout) => break Err(Fail::Slow),
                _ => break Err(Fail::Error),
            }
        };
        if got.is_err() {
            unsafe { libc::killpg(child.id() as i32, libc::SIGKILL) };
        }
        let ended = child.wait();
        match got {
            Ok(_) if !ended.is_ok_and(|s| s.success()) => Err(Fail::Error),
            got => got,
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::path::Path;

    /// A desk whose programs are these scripts. The real clipboard is never touched.
    pub fn desk(dir: &Path, system: &str, scripts: &[(&str, &str)]) -> Desk {
        let bin = dir.join("bin");
        let _ = std::fs::remove_dir_all(&bin);
        std::fs::create_dir_all(&bin).unwrap();
        for (name, text) in scripts {
            std::fs::write(bin.join(name), text).unwrap();
        }
        let is = |s: &str| system.split(' ').any(|x| x == s);
        Desk { mac: is("mac"), far: is("ssh"), wayland: is("wayland"), x11: is("x11"), stand_ins: Some(bin) }
    }

    #[test]
    fn reads_a_picture_from_every_system() {
        let dir = std::env::temp_dir().join(format!("td-clip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a b.png");
        std::fs::write(&file, "from a file").unwrap();
        let read = |system: &str, scripts: &[(&str, &str)]| {
            desk(&dir, system, scripts).picture(&Cancel::default()).map(|b| String::from_utf8(b).unwrap())
        };
        // Bytes stay as they are, also a line end at the end.
        let mac = "[ \"$1 $2\" = '-l JavaScript' ] && printf 'picture\\nraw\\n\\n'";
        assert_eq!(read("mac", &[("osascript", mac)]).unwrap(), "raw\n\n");
        let copied = format!("printf 'file\\n{}\\n'", file.display());
        assert_eq!(read("mac", &[("osascript", &copied)]).unwrap(), "from a file");
        for nothing in ["echo none", "printf 'file\\n/\\n'"] {
            assert_eq!(read("mac", &[("osascript", nothing)]).unwrap_err(), NONE);
        }
        assert!(read("mac", &[("osascript", "exit 1")]).unwrap_err().contains("could not be read"));

        let wl = "case \"$*\" in --list-types) printf 'text/html\\nimage/webp\\nimage/png\\n';; '--no-newline --type image/png') printf way;; *) exit 9;; esac";
        let x = "case \"$*\" in '-selection clipboard -o -t TARGETS') printf 'TARGETS\\nimage/jpeg\\n';; '-selection clipboard -o -t image/jpeg') printf ex;; *) exit 9;; esac";
        assert_eq!(read("wayland x11", &[("wl-paste", wl), ("xclip", x)]).unwrap(), "way");
        assert_eq!(read("x11", &[("wl-paste", wl), ("xclip", x)]).unwrap(), "ex");
        assert_eq!(read("wayland x11", &[("xclip", x)]).unwrap(), "ex");
        assert_eq!(read("wayland", &[("wl-paste", "echo text/plain")]).unwrap_err(), NONE);
        // Both programs end with an error when the clipboard is empty.
        assert_eq!(read("x11", &[("xclip", "exit 1")]).unwrap_err(), NONE);

        assert!(read("wayland x11", &[]).unwrap_err().contains("install wl-clipboard "));
        assert!(read("x11", &[]).unwrap_err().contains("install xclip "));
        assert!(read("", &[]).unwrap_err().contains("@file"));
        // Over SSH the clipboard here would be the wrong one.
        assert_eq!(read("ssh mac", &[("osascript", mac)]).unwrap_err(), FAR);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_clipboard_that_hangs_or_floods_is_stopped() {
        let dir = std::env::temp_dir().join(format!("td-clip-slow-{}", std::process::id()));
        let d = desk(&dir, "x11", &[("hang", "sleep 30 & wait"), ("flood", "cat /dev/zero")]);
        let (from, c) = (Instant::now(), Cancel::default());
        assert_eq!(d.run("hang", &[], &c, Duration::from_millis(100)), Err(Fail::Slow));
        assert_eq!(d.run("flood", &[], &c, WAIT), Err(Fail::Large));
        c.stop();
        assert_eq!(d.run("hang", &[], &c, WAIT), Err(Fail::Stopped));
        assert!(from.elapsed() < Duration::from_secs(10));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
