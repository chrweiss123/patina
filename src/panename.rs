// SPDX-License-Identifier: GPL-3.0-or-later
//! Pane names: sanitising, the inline rename state and the header row (pills
//! and name) above the terminal canvas of a pane.

use crate::present_view::{text, text_input};
use iced::widget::{container, mouse_area, row};
use iced::{Element, Length};

use crate::i18n::tr;
use crate::theme;

/// Longest pane name in characters.
pub const MAX_NAME_CHARS: usize = 64;

/// Makes a name entered by the user harmless: control characters (including
/// newlines) and those that reorder or hide text are removed, surrounding whitespace is
/// trimmed and the length is limited. An empty result means "no name".
pub fn sanitize_name(raw: &str) -> Option<String> {
    let cleaned: String = crate::cleantext::strip_hidden(raw).collect();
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
    /// Started with a shared ssh connection and running: the "shared connection" pill (see
    /// `sshmux.rs`). It never adds a header row of its own: host panes have one anyway.
    pub shared: bool,
    /// Connected (or about to connect) over telnet: the "Telnet – unencrypted" pill. Like
    /// `shared`, it never adds a header row of its own: host panes have one anyway.
    pub unencrypted: bool,
    /// The Git info of the pane's folder (see `git_app.rs`), shown after the `user@host`.
    pub git: Option<Element<'a, M>>,
    /// The pane's VPN pill ("VPN: office", see `vpn_app.rs`), shown first.
    pub vpn: Option<Element<'a, M>>,
    /// The badges plugins name for the pane's host (API 4, `plugin_extend_app.rs`), shown
    /// after the Git info.
    pub badges: Option<Element<'a, M>>,
    /// Which of the movable items follow the name, and in which order (customise mode).
    pub order: Vec<HeaderItem>,
    /// The items plugins put in the pane header: they stand in this row, after the others.
    pub extra: Option<Element<'a, M>>,
}

/// The items of the header row the user can place (the pills about the pane's state and its name
/// stay).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderItem {
    UserHost,
    Git,
    Badges,
    Note,
}

