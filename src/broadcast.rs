// SPDX-License-Identifier: GPL-3.0-or-later
//! Broadcast: input typed or pasted into one pane goes to several panes at once
//! (like cssh). Broadcast is switched per tab; for a host group it spans all
//! tabs of the group. Single panes can be excluded.
//!
//! This module holds the pure rules (who receives input, when a paste needs a
//! confirmation, what the input line sends) and the small widgets (badge,
//! border, input line, paste confirmation). `main.rs` keeps the state.

use iced::widget::{button, center, column, container, mouse_area, opaque, row, text, text_input};
use iced::{Background, Border, Color, Element, Length};

use crate::fonts;
use crate::theme::{self, PillKind};
use crate::i18n::tr;
use crate::session::PaneId;
use crate::titlebar::TabId;

/// Where input that is about to be sent comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Keys typed in this pane (including word editing actions).
    Typed(PaneId),
    /// Text pasted into this pane (clipboard, primary selection). The bytes are
    /// the UTF-8 text; each target prepares it for its own terminal mode.
    Paste(PaneId),
    /// The broadcast input line of this tab.
    InputLine(TabId),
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
        Self { id: iced::widget::Id::unique(), value: String::new() }
    }
}

/// A multi-line paste waiting for the user's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingPaste {
    /// Pane the text was pasted into.
    pub source: PaneId,
    pub text: String,
    /// Number of panes that would receive it.
    pub panes: usize,
}

/// The panes that receive input. `scope` lists every pane of the tab (or of all
/// tabs of its group) with its "excluded" flag, in display order; `active` is
/// whether broadcast is on for that scope. `source` is the pane typed or pasted
/// in, `None` for the input line.
///
/// Typing in an excluded pane, or with broadcast off, reaches only that pane.
/// The input line reaches all included panes, and nothing with broadcast off.
pub fn targets(source: Option<PaneId>, active: bool, scope: &[(PaneId, bool)]) -> Vec<PaneId> {
    let included = |id: PaneId| scope.iter().any(|(pane, excluded)| *pane == id && !excluded);
    match source {
        Some(source) if !active || !included(source) => vec![source],
        None if !active => Vec::new(),
        _ => scope.iter().filter(|(_, excluded)| !excluded).map(|(pane, _)| *pane).collect(),
    }
}

/// Whether a paste would send a line break (and so run commands); counted in lines.
pub fn pasted_lines(text: &str) -> usize {
    if text.contains(['\n', '\r']) { text.lines().count().max(1) } else { 0 }
}

/// A paste into more than one pane asks first if it contains a line break.
pub fn needs_confirmation(text: &str, targets: usize) -> bool {
    targets > 1 && pasted_lines(text) > 0
}

/// The question of the paste confirmation.
pub fn question(pending: &PendingPaste) -> String {
    let lines = pasted_lines(&pending.text);
    let template = if lines == 1 { tr("Paste 1 line into {panes} panes?") } else { tr("Paste {lines} lines into {panes} panes?") };
    crate::i18n::fill(template, &[("lines", &lines.to_string()), ("panes", &pending.panes.to_string())])
}

/// What the input line sends: the line without control characters, then Enter.
pub fn input_line_bytes(line: &str) -> Vec<u8> {
    let mut bytes: Vec<u8> = line.chars().filter(|c| !c.is_control() || *c == '\t').collect::<String>().into_bytes();
    bytes.push(b'\r');
    bytes
}

fn copper() -> Color {
    theme::tokens().copper
}

/// The pill at the start of a pane's header row while its tab broadcasts:
/// "Broadcast" in copper, or a muted "Broadcast off" for an excluded pane.
/// A click toggles the pane's exclusion.
pub fn badge<'a>(pane: PaneId, excluded: bool) -> Element<'a, Msg> {
    let label = if excluded { tr("Broadcast off") } else { tr("Broadcast") };
    let kind = if excluded { PillKind::Neutral } else { PillKind::Copper };
    button(text(label).size(theme::dim::font_caption()).font(fonts::UI_SEMIBOLD))
        .padding(theme::pill_padding())
        .on_press(Msg::TogglePane(pane))
        .style(move |_theme, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let (background, text_color) = theme::pill_colors(kind);
            // Hovering strengthens the fill a little, so the pill reads as a button.
            let background = if hovered { Color { a: (background.a * 1.7).min(1.0), ..background } } else { background };
            button::Style {
                background: Some(Background::Color(background)),
                text_color,
                border: Border { color: Color::TRANSPARENT, width: 0.0, radius: theme::dim::radius_pill().into() },
                ..button::Style::default()
            }
        })
        .into()
}

