// SPDX-License-Identifier: GPL-3.0-or-later
//! The export file (`.patina-export`): the container and its description. Accepted input keeps
//! the limits, names and areas the import relies on, and is written back to the same content.

use crate::transfer::bundle::{self, BundleError};

/// An export file.
pub fn export_file(data: &[u8]) {
    let Ok(read) = bundle::read(data) else {
        return;
    };
    assert_eq!(read.meta.format, bundle::FORMAT);
    // At most 20 characters of the file's text, and "…" when it was cut.
    assert!(read.meta.patina.chars().count() <= 21);
    assert!(!read.meta.patina.chars().any(crate::cleantext::is_hidden));
    assert!(read.themes.len() <= crate::themefile::MAX_THEMES);
    assert!(read.plugins.len() <= crate::plugin::MAX_INSTALLED);
    for (stem, text) in &read.themes {
        assert!(crate::themefile::stem_ok(stem), "stem {stem:?}");
        assert!(text.len() as u64 <= crate::themefile::MAX_FILE_BYTES);
    }
    for plugin in &read.plugins {
        assert!(
            crate::plugin::valid_name(&plugin.name),
            "name {:?}",
            plugin.name
        );
        assert!(plugin.archive.len() as u64 <= crate::plugin::archive::MAX_ARCHIVE);
    }
    for (area, text) in &read.texts {
        let (_, max) = area.info().file.expect("a text area is one file");
        assert!(text.len() as u64 <= max);
        assert!(read.meta.areas.contains(area));
    }
    match bundle::write(&read) {
        Ok(written) => assert_eq!(bundle::read(&written).as_ref(), Ok(&read)),
        // Only when the input left out the closing blocks right at the limit.
        Err(BundleError::TooLarge) => {}
        Err(error) => panic!("an accepted file cannot be written: {error:?}"),
    }
}
