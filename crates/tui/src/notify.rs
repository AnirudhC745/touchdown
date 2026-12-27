//! Tells a user who looks elsewhere that something happened: a notification from the terminal where it can
//! make one, and the bell everywhere else.

use std::process::{Command, Stdio};

/// What this terminal understands.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Way {
    #[default]
    Bell,
    /// Nothing: this one makes its own message from the state that it gets, see `status`.
    Own,
    /// `OSC 9`: iTerm2, Ghostty, WezTerm and Warp.
    Nine,
    /// `OSC 99`: kitty.
    Kitty,
    /// `OSC 99` as in kitty, and the bell, which older versions of VS Code need. By default the bell only
    /// marks the tab there, so there is still one message.
    Code,
    /// `OSC 777`: foot and Konsole.
    Urxvt,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Terminal {
    way: Way,
    /// The pane, when tmux is in between. Which terminal shows it can change at any time.
    pane: Option<String>,
}

impl Terminal {
    pub fn here() -> Terminal {
        Terminal::from(|k| std::env::var(k).unwrap_or_default())
    }

    pub fn from(env: impl Fn(&str) -> String) -> Terminal {
        let has = |k: &str| !env(k).is_empty();
        let mut t = Terminal::default();
        if has("TMUX") {
            t.pane = Some(env("TMUX_PANE"));
            return t;
        }
        if crate::status::zellij_shows_it(&env) {
            t.way = Way::Own;
            return t;
        }
        // These pass on the bell; what else they pass on depends on their version.
        if has("ZELLIJ") || has("STY") {
            return t;
        }
        // `TERM` first: a terminal that was started from another one keeps that one's other variables.
        t.way = match (by_name(&env("TERM")), env("TERM_PROGRAM").as_str()) {
            (Some(w), _) => w,
            (_, "iTerm.app" | "ghostty" | "WezTerm" | "WarpTerminal") => Way::Nine,
            (_, "vscode") => Way::Code,
            // Also over SSH, where iTerm2 passes this one on.
            (_, "") if env("LC_TERMINAL") == "iTerm2" => Way::Nine,
            (_, "") if has("KONSOLE_VERSION") => Way::Urxvt,
            _ => Way::Bell,
        };
        t
    }

    /// Whether another program has to be asked first, which must not hold up the screen.
    pub fn is_slow(&self) -> bool {
        self.pane.is_some()
    }

    /// The code that shows these words.
    pub fn code(&self, words: &str) -> String {
        let Some(pane) = &self.pane else { return code(self.way, words) };
        let ask = "#{allow-passthrough}|#{window_active}|#{client_termtype} #{client_termname}";
        let out = Command::new("tmux")
            .args(["display-message", "-p", "-t", pane, ask])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        through_tmux(&out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default(), words)
    }
}

fn by_name(name: &str) -> Option<Way> {
    let n = name.to_lowercase();
    let has = |all: &[&str]| all.iter().any(|x| n.contains(x));
    match () {
        _ if has(&["kitty"]) => Some(Way::Kitty),
        _ if has(&["iterm2", "ghostty", "wezterm"]) => Some(Way::Nine),
        _ if n.split([' ', '(', '-']).any(|w| w == "foot") => Some(Way::Urxvt),
        _ => None,
    }
}

fn code(way: Way, words: &str) -> String {
    match way {
        Way::Bell => "\x07".into(),
        Way::Own => String::new(),
        Way::Nine => format!("\x1b]9;{words}\x1b\\"),
        // With the same name, a newer message takes the place of the old one.
        Way::Kitty => format!("\x1b]99;i=touchdown;{words}\x1b\\"),
        Way::Code => format!("\x1b]99;i=touchdown;{words}\x1b\\\x07"),
        Way::Urxvt => format!("\x1b]777;notify;Touchdown;{words}\x1b\\"),
    }
}

/// tmux lets codes through only when the user allowed it, and with `on` only from a window that is shown.
/// It handles the bell itself: it marks the window and rings the terminal.
fn through_tmux(answer: &str, words: &str) -> String {
    let mut parts = answer.trim().splitn(3, '|');
    let (allowed, active, client) = (parts.next(), parts.next(), parts.next().unwrap_or(""));
    match by_name(client) {
        Some(way) if allowed == Some("all") || allowed == Some("on") && active == Some("1") => {
            format!("\x1bPtmux;{}\x1b\\", code(way, words).replace('\x1b', "\x1b\x1b"))
        }
        _ => code(Way::Bell, words),
    }
}

