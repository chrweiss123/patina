// SPDX-License-Identifier: GPL-3.0-or-later
//! What a generated page adds to its items: notes that depend on the machine or on the policy,
//! rows that are no setting, and the parts of a page the owner draws itself (the Updates and
//! "Report a problem" cards, the colour scheme cards, the font list, the input editor and the
//! evidence log).

use super::page::View;
use crate::i18n::tr;
use crate::settings_pages as pages;
use crate::settings_ui::{Category, Message};
use iced::Element;
use patina_settings::{Item, Value};

/// Items a hook draws itself: the page leaves them out.
pub fn drawn_elsewhere(key: &str) -> bool {
    matches!(
        key,
        "appearance.scheme"
            | "appearance.accent"
            | "appearance.font_size"
            | "appearance.ligatures"
            // In the Updates card (`update_card.rs`).
            | "general.check_updates"
    ) || key.starts_with("editor.")
        || key.starts_with("recording.")
}

/// The groups the owner draws as a whole (see [`group_view`]).
pub fn group_drawn(category: Category, group: &str) -> bool {
    matches!(
        (category, group),
        (
            Category::Terminal,
            "Input editor" | "Evidence log" | "Redaction"
        )
    )
}

/// The groups the owner draws as a whole.
pub fn group_view<'a>(
    category: Category,
    group: &str,
    v: &View<'a>,
) -> Option<Element<'a, Message>> {
    match (category, group) {
        (Category::Terminal, "Input editor") => Some(crate::settings_editor::section(
            v.editor, v.settings, v.keymap,
        )),
        (Category::Terminal, "Evidence log") => Some(pages::section(
            Some(tr("Evidence log")),
            crate::settings_hosts::recording_rows(v.hosts, v.settings),
        )),
        (Category::Terminal, "Redaction") => Some(pages::section(
            Some(tr("Redaction")),
            vec![crate::settings_hosts::redaction_patterns_rows(
                v.hosts, v.settings,
            )],
        )),
        (Category::SecretsLock, "Locking and notices") => {
            Some(crate::modules::secrets::vaultui::lock::page::group(v))
        }
        _ => None,
    }
}

/// Whether the owner draws parts of the "Advanced" block of the page.
pub fn has_advanced_views(category: Category) -> bool {
    category == Category::Terminal
}

/// The parts of the "Advanced" block the owner draws.
pub fn advanced_views<'a>(category: Category, v: &View<'a>) -> Vec<Element<'a, Message>> {
    match category {
        Category::Terminal => vec![pages::section(
            Some(tr("Evidence log")),
            crate::settings_hosts::recording_advanced_rows(v.hosts, v.settings),
        )],
        _ => Vec::new(),
    }
}

/// The sentence below the title of an item, where it depends on the machine or the policy.
pub fn note(key: &str, v: &View<'_>) -> Option<String> {
    let policy = crate::policy::current();
    match key {
        "general.check_updates" => {
            if policy.locked(crate::policy::Locked::CheckUpdates) {
                Some(tr("Set by the system policy: Patina does not check for updates.").to_owned())
            } else if v.env.no_update {
                Some(
                    tr("PATINA_NO_UPDATE is set: updates are not checked, whatever is chosen here.")
                        .to_owned(),
                )
            } else {
                (!policy.allows("updates.install", None)).then(|| {
                    tr("Set by the system policy: Patina shows new versions, your administrator installs them.").to_owned()
                })
            }
        }
        "general.animations" => Some(pages::animations_hint(v.env.no_animations)),
        "general.log_level" => Some(pages::log_level_hint(v.env.log_override)),
        "appearance.blur" => Some(
            if v.env.blur_offered {
                tr("Available on this desktop.")
            } else {
                tr("Not offered by this desktop (for example GNOME or X11); only KDE Plasma on Wayland offers it.")
            }
            .to_owned(),
        ),
        "dropdown.screen" if v.env.wayland => {
            Some(tr("On Wayland the desktop decides this.").to_owned())
        }
        "dropdown.always_on_top" if v.env.wayland => {
            Some(tr("On Wayland the desktop decides this.").to_owned())
        }
        _ => None,
    }
}

