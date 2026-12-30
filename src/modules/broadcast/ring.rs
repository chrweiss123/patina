// SPDX-License-Identifier: GPL-3.0-or-later
//! Broadcast: input typed or pasted into one pane goes to several panes at once
//! (like cssh). The panes that take part in one broadcast form a ring (`Ring`): all
//! panes of a tab, of a host group, or panes picked from any tab and window. Several
//! rings can exist at the same time; a pane belongs to at most one. Single members
//! can be excluded (they stay members, muted).
//!
//! This module holds the pure rules (who receives input, when a paste needs a
//! confirmation, what the input line sends) and the small widgets (badge,
//! border, input line, paste confirmation). `main.rs` keeps the state; the ring
//! bookkeeping across windows is in `broadcast_app.rs`.

use crate::present_view::{text, text_input};
use iced::widget::{column, container, row};
use iced::{Element, Length, Padding};

use crate::focus::{self, Scope, Spec};
use crate::fonts;
use crate::icons::{self, Glyph};
use crate::overlay;
use crate::overlay::{CardKind, Place};
use crate::session::PaneId;
use crate::theme::{self, ButtonKind, PillKind, Surface};
use crate::titlebar::TabId;

/// Names one broadcast for as long as it runs (unique while Patina runs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RingId(pub u64);

/// The broadcast a pane takes part in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ring {
    pub id: RingId,
    /// Started for all panes of a tab or a group: a pane split off a member joins too. A ring
    /// of picked panes never grows by itself.
    pub whole: bool,
}

/// Where input that is about to be sent comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Keys typed in this pane (including word editing actions).
    Typed(PaneId),
    /// Text pasted into this pane (clipboard, primary selection). The bytes are
    /// the UTF-8 text; each target prepares it for its own terminal mode.
    Paste(PaneId),
    /// A snippet inserted into this pane (see `snippets.rs`): its text is sent like a paste, and
    /// with the flag set Enter follows, outside of the bracketed paste.
    Snippet(PaneId, bool),
    /// Text a plugin sends to this pane (see `plugin_app.rs`): delivered like a snippet, with
    /// Enter after it if the flag is set; always confirmed first for a live pane or several panes.
    Plugin(PaneId, bool),
    /// The broadcast input line of this tab.
    InputLine(TabId),
    /// Enter in the input editor of this pane (see `editor/`): the text is sent as a snippet
    /// with "Send Enter" is, to the panes typing in this pane reaches.
    Editor(PaneId),
}

/// Messages of the broadcast widgets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Click on a pane's badge: exclude it from broadcast or include it again.
    TogglePane(PaneId),
    /// Text of the input line changed.
    Input(String),
    /// Enter in the input line: send it to all participating panes.
    Submit,
    /// The comparison's button in the input bar: show its result.
    ShowResult,
    /// Answer of the paste confirmation.
    ConfirmPaste,
    CancelPaste,
}

/// The cssh-like input line at the bottom of a tab.
#[derive(Debug)]
pub struct InputLine {
    /// Identifier of the input field (for focus).
    pub id: iced::widget::Id,
    pub value: String,
}

impl InputLine {
    pub fn new() -> Self {
        Self {
            id: iced::widget::Id::unique(),
            value: String::new(),
        }
    }
}

/// A multi-line paste waiting for the user's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingPaste {
    /// Pane the text was pasted into.
    pub source: PaneId,
    pub text: String,
    /// The panes that would receive it, as the question counts them. "Paste" sends to these
    /// only (see `App::broadcast_message`).
    pub targets: Vec<PaneId>,
    /// `Some(send_enter)` for a snippet: the text is sent as the snippet's, with Enter after it if set.
    pub snippet: Option<bool>,
    /// The text comes from the input editor of `source` (with `snippet: Some(true)`): it is sent
    /// as the editor's, and the question says "send" instead of "paste".
    pub editor: bool,
}

impl PendingPaste {
    /// Number of panes that would receive it.
    pub fn panes(&self) -> usize {
        self.targets.len()
    }

    /// The text as the panes will see it: for a snippet with "send Enter" a line break follows
    /// (so the question counts the line that runs).
    pub fn effective_text(&self) -> std::borrow::Cow<'_, str> {
        if self.snippet == Some(true) {
            format!("{}\n", self.text).into()
        } else {
            self.text.as_str().into()
        }
    }
}

/// The panes that receive input. `scope` lists every member of the ring with its
/// "excluded" flag, in display order; `active` is whether there is a ring at all.
/// `source` is the pane typed or pasted in, `None` for the input line.
///
/// Typing in an excluded pane, or with broadcast off, reaches only that pane.
/// The input line reaches all included panes, and nothing with broadcast off.
pub fn targets(source: Option<PaneId>, active: bool, scope: &[(PaneId, bool)]) -> Vec<PaneId> {
    let included = |id: PaneId| {
        scope
            .iter()
            .any(|(pane, excluded)| *pane == id && !excluded)
    };
    match source {
        Some(source) if !active || !included(source) => vec![source],
        None if !active => Vec::new(),
        _ => scope
            .iter()
            .filter(|(_, excluded)| !excluded)
            .map(|(pane, _)| *pane)
            .collect(),
    }
}

