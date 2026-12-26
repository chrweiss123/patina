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
    /// `vttest`, `answers`, `widths`, `apps`, `terminfo`, `keyboard` or `render`.
    pub suite: &'static str,
    /// The cases, separated by blanks: a vttest menu path and screen (`1#3`), a query, a
    /// character, a program and what was checked. A final `*` covers every case that starts
    /// with what comes before it.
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
        id: "tmux-autowrap",
        suite: "vttest",
        case: "1#3 1#4",
        layer: Layer::Reference,
        why: "tmux breaks the lines of vttest's autowrap test; Patina shows the letters in order as vttest asks",
    },
    Deviation {
        id: "origin-mode-cursor-moves",
        suite: "vttest",
        case: "2#7 2#9",
        layer: Layer::Core,
        why: "in origin mode the core adds the top margin twice to relative cursor moves (CUU, CUD, CNL, CPL, CHA), so the cursor lands that many lines too low, at most at the region's bottom",
    },
    Deviation {
        id: "tmux-origin-mode",
        suite: "vttest",
        case: "2#11",
        layer: Layer::Reference,
        why: "tmux does not home the cursor into the scrolling region in vttest's origin mode test; Patina puts the lines where vttest says",
    },
    Deviation {
        id: "dec-graphics-blank",
        suite: "vttest",
        case: "3#1",
        layer: Layer::Reference,
        why: "in the DEC special graphics `_` is a blank; tmux's text capture shows the letter",
    },
    Deviation {
        id: "tmux-reports",
        suite: "vttest",
        case: "6.*",
        layer: Layer::Reference,
        why: "tmux answers vttest's report requests as itself; Patina's answers are checked by the answers suite",
    },
    Deviation {
        id: "soft-hyphen",
        suite: "widths",
        case: "soft-hyphen",
        layer: Layer::Core,
        why: "the core gives the soft hyphen (U+00AD) no cell; glibc gives it one",
    },
    Deviation {
        id: "unicode-version",
        suite: "widths",
        case: "unicode-16-emoji",
        layer: Layer::Core,
        why: "the core knows Unicode 16; glibc 2.39 takes newer characters for unprintable, the core gives emoji two cells",
    },
    Deviation {
        id: "xtwinops",
        suite: "answers",
        case: "xtwinops-*",
        layer: Layer::Patina,
        why: "programs cannot resize, move, iconify or maximise the window",
    },
    Deviation {
        id: "kitty-query-after-set",
        suite: "keyboard",
        case: "stack/set-replace stack/set-union stack/set-difference",
        layer: Layer::Core,
        why: "the core answers `CSI ? u` with the last pushed flags; flags set with `CSI = u` take effect but are not reported",
    },
    Deviation {
        id: "emoji-monochrome-fallback",
        suite: "render",
        case: "emoji-grinning/font emoji-grinning/colour",
        layer: Layer::Toolkit,
        why: "the text engine (cosmic-text) tries DejaVu Sans before Noto Color Emoji, so the emoticons DejaVu Sans has (U+1F600 …) are drawn from it in one colour",
    },
    Deviation {
        id: "kitty-stack-limit",
        suite: "keyboard",
        case: "stack/guard-over-limit",
        layer: Layer::Patina,
        why: "a push beyond 256 modes per screen is undone instead of dropping the oldest mode (the core panics at 4097)",
    },
];

/// The deviation that covers `case` of `suite`, if any.
pub(crate) fn find(suite: &str, case: &str) -> Option<&'static Deviation> {
    ALL.iter().find(|deviation| {
        deviation.suite == suite
            && deviation
                .case
                .split_whitespace()
                .any(|covered| match covered.strip_suffix('*') {
                    Some(prefix) => case.starts_with(prefix),
                    None => covered == case,
                })
    })
}