/// Rows after an item that are no setting.
pub fn after<'a>(key: &str, v: &View<'a>) -> Vec<Element<'a, Message>> {
    match key {
        "appearance.background_opacity" if pages::needs_restart(v.settings) => {
            vec![crate::overlay::hint(tr(
                "See-through windows and blur take effect after a restart of Patina.",
            ))]
        }
        "appearance.software_rendering" => pages::software_rendering_notes(v.settings),
        _ => Vec::new(),
    }
}

/// A row before an item (none yet).
pub fn before<'a>(_key: &str, _v: &View<'a>) -> Option<Element<'a, Message>> {
    None
}

/// A short text above the rows of a group.
pub fn group_intro(group: &str) -> Option<&'static str> {
    match group {
        "Dropdown window" => Some("patina --toggle shows and hides it; in GNOME add a custom keyboard shortcut for that command (Settings → Keyboard). On GNOME (Wayland) it opens as a normal window of this size where the desktop puts it; Super+Up or Alt+Space (Always on Top) help."),
        _ => None,
    }
}

/// What a page shows before its items.
pub fn head<'a>(category: Category, v: &View<'a>) -> Vec<Element<'a, Message>> {
    match category {
        Category::General => vec![crate::update_card::card(v)],
        Category::Appearance => appearance_head(v),
        _ => Vec::new(),
    }
}

/// What a page shows after its items.
pub fn tail<'a>(category: Category, v: &View<'a>) -> Vec<Element<'a, Message>> {
    match category {
        Category::General => vec![crate::report::card(v.help.report)],
        Category::System => vec![
            crate::settings_tools::tool_check(v.tools),
            crate::settings_about::card(),
        ],
        _ => Vec::new(),
    }
}

/// An item whose control the owner draws (`Kind::Custom`): none of the core has one.
pub fn custom_item<'a>(
    _view: &str,
    _v: &View<'a>,
    _item: &'a Item,
) -> Option<Element<'a, Message>> {
    None
}

/// The colour scheme cards and the font: the list of fonts and the size side by side.
fn appearance_head<'a>(v: &View<'a>) -> Vec<Element<'a, Message>> {
    use super::page::{control, item_row};
    use crate::theme::dim;
    use iced::widget::{column, row};
    use iced::Alignment;
    let schemes = column![
        pages::heading(tr("Color scheme")),
        pages::scheme_cards(v.settings)
    ]
    .spacing(dim::space_m());
    let accent = column![
        pages::heading(tr("Accent color")),
        crate::accent::view(
            &v.settings.appearance.accent,
            v.items.text.get("appearance.accent").map(String::as_str),
            crate::colors::scheme(),
            |text| Message::Item(super::items::Msg::Set(
                "appearance.accent",
                Value::Text(text)
            )),
            |text| Message::Item(super::items::Msg::Text("appearance.accent", text)),
        )
    ]
    .spacing(dim::space_m());
    let mut font = vec![];
    if let Some(item) = v.schema.item("appearance.font_size") {
        if let Some(size) = control(v, item, "appearance.font_size") {
            font.push(
                row![pages::font_picker(v.settings, v.fonts), size]
                    .spacing(dim::space_l())
                    .align_y(Alignment::Center)
                    .into(),
            );
            font.push(crate::overlay::hint(tr(
                "The same value as zoom (Ctrl+Plus / Ctrl+Minus).",
            )));
            if let Some(error) = v.items.errors.get("appearance.font_size") {
                font.push(pages::error_hint(error.clone()));
            }
        }
    }
    if let Some(item) = v.schema.item("appearance.ligatures") {
        font.extend(item_row(v, item, None));
    }
    vec![
        schemes.into(),
        accent.into(),
        column![
            pages::heading(tr("Font")),
            column(font).spacing(dim::space_s())
        ]
        .spacing(dim::space_m())
        .into(),
    ]
}
