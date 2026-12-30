// SPDX-License-Identifier: GPL-3.0-or-later
//! Parsers of the 3.0 command crate (`crates/patina-commands`): chord texts and the `[keys]`
//! overrides, and the JSON form of command arguments.

use patina_commands::{Args, Chord, Keymap};
use std::collections::BTreeMap;

/// Input: one chord per line, `command=chord` or a bare chord. Every chord is parsed and must
/// read back from both of its text forms; the lines with a command are the `[keys]` overrides of
/// a keymap, which must never fail and must write back what it applied.
pub fn core_chord(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let mut overrides = BTreeMap::new();
    for line in text.lines() {
        let (command, chord_text) = match line.split_once('=') {
            Some((command, chord)) => (Some(command), chord),
            None => (None, line),
        };
        if let Ok(chord) = Chord::parse(chord_text) {
            assert_eq!(Chord::parse(&chord.to_config_string()), Ok(chord));
            assert_eq!(Chord::parse(&chord.to_string()), Ok(chord));
            let _ = chord.check_assignable();
        }
        if let Some(command) = command {
            overrides.insert(command.to_owned(), chord_text.to_owned());
        }
    }
    let mut keymap = Keymap::new();
    let _ = keymap.apply_overrides(&overrides);
    let written = keymap.user_overrides();
    let mut again = Keymap::new();
    assert!(again.apply_overrides(&written).is_empty(), "{written:?}");
    assert_eq!(again.user_overrides(), written);
    let _ = keymap.conflicts();
}

/// Input: the JSON of command arguments. What is accepted writes back and reads again, and
/// holds every bound of `Args`.
pub fn core_args(data: &[u8]) {
    let Ok(args) = serde_json::from_slice::<Args>(data) else {
        return;
    };
    assert!(args.len() <= patina_commands::MAX_ARGS);
    let json = serde_json::to_string(&args).expect("args serialize");
    assert_eq!(
        serde_json::from_str::<Args>(&json).expect("args read back"),
        args
    );
}
