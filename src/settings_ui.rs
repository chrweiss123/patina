// SPDX-License-Identifier: GPL-3.0-or-later
//! The settings dialog: a modal panel over the whole window with a category
//! list on the left and one page per category on the right.
//!
//! The dialog never changes the application state itself. Every control emits
//! `Message::Set(Change)`; `State::update` turns that into the complete new
//! `Settings`, which the application feeds into its single entry point
//! `Message::SettingsChanged` (limits the values, saves, applies).
//!
//! Plug-in contract for a page with its own state (the shortcut editor): keep
//! the page state in `State`, add its messages to `Message`, and let it emit
//! `Message::Set(Change::Keys(..))` for the result; see `settings_pages::keys`.
//! The "Hosts & Broadcast" page (`settings_hosts`) works the same way; its free
//! text fields are applied after a pause in typing, when the page is left and
//! when the dialog closes (`State::finish`).

use iced::widget::{button, center, column, container, mouse_area, opaque, responsive, row, scrollable, text};
use iced::{Background, Border, Color, Element, Length, Size, Subscription};

use crate::colors::{self, to_iced};
use crate::config::{
    CursorShapeSetting, GroupLayout, LanguageSetting, SchemeSetting, Settings, MAX_FONT_SIZE, MAX_SCROLLBACK_LINES,
    MIN_FONT_SIZE,
};
use crate::i18n::tr;
use crate::keymap::Keymap;
use crate::settings_hosts;
use crate::settings_keys;
use crate::settings_pages;

/// Preferred size of the panel; it shrinks with the window.
const PANEL_SIZE: Size = Size::new(720.0, 480.0);
/// Space kept free around the panel.
const PANEL_MARGIN: f32 = 16.0;
const SIDEBAR_WIDTH: f32 = 190.0;

/// The pages, in display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    General,
    Appearance,
    Terminal,
    Hosts,
    Keys,
}

impl Category {
    pub const ALL: [Category; 5] =
        [Category::General, Category::Appearance, Category::Terminal, Category::Hosts, Category::Keys];

    /// Name in the category list and title of the page.
    pub fn label(self) -> &'static str {
        match self {
            Category::General => tr("General"),
            Category::Appearance => tr("Appearance"),
            Category::Terminal => tr("Terminal"),
            Category::Hosts => tr("Hosts & Broadcast"),
            Category::Keys => tr("Keyboard shortcuts"),
        }
    }
}

/// One change of one setting, as emitted by a control.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Language(LanguageSetting),
    CheckUpdates(bool),
    RestoreSession(bool),
    Scheme(SchemeSetting),
    FontFamily(Option<String>),
    FontSize(f32),
    CursorShape(CursorShapeSetting),
    CursorBlink(bool),
    ScrollbackLines(u32),
    CopyOnSelect(bool),
    HostsSshConfig(bool),
    HostsLists(bool),
    HostsHistory(bool),
    HostsTeleport(bool),
    HostsPerTab(u32),
    HostsLayout(GroupLayout),
    HostsKeepEnded(bool),
    BroadcastGroupsDefault(bool),
    LivePattern(String),
    ConfirmCommands(Vec<String>),
    /// Replaces all shortcut overrides (action ID → chord).
    Keys(std::collections::BTreeMap<String, String>),
}

