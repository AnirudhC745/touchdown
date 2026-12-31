//! A check that could not even start, because its tool wanted to download packages and the sandbox has no
//! internet. That says nothing about the code. It counts only if the tool itself says so at the very end of the
//! output, and nothing was built or tested before.

use regex::Regex;
use std::sync::OnceLock;

/// Set for commands without internet. Trying again helps nobody there: npm takes more than a minute until it
/// gives up, and Cargo eleven seconds. Pip is not here: without its warnings it does not say what is wrong.
pub(crate) const NO_RETRY: [(&str, &str); 3] =
    [("CARGO_NET_RETRY", "0"), ("npm_config_fetch_retries", "0"), ("UV_HTTP_RETRIES", "0")];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Cargo,
    Npm,
    Uv,
    Pip,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unfetched {
    tool: Tool,
    /// The first package that it asked for. Another one can have the wrong name.
    package: Option<String>,
    /// Other parts of the check ran before it, and all of them ended well.
    pub(crate) after: bool,
}

impl Unfetched {
    /// What was not tested, and why.
    pub(crate) fn untested(&self) -> String {
        let what = match self.after {
            true => "The first part passes, but the rest of the check did not run.",
            false => "No tests ran.",
        };
        format!("{what} {}", self.why())
    }

    /// What happened, in one sentence.
    pub(crate) fn why(&self) -> String {
        let tool = match self.tool {
            Tool::Cargo => "Cargo",
            Tool::Npm => "npm",
            Tool::Uv => "uv",
            Tool::Pip => "pip",
        };
        let what = self.package.as_ref().map_or("packages".into(), |p| format!("packages such as `{p}`"));
        format!("{tool} could not get {what}, because the sandbox has no internet.")
    }

    /// What the user can do.
    pub(crate) fn advice(&self) -> &'static str {
        match self.tool {
            Tool::Cargo => "Run `cargo fetch` once yourself, then try again.",
            Tool::Npm => "Install it once yourself with npm, then try again.",
            Tool::Uv => "Get it once yourself, for example with `uv sync`, then try again.",
            Tool::Pip => "Install it once yourself with pip, then try again.",
        }
    }

    /// Whether this file says which packages the tool wants, or where from.
    pub(crate) fn asks(&self, path: &str) -> bool {
        let name = path.rsplit('/').next().unwrap_or(path);
        match self.tool {
            Tool::Cargo => {
                matches!(name, "Cargo.toml" | "Cargo.lock")
                    || [".cargo/config.toml", ".cargo/config"].iter().any(|f| path.ends_with(f))
            }
            Tool::Npm => {
                matches!(name, "package.json" | "package-lock.json" | "npm-shrinkwrap.json" | ".npmrc")
            }
            Tool::Uv | Tool::Pip => {
                matches!(name, "pyproject.toml" | "uv.lock" | "uv.toml" | "setup.py" | "setup.cfg")
                    || name.contains("requirements") && (name.ends_with(".txt") || name.ends_with(".in"))
            }
        }
    }

    /// The file that people write the names in.
    pub(crate) fn list(&self) -> &'static str {
        match self.tool {
            Tool::Cargo => "Cargo.toml",
            Tool::Npm => "package.json",
            Tool::Uv => "pyproject.toml",
            Tool::Pip => "the list of packages",
        }
    }
}

fn fits(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("built-in pattern"))
}

/// Reads the output of a check that ended with this code.
pub(crate) fn read(code: Option<i32>, text: &str) -> Option<Unfetched> {
    static BEGAN: OnceLock<Regex> = OnceLock::new();
    let began = r"(?m)^\s*(Compiling|Checking|Finished|Running|Doc-tests) |^running \d+ tests?$";
    let found = last_word(code, text)?;
    let ran = super::read(false, text).passed.is_some_and(|n| n > 0);
    (!ran && !fits(&BEGAN, began).is_match(text)).then_some(found)
}

/// The same check with `mark` between its parts, if this output leaves open which part ended with that message.
/// Only for plain parts joined with `&&`. There, a part starts only if all before it ended well, so the mark
/// proves that they did, and what follows it comes from the next part alone.
pub(crate) fn with_marks(line: &str, mark: &str, code: Option<i32>, text: &str) -> Option<String> {
    let parts: Vec<&str> = line.split("&&").map(str::trim).collect();
    let plain = |p: &&str| !p.is_empty() && !p.contains(|c: char| ";&|<>$`#()\\\n\r'\"".contains(c));
    if parts.len() < 2 || !parts.iter().all(plain) {
        return None;
    }
    last_word(code, text)?;
    Some(parts.join(&format!(" && echo {mark} && ")))
}

