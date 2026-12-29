//! Connecting model providers and search services, for `touchdown login` and for `/login` in the app.
//! Nothing here asks questions or draws; a key is checked before it is saved.

use crate::config::{Config, Home, ProviderConfig, key_vars};
use crate::router::builtin;
use crate::{Result, Router, account};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::Duration;
use touchdown_models::ollama::models_here;
use touchdown_models::{Cancel, Catalog, Error, ErrorKind, Kind, Provider, Secret, Wire, chatgpt, web};

/// Providers on offer: id, name, explanation, page that gives out keys.
pub const PROVIDERS: &[(&str, &str, &str, &str)] = &[
    (
        "tensorfactory",
        "TensorFactory",
        "every kind of model with one key",
        "https://tensorfactory.ai/settings/keys",
    ),
    ("chatgpt", "ChatGPT", "use your ChatGPT plan, no key", ""),
    ("openai", "OpenAI", "with an API key", "https://platform.openai.com/api-keys"),
    ("anthropic", "Anthropic", "with an API key", "https://console.anthropic.com/settings/keys"),
    ("google", "Google Gemini", "with an API key", "https://aistudio.google.com/apikey"),
    ("openrouter", "OpenRouter", "with an API key", "https://openrouter.ai/settings/keys"),
    ("deepseek", "DeepSeek", "with an API key", "https://platform.deepseek.com/api_keys"),
    ("groq", "Groq", "with an API key", "https://console.groq.com/keys"),
    ("mistral", "Mistral", "with an API key", "https://console.mistral.ai/api-keys"),
    ("xai", "xAI", "with an API key", "https://console.x.ai"),
    ("ollama", "Ollama", "models on this computer, no key", ""),
    ("lmstudio", "LM Studio", "models on this computer, no key", ""),
    ("other", "Other", "any address that speaks the OpenAI format", ""),
];

/// What happened, in words, and the models that can write code.
#[derive(Debug, Default)]
pub struct Connected {
    pub text: String,
    pub detail: String,
    pub models: Vec<String>,
}

/// What the user has to fill in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Address,
    Name,
    Key,
}

pub fn is_search(id: &str) -> bool {
    web::SEARCH.iter().any(|s| s.0 == id)
}

pub fn name(id: &str) -> &str {
    PROVIDERS.iter().find(|p| p.0 == id).map_or(id, |p| p.1)
}

/// The page that gives out keys.
pub fn page(id: &str) -> Option<&'static str> {
    let search = || web::SEARCH.iter().find(|s| s.0 == id).map(|s| s.2);
    PROVIDERS.iter().find(|p| p.0 == id).map(|p| p.3).or_else(search).filter(|p| !p.is_empty())
}

pub fn key_from_env(id: &str) -> Option<(String, Secret)> {
    key_vars(id).into_iter().find_map(|var| {
        let key = std::env::var(&var).ok().filter(|v| !v.trim().is_empty())?;
        Some((var, Secret::new(key)))
    })
}

/// Why nothing can be asked yet, and the command that changes it. For scripts and editors, which cannot choose.
pub fn no_model(router: &Router) -> String {
    let ids = router.connected();
    let ready: Vec<String> = ids
        .iter()
        .map(|id| match key_from_env(id) {
            Some((var, _)) => format!("{} has a key in {var}", name(id)),
            None => format!("{} is connected", name(id)),
        })
        .collect();
    match &ids[..] {
        [] => "No model provider yet. Run `touchdown login` in a terminal to choose one, or set the key of one: ANTHROPIC_API_KEY, GEMINI_API_KEY, OPENAI_API_KEY, OPENROUTER_API_KEY or TENSORFACTORY_API_KEY.".into(),
        [id, more @ ..] => format!(
            "{}, but no model is chosen yet. Choose one in a terminal with `touchdown login{}`, or name it: touchdown run -m {id}:<model> \"task\"",
            ready.join(", "),
            if more.is_empty() { format!(" {id}") } else { String::new() },
        ),
    }
}

pub fn read_key(text: &str) -> Result<Secret> {
    let k = Secret::new(text);
    if k.expose().is_empty() || k.expose().contains(|c: char| c.is_whitespace() || c.is_control()) {
        return Err("That does not look like a key. Nothing was saved.".into());
    }
    Ok(k)
}

