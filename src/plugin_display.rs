// SPDX-License-Identifier: GPL-3.0-or-later
//! How Patina draws what plugins of API 3 show (the answers are read in `plugin/display.rs`, the
//! app's part is `plugin_display_app.rs`): a plugin's element in the header and its notices at
//! the bottom of the window. Everything is drawn in Patina's own style
//! with its own icons and colours; a plugin names a level, never a colour or an image.
//!
//! Every text goes through the widgets of `present_view`, so presentation mode masks what a
//! plugin shows like any other text.

use iced::mouse::Interaction;
use iced::widget::{button, column, container, mouse_area, row};
use iced::{Alignment, Element, Length};

use crate::icons::{self, Glyph};
use crate::overlay::{self, CardKind};
use crate::plugin::display::{Click, Level, Tone};
use crate::present_view::text;
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::tip;
use crate::toast::Toast;

/// Longest text of a header element in the header, in characters (the tooltip has all of it).
pub const ITEM_CHARS: usize = 48;

/// What the plugins' parts of the interface report.
#[derive(Clone, Debug)]
pub enum Msg {
    /// The button of the plugin notice that is shown.
    NoticeAction,
    /// A click on the header element of the plugin (its name).
    HeaderClick(String),
}

/// A plugin's element in the header, as every window keeps it (see
/// `App::sync_plugin_items`).
#[derive(Clone, Debug, PartialEq)]
pub struct HeaderItem {
    pub plugin: String,
    pub text: String,
    /// Longest text shown, in characters (cut after the masking).
    pub text_chars: usize,
    pub icon: Option<Glyph>,
    pub tone: Tone,
    /// The tooltip: the plugin's name, then on a line of its own the element's tooltip or its
    /// whole text (cut to `tip_chars` when shown, after the masking).
    pub tip: String,
    pub tip_chars: usize,
    pub clickable: bool,
    /// Numbers after the text, each in its colour (API 4).
    pub counters: Vec<(u32, crate::plugin::ui::Color)>,
    /// A colour of its own instead of the tone's (API 5 header bar entries).
    pub color: Option<crate::plugin::ui::Color>,
}

/// The theme's text colour for a plugin colour (sidebars, header counters).
pub fn color_text(color: crate::plugin::ui::Color) -> iced::Color {
    use crate::plugin::ui::Color;
    let t = theme::tokens();
    match color {
        Color::Default => t.text,
        Color::Dim => t.text_tertiary,
        _ => theme::hue_text(color_pill(color)),
    }
}

/// The theme's pill colours for a plugin colour (badges, tiles).
pub fn color_pill(color: crate::plugin::ui::Color) -> PillKind {
    use crate::plugin::ui::Color;
    match color {
        Color::Default | Color::Dim => PillKind::Neutral,
        Color::Accent => PillKind::Verdigris,
        Color::Success => PillKind::Success,
        Color::Warning => PillKind::Copper,
        Color::Danger => PillKind::Live,
        Color::Info => PillKind::Info,
        Color::Yellow => PillKind::Yellow,
        Color::Orange => PillKind::Orange,
        Color::Purple => PillKind::Purple,
    }
}

/// What a toast of a plugin notice has besides its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToastNotice {
    pub plugin: String,
    /// The plugin's title: a plugin cannot pass its notice off as Patina's.
    pub title: String,
    pub level: Level,
    pub action: Option<(String, Click)>,
}

/// The glyph of an icon name of [`crate::plugin::display::ICONS`].
pub fn glyph(name: &str) -> Option<Glyph> {
    Some(match name {
        "alert" => Glyph::Warning,
        "arrow-down" => Glyph::ArrowDown,
        "arrow-up" => Glyph::ArrowUp,
        "battery" => Glyph::Battery,
        "bell" => Glyph::Bell,
        "bolt" => Glyph::Bolt,
        "check" => Glyph::Check,
        "clock" => Glyph::Clock,
        "cpu" => Glyph::Cpu,
        "disk" => Glyph::Disk,
        "eye" => Glyph::Eye,
        "fan" => Glyph::Fan,
        "gauge" => Glyph::Gauge,
        "gear" => Glyph::Gear,
        "hourglass" => Glyph::Hourglass,
        "keyboard" => Glyph::Keyboard,
        "list" => Glyph::List,
        "lock" => Glyph::Lock,
        "memory" => Glyph::Memory,
        "pencil" => Glyph::Pencil,
        "pin" => Glyph::Pin,
        "prompt" => Glyph::Prompt,
        "rule" => Glyph::Rule,
        "search" => Glyph::Search,
        "server" => Glyph::Server,
        "shield" => Glyph::Shield,
        "sparkle" => Glyph::Sparkle,
        "swap" => Glyph::Swap,
        "thermometer" => Glyph::Thermometer,
        "tunnel" => Glyph::Tunnel,
        _ => return None,
    })
}

