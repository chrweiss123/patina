// SPDX-License-Identifier: GPL-3.0-or-later
//! The dock points of 3.0 (`crates/patina-docks`): the mark pattern subset and the bar layout file.

use patina_docks::{BarLayout, MarkPattern};

/// A mark pattern: never panics; an accepted pattern is short, round-trips through JSON, is
/// accepted again by the constructor and compiles in the matcher of the marks (a pattern the
/// matcher cannot compile would be accepted and never mark anything).
pub fn mark_pattern(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let Ok(p) = MarkPattern::new(text) else {
        return;
    };
    assert!(p.as_str().len() <= patina_docks::pattern::MAX_LEN);
    assert!(
        crate::rules::pattern::compile(p.as_str(), true, false).is_ok(),
        "accepted but not compilable: {text:?}"
    );
    let json = serde_json::to_string(&p).unwrap();
    assert_eq!(serde_json::from_str::<MarkPattern>(&json).unwrap(), p);
}

/// A bar layout file: never panics; an accepted layout is valid and round-trips.
pub fn bar_layout(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let Ok(l) = BarLayout::from_json(text) else {
        return;
    };
    l.validate().unwrap();
    assert_eq!(BarLayout::from_json(&l.to_json()).unwrap(), l);
}
