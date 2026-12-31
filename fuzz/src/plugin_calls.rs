// SPDX-License-Identifier: GPL-3.0-or-later
//! What a plugin hands to the host in the calls of API 7.1: the arguments for a command of
//! Patina, the arguments on the button of a card, and the file dialog's request. Untrusted
//! text from a plugin: what is accepted keeps every bound, and the same input gives the same
//! answer.

use patina_commands::{ArgKind, ArgSpec, Args};
use patina_ids::MsgRef;

use crate::plugin::patina_args;

/// `name=value` lines of the input.
fn pairs(data: &[u8]) -> Option<Vec<(String, String)>> {
    let text = std::str::from_utf8(data).ok()?;
    Some(
        text.split('\n')
            .take(40)
            .map(|line| match line.split_once('=') {
                Some((name, value)) => (name.to_owned(), value.to_owned()),
                None => (line.to_owned(), String::new()),
            })
            .collect(),
    )
}

fn specs() -> Vec<ArgSpec> {
    vec![
        ArgSpec::new("host", MsgRef::new("t"), ArgKind::Text { max_len: 64 }),
        ArgSpec::new("key", MsgRef::new("t"), ArgKind::Host).optional(),
        ArgSpec::new(
            "n",
            MsgRef::new("t"),
            ArgKind::Number {
                min: -5.0,
                max: 1000.0,
                integer: true,
            },
        )
        .optional(),
        ArgSpec::new("on", MsgRef::new("t"), ArgKind::Bool).optional(),
        ArgSpec::new(
            "mode",
            MsgRef::new("t"),
            ArgKind::Choice(vec!["a".to_owned(), "b".to_owned()]),
        )
        .optional(),
    ]
}

/// The arguments for a command of Patina: typed by the command's spec or refused; what is
/// accepted fits the spec, and its name for the engine has no control character, no
/// invisible character and a bounded length.
pub fn plugin_patina_args(data: &[u8]) {
    let Some(given) = pairs(data) else {
        return;
    };
    let specs = specs();
    let first = patina_args::typed(&specs, &given);
    assert_eq!(first, patina_args::typed(&specs, &given));
    // A value the card cannot show whole is never accepted.
    if given.iter().any(|(_, v)| v.chars().count() > 80) {
        assert!(first.is_err());
    }
    let Ok(args) = first else {
        return;
    };
    assert!(args.check(&specs).is_ok());
    assert!(args.len() <= specs.len());
    let resource = patina_args::resource("hosts.connect", &args);
    assert!(resource.starts_with("hosts.connect"));
    assert!(
        !resource
            .chars()
            .any(|c| c.is_control() || crate::cleantext::is_hidden(c)),
        "{resource:?}"
    );
    // At most the id, the names, and each value cut to 80 characters (plus the mark of the cut).
    assert!(resource.chars().count() <= 14 + args.len() * (1 + 32 + 1 + 81));
    // Only the arguments of the call are in it, in order, once.
    assert_eq!(resource.matches('?').count(), usize::from(!args.is_empty()));
    assert_eq!(patina_args::resource("x", &Args::new()), "x");
}

/// The arguments on a button of a card: a card whose buttons carry them is accepted only when
/// every bound holds (at most 8, a-z 0-9 _ -, never `match`, once, no control character,
/// values of at most 1024 bytes).
pub fn plugin_card_args(data: &[u8]) {
    use patina_plugin_host::wit::patina::plugin::types::{Card, CardButton};
    let Some(args) = pairs(data) else {
        return;
    };
    let card = Card {
        title: "t".to_owned(),
        body: Vec::new(),
        buttons: vec![CardButton {
            label: "l".to_owned(),
            command: "c".to_owned(),
            args: args.clone(),
        }],
    };
    let first = patina_plugin_host::check::check_card(&card);
    assert_eq!(first, patina_plugin_host::check::check_card(&card));
    if first.is_ok() {
        assert!(args.len() <= 8);
        for (i, (name, value)) in args.iter().enumerate() {
            assert!(!name.is_empty() && name.len() <= 32 && name != "match");
            assert!(name
                .bytes()
                .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-')));
            assert!(args[..i].iter().all(|(n, _)| n != name));
            assert!(value.len() <= 1024 && !value.chars().any(char::is_control));
        }
    }
}
