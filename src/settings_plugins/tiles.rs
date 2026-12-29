// SPDX-License-Identifier: GPL-3.0-or-later
//! The installed plugins as tiles, two to a row: a monogram, the name, version and author, where
//! it came from, its signature and state, the rights it has, its switch, and [Settings…]
//! [Remove]. "Remove" asks on the tile, with a tick each for its settings and its saved tokens.
//!
//! The heads of the tiles are one keyboard group: Up and Down walk the tiles in reading order,
//! Enter opens the page of a plugin; Tab reaches every control of a tile. A plugin the system
//! policy does not allow is greyed out: its switch is locked and it has no page, but it can be
//! removed.

use crate::present_view::text;
use iced::widget::{button, column, container, row, space};
use iced::{Alignment, Background, Border, Element, Length};

use super::{
    action_button, allowed_rights, msg, powerful_pill, state_hints, state_pill, Msg, Row, Source,
    State,
};
use crate::focus::{self, Spec};
use crate::fonts;
use crate::i18n::{fill, tr};
use crate::overlay;
use crate::settings_pages::{error_hint, locked_switch, muted, section, switch_with, tick};
use crate::settings_ui::Message;
use crate::theme::{self, dim, ButtonKind, PillKind};

/// Tiles per row.
pub(super) const COLUMNS: usize = 2;

/// The section "Installed plugins": the tiles, then problems reading the plugins folder.
pub(super) fn tiles_section(state: &State) -> Element<'_, Message> {
    let mut rows: Vec<Element<'_, Message>> = Vec::new();
    if state.data.rows.is_empty() {
        rows.push(muted(
            tr("No plugins installed. Examples and how to build your own: examples/plugins in Patina's source.")
                .to_owned(),
        ));
    }
    let group = focus::new_group();
    for chunk in state.data.rows.chunks(COLUMNS) {
        let mut line = row![].spacing(dim::space_l());
        for plugin in chunk {
            line = line.push(tile(state, plugin, group));
        }
        // The last row keeps the width of a tile, so the tiles line up.
        for _ in chunk.len()..COLUMNS {
            line = line.push(space::horizontal().width(Length::Fill));
        }
        rows.push(line.into());
    }
    for problem in &state.data.problems {
        rows.push(error_hint(problem.clone()));
    }
    section(
        Some(tr("Installed plugins")),
        vec![column(rows).spacing(dim::space_l()).into()],
    )
}

/// The tile of one plugin.
fn tile<'a>(state: &'a State, plugin: &'a Row, group: u32) -> Element<'a, Message> {
    let t = theme::tokens();
    let blocked = plugin.blocked;
    let open = (!blocked).then(|| msg(Msg::OpenSettings(plugin.name.clone())));
    let (title_color, caption_color) = if blocked {
        (t.text_weak, t.text_weak)
    } else {
        (t.text, t.text_tertiary)
    };
    let names = column![
        text(plugin.title.clone())
            .size(dim::font_ui())
            .font(fonts::UI_SEMIBOLD)
            .color(title_color),
        text(fill(
            tr("{version} · {author}"),
            &[("version", &plugin.version), ("author", &plugin.author)],
        ))
        .size(dim::font_caption())
        .color(caption_color),
    ]
    .spacing(dim::space_xxs());
    let head = row![monogram(&plugin.title, &plugin.name, blocked), names]
        .spacing(dim::space_m())
        .align_y(Alignment::Center);
    let radius = dim::radius_button();
    let mut header = button(head)
        .width(Length::Fill)
        .padding([dim::space_xs(), dim::space_xs()])
        .style(overlay::row_style(false, radius));
    if let Some(open) = &open {
        header = header.on_press(open.clone());
    }
    let header = focus::control(header, Spec::list_row(group, open.clone()), radius);
    let name = plugin.name.clone();
    let enabled = if blocked {
        locked_switch(false)
    } else {
        switch_with(plugin.enabled, move |on| {
            msg(Msg::Enabled(name.clone(), on))
        })
    };
    let mut body: Vec<Element<'a, Message>> = vec![row![header, enabled]
        .spacing(dim::space_m())
        .align_y(Alignment::Center)
        .into()];
    body.push(pills(state, plugin));
    if let Some(rights) = right_pills(plugin) {
        body.push(rights);
    }
    body.extend(state_hints(plugin));
    if state.asks_remove(&plugin.name) {
        body.push(remove_question(state, plugin));
    } else {
        body.push(
            row![
                action_button(
                    tr("Settings…"),
                    (!blocked).then(|| Msg::OpenSettings(plugin.name.clone())),
                    ButtonKind::Secondary,
                ),
                update_button(state, plugin),
                space::horizontal(),
                action_button(
                    tr("Remove"),
                    Some(Msg::Remove(plugin.name.clone())),
                    ButtonKind::Secondary,
                ),
            ]
            .spacing(dim::space_m())
            .align_y(Alignment::Center)
            .into(),
        );
    }
    container(column(body).spacing(dim::space_m()))
        .padding(dim::space_l())
        .width(Length::Fill)
        .style(move |_| {
            let t = theme::tokens();
            container::Style {
                background: Some(Background::Color(if blocked {
                    t.fill_faint
                } else {
                    t.inset
                })),
                text_color: blocked.then_some(t.text_tertiary),
                border: Border {
                    color: t.line_subtle,
                    width: dim::border_width(),
                    radius: dim::radius_card().into(),
                },
                ..container::Style::default()
            }
        })
        .into()
}