thread_local! {
    /// The movable items the user took out of the header (a bit each, see [`HeaderItem::bit`]).
    /// Per thread: the window's update and view run on one, and tests do not meet.
    static HIDDEN: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

impl HeaderItem {
    const ALL: [HeaderItem; 4] = [
        HeaderItem::UserHost,
        HeaderItem::Git,
        HeaderItem::Badges,
        HeaderItem::Note,
    ];

    fn bit(self) -> u8 {
        1 << self as u8
    }

    /// Tells which items are in the header now (the rest is hidden, and asks no room).
    /// Returns the mask before, for [`restore_hidden`].
    pub fn set_placed(order: &[HeaderItem]) -> u8 {
        let hidden = HeaderItem::ALL
            .iter()
            .filter(|item| !order.contains(item))
            .fold(0, |mask, item| mask | item.bit());
        HIDDEN.with(|cell| cell.replace(hidden))
    }

    /// Whether the user left the item in the header.
    pub fn is_placed(self) -> bool {
        HIDDEN.with(|cell| cell.get()) & self.bit() == 0
    }
}

/// Puts back a mask [`HeaderItem::set_placed`] returned.
pub fn restore_hidden(mask: u8) {
    HIDDEN.with(|cell| cell.set(mask));
}

/// The current mask.
pub fn hidden_mask() -> u8 {
    HIDDEN.with(std::cell::Cell::get)
}

impl HeaderItem {
    /// The order the row always had.
    #[cfg(test)]
    pub const DEFAULT: [HeaderItem; 4] = [
        HeaderItem::UserHost,
        HeaderItem::Git,
        HeaderItem::Badges,
        HeaderItem::Note,
    ];
}

/// Longest note shown in the header row; a longer one ends in "…" and shows whole as its tooltip.
pub const NOTE_CHARS: usize = 40;

/// The header row above the terminal: pills first (broadcast, live, recording, maximised), then the
/// name, then the prompt's `user@host`, then the folder's Git info, then the host's note. Without pills the name itself is a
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
        shared,
        unencrypted,
        git,
        vpn,
        badges,
        order,
        extra,
    } = strip;
    // A host label the user took out of the bar is not drawn, and does not make pills either.
    let user_host = user_host.filter(|_| order.contains(&HeaderItem::UserHost));
    let with_pills = vpn.is_some()
        || live
        || broadcast.is_some()
        || recording.is_some()
        || maximised.is_some()
        || user_host.is_some()
        || shared
        || unencrypted;
    let size = theme::dim::font_small();
    let name_element: Option<Element<'a, M>> = match rename {
        Some(state) => Some(
            text_input(tr("Pane name"), &state.value)
                .id(state.id.clone())
                .on_input(move |value| on_rename(RenameMsg::Input(value)))
                .size(size)
                .padding([theme::dim::scaled(1.0), theme::dim::pill_padding_x()])
                .width(Length::Fixed(theme::dim::pane_name_input_width()))
                .style(crate::overlay::rename_input_style(theme::dim::radius_pill()))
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
    items.extend(vpn);
    items.extend(broadcast);
    if live {
        items.push(crate::guard::live_tag());
    }
    if let Some(stop) = recording {
        items.push(clickable_pill("REC", theme::PillKind::Live, stop));
    }
    if shared {
        items.push(crate::tip::tip(
            crate::overlay::pill(tr("shared connection"), theme::PillKind::Neutral),
            tr("Further panes to this host use this ssh connection without logging in again. “Disconnect shared connection” ends it for all of them."),
            crate::tip::Position::Bottom,
        ));
    }
    if unencrypted {
        items.push(crate::tip::tip(
            crate::overlay::pill(tr("Telnet – unencrypted"), theme::PillKind::Live),
            tr("Telnet sends everything in the clear, passwords included: anyone on the network path can read and change it. Use it only where nothing better is available."),
            crate::tip::Position::Bottom,
        ));
    }
    if let Some(restore) = maximised {
        items.push(clickable_pill(
            tr("maximised"),
            theme::PillKind::Verdigris,
            restore,
        ));
    }
    items.extend(name_element);
    let mut movable: Vec<(HeaderItem, Element<'a, M>)> = Vec::new();
    if let Some((label, kind)) = user_host {
        let pill = container(
            text(label)
                .size(theme::dim::font_caption())
                .font(crate::fonts::UI_SEMIBOLD),
        )
        .padding(theme::pill_padding())
        .style(theme::pill_style(kind));
        movable.push((
            HeaderItem::UserHost,
            match copy_host {
                Some(copy) => crate::tip::tip(
                    mouse_area(pill)
                        .on_press(copy)
                        .interaction(iced::mouse::Interaction::Pointer),
                    tr("Click to copy the host name"),
                    crate::tip::Position::Bottom,
                ),
                None => pill.into(),
            },
        ));
    }
    movable.extend(git.map(|e| (HeaderItem::Git, e)));
    movable.extend(badges.map(|e| (HeaderItem::Badges, e)));
    if let Some(note) = note {
        let (shown, cut) = crate::hosts::lists::shown_note(note, NOTE_CHARS);
        let label = text(shown)
            .size(theme::dim::font_caption())
            .color(theme::tokens().text_tertiary)
            .wrapping(text::Wrapping::None);
        movable.push((
            HeaderItem::Note,
            if cut {
                crate::tip::tip(label, note.to_owned(), crate::tip::Position::Bottom)
            } else {
                label.into()
            },
        ));
    }
    for kind in &order {
        if let Some(at) = movable.iter().position(|(k, _)| k == kind) {
            items.push(movable.remove(at).1);
        }
    }
    items.extend(extra);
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

/// A pill that does something when clicked: "REC" (live tone, like the LIVE mark) stops the
/// recording, "maximised" brings the other panes back.
fn clickable_pill<'a, M: Clone + 'a>(
    label: &str,
    kind: theme::PillKind,
    message: M,
) -> Element<'a, M> {
    mouse_area(crate::overlay::pill(label, kind))
        .on_press(message)
        .interaction(iced::mouse::Interaction::Pointer)
        .into()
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
                        shared: live,
                        unencrypted: renaming,
                        git: live
                            .then(|| crate::git_app::header(&crate::git_info::GitInfo::default())),
                        vpn: None,
                        badges: renaming
                            .then(|| crate::overlay::pill("2 alarms", theme::PillKind::Copper)),
                        order: HeaderItem::DEFAULT.to_vec(),
                        extra: None,
                    },
                    |_| 0,
                );
            }
        }
    }
}
