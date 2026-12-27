// SPDX-License-Identifier: GPL-3.0-or-later
//! The optional upload of a document to Confluence (Cloud or Data Center): a new page in a space,
//! under a parent page if one is set, through the REST API both share
//! (`POST {base}/rest/api/content`, the body in the storage format of `confluence.rs`). Off
//! until the user sets up a target in the documentation card and approves its address, like the
//! BookStack upload (`upload.rs`), whose rules it follows:
//!
//! - The target is kept in `confluence.toml` next to the config file (mode 0600): its URL, the
//!   URL the user approved, the space key and the parent page.
//! - The credential is in the system keyring in the slot [`SLOT`], bound to the URL it was saved
//!   for (a changed URL drops it; one saved for another URL is never sent). Confluence Cloud
//!   takes the account's e-mail and an API token as HTTP Basic, Data Center a personal access
//!   token as Bearer; the keyring keeps `e-mail:token` for the first and the bare token for the
//!   second, so [`authorization`] tells them apart by the `:` (no Atlassian token holds one).
//! - The address must be HTTPS, or plain HTTP to this computer ([`provider::check_url`]); no
//!   redirect is followed. Only [`check`] makes the [`Ready`] target that [`send`] takes.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::provider::{self, Endpoint};
use super::upload::{self, NotReady};
use crate::config::{parse_line, Line, Value as TomlValue};
use crate::i18n::{fill, tr};
use crate::plugin::secret::{SecretError, SecretStore, Token};

/// The file of the target, next to the config file.
pub const FILE_NAME: &str = "confluence.toml";
/// The keyring slot of the Confluence credential (plugin names have no `:`).
pub const SLOT: &str = "docs:confluence";
/// The key attribute of the credential's item.
pub const KEY_ATTR: &str = "confluence-token";
/// The largest `confluence.toml` read.
const MAX_FILE: u64 = 16 << 10;
/// The longest space key taken (Confluence allows 255).
pub const MAX_SPACE: usize = 255;
/// The longest e-mail address taken.
pub const MAX_EMAIL: usize = 254;

/// `confluence.toml` next to `config_file`.
pub fn path_beside(config_file: &Path) -> PathBuf {
    config_file.with_file_name(FILE_NAME)
}

/// A Confluence site, the space new pages go to and their parent page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Target {
    /// The address of the site, with its context path (`https://example.atlassian.net/wiki`,
    /// `https://confluence.example.org`).
    pub url: String,
    /// The URL the user approved (uploads only go there while it is `url`).
    pub approved: Option<String>,
    /// The key of the space (`OPS`, or `~user` for a personal space).
    pub space: String,
    /// The id of the page new pages go under (none: the space's top level).
    pub parent: Option<u64>,
}

impl Target {
    pub fn is_approved(&self) -> bool {
        self.approved.as_deref() == Some(self.url.as_str())
    }
}

/// A space key as Confluence makes them: letters, digits, `~` (personal spaces), `_`, `-`, `.`.
pub fn valid_space(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_SPACE
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '~' | '_' | '-' | '.'))
}

/// Reads `confluence.toml` (missing: no target).
pub fn load(path: &Path) -> Option<Target> {
    let bytes = crate::config::read_capped_to(path, MAX_FILE).ok()?;
    if bytes.len() as u64 > MAX_FILE {
        return None;
    }
    parse(&String::from_utf8_lossy(&bytes))
}

/// The target in the text of `confluence.toml`, if it has a complete one.
pub fn parse(text: &str) -> Option<Target> {
    let mut target = Target::default();
    let mut in_table = false;
    for line in text.lines() {
        match parse_line(line) {
            Some(Line::Table(name)) => in_table = name == "confluence",
            Some(Line::Pair(key, value)) if in_table => match (key.as_str(), value) {
                ("url", TomlValue::Str(url)) if url.len() <= provider::MAX_URL => {
                    target.url = url.trim().to_owned();
                }
                ("approved", TomlValue::Str(url)) if url.len() <= provider::MAX_URL => {
                    target.approved = Some(url);
                }
                ("space", TomlValue::Str(space)) if valid_space(&space) => target.space = space,
                ("parent", TomlValue::Int(id)) if id > 0 => target.parent = Some(id as u64),
                _ => {}
            },
            _ => {}
        }
    }
    (!target.url.is_empty() && !target.space.is_empty()).then_some(target)
}