/// A name for the user's own provider. The known names would mix up whose key goes where.
pub fn check_name(id: &str) -> Result<()> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("Provider names use letters, digits and `-`.".into());
    }
    if PROVIDERS.iter().any(|p| p.0 == id) || is_search(id) {
        return Err(format!("`{id}` is taken. Choose another name."));
    }
    Ok(())
}

/// A model server on this computer, which needs no key.
pub fn is_local(url: &str) -> bool {
    ["http://localhost", "http://127.0.0.1"]
        .iter()
        .any(|l| url.strip_prefix(l).is_some_and(|r| r.is_empty() || r.starts_with([':', '/'])))
}

/// Whether a model server of this kind is running on this computer right now.
fn is_running(url: &str) -> bool {
    let port = url.split('/').nth(2).and_then(|h| h.rsplit(':').next()?.parse::<u16>().ok());
    port.is_some_and(|p| {
        TcpStream::connect_timeout(&([127, 0, 0, 1], p).into(), Duration::from_millis(100)).is_ok()
    })
}

/// The model servers that run on this computer right now, and whether they have a model to start with.
/// Takes a moment, but never half a second.
pub fn here() -> Vec<(String, bool)> {
    let url = |id| builtin(id).map(|c| c.base_url).filter(|u| is_local(u) && is_running(u));
    let running = ["ollama", "lmstudio"].into_iter().filter_map(|id| Some((id, url(id)?)));
    running.map(|(id, url)| (id.to_string(), models_here(&url).is_some_and(|n| n > 0))).collect()
}

/// The provider a new user most likely wants: the first with a key in the shell, or an Ollama that is
/// ready. Otherwise the first in the list.
pub fn likely(has_key: impl Fn(&str) -> bool, here: &[(String, bool)]) -> usize {
    let local = |id: &str| builtin(id).is_some_and(|c| is_local(&c.base_url));
    let ready = |id: &str| match local(id) {
        true => id == "ollama" && here.iter().any(|(i, models)| i == id && *models),
        false => has_key(id),
    };
    PROVIDERS.iter().position(|p| ready(p.0)).unwrap_or(0)
}

pub fn fields(router: &Router, id: &str) -> Vec<Field> {
    let known = || router.config.read().unwrap().providers.get(id).cloned().or_else(|| builtin(id));
    match id {
        "chatgpt" => vec![],
        "searxng" => vec![Field::Address],
        "other" => vec![Field::Address, Field::Name, Field::Key],
        "tensorfactory" => vec![Field::Key],
        _ if is_search(id) => vec![Field::Key],
        _ => match known() {
            Some(c) if is_local(&c.base_url) => vec![],
            Some(_) => vec![Field::Key],
            None => vec![Field::Address, Field::Key],
        },
    }
}

/// Why a sign-in did not work.
#[derive(Debug)]
pub struct Failed {
    pub words: String,
    /// Nobody could say whether the key is right, so the same one is worth another try.
    pub unchecked: bool,
    /// What to ask for again.
    pub again: Vec<Field>,
}

impl From<String> for Failed {
    fn from(words: String) -> Failed {
        Failed { words, unchecked: false, again: vec![] }
    }
}

impl From<&str> for Failed {
    fn from(words: &str) -> Failed {
        words.to_string().into()
    }
}

impl From<Failed> for String {
    fn from(f: Failed) -> String {
        f.words
    }
}

fn refused(e: Error, id: &str, typed: bool) -> Failed {
    let unchecked = e.can_retry();
    let words = refusal(e, id, key_from_env(id).map(|k| k.0).filter(|_| !typed));
    Failed { words, unchecked, again: vec![] }
}

/// `var` is where the key came from, if nobody typed it.
fn refusal(e: Error, id: &str, var: Option<String>) -> String {
    match (e.kind, var) {
        (ErrorKind::Auth | ErrorKind::Invalid | ErrorKind::Refused, Some(var)) => {
            format!(
                "{} did not accept the key in {var}. Correct it in your shell, or remove it there and paste a key here.",
                name(id)
            )
        }
        (_, Some(var)) => {
            format!("The key in {var} could not be checked: {}.", e.message.trim_end_matches('.'))
        }
        (ErrorKind::Auth | ErrorKind::Invalid | ErrorKind::Refused, None) => {
            "The key was not accepted, so it was not saved. Copy it again and retry.".into()
        }
        _ => {
            format!("The key could not be checked, so it was not saved: {}.", e.message.trim_end_matches('.'))
        }
    }
}