impl Change {
    /// The settings with this change made (values are limited by the caller).
    pub fn applied_to(self, current: &Settings) -> Settings {
        let mut settings = current.clone();
        match self {
            Change::Language(value) => settings.general.language = value,
            Change::CheckUpdates(value) => settings.general.check_updates = value,
            Change::RestoreSession(value) => settings.general.restore_session = value,
            Change::Scheme(value) => settings.appearance.scheme = value,
            Change::FontFamily(value) => settings.appearance.font_family = value,
            Change::FontSize(value) => settings.appearance.font_size = value,
            Change::CursorShape(value) => settings.terminal.cursor_shape = value,
            Change::CursorBlink(value) => settings.terminal.cursor_blink = value,
            Change::ScrollbackLines(value) => settings.terminal.scrollback_lines = value,
            Change::CopyOnSelect(value) => settings.terminal.copy_on_select = value,
            Change::HostsSshConfig(value) => settings.hosts.ssh_config = value,
            Change::HostsLists(value) => settings.hosts.lists = value,
            Change::HostsHistory(value) => settings.hosts.history = value,
            Change::HostsTeleport(value) => settings.hosts.teleport = value,
            Change::HostsPerTab(value) => settings.hosts.per_tab = value,
            Change::HostsLayout(value) => settings.hosts.layout = value,
            Change::HostsKeepEnded(value) => settings.hosts.keep_ended_connections = value,
            Change::BroadcastGroupsDefault(value) => settings.broadcast.groups_default = value,
            Change::LivePattern(value) => settings.broadcast.live_pattern = value,
            Change::ConfirmCommands(value) => settings.broadcast.confirm_commands = value,
            Change::Keys(value) => settings.keys = value,
        }
        settings.clamped()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// "×", a click on the backdrop.
    Close,
    Select(Category),
    /// A control changed a setting.
    Set(Change),
    /// Text typed into the font size field.
    FontSizeInput(String),
    /// Text typed into the scrollback field.
    ScrollbackInput(String),
    /// A message of the shortcut editor page.
    Keys(settings_keys::Msg),
    /// A message of the "Hosts & Broadcast" page.
    Hosts(settings_hosts::Msg),
}

/// What the application has to do after a dialog message.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Nothing,
    Close,
    /// Feed these settings into `Message::SettingsChanged`.
    Apply(Settings),
}

/// Text typed into the number fields that has not (yet) become a valid value.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Edits {
    pub font_size: Option<String>,
    pub scrollback: Option<String>,
}

pub struct State {
    pub category: Category,
    pub edits: Edits,
    /// Installed monospace fonts (read when the dialog opens).
    pub fonts: Vec<String>,
    /// State of the shortcut editor page (capture mode, last error).
    pub keys: settings_keys::State,
    /// State of the "Hosts & Broadcast" page (text being edited, host lists, history).
    pub hosts: settings_hosts::State,
}

impl State {
    pub fn new() -> Self {
        Self::with_hosts(settings_hosts::State::new())
    }

    /// A dialog whose hosts page uses the given state (tests: temporary files).
    pub fn with_hosts(hosts: settings_hosts::State) -> Self {
        Self {
            category: Category::General,
            edits: Edits::default(),
            fonts: crate::fonts::installed_monospace(),
            keys: settings_keys::State::default(),
            hosts,
        }
    }

    pub fn update(&mut self, message: Message, current: &Settings, keymap: &Keymap) -> Outcome {
        match message {
            Message::Close => Outcome::Close,
            Message::Select(category) => {
                // Leaving a page applies its pending text edits.
                let flushed = self.hosts.flush(current);
                self.category = category;
                // Leaving the shortcut page ends a running key capture.
                self.keys = settings_keys::State::default();
                if category == Category::Hosts {
                    self.hosts.open(flushed.as_ref().unwrap_or(current));
                }
                flushed.map_or(Outcome::Nothing, Outcome::Apply)
            }
            Message::Set(change) => {
                // A button or zoom changed the value: the typed text is obsolete.
                match change {
                    Change::FontSize(_) => self.edits.font_size = None,
                    Change::ScrollbackLines(_) => self.edits.scrollback = None,
                    Change::HostsPerTab(_) => self.hosts.clear_edits(),
                    _ => {}
                }
                // Pending text edits go along, so this change does not undo them.
                let base = self.hosts.flush(current);
                Outcome::Apply(change.applied_to(base.as_ref().unwrap_or(current)))
            }
            Message::Hosts(msg) => self.hosts.update(msg, current).map_or(Outcome::Nothing, Outcome::Apply),
            Message::FontSizeInput(text) => {
                let parsed = parse_font_size(&text);
                self.edits.font_size = Some(text);
                parsed.map_or(Outcome::Nothing, |size| Outcome::Apply(Change::FontSize(size).applied_to(current)))
            }
            Message::Keys(msg) => {
                settings_keys::update(&mut self.keys, msg, keymap)
                    .map_or(Outcome::Nothing, |keys| Outcome::Apply(Change::Keys(keys).applied_to(current)))
            }
            Message::ScrollbackInput(text) => {
                let parsed = parse_scrollback(&text);
                self.edits.scrollback = Some(text);
                parsed.map_or(Outcome::Nothing, |lines| Outcome::Apply(Change::ScrollbackLines(lines).applied_to(current)))
            }
        }
    }

