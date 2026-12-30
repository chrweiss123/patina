// SPDX-License-Identifier: GPL-3.0-or-later
//! The AI providers and the master switch: `ai.toml` beside `config.toml` (mode 600, written
//! atomically), never any key (keys are in the system keyring, see `ai::keys`).
//!
//! A provider is a network target only once the user approved it: `approved` holds the URL the
//! user said yes to, so a provider whose URL changed (by hand in the file, or on the settings
//! page) is no longer approved until the user approves the new one. Only HTTPS is accepted,
//! except plain HTTP to this computer (`localhost`, `127.0.0.1`, `::1`), where Ollama and other
//! self-hosted servers usually listen.
//!
//! ```toml
//! enabled = false
//!
//! [[provider]]
//! id = "p1"
//! name = "Ollama here"
//! kind = "ollama"            # or "openai" (OpenAI and every compatible API)
//! url = "http://localhost:11434"
//! model = "llama3.1:8b"
//! approved = "http://localhost:11434"
//! ```
//!
//! Plain Rust without iced.

use std::path::{Path, PathBuf};

use crate::config::{parse_line, quote, Line, Value};

/// The file beside `config.toml`.
pub const FILE_NAME: &str = "ai.toml";
/// At most this many providers are kept.
pub const MAX_PROVIDERS: usize = 16;
/// Longest provider name, in characters.
pub const MAX_NAME_CHARS: usize = 60;
/// Longest URL, in bytes.
pub const MAX_URL: usize = 512;
/// Longest model name, in bytes.
pub const MAX_MODEL: usize = 200;
/// The largest `ai.toml` read.
const MAX_FILE: u64 = 64 << 10;

/// What API a provider speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Ollama's own API (`/api/chat`, `/api/tags`).
    Ollama,
    /// The OpenAI API and the servers compatible with it (`/v1/chat/completions`, `/v1/models`).
    OpenAi,
}

impl Kind {
    pub const ALL: [Kind; 2] = [Kind::Ollama, Kind::OpenAi];

    /// The value in the file.
    pub fn id(self) -> &'static str {
        match self {
            Kind::Ollama => "ollama",
            Kind::OpenAi => "openai",
        }
    }

    fn from_id(id: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.id() == id)
    }

    /// How the settings name it.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Ollama => "Ollama",
            Kind::OpenAi => crate::modules::ai::t("openai-compatible"),
        }
    }

    /// The URL a new provider of this kind starts with.
    pub fn default_url(self) -> &'static str {
        match self {
            Kind::Ollama => "http://localhost:11434",
            Kind::OpenAi => "https://api.openai.com/v1",
        }
    }
}

/// One provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provider {
    /// Stable while the provider exists: its keyring slot (`p1`, `p2` …).
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// The base URL (see [`check_url`]).
    pub url: String,
    /// The model the chat asks for.
    pub model: String,
    /// The URL the user approved (`None`: never approved).
    pub approved: Option<String>,
}

impl Provider {
    /// The user approved this provider's URL as it is now.
    pub fn is_approved(&self) -> bool {
        self.approved.as_deref() == Some(self.url.as_str()) && check_url(&self.url).is_ok()
    }

    /// `name/model`, as the chat and the AI mode indicator show it.
    pub fn label(&self) -> String {
        if self.model.is_empty() {
            self.name.clone()
        } else {
            format!("{}/{}", self.name, self.model)
        }
    }
}

/// The master switch and the providers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config {
    /// Off (the default): the assistant sends nothing, whatever else is set.
    pub enabled: bool,
    pub providers: Vec<Provider>,
}

impl Config {
    pub fn provider(&self, id: &str) -> Option<&Provider> {
        self.providers.iter().find(|provider| provider.id == id)
    }

    /// The providers a request may go to.
    pub fn approved(&self) -> impl Iterator<Item = &Provider> {
        self.providers
            .iter()
            .filter(|provider| provider.is_approved())
    }

    /// An id no provider has and that is not in `reserved` (`p1`, `p2` …).
    pub fn free_id(&self, reserved: &std::collections::BTreeSet<String>) -> String {
        (1..)
            .map(|n| format!("p{n}"))
            .find(|id| self.provider(id).is_none() && !reserved.contains(id))
            .unwrap_or_default()
    }
}

/// `ai.toml` beside `config.toml`.
pub fn path_beside(config_file: &Path) -> PathBuf {
    config_file.with_file_name(FILE_NAME)
}

/// A clean provider name: one line, no hidden characters, at most [`MAX_NAME_CHARS`].
pub fn clean_name(raw: &str) -> Option<String> {
    crate::cleantext::name(raw, MAX_NAME_CHARS)
}

