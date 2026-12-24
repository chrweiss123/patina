// SPDX-License-Identifier: GPL-3.0-or-later
//! Pane names: sanitising, the inline rename state and the header row (pills
//! and name) above the terminal canvas of a pane.

use iced::widget::{container, mouse_area, row, text, text_input};
use iced::{Element, Length};

use crate::i18n::tr;
use crate::theme;

/// Longest pane name in characters.
pub const MAX_NAME_CHARS: usize = 64;

/// Makes a name entered by the user harmless: control characters (including
/// newlines) and those that reorder or hide text are removed, surrounding whitespace is
/// trimmed and the length is limited. An empty result means "no name".
pub fn sanitize_name(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|c| !crate::cleantext::is_hidden(*c))
        .collect();
    let name: String = cleaned.trim().chars().take(MAX_NAME_CHARS).collect();
    let name = name.trim_end().to_owned();
    (!name.is_empty()).then_some(name)
}

/// State of the open inline rename input.
pub struct RenameState {
    /// Identifier of the input field (for focus).
    pub id: iced::widget::Id,
    /// Current text of the input field.
    pub value: String,
}

impl RenameState {
    pub fn new(current: Option<&str>) -> Self {
        Self {
            id: iced::widget::Id::unique(),
            value: current.unwrap_or_default().to_owned(),
        }
    }
}

/// Messages of the rename input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameMsg {
    Input(String),
    /// Enter: apply the text (empty clears the name).
    Commit,
    /// Escape: discard the text.
    Cancel,
}

/// What the header row of a pane shows besides the name.
pub struct Strip<'a, M> {
    /// The pane's name, if it has one.
    pub name: Option<&'a str>,
    /// The inline rename input, if open.
    pub rename: Option<&'a RenameState>,
    /// Shows the "LIVE" pill.
    pub live: bool,
    /// The pane has keyboard focus (tints the name pill).
    pub focused: bool,
    /// The broadcast pill, while the tab broadcasts.
    pub broadcast: Option<Element<'a, M>>,
    /// The pane's output is being recorded: its "REC" pill, which stops the recording
    /// when clicked, sends this message.
    pub recording: Option<M>,
    /// The pane is shown alone in its tab: its "maximised" pill, which restores the
    /// layout when clicked, sends this message.
    pub maximised: Option<M>,
    /// Pressing the name starts dragging the pane (sends this message); `None` while
    /// the pane cannot be moved (it is maximised, or alone in its tab).
    pub drag: Option<M>,
    /// The `user@host` of the newest prompt (see `userhost.rs`) and its pill colours.
    pub user_host: Option<(String, theme::PillKind)>,
    /// A click on the `user@host` pill sends this message (it copies the host name); `None`:
    /// the pill is only shown.
    pub copy_host: Option<M>,
    /// The user's note about the pane's host (Settings → Hosts & Broadcast), shown last.
    pub note: Option<&'a str>,
}

/// Longest note shown in the header row; a longer one ends in "…" and shows whole as its tooltip.
pub const NOTE_CHARS: usize = 40;

/// The header row above the terminal: pills first (broadcast, live, recording, maximised), then the
/// name, then the prompt's `user@host`, then the host's note. Without pills the name itself is a
/// pill (verdigris when focused); next to pills it is plain text, as in the drafts. While
/// renaming, the input field takes the name's place. The row keeps its height either way.
pub fn strip<'a, M: Clone + 'a>(
    strip: Strip<'a, M>,
    on_rename: impl Fn(RenameMsg) -> M + 'a,
) -> Element<'a, M> {
    let Strip {
        name,
        rename,
        live,
        focused,
        broadcast,
        recording,
        maximised,
        drag,
        user_host,
        copy_host,
        note,
    } = strip;
    let with_pills = live
        || broadcast.is_some()
        || recording.is_some()
        || maximised.is_some()
        || user_host.is_some();
    let size = theme::dim::font_small();
    let name_element: Option<Element<'a, M>> = match rename {
        Some(state) => Some(
            text_input(tr("Pane name"), &state.value)
                .id(state.id.clone())
                .on_input(move |value| on_rename(RenameMsg::Input(value)))
                .size(size)
                .padding([theme::dim::scaled(1.0), theme::dim::pill_padding_x()])
                .width(Length::Fixed(theme::dim::pane_name_input_width()))
                .style(rename_style)
                .into(),
        ),
        None => name.map(|name| -> Element<'a, M> {
            if with_pills {
                container(text(name).size(size).color(theme::tokens().text_tertiary))
                    .padding([0.0, theme::dim::space_xs()])
                    .into()
            } else {
                let kind = if focused {
                    theme::PillKind::Verdigris
                } else {
                    theme::PillKind::Neutral
                };
                container(
                    text(name)
                        .size(theme::dim::font_caption())
                        .font(crate::fonts::UI_SEMIBOLD),
                )
                .padding(theme::pill_padding())
                .style(theme::pill_style(kind))
                .into()
            }
        }),
    };
    // The name is the handle for moving the pane.
    let name_element = match (name_element, drag, rename.is_some()) {
        (Some(element), Some(message), false) => Some(
            mouse_area(element)
                .on_press(message)
                .interaction(iced::mouse::Interaction::Grab)
                .into(),
        ),
        (element, _, _) => element,
    };
    let mut items: Vec<Element<'a, M>> = Vec::new();
    items.extend(broadcast);
    if live {
        items.push(crate::guard::live_tag());
    }
    if let Some(stop) = recording {
        items.push(recording_pill(stop));
    }
    if let Some(restore) = maximised {
        items.push(maximised_pill(restore));
    }
    items.extend(name_element);
    if let Some((label, kind)) = user_host {
        let pill = container(
            text(label)
                .size(theme::dim::font_caption())
                .font(crate::fonts::UI_SEMIBOLD),
        )
        .padding(theme::pill_padding())
        .style(theme::pill_style(kind));
        items.push(match copy_host {
            Some(copy) => crate::tip::tip(
                mouse_area(pill)
                    .on_press(copy)
                    .interaction(iced::mouse::Interaction::Pointer),
                tr("Click to copy the host name"),
                crate::tip::Position::Bottom,
            ),
            None => pill.into(),
        });
    }
    if let Some(note) = note {
        let (shown, cut) = crate::hosts::lists::shown_note(note, NOTE_CHARS);
        let label = text(shown)
            .size(theme::dim::font_caption())
            .color(theme::tokens().text_tertiary)
            .wrapping(text::Wrapping::None);
        items.push(if cut {
            crate::tip::tip(label, note.to_owned(), crate::tip::Position::Bottom)
        } else {
            label.into()
        });
    }
    container(
        row(items)
            .spacing(theme::dim::space_s())
            .align_y(iced::Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(theme::dim::pane_strip_row()))
    .align_y(iced::alignment::Vertical::Center)
    .into()
}