    /// Forgets typed text, e.g. after the value changed from outside (zoom, config file).
    pub fn clear_edits(&mut self) {
        self.edits = Edits::default();
        self.hosts.clear_edits();
    }

    /// The config file was reloaded: forget typed numbers and show the new
    /// values in the text fields that are not being edited.
    pub fn settings_reloaded(&mut self, settings: &Settings) {
        self.clear_edits();
        self.hosts.settings_reloaded(settings);
    }

    /// The dialog closes: the settings with the edits that are still pending, if any.
    pub fn finish(&mut self, current: &Settings) -> Option<Settings> {
        self.hosts.flush(current)
    }

    /// Timers the dialog needs (only while a text edit waits to be applied).
    pub fn subscription(&self) -> Subscription<Message> {
        self.hosts.subscription().map(Message::Hosts)
    }

    /// The modal dialog over the whole window.
    pub fn view<'a>(&'a self, settings: &'a Settings, keymap: &'a Keymap) -> Element<'a, Message> {
        responsive(move |window| {
            let size = panel_size(window);
            let panel = opaque(self.panel(settings, keymap, size));
            let backdrop = container(center(panel)).width(Length::Fill).height(Length::Fill).style(|_theme| container::Style {
                background: Some(Background::Color(Color { a: 0.55, ..Color::BLACK })),
                ..container::Style::default()
            });
            // A click beside the panel closes the dialog; `opaque` keeps everything below inert.
            opaque(mouse_area(backdrop).on_press(Message::Close))
        })
        .into()
    }

    fn panel<'a>(&'a self, settings: &'a Settings, keymap: &'a Keymap, size: Size) -> Element<'a, Message> {
        let palette = colors::palette();
        let categories = Category::ALL.map(|category| {
            let selected = category == self.category;
            button(text(category.label()).size(14))
                .width(Length::Fill)
                .padding([6, 10])
                .on_press(Message::Select(category))
                .style(move |_theme, status| category_style(selected, status))
        });
        let sidebar = container(column(categories.into_iter().map(Element::from)).spacing(2).padding(8))
            .width(Length::Fixed(SIDEBAR_WIDTH))
            .height(Length::Fill)
            .style(|_theme| container::Style {
                background: Some(Background::Color(to_iced(colors::palette().bar))),
                ..container::Style::default()
            });
        let close = button(text("×").size(18)).padding([0, 8]).on_press(Message::Close).style(|_theme, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: hovered.then_some(Background::Color(to_iced(colors::palette().surface_hover))),
                text_color: to_iced(colors::palette().foreground),
                border: Border { radius: 3.0.into(), ..Border::default() },
                ..button::Style::default()
            }
        });
        let title = row![text(self.category.label()).size(20), iced::widget::space::horizontal(), close]
            .align_y(iced::Alignment::Center);
        let page: Element<'a, Message> = match self.category {
            Category::General => settings_pages::general(settings),
            Category::Appearance => settings_pages::appearance(settings, &self.edits, &self.fonts),
            Category::Terminal => settings_pages::terminal(settings, &self.edits),
            Category::Hosts => settings_hosts::view(&self.hosts, settings),
            Category::Keys => settings_keys::view(&self.keys, keymap).map(Message::Keys),
        };
        let content = column![title, scrollable(container(page).padding(iced::Padding { right: 12.0, ..iced::Padding::ZERO }).width(Length::Fill)).height(Length::Fill)]
            .spacing(12)
            .padding(16)
            .width(Length::Fill);
        container(row![sidebar, content])
            .width(Length::Fixed(size.width))
            .height(Length::Fixed(size.height))
            .style(move |_theme| container::Style {
                background: Some(Background::Color(to_iced(palette.surface))),
                border: Border { color: to_iced(palette.border_inactive), width: 1.0, radius: 6.0.into() },
                text_color: Some(to_iced(palette.foreground)),
                ..container::Style::default()
            })
            .into()
    }
}

