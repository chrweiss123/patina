// SPDX-License-Identifier: GPL-3.0-or-later
//! Documentation as Confluence pages: Markdown (the AI's answer as the user edited it) to the
//! storage format that is saved as an `.xhtml` file or uploaded.

use crate::modules::ai::confluence::{check, storage};

/// The conversion: always well-formed storage format with only the elements and attributes the
/// converter writes (no HTML of the input passed through, every character escaped or in CDATA,
/// links only to `http`, `https` and `mailto`), of a size linear in the input, the same each time.
pub fn confluence_storage(data: &[u8]) {
    let markdown = String::from_utf8_lossy(data);
    let out = storage(&markdown);
    if let Err(error) = check(&out) {
        panic!("{error}\n{out}");
    }
    assert!(
        out.len() <= 64 * markdown.len() + 64,
        "{} bytes from {}",
        out.len(),
        markdown.len()
    );
    assert_eq!(storage(&markdown), out);
}
