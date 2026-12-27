// SPDX-License-Identifier: GPL-3.0-or-later
//! Files a plugin hands to the user or asks the user for (API 3): the answer to a command may ask
//! Patina to save a content as a file (`{"file":{"save":{…}}}`) or to let the user open one
//! (`{"file":{"open":{…}}}`). Patina shows its own dialog (`plugin_app/file.rs`); only what the
//! user confirms there is written or read, and the plugin gets the outcome in a `file` call: the
//! chosen file's name (never its folder) and, for an open, its content.
//!
//! This needs no right of its own: the user's choice in the dialog is the confirmation, and a
//! plugin reaches nothing on disk but the one file the user picked (`Right::Files`, direct access
//! to the file system, stays unavailable). Written files are new (never over an existing file or
//! through a link, mode 600: `transfer::files::write_export`); read files are regular files opened
//! without following a link.

use std::fs;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use super::api::OutputError;
use crate::i18n::{fill, tr};

/// The largest file a plugin may save or open (bytes). The answer and request limits of the
/// runtime (`api::MAX_OUTPUT`, `api::MAX_INPUT`) apply on top.
pub const MAX_FILE: usize = 64 << 20;
/// The longest `state` a plugin gets back with the outcome (bytes).
pub const MAX_STATE: usize = 64 << 10;
/// The most extensions an open may name, and the longest one.
pub const MAX_EXTENSIONS: usize = 32;
const MAX_EXTENSION: usize = 16;

/// What a plugin asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Save `content` as a file; `name` is the suggestion (a plain file name).
    Save { name: String, content: Vec<u8> },
    /// Let the user open a file: one of `extensions` (lower case, without the dot; empty: any),
    /// at most `max_bytes`; `binary`: the content comes as base64, else it must be UTF-8 text.
    Open {
        extensions: Vec<String>,
        max_bytes: usize,
        binary: bool,
    },
}

/// A checked file request of an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub ask: Ask,
    /// What the plugin gets back with the outcome.
    pub state: Option<String>,
}

impl Request {
    pub fn is_save(&self) -> bool {
        matches!(self.ask, Ask::Save { .. })
    }
}

/// How the dialog ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The file was written under this name.
    Saved { name: String },
    /// The user chose the file `name` with this content (UTF-8 unless the open asked for binary).
    Opened { name: String, content: Vec<u8> },
    /// The user closed the dialog: nothing was written or read.
    Cancelled,
}

