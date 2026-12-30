/// Words and options from the command line.
#[derive(Debug, Default)]
pub struct Args {
    pub words: Vec<String>,
    options: Vec<(String, String)>,
}

const WITH_VALUE: &[&str] = &[
    "model",
    "mode",
    "check",
    "last",
    "limit",
    "dir",
    "out",
    "size",
    "seconds",
    "lyrics",
    "voice",
    "input",
    "agent",
    "runs",
    "jobs",
    "url",
    "format",
    "from",
    "context",
    "input-price",
    "output-price",
    "session",
    "since",
];
const FLAGS: &[&str] =
    &["help", "version", "quiet", "yes", "key", "browser", "compare-brain", "only-agent", "json"];

impl Args {
    pub fn parse(raw: Vec<String>) -> Result<Args, String> {
        let mut a = Args::default();
        let mut it = raw.into_iter();
        while let Some(w) = it.next() {
            if w == "--" {
                a.words.extend(it);
                break;
            }
            // The rest belongs to a line copied from a website.
            if a.words == ["skills", "add"] {
                a.words.push(w);
                a.words.extend(it);
                break;
            }
            let long = match w.as_str() {
                "-m" => "model",
                "-C" => "dir",
                "-o" => "out",
                "-q" => "quiet",
                "-y" => "yes",
                "-h" => "help",
                "-V" => "version",
                _ => match w.strip_prefix("--") {
                    Some(l) => l,
                    None if w.starts_with('-') && w.len() == 2 => {
                        return Err(format!("There is no option {w}. See touchdown help."));
                    }
                    None => {
                        a.words.push(w);
                        continue;
                    }
                },
            };
            let (name, value) = match long.split_once('=') {
                Some((n, v)) => (n.to_string(), Some(v.to_string())),
                None => (long.to_string(), None),
            };
            if WITH_VALUE.contains(&name.as_str()) {
                let v = value.or_else(|| it.next()).ok_or(format!("--{name} needs a value"))?;
                a.options.push((name, v));
            } else if FLAGS.contains(&name.as_str()) {
                // `--yes=no` must not count as a yes.
                if value.is_some() {
                    return Err(format!("--{name} takes no value. Write --{name}, or leave it out."));
                }
                a.options.push((name, String::new()));
            } else {
                let all = [WITH_VALUE, FLAGS].concat();
                let meant =
                    nearest(&name, &all).map(|o| format!(" Did you mean `--{o}`?")).unwrap_or_default();
                return Err(format!("There is no option --{name}.{meant} See touchdown help."));
            }
        }
        Ok(a)
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.options.iter().rev().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    pub fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }
}

/// The word that was probably meant. One slip is enough for a short word, two for a longer one.
pub fn nearest<'a>(word: &str, all: &[&'a str]) -> Option<&'a str> {
    let most = if word.chars().count() < 6 { 1 } else { 2 };
    let far = all.iter().map(|w| (slips(word, w), *w));
    far.filter(|(n, _)| *n <= most).min_by_key(|(n, _)| *n).map(|(_, w)| w)
}

/// How many letters are missing, too many, wrong or swapped with the next one.
fn slips(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut d = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            d[i][j] = if i == 0 || j == 0 {
                i + j
            } else {
                let same = usize::from(a[i - 1] != b[j - 1]);
                (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + same)
            };
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[a.len()][b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slip_leads_to_the_command() {
        let all = ["run", "ref", "models", "login", "trust", "stats"];
        let near = |w| nearest(w, &all);
        assert_eq!(
            ["rf", "reff", "rfe", "modles", "lgoin"].map(near),
            ["ref", "ref", "ref", "models", "login"].map(Some)
        );
        // Far from everything: a guess would only confuse.
        assert_eq!(["test", "fix", "tests", "documentation", ""].map(near), [None; 5]);
    }

    #[test]
    fn a_slip_leads_to_the_option() {
        let err = |v: &str| Args::parse(vec![v.to_string()]).unwrap_err();
        assert_eq!(
            err("--modle=best"),
            "There is no option --modle. Did you mean `--model`? See touchdown help."
        );
        assert_eq!(err("--jsn"), "There is no option --jsn. Did you mean `--json`? See touchdown help.");
        assert_eq!(err("--hepl"), "There is no option --hepl. Did you mean `--help`? See touchdown help.");
        // Far from everything, or one letter: no guess.
        for v in ["--verbose", "-x"] {
            assert_eq!(err(v), format!("There is no option {v}. See touchdown help."));
        }
    }

    #[test]
    fn reads_options_anywhere() {
        let s = |v: &[&str]| Args::parse(v.iter().map(|x| x.to_string()).collect());
        let a = s(&["run", "-m", "best", "fix it", "--check=", "-q", "--", "--odd"]).unwrap();
        assert_eq!(a.words, ["run", "fix it", "--odd"]);
        assert_eq!((a.get("model"), a.get("check"), a.has("quiet")), (Some("best"), Some(""), true));
        assert!(s(&["--nope"]).is_err() && s(&["--model"]).is_err());
        for v in ["--yes=no", "--yes=true", "--yes=", "--json=false"] {
            assert!(s(&[v]).unwrap_err().contains("takes no value"), "{v}");
        }
    }
}
