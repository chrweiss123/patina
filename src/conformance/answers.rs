// SPDX-License-Identifier: GPL-3.0-or-later
//! The answers to queries, comparable to esctest's report tests: `ci/conformance/query.py`
//! runs in the pane, sends each query and records what came back; this file holds what
//! should come back. esctest itself is not run: it checks the screen through DECRQCRA (a
//! checksum of a rectangle of the screen), and Patina gives programs no way to read the screen
//! back (see the deviation `decrqcra`).

use super::{have, repo_file, Checks, Conf};

/// What a query should get back.
enum Expect {
    /// Exactly these bytes.
    Exact(&'static str),
    /// One of these.
    OneOf(&'static [&'static str]),
    /// The secondary device attributes: `CSI > 0 ; <version of the core> ; 1 c`.
    SecondaryAttributes,
    /// A colour: `OSC <prefix> rgb:hhhh/hhhh/hhhh` and then the terminator of the query.
    Colour {
        prefix: &'static str,
        terminator: &'static str,
    },
    /// The size of the text area in pixels: `CSI 4 ; <height> ; <width> t` of the pane.
    Pixels,
    /// No answer (each one a documented deviation or a security choice).
    Nothing,
}

/// Every query of `query.py` with its expected answer.
const CASES: &[(&str, Expect)] = &[
    // Primary device attributes: a VT102; with Sixel (4) where the pane shows images.
    ("da1", Expect::OneOf(&["\x1b[?6c", "\x1b[?6;4c"])),
    ("da2", Expect::SecondaryAttributes),
    ("dsr5", Expect::Exact("\x1b[0n")),
    ("cpr", Expect::Exact("\x1b[3;7R")),
    // DECRQM: 1 set, 2 reset, 0 not recognised.
    ("decrqm-1", Expect::Exact("\x1b[?1;2$y")),
    ("decrqm-7", Expect::Exact("\x1b[?7;1$y")),
    ("decrqm-25", Expect::Exact("\x1b[?25;1$y")),
    ("decrqm-1000", Expect::Exact("\x1b[?1000;2$y")),
    ("decrqm-1004", Expect::Exact("\x1b[?1004;2$y")),
    ("decrqm-1006", Expect::Exact("\x1b[?1006;2$y")),
    ("decrqm-2004", Expect::Exact("\x1b[?2004;2$y")),
    ("decrqm-2004-set", Expect::Exact("\x1b[?2004;1$y")),
    // Synchronized output is supported; the core reports it as reset between updates.
    ("decrqm-2026", Expect::Exact("\x1b[?2026;2$y")),
    ("decrqm-unknown", Expect::Exact("\x1b[?9999;0$y")),
    ("decrqm-ansi-4", Expect::Exact("\x1b[4;2$y")),
    ("csi-14t", Expect::Pixels),
    ("csi-18t", Expect::Exact("\x1b[8;24;80t")),
    (
        "osc10",
        Expect::Colour {
            prefix: "10;",
            terminator: "\x1b\\",
        },
    ),
    (
        "osc11",
        Expect::Colour {
            prefix: "11;",
            terminator: "\x1b\\",
        },
    ),
    (
        "osc11-bel",
        Expect::Colour {
            prefix: "11;",
            terminator: "\x07",
        },
    ),
    (
        "osc12",
        Expect::Colour {
            prefix: "12;",
            terminator: "\x1b\\",
        },
    ),
    (
        "osc4-1",
        Expect::Colour {
            prefix: "4;1;",
            terminator: "\x1b\\",
        },
    ),
    ("osc52", Expect::Nothing),
    ("xtgettcap", Expect::Nothing),
    ("xtversion", Expect::Nothing),
    ("decrqss", Expect::Nothing),
    ("decrqcra", Expect::Nothing),
    ("enq", Expect::Nothing),
    // Programs cannot change the window: the size stays (the query after it answers).
    ("xtwinops-resize", Expect::Exact("\x1b[8;24;80t")),
    ("xtwinops-move", Expect::Exact("\x1b[8;24;80t")),
    ("xtwinops-iconify", Expect::Exact("\x1b[8;24;80t")),
    ("xtwinops-maximise", Expect::Exact("\x1b[8;24;80t")),
    ("xtwinops-fullscreen", Expect::Exact("\x1b[8;24;80t")),
];

/// Bytes as readable text (`\x1b[0n`).
fn show(bytes: &[u8]) -> String {
    bytes.escape_ascii().to_string()
}

/// `text` (hex digits, two per byte) as bytes.
fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(text.get(index..index + 2)?, 16).ok())
        .collect()
}