#[derive(Deserialize)]
struct RawAnswer {
    #[serde(default)]
    file: Option<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    #[serde(default)]
    save: Option<RawSave>,
    #[serde(default)]
    open: Option<RawOpen>,
    #[serde(default)]
    state: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSave {
    name: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    base64: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOpen {
    #[serde(default)]
    extensions: Vec<String>,
    #[serde(default)]
    max_bytes: Option<u64>,
    #[serde(default)]
    binary: bool,
}

fn invalid(what: &'static str) -> OutputError {
    OutputError::Invalid(tr(what).to_owned())
}

/// The file request of an answer (`None`: it asks for none). Called only for API 3 plugins; the
/// rest of the answer is `api::parse_output`'s part (it ignores the `file` key).
pub fn parse(bytes: &[u8]) -> Result<Option<Request>, OutputError> {
    let Ok(raw) = serde_json::from_slice::<RawAnswer>(bytes) else {
        // Not JSON of the plugin API: `parse_output` says so.
        return Ok(None);
    };
    // `"file": null` reads as no field at all.
    let Some(file) = raw.file.filter(|file| !file.is_null()) else {
        return Ok(None);
    };
    let file: RawFile = serde_json::from_value(file)
        .map_err(|_| invalid("the file request is not in the format of the plugin API"))?;
    let state = match file.state {
        Some(state) if state.len() > MAX_STATE => {
            return Err(invalid("the state of a file request is larger than 64 KiB"))
        }
        state => state,
    };
    let ask = match (file.save, file.open) {
        (Some(save), None) => {
            if !valid_file_name(&save.name) {
                return Err(invalid(
                    "the name of the file to save is not a plain file name",
                ));
            }
            let content = match (save.text, save.base64) {
                (Some(text), None) => text.into_bytes(),
                (None, Some(encoded)) => decode_base64(&encoded)
                    .ok_or_else(|| invalid("the content of the file is not valid base64"))?,
                _ => return Err(invalid("a file to save has either text or base64")),
            };
            if content.len() > MAX_FILE {
                return Err(invalid("the file to save is larger than 64 MiB"));
            }
            Ask::Save {
                name: save.name,
                content,
            }
        }
        (None, Some(open)) => {
            if open.extensions.len() > MAX_EXTENSIONS
                || !open.extensions.iter().all(|ext| {
                    !ext.is_empty()
                        && ext.len() <= MAX_EXTENSION
                        && ext.bytes().all(|b| b.is_ascii_alphanumeric())
                })
            {
                return Err(invalid(
                    "the extensions of a file to open are not short letters and digits",
                ));
            }
            let mut extensions: Vec<String> = open
                .extensions
                .iter()
                .map(|ext| ext.to_ascii_lowercase())
                .collect();
            extensions.dedup();
            let max_bytes = open
                .max_bytes
                .map_or(MAX_FILE, |max| usize::try_from(max).unwrap_or(MAX_FILE))
                .clamp(1, MAX_FILE);
            Ask::Open {
                extensions,
                max_bytes,
                binary: open.binary,
            }
        }
        _ => return Err(invalid("a file request either saves or opens")),
    };
    Ok(Some(Request { ask, state }))
}

/// A plain file name: not empty, no slash, NUL or other control or hidden character, not `.` or
/// `..`, at most 255 bytes.
pub fn valid_file_name(name: &str) -> bool {
    crate::sftp::valid_name(name)
        && !name
            .chars()
            .any(|c| c.is_control() || crate::cleantext::is_hidden(c))
}

/// Whether `name` ends in one of `extensions` (any name when there are none).
pub fn matches_extension(name: &str, extensions: &[String]) -> bool {
    extensions.is_empty()
        || Path::new(name)
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                extensions
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(ext))
            })
}

/// The file the user typed: absolute or starting with `~/`, naming a file (not a folder).
pub fn chosen_path(typed: &str, home: Option<&Path>) -> Result<PathBuf, String> {
    let typed = typed.trim();
    let full = || tr("Enter a full path (or one starting with ~/).").to_owned();
    if typed.is_empty() {
        return Err(full());
    }
    let names_a_file = typed != "~"
        && !typed.ends_with('/')
        && matches!(
            Path::new(typed).components().next_back(),
            Some(Component::Normal(_))
        );
    if !names_a_file {
        return Err(tr("Enter the path of a file, not of a folder.").to_owned());
    }
    crate::profiles::expand_home(typed, home).ok_or_else(full)
}

/// The name of the file at `path` (what the plugin gets).
fn name_of(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

/// Writes `content` as the new file `path` (never over an existing file or a link, mode 600);
/// the file's name.
pub fn save(path: &Path, content: &[u8]) -> Result<String, String> {
    crate::transfer::files::write_export(path, content)?;
    Ok(name_of(path))
}

/// Reads the file `path` for an open: a regular file (a link is not followed), with one of
/// `extensions`, at most `max_bytes`, UTF-8 unless `binary`. Its name and content.
pub fn open(
    path: &Path,
    extensions: &[String],
    max_bytes: usize,
    binary: bool,
) -> Result<(String, Vec<u8>), String> {
    let name = name_of(path);
    let shown = crate::transfer::files::shown(path);
    if !matches_extension(&name, extensions) {
        return Err(fill(
            tr("The plugin accepts only these files: {types}"),
            &[("types", &extensions_text(extensions))],
        ));
    }
    let failed = |error: std::io::Error| {
        let error = if error.raw_os_error() == Some(libc::ELOOP) {
            tr("This is a link; it is not followed.").to_owned()
        } else {
            error.to_string()
        };
        fill(
            tr("Could not read {file}: {error}"),
            &[("file", &shown), ("error", &error)],
        )
    };
    // Non-blocking: a named pipe would wait for a writer otherwise (it is refused below).
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(failed)?;
    let meta = file.metadata().map_err(failed)?;
    if !meta.is_file() {
        return Err(fill(tr("{file} is not a file."), &[("file", &shown)]));
    }
    let too_large = || {
        fill(
            tr("{file} is larger than the plugin accepts ({size})."),
            &[("file", &shown), ("size", &size_text(max_bytes))],
        )
    };
    if meta.len() > max_bytes as u64 {
        return Err(too_large());
    }
    let mut content = Vec::new();
    file.take(max_bytes as u64 + 1)
        .read_to_end(&mut content)
        .map_err(failed)?;
    if content.len() > max_bytes {
        return Err(too_large());
    }
    if !binary && std::str::from_utf8(&content).is_err() {
        return Err(fill(
            tr("{file} is not a text file (UTF-8)."),
            &[("file", &shown)],
        ));
    }
    Ok((name, content))
}

/// A size for the dialog: bytes, KiB or MiB (whole numbers).
pub fn size_text(bytes: usize) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..0x10_0000 => format!("{} KiB", bytes / 1024),
        _ => format!("{} MiB", bytes >> 20),
    }
}

