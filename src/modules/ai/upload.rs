// SPDX-License-Identifier: GPL-3.0-or-later
//! The optional upload of a document to a BookStack wiki (`POST /api/pages`), off until the user
//! sets up a target in the documentation card and approves its address.
//!
//! The target is kept in `wiki.toml` next to the config file (mode 0600): its URL, the URL the
//! user approved, and the book the pages go to. The API token (`id:secret`) is in the system
//! keyring in the slot [`SLOT`], never in a file or a log, bound to the URL it was saved for
//! (a changed URL drops it; one saved for another URL is never sent). Like the AI providers,
//! the address must be HTTPS, or plain HTTP to this computer ([`provider::check_url`]); a target whose URL
//! changed after it was approved gets nothing. Only [`check`] makes the [`Ready`] target that
//! [`send`] takes, and the card asks before every upload, showing the target and the title.
//!
//! Confluence has its own module (`confluence_upload.rs`, same rules), since its API wants its
//! storage format rather than Markdown.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};

use super::provider::{self, Endpoint, UrlError};
use crate::config::{parse_line, Line, Value as TomlValue};
use crate::plugin::secret::{SecretError, SecretStore, Token};
use crate::updater::Timeouts;

/// The file of the target, next to the config file.
pub const FILE_NAME: &str = "wiki.toml";
/// The keyring slot of the BookStack token (plugin names have no `:`).
pub const SLOT: &str = "docs:bookstack";
/// The key attribute of the token's item.
pub const KEY_ATTR: &str = "bookstack-token";
/// The largest `wiki.toml` read.
const MAX_FILE: u64 = 16 << 10;
/// The most of an answer read.
pub(super) const MAX_ANSWER: u64 = 256 << 10;
/// The longest error text shown.
const MAX_ERROR_CHARS: usize = 200;

pub(super) const TIMEOUTS: Timeouts = Timeouts {
    connect: Duration::from_secs(10),
    read: Duration::from_secs(30),
    total: Duration::from_secs(60),
};

/// `wiki.toml` next to `config_file`.
pub fn path_beside(config_file: &Path) -> PathBuf {
    config_file.with_file_name(FILE_NAME)
}

/// A BookStack instance and the book new pages go to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Target {
    /// The address of the wiki (`https://wiki.example.org`).
    pub url: String,
    /// The URL the user approved (uploads only go there while it is `url`).
    pub approved: Option<String>,
    /// The id of the book (BookStack shows it in the book's API listing).
    pub book_id: u64,
}

impl Target {
    pub fn is_approved(&self) -> bool {
        self.approved.as_deref() == Some(self.url.as_str())
    }
}

/// Reads `wiki.toml` (missing: no target).
pub fn load(path: &Path) -> Option<Target> {
    let bytes = crate::config::read_capped_to(path, MAX_FILE).ok()?;
    if bytes.len() as u64 > MAX_FILE {
        return None;
    }
    parse(&String::from_utf8_lossy(&bytes))
}

/// The target in the text of `wiki.toml`, if it has a complete one.
pub fn parse(text: &str) -> Option<Target> {
    let mut target = Target::default();
    let mut in_table = false;
    for line in text.lines() {
        match parse_line(line) {
            Some(Line::Table(name)) => in_table = name == "bookstack",
            Some(Line::Pair(key, value)) if in_table => match (key.as_str(), value) {
                ("url", TomlValue::Str(url)) if url.len() <= provider::MAX_URL => {
                    target.url = url.trim().to_owned();
                }
                ("approved", TomlValue::Str(url)) if url.len() <= provider::MAX_URL => {
                    target.approved = Some(url);
                }
                ("book_id", TomlValue::Int(id)) if id > 0 => target.book_id = id as u64,
                _ => {}
            },
            _ => {}
        }
    }
    (!target.url.is_empty() && target.book_id > 0).then_some(target)
}