/// `Touchdown in my-app: done`. The words are always our own. The folder's name is the only thing that comes
/// from outside, so only plain characters of it are used.
pub fn words(folder: &str, what: &str) -> String {
    let plain = |c: &char| c.is_alphanumeric() || " -_.".contains(*c);
    let name: String = folder.chars().filter(plain).take(40).collect();
    match name.trim() {
        "" => format!("Touchdown: {what}"),
        n => format!("Touchdown in {n}: {what}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(vars: &[(&str, &str)]) -> Terminal {
        Terminal::from(|k| vars.iter().find(|v| v.0 == k).map_or(String::new(), |v| v.1.into()))
    }

    #[test]
    fn every_terminal_gets_what_it_understands() {
        for (vars, code) in [
            (&[("TERM_PROGRAM", "iTerm.app"), ("TERM", "xterm-256color")][..], "\x1b]9;hi\x1b\\"),
            (&[("TERM_PROGRAM", "WezTerm")], "\x1b]9;hi\x1b\\"),
            (&[("TERM", "xterm-ghostty")], "\x1b]9;hi\x1b\\"),
            (&[("LC_TERMINAL", "iTerm2"), ("SSH_TTY", "x")], "\x1b]9;hi\x1b\\"),
            // kitty, started from a shell in iTerm2.
            (&[("TERM", "xterm-kitty"), ("TERM_PROGRAM", "iTerm.app")], "\x1b]99;i=touchdown;hi\x1b\\"),
            (&[("TERM_PROGRAM", "vscode")], "\x1b]99;i=touchdown;hi\x1b\\\x07"),
            (&[("TERM", "foot")], "\x1b]777;notify;Touchdown;hi\x1b\\"),
            (&[("KONSOLE_VERSION", "250800")], "\x1b]777;notify;Touchdown;hi\x1b\\"),
            (&[("TERM_PROGRAM", "Apple_Terminal")], "\x07"),
            (&[("TERM", "alacritty")], "\x07"),
            (&[("ZELLIJ", "0"), ("TERM_PROGRAM", "ghostty")], "\x07"),
            (&[("ZELLIJ", "0"), ("ZELLIJ_SESSION_ID", "a"), ("TERM_PROGRAM", "ghostty")], ""),
            (&[("STY", "1.x"), ("TERM", "screen")], "\x07"),
            (&[], "\x07"),
        ] {
            assert_eq!(at(vars).code("hi"), code, "{vars:?}");
        }
        assert!(at(&[("TMUX", "/tmp/x"), ("TERM_PROGRAM", "tmux")]).is_slow());
    }

    #[test]
    fn tmux_passes_it_on_only_when_it_would_arrive() {
        let whole = "\x1bPtmux;\x1b\x1b]9;hi\x1b\x1b\\\x1b\\";
        assert_eq!(through_tmux("on|1|iTerm2 3.6.1 xterm-256color\n", "hi"), whole);
        assert_eq!(through_tmux("all|0|ghostty 1.3.0 xterm-ghostty", "hi"), whole);
        for bell in [
            "off|1|ghostty 1.3.0 xterm-ghostty",
            "on|0|ghostty 1.3.0 xterm-ghostty",
            "on|1|XTerm(390) xterm-256color",
            // Nobody is attached, or tmux gave no answer.
            "on|1| ",
            "",
        ] {
            assert_eq!(through_tmux(bell, "hi"), "\x07", "{bell}");
        }
    }

    #[test]
    fn a_folder_name_cannot_carry_codes() {
        assert_eq!(words("my-app", "done"), "Touchdown in my-app: done");
        let evil = words("a\x1b]0;x\x07\u{9c}\u{202e};b\n", "done");
        assert_eq!(evil, "Touchdown in a0xb: done");
        assert_eq!(words("\x1b\x07", "done"), "Touchdown: done");
        assert!(words(&"x".repeat(500), "done").len() < 70);
    }
}
