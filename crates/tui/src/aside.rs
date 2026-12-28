//! Steps aside for another program: the user's editor, or the shell after Ctrl+Z.

use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Whoever holds it reads the keyboard.
#[derive(Default)]
pub struct Keyboard {
    wanted: AtomicBool,
    turn: Mutex<()>,
}

impl Keyboard {
    /// Calls `read` again and again, except while somebody else has the keyboard. Ends when it says false.
    pub fn read_with(&self, mut read: impl FnMut() -> bool) {
        loop {
            {
                let _turn = self.turn.lock();
                while !self.wanted.load(SeqCst) {
                    if !read() {
                        return;
                    }
                }
            }
            while self.wanted.load(SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    /// Waits until nobody reads any more. `wake` ends a `read` that waits for a key.
    pub fn take(&self, wake: impl FnOnce()) -> Taken<'_> {
        self.wanted.store(true, SeqCst);
        wake();
        Taken { of: self, _turn: self.turn.lock().unwrap_or_else(PoisonError::into_inner) }
    }
}

pub struct Taken<'a> {
    of: &'a Keyboard,
    _turn: MutexGuard<'a, ()>,
}

impl Drop for Taken<'_> {
    fn drop(&mut self) {
        self.of.wanted.store(false, SeqCst);
    }
}

/// A folder that only the user can open. Editors put their own copies beside the file, so all of it goes.
struct Folder(PathBuf);

impl Folder {
    fn new() -> io::Result<Folder> {
        use std::hash::{BuildHasher, Hasher, RandomState};
        let name = format!("touchdown-{:016x}", RandomState::new().build_hasher().finish());
        let dir = std::env::temp_dir().join(name);
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
        Ok(Folder(dir))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The user's editor, as git and others find it.
pub fn editor(env: impl Fn(&str) -> Option<String>) -> Result<String, String> {
    ["VISUAL", "EDITOR"].iter().filter_map(|k| env(k)).find(|v| !v.trim().is_empty()).ok_or(
        "No editor is set. Put one into your shell's settings and start again, for example: export EDITOR=nano, or export VISUAL=\"code --wait\""
            .into(),
    )
}

/// Opens the text in the editor and returns it when the editor ends.
pub fn write_in(editor: &str, text: &str) -> Result<String, String> {
    let failed = |e: io::Error| format!("The editor could not open the message: {e}");
    let dir = Folder::new().map_err(failed)?;
    let file = dir.0.join("message.md");
    let mut f =
        fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&file).map_err(failed)?;
    io::Write::write_all(&mut f, text.as_bytes()).map_err(failed)?;
    drop(f);
    let mut cmd = Command::new("/bin/sh");
    // The value may have arguments, such as `code --wait`.
    cmd.args(["-c", &format!("{editor} \"$1\""), "editor"]).arg(&file);
    // What this program does not hear, its children would not hear either.
    unsafe {
        cmd.pre_exec(|| {
            for s in KEYS {
                libc::signal(s, libc::SIG_DFL);
            }
            Ok(())
        });
    }
    let began = Instant::now();
    let end = cmd.status().map_err(failed)?;
    if !end.success() {
        return Err(format!("`{editor}` ended with an error ({end}). Your message is as it was."));
    }
    let new =
        fs::read(&file).map_err(|_| "The editor left no file. Your message is as it was.".to_string())?;
    let new = String::from_utf8_lossy(&new).replace("\r\n", "\n");
    let new = new.trim_end_matches('\n');
    if new == text.trim_end_matches('\n') && began.elapsed() < Duration::from_secs(1) {
        return Err(format!(
            "`{editor}` ended at once and changed nothing. An editor with a window of its own must be told to wait, for example: export VISUAL=\"code --wait\""
        ));
    }
    Ok(new.into())
}

const KEYS: [i32; 2] = [libc::SIGINT, libc::SIGQUIT];

/// Without raw mode, Ctrl+C is a signal to everything in the window. While this lives it does not end this
/// program: it is meant for the other one.
pub struct Deaf([libc::sighandler_t; 2]);

impl Deaf {
    pub fn now() -> Deaf {
        Deaf(KEYS.map(|s| unsafe { libc::signal(s, libc::SIG_IGN) }))
    }
}

impl Drop for Deaf {
    fn drop(&mut self) {
        for (s, before) in KEYS.iter().zip(self.0) {
            unsafe { libc::signal(*s, before) };
        }
    }
}

/// Stops this program and what belongs to it in the shell, such as a launcher, until `fg`. Commands of the
/// agent have groups of their own and go on. Returns false when there is no shell to go back to: then the
/// system ignores it.
pub fn suspend() -> bool {
    static BACK: AtomicBool = AtomicBool::new(false);
    extern "C" fn on(_: i32) {
        BACK.store(true, SeqCst);
    }
    BACK.store(false, SeqCst);
    unsafe {
        let before = libc::signal(libc::SIGCONT, on as *const () as usize);
        libc::kill(0, libc::SIGTSTP);
        // Another thread may be the one that gets the signal, and it takes a moment until all stand still.
        std::thread::sleep(Duration::from_millis(100));
        libc::signal(libc::SIGCONT, before);
    }
    BACK.load(SeqCst)
}

/// How the terminal treats keys and lines, to bring it back when a program has left it in disorder.
pub struct Lines(Option<libc::termios>);

impl Lines {
    pub fn now() -> Lines {
        let mut t = std::mem::MaybeUninit::uninit();
        Lines((unsafe { libc::tcgetattr(0, t.as_mut_ptr()) } == 0).then(|| unsafe { t.assume_init() }))
    }

