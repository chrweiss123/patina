// SPDX-License-Identifier: GPL-3.0-or-later
//! The head and the foot of the page of one plugin.
//!
//! The head: "Back", the plugin's monogram, its name and "version · author", its buttons on the
//! right ("Open sidebar" when it has sidebars, "Switch off" or "Switch on"), and below a row of
//! badges: where it stands, the servers it may reach and the rights that show things (sidebars,
//! notifications, the header element, header bar entries). Every text goes through
//! `present_view`, so presentation mode masks the servers like any other text.
//!
//! The foot (API 5): on the left the line the plugin set (`settings_footer`, with its colour
//! dot), on the right Patina's own part when the settings have values to reset.

use crate::present_view::text;
use iced::widget::{column, container, row, space};
use iced::{Alignment, Background, Border, Element, Length};

use super::{action_button, allowed_rights, state_pill, Msg, Row, RowState};
use crate::fonts;
use crate::i18n::{fill, tr};
use crate::overlay;
use crate::plugin::Right;
use crate::settings_ui::Message;
use crate::theme::{self, dim, ButtonKind, PillKind};

/// Servers named in the head, at most (the rest as "+N").
const MAX_HOST_BADGES: usize = 3;

/// The rights whose badge the head shows: the ones that put something on the screen.
const SHOWN_RIGHTS: [Right; 4] = [Right::Panel, Right::Notify, Right::Status, Right::StatusBar];

/// The head of the page of plugin `row`.
pub(super) fn head(row: &Row) -> Element<'_, Message> {
    let t = theme::tokens();
    let names = column![
        text(row.title.clone())
            .size(dim::font_heading())
            .font(fonts::UI_SEMIBOLD),
        text(fill(
            tr("{version} · {author}"),
            &[("version", &row.version), ("author", &row.author)],
        ))
        .size(dim::font_caption())
        .color(t.text_tertiary),
    ]
    .spacing(dim::space_xxs());
    let mut line = row![
        action_button(tr("Back"), Some(Msg::CloseSettings), ButtonKind::Secondary),
        super::tiles::monogram(&row.title, &row.name, row.blocked),
        names,
        space::horizontal(),
    ]
    .spacing(dim::space_l())
    .align_y(Alignment::Center);
    if let Some((id, _)) = row.panels.first() {
        let open = sidebar_open(row).then(|| Msg::OpenPanel(row.name.clone(), id.clone()));
        line = line.push(action_button(
            tr("Open sidebar"),
            open,
            ButtonKind::Secondary,
        ));
    }
    let (label, kind) = if row.enabled {
        (tr("Switch off"), ButtonKind::Secondary)
    } else {
        (tr("Switch on"), ButtonKind::Primary)
    };
    let toggle = (!row.blocked).then(|| Msg::Enabled(row.name.clone(), !row.enabled));
    line = line.push(action_button(label, toggle, kind));
    column![line, badges(row)]
        .spacing(dim::space_m())
        .width(Length::Fill)
        .into()
}

/// "Open sidebar" works: the plugin runs and may show sidebars.
fn sidebar_open(row: &Row) -> bool {
    row.state == RowState::Running
        && !row.blocked
        && row.requested.contains(&Right::Panel)
        && allowed_rights(&row.granted).contains(&Right::Panel)
}

/// The badge texts of the servers a plugin may reach: the approved ones in the manifest's
/// order, at most [`MAX_HOST_BADGES`], then "+N".
pub(super) fn host_badges(row: &Row) -> Vec<String> {
    let rights = allowed_rights(&row.granted);
    if !rights.contains(&Right::Network) {
        return Vec::new();
    }
    let approved: Vec<&String> = row
        .hosts
        .iter()
        .filter(|host| row.approved.contains(*host))
        .collect();
    let mut shown: Vec<String> = approved
        .iter()
        .take(MAX_HOST_BADGES)
        .map(|host| fill(tr("network: {host}"), &[("host", host)]))
        .collect();
    if approved.len() > MAX_HOST_BADGES {
        shown.push(format!("+{}", approved.len() - MAX_HOST_BADGES));
    }
    shown
}

/// The rights of [`SHOWN_RIGHTS`] the plugin has (as far as the system policy allows them).
pub(super) fn shown_rights(row: &Row) -> Vec<Right> {
    let rights = allowed_rights(&row.granted);
    SHOWN_RIGHTS
        .into_iter()
        .filter(|right| row.requested.contains(right) && rights.contains(right))
        .collect()
}