/// `rgb:hhhh/hhhh/hhhh`: three groups of four hex digits.
fn is_rgb(text: &str) -> bool {
    let Some(groups) = text.strip_prefix("rgb:") else {
        return false;
    };
    let groups: Vec<&str> = groups.split('/').collect();
    groups.len() == 3
        && groups
            .iter()
            .all(|group| group.len() == 4 && group.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Whether `answer` is what `expect` says; `pixels` is the pane's `CSI 4 t` answer.
fn check(expect: &Expect, answer: &[u8], pixels: &str) -> Result<(), String> {
    let text = String::from_utf8_lossy(answer).into_owned();
    let ok = match expect {
        Expect::Exact(want) => text == *want,
        Expect::OneOf(wants) => wants.contains(&text.as_str()),
        Expect::SecondaryAttributes => text
            .strip_prefix("\x1b[>0;")
            .and_then(|rest| rest.strip_suffix(";1c"))
            .is_some_and(|version| {
                !version.is_empty() && version.chars().all(|c| c.is_ascii_digit())
            }),
        Expect::Colour { prefix, terminator } => text
            .strip_prefix("\x1b]")
            .and_then(|rest| rest.strip_prefix(*prefix))
            .and_then(|rest| rest.strip_suffix(*terminator))
            .is_some_and(is_rgb),
        Expect::Pixels => text == pixels,
        Expect::Nothing => answer.is_empty(),
    };
    if ok {
        Ok(())
    } else {
        let want = match expect {
            Expect::Exact(want) => show(want.as_bytes()),
            Expect::OneOf(wants) => wants
                .iter()
                .map(|want| show(want.as_bytes()))
                .collect::<Vec<_>>()
                .join(" or "),
            Expect::SecondaryAttributes => r"\x1b[>0;<version>;1c".to_owned(),
            Expect::Colour { prefix, terminator } => format!(
                r"\x1b]{prefix}rgb:hhhh/hhhh/hhhh{}",
                show(terminator.as_bytes())
            ),
            Expect::Pixels => show(pixels.as_bytes()),
            Expect::Nothing => "no answer".to_owned(),
        };
        Err(format!("got {:?}, expected {want}", show(answer)))
    }
}

#[test]
#[ignore = "conformance test: CI job `conformance` (cargo test --profile stress -- --ignored conformance::)"]
fn queries_get_the_expected_answers() {
    if !have("answers", "all", &["python3"]) {
        return;
    }
    let mut conf = Conf::new("conformance-answers");
    let mut checks = Checks::new("answers");
    let out = conf.h.dir().join("answers.jsonl");
    let script = repo_file("ci/conformance/query.py");
    conf.run(&format!(
        "python3 -I '{}' '{}'",
        script.display(),
        out.display()
    ))
    .expect("query.py ran");
    let size = conf.session().window_size();
    let pixels = format!(
        "\x1b[4;{};{}t",
        u32::from(size.num_lines) * u32::from(size.cell_height),
        u32::from(size.num_cols) * u32::from(size.cell_width)
    );
    let text = std::fs::read_to_string(&out).expect("query.py wrote its results");
    let results: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).expect("a JSON line"))
        .collect();
    for (case, expect) in CASES {
        let Some(result) = results.iter().find(|result| result["q"] == *case) else {
            checks.record(case, Err("query.py did not send it".to_owned()));
            continue;
        };
        let answer = result["a"].as_str().and_then(unhex).unwrap_or_default();
        let outcome = if result["complete"] == true {
            check(expect, &answer, &pixels)
        } else {
            Err(format!(
                "the status report after it did not come within the time limit (got {:?})",
                show(&answer)
            ))
        };
        if matches!(expect, Expect::Nothing) || case.starts_with("xtwinops-") {
            checks.record_expected(case, outcome);
        } else {
            checks.record(case, outcome);
        }
    }
    for result in &results {
        let name = result["q"].as_str().unwrap_or_default();
        if !CASES.iter().any(|(case, _)| *case == name) {
            checks.record(name, Err("no expected answer in answers.rs".to_owned()));
        }
    }
    checks.finish();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_checked_by_their_shape() {
        let pixels = "\x1b[4;480;800t";
        assert!(check(&Expect::Exact("\x1b[0n"), b"\x1b[0n", pixels).is_ok());
        assert!(check(&Expect::Exact("\x1b[0n"), b"\x1b[3n", pixels).is_err());
        let da1 = Expect::OneOf(&["\x1b[?6c", "\x1b[?6;4c"]);
        assert!(check(&da1, b"\x1b[?6;4c", pixels).is_ok());
        assert!(check(&da1, b"\x1b[?62c", pixels).is_err());
        assert!(check(&Expect::SecondaryAttributes, b"\x1b[>0;2600;1c", pixels).is_ok());
        assert!(check(&Expect::SecondaryAttributes, b"\x1b[>0;;1c", pixels).is_err());
        let colour = Expect::Colour {
            prefix: "11;",
            terminator: "\x07",
        };
        assert!(check(&colour, b"\x1b]11;rgb:1e1e/2020/2a2a\x07", pixels).is_ok());
        assert!(check(&colour, b"\x1b]11;rgb:1e1e/2020/2a2a\x1b\\", pixels).is_err());
        assert!(check(&colour, b"\x1b]11;rgb:1e/20/2a\x07", pixels).is_err());
        assert!(check(&Expect::Pixels, pixels.as_bytes(), pixels).is_ok());
        assert!(check(&Expect::Nothing, b"", pixels).is_ok());
        let error = check(&Expect::Nothing, b"\x1b[>0;1q", pixels).unwrap_err();
        assert!(error.contains("no answer"), "{error}");
    }

    #[test]
    fn hex_is_decoded() {
        assert_eq!(unhex("1b5b306e"), Some(b"\x1b[0n".to_vec()));
        assert_eq!(unhex(""), Some(Vec::new()));
        assert_eq!(unhex("1b5"), None);
        assert_eq!(unhex("zz"), None);
    }

    /// Every query of query.py has an expected answer here (and the other way round).
    #[test]
    fn every_query_has_an_expected_answer() {
        let script = std::fs::read_to_string(repo_file("ci/conformance/query.py")).unwrap();
        for (case, _) in CASES {
            assert!(
                script.contains(&format!("(\"{case}\", ")),
                "query.py lacks {case}"
            );
        }
        let sent = script.matches("    (\"").count();
        assert_eq!(sent, CASES.len(), "query.py sends queries answers.rs lacks");
    }
}