pub fn serialize(target: &Target) -> String {
    let mut out = String::from(
        "# The Confluence site that documentation from command blocks may be uploaded to (see the\n\
         # documentation, \"Documentation from command blocks\"). The token is never kept here,\n\
         # only in the system keyring.\n\n[confluence]\n",
    );
    out += &format!("url = {}\n", crate::config::quote(&target.url));
    if let Some(approved) = &target.approved {
        out += &format!("approved = {}\n", crate::config::quote(approved));
    }
    out += &format!("space = {}\n", crate::config::quote(&target.space));
    if let Some(parent) = target.parent {
        out += &format!("parent = {parent}\n");
    }
    out
}

/// Writes `confluence.toml` (0600).
pub fn save(path: &Path, target: &Target) -> std::io::Result<()> {
    use std::io::Write;
    let text = serialize(target);
    crate::config::write_atomic(path, |file| file.write_all(text.as_bytes()))
}

/// The credential in the keyring for the site at `url` (one saved for another address, or
/// without one, is an error: it is never sent, see `ai::keys::bind`).
pub fn token(store: &dyn SecretStore, url: &str) -> Result<Option<Token>, SecretError> {
    match store.get(SLOT, KEY_ATTR)? {
        None => Ok(None),
        Some(kept) => super::keys::unbind(url, &kept).map(Some).ok_or_else(|| {
            SecretError::Failed(
                tr("The Confluence token was saved for another address; enter it again in the Confluence settings.")
                    .to_owned(),
            )
        }),
    }
}

/// The credential from the e-mail (Cloud; empty for Data Center) and the token; `None` if the
/// token is empty, holds a character no header takes, or the e-mail is no address.
pub fn make_token(email: &str, token: &str) -> Option<Token> {
    let (email, token) = (email.trim(), token.trim());
    if token.contains(':') {
        return None;
    }
    if email.is_empty() {
        return Token::new(token);
    }
    let address = email.len() <= MAX_EMAIL && !email.contains(':') && {
        let (user, host) = email.split_once('@').unwrap_or_default();
        !user.is_empty() && host.contains('.') && !host.contains('@')
    };
    if !address || token.is_empty() {
        return None;
    }
    Token::new(&format!("{email}:{token}"))
}

/// The `Authorization` header for the kept credential: Basic for `e-mail:token` (Cloud),
/// Bearer for a personal access token (Data Center).
pub fn authorization(token: &Token) -> String {
    let text = token.expose();
    if text.contains(':') {
        format!(
            "Basic {}",
            crate::plugin::file::encode_base64(text.as_bytes())
        )
    } else {
        format!("Bearer {text}")
    }
}

/// Saves `token` for the site at `url`.
pub fn set_token(store: &dyn SecretStore, url: &str, token: &Token) -> Result<(), SecretError> {
    let bound = super::keys::bind(url, token)
        .ok_or_else(|| SecretError::Failed(tr("The key is too long to be saved.").to_owned()))?;
    store.set(
        SLOT,
        KEY_ATTR,
        "Patina Confluence upload: API token",
        &bound,
    )
}

pub fn delete_token(store: &dyn SecretStore) -> Result<(), SecretError> {
    store.delete(SLOT)
}

/// A target uploads may go to (only [`check`] makes one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ready {
    endpoint: Endpoint,
    space: String,
    parent: Option<u64>,
}

impl Ready {
    /// The address shown in the question before an upload.
    pub fn base(&self) -> &str {
        &self.endpoint.base
    }

    pub fn space(&self) -> &str {
        &self.space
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
        space: target.space.clone(),
        parent: target.parent,
    })
}

/// The JSON body of a new page with `storage` (the storage format) as its content.
pub fn page_body(space: &str, parent: Option<u64>, title: &str, storage: &str) -> String {
    let mut body = json!({
        "type": "page",
        "title": title,
        "space": { "key": space },
        "body": { "storage": { "value": storage, "representation": "storage" } },
    });
    if let Some(parent) = parent {
        body["ancestors"] = json!([{ "id": parent }]);
    }
    body.to_string()
}