/// A model name: 1 to [`MAX_MODEL`] visible ASCII characters (they go into JSON and are shown).
pub fn valid_model(model: &str) -> bool {
    !model.is_empty()
        && model.len() <= MAX_MODEL
        && model.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

// ---------------------------------------------------------------------------
// URLs
// ---------------------------------------------------------------------------

/// Where requests to a provider go, from a checked URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    /// HTTPS (else plain HTTP to this computer).
    pub secure: bool,
    /// The host in lower case (an IPv6 literal with its brackets).
    pub host: String,
    /// The URL without a trailing `/`, to which the API paths are added.
    pub base: String,
}

/// Why a URL is not accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UrlError {
    Empty,
    TooLong,
    /// Neither `https://` nor `http://`.
    Scheme,
    /// `user@` in the URL (it would end up in logs and look like another host).
    UserInfo,
    Host,
    Port,
    /// A query, fragment, backslash, space or control character.
    Path,
    /// `http://` to another computer.
    PlainHttp,
}

impl UrlError {
    pub fn message(self) -> &'static str {
        match self {
            UrlError::Empty => crate::modules::ai::t("enter-the-url-of-the-provider"),
            UrlError::TooLong => crate::modules::ai::t("the-url-is-too-long"),
            UrlError::Scheme => crate::modules::ai::t("the-url-must-start-with-https-or-http-for"),
            UrlError::UserInfo => {
                crate::modules::ai::t("a-user-name-or-password-does-not-belong-in")
            }
            UrlError::Host => crate::modules::ai::t("the-url-has-no-valid-host-name"),
            UrlError::Port => crate::modules::ai::t("the-url-has-an-invalid-port"),
            UrlError::Path => crate::modules::ai::t("the-url-may-only-have-a-path-no-spaces-or"),
            UrlError::PlainHttp => {
                crate::modules::ai::t("plain-http-is-only-allowed-to-this-computer")
            }
        }
    }
}

/// `localhost`, `127.0.0.1` or `[::1]`: requests to it never leave this computer.
pub fn is_loopback(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

/// Checks a provider URL: `https://host[:port][/path]`, or `http://` with a loopback host.
pub fn check_url(url: &str) -> Result<Endpoint, UrlError> {
    let url = url.trim();
    if url.is_empty() {
        return Err(UrlError::Empty);
    }
    if url.len() > MAX_URL {
        return Err(UrlError::TooLong);
    }
    let lower = url.to_ascii_lowercase();
    let secure = if lower.starts_with("https://") {
        true
    } else if lower.starts_with("http://") {
        false
    } else {
        return Err(UrlError::Scheme);
    };
    let parts = crate::urlhost::split(url);
    if !parts.userinfo.is_empty() {
        return Err(UrlError::UserInfo);
    }
    let host = parts.host.to_ascii_lowercase();
    let host_ok = if let Some(inner) = host.strip_prefix('[') {
        inner.strip_suffix(']').is_some_and(|inner| {
            inner.contains(':')
                && inner
                    .chars()
                    .all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '.'))
        })
    } else {
        !host.is_empty()
            && !host.starts_with(['-', '.'])
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
    };
    if !host_ok {
        return Err(UrlError::Host);
    }
    let port_ok = parts.port.is_empty()
        || parts
            .port
            .strip_prefix(':')
            .and_then(|digits| {
                (!digits.is_empty() && digits.len() <= 5)
                    .then(|| digits.parse::<u32>().ok())
                    .flatten()
            })
            .is_some_and(|port| (1..=65535).contains(&port));
    if !port_ok {
        return Err(UrlError::Port);
    }
    let path_ok = parts
        .tail
        .chars()
        .all(|c| c.is_ascii_graphic() && !matches!(c, '?' | '#' | '\\' | '"' | '<' | '>' | '`'));
    if !path_ok {
        return Err(UrlError::Path);
    }
    if !secure && !is_loopback(&host) {
        return Err(UrlError::PlainHttp);
    }
    let base = url.trim_end_matches('/').to_owned();
    Ok(Endpoint { secure, host, base })
}

// ---------------------------------------------------------------------------
// The file
// ---------------------------------------------------------------------------

/// A provider being read.
#[derive(Default)]
struct Draft {
    line: usize,
    id: Option<String>,
    name: Option<String>,
    kind: Option<Kind>,
    url: Option<String>,
    model: String,
    approved: Option<String>,
}

