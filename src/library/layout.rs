// SPDX-License-Identifier: GPL-3.0-or-later
//! The fixed folder structure of a team library repository, and the checks of what a user types
//! for a library (its git URL and branch).
//!
//! ```text
//! patina-library.toml           the manifest: format version and name (manifest.rs)
//! snippets/<slug>.toml          one snippet each, in the format of snippets.toml
//! runbooks/<slug>.md            one runbook each (Markdown, as in the runbooks folder)
//! hosts/<slug>.toml             one host list each, in the format of hosts.toml
//! rules/<slug>.toml             one rule each, in the format of rules.toml (always off)
//! host-info/<slug>.toml         one host info entry each, in the format of host-info.toml
//! plugin-data/<plugin>/<key>.txt  one value of a plugin's store (a key under `shared/`)
//! ```
//!
//! Everything else in the repository (a README, CI files, other folders) is left alone and
//! never read. A file that does not fit (a name with odd characters, a link, a submodule, a
//! file over [`MAX_ITEM_BYTES`]) is skipped and counted.
//!
//! Plain Rust (the fuzz crate compiles it).

use crate::i18n::tr;

/// The manifest file at the top of the repository.
pub const MANIFEST: &str = "patina-library.toml";
/// The most libraries Patina keeps.
pub const MAX_LIBRARIES: usize = 8;
/// The most items read from one library.
pub const MAX_ITEMS: usize = 1000;
/// The largest item file read (a runbook may be as large as a runbook file).
pub const MAX_ITEM_BYTES: usize = 256 << 10;
/// The most bytes of all items of one library together.
pub const MAX_TOTAL_BYTES: usize = 16 << 20;
/// The longest file name of an item (without its folder).
pub const MAX_FILE_NAME: usize = 100;
/// The longest slug made from an item's name.
const MAX_SLUG: usize = 60;
/// The longest URL of a library.
pub const MAX_URL_CHARS: usize = 500;
/// The longest branch name.
pub const MAX_BRANCH_CHARS: usize = 100;
/// The longest name of a library.
pub const MAX_NAME_CHARS: usize = 40;
/// Plugin store keys under this prefix can be shared through a library.
pub const SHARED_PREFIX: &str = "shared/";
/// The longest shared plugin store key (its file name must stay short).
pub const MAX_KEY_BYTES: usize = 160;

/// What an item of a library is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Snippet,
    Runbook,
    HostList,
    Rule,
    PluginData,
    HostInfo,
}

impl Kind {
    pub const ALL: [Kind; 6] = [
        Kind::Snippet,
        Kind::Runbook,
        Kind::HostList,
        Kind::Rule,
        Kind::PluginData,
        Kind::HostInfo,
    ];

    /// The folder of the kind in the repository.
    pub const fn folder(self) -> &'static str {
        match self {
            Kind::Snippet => "snippets",
            Kind::Runbook => "runbooks",
            Kind::HostList => "hosts",
            Kind::Rule => "rules",
            Kind::PluginData => "plugin-data",
            Kind::HostInfo => "host-info",
        }
    }

    const fn extension(self) -> &'static str {
        match self {
            Kind::Runbook => ".md",
            Kind::PluginData => ".txt",
            Kind::Snippet | Kind::HostList | Kind::Rule | Kind::HostInfo => ".toml",
        }
    }

    /// The kind as a list of changes names it.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Snippet => tr("Snippet"),
            Kind::Runbook => tr("Runbook"),
            Kind::HostList => tr("Host list"),
            Kind::Rule => tr("Rule"),
            Kind::PluginData => tr("Plugin data"),
            Kind::HostInfo => tr("Host info"),
        }
    }
}

/// Whether `name` can be the file name of an item: 1 to [`MAX_FILE_NAME`] bytes of ASCII letters,
/// digits, `.`, `_`, `-` (and `%` for plugin data), not starting with a dot or a dash.
fn file_name_ok(name: &str, percent: bool) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= MAX_FILE_NAME
        && bytes[0] != b'.'
        && bytes[0] != b'-'
        && bytes
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || b"._-".contains(&b) || (percent && b == b'%'))
}