/// Reads the output of the check with marks.
pub(crate) fn read_after(mark: &str, code: Option<i32>, text: &str) -> Option<Unfetched> {
    // The words of the parts before still count: a failure that they name is one.
    last_word(code, text)?;
    let lines: Vec<&str> = text.lines().collect();
    let at = lines.iter().rposition(|l| l.trim_end() == mark)?;
    read(code, &lines[at + 1..].join("\n")).map(|u| Unfetched { after: true, ..u })
}

/// Whether the last thing in the output is such a message, and nothing in it speaks of a failure.
fn last_word(code: Option<i32>, text: &str) -> Option<Unfetched> {
    let mut lines: Vec<&str> = text.lines().map(str::trim_end).filter(|l| !l.is_empty()).collect();
    // Make adds a line, and an exit code of its own.
    static MAKE: OnceLock<Regex> = OnceLock::new();
    let make =
        fits(&MAKE, r"^g?make(?:\[\d+\])?: (?:\*\*\* \[.*\] Error (\d+)|(?:Leaving|Entering) directory .*)$");
    let mut code = code?;
    while let Some(c) = lines.last().and_then(|l| make.captures(l)) {
        // The innermost one has the code of the tool.
        if let Some(n) = c.get(1).and_then(|n| n.as_str().parse().ok()).filter(|_| code != 0) {
            code = n;
        }
        lines.pop();
    }
    let found = match code {
        101 => cargo(&lines),
        1 => npm(&lines).or_else(|| pip(&lines)),
        2 => uv(&lines),
        _ => None,
    }?;
    let c = super::read(false, text);
    let quiet = c.failed.is_empty() && c.broken.unwrap_or(0) == 0 && !crate::referee::says_fail(text);
    quiet.then_some(found)
}

fn here(line: &str) -> bool {
    ["127.0.0.1", "localhost", "[::1]"].iter().any(|h| line.contains(h))
}

/// `error: failed to get ...`, then the causes, down to the one that counts.
fn cargo(lines: &[&str]) -> Option<Unfetched> {
    static OPENS: OnceLock<Regex> = OnceLock::new();
    static NET: OnceLock<Regex> = OnceLock::new();
    let opens = concat!(
        r"^error: (?:failed to get `([^`]+)` as a dependency of",
        r"|failed to download from `[^`]*?(?:/crates/([^/`]+)/[^/`]+/download)?`$|failed to download `([^` ]+)[^`]*`$",
        r"|no matching package named `([^`]+)` found$",
        r"|failed to select a version for the requirement `([\w-]+))",
    );
    let net = concat!(
        r"^  \[\d+\] .*(?:[Cc]ould not|Couldn't) (?:resolve (?:host|proxy)|connect to server)",
        r"|^  failed to resolve address for |^  attempting to make an HTTP request, but --offline was specified$",
        r"|can't check for updates in offline mode \(--offline\)$",
        r"|\boffline mode \(.*\bcan sometimes cause surprising resolution failures",
        // Git says it itself, before Cargo does.
        r"|^(?:fatal: unable to access '.*': |ssh: )Could not resolve host",
    );
    let start = lines.iter().rposition(|l| l.starts_with("error"))?;
    let name = fits(&OPENS, opens).captures(lines[start])?;
    let more = [
        "  ",
        "Caused by:",
        "note: ",
        "help: ",
        "location searched: ",
        "required by package ",
        "candidate versions found ",
        "As a reminder, you're using offline mode",
    ];
    let own = |l: &&str| more.iter().any(|m| l.starts_with(m));
    if !lines[start + 1..].iter().all(own) {
        return None;
    }
    let git = lines[..start].iter().rev().take_while(|l| l.starts_with("fatal: ") || l.starts_with("ssh: "));
    let net = fits(&NET, net);
    lines[start..].iter().chain(git).any(|l| net.is_match(l) && !here(l)).then(|| Unfetched {
        tool: Tool::Cargo,
        package: name.iter().skip(1).flatten().next().map(|m| m.as_str().into()),
        after: false,
    })
}