/// The pill colours of a header element: its own colour (API 5), else its level's.
pub fn item_kind(item: &HeaderItem) -> PillKind {
    item.color.map_or_else(|| tone_kind(item.tone), color_pill)
}

/// The text colour of a card's head: its own colour (API 5), else its level's.
pub fn card_color(card: &crate::plugin::extend::Card) -> iced::Color {
    match card.color {
        Some(color) => theme::pill_colors(color_pill(color)).1,
        None => tone_color(card.tone),
    }
}

/// The theme's colours for a header element's level.
pub fn tone_kind(tone: Tone) -> PillKind {
    match tone {
        Tone::Ok => PillKind::Success,
        Tone::Info => PillKind::Info,
        Tone::Warning => PillKind::Copper,
        Tone::Error => PillKind::Live,
        Tone::Neutral => PillKind::Neutral,
    }
}

/// The text colour of a level drawn without a pill (the head of a plugin's card).
pub fn tone_color(tone: Tone) -> iced::Color {
    theme::pill_colors(tone_kind(tone)).1
}

/// The theme's colours for a notice's level.
pub fn level_kind(level: Level) -> PillKind {
    match level {
        Level::Info => PillKind::Info,
        Level::Warning => PillKind::Copper,
        Level::Error => PillKind::Live,
    }
}

/// The text of a header element as the header shows it: masked while presenting (before it is
/// cut, so a cut name is still found), then cut.
pub fn item_label(item: &HeaderItem) -> String {
    crate::plugin::shown(
        &crate::present_view::shown(item.text.as_str()),
        item.text_chars,
    )
}

/// Side of a header element's icon.
pub fn item_icon_size() -> f32 {
    dim::scaled(12.0)
}

/// A header element: a pill in its level's colours with its icon and text, the plugin named in
/// the tooltip; a button when a click does something.
pub fn item_view<'a, M: Clone + 'a>(item: &HeaderItem, on_press: M) -> Element<'a, M> {
    let kind = item_kind(item);
    let (_, color) = theme::pill_colors(kind);
    let mut content = row![].spacing(dim::space_xs()).align_y(Alignment::Center);
    if let Some(glyph) = item.icon {
        content = content.push(icons::icon(glyph, color, item_icon_size()));
    }
    let label = item_label(item);
    if !label.is_empty() {
        content = content.push(
            text(label)
                .size(dim::font_caption())
                .wrapping(iced::widget::text::Wrapping::None),
        );
    }
    for (count, color) in &item.counters {
        content = content.push(
            text(count.to_string())
                .size(dim::font_caption())
                .font(crate::fonts::UI_SEMIBOLD)
                .color(color_text(*color))
                .wrapping(iced::widget::text::Wrapping::None),
        );
    }
    let pill = container(content)
        .padding(theme::pill_padding())
        .style(theme::pill_style(kind));
    let element: Element<'a, M> = if item.clickable {
        button(pill)
            .padding(0)
            .on_press(on_press)
            .style(theme::button_style_with_radius(
                ButtonKind::Ghost,
                dim::radius_pill(),
            ))
            .into()
    } else {
        pill.into()
    };
    tip::tip(element, item_tip(item), tip::Position::Bottom)
}

/// The tooltip of a header element as shown: masked while presenting, then its second line cut.
pub fn item_tip(item: &HeaderItem) -> String {
    let masked = crate::present_view::shown(item.tip.as_str());
    match masked.split_once('\n') {
        Some((named, detail)) => {
            format!("{named}\n{}", crate::plugin::shown(detail, item.tip_chars))
        }
        None => masked.into_owned(),
    }
}

