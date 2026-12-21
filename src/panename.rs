// SPDX-License-Identifier: GPL-3.0-or-later
//! Pane names: sanitising, the inline rename state and the label strip above
//! the terminal canvas of a pane.

use iced::widget::{column, container, row, text, text_input};
use iced::{Element, Length};

use crate::colors::{self, to_iced};
use crate::i18n::tr;

/// Longest pane name in characters.
pub const MAX_NAME_CHARS: usize = 64;
/// Height of the label strip in pixels (one line of small text).
pub const STRIP_HEIGHT: f32 = 20.0;
const TEXT_SIZE: f32 = 12.0;

/// Makes a name entered by the user harmless: control characters (including
/// newlines) are removed, surrounding whitespace is trimmed and the length is
/// limited. An empty result means "no name".
pub fn sanitize_name(raw: &str) -> Option<String> {
    let cleaned: String = raw.chars().filter(|c| !c.is_control()).collect();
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
        Self { id: iced::widget::Id::unique(), value: current.unwrap_or_default().to_owned() }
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

/// Height of the live mark along the top of the strip.
const LIVE_LINE: f32 = 2.0;

/// The strip above the terminal: the input field while renaming, otherwise the
/// name. A live pane's strip starts with a "LIVE" tag under a thin red line;
/// the strip keeps its height either way.
pub fn strip<'a>(name: Option<&'a str>, rename: Option<&'a RenameState>, live: bool) -> Element<'a, RenameMsg> {
    let content: Element<'a, RenameMsg> = match rename {
        Some(state) => text_input(tr("Pane name"), &state.value)
            .id(state.id.clone())
            .on_input(RenameMsg::Input)
            .size(TEXT_SIZE)
            .padding([1, 4])
            .width(Length::Fill)
            .into(),
        None => text(name.unwrap_or_default())
            .size(TEXT_SIZE)
            .color(to_iced(colors::palette().text_muted))
            .into(),
    };
    let content: Element<'a, RenameMsg> = if live {
        row![crate::guard::live_tag(), content].spacing(6).align_y(iced::Alignment::Center).into()
    } else {
        content
    };
    let inner = container(content).padding([0, 4]).width(Length::Fill).height(Length::Fill).align_y(iced::alignment::Vertical::Center);
    let body: Element<'a, RenameMsg> = if live { column![crate::guard::live_line(LIVE_LINE), inner].into() } else { inner.into() };
    container(body)
        .width(Length::Fill)
        .height(Length::Fixed(STRIP_HEIGHT))
        .style(|_theme| container::Style {
            background: Some(iced::Background::Color(to_iced(colors::palette().surface))),
            ..container::Style::default()
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned_trimmed_and_limited() {
        assert_eq!(sanitize_name("  build \n"), Some("build".to_owned()));
        assert_eq!(sanitize_name("a\x1b[31mb\tc\u{7}"), Some("a[31mbc".to_owned()));
        assert_eq!(sanitize_name("   \n\t "), None);
        assert_eq!(sanitize_name(""), None);
        let long = format!("{}  tail", "x".repeat(MAX_NAME_CHARS - 1));
        let cut = sanitize_name(&long).unwrap();
        assert_eq!(cut, "x".repeat(MAX_NAME_CHARS - 1));
        assert_eq!(sanitize_name(&"y".repeat(500)).unwrap().chars().count(), MAX_NAME_CHARS);
    }
}
