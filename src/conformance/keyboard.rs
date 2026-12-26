// SPDX-License-Identifier: GPL-3.0-or-later
//! The kitty keyboard protocol from a program's side (`ci/conformance/keyprobe.py` in the
//! pane):
//!
//! * `stack_and_query`: the flags reported (`CSI ? u`) after pushes, pops, sets and the
//!   switch to the alternate screen, and the limit of 256 modes per screen
//!   (`src/kbd_guard.rs`);
//! * `keys_reach_the_program`: keys typed as the toolkit reports them (`Message::Key`, press,
//!   repeat and release) while the program asked for flags 0, 1, 8, 31 or set them: the bytes
//!   Patina writes for each key, and that the program reads them all.
//!
//! The expected bytes are written out from the protocol's description
//! (<https://sw.kovidgoyal.net/kitty/keyboard-protocol/>), not taken from Patina's encoder.

use std::time::Duration;

use iced::keyboard::key::{Code, Named, Physical};
use iced::keyboard::{self, Key, Location, Modifiers};

use super::{have, repo_file, Checks, Conf, START};
use crate::Message;

/// The steps of `keyprobe.py stack` and the flags the protocol reports after each.
const STACK: &[(&str, u8)] = &[
    ("initial", 0),
    ("push-1", 1),
    ("push-8", 8),
    ("pop", 1),
    ("push-31", 31),
    ("pop-2", 0),
    ("set-replace", 5),
    ("set-union", 7),
    ("set-difference", 6),
    ("set-pop", 0),
    ("main-push-4", 4),
    ("alt-enter", 0),
    ("alt-push-3", 3),
    ("alt-leave", 4),
    ("main-pop", 0),
    ("alt-pop", 0),
    // The protocol drops the oldest entry of a full stack: the newest push (2) would be
    // active. Patina undoes a push beyond 256 instead (documented deviation).
    ("guard-over-limit", 2),
    // Exactly 256 modes were kept: one is left after 255 pops, none after one more.
    ("guard-pop-255", 1),
    ("guard-pop-1", 0),
    // 5000 pushes do not end the pane (the core alone panics at 4097).
    ("guard-5000", 4),
    ("guard-pop-all", 0),
];

/// How a key is pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Press,
    Repeat,
    Release,
}

/// One key event and the bytes the program gets for it.
struct KeyCase {
    name: &'static str,
    key: Key,
    modified: Key,
    code: Code,
    location: Location,
    modifiers: Modifiers,
    text: Option<&'static str>,
    event: Event,
    want: &'static str,
}

impl KeyCase {
    /// The toolkit's event for this case.
    fn event(&self) -> keyboard::Event {
        let physical_key = Physical::Code(self.code);
        match self.event {
            Event::Press | Event::Repeat => keyboard::Event::KeyPressed {
                key: self.key.clone(),
                modified_key: self.modified.clone(),
                physical_key,
                location: self.location,
                modifiers: self.modifiers,
                text: self.text.map(Into::into),
                repeat: self.event == Event::Repeat,
            },
            Event::Release => keyboard::Event::KeyReleased {
                key: self.key.clone(),
                modified_key: self.modified.clone(),
                physical_key,
                location: self.location,
                modifiers: self.modifiers,
            },
        }
    }
}

const NONE: Modifiers = Modifiers::empty();

/// A letter key (US position), unshifted unless `modifiers` has Shift.
fn letter(
    name: &'static str,
    c: &'static str,
    modifiers: Modifiers,
    event: Event,
    want: &'static str,
) -> KeyCase {
    let (code, shifted, text) = match c {
        "a" => (Code::KeyA, "A", "a"),
        other => panic!("no position for {other}"),
    };
    let text = if modifiers.control() || event == Event::Release {
        None
    } else if modifiers.shift() {
        Some(shifted)
    } else {
        Some(text)
    };
    KeyCase {
        name,
        key: Key::Character(c.into()),
        modified: Key::Character(if modifiers.shift() { shifted } else { c }.into()),
        code,
        location: Location::Standard,
        modifiers,
        text,
        event,
        want,
    }
}

/// A named key (Enter, Escape, the arrows …); `text` is what it types, if anything.
fn named(
    name: &'static str,
    key: Named,
    code: Code,
    modifiers: Modifiers,
    event: Event,
    want: &'static str,
) -> KeyCase {
    let text = match (key, event) {
        (_, Event::Release) => None,
        (Named::Enter, _) => Some("\r"),
        (Named::Tab, _) if !modifiers.shift() => Some("\t"),
        (Named::Backspace, _) => Some("\u{8}"),
        (Named::Escape, _) => Some("\u{1b}"),
        _ => None,
    };
    let location = match key {
        Named::Shift | Named::Control | Named::Alt => Location::Left,
        _ => Location::Standard,
    };
    KeyCase {
        name,
        key: Key::Named(key),
        modified: Key::Named(key),
        code,
        location,
        modifiers,
        text,
        event,
        want,
    }
}