    pub fn bring_back(&self) {
        if let Some(t) = &self.0 {
            unsafe { libc::tcsetattr(0, libc::TCSANOW, t) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, mpsc};

    #[test]
    fn nobody_else_reads_keys_while_another_program_has_them() {
        let keys = Arc::new(Keyboard::default());
        let (press, pressed) = mpsc::channel::<u32>();
        let (tx, seen) = mpsc::channel();
        let theirs = keys.clone();
        let reader = std::thread::spawn(move || {
            theirs.read_with(|| pressed.recv().is_ok_and(|k| tx.send(k).is_ok()));
        });
        press.send(1).unwrap();
        assert_eq!(seen.recv_timeout(Duration::from_secs(10)), Ok(1));
        for round in 0..20 {
            let taken = keys.take(|| press.send(0).unwrap());
            // At most what woke it.
            assert!(seen.try_iter().all(|k| k == 0));
            press.send(100 + round).unwrap();
            assert!(seen.recv_timeout(Duration::from_millis(10)).is_err());
            drop(taken);
            while seen.recv_timeout(Duration::from_secs(10)).unwrap() != 100 + round {}
        }
        drop(press);
        reader.join().unwrap();
    }

    #[test]
    fn finds_the_editor() {
        let with = |v: Option<&str>, e: Option<&str>| {
            editor(|k| if k == "VISUAL" { v } else { e }.map(String::from))
        };
        assert_eq!(with(Some("code --wait"), Some("vi")).unwrap(), "code --wait");
        assert_eq!(with(Some(" "), Some("vi")).unwrap(), "vi");
        assert!(with(None, None).unwrap_err().contains("export EDITOR=nano"));
    }

    /// An editor that is a script, and a place where it can leave what it saw.
    fn try_out(name: &str, script: &str, text: &str) -> (Result<String, String>, String) {
        let dir = std::env::temp_dir().join(format!("td-aside {name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("ed"), script).unwrap();
        let seen = dir.join("seen");
        // With a space in its path and an argument before the file.
        let r = write_in(&format!("/bin/sh '{}' '{}'", dir.join("ed").display(), seen.display()), text);
        let seen = fs::read_to_string(seen).unwrap_or_default();
        fs::remove_dir_all(&dir).unwrap();
        (r, seen)
    }

    const LOOK: &str = "echo \"$2\" > \"$1\"; ls -l \"$2\" | cut -c1-10 >> \"$1\"; ls -ld \"$(dirname \"$2\")\" | cut -c1-10 >> \"$1\"\n";

    #[test]
    fn a_message_from_the_editor() {
        let script = format!("{LOOK}cp \"$2\" \"$2~\"\nprintf 'more\\r\\nlines\\n\\n' >> \"$2\"");
        let (r, seen) = try_out("good", &script, "old \"$(id)\" ");
        assert_eq!(r.unwrap(), "old \"$(id)\" more\nlines");
        let seen: Vec<&str> = seen.lines().collect();
        assert_eq!(seen[1..], ["-rw-------", "drwx------"], "private");
        // Also gone: the copy that the editor made.
        assert!(!std::path::Path::new(seen[0]).parent().unwrap().exists());
    }

    #[test]
    fn an_editor_that_fails_changes_nothing_and_leaves_nothing() {
        for (name, script, words) in [
            ("bad", "echo new > \"$2\"; exit 3", "exit status: 3"),
            // Some shells say SIGKILL here and others 137.
            ("crash", "echo new > \"$2\"; kill -9 $$", "ended with an error"),
            ("lost", "rm \"$2\"", "left no file"),
            ("window", "true", "code --wait"),
        ] {
            let (r, seen) = try_out(name, &format!("{LOOK}{script}"), "old");
            let e = r.unwrap_err();
            assert!(e.contains(words), "{name}: {e}");
            assert!(!std::path::Path::new(seen.lines().next().unwrap()).parent().unwrap().exists());
        }
        assert!(write_in("/no/such/editor", "old").unwrap_err().contains("127"));
    }
}