/// Says how to start it, where that is known. At another address it may be anything.
fn not_running(id: &str, url: &str) -> String {
    let usual = builtin(id).is_some_and(|c| c.base_url == url);
    match id {
        "ollama" if usual => "Nothing answers: Ollama is not running. Install it if you do not have it yet, start its app or `ollama serve`, then try again.".into(),
        "lmstudio" if usual => "Nothing answers: the server of LM Studio is not running. Start it with `lms server start`, then try again.".into(),
        _ => format!("Nothing answers at {url}. Start it, then try again."),
    }
}

/// The address may be wrong, unless it is the usual one of that provider.
fn no_models(id: &str, url: &str) -> String {
    let hint = match (builtin(id).is_some_and(|c| c.base_url == url), url.ends_with("/v1")) {
        (true, _) => "",
        (_, true) => " Check the address, and whether a model is loaded there.",
        _ => " Check the address; many end in /v1.",
    };
    format!("No models were found at {url}.{hint}")
}

fn keep(home: &Home, id: &str, key: Option<&Secret>) -> Result<()> {
    key.map_or(Ok(()), |k| home.save_key(id, Some(k)))
}

/// A key in the environment wins over a saved one, which is confusing when nobody says so.
fn hidden_by_env(id: &str, key: Option<&Secret>) -> String {
    match key_from_env(id) {
        Some((var, old)) if key.is_some_and(|k| k.expose() != old.expose()) => {
            format!("{var} is set in your shell and is used instead of this key. Remove it there first.")
        }
        _ => String::new(),
    }
}

pub fn tensorfactory(router: &Router, key: &Secret, save: bool) -> Result<Connected, Failed> {
    let p = Provider { key: Some(key.clone()), ..router.tensorfactory() };
    p.test_key().map_err(|e| refused(e, "tensorfactory", save))?;
    if save {
        keep(router.home(), "tensorfactory", Some(key))?;
    }
    // A model of another provider chosen earlier would leave the new key unused.
    let mut detail = vec![];
    let mut config = Config::load(router.home())?;
    if is_other(&config.model) {
        config.model = Config::default().model;
        config.save(router.home())?;
        detail.push("Models are chosen automatically again. Change that with /model.".to_string());
    }
    router.learn()?;
    let mut text = "TensorFactory is ready.".to_string();
    if let Ok(c) = router.refresh() {
        let kinds: Vec<String> = Kind::ALL
            .iter()
            .map(|k| (c.of(*k).count(), k.title().to_lowercase()))
            .filter(|(n, _)| *n > 0)
            .map(|(n, t)| format!("{n} {t}"))
            .collect();
        text = format!("TensorFactory is ready with {}.", model_count(c.models.len()));
        detail.insert(0, format!("{}.", kinds.join(", ")));
    }
    detail.push(hidden_by_env("tensorfactory", save.then_some(key)));
    detail.retain(|d| !d.is_empty());
    Ok(Connected { text, detail: detail.join("\n"), models: vec![] })
}

/// `openai:<model>` and the like, but not TensorFactory's own `maker/model:variant`.
pub fn is_other(model: &str) -> bool {
    model.split_once(':').is_some_and(|(id, _)| !id.contains('/'))
}

/// The settings to use for a provider: known ones, with the user's address if there is one.
pub fn settings(router: &Router, id: &str, url: Option<&str>) -> Result<ProviderConfig> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("Provider names use letters, digits and `-`.".into());
    }
    // Loaded fresh: options given for one command must not become permanent settings.
    let old = Config::load(router.home())?.providers.get(id).cloned().or_else(|| builtin(id));
    let c = match (url, old) {
        (Some(u), old) => {
            ProviderConfig { base_url: u.trim().trim_end_matches('/').into(), ..old.unwrap_or_default() }
        }
        (None, Some(old)) => old,
        (None, None) => return Err(format!("Where is {id}? Add --url https://…/v1")),
    };
    check_address(&c.base_url)?;
    Ok(c)
}

pub fn check_address(url: &str) -> Result<()> {
    if is_local(url) || url.starts_with("https://") {
        return Ok(());
    }
    Err("The address must start with https://, or your key could be read by others.".into())
}