/// A case of `keys_reach_the_program`: what the program sets up, and its keys.
struct Group {
    name: &'static str,
    /// What the probe sends before the keys (pushes and sets).
    setup: &'static str,
    /// The flags the pane has after the setup.
    flags: u8,
    /// The flags the probe is told after the setup (`CSI ? u`): the same, except after a set
    /// (the core reports the last pushed flags, see the deviation `kitty-query-after-set`).
    reported: u8,
    keys: Vec<KeyCase>,
}

fn groups() -> Vec<Group> {
    use Event::{Press, Release, Repeat};
    let ctrl = Modifiers::CTRL;
    let alt = Modifiers::ALT;
    let shift = Modifiers::SHIFT;
    vec![
        Group {
            name: "flags-0",
            setup: "",
            flags: 0,
            reported: 0,
            keys: vec![
                letter("a", "a", NONE, Press, "a"),
                letter("a-release", "a", NONE, Release, ""),
                letter("ctrl-a", "a", ctrl, Press, "\x01"),
                named("escape", Named::Escape, Code::Escape, NONE, Press, "\x1b"),
                named("up", Named::ArrowUp, Code::ArrowUp, NONE, Press, "\x1b[A"),
                named("enter", Named::Enter, Code::Enter, NONE, Press, "\r"),
            ],
        },
        Group {
            name: "flags-1",
            setup: "\x1b[>1u",
            flags: 1,
            reported: 1,
            keys: vec![
                letter("a", "a", NONE, Press, "a"),
                letter("a-release", "a", NONE, Release, ""),
                letter("ctrl-a", "a", ctrl, Press, "\x1b[97;5u"),
                letter("alt-a", "a", alt, Press, "\x1b[97;3u"),
                named(
                    "escape",
                    Named::Escape,
                    Code::Escape,
                    NONE,
                    Press,
                    "\x1b[27u",
                ),
                named("enter", Named::Enter, Code::Enter, NONE, Press, "\r"),
                named(
                    "shift-enter",
                    Named::Enter,
                    Code::Enter,
                    shift,
                    Press,
                    "\x1b[13;2u",
                ),
                named("tab", Named::Tab, Code::Tab, NONE, Press, "\t"),
                named(
                    "backspace",
                    Named::Backspace,
                    Code::Backspace,
                    NONE,
                    Press,
                    "\x7f",
                ),
                named("up", Named::ArrowUp, Code::ArrowUp, NONE, Press, "\x1b[A"),
                named("f3", Named::F3, Code::F3, NONE, Press, "\x1b[13~"),
            ],
        },
        Group {
            name: "flags-8",
            setup: "\x1b[>8u",
            flags: 8,
            reported: 8,
            keys: vec![
                letter("a", "a", NONE, Press, "\x1b[97u"),
                letter("ctrl-a", "a", ctrl, Press, "\x1b[97;5u"),
                named("enter", Named::Enter, Code::Enter, NONE, Press, "\x1b[13u"),
                named(
                    "backspace",
                    Named::Backspace,
                    Code::Backspace,
                    NONE,
                    Press,
                    "\x1b[127u",
                ),
                named(
                    "shift",
                    Named::Shift,
                    Code::ShiftLeft,
                    shift,
                    Press,
                    "\x1b[57441;2u",
                ),
            ],
        },
        Group {
            name: "flags-31",
            setup: "\x1b[>31u",
            flags: 31,
            reported: 31,
            keys: vec![
                letter("a", "a", NONE, Press, "\x1b[97;;97u"),
                letter("a-repeat", "a", NONE, Repeat, "\x1b[97;1:2;97u"),
                letter("a-release", "a", NONE, Release, "\x1b[97;1:3u"),
                letter("shift-a", "a", shift, Press, "\x1b[97:65;2;65u"),
                letter("ctrl-a", "a", ctrl, Press, "\x1b[97;5u"),
                letter("ctrl-a-release", "a", ctrl, Release, "\x1b[97;5:3u"),
                named(
                    "escape",
                    Named::Escape,
                    Code::Escape,
                    NONE,
                    Press,
                    "\x1b[27u",
                ),
                named(
                    "escape-release",
                    Named::Escape,
                    Code::Escape,
                    NONE,
                    Release,
                    "\x1b[27;1:3u",
                ),
                named("up", Named::ArrowUp, Code::ArrowUp, NONE, Press, "\x1b[A"),
                named(
                    "up-release",
                    Named::ArrowUp,
                    Code::ArrowUp,
                    NONE,
                    Release,
                    "\x1b[1;1:3A",
                ),
                named("enter", Named::Enter, Code::Enter, NONE, Press, "\x1b[13u"),
                named(
                    "enter-release",
                    Named::Enter,
                    Code::Enter,
                    NONE,
                    Release,
                    "\x1b[13;1:3u",
                ),
            ],
        },
        Group {
            // Flags set (replaced) rather than pushed change the keys too.
            name: "set-8",
            setup: "\x1b[>1u\x1b[=8;1u",
            flags: 8,
            reported: 1,
            keys: vec![
                letter("a", "a", NONE, Press, "\x1b[97u"),
                named(
                    "escape",
                    Named::Escape,
                    Code::Escape,
                    NONE,
                    Press,
                    "\x1b[27u",
                ),
            ],
        },
    ]
}