/// The row of badges below the head.
fn badges<'a>(row: &Row) -> Element<'a, Message> {
    let mut pills: Vec<Element<'a, Message>> = vec![state_pill(row)];
    if row.blocked {
        pills.push(overlay::pill(
            tr("Not allowed by the system policy"),
            PillKind::Live,
        ));
    }
    pills.extend(
        host_badges(row)
            .iter()
            .map(|host| overlay::pill(host, PillKind::Info)),
    );
    pills.extend(
        shown_rights(row)
            .into_iter()
            .map(|right| overlay::pill(right.short_label(), PillKind::Neutral)),
    );
    iced::widget::Row::with_children(pills)
        .spacing(dim::space_s())
        .wrap()
        .into()
}

/// A dot in `color`, before a text.
pub(super) fn dot<'a, M: 'a>(color: iced::Color) -> Element<'a, M> {
    let size = dim::scaled(8.0);
    container(space::horizontal())
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .style(move |_| container::Style {
            background: Some(Background::Color(color)),
            border: Border {
                radius: (size / 2.0).into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

/// The foot of the page: the plugin's line on the left (API 5), and on the right `reset` when
/// the settings have values to reset ("changed values are marked · reset all"). `None` when
/// there is neither.
pub(super) fn foot<'a>(row: &'a Row, reset: Option<Message>) -> Option<Element<'a, Message>> {
    if row.footer.is_none() && reset.is_none() {
        return None;
    }
    let t = theme::tokens();
    let mut line = row![].spacing(dim::space_s()).align_y(Alignment::Center);
    if let Some((footer, color)) = &row.footer {
        if let Some(color) = dot_color(*color) {
            line = line.push(dot(color));
        }
        // One line; a long one is cut where the page ends.
        line = line.push(
            container(
                text(footer.clone())
                    .size(dim::font_caption())
                    .color(t.text_secondary)
                    .wrapping(iced::widget::text::Wrapping::None),
            )
            .clip(true)
            .width(Length::Fill),
        );
    } else {
        line = line.push(space::horizontal());
    }
    if let Some(reset) = reset {
        line = line.push(
            text(tr("Changed values are marked"))
                .size(dim::font_caption())
                .color(t.text_tertiary),
        );
        line = line.push(text("·").size(dim::font_caption()).color(t.text_tertiary));
        line = line.push(crate::settings_pages::button_of(
            tr("Reset all"),
            ButtonKind::Ghost,
            Some(reset),
        ));
    }
    Some(
        container(line)
            .padding([dim::space_s(), dim::space_m()])
            .width(Length::Fill)
            .style(|_| container::Style {
                background: Some(Background::Color(theme::tokens().inset)),
                border: Border {
                    radius: dim::radius_button().into(),
                    ..Border::default()
                },
                ..container::Style::default()
            })
            .into(),
    )
}

/// The theme colour of a plugin colour's dot (`None` for `default`: no dot).
pub(super) fn dot_color(color: crate::plugin::ui::Color) -> Option<iced::Color> {
    match color {
        crate::plugin::ui::Color::Default => None,
        color => Some(crate::plugin_display::color_text(color)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn row_with(rights: &[Right], hosts: &[&str], approved: &[&str]) -> Row {
        let mut row = super::super::tests::row("alarms");
        row.requested = rights.to_vec();
        row.granted = rights.iter().copied().collect();
        row.hosts = hosts.iter().map(|h| (*h).to_owned()).collect();
        row.approved = approved
            .iter()
            .map(|h| (*h).to_owned())
            .collect::<BTreeSet<_>>();
        row
    }

    #[test]
    fn the_head_names_approved_servers_and_the_rights_that_show_things() {
        let hosts = [
            "a.example.com",
            "b.example.com",
            "c.example.com",
            "d.example.com",
            "e.example.com",
        ];
        let row = row_with(
            &[
                Right::Network,
                Right::Panel,
                Right::Palette,
                Right::StatusBar,
            ],
            &hosts,
            &[
                "b.example.com",
                "a.example.com",
                "c.example.com",
                "e.example.com",
            ],
        );
        assert_eq!(
            host_badges(&row),
            [
                "network: a.example.com",
                "network: b.example.com",
                "network: c.example.com",
                "+1"
            ]
        );
        assert_eq!(shown_rights(&row), [Right::Panel, Right::StatusBar]);
        // Without the right no server is named, even an approved one.
        let quiet = row_with(&[Right::Panel], &hosts, &["a.example.com"]);
        assert!(host_badges(&quiet).is_empty());
    }

    #[test]
    fn open_sidebar_needs_a_running_plugin_with_the_right() {
        let mut row = row_with(&[Right::Panel], &[], &[]);
        row.panels = vec![("alarms".into(), "Alarms".into())];
        assert!(sidebar_open(&row));
        row.state = RowState::Off;
        assert!(!sidebar_open(&row));
        row.state = RowState::Running;
        row.granted.clear();
        assert!(!sidebar_open(&row));
    }
}