/// Whether a paste would send a line break (and so run commands); counted in lines.
/// A bare '\r' breaks a line as well as '\n' and "\r\n": the paste sends each as Enter.
pub fn pasted_lines(text: &str) -> usize {
    if text.contains(['\n', '\r']) {
        text.replace("\r\n", "\n")
            .replace('\r', "\n")
            .lines()
            .count()
            .max(1)
    } else {
        0
    }
}

/// A paste into more than one pane asks first if it contains a line break.
pub fn needs_confirmation(text: &str, targets: usize) -> bool {
    targets > 1 && pasted_lines(text) > 0
}

/// The question of the paste confirmation.
pub fn question(pending: &PendingPaste) -> String {
    let lines = pasted_lines(&pending.effective_text());
    let template = match (pending.editor, lines == 1) {
        (true, true) => crate::modules::mtt("broadcast", "send-1-line-to-panes-panes"),
        (true, false) => crate::modules::mtt("broadcast", "send-lines-lines-to-panes-panes"),
        (false, true) => crate::modules::mtt("broadcast", "paste-1-line-into-panes-panes"),
        (false, false) => crate::modules::mtt("broadcast", "paste-lines-lines-into-panes-panes"),
    };
    crate::i18n::fill(
        template,
        &[
            ("lines", &lines.to_string()),
            ("panes", &pending.panes().to_string()),
        ],
    )
}

/// What the input line sends: the line without control characters, then Enter.
pub fn input_line_bytes(line: &str) -> Vec<u8> {
    let mut bytes: Vec<u8> = line
        .chars()
        .filter(|c| !c.is_control() || *c == '\t')
        .collect::<String>()
        .into_bytes();
    bytes.push(b'\r');
    bytes
}

/// The pill at the start of a pane's header row while its tab broadcasts:
/// "Broadcast" in copper, or a muted "Broadcast off" for an excluded pane.
/// A click toggles the pane's exclusion.
pub fn badge<'a>(pane: PaneId, excluded: bool) -> Element<'a, Msg> {
    let label = if excluded {
        crate::modules::mt("broadcast", "broadcast-off")
    } else {
        crate::modules::mt("broadcast", "broadcast")
    };
    let kind = if excluded {
        PillKind::Neutral
    } else {
        PillKind::Copper
    };
    overlay::pill_button(label, kind, Msg::TogglePane(pane))
}

/// What the input bar says about the comparison of the last command's outputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarStatus {
    /// "Comparing… 2/6" (collecting, then comparing).
    Collecting { done: usize, total: usize },
    /// Done: a button with the number of groups ("Same output" for one).
    Groups(usize),
}

/// "4 panes" ("1 pane") when every member receives, else "3 of 4 panes": the panes the next
/// input reaches (running, not left out) of the members of the broadcast.
pub fn receiving_text(receiving: usize, members: usize) -> String {
    if receiving >= members {
        crate::layouts::panes_text(receiving)
    } else if members == 1 {
        crate::modules::mta("broadcast", "n-of-1-pane", &[("n", &receiving.to_string())])
    } else {
        crate::modules::mta(
            "broadcast",
            "n-of-total-panes",
            &[
                ("n", &receiving.to_string()),
                ("total", &members.to_string()),
            ],
        )
    }
}