/// Bytes as readable text (`\x1b[97u`).
fn show(bytes: &[u8]) -> String {
    bytes.escape_ascii().to_string()
}

/// Hex digits, two per byte.
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// The flags in the first `CSI ? flags u` of `answer` (other answers may come before it).
fn flags_in(answer: &[u8]) -> Option<u8> {
    let text = String::from_utf8_lossy(answer);
    text.split("\x1b[?").skip(1).find_map(|part| {
        let digits = part.find(|c: char| !c.is_ascii_digit())?;
        if digits == 0 || !part[digits..].starts_with('u') {
            return None;
        }
        part[..digits].parse().ok()
    })
}

/// The JSON field `name` (hex) as bytes.
fn field(value: &serde_json::Value, name: &str) -> Vec<u8> {
    let text = value[name].as_str().unwrap_or_default();
    (0..text.len() / 2)
        .filter_map(|index| u8::from_str_radix(text.get(2 * index..2 * index + 2)?, 16).ok())
        .collect()
}

#[test]
#[ignore = "conformance test: CI job `conformance` (cargo test --profile stress -- --ignored conformance::)"]
fn stack_and_query() {
    if !have("keyboard", "stack", &["python3"]) {
        return;
    }
    let mut conf = Conf::new("conformance-keyboard-stack");
    let mut checks = Checks::new("keyboard");
    let out = conf.h.dir().join("stack.jsonl");
    let script = repo_file("ci/conformance/keyprobe.py");
    conf.run(&format!(
        "python3 -I '{}' stack '{}'",
        script.display(),
        out.display()
    ))
    .expect("keyprobe.py stack ran");
    let text = std::fs::read_to_string(&out).expect("keyprobe.py wrote its results");
    let results: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).expect("a JSON line"))
        .collect();
    for (case, want) in STACK {
        let case_name = format!("stack/{case}");
        let Some(result) = results.iter().find(|result| result["q"] == *case) else {
            checks.record(&case_name, Err("keyprobe.py did not run it".to_owned()));
            continue;
        };
        let answer = field(result, "a");
        let outcome = if result["complete"] != true {
            Err(format!(
                "the status report after it did not come within the time limit (got {:?})",
                show(&answer)
            ))
        } else {
            match flags_in(&answer) {
                Some(got) if got == *want => Ok(()),
                Some(got) => Err(format!("flags {got}, expected {want}")),
                None => Err(format!(
                    "no `CSI ? flags u` answer (got {:?})",
                    show(&answer)
                )),
            }
        };
        checks.record(&case_name, outcome);
    }
    for result in &results {
        let name = result["q"].as_str().unwrap_or_default();
        if !STACK.iter().any(|(case, _)| *case == name) {
            checks.record(name, Err("no expected flags in keyboard.rs".to_owned()));
        }
    }
    // The pane is still there and its keys are classic again.
    checks.record(
        "stack/clean-after",
        if crate::kitty_keys::flags(conf.mode()) == 0 {
            Ok(())
        } else {
            Err(format!("flags left behind: modes {:?}", conf.mode()))
        },
    );
    checks.finish();
}

#[test]
#[ignore = "conformance test: CI job `conformance` (cargo test --profile stress -- --ignored conformance::)"]
fn keys_reach_the_program() {
    if !have("keyboard", "keys", &["python3"]) {
        return;
    }
    let mut conf = Conf::new("conformance-keyboard-keys");
    let mut checks = Checks::new("keyboard");
    let script = repo_file("ci/conformance/keyprobe.py");
    for group in groups() {
        let result = run_group(&mut conf, &script, &group, &mut checks);
        checks.record(&format!("{}/received", group.name), result);
        if let Err(error) = conf.shell_ready(START) {
            checks.record(&format!("{}/shell", group.name), Err(error));
            break;
        }
    }
    checks.finish();
}