/// Npm and npx: every line from the code on is npm's.
fn npm(lines: &[&str]) -> Option<Unfetched> {
    static WHAT: OnceLock<Regex> = OnceLock::new();
    let own = |l: &str| l.starts_with("npm error") || l.starts_with("npm ERR!");
    let start = lines.iter().rposition(|l| !own(l)).map_or(0, |i| i + 1);
    let all = &lines[start..];
    let code = |l: &&str| ["code ENOTFOUND", "code EAI_AGAIN"].iter().any(|c| l.ends_with(c));
    let what = r"^npm \S+ (?:network )?request to https?://[^/\s]+/(?:\S*/)?((?:@[\w.-]+(?:/|%2[fF]))?[\w.-]+) failed, reason: ";
    let what = all.iter().find_map(|l| fits(&WHAT, what).captures(l).filter(|_| !here(l)))?;
    all.iter().any(code).then(|| Unfetched {
        tool: Tool::Npm,
        package: Some(what[1].replace("%2f", "/").replace("%2F", "/")),
        after: false,
    })
}

/// `error: Failed to fetch: https://...`, then the causes.
fn uv(lines: &[&str]) -> Option<Unfetched> {
    static WHAT: OnceLock<Regex> = OnceLock::new();
    let start = lines.iter().rposition(|l| !l.starts_with("  "))?;
    let all = &lines[start..];
    let what = r"^(?:error|  cause): Failed to fetch: `?https?://[^\s`]*?(?:/simple/([\w.-]+)/?)?`?$";
    let what = all.iter().find_map(|l| fits(&WHAT, what).captures(l).filter(|_| !here(l)))?;
    let dns = |l: &&str| *l == "  cause: dns error";
    (all[0].starts_with("error: ") && all.iter().any(dns)).then(|| Unfetched {
        tool: Tool::Uv,
        package: what.get(1).map(|m| m.as_str().into()),
        after: false,
    })
}

