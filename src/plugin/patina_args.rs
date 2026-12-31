// SPDX-License-Identifier: GPL-3.0-or-later
//! The arguments a plugin hands to a command of Patina (`commands.run` with a Patina id, API
//! 7.1): text pairs from the plugin, made into typed [`Args`] by the command's own spec, and the
//! facts the confirmation card and the rights engine need (how the run is named, whether it is
//! risky). Everything here is untrusted input from a plugin: bounded, and refused when it does
//! not fit.

use patina_commands::{ArgKind, ArgSpec, ArgValue, Args, Command};
use patina_ids::HostKey;

/// The most characters of one argument value in the resource the engine and the card show.
const SHOWN_VALUE: usize = 80;

/// Typed arguments from the text pairs of a plugin: each name is one the command takes, each
/// value fits its kind and bounds, every required one is there.
pub fn typed(specs: &[ArgSpec], given: &[(String, String)]) -> Result<Args, String> {
    let mut args = Args::new();
    for (name, text) in given {
        let spec = specs
            .iter()
            .find(|s| &s.name == name)
            .ok_or_else(|| format!("the command takes no argument {name:?}"))?;
        // The card names the run with the value as it is: one it cannot show whole (the rest
        // would be confirmed unseen, e.g. a second host behind a long run of spaces) is refused.
        if text.chars().count() > SHOWN_VALUE {
            return Err(format!(
                "argument {name:?} is longer than {SHOWN_VALUE} characters"
            ));
        }
        let value = match &spec.kind {
            ArgKind::Text { .. } | ArgKind::Choice(_) => ArgValue::Text(text.clone()),
            ArgKind::Number { .. } => ArgValue::Number(
                text.trim()
                    .parse::<f64>()
                    .map_err(|_| format!("argument {name:?} is not a number"))?,
            ),
            ArgKind::Bool => ArgValue::Bool(match text.as_str() {
                "true" => true,
                "false" => false,
                _ => return Err(format!("argument {name:?} must be true or false")),
            }),
            ArgKind::Host => ArgValue::Host(HostKey(text.clone())),
        };
        args.push(name, value).map_err(|e| e.to_string())?;
    }
    args.check(specs).map_err(|e| e.to_string())?;
    Ok(args)
}

/// Whether a run of `command` is risky: it takes free text or a host (so it can reach anywhere),
/// or it needs a right of its own besides running commands (typing into a pane, secrets, ...).
/// A risky run can be confirmed for one run only; "always" is not offered for it.
pub fn risky(command: &Command) -> bool {
    command
        .args
        .iter()
        .any(|a| matches!(a.kind, ArgKind::Text { .. } | ArgKind::Host))
        || command
            .right
            .as_ref()
            .is_some_and(|r| r.as_str() != "commands.invoke")
}

/// What the engine and the card call this run: `id`, and `?name=value&...` for the arguments
/// (in the order given, control and invisible characters replaced, long values cut). A grant,
/// a question and a policy line (`never`) name exactly this, so an answer for one set of
/// arguments is never one for another.
pub fn resource(id: &str, args: &Args) -> String {
    let mut out = id.to_owned();
    for (i, (name, value)) in args.iter().enumerate() {
        out.push(if i == 0 { '?' } else { '&' });
        out.push_str(name);
        out.push('=');
        out.push_str(&shown(value));
    }
    out
}

fn shown(value: &ArgValue) -> String {
    let text = match value {
        ArgValue::Text(t) => t.clone(),
        ArgValue::Number(n) => n.to_string(),
        ArgValue::Bool(b) => b.to_string(),
        ArgValue::Host(h) => h.to_string(),
    };
    let mut out = String::new();
    for c in text.chars().take(SHOWN_VALUE) {
        out.push(
            if c.is_control() || crate::cleantext::is_hidden(c) || c == '&' || c == '?' {
                '\u{FFFD}'
            } else {
                c
            },
        );
    }
    if text.chars().count() > SHOWN_VALUE {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use patina_ids::MsgRef;

    fn specs() -> Vec<ArgSpec> {
        vec![
            ArgSpec::new("host", MsgRef::new("t"), ArgKind::Text { max_len: 64 }),
            ArgSpec::new(
                "n",
                MsgRef::new("t"),
                ArgKind::Number {
                    min: 1.0,
                    max: 9.0,
                    integer: true,
                },
            )
            .optional(),
            ArgSpec::new("on", MsgRef::new("t"), ArgKind::Bool).optional(),
        ]
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    }

    #[test]
    fn arguments_are_typed_by_the_spec_of_the_command() {
        let args = typed(
            &specs(),
            &pairs(&[("host", "web01"), ("n", "3"), ("on", "true")]),
        )
        .unwrap();
        assert_eq!(args.text("host"), Some("web01"));
        assert_eq!(args.number("n"), Some(3.0));
        assert_eq!(args.bool("on"), Some(true));
        for bad in [
            pairs(&[]),
            pairs(&[("host", "a"), ("x", "1")]),
            pairs(&[("host", "a"), ("n", "ten")]),
            pairs(&[("host", "a"), ("n", "10")]),
            pairs(&[("host", "a"), ("n", "1.5")]),
            pairs(&[("host", "a"), ("n", "NaN")]),
            pairs(&[("host", "a"), ("on", "yes")]),
            pairs(&[("host", "a"), ("host", "b")]),
            pairs(&[("Host", "a")]),
            pairs(&[("host", &"x".repeat(65))]),
        ] {
            assert!(typed(&specs(), &bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_value_the_card_cannot_show_whole_is_refused() {
        let wide = vec![ArgSpec::new(
            "path",
            MsgRef::new("t"),
            ArgKind::Text { max_len: 4096 },
        )];
        let fits = "a".repeat(SHOWN_VALUE);
        assert!(typed(&wide, &pairs(&[("path", &fits)])).is_ok());
        let hidden_tail = format!("{}{}", fits, " @evil.example");
        assert!(typed(&wide, &pairs(&[("path", &hidden_tail)])).is_err());
    }

    #[test]
    fn the_resource_names_the_arguments_and_cannot_be_forged() {
        let args = typed(&specs(), &pairs(&[("host", "a&n=9\nb"), ("n", "2")])).unwrap();
        let text = resource("hosts.connect", &args);
        assert_eq!(text, "hosts.connect?host=a\u{FFFD}n=9\u{FFFD}b&n=2");
        assert_eq!(resource("tab.new", &Args::new()), "tab.new");
    }
}
