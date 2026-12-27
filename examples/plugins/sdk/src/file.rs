// SPDX-License-Identifier: MIT OR Apache-2.0
//! Files through Patina's save and open dialog (API 3): the answer to a command (or to a `file`
//! call) asks Patina to save a content ([`Response::save_text`], [`Response::save_bytes`]) or to
//! let the user open a file ([`Response::open_file`]). The user confirms in Patina's dialog; the
//! plugin then gets a `file` call ([`crate::Call::File`]) with the outcome: the file's name only,
//! and for an open its content.

use serde::{Deserialize, Serialize};

use crate::Response;

/// What an answer asks Patina for: a file to save or to open (see [`Response::file`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct FileRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub save: Option<SaveFile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<OpenFile>,
    /// What the `file` call gets back (at most [`crate::MAX_FILE_STATE`] bytes).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
}

/// A content to save: `name` is the suggestion (a plain file name, no folder); either `text` or
/// `base64`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SaveFile {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base64: Option<String>,
}

/// A file for the user to open: one of `extensions` (without the dot; none: any file), at most
/// `max_bytes` (none: [`crate::MAX_FILE`]); `binary`: the content comes as base64, else it must
/// be UTF-8 text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct OpenFile {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub binary: bool,
}

/// The outcome of the dialog, in a `file` call.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct FileResult {
    /// `save` or `open`.
    pub op: String,
    /// `saved`, `opened` or `cancelled`.
    pub result: String,
    /// The name of the file the user chose (never its folder).
    #[serde(default)]
    pub name: Option<String>,
    /// The content of an opened text file.
    #[serde(default)]
    pub text: Option<String>,
    /// The content of an opened file asked for as binary.
    #[serde(default)]
    pub base64: Option<String>,
    /// What the answer that asked for the file kept.
    #[serde(default)]
    pub state: Option<String>,
}

impl FileResult {
    /// The user closed the dialog: nothing was written or read.
    pub fn cancelled(&self) -> bool {
        self.result == "cancelled"
    }

    /// The content of an opened file (text or decoded base64).
    pub fn bytes(&self) -> Option<Vec<u8>> {
        match (&self.text, &self.base64) {
            (Some(text), _) => Some(text.as_bytes().to_vec()),
            (None, Some(encoded)) => decode_base64(encoded),
            (None, None) => None,
        }
    }
}

impl Response {
    /// Asks the user to save `text` as a file named `name` (a suggestion) (API 3).
    pub fn save_text(name: &str, text: &str, state: Option<&str>) -> Self {
        Self::file(FileRequest {
            save: Some(SaveFile {
                name: name.to_owned(),
                text: Some(text.to_owned()),
                base64: None,
            }),
            open: None,
            state: state.map(str::to_owned),
        })
    }

    /// Asks the user to save `bytes` as a file named `name` (a suggestion) (API 3).
    pub fn save_bytes(name: &str, bytes: &[u8], state: Option<&str>) -> Self {
        Self::file(FileRequest {
            save: Some(SaveFile {
                name: name.to_owned(),
                text: None,
                base64: Some(encode_base64(bytes)),
            }),
            open: None,
            state: state.map(str::to_owned),
        })
    }

    /// Asks the user to open a file with one of `extensions` (API 3); `max_bytes`: the largest
    /// the plugin accepts; `binary`: the content comes as base64.
    pub fn open_file(
        extensions: &[&str],
        max_bytes: Option<u64>,
        binary: bool,
        state: Option<&str>,
    ) -> Self {
        Self::file(FileRequest {
            save: None,
            open: Some(OpenFile {
                extensions: extensions.iter().map(|ext| (*ext).to_owned()).collect(),
                max_bytes,
                binary,
            }),
            state: state.map(str::to_owned),
        })
    }

    /// An answer with this file request (actions may be added: `response.actions = …`).
    pub fn file(request: FileRequest) -> Self {
        Self {
            file: Some(request),
            ..Self::default()
        }
    }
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

/// Standard base64, padding optional; `None` for anything else.
pub fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let text = text.trim_end_matches('=');
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 2);
    let (mut acc, mut bits) = (0u32, 0);
    for c in text.bytes() {
        let value = BASE64.iter().position(|&b| b == c)? as u32;
        acc = (acc << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    // A single character left over is no byte.
    (bits < 6).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{handle, Call, Request};

    fn answer(request: &Request) -> Response {
        match request.call() {
            Call::Command("export") => Response::save_text("a.json", "[1]", Some("s")),
            Call::Command("import") => Response::open_file(&["json"], Some(1024), false, None),
            Call::File(result) if result.cancelled() => Response::status("Cancelled", 5),
            Call::File(result) => {
                let bytes = result.bytes().unwrap_or_default();
                Response::status(&format!("{} {}", result.op, bytes.len()), 5)
            }
            _ => Response::empty(),
        }
    }

    fn run(request: &str) -> serde_json::Value {
        serde_json::from_slice(&handle(request.as_bytes(), answer)).unwrap()
    }

    // The requests say `api: 2` until the SDK's `API` is raised to 3 (it refuses newer ones).
    #[test]
    fn file_requests_and_results_have_the_shape_patina_expects() {
        assert_eq!(
            run(r#"{"api":2,"call":"command","command":"export"}"#),
            serde_json::json!({"file": {"save": {"name": "a.json", "text": "[1]"}, "state": "s"}})
        );
        assert_eq!(
            run(r#"{"api":2,"call":"command","command":"import"}"#),
            serde_json::json!({"file": {"open": {"extensions": ["json"], "max_bytes": 1024}}})
        );
        assert_eq!(
            run(
                r#"{"api":2,"call":"file","file":{"op":"open","result":"opened","name":"a.json","base64":"AP8="}}"#
            ),
            serde_json::json!({"actions": [{"status": {"text": "open 2", "secs": 5}}]})
        );
        assert_eq!(
            run(r#"{"api":2,"call":"file","file":{"op":"save","result":"cancelled"}}"#),
            serde_json::json!({"actions": [{"status": {"text": "Cancelled", "secs": 5}}]})
        );
        let bytes = serde_json::to_value(Response::save_bytes("b", &[0, 255], None)).unwrap();
        assert_eq!(bytes["file"]["save"]["base64"], "AP8=");
    }

    #[test]
    fn base64_round_trips() {
        for len in 0..10 {
            let bytes: Vec<u8> = (0..len).map(|i| (i * 37) as u8).collect();
            assert_eq!(decode_base64(&encode_base64(&bytes)), Some(bytes));
        }
        assert_eq!(decode_base64("Zm9vYmFy"), Some(b"foobar".to_vec()));
        assert_eq!(decode_base64("Zm8"), Some(b"fo".to_vec()));
        assert_eq!(decode_base64("Z"), None);
        assert_eq!(decode_base64("!!"), None);
    }
}
