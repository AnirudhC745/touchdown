//! Tells the terminal what goes on here, so that a tab or a list of sessions can show it: `OSC 7501`,
//! https://www.superlogical.com/rex/docs/build/program-status. It is a state, not a message to the user;
//! those are in `notify`. The words are always our own, never a task, a command, a name or model text.

use std::io::IsTerminal;
use std::sync::atomic::{AtomicBool, Ordering};
use touchdown_models::media::base64;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    /// Waits for the next goal. Also after the user stopped the work.
    Idle,
    Working,
    /// Asks before it does something.
    Asking,
    /// No model is connected.
    Login,
    /// The project's check passed.
    Passed,
    /// It builds, and there are no tests that could say more.
    Builds,
    /// There was nothing to check.
    Finished,
    /// The check still fails.
    Failing,
    /// An error or a limit ended the work before it was done.
    Broken,
}

/// Takes back what was said. The user closed the app, so there is nothing left to look at.
const CLEAR: &str = "\x1b]7501;state=clear\x1b\\";

/// The terminal shows something from here that a crash must take back.
pub static SHOWN: AtomicBool = AtomicBool::new(false);

impl State {
    pub fn code(self) -> String {
        let (state, words) = match self {
            State::Idle => ("idle", ""),
            State::Working => ("working", ""),
            State::Asking => ("blocked:kind=permission", "Needs your answer"),
            State::Login => ("blocked:kind=auth", "Needs a model provider"),
            State::Passed => ("done", "Done, the check passes"),
            State::Builds => ("done", "Done, it builds"),
            State::Finished => ("done", "Done, nothing was checked"),
            State::Failing => ("error", "The check still fails"),
            State::Broken => ("error", "Stopped before it was done"),
        };
        let words =
            if words.is_empty() { words.into() } else { format!(":msg={}", base64(words.as_bytes())) };
        format!("\x1b]7501;state={state}:app=touchdown{words}\x1b\\")
    }
}

pub struct Sign {
    /// What the terminal was told last. `None`: it is never told anything.
    told: Option<Option<State>>,
    shown: &'static AtomicBool,
}

impl Sign {
    pub fn here() -> Sign {
        let env = |k: &str| std::env::var(k).unwrap_or_default();
        Sign::new(std::io::stdout().is_terminal() && is_safe(env))
    }

    pub fn new(on: bool) -> Sign {
        Sign { told: on.then_some(None), shown: &SHOWN }
    }

    /// The code for a new state. Nothing while it stays the same.
    pub fn show(&mut self, now: State) -> Option<String> {
        let last = self.told.as_mut()?;
        (last.replace(now) != Some(now)).then(|| {
            self.shown.store(true, Ordering::Relaxed);
            now.code()
        })
    }

    /// While another program has the terminal. The state is told again afterwards.
    pub fn pause(&mut self) -> &'static str {
        match self.told.as_mut().and_then(|t| t.take()) {
            Some(_) => CLEAR,
            None => "",
        }
    }

    /// The last code before the app closes. Only a failure stays, for the user to see.
    pub fn end(&mut self, failed: bool) -> Option<String> {
        let code = if failed { self.show(State::Broken) } else { None };
        self.shown.store(false, Ordering::Relaxed);
        let told = self.told.take().flatten();
        if failed { code } else { told.map(|_| CLEAR.into()) }
    }
}

/// The same for a crash, when nothing is left but the terminal.
pub fn after_crash(shown: &AtomicBool) -> &'static str {
    if shown.swap(false, Ordering::Relaxed) { CLEAR } else { "" }
}

/// Zellij since 0.46.1. It makes its own mark and message from the state, and the bell would make another.
pub fn zellij_shows_it(env: impl Fn(&str) -> String) -> bool {
    !env("ZELLIJ").is_empty() && !env("ZELLIJ_SESSION_ID").is_empty()
}