/// Creates the page `title` with `storage` in the target's space; the answer is the page's
/// address (or its id), the error a sentence. Blocking: on a background thread.
pub fn send(ready: &Ready, token: &Token, title: &str, storage: &str) -> Result<String, String> {
    let url = format!("{}/rest/api/content", ready.endpoint.base);
    let body = page_body(&ready.space, ready.parent, title, storage);
    let auth = authorization(token);
    let result = super::client::agent(ready.endpoint.secure, upload::TIMEOUTS)
        .post(&url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .header("Authorization", &auth)
        // Confluence Data Center refuses writes without it (its XSRF check).
        .header("X-Atlassian-Token", "no-check")
        .send(body.as_bytes());
    let mut response = result.map_err(|error| {
        fill(
            tr("The wiki could not be reached: {error}"),
            &[("error", &shown(&error.to_string(), token))],
        )
    })?;
    let status = response.status().as_u16();
    let mut answer = Vec::new();
    let _ = response
        .body_mut()
        .with_config()
        .limit(upload::MAX_ANSWER)
        .reader()
        .take(upload::MAX_ANSWER)
        .read_to_end(&mut answer);
    let value = serde_json::from_slice::<Value>(&answer).ok();
    if !(200..300).contains(&status) {
        let text = value
            .as_ref()
            .and_then(|value| value.get("message"))
            .and_then(Value::as_str)
            .map(|text| shown(text, token))
            .unwrap_or_default();
        return Err(if text.is_empty() {
            fill(
                tr("The wiki answered with error {status}."),
                &[("status", &status.to_string())],
            )
        } else {
            fill(
                tr("The wiki answered with error {status}: {text}"),
                &[("status", &status.to_string()), ("text", &text)],
            )
        });
    }
    let value = value.unwrap_or(Value::Null);
    if let Some(path) = value
        .pointer("/_links/webui")
        .and_then(Value::as_str)
        .filter(|path| valid_path(path))
    {
        // The approved address, never the `base` the answer names.
        return Ok(format!("{}{path}", ready.endpoint.base));
    }
    match value.get("id").and_then(Value::as_str) {
        Some(id) if !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit()) => {
            Ok(fill(tr("page {id}"), &[("id", id)]))
        }
        _ => Ok(tr("a new page").to_owned()),
    }
}

/// A page path of Confluence (`_links.webui`) as it may go into the address shown.
fn valid_path(path: &str) -> bool {
    path.starts_with('/')
        && !path.starts_with("//")
        && path.len() <= 1000
        && path
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'<' | b'>' | b'\\'))
}