/// The panel size for a window: the preferred size, but never larger than the window minus a margin.
pub fn panel_size(window: Size) -> Size {
    Size::new(
        PANEL_SIZE.width.min((window.width - 2.0 * PANEL_MARGIN).max(0.0)),
        PANEL_SIZE.height.min((window.height - 2.0 * PANEL_MARGIN).max(0.0)),
    )
}

fn category_style(selected: bool, status: button::Status) -> button::Style {
    let palette = colors::palette();
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let background = if selected {
        Some(Background::Color(to_iced(palette.tab_active)))
    } else {
        hovered.then_some(Background::Color(to_iced(palette.surface_hover)))
    };
    button::Style {
        background,
        text_color: to_iced(palette.foreground),
        border: Border {
            color: if selected { to_iced(palette.accent) } else { Color::TRANSPARENT },
            width: if selected { 1.0 } else { 0.0 },
            radius: 4.0.into(),
        },
        ..button::Style::default()
    }
}

/// A font size typed by the user: a number within the allowed range.
pub fn parse_font_size(text: &str) -> Option<f32> {
    let size: f32 = text.trim().parse().ok()?;
    (size.is_finite() && (MIN_FONT_SIZE..=MAX_FONT_SIZE).contains(&size)).then_some(size)
}

/// A scrollback length typed by the user: a whole number within the allowed range.
pub fn parse_scrollback(text: &str) -> Option<u32> {
    let lines: u32 = text.trim().parse().ok()?;
    (lines <= MAX_SCROLLBACK_LINES).then_some(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(state: &mut State, message: Message, settings: &Settings) -> Settings {
        match state.update(message, settings, &Keymap::default()) {
            Outcome::Apply(new) => new,
            other => panic!("expected Apply, got {other:?}"),
        }
    }

    #[test]
    fn every_control_changes_exactly_its_setting() {
        let mut state = State::new();
        let base = Settings::default();
        let cases: Vec<(Change, Box<dyn Fn(&mut Settings)>)> = vec![
            (Change::Language(LanguageSetting::German), Box::new(|s| s.general.language = LanguageSetting::German)),
            (Change::CheckUpdates(false), Box::new(|s| s.general.check_updates = false)),
            (Change::RestoreSession(false), Box::new(|s| s.general.restore_session = false)),
            (Change::Scheme(SchemeSetting::PatinaLight), Box::new(|s| s.appearance.scheme = SchemeSetting::PatinaLight)),
            (Change::Scheme(SchemeSetting::System), Box::new(|s| s.appearance.scheme = SchemeSetting::System)),
            (
                Change::FontFamily(Some("Hack".into())),
                Box::new(|s| s.appearance.font_family = Some("Hack".into())),
            ),
            (Change::FontSize(18.0), Box::new(|s| s.appearance.font_size = 18.0)),
            (Change::CursorShape(CursorShapeSetting::Beam), Box::new(|s| s.terminal.cursor_shape = CursorShapeSetting::Beam)),
            (Change::CursorBlink(true), Box::new(|s| s.terminal.cursor_blink = true)),
            (Change::ScrollbackLines(500), Box::new(|s| s.terminal.scrollback_lines = 500)),
            (Change::CopyOnSelect(true), Box::new(|s| s.terminal.copy_on_select = true)),
            (Change::HostsSshConfig(false), Box::new(|s| s.hosts.ssh_config = false)),
            (Change::HostsLists(false), Box::new(|s| s.hosts.lists = false)),
            (Change::HostsHistory(false), Box::new(|s| s.hosts.history = false)),
            (Change::HostsTeleport(false), Box::new(|s| s.hosts.teleport = false)),
            (Change::HostsPerTab(30), Box::new(|s| s.hosts.per_tab = 30)),
            (Change::HostsLayout(GroupLayout::SingleTab), Box::new(|s| s.hosts.layout = GroupLayout::SingleTab)),
            (Change::HostsKeepEnded(false), Box::new(|s| s.hosts.keep_ended_connections = false)),
            (Change::BroadcastGroupsDefault(false), Box::new(|s| s.broadcast.groups_default = false)),
            (Change::LivePattern("prod-*".into()), Box::new(|s| s.broadcast.live_pattern = "prod-*".into())),
            (Change::ConfirmCommands(vec!["dd".into()]), Box::new(|s| s.broadcast.confirm_commands = vec!["dd".into()])),
        ];
        for (change, expected) in cases {
            let mut want = base.clone();
            expected(&mut want);
            assert_eq!(apply(&mut state, Message::Set(change.clone()), &base), want, "{change:?}");
        }
        let keys = [("copy".to_owned(), "ctrl+alt+k".to_owned())].into_iter().collect::<std::collections::BTreeMap<_, _>>();
        let mut want = base.clone();
        want.keys = keys.clone();
        assert_eq!(apply(&mut state, Message::Set(Change::Keys(keys)), &base), want);
    }

    #[test]
    fn changes_are_limited_to_the_valid_range() {
        let base = Settings::default();
        assert_eq!(Change::FontSize(500.0).applied_to(&base).appearance.font_size, MAX_FONT_SIZE);
        assert_eq!(Change::FontSize(1.0).applied_to(&base).appearance.font_size, MIN_FONT_SIZE);
        assert_eq!(Change::ScrollbackLines(u32::MAX).applied_to(&base).terminal.scrollback_lines, MAX_SCROLLBACK_LINES);
    }

    #[test]
    fn number_parsing_validates() {
        assert_eq!(parse_font_size(" 12 "), Some(12.0));
        assert_eq!(parse_font_size("12.5"), Some(12.5));
        assert_eq!(parse_font_size("8"), Some(8.0));
        assert_eq!(parse_font_size("32"), Some(32.0));
        for bad in ["", "abc", "7", "33", "-1", "NaN", "inf", "1e9"] {
            assert_eq!(parse_font_size(bad), None, "{bad:?}");
        }
        assert_eq!(parse_scrollback("0"), Some(0));
        assert_eq!(parse_scrollback("100000"), Some(100_000));
        assert_eq!(parse_scrollback(" 42 "), Some(42));
        for bad in ["", "-1", "100001", "1.5", "x", "99999999999"] {
            assert_eq!(parse_scrollback(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn typed_numbers_apply_only_when_valid() {
        let mut state = State::new();
        let settings = Settings::default();
        // Invalid input: nothing is applied, but the text stays visible with its hint.
        assert_eq!(state.update(Message::ScrollbackInput("12x".into()), &settings, &Keymap::default()), Outcome::Nothing);
        assert_eq!(state.edits.scrollback.as_deref(), Some("12x"));
        assert_eq!(state.update(Message::ScrollbackInput("100001".into()), &settings, &Keymap::default()), Outcome::Nothing);
        assert_eq!(state.update(Message::FontSizeInput("".into()), &settings, &Keymap::default()), Outcome::Nothing);
        assert_eq!(state.update(Message::FontSizeInput("40".into()), &settings, &Keymap::default()), Outcome::Nothing);
        // Valid input applies at once.
        let new = apply(&mut state, Message::ScrollbackInput("250".into()), &settings);
        assert_eq!(new.terminal.scrollback_lines, 250);
        let new = apply(&mut state, Message::FontSizeInput("20".into()), &settings);
        assert_eq!(new.appearance.font_size, 20.0);
        // A button press discards the typed text.
        let _ = apply(&mut state, Message::Set(Change::FontSize(15.0)), &new);
        assert_eq!(state.edits.font_size, None);
        state.clear_edits();
        assert_eq!(state.edits, Edits::default());
    }

    /// Types into the command list of the hosts page (replacing its text).
    fn type_commands(state: &mut State, text: &str, settings: &Settings) {
        use iced::widget::text_editor::{Action, Edit};
        for action in [Action::SelectAll, Action::Edit(Edit::Delete), Action::Edit(Edit::Paste(std::sync::Arc::new(text.into())))] {
            assert_eq!(state.update(Message::Hosts(settings_hosts::Msg::Commands(action)), settings, &Keymap::default()), Outcome::Nothing);
        }
    }

    #[test]
    fn hosts_page_text_is_applied_when_leaving_the_page_or_closing() {
        let mut state = State::with_hosts(settings_hosts::State::with_paths(None, None));
        let settings = Settings::default();
        assert_eq!(state.update(Message::Select(Category::Hosts), &settings, &Keymap::default()), Outcome::Nothing);
        assert_eq!(state.hosts.pattern, "-live-", "the page shows the current values");
        type_commands(&mut state, "halt\n", &settings);
        // Leaving the page applies the pending edit.
        let new = apply(&mut state, Message::Select(Category::General), &settings);
        assert_eq!(new.broadcast.confirm_commands, ["halt"]);
        // A toggle while text is pending keeps the text.
        let _ = state.update(Message::Select(Category::Hosts), &new, &Keymap::default());
        type_commands(&mut state, "dd", &new);
        let toggled = apply(&mut state, Message::Set(Change::HostsTeleport(false)), &new);
        assert!(!toggled.hosts.teleport);
        assert_eq!(toggled.broadcast.confirm_commands, ["dd"]);
        // Closing hands over what is still pending.
        let _ = state.update(Message::Hosts(settings_hosts::Msg::PatternInput("prod-*".into())), &toggled, &Keymap::default());
        assert_eq!(state.subscription().units(), 1, "a timer runs while an edit is pending");
        assert_eq!(state.update(Message::Close, &toggled, &Keymap::default()), Outcome::Close);
        assert_eq!(state.finish(&toggled).map(|s| s.broadcast.live_pattern), Some("prod-*".to_owned()));
        assert_eq!(state.finish(&toggled), None);
        assert_eq!(state.subscription().units(), 0);
    }

    #[test]
    fn close_and_select() {
        let mut state = State::new();
        assert_eq!(state.update(Message::Select(Category::Terminal), &Settings::default(), &Keymap::default()), Outcome::Nothing);
        assert_eq!(state.category, Category::Terminal);
        assert_eq!(state.update(Message::Close, &Settings::default(), &Keymap::default()), Outcome::Close);
    }

    #[test]
    fn categories_come_in_the_specified_order() {
        let labels: Vec<_> = Category::ALL.iter().map(|c| c.label()).collect();
        assert_eq!(labels, ["General", "Appearance", "Terminal", "Hosts & Broadcast", "Keyboard shortcuts"]);
    }

    #[test]
    fn all_pages_build_in_both_languages() {
        let _ = crate::view::measure_cell(14.0);
        let keymap = Keymap::default();
        let mut settings = Settings::default();
        settings.appearance.font_family = Some("Not Installed Mono".into());
        for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_language(language);
            let mut state = State::new();
            for category in Category::ALL {
                state.category = category;
                let _ = state.view(&settings, &keymap);
                let _ = state.panel(&settings, &keymap, PANEL_SIZE);
            }
            state.edits = Edits { font_size: Some("x".into()), scrollback: Some("-1".into()) };
            let _ = state.panel(&settings, &keymap, PANEL_SIZE);
        }
        crate::i18n::set_language(crate::i18n::Lang::En);
    }

    #[test]
    fn panel_fits_into_small_windows() {
        assert_eq!(panel_size(Size::new(1920.0, 1080.0)), PANEL_SIZE);
        assert_eq!(panel_size(Size::new(500.0, 300.0)), Size::new(468.0, 268.0));
        assert_eq!(panel_size(Size::new(10.0, 10.0)), Size::new(0.0, 0.0));
    }
}