/// Runs the probe for `group`, types its keys, records each key's bytes; whether the probe
/// read exactly all of them.
fn run_group(
    conf: &mut Conf,
    script: &std::path::Path,
    group: &Group,
    checks: &mut Checks,
) -> Result<(), String> {
    let out = conf.h.dir().join(format!("keys-{}.json", group.name));
    let want: Vec<u8> = group.keys.iter().flat_map(|key| key.want.bytes()).collect();
    let marker = conf.h.start(
        conf.pane,
        &format!(
            "python3 -I '{}' keys '{}' {} '{}' {}",
            script.display(),
            out.display(),
            group.name,
            hex(group.setup.as_bytes()),
            want.len()
        ),
        false,
    )?;
    conf.wait_for_text(&format!("keyprobe ready {}", group.name), START)?;
    let flags = crate::kitty_keys::flags(conf.mode());
    if flags != group.flags {
        return Err(format!(
            "the pane has flags {flags} after the setup, expected {}",
            group.flags
        ));
    }
    // What was written so far (the command line, the answer to the query) is not a key.
    let _ = conf.session().take_sent();
    for key in &group.keys {
        let _ = conf.h.app.update(Message::Key(key.event()));
        let sent = conf.session().take_sent();
        let case = format!("{}/{}", group.name, key.name);
        checks.record(
            &case,
            if sent == key.want.as_bytes() {
                Ok(())
            } else {
                Err(format!(
                    "sent {:?}, expected {:?}",
                    show(&sent),
                    show(key.want.as_bytes())
                ))
            },
        );
    }
    if !conf.h.wait_for(conf.pane, &marker, START)? {
        return Err("keyprobe.py did not end".to_owned());
    }
    conf.h.idle(Duration::from_millis(100))?;
    let text = std::fs::read_to_string(&out).map_err(|error| format!("no result: {error}"))?;
    let result: serde_json::Value =
        serde_json::from_str(text.trim()).map_err(|error| format!("result: {error}"))?;
    if flags_in(&field(&result, "setup")) != Some(group.reported) {
        return Err(format!(
            "the probe saw {:?} after the setup, expected flags {}",
            show(&field(&result, "setup")),
            group.reported
        ));
    }
    let got = field(&result, "keys");
    if got == want {
        Ok(())
    } else {
        Err(format!(
            "the program read {:?}, expected {:?}",
            show(&got),
            show(&want)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_step_of_the_probe_has_its_flags() {
        let probe =
            std::fs::read_to_string(repo_file("ci/conformance/keyprobe.py")).expect("keyprobe.py");
        for (case, _) in STACK {
            assert!(
                probe.contains(&format!("(\"{case}\",")),
                "{case} not in keyprobe.py"
            );
        }
        let steps = probe.matches("\n    (\"").count();
        assert_eq!(
            steps,
            STACK.len(),
            "keyprobe.py has steps without flags here"
        );
    }

    #[test]
    fn keyboard_deviations_name_steps_of_the_probe() {
        for deviation in super::super::deviations::ALL
            .iter()
            .filter(|deviation| deviation.suite == "keyboard")
        {
            for case in deviation.case.split_whitespace() {
                let step = case.strip_prefix("stack/").unwrap_or(case);
                assert!(
                    STACK.iter().any(|(name, _)| *name == step),
                    "{}: no case {case}",
                    deviation.id
                );
            }
        }
    }

    #[test]
    fn the_answer_is_read_back() {
        assert_eq!(flags_in(b"\x1b[?31u"), Some(31));
        assert_eq!(flags_in(b"x\x1b[?0u"), Some(0));
        assert_eq!(flags_in(b"\x1b[?u"), None);
        assert_eq!(flags_in(b"\x1b[?6c\x1b[?8u"), Some(8));
        let value = serde_json::json!({ "a": hex(b"\x1b[?5u") });
        assert_eq!(field(&value, "a"), b"\x1b[?5u");
    }

    #[test]
    fn case_names_are_unique_and_releases_carry_no_text() {
        for group in groups() {
            let mut seen = std::collections::HashSet::new();
            for key in &group.keys {
                assert!(seen.insert(key.name), "{}/{} twice", group.name, key.name);
                if key.event == Event::Release {
                    assert!(key.text.is_none());
                    assert!(matches!(key.event(), keyboard::Event::KeyReleased { .. }));
                }
            }
        }
    }
}