/// The kind of the item at `path` in the repository (`/` between folders), or `None` when the
/// path is no item of the layout.
pub fn kind_of(path: &str) -> Option<Kind> {
    let mut parts = path.split('/');
    let folder = parts.next()?;
    let kind = Kind::ALL.into_iter().find(|kind| kind.folder() == folder)?;
    if kind == Kind::PluginData {
        let plugin = parts.next()?;
        let file = parts.next()?;
        let stem = file.strip_suffix(kind.extension())?;
        let ok = parts.next().is_none()
            && crate::plugin::valid_name(plugin)
            && file_name_ok(file, true)
            && decode_key(stem).is_some();
        return ok.then_some(kind);
    }
    let file = parts.next()?;
    (parts.next().is_none()
        && file_name_ok(file, false)
        && file.len() > kind.extension().len()
        && file.ends_with(kind.extension()))
    .then_some(kind)
}

/// A file name stem made from an item's name: lower-case ASCII letters and digits, other
/// characters as single dashes, at most 60 bytes; `item` when nothing is left.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= MAX_SLUG {
            break;
        }
    }
    let out = out.trim_matches('-');
    if out.is_empty() {
        "item".to_owned()
    } else {
        out.to_owned()
    }
}

/// A free path for a new item of `kind` named `name` (`plugin` for plugin data, where `name`
/// is the store key): `snippets/deploy.toml`, else `snippets/deploy-2.toml`, ...
pub fn free_path(
    kind: Kind,
    name: &str,
    plugin: Option<&str>,
    taken: impl Fn(&str) -> bool,
) -> Option<String> {
    if kind == Kind::PluginData {
        let path = format!(
            "{}/{}/{}{}",
            kind.folder(),
            plugin?,
            encode_key(name)?,
            kind.extension()
        );
        return (kind_of(&path) == Some(kind) && !taken(&path)).then_some(path);
    }
    let stem = slug(name);
    (1..=MAX_ITEMS + 1)
        .map(|n| match n {
            1 => format!("{}/{stem}{}", kind.folder(), kind.extension()),
            n => format!("{}/{stem}-{n}{}", kind.folder(), kind.extension()),
        })
        .find(|path| !taken(path))
}

/// The plugin of a plugin data path.
pub fn plugin_of(path: &str) -> Option<&str> {
    let rest = path.strip_prefix("plugin-data/")?;
    rest.split('/').next()
}

/// The store key of a plugin data path.
pub fn key_of(path: &str) -> Option<String> {
    let file = path.rsplit('/').next()?;
    decode_key(file.strip_suffix(Kind::PluginData.extension())?)
}

/// A shared store key as a file name stem: ASCII letters, digits, `.`, `_`, `-` as they are,
/// every other byte as `%XX`. `None` for a key that cannot be shared.
pub fn encode_key(key: &str) -> Option<String> {
    if !key_ok(key) {
        return None;
    }
    let mut out = String::new();
    for &b in key.as_bytes() {
        if b.is_ascii_alphanumeric() || b"_-".contains(&b) || (b == b'.' && !out.is_empty()) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    (out.len() + Kind::PluginData.extension().len() <= MAX_FILE_NAME).then_some(out)
}

/// The key of a file name stem written by [`encode_key`] (upper-case hex only, so that every
/// key has exactly one file name).
pub fn decode_key(stem: &str) -> Option<String> {
    let bytes = stem.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = stem.get(index + 1..index + 3)?;
            if !hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
            {
                return None;
            }
            out.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    let key = String::from_utf8(out).ok()?;
    (encode_key(&key).as_deref() == Some(stem)).then_some(key)
}

/// Whether a plugin store key can be shared: under [`SHARED_PREFIX`], at most
/// [`MAX_KEY_BYTES`], no control characters.
pub fn key_ok(key: &str) -> bool {
    key.len() > SHARED_PREFIX.len()
        && key.len() <= MAX_KEY_BYTES
        && key.starts_with(SHARED_PREFIX)
        && !key.chars().any(char::is_control)
}

/// Why a URL or branch is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Url,
    Password,
    /// A user name in an https URL.
    UserInfo,
    Branch,
    Name,
}

