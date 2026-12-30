// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (SOC tools: triage sets). Key = English text exactly as passed to
//! `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("unknown key {key}", "unbekannter Schlüssel {key}"),
    (
        "{key} has the wrong type or range",
        "{key} hat den falschen Typ oder Bereich",
    ),
    ("{key} is given twice", "{key} steht doppelt da"),
    ("built-in", "eingebaut"),
    ("own", "eigenes"),
    ("sudo", "sudo"),
    ("cut", "gekürzt"),
    ("stop", "stoppen"),
];
