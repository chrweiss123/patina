// SPDX-License-Identifier: GPL-3.0-or-later
//! The known differences of the conformance tests: each one is documented in
//! `docs/compatibility.md` under its `id` (an anchor there; `deviations_are_documented`
//! checks both directions).
//!
//! How a difference is decided: one in a layer Patina owns (key and mouse encoding, the
//! answers the GUI gives, drawing, the tap) is fixed, with a regression test; one in the
//! terminal core (alacritty_terminal) is documented here and never emulated in front of the
//! core; a mistake of the reference (tmux) is documented as such. Patina's own deliberate
//! choices (security) are documented too.

/// Where a difference comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(
    dead_code,
    reason = "the layers are data for the documentation; not every one has an entry at all times"
)]
pub(crate) enum Layer {
    /// The terminal core (alacritty_terminal and its parser vte).
    Core,
    /// The GUI toolkit (iced).
    Toolkit,
    /// A deliberate choice of Patina.
    Patina,
    /// The reference (tmux) is wrong or differs from the VT100.
    Reference,
}

impl Layer {
    pub fn name(self) -> &'static str {
        match self {
            Layer::Core => "core",
            Layer::Toolkit => "toolkit",
            Layer::Patina => "patina",
            Layer::Reference => "reference",
        }
    }
}

/// One known difference.
#[derive(Debug)]
pub(crate) struct Deviation {
    /// Its anchor in docs/compatibility.md.
    pub id: &'static str,
    /// `vttest`, `answers`, `widths`, `apps` or `terminfo`.
    pub suite: &'static str,
    /// The case: a vttest menu path and screen (`1#3`), a query, a character, a program and
    /// what was checked. A final `*` covers every case that starts with what comes before it.
    pub case: &'static str,
    pub layer: Layer,
    /// One line, English.
    pub why: &'static str,
}

/// Every known difference.
pub(crate) const ALL: &[Deviation] = &[
    Deviation {
        id: "osc52",
        suite: "answers",
        case: "osc52",
        layer: Layer::Patina,
        why: "programs may neither read nor write the clipboard (OSC 52 is off)",
    },
    Deviation {
        id: "decrqcra",
        suite: "answers",
        case: "decrqcra",
        layer: Layer::Patina,
        why: "no screen read-back: a program could read what other commands printed",
    },
    Deviation {
        id: "xtgettcap",
        suite: "answers",
        case: "xtgettcap",
        layer: Layer::Core,
        why: "the core does not answer XTGETTCAP; programs fall back to terminfo",
    },
    Deviation {
        id: "xtversion",
        suite: "answers",
        case: "xtversion",
        layer: Layer::Core,
        why: "the core does not answer XTVERSION; TERM_PROGRAM names Patina instead",
    },
    Deviation {
        id: "decrqss",
        suite: "answers",
        case: "decrqss",
        layer: Layer::Core,
        why: "the core does not answer DECRQSS",
    },
    Deviation {
        id: "enq",
        suite: "answers",
        case: "enq",
        layer: Layer::Core,
        why: "no answerback message for ENQ",
    },
    Deviation {
        id: "xtwinops",
        suite: "answers",
        case: "xtwinops-*",
        layer: Layer::Patina,
        why: "programs cannot resize, move, iconify or maximise the window",
    },
];

/// The deviation that covers `case` of `suite`, if any.
pub(crate) fn find(suite: &str, case: &str) -> Option<&'static Deviation> {
    ALL.iter().find(|deviation| {
        deviation.suite == suite
            && match deviation.case.strip_suffix('*') {
                Some(prefix) => case.starts_with(prefix),
                None => deviation.case == case,
            }
    })
}