/// Terminals ignore codes that they do not know, except for a few old and simple ones. tmux keeps it for
/// itself or drops it, so it is not wrapped: a hidden pane would speak for the whole terminal.
fn is_safe(env: impl Fn(&str) -> String) -> bool {
    // Older versions of this library, which GNOME Terminal and others use, print what they do not know.
    let old = env("VTE_VERSION").parse::<u32>().is_ok_and(|v| v < 5400);
    let simple = matches!(env("TERM").as_str(), "" | "dumb" | "linux");
    // `screen` has no use for it, and neither has an older Zellij, which gets the bell.
    let between = !env("STY").is_empty() || !env("ZELLIJ").is_empty() && !zellij_shows_it(&env);
    !old && !simple && !between
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_has_its_exact_bytes() {
        use State::*;
        for (state, code) in [
            (Idle, "state=idle:app=touchdown"),
            (Working, "state=working:app=touchdown"),
            (Asking, "state=blocked:kind=permission:app=touchdown:msg=TmVlZHMgeW91ciBhbnN3ZXI="),
            (Login, "state=blocked:kind=auth:app=touchdown:msg=TmVlZHMgYSBtb2RlbCBwcm92aWRlcg=="),
            (Passed, "state=done:app=touchdown:msg=RG9uZSwgdGhlIGNoZWNrIHBhc3Nlcw=="),
            (Builds, "state=done:app=touchdown:msg=RG9uZSwgaXQgYnVpbGRz"),
            (Finished, "state=done:app=touchdown:msg=RG9uZSwgbm90aGluZyB3YXMgY2hlY2tlZA=="),
            (Failing, "state=error:app=touchdown:msg=VGhlIGNoZWNrIHN0aWxsIGZhaWxz"),
            (Broken, "state=error:app=touchdown:msg=U3RvcHBlZCBiZWZvcmUgaXQgd2FzIGRvbmU="),
        ] {
            assert_eq!(state.code(), format!("\x1b]7501;{code}\x1b\\"));
        }
        assert_eq!(CLEAR, "\x1b]7501;state=clear\x1b\\");
    }

    #[test]
    fn only_a_change_is_sent_and_only_a_failure_stays() {
        let mut s = Sign::new(true);
        assert_eq!(s.show(State::Idle), Some(State::Idle.code()));
        assert_eq!(s.show(State::Idle), None);
        assert_eq!(s.show(State::Working), Some(State::Working.code()));
        assert_eq!((s.end(false).as_deref(), s.end(false)), (Some(CLEAR), None));
        // Nothing was said, so there is nothing to take back.
        assert_eq!(Sign::new(true).end(false), None);
        let mut s = Sign::new(true);
        s.show(State::Working);
        assert_eq!((s.end(true), s.end(false)), (Some(State::Broken.code()), None));
        // Not a terminal, or one that would print it.
        let mut s = Sign::new(false);
        assert_eq!((s.show(State::Working), s.end(false), s.end(true)), (None, None, None));
    }

    #[test]
    fn a_crash_takes_it_back_once() {
        static MINE: AtomicBool = AtomicBool::new(false);
        let sign = || Sign { told: Some(None), shown: &MINE };
        assert_eq!(after_crash(&MINE), "");
        sign().show(State::Working);
        assert_eq!((after_crash(&MINE), after_crash(&MINE)), (CLEAR, ""));
        for failed in [false, true] {
            let mut s = sign();
            s.show(State::Working);
            s.end(failed);
            assert_eq!(after_crash(&MINE), "", "closed as usual");
        }
    }

    #[test]
    fn nothing_goes_where_it_could_appear_as_text() {
        let at = |vars: &[(&str, &str)]| {
            let env = |k: &str| vars.iter().find(|v| v.0 == k).map_or(String::new(), |v| v.1.into());
            is_safe(env)
        };
        let xterm = ("TERM", "xterm-256color");
        for (vars, ok) in [
            (&[xterm][..], true),
            (&[("TERM", "tmux-256color"), ("TMUX", "/tmp/x")], true),
            (&[xterm, ("VTE_VERSION", "7600")], true),
            (&[xterm, ("VTE_VERSION", "5202")], false),
            (&[xterm, ("ZELLIJ", "0"), ("ZELLIJ_SESSION_ID", "a")], true),
            (&[xterm, ("ZELLIJ", "0")], false),
            (&[("TERM", "screen"), ("STY", "1.x")], false),
            (&[("TERM", "linux")], false),
            (&[("TERM", "dumb")], false),
            (&[], false),
        ] {
            assert_eq!(at(vars), ok, "{vars:?}");
        }
    }
}