/// Reads `ai.toml`; what is wrong comes back as notices (the rest is kept).
pub fn parse(text: &str) -> (Config, Vec<String>) {
    let mut config = Config::default();
    let mut notices = Vec::new();
    let mut draft: Option<Draft> = None;
    let finish = |draft: Option<Draft>, config: &mut Config, notices: &mut Vec<String>| {
        let Some(draft) = draft else {
            return;
        };
        let line = draft.line.to_string();
        let problem = |notices: &mut Vec<String>, what: &str| {
            notices.push(crate::modules::ai::ta(
                "ai-toml-line-line-the-provider-is-left-out",
                &[("line", &line), ("what", what)],
            ));
        };
        let (Some(id), Some(name), Some(kind), Some(url)) =
            (draft.id, draft.name, draft.kind, draft.url)
        else {
            problem(
                notices,
                crate::modules::ai::t("id-name-kind-and-url-are-needed"),
            );
            return;
        };
        let id_ok = !id.is_empty()
            && id.len() <= 16
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
        if !id_ok || config.provider(&id).is_some() {
            problem(notices, crate::modules::ai::t("its-id-is-invalid-or-taken"));
            return;
        }
        if config.providers.len() >= MAX_PROVIDERS {
            problem(notices, crate::modules::ai::t("too-many-providers"));
            return;
        }
        let model = if draft.model.is_empty() || valid_model(&draft.model) {
            draft.model
        } else {
            String::new()
        };
        config.providers.push(Provider {
            id,
            name,
            kind,
            url,
            model,
            approved: draft.approved,
        });
    };
    let mut in_provider = false;
    for (index, raw) in text.lines().enumerate() {
        let number = index + 1;
        match parse_line(raw) {
            Some(Line::Blank) => {}
            Some(Line::TableArray(name)) if name == "provider" => {
                finish(draft.take(), &mut config, &mut notices);
                draft = Some(Draft {
                    line: number,
                    ..Draft::default()
                });
                in_provider = true;
            }
            Some(Line::Pair(key, value)) => match (in_provider, key.as_str(), value) {
                (false, "enabled", Value::Bool(on)) => config.enabled = on,
                (true, key, Value::Str(text)) => {
                    let Some(draft) = draft.as_mut() else {
                        continue;
                    };
                    match key {
                        "id" => draft.id = Some(text),
                        "name" => draft.name = clean_name(&text),
                        "kind" => draft.kind = Kind::from_id(&text),
                        "url" if text.len() <= MAX_URL => draft.url = Some(text.trim().to_owned()),
                        "model" => draft.model = text,
                        "approved" if text.len() <= MAX_URL => draft.approved = Some(text),
                        _ => {}
                    }
                }
                _ => notices.push(crate::modules::ai::ta(
                    "ai-toml-line-line-not-understood-ignored",
                    &[("line", &number.to_string())],
                )),
            },
            _ => notices.push(crate::modules::ai::ta(
                "ai-toml-line-line-not-understood-ignored",
                &[("line", &number.to_string())],
            )),
        }
    }
    finish(draft.take(), &mut config, &mut notices);
    notices.truncate(10);
    (config, notices)
}

/// The text of `ai.toml`.
pub fn serialize(config: &Config) -> String {
    let mut out = String::from(
        "# Patina's AI assistant (see the documentation, \"AI assistant\"). API keys are never\n\
         # kept here, only in the system keyring.\n",
    );
    out += &format!("enabled = {}\n", config.enabled);
    for provider in config.providers.iter().take(MAX_PROVIDERS) {
        out += "\n[[provider]]\n";
        out += &format!("id = {}\n", quote(&provider.id));
        out += &format!("name = {}\n", quote(&provider.name));
        out += &format!("kind = {}\n", quote(provider.kind.id()));
        out += &format!("url = {}\n", quote(&provider.url));
        out += &format!("model = {}\n", quote(&provider.model));
        if let Some(approved) = &provider.approved {
            out += &format!("approved = {}\n", quote(approved));
        }
    }
    out
}

/// Reads `path` (missing: the defaults, AI off).
pub fn load(path: &Path) -> (Config, Vec<String>) {
    match crate::config::read_capped_to(path, MAX_FILE) {
        Ok(bytes) if bytes.len() as u64 > MAX_FILE => (
            Config::default(),
            vec![crate::modules::ai::t("ai-toml-is-too-large-the-ai-assistant-stays").to_owned()],
        ),
        Ok(bytes) => parse(&String::from_utf8_lossy(&bytes)),
        // A missing folder (or a file in its place) is reported by the main settings already.
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            (Config::default(), Vec::new())
        }
        Err(error) => (
            Config::default(),
            vec![crate::modules::ai::ta(
                "ai-toml-could-not-be-read-error-the-ai",
                &[("error", &error.to_string())],
            )],
        ),
    }
}