pub fn serialize(target: &Target) -> String {
    let mut out = String::from(
        "# The wiki that documentation from command blocks may be uploaded to (see the\n\
         # documentation, \"Documentation from command blocks\"). The token is never kept here,\n\
         # only in the system keyring.\n\n[bookstack]\n",
    );
    out += &format!("url = {}\n", crate::config::quote(&target.url));
    if let Some(approved) = &target.approved {
        out += &format!("approved = {}\n", crate::config::quote(approved));
    }
    out += &format!("book_id = {}\n", target.book_id);
    out
}

/// Writes `wiki.toml` (0600).
pub fn save(path: &Path, target: &Target) -> std::io::Result<()> {
    use std::io::Write;
    let text = serialize(target);
    crate::config::write_atomic(path, |file| file.write_all(text.as_bytes()))
}

/// The token in the keyring for the wiki at `url` (one saved for another address, or without
/// one, is an error: it is never sent, see `ai::keys::bind`).
pub fn token(store: &dyn SecretStore, url: &str) -> Result<Option<Token>, SecretError> {
    super::keys::get_bound(
        store,
        SLOT,
        KEY_ATTR,
        url,
        crate::modules::ai::t("the-wiki-token-was-saved-for-another-address"),
    )
}

/// The token of BookStack from its two parts (`id:secret`); `None` if one is empty or holds a
/// character no header takes.
pub fn make_token(id: &str, secret: &str) -> Option<Token> {
    let (id, secret) = (id.trim(), secret.trim());
    if id.is_empty() || secret.is_empty() || id.contains(':') {
        return None;
    }
    Token::new(&format!("{id}:{secret}"))
}

/// Saves `token` for the wiki at `url`.
pub fn set_token(store: &dyn SecretStore, url: &str, token: &Token) -> Result<(), SecretError> {
    let label = "Patina wiki upload: BookStack API token";
    super::keys::set_bound(store, SLOT, KEY_ATTR, label, url, token)
}

pub fn delete_token(store: &dyn SecretStore) -> Result<(), SecretError> {
    store.delete(SLOT)
}

/// A target uploads may go to (only [`check`] makes one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ready {
    endpoint: Endpoint,
    book_id: u64,
}

impl Ready {
    /// The address shown in the question before an upload.
    pub fn base(&self) -> &str {
        &self.endpoint.base
    }
}

/// Why nothing may be uploaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotReady {
    /// No target set up.
    None,
    /// The target's URL is not the approved one.
    NotApproved,
    Url(UrlError),
}

impl NotReady {
    pub fn message(&self) -> String {
        match self {
            NotReady::None => crate::modules::ai::t("no-wiki-is-set-up-for-uploads").to_owned(),
            NotReady::NotApproved => {
                crate::modules::ai::t("the-wiki-s-address-is-not-approved-save-it").to_owned()
            }
            NotReady::Url(error) => {
                crate::modules::ai::ta("not-sent-reason", &[("reason", error.message())])
            }
        }
    }
}

/// The target as uploads may use it: set up, its URL approved, HTTPS (or HTTP to this computer).
pub fn check(target: Option<&Target>) -> Result<Ready, NotReady> {
    let target = target.ok_or(NotReady::None)?;
    let endpoint = provider::check_url(&target.url).map_err(NotReady::Url)?;
    if !target.is_approved() {
        return Err(NotReady::NotApproved);
    }
    Ok(Ready {
        endpoint,
        book_id: target.book_id,
    })
}

/// The JSON body of a new page.
pub fn page_body(book_id: u64, title: &str, markdown: &str) -> String {
    json!({ "book_id": book_id, "name": title, "markdown": markdown }).to_string()
}