/// Its last lines are the same for a wrong name. Only the warnings before them tell that nobody was reached.
fn pip(lines: &[&str]) -> Option<Unfetched> {
    static WHAT: OnceLock<Regex> = OnceLock::new();
    static NET: OnceLock<Regex> = OnceLock::new();
    let (last, rest) = lines.split_last()?;
    let what = fits(&WHAT, r"^ERROR: No matching distribution found for ([\w.-]+)").captures(last)?;
    let (none, rest) = rest.split_last()?;
    let net = concat!(
        r"^WARNING: Retrying \(Retry\(total=0, .* after connection broken by .*",
        r"(?:nodename nor servname|[Nn]ame or service not known|[Tt]emporary failure in name resolution)",
    );
    (none.ends_with("(from versions: none)") && fits(&NET, net).is_match(rest.last()?)).then(|| Unfetched {
        tool: Tool::Pip,
        package: Some(what[1].into()),
        after: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // All of these are what the tools printed on a Mac in the sandbox, in 2026.
    const INDEX: &str = "    Updating crates.io index\nerror: failed to get `serde` as a dependency of package `w v0.1.0 (/w)`\n\nCaused by:\n  failed to load source for dependency `serde`\n\nCaused by:\n  unable to update registry `crates-io`\n\nCaused by:\n  download of config.json failed\n\nCaused by:\n  [6] Could not resolve hostname (Could not resolve host: index.crates.io)\n";
    const CRATE: &str = " Downloading crates ...\nerror: failed to download from `https://static.crates.io/crates/adler2/2.0.1/download`\n\nCaused by:\n  [6] Could not resolve hostname (Could not resolve host: static.crates.io)\n";
    const GIT: &str = "    Updating git repository `https://github.com/serde-rs/serde`\nerror: failed to get `serde` as a dependency of package `w v0.1.0 (/w)`\n\nCaused by:\n  failed to load source for dependency `serde`\n\nCaused by:\n  unable to update https://github.com/serde-rs/serde\n\nCaused by:\n  failed to clone into: /h/git/db/serde-1b10f8d7b61b7b51\n\nCaused by:\n  network failure seems to have happened\n  if a proxy or similar is necessary `net.git-fetch-with-cli` may help here\n  https://doc.rust-lang.org/cargo/reference/config.html#netgit-fetch-with-cli\n\nCaused by:\n  failed to resolve address for github.com: nodename nor servname provided, or not known; class=Net (12)\n";
    const GIT_ITSELF: &str = "    Updating git repository `https://github.com/serde-rs/serde`\nfatal: unable to access 'https://github.com/serde-rs/serde/': Could not resolve host: github.com\nerror: failed to get `serde` as a dependency of package `w v0.1.0 (/w)`\n\nCaused by:\n  failed to load source for dependency `serde`\n\nCaused by:\n  `git fetch` failed for https://github.com/serde-rs/serde\n\n  help: re-try with `net.git-fetch-with-cli = false` to see if it resolves the problem\n";
    const OFFLINE: &str = "error: no matching package named `serde` found\nlocation searched: crates.io index\nrequired by package `w v0.1.0 (/w)`\nnote: offline mode (via `--offline`) can sometimes cause surprising resolution failures\nhelp: if this error is too confusing you may wish to retry without `--offline`\n";
    const OFFLINE_CRATE: &str = "error: failed to download `adler2 v2.0.1`\n\nCaused by:\n  attempting to make an HTTP request, but --offline was specified\n";
    const NPM: &str = "\n> a@1.0.0 test\n> npx vitest run\n\nnpm error code ENOTFOUND\nnpm error syscall getaddrinfo\nnpm error errno ENOTFOUND\nnpm error network request to https://registry.npmjs.org/vitest failed, reason: getaddrinfo ENOTFOUND registry.npmjs.org\nnpm error network This is a problem related to network connectivity.\nnpm error network\nnpm error A complete log of this run can be found in: /h/_logs/0.log\n";
    const UV: &str = "Using CPython 3.14.8\nCreating virtual environment at: .venv\nerror: Failed to fetch: https://pypi.org/simple/six/\n  cause: error sending request for url (https://pypi.org/simple/six/)\n  cause: client error (Connect)\n  cause: dns error\n  cause: failed to lookup address information: nodename nor servname provided, or not known\n";
    const UV_AGAIN: &str = "error: Request failed after 3 retries in 6.1s\n  cause: Failed to fetch: https://pypi.org/simple/six/\n  cause: error sending request for url (https://pypi.org/simple/six/)\n  cause: client error (Connect)\n  cause: dns error\n  cause: failed to lookup address information: nodename nor servname provided, or not known\n";
    const PIP: &str = "WARNING: Retrying (Retry(total=1, connect=None, read=None, redirect=None, status=None)) after connection broken by 'NewConnectionError('<x>: Failed to establish a new connection: [Errno 8] nodename nor servname provided, or not known')': /simple/six/\nWARNING: Retrying (Retry(total=0, connect=None, read=None, redirect=None, status=None)) after connection broken by 'NewConnectionError('<x>: Failed to establish a new connection: [Errno 8] nodename nor servname provided, or not known')': /simple/six/\nERROR: Could not find a version that satisfies the requirement six (from versions: none)\nERROR: No matching distribution found for six\n";

    #[test]
    fn each_tool_says_what_it_could_not_get() {
        for (code, text, tool, package) in [
            (101, INDEX, Tool::Cargo, "serde"),
            (101, CRATE, Tool::Cargo, "adler2"),
            (101, GIT, Tool::Cargo, "serde"),
            (101, GIT_ITSELF, Tool::Cargo, "serde"),
            (101, OFFLINE, Tool::Cargo, "serde"),
            (101, OFFLINE_CRATE, Tool::Cargo, "adler2"),
            (1, NPM, Tool::Npm, "vitest"),
            (2, UV, Tool::Uv, "six"),
            (2, UV_AGAIN, Tool::Uv, "six"),
            (1, PIP, Tool::Pip, "six"),
        ] {
            let want = Some(Unfetched { tool, package: Some(package.into()), after: false });
            assert_eq!(read(Some(code), text), want, "{text}");
            // Its words at the wrong end, or with another code, are only words.
            assert_eq!(read(Some(code), &format!("{text}assertion failed\n")), None, "{text}");
            assert_eq!(read(Some(7), text), None, "{text}");
        }
        let make = format!("cargo test\n{INDEX}make[1]: *** [part] Error 101\nmake: *** [test] Error 2\n");
        assert!(read(Some(2), &make).is_some());
        assert_eq!(read(Some(2), &make.replace("Error 101", "Error 1")), None);
        let scoped = NPM.replace("org/vitest", "org/@vitest%2fui");
        assert_eq!(read(Some(1), &scoped).unwrap().package.as_deref(), Some("@vitest/ui"));
    }

    #[test]
    fn whatever_ran_before_may_be_the_reason() {
        for before in [
            "   Compiling app v0.1.0 (/app)\n",
            "    Finished `test` profile [unoptimized] target(s) in 0.91s\n",
            "\nrunning 1 test\n",
            "2 failed, 1 passed in 0.10s\n",
            "FAILED a.py::one\n",
            "3 passed in 0.10s\n",
        ] {
            for (code, text) in [(101, INDEX), (1, NPM), (2, UV), (1, PIP)] {
                assert_eq!(read(Some(code), &format!("{before}{text}")), None, "{before}{text}");
            }
        }
    }

    #[test]
    fn another_reason_than_the_internet_is_a_failure() {
        let path = "error: failed to load manifest for dependency `foo`\n\nCaused by:\n  failed to read `/w/nofoo/Cargo.toml`\n\nCaused by:\n  No such file or directory (os error 2)\n";
        // With internet, or from a registry on this computer, which can be reached.
        let wrong = "    Updating crates.io index\nerror: no matching package named `serde_jsonn` found\nlocation searched: crates.io index\nrequired by package `w v0.1.0 (/w)`\n";
        let near = "error: failed to get `serde` as a dependency of package `w v0.1.0 (/w)`\n\nCaused by:\n  [7] Could not connect to server (Failed to connect to 127.0.0.1 port 9 after 0 ms: Could not connect to server)\n";
        let script = "error: failed to run custom build command for `x v0.1.0 (/w)`\n\nCaused by:\n  process didn't exit successfully\n  --- stderr\n  [6] Could not resolve hostname (Could not resolve host: example.com)\n";
        for text in [path, wrong, near, script] {
            assert_eq!(read(Some(101), text), None, "{text}");
            let loud = format!("curl: (6) Could not resolve host: example.com\n{text}");
            assert_eq!(read(Some(101), &loud), None, "{loud}");
        }
        let far = near.replace("127.0.0.1", "10.1.2.3");
        assert!(read(Some(101), &far).is_some());
        let (_, end) = PIP.split_once("ERROR").unwrap();
        assert_eq!(read(Some(1), &format!("ERROR{end}")), None);
        assert_eq!(read(Some(1), &NPM.replace("ENOTFOUND", "E404")), None);
        assert_eq!(read(Some(2), &UV.replace("  cause: dns error\n", "")), None);
    }

    #[test]
    fn a_mark_proves_that_the_part_before_ended_well() {
        let marks = |line: &str, text: &str| with_marks(line, "MARK", Some(101), text);
        let text = format!("3 passed in 0.10s\n{INDEX}");
        assert_eq!(read(Some(101), &text), None);
        assert_eq!(
            marks("npm test && cargo test -q && x", &text).as_deref(),
            Some("npm test && echo MARK && cargo test -q && echo MARK && x")
        );
        // Not where a failure can get lost, or where the parts are not plain.
        for line in [
            "cargo test",
            "npm test; cargo test",
            "npm test || true && cargo test",
            "npm test | tee log && cargo test",
            "sh -c 'a && b' && cargo test",
            "npm test & cargo test",
            "(npm test) && cargo test",
            "npm test &&& cargo test",
            "npm test\nx && cargo test",
        ] {
            assert_eq!(marks(line, &text), None, "{line}");
        }
        assert_eq!(marks("a && b", "3 passed in 0.10s\n"), None, "another failure");
        assert_eq!(marks("a && b", &format!("1 failed in 0.10s\n{INDEX}")), None);

        let after = |text: &str| read_after("MARK", Some(101), text);
        let u = after(&format!("3 passed in 0.10s\nMARK\n{INDEX}")).unwrap();
        assert!(u.untested().starts_with("The first part passes, but the rest"), "{u:?}");
        for no in [
            // The first part has the last word, the second one began, or something failed.
            text.clone(),
            format!("MARK\n3 passed in 0.10s\n{INDEX}"),
            format!("MARK\n   Compiling app v0.1.0 (/app)\n{INDEX}"),
            format!("1 failed in 0.10s\nMARK\n{INDEX}"),
            format!("a MARK\n{INDEX}"),
        ] {
            assert_eq!(after(&no), None, "{no}");
        }
    }
}