/// A text from the site or the transport, on one line, without the credential: neither as
/// typed, nor its secret half, nor in base64 (as `Basic` sends it), nor the word after an echoed
/// `Basic` or `Bearer`.
fn shown(text: &str, token: &Token) -> String {
    let mut text = text.replace(token.expose(), "***");
    if let Some((_, secret)) = token.expose().split_once(':') {
        text = text.replace(secret, "***");
    }
    let encoded = crate::plugin::file::encode_base64(token.expose().as_bytes());
    text = text.replace(&encoded, "***");
    text = text.replace(encoded.trim_end_matches('='), "***");
    upload::shown(&mask_schemes(&text), token)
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
    use crate::ai::provider::UrlError;
    use crate::plugin::secret::MemoryStore;

    #[test]
    fn the_target_file_round_trips_without_the_token() {
        let target = Target {
            url: "https://example.atlassian.net/wiki".into(),
            approved: Some("https://example.atlassian.net/wiki".into()),
            space: "OPS".into(),
            parent: Some(98_765),
        };
        let text = serialize(&target);
        assert_eq!(parse(&text), Some(target.clone()));
        assert!(!text.contains("token ="));
        let personal = Target {
            space: "~jdoe".into(),
            parent: None,
            ..target.clone()
        };
        assert_eq!(parse(&serialize(&personal)), Some(personal));
        assert_eq!(
            parse("[confluence]\nurl = \"https://w\"\n"),
            None,
            "no space"
        );
        assert_eq!(
            parse("[confluence]\nurl = \"https://w\"\nspace = \"a b\"\n"),
            None,
            "no valid space"
        );
        assert_eq!(parse("url = \"https://w\"\nspace = \"X\"\n"), None);
        let dir = crate::test_dir::TempDir::new();
        let path = path_beside(&dir.join("config.toml"));
        assert!(path.ends_with("confluence.toml"));
        save(&path, &target).unwrap();
        assert_eq!(load(&path), Some(target));
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn only_an_approved_secure_or_local_target_is_ready() {
        let mut target = Target {
            url: "https://confluence.example.org/".into(),
            approved: None,
            space: "OPS".into(),
            parent: None,
        };
        assert_eq!(check(None), Err(NotReady::None));
        assert_eq!(check(Some(&target)), Err(NotReady::NotApproved));
        target.approved = Some(target.url.clone());
        let ready = check(Some(&target)).expect("ready");
        assert_eq!(ready.base(), "https://confluence.example.org");
        assert_eq!(ready.space(), "OPS");
        target.url = "http://confluence.example.org".into();
        target.approved = Some(target.url.clone());
        assert_eq!(
            check(Some(&target)),
            Err(NotReady::Url(UrlError::PlainHttp))
        );
        target.url = "http://127.0.0.1:8090".into();
        assert_eq!(check(Some(&target)), Err(NotReady::NotApproved));
        target.approved = Some(target.url.clone());
        assert!(check(Some(&target)).is_ok(), "plain HTTP to this computer");
    }

    #[test]
    fn cloud_sends_basic_and_data_center_bearer() {
        assert!(make_token("", "").is_none());
        assert!(make_token("", "with space").is_none());
        assert!(make_token("", "a:b").is_none());
        assert!(make_token("no-address", "tok").is_none());
        assert!(make_token("a@b.org", "").is_none());
        assert!(make_token("a:x@b.org", "tok").is_none());
        let pat = make_token("", " NjM0Mzk2OTk0 ").expect("a PAT");
        assert_eq!(authorization(&pat), "Bearer NjM0Mzk2OTk0");
        let cloud = make_token(" ops@example.org ", "ATATT3x").expect("e-mail and token");
        assert_eq!(cloud.expose(), "ops@example.org:ATATT3x");
        assert_eq!(
            authorization(&cloud),
            format!(
                "Basic {}",
                crate::plugin::file::encode_base64(b"ops@example.org:ATATT3x")
            )
        );
        // Never shown, not even its secret half.
        assert_eq!(shown("bad ATATT3x here", &cloud), "bad *** here");
    }

    #[test]
    fn an_echoed_authorization_header_is_masked() {
        let cloud = make_token("ops@example.org", "ATATT3x").unwrap();
        let encoded = crate::plugin::file::encode_base64(b"ops@example.org:ATATT3x");
        assert_eq!(
            shown(
                &format!("bad header Authorization: Basic {encoded} here"),
                &cloud
            ),
            "bad header Authorization: Basic *** here"
        );
        assert_eq!(shown(&format!("got {encoded}."), &cloud), "got ***.");
        assert_eq!(
            shown(&format!("got {}!", encoded.trim_end_matches('=')), &cloud),
            "got ***!"
        );
        let pat = make_token("", "NjM0Mzk2OTk0").unwrap();
        assert_eq!(
            shown("sent AUTHORIZATION: bearer  NjM0Mz… (cut)", &pat),
            "sent AUTHORIZATION: bearer *** (cut)"
        );
        assert_eq!(shown("Basic", &pat), "Basic");
    }

    #[test]
    fn the_token_is_bound_to_its_address_and_lives_in_its_own_slot() {
        let store = MemoryStore::default();
        let url = "https://example.atlassian.net/wiki";
        let token = make_token("ops@example.org", "ATATT3x").unwrap();
        set_token(&store, url, &token).unwrap();
        assert_eq!(self::token(&store, url), Ok(Some(token)));
        assert!(self::token(&store, "https://evil.example.org/wiki").is_err());
        assert!(store.kept(upload::SLOT).is_empty());
        delete_token(&store).unwrap();
        assert_eq!(self::token(&store, url), Ok(None));
    }

    #[test]
    fn the_page_body_carries_space_parent_title_and_storage() {
        let body: Value =
            serde_json::from_str(&page_body("OPS", Some(12), "T \"q\"", "<p>x</p>")).unwrap();
        assert_eq!(body["type"], "page");
        assert_eq!(body["space"]["key"], "OPS");
        assert_eq!(body["title"], "T \"q\"");
        assert_eq!(body["ancestors"][0]["id"], 12);
        assert_eq!(body["body"]["storage"]["value"], "<p>x</p>");
        assert_eq!(body["body"]["storage"]["representation"], "storage");
        let body: Value = serde_json::from_str(&page_body("OPS", None, "T", "")).unwrap();
        assert!(body.get("ancestors").is_none());
        assert!(valid_path("/spaces/OPS/pages/123/Restart+nginx"));
        assert!(valid_path("/pages/viewpage.action?pageId=123"));
        assert!(!valid_path("//evil.org/x") && !valid_path("https://x") && !valid_path("/a b"));
        assert!(valid_space("OPS") && valid_space("~jdoe") && !valid_space("a b"));
    }
}