/// The "REC" pill (live tone, like the LIVE mark); a click stops the recording.
fn recording_pill<'a, M: Clone + 'a>(stop: M) -> Element<'a, M> {
    let pill = container(
        text("REC")
            .size(theme::dim::font_caption())
            .font(crate::fonts::UI_SEMIBOLD),
    )
    .padding(theme::pill_padding())
    .style(theme::pill_style(theme::PillKind::Live));
    mouse_area(pill)
        .on_press(stop)
        .interaction(iced::mouse::Interaction::Pointer)
        .into()
}

/// The "maximised" pill; a click on it brings the other panes back.
fn maximised_pill<'a, M: Clone + 'a>(restore: M) -> Element<'a, M> {
    let pill = container(
        text(tr("maximised"))
            .size(theme::dim::font_caption())
            .font(crate::fonts::UI_SEMIBOLD),
    )
    .padding(theme::pill_padding())
    .style(theme::pill_style(theme::PillKind::Verdigris));
    mouse_area(pill)
        .on_press(restore)
        .interaction(iced::mouse::Interaction::Pointer)
        .into()
}

fn rename_style(_theme: &iced::Theme, status: text_input::Status) -> text_input::Style {
    let t = theme::tokens();
    let focused = matches!(status, text_input::Status::Focused { .. });
    text_input::Style {
        background: iced::Background::Color(t.fill_faint),
        border: iced::Border {
            color: if focused { t.verdigris_border } else { t.line },
            width: theme::dim::border_width(),
            radius: theme::dim::radius_pill().into(),
        },
        icon: t.text_tertiary,
        placeholder: t.text_weak,
        value: t.text,
        selection: t.verdigris_soft_strong,
    }
}

/// Space the header row takes from the terminal: the row and the gap below it.
pub fn strip_height() -> f32 {
    theme::dim::pane_strip_row() + theme::dim::pane_strip_gap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned_trimmed_and_limited() {
        assert_eq!(sanitize_name("  build \n"), Some("build".to_owned()));
        assert_eq!(
            sanitize_name("a\x1b[31mb\tc\u{7}"),
            Some("a[31mbc".to_owned())
        );
        assert_eq!(sanitize_name("   \n\t "), None);
        assert_eq!(sanitize_name(""), None);
        let long = format!("{}  tail", "x".repeat(MAX_NAME_CHARS - 1));
        let cut = sanitize_name(&long).unwrap();
        assert_eq!(cut, "x".repeat(MAX_NAME_CHARS - 1));
        assert_eq!(
            sanitize_name(&"y".repeat(500)).unwrap().chars().count(),
            MAX_NAME_CHARS
        );
    }

    #[test]
    fn the_strip_builds_with_and_without_a_clickable_label() {
        let _ = crate::view::measure_cell(14.0);
        let rename = RenameState::new(Some("web"));
        for copy_host in [None, Some(7_u8)] {
            for (live, renaming) in [(false, false), (true, false), (false, true), (true, true)] {
                let _ = strip(
                    Strip {
                        name: Some("web"),
                        rename: renaming.then_some(&rename),
                        live,
                        focused: true,
                        broadcast: None,
                        recording: live.then_some(1),
                        maximised: None,
                        drag: Some(2),
                        user_host: Some(("admin@web-01".to_owned(), theme::PillKind::Verdigris)),
                        copy_host,
                        note: Some("rack 4"),
                    },
                    |_| 0,
                );
            }
        }
    }
}