/// Any provider except TensorFactory and ChatGPT. The key is saved only when `save` is set. Without
/// `unlisted`, a server that names no models is not taken.
pub fn provider(
    router: &Router,
    id: &str,
    conf: ProviderConfig,
    key: Option<&Secret>,
    save: bool,
    unlisted: bool,
) -> Result<Connected, Failed> {
    check_address(&conf.base_url)?;
    let local = is_local(&conf.base_url);
    let wire = if conf.format == "anthropic" { Wire::Anthropic } else { Wire::OpenAi };
    let p = Provider { id: id.into(), wire, base_url: conf.base_url.clone(), key: key.cloned() };
    let address = || if builtin(id).is_none() { vec![Field::Address, Field::Key] } else { vec![] };
    let models = match Catalog::fetch(&p) {
        Ok(c) => {
            // OpenRouter shows its list to everyone, so the list says nothing about the key.
            if id == "openrouter" {
                p.test_key().map_err(|e| refused(e, id, save))?;
            }
            c.models
        }
        Err(e) if local && key.is_none() && matches!(e.kind, ErrorKind::Auth | ErrorKind::Refused) => {
            let words = format!("{} asks for a key.", conf.base_url);
            return Err(Failed { again: vec![Field::Key], ..words.into() });
        }
        Err(e) if local && e.kind == ErrorKind::Network && !is_running(&conf.base_url) => {
            return Err(Failed { again: address(), ..not_running(id, &conf.base_url).into() });
        }
        // Some servers have no list, and at a wrong address there is none either.
        Err(e) if e.kind == ErrorKind::Invalid && builtin(id).is_none() => vec![],
        // It is something else, such as a website.
        Err(e) if local && e.kind == ErrorKind::Network => vec![],
        Err(e) => return Err(refused(e, id, save)),
    };
    if id == "ollama" && models.is_empty() {
        return Err("Ollama is running, but it has no models yet. Get one that can use tools with `ollama pull <name>`, then try again.".into());
    }
    let none = models.is_empty().then(|| no_models(id, &conf.base_url));
    if let Some(words) = none.clone().filter(|_| !unlisted) {
        return Err(Failed { again: address(), ..words.into() });
    }
    let saved = key.filter(|_| save);
    keep(router.home(), id, saved)?;
    let mut config = Config::load(router.home())?;
    config.providers.insert(id.into(), conf);
    config.save(router.home())?;
    router.learn()?;
    Ok(Connected {
        text: match none {
            Some(words) => {
                format!("{} is saved. {words} If it has no list, name a model yourself.", name(id))
            }
            None => format!("{} is ready: {}.", name(id), model_count(models.len())),
        },
        detail: hidden_by_env(id, saved),
        models: models.into_iter().filter(|m| m.kind == Kind::Language && m.tools).map(|m| m.id).collect(),
    })
}

/// A service for web searches. The first search shows whether a key works, because each one may cost money.
pub fn search(
    router: &Router,
    id: &str,
    url: Option<&str>,
    key: Option<&Secret>,
    save: bool,
) -> Result<Connected> {
    let mut config = Config::load(router.home())?;
    config.web.url.clear();
    if id == "searxng" {
        let url = url.map(str::trim).ok_or("Where is it? Add --url https://…")?;
        web::host(url).ok_or("That is not a web address.")?;
        config.web.url = url.trim_end_matches('/').into();
    }
    let saved = key.filter(|_| save);
    keep(router.home(), id, saved)?;
    config.web.search = id.into();
    config.save(router.home())?;
    router.learn()?;
    Ok(Connected {
        text: format!(
            "Touchdown can now search the web with {id}. What it searches for goes to that service."
        ),
        detail: hidden_by_env(id, saved),
        models: vec![],
    })
}

/// "Sign in with ChatGPT": the user's plan pays, and OpenAI's page asks for the permission.
/// `show` gets the address, in case the browser does not open.
pub fn chatgpt(router: &Router, cancel: &Cancel, show: impl FnOnce(&str)) -> Result<Connected> {
    let p = chatgpt::start(&account::load(router.home())).map_err(|e| e.message)?;
    show(&p.url);
    open_page(&p.url);
    let new = p.finish(Duration::from_secs(600), cancel).map_err(|e| match e.kind {
        ErrorKind::Cancelled => "The sign-in was stopped.".into(),
        _ => e.message,
    })?;
    account::save(router.home(), &new)?;
    router.learn()?;
    let models = router.other_catalog("chatgpt")?.models;
    Ok(Connected {
        text: format!("Signed in with ChatGPT: {}.", model_count(models.len())),
        detail: "Using ChatGPT plan. See and manage its usage: https://chatgpt.com/settings/usage".into(),
        models: models.into_iter().map(|m| m.id).collect(),
    })
}

