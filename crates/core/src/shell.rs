//! Runs a program with a time limit and bounded output.

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use touchdown_models::Cancel;

/// What people type to start this program. Who used `npx` has no `touchdown`, and then only the long form works.
pub fn own_command() -> &'static str {
    match on_path(&std::env::var_os("PATH").unwrap_or_default()) {
        true => "touchdown",
        false => "npx @deepvariance/touchdown",
    }
}

fn on_path(path: &std::ffi::OsStr) -> bool {
    std::env::split_paths(path).any(|dir| {
        // npx and npm scripts add such folders only for the program that they start.
        dir.is_absolute() && !dir.ends_with("node_modules/.bin") && runs(&dir.join("touchdown"))
    })
}

#[cfg(unix)]
fn runs(p: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn runs(p: &std::path::Path) -> bool {
    p.is_file()
}

const KEEP_START: usize = 12_000;
const KEEP_END: usize = 24_000;
/// Test results can stand anywhere in a long output.
const KEEP_WHOLE: usize = 8_000_000;

pub struct Output {
    /// The start and the end, if it is long.
    pub text: String,
    /// All of it, or `None` if even that is too long.
    pub whole: Option<String>,
    /// `None` when it was stopped.
    pub code: Option<i32>,
    pub timed_out: bool,
    pub took: Duration,
}

#[derive(Default)]
struct Kept {
    start: Vec<u8>,
    end: Vec<u8>,
    dropped: usize,
    whole: Vec<u8>,
    /// There was more than `whole`.
    more: bool,
}

impl Kept {
    fn push(&mut self, mut b: &[u8]) {
        self.more |= self.whole.len() + b.len() > KEEP_WHOLE;
        if self.more {
            self.whole = vec![];
        } else {
            self.whole.extend_from_slice(b);
        }
        let room = KEEP_START.saturating_sub(self.start.len()).min(b.len());
        self.start.extend_from_slice(&b[..room]);
        b = &b[room..];
        self.end.extend_from_slice(b);
        if self.end.len() > KEEP_END * 2 {
            let cut = self.end.len() - KEEP_END;
            self.end.drain(..cut);
            self.dropped += cut;
        }
    }

    fn text(&self) -> String {
        let cut = self.end.len().saturating_sub(KEEP_END);
        let (start, end) = (String::from_utf8_lossy(&self.start), String::from_utf8_lossy(&self.end[cut..]));
        match self.dropped + cut {
            0 => format!("{start}{end}"),
            n => format!("{start}\n… {n} characters left out …\n{end}"),
        }
    }
}

/// A program and everything that it starts, in a process group of its own.
///
/// The group belongs to a small watcher, which waits on a pipe that only this program holds open. If this
/// program is killed or crashes, the pipe closes, and the watcher ends the group it is in. That can be no
/// other one: as long as the watcher is there, and until it is waited for here, nobody else gets its number.
pub(crate) struct Group {
    watcher: Child,
    _open: std::io::PipeWriter,
}

/// Commands sometimes end their own group politely, and that must not end the watcher first.
const WATCH: &str = "trap '' HUP INT QUIT TERM USR1 USR2; read -r _; kill -9 0";

impl Group {
    pub(crate) fn spawn(cmd: &mut Command) -> std::io::Result<(Child, Group)> {
        let (closed, _open) = std::io::pipe()?;
        let mut w = Command::new("/bin/sh");
        w.args(["-c", WATCH]).env_clear().current_dir("/");
        w.stdin(closed).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut w, 0);
        let group = Group { watcher: w.spawn()?, _open };
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(cmd, group.watcher.id() as i32);
        Ok((cmd.spawn()?, group))
    }

    fn stop(&self) {
        #[cfg(unix)]
        unsafe {
            libc::killpg(self.watcher.id() as i32, libc::SIGKILL);
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.stop();
        let _ = self.watcher.kill();
        let _ = self.watcher.wait();
    }
}

/// Runs `cmd` in its own process group, so stopping it also stops what it started.
pub fn run(
    mut cmd: Command,
    stdin: Option<Vec<u8>>,
    timeout: Duration,
    cancel: &Cancel,
    on_line: &mut dyn FnMut(&str),
) -> std::io::Result<Output> {
    let started = Instant::now();
    let (mut reader, writer) = std::io::pipe()?;
    cmd.stdout(writer.try_clone()?).stderr(writer);
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() });
    let (mut child, group) = Group::spawn(&mut cmd)?;
    // Holds the write end of the pipe; the reader would never finish otherwise.
    drop(cmd);
    if let (Some(bytes), Some(mut pipe)) = (stdin, child.stdin.take()) {
        std::thread::spawn(move || pipe.write_all(&bytes));
    }
    let kept = Arc::new(Mutex::new(Kept::default()));
    let sink = kept.clone();
    let reading = std::thread::spawn(move || {
        let mut buf = [0; 16 * 1024];
        while let Ok(n @ 1..) = reader.read(&mut buf) {
            sink.lock().unwrap().push(&buf[..n]);
        }
    });
    let mut timed_out = false;
    let mut shown = Instant::now();
    let mut pause = 1;
    let code = loop {
        if let Some(status) = child.try_wait()? {
            break status.code();
        }
        timed_out = started.elapsed() > timeout;
        if timed_out || cancel.is_stopped() {
            group.stop();
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        if shown.elapsed() > Duration::from_millis(300) {
            shown = Instant::now();
            let text = {
                let k = kept.lock().unwrap();
                String::from_utf8_lossy(if k.end.is_empty() { &k.start } else { &k.end }).into_owned()
            };
            if let Some(l) = text.lines().rev().find(|l| !l.trim().is_empty()) {
                on_line(l);
            }
        }
        std::thread::sleep(Duration::from_millis(pause));
        pause = (pause * 2).min(25);
    };
    // A background program may still hold the pipe; give it a moment to say something.
    let wait = Instant::now();
    while !reading.is_finished() && wait.elapsed() < Duration::from_millis(300) {
        std::thread::sleep(Duration::from_millis(2));
    }
    // Also when nothing holds the pipe: a program that writes to a file would go on unseen.
    drop(group);
    let kept = std::mem::take(&mut *kept.lock().unwrap());
    let whole = (!kept.more).then(|| String::from_utf8_lossy(&kept.whole).into_owned());
    Ok(Output { text: kept.text(), whole, code, timed_out, took: started.elapsed() })
}