/// The extensions for the dialog: `*.json, *.csv`, or "any file".
pub fn extensions_text(extensions: &[String]) -> String {
    if extensions.is_empty() {
        return tr("any file").to_owned();
    }
    extensions
        .iter()
        .map(|ext| format!("*.{ext}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The request of the `file` call: `base` (the plugin's usual request, as for a command: settings,
/// channels, Git) with `call` set to `file`, no `command`, and the outcome under `file`. Channels
/// and Git are left out when the request would exceed `limit`; `None` when it still does.
pub fn request_json(
    base: &[u8],
    request: &Request,
    outcome: &Outcome,
    limit: usize,
) -> Option<Vec<u8>> {
    let mut json: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(base).ok()?;
    json.insert("call".into(), "file".into());
    json.remove("command");
    let mut file = serde_json::Map::new();
    file.insert(
        "op".into(),
        if request.is_save() { "save" } else { "open" }.into(),
    );
    let binary = matches!(request.ask, Ask::Open { binary: true, .. });
    match outcome {
        Outcome::Saved { name } => {
            file.insert("result".into(), "saved".into());
            file.insert("name".into(), name.as_str().into());
        }
        Outcome::Opened { name, content } => {
            file.insert("result".into(), "opened".into());
            file.insert("name".into(), name.as_str().into());
            if binary {
                file.insert("base64".into(), encode_base64(content).into());
            } else {
                file.insert(
                    "text".into(),
                    String::from_utf8_lossy(content).into_owned().into(),
                );
            }
        }
        Outcome::Cancelled => {
            file.insert("result".into(), "cancelled".into());
        }
    }
    if let Some(state) = &request.state {
        file.insert("state".into(), state.as_str().into());
    }
    json.insert("file".into(), file.into());
    let mut bytes = serde_json::to_vec(&json).ok()?;
    for drop in ["channels", "git"] {
        if bytes.len() <= limit {
            break;
        }
        json.remove(drop);
        bytes = serde_json::to_vec(&json).ok()?;
    }
    (bytes.len() <= limit).then_some(bytes)
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding.
pub fn encode_base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            out.push(if i <= chunk.len() {
                char::from(BASE64[((n >> shift) & 63) as usize])
            } else {
                '='
            });
        }
    }
    out
}

/// Standard base64 (padding optional) of at most [`MAX_FILE`] bytes.
fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut decoder = crate::graphics::decode::Base64::default();
    let mut out = Vec::new();
    decoder.push(text.as_bytes(), &mut out, MAX_FILE);
    decoder.finish(&mut out, MAX_FILE).ok()?;
    Some(out)
}