/// Everything the app collected for one sign-in.
pub struct Login {
    pub id: String,
    pub url: Option<String>,
    pub key: Option<Secret>,
}

pub fn login(
    router: &Router,
    l: &Login,
    cancel: &Cancel,
    show: impl FnOnce(&str),
) -> Result<Connected, Failed> {
    let (id, url) = (l.id.as_str(), l.url.as_deref());
    // A key from the environment is used, but it stays where it is.
    let (found, save) = (key_from_env(id).map(|(_, k)| k), l.key.is_some());
    let key = l.key.as_ref().or(found.as_ref());
    match id {
        "tensorfactory" => tensorfactory(router, key.ok_or("A key is needed.")?, save),
        "chatgpt" => Ok(chatgpt(router, cancel, show)?),
        _ if is_search(id) => Ok(search(router, id, url, key, save)?),
        _ => provider(router, id, settings(router, id, url)?, key, save, false),
    }
}

/// "1 model", "2 models": how many models a provider has, in words.
pub fn model_count(n: usize) -> String {
    format!("{n} model{}", if n == 1 { "" } else { "s" })
}

pub fn open_page(url: &str) {
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let _ = Command::new(opener).arg(url).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    use touchdown_models::fake::{Answer, Fake};

    fn bed(name: &str, answers: Vec<Answer>) -> (Router, Fake) {
        let dir = std::env::temp_dir().join(format!("td-connect-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let fake = Fake::new(answers);
        (Router::for_test(Home(dir), Config::default(), fake.provider()), fake)
    }

    #[test]
    fn one_model_is_not_models() {
        assert_eq!(model_count(1), "1 model");
        assert_eq!(model_count(2), "2 models");
        assert_eq!(model_count(0), "0 models");
    }

    #[test]
    fn only_good_keys_are_saved() {
        let bad = Answer::Raw(401, r#"{"error":{"message":"no"}}"#.into());
        let good = Answer::Raw(400, r#"{"error":{"message":"empty"}}"#.into());
        let (r, _fake) = bed("keys", vec![bad, good]);
        let saved = || std::fs::read_to_string(r.home().path("keys.toml")).unwrap_or_default();
        let config = Config { model: "openai:x".into(), ..Default::default() };
        config.save(r.home()).unwrap();
        let key = read_key(" tf_new_key_123 \n").unwrap();
        assert!(tensorfactory(&r, &key, true).unwrap_err().words.contains("not accepted"));
        assert!(!saved().contains("tf_new_key_123"));
        let done = tensorfactory(&r, &key, true).unwrap();
        assert!(done.text.contains("ready with 6 models"), "{done:?}");
        assert!(saved().contains("tf_new_key_123"));
        assert_eq!(Config::load(r.home()).unwrap().model, "auto");
        assert!(read_key("two words").is_err() && read_key(" ").is_err());
        std::fs::remove_dir_all(&r.home().0).unwrap();
    }

    #[test]
    fn the_likely_provider_is_the_first_that_is_ready() {
        let id = |keys: &[&str], here: &[(&str, bool)]| {
            let here: Vec<_> = here.iter().map(|(i, m)| (i.to_string(), *m)).collect();
            PROVIDERS[likely(|k| keys.contains(&k), &here)].0
        };
        assert_eq!(id(&[], &[]), "tensorfactory");
        assert_eq!(id(&["groq", "openai"], &[("ollama", true)]), "openai");
        assert_eq!(id(&[], &[("ollama", true)]), "ollama");
        assert_eq!(id(&[], &[("ollama", false), ("lmstudio", true)]), "tensorfactory");
        // A key for Ollama's website does not mean that it runs here.
        assert_eq!(id(&["ollama"], &[]), "tensorfactory");
    }

    #[test]
    fn a_model_server_that_is_off_says_how_to_start_it() {
        let usual = |id: &str| builtin(id).unwrap().base_url;
        let words = not_running("ollama", &usual("ollama"));
        assert!(words.contains("Install it") && words.contains("`ollama serve`"), "{words}");
        assert!(not_running("lmstudio", &usual("lmstudio")).contains("lms server start"));
        // At an address of one's own it need not be on this computer's usual port, or be that program.
        let own = "http://localhost:9/v1";
        assert_eq!(
            not_running("ollama", own),
            format!("Nothing answers at {own}. Start it, then try again.")
        );
        let off = ProviderConfig { base_url: "http://127.0.0.1:1/v1".into(), ..Default::default() };
        let e = provider(&bed("off", vec![]).0, "ollama", off, None, false, false).unwrap_err().words;
        assert_eq!(e, "Nothing answers at http://127.0.0.1:1/v1. Start it, then try again.");
        // It runs, but nobody has downloaded a model. Then it is not connected.
        let (l, r) = (std::net::TcpListener::bind("127.0.0.1:0").unwrap(), bed("empty", vec![]).0);
        let url = format!("http://{}/v1", l.local_addr().unwrap());
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut s, _) = l.accept().unwrap();
            let _ = s.read(&mut [0; 4096]);
            let body = r#"{"object":"list","data":null}"#;
            write!(s, "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len())
        });
        let conf = ProviderConfig { base_url: url, ..Default::default() };
        let e = provider(&r, "ollama", conf, None, false, false).unwrap_err().words;
        assert!(e.contains("no models yet") && e.contains("ollama pull"), "{e}");
        assert!(Config::load(r.home()).unwrap().providers.is_empty());
    }

    #[test]
    fn a_server_without_a_list_is_taken_only_from_whoever_names_it() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let conf = ProviderConfig {
            base_url: format!("http://{}/v1", l.local_addr().unwrap()),
            ..Default::default()
        };
        std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut s, _) = l.accept().unwrap();
                let _ = s.read(&mut [0; 4096]);
                let _ = write!(s, "HTTP/1.1 404 X\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{{}}");
            }
        });
        let (r, _fake) = bed("unlisted", vec![]);
        let e = provider(&r, "work", conf.clone(), None, false, false).unwrap_err();
        assert!(e.words.starts_with("No models were found at http://127"), "{e:?}");
        assert_eq!(e.again, [Field::Address, Field::Key]);
        assert!(Config::load(r.home()).unwrap().providers.is_empty());
        let c = provider(&r, "work", conf.clone(), None, false, true).unwrap();
        assert!(c.text.contains("work is saved. No models were found"), "{c:?}");
        assert_eq!(Config::load(r.home()).unwrap().providers.len(), 1);
        std::fs::remove_dir_all(&r.home().0).unwrap();
    }

    #[test]
    fn a_wrong_key_from_the_shell_is_named() {
        let e = |status| Error::from_response(status, "{}");
        let shell = refusal(e(401), "openai", Some("OPENAI_API_KEY".into()));
        assert!(shell.contains("OpenAI did not accept the key in OPENAI_API_KEY"), "{shell}");
        let typed = refusal(e(401), "openai", None);
        assert!(typed.contains("Copy it again") && !typed.contains("OPENAI"), "{typed}");
        assert!(refused(e(503), "nobody", true).words.contains("could not be checked, so it was not saved"));
    }

    #[test]
    fn a_new_provider_works_at_once() {
        let (r, fake) = bed("own", vec![]);
        assert!(r.target("work:t/best", crate::router::Level::Fast).is_err());
        assert_eq!(fields(&r, "work"), [Field::Address, Field::Key]);
        let l = Login { id: "work".into(), url: Some(format!("{}/", fake.url)), key: None };
        let done = login(&r, &l, &Cancel::default(), |_| {}).unwrap();
        assert_eq!(done.models, ["t/fast", "t/balanced", "t/best"]);
        assert_eq!(r.target("work:t/best", crate::router::Level::Fast).unwrap().name(), "work:t/best");
        assert!(fields(&r, "work").is_empty());
        let l = Login { id: "far".into(), url: Some("http://example.com/v1".into()), key: None };
        assert!(login(&r, &l, &Cancel::default(), |_| {}).unwrap_err().words.contains("https://"));
        assert!(
            check_name("work").is_ok() && check_name("tensorfactory").is_err() && check_name("a b").is_err()
        );
        assert!(is_other("openai:x") && !is_other("a/b:free") && !is_other("auto"));
        std::fs::remove_dir_all(&r.home().0).unwrap();
    }
}