/// Removes colours and progress-bar rewrites, which only cost tokens.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                Some('[') => while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
                Some(']') => while chars.next().is_some_and(|c| c != '\x07' && c != '\\') {},
                _ => {}
            },
            '\r' if chars.peek() == Some(&'\n') => {}
            '\r' => out.truncate(out.rfind('\n').map_or(0, |i| i + 1)),
            '\n' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_command_for_people_who_used_npx() {
        use std::os::unix::fs::PermissionsExt;
        let top = std::env::temp_dir().join(format!("td-own-command-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let (npx, bin) = (top.join("_npx/1/node_modules/.bin"), top.join("bin"));
        for d in [&npx, &bin] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("touchdown"), "").unwrap();
        }
        let mode = |d: &std::path::Path, m| {
            std::fs::set_permissions(d.join("touchdown"), std::fs::Permissions::from_mode(m)).unwrap()
        };
        mode(&npx, 0o755);
        mode(&bin, 0o644);
        let path = std::env::join_paths([&npx, &bin]).unwrap();
        assert!(!on_path(&path) && !on_path("".as_ref()) && !on_path(".".as_ref()));
        mode(&bin, 0o755);
        assert!(on_path(&path));
        std::fs::remove_dir_all(&top).unwrap();
    }

    fn sh(s: &str, ms: u64) -> Output {
        let mut c = Command::new("sh");
        c.args(["-c", s]);
        run(c, None, Duration::from_millis(ms), &Cancel::default(), &mut |_| {}).unwrap()
    }

    fn there(pid: &str) -> bool {
        let o = Command::new("ps").args(["-o", "stat=", "-p", pid]).output().unwrap();
        // One that ended but was not waited for yet is gone as well.
        !matches!(String::from_utf8_lossy(&o.stdout).trim().chars().next(), None | Some('Z'))
    }

    #[test]
    fn commands_end_with_this_program_and_nothing_else_does() {
        use std::io::BufRead;
        // Not ours: a group of its own, as anything else on this computer.
        let mut other = Command::new("sleep");
        std::os::unix::process::CommandExt::process_group(&mut other, 0);
        let mut other = other.arg("30").spawn().unwrap();
        let start = |line: &str| {
            let mut c = Command::new("sh");
            let (mut child, group) = Group::spawn(c.args(["-c", line]).stdout(Stdio::piped())).unwrap();
            let mut pids = String::new();
            std::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut pids).unwrap();
            let mut pids: Vec<String> = pids.split_whitespace().map(String::from).collect();
            pids.push(child.id().to_string());
            (child, group, pids)
        };
        // It ignores a polite request, also from the command itself, and so does what it started.
        let line = "trap '' HUP TERM; sleep 30 & a=$!; (trap '' TERM; exec sleep 30) & sleep 0.3; kill 0; echo $a $!; wait";
        let (mut child, mut group, pids) = start(line);
        assert_eq!((pids.len(), there(&pids[1]), there(&pids[2])), (3, true, true));
        assert!(group.watcher.try_wait().unwrap().is_none());
        // What the system does when this program is gone, however it went: it closes the pipe.
        group._open = std::io::pipe().unwrap().1;
        let end = Instant::now() + Duration::from_secs(10);
        while child.try_wait().unwrap().is_none() || pids.iter().any(|p| there(p)) {
            assert!(Instant::now() < end, "{pids:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
        // Until the watcher is waited for, its number belongs to nobody else.
        let id = group.watcher.id().to_string();
        let o = Command::new("ps").args(["-o", "pid=", "-p", &id]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), id);
        drop(group);
        // Without an accident everything ends with the group, the watcher too.
        let (mut child, group, pids) = start("sleep 30 & echo $!; wait");
        let id = group.watcher.id().to_string();
        drop(group);
        child.wait().unwrap();
        assert!(!there(&id));
        // What the command started is dead too, but it is the system that takes it off the list.
        let end = Instant::now() + Duration::from_secs(10);
        while pids.iter().any(|p| there(p)) {
            assert!(Instant::now() < end, "{pids:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(other.try_wait().unwrap().is_none());
        other.kill().unwrap();
        other.wait().unwrap();
    }

    #[test]
    fn collects_limits_and_stops() {
        let o = sh("echo a; echo b >&2; exit 3", 5000);
        assert_eq!((o.text.as_str(), o.code), ("a\nb\n", Some(3)));
        let o = sh("sleep 5", 200);
        assert!(o.timed_out && o.took < Duration::from_secs(2));
        let o = sh("yes | head -c 1000000", 5000);
        assert!(o.text.len() < 40_000 && o.text.contains("left out"));
        assert_eq!(o.whole.unwrap().len(), 1_000_000);
        let o = sh("yes | head -c 9000000", 5000);
        assert!(o.whole.is_none() && o.text.len() < 40_000);
        let o = sh("sleep 30 & echo started", 5000);
        assert!(o.text.contains("started") && o.took < Duration::from_secs(2));
        assert_eq!(plain("\x1b[31mred\x1b[0m\n10%\r20%\rdone\r\n"), "red\ndone\n");
    }
}