/// Creates the page `title` with `markdown` in the target's book; the answer is the page's
/// address (or its id), the error a sentence. Blocking: on a background thread.
pub fn send(ready: &Ready, token: &Token, title: &str, markdown: &str) -> Result<String, String> {
    let url = format!("{}/api/pages", ready.endpoint.base);
    let body = page_body(ready.book_id, title, markdown);
    let auth = format!("Token {}", token.expose());
    let error_text = |value: &Value| {
        let error = value.get("error")?;
        error
            .get("message")
            .unwrap_or(error)
            .as_str()
            .map(str::to_owned)
    };
    let value = post_json(&ready.endpoint, &url, &auth, &[], &body, token, error_text)?;
    let slug = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .filter(|slug| valid_slug(slug))
    };
    if let (Some(book), Some(page)) = (slug("book_slug"), slug("slug")) {
        return Ok(format!("{}/books/{book}/page/{page}", ready.endpoint.base));
    }
    match value.get("id").and_then(Value::as_u64) {
        Some(id) => Ok(crate::modules::ai::ta(
            "page-id",
            &[("id", &id.to_string())],
        )),
        None => Ok(crate::modules::ai::t("a-new-page").to_owned()),
    }
}

/// A slug of BookStack as it may go into the address shown.
fn valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 200
        && slug
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// Posts the JSON `body` to `url` of `endpoint` with the `Authorization` header `auth` (and
/// `extra` headers) and reads the JSON answer (`Null` if it is none). An error status is a
/// sentence with the text `error_text` finds in the answer; `token` never shows in one.
pub(super) fn post_json(
    endpoint: &Endpoint,
    url: &str,
    auth: &str,
    extra: &[(&str, &str)],
    body: &str,
    token: &Token,
    error_text: impl FnOnce(&Value) -> Option<String>,
) -> Result<Value, String> {
    let mut request = super::client::agent(endpoint.secure, TIMEOUTS)
        .post(url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .header("Authorization", auth);
    for (name, value) in extra {
        request = request.header(*name, *value);
    }
    let mut response = request.send(body.as_bytes()).map_err(|error| {
        crate::modules::ai::ta(
            "the-wiki-could-not-be-reached-error",
            &[("error", &shown(&error.to_string(), token))],
        )
    })?;
    let status = response.status().as_u16();
    let mut answer = Vec::new();
    let _ = response
        .body_mut()
        .with_config()
        .limit(MAX_ANSWER)
        .reader()
        .take(MAX_ANSWER)
        .read_to_end(&mut answer);
    let value = serde_json::from_slice::<Value>(&answer).unwrap_or(Value::Null);
    if (200..300).contains(&status) {
        return Ok(value);
    }
    let text = error_text(&value)
        .map(|text| shown(&text, token))
        .unwrap_or_default();
    Err(if text.is_empty() {
        crate::modules::ai::ta(
            "the-wiki-answered-with-error-status",
            &[("status", &status.to_string())],
        )
    } else {
        crate::modules::ai::ta(
            "the-wiki-answered-with-error-status-text",
            &[("status", &status.to_string()), ("text", &text)],
        )
    })
}

/// A text from the wiki or the transport, on one line, without the credential: neither as
/// typed, nor its secret half, nor in base64 (as `Basic` sends it), nor the word after an echoed
/// `Basic` or `Bearer`.
pub(super) fn shown(text: &str, token: &Token) -> String {
    let mut text = text.replace(token.expose(), "***");
    if let Some((_, secret)) = token.expose().split_once(':') {
        text = text.replace(secret, "***");
    }
    let encoded = crate::plugin::file::encode_base64(token.expose().as_bytes());
    text = text.replace(&encoded, "***");
    text = text.replace(encoded.trim_end_matches('='), "***");
    crate::cleantext::one_line_max(&mask_schemes(&text), MAX_ERROR_CHARS)
}

/// `text` with the word after `Basic ` or `Bearer ` (any case) as `***`.
fn mask_schemes(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let (mut last, mut i) = (0, 0);
    while i < bytes.len() {
        let after = [&b"basic "[..], b"bearer "].iter().find_map(|scheme| {
            let at = bytes.get(i..i + scheme.len())?;
            let word = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            (word && at.eq_ignore_ascii_case(scheme)).then_some(i + scheme.len())
        });
        let Some(after) = after else {
            i += 1;
            continue;
        };
        // ASCII up to here, so every index is on a character boundary.
        let start = after + bytes[after..].iter().take_while(|&&b| b == b' ').count();
        let end = text[start..]
            .find(char::is_whitespace)
            .map_or(text.len(), |len| start + len);
        if end > start {
            out.push_str(&text[last..start]);
            out += "***";
            last = end;
        }
        i = end.max(after);
    }
    out.push_str(&text[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::secret::MemoryStore;

    #[test]
    fn the_target_file_round_trips_without_the_token() {
        let target = Target {
            url: "https://wiki.example.org".into(),
            approved: Some("https://wiki.example.org".into()),
            book_id: 7,
        };
        let text = serialize(&target);
        assert_eq!(parse(&text), Some(target.clone()));
        assert!(!text.contains("token ="));
        assert_eq!(parse("[bookstack]\nurl = \"https://w\"\n"), None, "no book");
        assert_eq!(
            parse("url = \"https://w\"\nbook_id = 1\n"),
            None,
            "outside the table"
        );
        let dir = crate::test_dir::TempDir::new();
        let path = path_beside(&dir.join("config.toml"));
        save(&path, &target).unwrap();
        assert_eq!(load(&path), Some(target));
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn only_an_approved_secure_or_local_target_is_ready() {
        let mut target = Target {
            url: "https://wiki.example.org/".into(),
            approved: None,
            book_id: 3,
        };
        assert_eq!(check(None), Err(NotReady::None));
        assert_eq!(check(Some(&target)), Err(NotReady::NotApproved));
        target.approved = Some(target.url.clone());
        let ready = check(Some(&target)).expect("ready");
        assert_eq!(ready.base(), "https://wiki.example.org");
        target.url = "http://wiki.example.org".into();
        target.approved = Some(target.url.clone());
        assert_eq!(
            check(Some(&target)),
            Err(NotReady::Url(UrlError::PlainHttp))
        );
        target.url = "http://127.0.0.1:8080".into();
        assert_eq!(check(Some(&target)), Err(NotReady::NotApproved));
        target.approved = Some(target.url.clone());
        assert!(check(Some(&target)).is_ok(), "plain HTTP to this computer");
    }

    #[test]
    fn the_token_joins_its_parts_and_lives_in_its_own_slot() {
        assert!(make_token("id", "").is_none());
        assert!(make_token("a:b", "c").is_none());
        assert!(make_token("id", "with space").is_none());
        let token = make_token(" abc ", "s3cret").expect("a token");
        assert_eq!(token.expose(), "abc:s3cret");
        // An error text never shows the token, not even its secret half.
        assert_eq!(shown("bad abc:s3cret, s3cret", &token), "bad ***, ***");
        let store = MemoryStore::default();
        let url = "https://wiki.example.org";
        set_token(&store, url, &token).unwrap();
        assert_eq!(self::token(&store, url), Ok(Some(token)));
        assert!(self::token(&store, "https://other.example.org").is_err());
        assert!(store.kept("ai:docs").is_empty());
        delete_token(&store).unwrap();
        assert_eq!(self::token(&store, url), Ok(None));
    }

    #[test]
    fn the_page_body_carries_book_title_and_markdown() {
        let body: Value = serde_json::from_str(&page_body(4, "T \"q\"", "# T\n")).unwrap();
        assert_eq!(body["book_id"], 4);
        assert_eq!(body["name"], "T \"q\"");
        assert_eq!(body["markdown"], "# T\n");
        assert!(valid_slug("restart-nginx_2"));
        assert!(!valid_slug("a/b") && !valid_slug(""));
    }
}