impl Refusal {
    pub fn message(self) -> &'static str {
        match self {
            Refusal::Url => tr("Use an https:// or ssh:// URL, user@host:path, a file:// URL or an absolute path."),
            Refusal::Password => tr("The URL must not contain a password: git asks your credential helper or ssh agent."),
            Refusal::UserInfo => tr("An https URL must not contain a user name or password: set up a git credential helper (git config credential.helper)."),
            Refusal::Branch => tr("The branch name is not valid."),
            Refusal::Name => tr("Give the library a name."),
        }
    }
}

/// Checks a library URL as the user typed it (trimmed). Allowed: `https://`, `ssh://`,
/// `file://`, an absolute path and the scp form `user@host:path`. Never a transport git runs a
/// program for (`ext::`), never one that starts with a dash (an option for git), no white space
/// or control characters, no password in it.
pub fn check_url(url: &str) -> Result<(), Refusal> {
    let count = url.chars().count();
    if count == 0
        || count > MAX_URL_CHARS
        || url.starts_with('-')
        || url.contains("::")
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(Refusal::Url);
    }
    let lower = url.to_ascii_lowercase();
    if let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("ssh://"))
    {
        let authority = rest.split('/').next().unwrap_or_default();
        let host = authority.rsplit('@').next().unwrap_or_default();
        // A port is 1 to 65535 in plain digits (git reads it, not Patina).
        if host.is_empty() || host.starts_with('-') || crate::hosts::split_port(host).is_none() {
            return Err(Refusal::Url);
        }
        match authority.rsplit_once('@') {
            Some((user, _)) if user.contains(':') => return Err(Refusal::Password),
            // A token often stands where the user name is: the credential helper knows it.
            Some(_) if lower.starts_with("https://") => return Err(Refusal::UserInfo),
            _ => {}
        }
        return Ok(());
    }
    if let Some(path) = url.strip_prefix("file://") {
        return if path.starts_with('/') {
            Ok(())
        } else {
            Err(Refusal::Url)
        };
    }
    if url.starts_with('/') {
        return Ok(());
    }
    if lower.contains("://") {
        return Err(Refusal::Url);
    }
    // The scp form: [user@]host:path, no slash before the colon.
    let Some((left, path)) = url.split_once(':') else {
        return Err(Refusal::Url);
    };
    let host = left.rsplit('@').next().unwrap_or_default();
    let host_ok = !host.is_empty()
        && !host.starts_with('-')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-_[]".contains(c));
    if !host_ok || left.contains('/') || path.is_empty() || path.starts_with('-') {
        return Err(Refusal::Url);
    }
    Ok(())
}

/// Checks a branch name: a safe subset of git's rules (letters, digits, `. _ / -`), never
/// starting with a dash or a slash, no `..`, `//`, `@{`, not ending in `/`, `.` or `.lock`.
pub fn check_branch(branch: &str) -> Result<(), Refusal> {
    let ok = !branch.is_empty()
        && branch.len() <= MAX_BRANCH_CHARS
        && branch
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c))
        && !branch.starts_with(['-', '/', '.'])
        && !branch.ends_with(['/', '.'])
        && !branch.ends_with(".lock")
        && !branch.contains("..")
        && !branch.contains("//")
        && !branch.contains("/.");
    ok.then_some(()).ok_or(Refusal::Branch)
}

