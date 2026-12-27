// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugin API 3: timers of a plugin).
//! Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("too many timers", "zu viele Timer"),
    (
        "the timers are not in the format of the plugin API",
        "die Timer haben nicht das Format der Plugin-API",
    ),
    (
        "every timer needs its own valid name",
        "jeder Timer braucht einen eigenen gültigen Namen",
    ),
    (
        "the timer “{name}” runs every {secs} s; at least {min} s are allowed",
        "der Timer „{name}“ läuft alle {secs} s; erlaubt sind mindestens {min} s",
    ),
];