/// The input line row at the bottom of a broadcasting tab.
pub fn input_bar(line: &InputLine, panes: usize) -> Element<'_, Msg> {
    let hint = crate::i18n::fill(tr("Send to {panes} panes"), &[("panes", &panes.to_string())]);
    let label = text(tr("Broadcast")).size(13).color(copper());
    let field = text_input(&hint, &line.value)
        .id(line.id.clone())
        .on_input(Msg::Input)
        .on_submit(Msg::Submit)
        .size(13)
        .padding([3, 6])
        .width(Length::Fill);
    container(row![label, field].spacing(8).align_y(iced::Alignment::Center))
        .padding([4, 8])
        .width(Length::Fill)
        .style(|_theme| container::Style {
            background: Some(Background::Color(theme::tokens().card)),
            border: Border { color: copper(), width: 1.0, radius: 0.0.into() },
            ..container::Style::default()
        })
        .into()
}

/// The modal paste confirmation: Paste / Cancel (Enter / Escape).
pub fn confirm_dialog(pending: &PendingPaste) -> Element<'_, Msg> {
    let action = |label: &'static str, message: Msg, primary: bool| {
        button(text(tr(label)).size(14)).padding([4, 14]).on_press(message).style(move |_theme, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let t = theme::tokens();
            let background = match (primary, hovered) {
                (true, _) => t.copper,
                (false, false) => t.card,
                (false, true) => t.fill_subtle,
            };
            let border = if hovered { t.text } else { t.line };
            button::Style {
                background: Some(Background::Color(background)),
                text_color: if primary { t.on_copper } else { t.text },
                border: Border { color: border, width: 1.0, radius: 3.0.into() },
                ..button::Style::default()
            }
        })
    };
    let buttons = row![
        iced::widget::space::horizontal(),
        action("Cancel", Msg::CancelPaste, false),
        action("Paste", Msg::ConfirmPaste, true)
    ]
    .spacing(8);
    let panel = container(column![text(question(pending)).size(15), buttons].spacing(16))
        .padding(16)
        .width(Length::Fixed(380.0))
        .style(|_theme| container::Style {
            background: Some(Background::Color(theme::tokens().card)),
            text_color: Some(theme::tokens().text),
            border: Border { color: copper(), width: 1.0, radius: 6.0.into() },
            ..container::Style::default()
        });
    let backdrop = container(center(opaque(panel))).width(Length::Fill).height(Length::Fill).style(|_theme| container::Style {
        background: Some(Background::Color(theme::tokens().scrim)),
        ..container::Style::default()
    });
    // A click beside the panel cancels; `opaque` keeps everything below inert.
    opaque(mouse_area(backdrop).on_press(Msg::CancelPaste))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(needs_confirmation("reboot\n", 2), "a trailing newline runs the command");
        assert!(needs_confirmation("a\r\nb", 2));
        assert!(!needs_confirmation("ls\npwd", 1), "a single target is a normal paste");
        assert_eq!(pasted_lines("ls"), 0);
        assert_eq!(pasted_lines("ls\n"), 1);
        assert_eq!(pasted_lines("a\nb\nc"), 3);
        assert_eq!(pasted_lines("\n"), 1);
    }

    #[test]
    fn question_names_lines_and_panes() {
        let pending = |text: &str| PendingPaste { source: 1, text: text.to_owned(), panes: 4 };
        assert_eq!(question(&pending("a\nb\nc")), "Paste 3 lines into 4 panes?");
        assert_eq!(question(&pending("reboot\n")), "Paste 1 line into 4 panes?");
    }

    #[test]
    fn input_line_sends_the_line_and_enter() {
        assert_eq!(input_line_bytes("uptime"), b"uptime\r");
        assert_eq!(input_line_bytes(""), b"\r");
        // Control characters never get through; a tab does.
        assert_eq!(input_line_bytes("a\nb\x1b[31m\tc\r"), b"ab[31m\tc\r");
        assert_eq!(input_line_bytes("grüße"), "grüße\r".as_bytes());
    }
}