/// A plugin notice at the bottom centre of the window: its level's mark, the plugin's title,
/// the text and the button; a click on the notice itself dismisses it.
pub fn toast_view<'a, M: Clone + 'a>(
    toast: &'a Toast,
    notice: &'a ToastNotice,
    dismiss: M,
    act: M,
) -> Element<'a, M> {
    let t = theme::tokens();
    let (_, color) = theme::pill_colors(level_kind(notice.level));
    let glyph = match notice.level {
        Level::Info => Glyph::Bell,
        Level::Warning | Level::Error => Glyph::Warning,
    };
    let words = column![
        text(notice.title.as_str())
            .size(dim::font_caption())
            .color(t.text_tertiary),
        // Masked before it is cut, so a cut name is still found.
        text(crate::plugin::shown(
            &crate::present_view::shown(toast.text.as_str()),
            crate::plugin::display::MAX_NOTICE_CHARS,
        ))
        .size(dim::font_ui())
        .color(t.text_secondary),
    ]
    .spacing(dim::space_xxs());
    let mut content = row![icons::icon(glyph, color, dim::scaled(16.0)), words]
        .spacing(dim::space_m())
        .align_y(Alignment::Center);
    if let Some((label, _)) = &notice.action {
        content = content.push(overlay::compact_action(
            label.as_str(),
            ButtonKind::Secondary,
            Some(act),
        ));
    }
    let card = overlay::card(content, CardKind::Panel, 1.0)
        .padding([dim::space_s(), dim::space_l()])
        .max_width(dim::scaled(620.0));
    let area = mouse_area(card)
        .on_press(dismiss)
        .interaction(Interaction::Pointer);
    container(area)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(iced::alignment::Horizontal::Center)
        .align_y(iced::alignment::Vertical::Bottom)
        .padding(dim::scaled(28.0))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::display::ICONS;

    #[test]
    fn every_icon_name_has_a_glyph() {
        for name in ICONS {
            assert!(glyph(name).is_some(), "{name}");
        }
        assert_eq!(glyph("nope"), None);
    }

    /// The header gives an element the room it takes, counters (API 4) included: else the
    /// elements push the tabs out of the room kept for them.
    #[test]
    fn the_header_keeps_room_for_the_counters_too() {
        use crate::plugin::ui::Color;
        use crate::titlebar::{items_space, text_width};
        let item = HeaderItem {
            plugin: "alarms".into(),
            text: "2 alarms".into(),
            text_chars: ITEM_CHARS,
            icon: Some(Glyph::Bell),
            tone: Tone::Error,
            tip: "Plugin: Alarms".into(),
            tip_chars: 300,
            clickable: true,
            counters: Vec::new(),
            color: None,
        };
        let counted = HeaderItem {
            counters: vec![(4_000_000_000, Color::Purple), (7, Color::Danger)],
            ..item.clone()
        };
        let room = |item: &HeaderItem| items_space(std::slice::from_ref(item), 4000.0, 0.0).1;
        // Each counter with its gap, in semibold.
        let digits =
            text_width("4000000000", dim::font_caption()) + text_width("7", dim::font_caption());
        assert!(room(&counted) - room(&item) >= digits + 2.0 * dim::space_xs());
        // The narrowest window the plain element fits in has no room for the counted one.
        let narrowest = (200..4000)
            .map(|width| width as f32)
            .find(|width| items_space(std::slice::from_ref(&item), *width, 0.0).0 == 1)
            .expect("it fits somewhere");
        assert_eq!(
            items_space(std::slice::from_ref(&counted), narrowest, 0.0).0,
            0
        );
        // Counters alone: no gap before the first.
        let only = HeaderItem {
            text: String::new(),
            icon: None,
            ..counted.clone()
        };
        assert!(room(&only) < room(&counted));
        // API 5: eight counters take the room of eight; a window without it drops the element
        // whole, as a long text does.
        let eight = HeaderItem {
            counters: (0..8).map(|n| (n * 111, Color::Orange)).collect(),
            ..item.clone()
        };
        assert!(room(&eight) > room(&counted));
        let fits_eight = (200..4000)
            .map(|width| width as f32)
            .find(|width| items_space(std::slice::from_ref(&eight), *width, 0.0).0 == 1)
            .expect("it fits somewhere");
        assert!(fits_eight > narrowest);
        assert_eq!(
            items_space(std::slice::from_ref(&eight), fits_eight - 1.0, 0.0),
            (0, 0.0)
        );
    }

    #[test]
    fn an_own_colour_wins_over_the_level() {
        use crate::plugin::ui::Color;
        let item = HeaderItem {
            plugin: "alarms".into(),
            text: "3".into(),
            text_chars: ITEM_CHARS,
            icon: None,
            tone: Tone::Warning,
            tip: String::new(),
            tip_chars: 300,
            clickable: false,
            counters: Vec::new(),
            color: None,
        };
        assert_eq!(item_kind(&item), PillKind::Copper);
        let purple = HeaderItem {
            color: Some(Color::Purple),
            ..item
        };
        assert_eq!(item_kind(&purple), PillKind::Purple);
    }

    #[test]
    fn the_views_build() {
        let item = HeaderItem {
            plugin: "alarms".into(),
            text: "2 alarms".into(),
            text_chars: ITEM_CHARS,
            icon: Some(Glyph::Bell),
            tone: Tone::Error,
            tip: "Plugin: Alarms".into(),
            tip_chars: 300,
            clickable: true,
            counters: vec![(3, crate::plugin::ui::Color::Purple)],
            color: None,
        };
        let _: Element<'_, u8> = item_view(&item, 1);
        let quiet = HeaderItem {
            clickable: false,
            icon: None,
            ..item
        };
        let _: Element<'_, u8> = item_view(&quiet, 1);
        let toast = Toast::new("3 new alarms".into(), std::time::Instant::now());
        for level in [Level::Info, Level::Warning, Level::Error] {
            let notice = ToastNotice {
                plugin: "alarms".into(),
                title: "Alarms".into(),
                level,
                action: Some(("Open".into(), Click::Command("open".into()))),
            };
            let _: Element<'_, u8> = toast_view(&toast, &notice, 0, 1);
        }
    }
}