/// "Update to …" when the repository the plugin came from has a newer version (off while a
/// review is being prepared or the policy blocks it); nothing otherwise.
fn update_button<'a>(state: &'a State, plugin: &'a Row) -> Element<'a, Message> {
    let (Some(version), Source::Repo { id, .. }) = (&plugin.update, &plugin.source) else {
        return space::horizontal().width(Length::Shrink).into();
    };
    let press = (!plugin.blocked && !state.data.inspecting).then(|| Msg::InstallFromRepo {
        repo: id.clone(),
        name: plugin.name.clone(),
    });
    action_button(
        &fill(tr("Update to {version}"), &[("version", version)]),
        press,
        ButtonKind::Primary,
    )
}

/// Source, signature and state of a plugin.
fn pills<'a>(state: &State, plugin: &Row) -> Element<'a, Message> {
    let signature = if plugin.key.is_some() {
        overlay::pill(tr("Signed"), PillKind::Verdigris)
    } else {
        overlay::pill(tr("Unsigned"), PillKind::Copper)
    };
    let run_state = if plugin.blocked {
        overlay::pill(tr("Not allowed by the system policy"), PillKind::Live)
    } else {
        state_pill(plugin)
    };
    let mut pills = row![
        overlay::pill(&plugin.source.label(), PillKind::Neutral),
        signature,
        run_state
    ]
    .spacing(dim::space_s());
    if let Some(trusted) = super::trust::tile_pill(state, plugin) {
        pills = pills.push(trusted);
    }
    pills.wrap().into()
}

/// The rights a plugin has (as far as the system policy allows them), in the order of its
/// manifest, and "Powerful plugin" when they add up to that. `None` if it has none.
fn right_pills<'a>(plugin: &Row) -> Option<Element<'a, Message>> {
    let allowed = allowed_rights(&plugin.granted);
    let mut pills: Vec<Element<'a, Message>> = plugin
        .requested
        .iter()
        .filter(|right| allowed.contains(right))
        .map(|right| overlay::pill(right.short_label(), PillKind::Neutral))
        .collect();
    if plugin.powerful() {
        pills.push(powerful_pill());
    }
    (!pills.is_empty()).then(|| row(pills).spacing(dim::space_s()).wrap().into())
}

/// "Remove “…”?" on a tile, with a tick for its settings and one for its tokens (each only if
/// it has some, both ticked at first), then [Cancel] [Remove].
fn remove_question<'a>(state: &'a State, plugin: &'a Row) -> Element<'a, Message> {
    let mut rows: Vec<Element<'a, Message>> =
        vec![
            text(fill(tr("Remove “{name}”?"), &[("name", &plugin.title)]))
                .size(dim::font_ui())
                .font(fonts::UI_SEMIBOLD)
                .into(),
        ];
    if plugin.has_values() {
        rows.push(tick(
            tr("Also delete its settings"),
            state.remove_settings,
            |on| msg(Msg::RemoveSettings(on)),
        ));
    }
    if plugin.has_tokens() {
        rows.push(tick(
            tr("Also delete its saved tokens"),
            state.remove_secrets,
            |on| msg(Msg::RemoveSecrets(on)),
        ));
    }
    rows.push(muted(
        tr("Removing keeps its signing key remembered.").to_owned(),
    ));
    rows.push(
        row![
            space::horizontal(),
            action_button(tr("Cancel"), Some(Msg::RemoveCancel), ButtonKind::Secondary),
            action_button(tr("Remove"), Some(Msg::RemoveConfirm), ButtonKind::Danger),
        ]
        .spacing(dim::space_m())
        .align_y(Alignment::Center)
        .into(),
    );
    column(rows).spacing(dim::space_s()).into()
}

/// The icon of a plugin: the first letter of its title on a colour picked by its name (no image
/// of the plugin is ever shown).
pub(super) fn monogram<'a>(title: &str, name: &str, blocked: bool) -> Element<'a, Message> {
    let letter = monogram_letter(title, name);
    let kind = if blocked {
        PillKind::Neutral
    } else {
        monogram_kind(name)
    };
    let (background, color) = theme::pill_colors(kind);
    let size = dim::scaled(32.0);
    container(
        text(letter)
            .size(dim::font_ui())
            .font(fonts::UI_SEMIBOLD)
            .color(color),
    )
    .center_x(Length::Fixed(size))
    .center_y(Length::Fixed(size))
    .style(move |_| container::Style {
        background: Some(Background::Color(background)),
        border: Border {
            radius: dim::radius_button().into(),
            ..Border::default()
        },
        ..container::Style::default()
    })
    .into()
}

/// The letter of the monogram: the first letter or digit of the title, else of the name.
fn monogram_letter(title: &str, name: &str) -> String {
    title
        .chars()
        .chain(name.chars())
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default()
}

/// The colour of the monogram: one of the theme's accents, the same for a name every time.
fn monogram_kind(name: &str) -> PillKind {
    const KINDS: [PillKind; 4] = [
        PillKind::Verdigris,
        PillKind::Copper,
        PillKind::Info,
        PillKind::Neutral,
    ];
    // FNV-1a: stable across runs and versions (the std hasher is not).
    let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    KINDS[hash as usize % KINDS.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_monogram_is_a_letter_of_the_title_on_a_colour_of_the_name() {
        assert_eq!(monogram_letter("alarm feed", "alarm-feed"), "A");
        assert_eq!(monogram_letter("„Über“", "x"), "Ü");
        assert_eq!(monogram_letter("–", "9lives"), "9");
        assert_eq!(monogram_letter("", ""), "");
        // The same name always gets the same colour; the names spread over the colours.
        assert_eq!(monogram_kind("alarm-feed"), monogram_kind("alarm-feed"));
        let kinds: std::collections::BTreeSet<_> = ["a", "b", "c", "d", "e", "f", "g", "h"]
            .iter()
            .map(|name| format!("{:?}", monogram_kind(name)))
            .collect();
        assert!(kinds.len() > 1, "{kinds:?}");
    }
}
