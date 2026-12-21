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

use crate::colors::{self, to_iced};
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
    to_iced(colors::palette().copper)
}

/// Width of the copper frame around participating panes.
pub const BORDER_WIDTH: f32 = 2.0;

/// The copper frame drawn over a participating pane (it does not take up space,
/// so switching broadcast never resizes the terminal). The focused pane keeps a
/// thin accent line inside the frame, so the focus stays visible.
pub fn frame<'a, M: 'a>(focused: bool) -> Element<'a, M> {
    let inner = container(iced::widget::Space::new()).width(Length::Fill).height(Length::Fill).style(move |_theme| {
        container::Style {
            border: Border {
                color: if focused { to_iced(colors::palette().accent) } else { Color::TRANSPARENT },
                width: 1.0,
                radius: 0.0.into(),
            },
            ..container::Style::default()
        }
    });
    container(inner)
        .padding(BORDER_WIDTH)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(|_theme| container::Style {
            border: Border { color: copper(), width: BORDER_WIDTH, radius: 0.0.into() },
            ..container::Style::default()
        })
        .into()
}

/// The badge in the bottom right corner of a pane while its tab broadcasts:
/// "Broadcast" in copper, or a muted "Broadcast off" for an excluded pane.
/// A click toggles the pane's exclusion.
pub fn badge<'a>(pane: PaneId, excluded: bool) -> Element<'a, Msg> {
    let label = if excluded { tr("Broadcast off") } else { tr("Broadcast") };
    let badge = button(text(label).size(11))
        .padding([1, 6])
        .on_press(Msg::TogglePane(pane))
        .style(move |_theme, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let palette = colors::palette();
            let (background, text_color, border) = if excluded {
                (if hovered { palette.surface_hover } else { palette.surface }, palette.text_muted, palette.border_inactive)
            } else {
                (palette.copper, palette.background, if hovered { palette.foreground } else { palette.copper })
            };
            button::Style {
                background: Some(Background::Color(to_iced(background))),
                text_color: to_iced(text_color),
                border: Border { color: to_iced(border), width: 1.0, radius: 3.0.into() },
                ..button::Style::default()
            }
        });
    container(badge)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(BORDER_WIDTH + 3.0)
        .align_x(iced::alignment::Horizontal::Right)
        .align_y(iced::alignment::Vertical::Bottom)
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
            background: Some(Background::Color(to_iced(colors::palette().surface))),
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
            let palette = colors::palette();
            let background = match (primary, hovered) {
                (true, _) => palette.copper,
                (false, false) => palette.surface,
                (false, true) => palette.surface_hover,
            };
            let border = if hovered { palette.foreground } else { palette.border_inactive };
            button::Style {
                background: Some(Background::Color(to_iced(background))),
                text_color: to_iced(if primary { palette.background } else { palette.foreground }),
                border: Border { color: to_iced(border), width: 1.0, radius: 3.0.into() },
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
            background: Some(Background::Color(to_iced(colors::palette().surface))),
            text_color: Some(to_iced(colors::palette().foreground)),
            border: Border { color: copper(), width: 1.0, radius: 6.0.into() },
            ..container::Style::default()
        });
    let backdrop = container(center(opaque(panel))).width(Length::Fill).height(Length::Fill).style(|_theme| container::Style {
        background: Some(Background::Color(Color { a: 0.45, ..Color::BLACK })),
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