/// Writes `path` atomically (mode 600, folder 700).
pub fn save(path: &Path, config: &Config) -> std::io::Result<()> {
    use std::io::Write;
    let text = serialize(config);
    crate::config::write_atomic(path, |file| file.write_all(text.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(url: &str) -> Provider {
        Provider {
            id: "p1".into(),
            name: "Here".into(),
            kind: Kind::Ollama,
            url: url.into(),
            model: "llama3:8b".into(),
            approved: Some(url.into()),
        }
    }

    #[test]
    fn only_https_or_http_to_this_computer_is_accepted() {
        for good in [
            "https://api.openai.com/v1",
            "https://ai.example.org:8443/openai/v1/",
            "http://localhost:11434",
            "http://127.0.0.1:8080/v1",
            "http://[::1]:11434",
            "HTTPS://Example.COM",
        ] {
            assert!(check_url(good).is_ok(), "{good}");
        }
        let endpoint = check_url("https://ai.example.org:8443/openai/v1/").unwrap();
        assert_eq!(endpoint.base, "https://ai.example.org:8443/openai/v1");
        assert!(endpoint.secure);
        assert_eq!(
            check_url("http://localhost:11434").unwrap().host,
            "localhost"
        );
        for (bad, why) in [
            ("", UrlError::Empty),
            ("ftp://example.org", UrlError::Scheme),
            ("example.org", UrlError::Scheme),
            ("http://example.org", UrlError::PlainHttp),
            ("http://192.168.1.5:11434", UrlError::PlainHttp),
            ("http://localhost.evil.com", UrlError::PlainHttp),
            ("http://127.0.0.2", UrlError::PlainHttp),
            ("https://user:pw@example.org", UrlError::UserInfo),
            ("http://localhost@evil.com", UrlError::UserInfo),
            ("https://exa mple.org", UrlError::Host),
            ("https://", UrlError::Host),
            ("https://ex%41mple.org", UrlError::Host),
            ("https://example.org:0", UrlError::Port),
            ("https://example.org:99999", UrlError::Port),
            ("https://example.org/v1?key=x", UrlError::Path),
            ("https://example.org/v1#x", UrlError::Path),
            ("https://example.org/a\u{7}b", UrlError::Path),
        ] {
            assert_eq!(check_url(bad), Err(why), "{bad:?}");
        }
        assert_eq!(
            check_url(&format!("https://e.org/{}", "a".repeat(MAX_URL))),
            Err(UrlError::TooLong)
        );
    }

    #[test]
    fn approval_belongs_to_the_url() {
        let mut p = provider("http://localhost:11434");
        assert!(p.is_approved());
        p.url = "http://127.0.0.1:11434".into();
        assert!(!p.is_approved(), "another URL needs its own approval");
        p.approved = None;
        assert!(!p.is_approved());
        // An approved URL that is no longer accepted (a file edited by hand) is not approved.
        let mut bad = provider("http://example.org");
        bad.approved = Some(bad.url.clone());
        assert!(!bad.is_approved());
    }

    #[test]
    fn the_file_reads_back_as_written_and_bad_entries_are_left_out() {
        let config = Config {
            enabled: true,
            providers: vec![
                provider("http://localhost:11434"),
                Provider {
                    id: "p2".into(),
                    name: "Cloud \"one\"".into(),
                    kind: Kind::OpenAi,
                    url: "https://api.openai.com/v1".into(),
                    model: "gpt-4o-mini".into(),
                    approved: None,
                },
            ],
        };
        let text = serialize(&config);
        assert!(
            !text
                .lines()
                .any(|line| line.contains("key") && !line.starts_with('#')),
            "no key setting: {text}"
        );
        assert_eq!(parse(&text), (config.clone(), Vec::new()));
        assert_eq!(config.free_id(&Default::default()), "p3");
        assert_eq!(config.free_id(&["p3".to_owned()].into()), "p4");
        let (read, notices) = parse(
            "enabled = true\nwhatever = 1\n[[provider]]\nname = \"x\"\n\
             [[provider]]\nid = \"p1\"\nname = \"a\"\nkind = \"ollama\"\nurl = \"http://localhost\"\n\
             [[provider]]\nid = \"p1\"\nname = \"b\"\nkind = \"ollama\"\nurl = \"http://localhost\"\n\
             [[provider]]\nid = \"p2\"\nname = \"c\"\nkind = \"gemini\"\nurl = \"https://x\"\n",
        );
        assert!(read.enabled);
        assert_eq!(read.providers.len(), 1);
        assert_eq!(notices.len(), 4, "{notices:?}");
        // Off by default.
        assert!(!parse("").0.enabled);
        assert!(!Config::default().enabled);
    }

    #[test]
    fn the_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::test_dir::TempDir::new();
        let path = dir.join("cfg").join(FILE_NAME);
        save(&path, &Config::default()).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let dir_mode = std::fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(load(&path).0, Config::default());
        assert_eq!(
            load(&dir.join("missing.toml")),
            (Config::default(), Vec::new())
        );
    }
}