/// A library name as typed: one line, at most [`MAX_NAME_CHARS`] characters.
pub fn clean_name(raw: &str) -> Result<String, Refusal> {
    crate::cleantext::name(raw.trim(), MAX_NAME_CHARS).ok_or(Refusal::Name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_paths_follow_the_layout() {
        assert_eq!(kind_of("snippets/deploy.toml"), Some(Kind::Snippet));
        assert_eq!(kind_of("runbooks/restart-db.md"), Some(Kind::Runbook));
        assert_eq!(kind_of("hosts/dns.toml"), Some(Kind::HostList));
        assert_eq!(kind_of("rules/disk-full.toml"), Some(Kind::Rule));
        assert_eq!(
            kind_of("plugin-data/alarm-list/shared%2Ffilters.txt"),
            Some(Kind::PluginData)
        );
        for path in [
            "README.md",
            "snippets/.hidden.toml",
            "snippets/-x.toml",
            "snippets/.toml",
            "snippets/a/b.toml",
            "snippets/deploy.md",
            "snippets/../x.toml",
            "snippets/a b.toml",
            "runbooks/x.markdown",
            "plugin-data/Bad/shared%2Fx.txt",
            "plugin-data/p/other.txt",
            "plugin-data/p/shared%2fx.txt",
            "plugin-data/p/x/y.txt",
            "patina-library.toml",
        ] {
            assert_eq!(kind_of(path), None, "{path}");
        }
    }

    #[test]
    fn keys_and_slugs_have_one_file_name_each() {
        assert_eq!(slug("Deploy: prod (EU)"), "deploy-prod-eu");
        assert_eq!(slug("ÄÖÜ"), "item");
        let encoded = encode_key("shared/filters/prod eu").unwrap();
        assert_eq!(encoded, "shared%2Ffilters%2Fprod%20eu");
        assert_eq!(
            decode_key(&encoded).as_deref(),
            Some("shared/filters/prod eu")
        );
        assert_eq!(encode_key("private"), None);
        assert_eq!(encode_key("shared/"), None);
        let path = free_path(Kind::PluginData, "shared/x", Some("demo"), |_| false).unwrap();
        assert_eq!(path, "plugin-data/demo/shared%2Fx.txt");
        assert_eq!(key_of(&path).as_deref(), Some("shared/x"));
        assert_eq!(plugin_of(&path), Some("demo"));
        let taken = |path: &str| path == "snippets/deploy.toml";
        assert_eq!(
            free_path(Kind::Snippet, "Deploy", None, taken).as_deref(),
            Some("snippets/deploy-2.toml")
        );
    }

    #[test]
    fn urls_and_branches_are_checked() {
        for url in [
            "https://git.example.com/ops/library.git",
            "ssh://git@git.example.com:2222/ops/library.git",
            "git@github.com:team/library.git",
            "file:///srv/git/library.git",
            "/srv/git/library.git",
        ] {
            assert_eq!(check_url(url), Ok(()), "{url}");
        }
        for url in [
            "ssh://git@git.example.com:0/x.git",
            "ssh://git.example.com:65536/x.git",
            "ssh://git.example.com:ab/x.git",
            "ssh://git.example.com:/x.git",
            "https://git.example.com:99999/x.git",
        ] {
            assert_eq!(check_url(url), Err(Refusal::Url), "{url}");
        }
        assert_eq!(
            check_url("https://bob:secret@git.example.com/x.git"),
            Err(Refusal::Password)
        );
        // No user name in an https URL either (a token often stands there).
        for url in [
            "https://ghp_token@github.com/team/x.git",
            "HTTPS://bob@git.example.com/x.git",
        ] {
            assert_eq!(check_url(url), Err(Refusal::UserInfo), "{url}");
        }
        assert!(Refusal::UserInfo.message().contains("credential helper"));
        for url in [
            "",
            "-uhelp",
            "ext::sh -c id",
            "http://git.example.com/x.git",
            "git://git.example.com/x.git",
            "file://relative",
            "relative/path",
            "host:-oProxyCommand=x",
            "-host:path",
            "https://x/a b",
            "https://-x/a",
            "fd::3",
        ] {
            assert!(check_url(url).is_err(), "{url}");
        }
        for branch in ["main", "team/ops", "release-1.0"] {
            assert_eq!(check_branch(branch), Ok(()), "{branch}");
        }
        for branch in [
            "", "-f", "/x", "a..b", "a//b", "x/", "x.lock", "a b", "a@{1}", ".x", "a/.b",
        ] {
            assert!(check_branch(branch).is_err(), "{branch}");
        }
        assert_eq!(clean_name("  Ops  "), Ok("Ops".into()));
        assert!(clean_name(" ").is_err());
    }
}