/// The input line row at the bottom of a broadcasting tab: a copper-bordered
/// card with the broadcast icon, the field, the panes the input reaches (`panes`) of the
/// `members`, how many of them are live (in red, when any is) and "Send".
pub fn input_bar(
    line: &InputLine,
    panes: usize,
    members: usize,
    live: usize,
    status: Option<BarStatus>,
) -> Element<'_, Msg> {
    let t = theme::tokens();
    let shown = receiving_text(panes, members);
    let placeholder = crate::modules::mta("broadcast", "send-to-panes", &[("panes", &shown)]);
    let field = text_input(&placeholder, &line.value)
        .id(line.id.clone())
        .on_input(Msg::Input)
        .on_submit(Msg::Submit)
        .size(theme::dim::font_mono())
        .font(fonts::TERMINAL_FONT)
        .padding(0)
        .width(Length::Fill)
        .style(overlay::bare_input_style);
    // Live hosts among the targets (also in hidden tabs and other windows) are named here.
    let live = (live > 0).then(|| {
        Element::from(
            text(crate::modules::mta(
                "broadcast",
                "count-live",
                &[("count", &live.to_string())],
            ))
            .size(theme::dim::font_small())
            .font(fonts::UI_SEMIBOLD)
            .color(t.live_text),
        )
    });
    let content = row![
        icons::icon(Glyph::Broadcast, t.copper_text, theme::dim::scaled(16.0)),
        field,
        text(shown)
            .size(theme::dim::font_small())
            .color(t.text_tertiary),
    ]
    .extend(live)
    .extend(status.map(|status| {
        match status {
            BarStatus::Collecting { done, total } => Element::from(
                text(crate::modules::mta(
                    "broadcast",
                    "comparing-done-total",
                    &[("done", &done.to_string()), ("total", &total.to_string())],
                ))
                .size(theme::dim::font_small())
                .color(t.text_tertiary),
            ),
            BarStatus::Groups(groups) => {
                let label = if groups == 0 {
                    crate::modules::mt("broadcast", "show-last-result").to_owned()
                } else if groups == 1 {
                    crate::modules::mt("broadcast", "same-output").to_owned()
                } else {
                    crate::modules::mta(
                        "broadcast",
                        "count-groups",
                        &[("count", &groups.to_string())],
                    )
                };
                overlay::compact_action(label, ButtonKind::Soft, Some(Msg::ShowResult))
            }
        }
    }))
    .push(overlay::action(
        crate::modules::mt("broadcast", "send"),
        ButtonKind::Copper,
        Some(Msg::Submit),
    ))
    .spacing(theme::dim::scaled(10.0))
    .align_y(iced::Alignment::Center);
    container(content)
        .padding(Padding {
            top: 0.0,
            right: theme::dim::space_m(),
            bottom: 0.0,
            left: theme::dim::scaled(14.0),
        })
        .width(Length::Fill)
        .height(Length::Fixed(theme::dim::scaled(48.0)))
        .align_y(iced::alignment::Vertical::Center)
        .style(theme::container_style(
            Surface::BroadcastBar,
            theme::dim::radius_card(),
        ))
        .into()
}