/// The SDK's copy of the limits (examples/plugins/sdk), checked below.
#[cfg(test)]
#[allow(dead_code)]
#[path = "../../examples/plugins/sdk/src/limits.rs"]
mod sdk_limits;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sdk_knows_the_file_limits() {
        assert_eq!(sdk_limits::MAX_FILE, MAX_FILE);
        assert_eq!(sdk_limits::MAX_FILE_STATE, MAX_STATE);
    }
    use crate::test_dir::TempDir;
    use std::os::unix::fs::PermissionsExt;

    fn ask(json: &str) -> Result<Option<Request>, OutputError> {
        parse(json.as_bytes())
    }

    #[test]
    fn answers_without_a_file_request_ask_for_none() {
        assert_eq!(ask(r#"{"actions":[]}"#), Ok(None));
        assert_eq!(ask(r#"{"file":null}"#), Ok(None));
        assert_eq!(ask("not json"), Ok(None));
    }

    #[test]
    fn a_save_request_reads_text_or_base64() {
        let request = ask(r#"{"file":{"save":{"name":"a.json","text":"{}"},"state":"s"}}"#)
            .unwrap()
            .unwrap();
        assert_eq!(
            request,
            Request {
                ask: Ask::Save {
                    name: "a.json".into(),
                    content: b"{}".to_vec()
                },
                state: Some("s".into())
            }
        );
        let request = ask(r#"{"file":{"save":{"name":"b.bin","base64":"AAEC/w=="}}}"#)
            .unwrap()
            .unwrap();
        assert_eq!(
            request.ask,
            Ask::Save {
                name: "b.bin".into(),
                content: vec![0, 1, 2, 255]
            }
        );
    }

    #[test]
    fn bad_file_requests_are_refused() {
        for json in [
            r#"{"file":{}}"#,
            r#"{"file":{"save":{"name":"a","text":"x"},"open":{}}}"#,
            r#"{"file":{"save":{"name":"../a","text":"x"}}}"#,
            r#"{"file":{"save":{"name":"a/b","text":"x"}}}"#,
            r#"{"file":{"save":{"name":"..","text":"x"}}}"#,
            r#"{"file":{"save":{"name":"a\u202eb","text":"x"}}}"#,
            r#"{"file":{"save":{"name":"a","text":"x","base64":"eA=="}}}"#,
            r#"{"file":{"save":{"name":"a"}}}"#,
            r#"{"file":{"save":{"name":"a","base64":"!!"}}}"#,
            r#"{"file":{"save":{"name":"a","text":"x","path":"/etc/x"}}}"#,
            r#"{"file":{"open":{"extensions":[".json"]}}}"#,
            r#"{"file":{"open":{"extensions":[""]}}}"#,
            r#"{"file":{"open":{"folder":"/"}}}"#,
        ] {
            assert!(
                matches!(ask(json), Err(OutputError::Invalid(_))),
                "{json} was accepted"
            );
        }
        let state = "x".repeat(MAX_STATE + 1);
        let json = format!(r#"{{"file":{{"open":{{}},"state":"{state}"}}}}"#);
        assert!(ask(&json).is_err());
    }

    #[test]
    fn an_open_request_has_sane_defaults_and_limits() {
        let request = ask(r#"{"file":{"open":{}}}"#).unwrap().unwrap();
        assert_eq!(
            request.ask,
            Ask::Open {
                extensions: vec![],
                max_bytes: MAX_FILE,
                binary: false
            }
        );
        let request =
            ask(r#"{"file":{"open":{"extensions":["JSON","csv"],"max_bytes":99999999999,"binary":true}}}"#)
                .unwrap()
                .unwrap();
        assert_eq!(
            request.ask,
            Ask::Open {
                extensions: vec!["json".into(), "csv".into()],
                max_bytes: MAX_FILE,
                binary: true
            }
        );
    }

    #[test]
    fn typed_paths_name_a_file() {
        let home = Path::new("/home/u");
        assert_eq!(
            chosen_path(" ~/a.json ", Some(home)),
            Ok(PathBuf::from("/home/u/a.json"))
        );
        assert_eq!(chosen_path("/tmp/x", None), Ok(PathBuf::from("/tmp/x")));
        for bad in ["", "~", "~/", "/tmp/", "a.json", "/tmp/..", "~/x"] {
            let home = (bad != "~/x").then_some(home);
            assert!(chosen_path(bad, home).is_err(), "{bad}");
        }
    }

    #[test]
    fn save_writes_a_new_private_file_and_never_replaces_one() {
        let dir = TempDir::new();
        let path = dir.0.join("out.json");
        assert_eq!(save(&path, b"one"), Ok("out.json".into()));
        assert_eq!(fs::read(&path).unwrap(), b"one");
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        // An existing file is kept as it is.
        assert!(save(&path, b"two").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"one");
        // A link is never written through.
        let target = dir.0.join("target");
        fs::write(&target, b"keep").unwrap();
        let link = dir.0.join("link.json");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(save(&link, b"evil").is_err());
        assert_eq!(fs::read(&target).unwrap(), b"keep");
        // No folder, no file.
        assert!(save(&dir.0.join("none/x"), b"x").is_err());
    }

    #[test]
    fn open_reads_only_the_chosen_regular_file_within_the_limits() {
        let dir = TempDir::new();
        let path = dir.0.join("in.JSON");
        fs::write(&path, "{\"a\":1}").unwrap();
        let json = vec!["json".to_owned()];
        assert_eq!(
            open(&path, &json, 100, false),
            Ok(("in.JSON".into(), b"{\"a\":1}".to_vec()))
        );
        // Size limit, extension, text.
        assert!(open(&path, &json, 6, false).is_err());
        assert_eq!(open(&path, &json, 7, false).unwrap().1.len(), 7);
        assert!(open(&path, &["csv".to_owned()], 100, false).is_err());
        let binary = dir.0.join("b.json");
        fs::write(&binary, [0xff, 0xfe, 0]).unwrap();
        assert!(open(&binary, &json, 100, false).is_err());
        assert_eq!(
            open(&binary, &json, 100, true).unwrap().1,
            vec![0xff, 0xfe, 0]
        );
        // Links, folders and pipes are refused.
        let link = dir.0.join("l.json");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(open(&link, &json, 100, false).is_err());
        let folder = dir.0.join("f.json");
        fs::create_dir(&folder).unwrap();
        assert!(open(&folder, &json, 100, false).is_err());
        let fifo = dir.0.join("p.json");
        let c = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: a valid C string; mkfifo only creates the named pipe.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert!(open(&fifo, &json, 100, false).is_err());
    }

    #[test]
    fn the_file_call_carries_the_outcome_and_only_the_name() {
        let base = br#"{"api":3,"call":"command","command":"","lang":"en","settings":{"k":1}}"#;
        let request = Request {
            ask: Ask::Open {
                extensions: vec![],
                max_bytes: 10,
                binary: true,
            },
            state: Some("st".into()),
        };
        let outcome = Outcome::Opened {
            name: "a.bin".into(),
            content: vec![0, 255],
        };
        let json: serde_json::Value =
            serde_json::from_slice(&request_json(base, &request, &outcome, 4096).unwrap()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "api": 3, "call": "file", "lang": "en", "settings": {"k": 1},
                "file": {"op": "open", "result": "opened", "name": "a.bin", "base64": "AP8=", "state": "st"}
            })
        );
        let save = Request {
            ask: Ask::Save {
                name: "x".into(),
                content: vec![],
            },
            state: None,
        };
        let json: serde_json::Value =
            serde_json::from_slice(&request_json(base, &save, &Outcome::Cancelled, 4096).unwrap())
                .unwrap();
        assert_eq!(
            json["file"],
            serde_json::json!({"op": "save", "result": "cancelled"})
        );
        // Channels go first when it is too large; nothing fits: none.
        let base = br#"{"api":3,"call":"command","lang":"en","channels":{"c":{"data":"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx","updated":1}}}"#;
        let small = request_json(base, &save, &Outcome::Cancelled, 120).unwrap();
        assert!(!String::from_utf8(small).unwrap().contains("channels"));
        assert_eq!(request_json(base, &save, &Outcome::Cancelled, 10), None);
    }

    #[test]
    fn base64_round_trips() {
        for len in 0..10 {
            let bytes: Vec<u8> = (0..len).map(|i| (i * 37) as u8).collect();
            assert_eq!(decode_base64(&encode_base64(&bytes)), Some(bytes));
        }
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
    }
}