/// The modal paste confirmation: Paste / Cancel (Enter / Escape).
/// `shown`: the control the keyboard focus ring is drawn on (Cancel, Paste).
pub fn confirm_dialog(pending: &PendingPaste, anim: f32, shown: Option<usize>) -> Element<'_, Msg> {
    let header = row![
        overlay::icon_tile(Glyph::Broadcast, PillKind::Copper),
        text(question(pending))
            .size(theme::dim::font_heading())
            .font(fonts::UI_SEMIBOLD)
            .width(Length::Fill),
    ]
    .spacing(theme::dim::space_l())
    .align_y(iced::Alignment::Center);
    let radius = theme::dim::radius_button_large();
    let buttons = focus::scoped(Scope::PasteConfirm, shown, || {
        row![
            iced::widget::space::horizontal(),
            focus::control(
                overlay::action(
                    crate::modules::mt("broadcast", "cancel"),
                    ButtonKind::Secondary,
                    Some(Msg::CancelPaste)
                ),
                Spec::press(Some(Msg::CancelPaste)),
                radius
            ),
            focus::control(
                overlay::action(
                    crate::modules::mt("broadcast", "paste"),
                    ButtonKind::Copper,
                    Some(Msg::ConfirmPaste)
                ),
                Spec::press(Some(Msg::ConfirmPaste)),
                radius
            ),
        ]
        .spacing(theme::dim::space_m())
    });
    let card = overlay::card(
        column![header, buttons].spacing(theme::dim::space_xxl()),
        CardKind::Panel,
        anim,
    )
    .padding(theme::dim::scaled(22.0))
    .width(Length::Fixed(theme::dim::confirm_width()));
    // A click beside the card cancels.
    overlay::modal(card, Place::Center, Some(Msg::CancelPaste), anim)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_count_names_the_panes_the_input_reaches() {
        assert_eq!(receiving_text(5, 5), "5 panes");
        assert_eq!(receiving_text(1, 1), "1 pane");
        assert_eq!(receiving_text(4, 5), "4 of 5 panes");
        assert_eq!(receiving_text(0, 2), "0 of 2 panes");
        assert_eq!(receiving_text(0, 1), "0 of 1 pane");
        crate::i18n::set_language(crate::i18n::Lang::De);
        let german = [receiving_text(0, 1), receiving_text(0, 2)];
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert_eq!(german, ["0 von 1 Pane", "0 von 2 Panes"]);
    }

    #[test]
    fn the_input_bar_shows_the_comparison() {
        let _ = crate::view::measure_cell(14.0);
        let line = InputLine::new();
        for status in [
            None,
            Some(BarStatus::Collecting { done: 1, total: 3 }),
            Some(BarStatus::Groups(0)),
            Some(BarStatus::Groups(1)),
            Some(BarStatus::Groups(4)),
        ] {
            let _ = input_bar(&line, 3, 4, 1, status);
        }
    }

    #[test]
    fn fan_out_reaches_included_panes_only() {
        let scope = [(1, false), (2, true), (3, false), (4, false)];
        // Broadcast on: typing in an included pane reaches every included pane.
        assert_eq!(targets(Some(1), true, &scope), [1, 3, 4]);
        assert_eq!(targets(Some(4), true, &scope), [1, 3, 4]);
        // An excluded pane only talks to itself.
        assert_eq!(targets(Some(2), true, &scope), [2]);
        // Broadcast off: only the source.
        assert_eq!(targets(Some(3), false, &scope), [3]);
        // The input line: all included panes, nothing with broadcast off.
        assert_eq!(targets(None, true, &scope), [1, 3, 4]);
        assert!(targets(None, false, &scope).is_empty());
        // A source outside the scope (should not happen) is not multiplied.
        assert_eq!(targets(Some(9), true, &scope), [9]);
    }

    #[test]
    fn only_pastes_with_line_breaks_into_several_panes_ask() {
        assert!(!needs_confirmation("ls -l", 5));
        assert!(needs_confirmation("ls\npwd", 5));
        assert!(
            needs_confirmation("reboot\n", 2),
            "a trailing newline runs the command"
        );
        assert!(needs_confirmation("a\r\nb", 2));
        assert!(
            !needs_confirmation("ls\npwd", 1),
            "a single target is a normal paste"
        );
        assert_eq!(pasted_lines("ls"), 0);
        assert_eq!(pasted_lines("ls\n"), 1);
        assert_eq!(pasted_lines("a\nb\nc"), 3);
        assert_eq!(pasted_lines("\n"), 1);
        assert_eq!(pasted_lines("a\n\nb"), 3, "blank lines still count");
    }

    #[test]
    fn bare_carriage_returns_count_as_line_breaks() {
        assert_eq!(pasted_lines("a\rb\rc"), 3);
        assert_eq!(pasted_lines("a\r\nb"), 2);
        assert_eq!(pasted_lines("cd /tmp\rrm -rf build\rmake\r"), 3);
        assert_eq!(pasted_lines("\r"), 1);
        assert!(needs_confirmation("cmd1\rcmd2\rcmd3\r", 4));
    }

    #[test]
    fn question_names_lines_and_panes() {
        let pending = |text: &str| PendingPaste {
            source: 1,
            text: text.to_owned(),
            targets: vec![1, 2, 3, 4],
            snippet: None,
            editor: false,
        };
        assert_eq!(question(&pending("a\nb\nc")), "Paste 3 lines into 4 panes?");
        assert_eq!(question(&pending("reboot\n")), "Paste 1 line into 4 panes?");
    }

    #[test]
    fn the_editors_question_says_send() {
        let editor = |text: &str| PendingPaste {
            source: 1,
            text: text.to_owned(),
            targets: vec![1, 2],
            snippet: Some(true),
            editor: true,
        };
        assert_eq!(
            question(&editor("echo a\necho b")),
            "Send 2 lines to 2 panes?"
        );
        assert_eq!(question(&editor("echo a")), "Send 1 line to 2 panes?");
    }

    #[test]
    fn a_snippet_that_presses_enter_counts_the_line_it_runs() {
        let snippet = |text: &str, enter: bool| PendingPaste {
            source: 1,
            text: text.to_owned(),
            targets: vec![1, 2, 3],
            snippet: Some(enter),
            editor: false,
        };
        let runs = snippet("reboot", true);
        assert_eq!(runs.effective_text(), "reboot\n");
        assert!(needs_confirmation(&runs.effective_text(), runs.panes()));
        assert_eq!(question(&runs), "Paste 1 line into 3 panes?");
        assert_eq!(
            question(&snippet("a\nb", true)),
            "Paste 2 lines into 3 panes?"
        );
        // Without Enter the text stays as it is: one line without a break runs nothing.
        let typed = snippet("reboot", false);
        assert_eq!(typed.effective_text(), "reboot");
        assert!(!needs_confirmation(&typed.effective_text(), typed.panes()));
    }

    #[test]
    fn input_line_sends_the_line_and_enter() {
        assert_eq!(input_line_bytes("uptime"), b"uptime\r");
        assert_eq!(input_line_bytes(""), b"\r");
        // Control characters never get through; a tab does.
        assert_eq!(input_line_bytes("a\nb\x1b[31m\tc\r"), b"ab[31m\tc\r");
        assert_eq!(input_line_bytes("grüße"), "grüße\r".as_bytes());
        // DEL and the C1 controls (a single-character CSI among them) are dropped too.
        assert_eq!(input_line_bytes("a\x7fb\u{9b}31mc\u{85}"), b"ab31mc\r");
    }
}
