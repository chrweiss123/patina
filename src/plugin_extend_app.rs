// SPDX-License-Identifier: GPL-3.0-or-later
//! What plugins of API 4 add to Patina's interface, in the application (the manifest parts and
//! answers are read in `plugin/extend.rs`):
//!
//! * Context menu entries: [`App::finish_plugin_menu`] puts the entries of the running plugins
//!   into a pane's menu (a selection entry only while text is selected, a host entry only with a
//!   host name: the one under the pointer, else the pane's host). A click makes a `menu` call
//!   that carries only what its kind hands over; its answer is a command's (a send needs
//!   `pane.send` and asks first for a live pane).
//! * Cards on host names: while the pointer rests on a host name in a pane's output, every
//!   plugin with `hover.host` is asked once (at most [`HOVER_MAX`] calls a minute per plugin, one
//!   at a time, on a background thread); its card is kept for [`CARD_TTL`] and drawn by the
//!   pane (`view.rs`) while the pointer stays on that name.
//! * Badges: what a plugin's answers name for a host shows in the header row of the panes to
//!   that host.
//!
//! Every label is prefixed with the plugin's title, so no plugin passes its entry off as
//! Patina's. Presentation mode masks every text (menu entries, cards, badges) before it is cut.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::Task;

use crate::i18n::{fill, tr};
use crate::keymap::{self, PluginCommand};
use crate::plugin::actlog::Outcome;
use crate::plugin::api::Call;
use crate::plugin::extend::{self, Badge, Card, On, ShownCard, StatusEntry};
use crate::plugin::limits::RateLimit;
use crate::plugin::{CallError, Right};
use crate::plugin_app::Msg;
use crate::session::PaneId;
use crate::{App, Message};

/// Entries of plugins in one context menu, at most.
pub(crate) const MAX_MENU_ROWS: usize = 10;
/// How long a card is kept before the plugin is asked again.
pub(crate) const CARD_TTL: Duration = Duration::from_secs(60);
/// `hover` calls per plugin: at most this many a minute.
pub(crate) const HOVER_MAX: usize = 20;
/// Cards kept per plugin (the oldest goes first).
const MAX_CARDS: usize = 64;
/// Changes of a plugin's badges: at most this many a second.
const BADGES_MAX: usize = 2;

/// A plugin's entry of the open context menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MenuEntry {
    pub(crate) plugin: String,
    pub(crate) id: String,
    pub(crate) on: On,
    /// "<plugin>: <entry>", masked in presentation mode.
    pub(crate) label: String,
    pub(crate) pane: PaneId,
    /// The host name a host entry hands over.
    pub(crate) host: Option<String>,
}

/// What a plugin of API 4 keeps for its extensions.
#[derive(Debug)]
pub(crate) struct PluginExt {
    hover_limit: RateLimit,
    hover_busy: bool,
    /// Cards by host name (lower case): when asked, and the card (`None`: it has none).
    cards: BTreeMap<String, (Instant, Option<Card>)>,
    badges_limit: RateLimit,
    pub(crate) badges: Vec<Badge>,
    status_limit: RateLimit,
    /// Its entries in the header bar (right `status.bar`).
    pub(crate) status_bar: Vec<StatusEntry>,
    /// The line it set for the foot of its settings page (API 5 `settings_footer`).
    pub(crate) settings_footer: Option<(String, crate::plugin::ui::Color)>,
}

impl Default for PluginExt {
    fn default() -> Self {
        Self {
            hover_limit: RateLimit::new(HOVER_MAX, Duration::from_secs(60)),
            hover_busy: false,
            cards: BTreeMap::new(),
            badges_limit: RateLimit::new(BADGES_MAX, Duration::from_secs(1)),
            badges: Vec::new(),
            status_limit: RateLimit::new(BADGES_MAX, Duration::from_secs(1)),
            status_bar: Vec::new(),
            settings_footer: None,
        }
    }
}

impl App {
    /// Whether a pane reports the host name under the pointer: a running plugin may get it
    /// (a card, or a host entry of the context menu).
    pub(crate) fn plugins_watch_hosts(&self) -> bool {
        self.plugins.list.iter().any(|plugin| {
            plugin.installed.manifest.api >= 4
                && (plugin.may(Right::HoverHost) || plugin.may(Right::MenuHost))
        })
    }

    /// Puts the context menu entries of the running plugins into the menu of `pane`.
    pub(crate) fn finish_plugin_menu(&mut self, pane: PaneId, state: &mut crate::menu::State) {
        let entries = if state.block_only {
            Vec::new()
        } else {
            self.plugin_menu_entries(pane, state.can_copy)
        };
        state.plugin_entries = entries.len() as u8;
        self.w.menu_plugins = entries;
    }

    /// The entries for a menu of `pane` (`selected`: it has a selection to copy).
    fn plugin_menu_entries(&self, pane: PaneId, selected: bool) -> Vec<MenuEntry> {
        let Some(found) = self.pane_by_id(pane) else {
            return Vec::new();
        };
        // The console of an SSH tunnel is never handed to plugins (as rules leave it out), nor
        // a plugin view (it has no terminal).
        if found.is_tunnel() || found.is_content_only() {
            return Vec::new();
        }
        let host = self
            .w
            .hover_host
            .as_ref()
            .filter(|(at, _)| *at == pane)
            .map(|(_, host)| host.clone())
            .or_else(|| found.host.clone());
        let lang = crate::i18n::language();
        let mut entries = Vec::new();
        for plugin in &self.plugins.list {
            if plugin.installed.manifest.api < 4 {
                continue;
            }
            for menu in &plugin.installed.manifest.menus {
                let shown = match menu.on {
                    On::Pane => true,
                    On::Selection => selected,
                    On::Host => host.is_some(),
                };
                if !shown || !plugin.may(menu.on.right()) {
                    continue;
                }
                let label = fill(
                    tr("{plugin}: {entry}"),
                    &[("plugin", plugin.title()), ("entry", menu.title_in(lang))],
                );
                entries.push(MenuEntry {
                    plugin: plugin.name().to_owned(),
                    id: menu.id.clone(),
                    on: menu.on,
                    label: self.present_text(label),
                    pane,
                    host: host.clone().filter(|_| menu.on == On::Host),
                });
            }
        }
        entries.truncate(MAX_MENU_ROWS);
        entries
    }

    /// A click on a plugin's entry of the context menu: its `menu` call, with what its kind
    /// hands over.
    pub(crate) fn run_plugin_menu(&mut self, index: u8) -> Task<Message> {
        let Some(entry) = self.w.menu_plugins.get(usize::from(index)).cloned() else {
            return Task::none();
        };
        let right = entry.on.right();
        let Some(plugin) = self.plugins.find(&entry.plugin) else {
            return Task::none();
        };
        let declared = plugin
            .installed
            .manifest
            .menus
            .iter()
            .any(|menu| menu.id == entry.id && menu.on == entry.on);
        if !plugin.may(right) || !declared {
            self.plugins
                .record(&entry.plugin, right, Some(entry.pane), Outcome::Refused);
            return Task::none();
        }
        if plugin.busy {
            let text = fill(
                tr("Plugin “{plugin}” is still busy."),
                &[("plugin", plugin.title())],
            );
            self.show_toast(text);
            return Task::none();
        }
        let Some(pane) = self.pane_by_id(entry.pane) else {
            return Task::none();
        };
        let selection = match entry.on {
            On::Selection => match pane.session.copy_text(false) {
                Some(text) if !text.trim().is_empty() => Some(text),
                _ => return Task::none(),
            },
            _ => None,
        };
        let call = Call::Menu {
            id: entry.id,
            on: entry.on,
            live: pane.live,
            selection,
            host: entry.host,
        };
        if let Some(plugin) = self.plugins.find_mut(&entry.plugin) {
            plugin.busy = true;
        }
        self.call_plugin(&entry.plugin, call, Some(entry.pane))
    }

    /// The pointer came onto host name `host` in `pane` (or left it): the plugins with
    /// `hover.host` that have no fresh card for it are asked.
    pub(crate) fn plugin_hover(&mut self, pane: PaneId, host: Option<String>) -> Task<Message> {
        // The console of an SSH tunnel is never handed to plugins (as its menu leaves it out).
        let tunnel = self.pane_by_id(pane).is_none_or(|found| found.is_tunnel());
        let host = host.filter(|_| !tunnel);
        self.w.hover_host = host.clone().map(|host| (pane, host));
        let Some(host) = host.map(|host| host.to_ascii_lowercase()) else {
            return Task::none();
        };
        let now = Instant::now();
        let load = self.plugins.generation;
        let mut asks = Vec::new();
        for plugin in &mut self.plugins.list {
            if plugin.installed.manifest.api < 4 || !plugin.may(Right::HoverHost) {
                continue;
            }
            let fresh = plugin
                .ext
                .cards
                .get(&host)
                .is_some_and(|(at, _)| now.saturating_duration_since(*at) < CARD_TTL);
            if fresh || plugin.ext.hover_busy {
                continue;
            }
            if !plugin.ext.hover_limit.allow(now) {
                asks.push((plugin.name().to_owned(), false));
                continue;
            }
            plugin.ext.hover_busy = true;
            asks.push((plugin.name().to_owned(), true));
        }
        let mut tasks = Vec::new();
        for (name, allowed) in asks {
            if !allowed {
                self.plugins
                    .record(&name, Right::HoverHost, Some(pane), Outcome::RateLimited);
                continue;
            }
            self.plugins
                .record(&name, Right::HoverHost, Some(pane), Outcome::Ok);
            let call = Call::Hover { host: host.clone() };
            let Some(exchange) = self.plugin_exchange(&name, &call) else {
                if let Some(plugin) = self.plugins.find_mut(&name) {
                    plugin.ext.hover_busy = false;
                }
                continue;
            };
            let host = host.clone();
            tasks.push(Task::perform(exchange, move |result| {
                Message::Plugin(Msg::Hovered {
                    plugin: name.clone(),
                    load,
                    host: host.clone(),
                    result: Arc::new(result),
                })
            }));
        }
        Task::batch(tasks)
    }

    /// The answer of plugin `name` to a `hover` call for `host`.
    pub(crate) fn plugin_hovered(
        &mut self,
        name: &str,
        load: u64,
        host: String,
        result: &Result<Vec<u8>, CallError>,
    ) -> Task<Message> {
        let current = load == self.plugins.generation;
        let Some(plugin) = self.plugins.find_mut(name) else {
            return Task::none();
        };
        plugin.ext.hover_busy = false;
        if !current || !plugin.may(Right::HoverHost) {
            return Task::none();
        }
        let api = plugin.installed.manifest.api;
        let card = match result {
            Ok(bytes) => match extend::parse_card(bytes, api) {
                Ok(card) => card,
                Err(error) => {
                    return self.plugin_failed(
                        name,
                        crate::plugin_app::Kind::Hover,
                        None,
                        &error.message(),
                        true,
                    )
                }
            },
            Err(error) => {
                let failure = error.is_plugin_failure();
                return self.plugin_failed(
                    name,
                    crate::plugin_app::Kind::Hover,
                    None,
                    &error.message(),
                    failure,
                );
            }
        };
        plugin.failures.record(false);
        let cards = &mut plugin.ext.cards;
        cards.insert(host, (Instant::now(), card));
        while cards.len() > MAX_CARDS {
            let oldest = cards
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(host, _)| host.clone());
            match oldest {
                Some(host) => cards.remove(&host),
                None => break,
            };
        }
        Task::none()
    }

    /// A click on button `action` of plugin `name`'s card for host name `host` in `pane` (API 5):
    /// its `card_action` call, whose answer is a command's the user started (a send asks first
    /// for a live pane, `open_panel` opens one of its sidebars). The button must be on the card
    /// Patina keeps for that host: a click on one that went meanwhile does nothing.
    pub(crate) fn plugin_card_action(
        &mut self,
        pane: PaneId,
        name: &str,
        action: String,
        host: String,
    ) -> Task<Message> {
        let host = host.to_ascii_lowercase();
        let Some(plugin) = self.plugins.find(name) else {
            return Task::none();
        };
        let known = plugin.installed.manifest.api >= 5
            && plugin.may(Right::HoverHost)
            && plugin
                .ext
                .cards
                .get(&host)
                .and_then(|(_, card)| card.as_ref())
                .is_some_and(|card| card.actions.iter().any(|button| button.id == action));
        if !known {
            self.plugins
                .record(name, Right::HoverHost, Some(pane), Outcome::Refused);
            return Task::none();
        }
        if plugin.busy {
            let text = fill(
                tr("Plugin “{plugin}” is still busy."),
                &[("plugin", plugin.title())],
            );
            self.show_toast(text);
            return Task::none();
        }
        if let Some(plugin) = self.plugins.find_mut(name) {
            plugin.busy = true;
        }
        self.call_plugin(name, Call::CardAction { action, host }, Some(pane))
    }

    /// The cards for the host name under the pointer in `pane`, if it has any.
    pub(crate) fn plugin_cards(&self, pane: PaneId) -> Option<(String, Vec<ShownCard>)> {
        let (at, host) = self.w.hover_host.as_ref()?;
        if *at != pane {
            return None;
        }
        let key = host.to_ascii_lowercase();
        let now = Instant::now();
        let cards: Vec<ShownCard> = self
            .plugins
            .list
            .iter()
            .filter(|plugin| plugin.may(Right::HoverHost))
            .filter_map(|plugin| {
                let (asked, card) = plugin.ext.cards.get(&key)?;
                let card = card.as_ref()?;
                (now.saturating_duration_since(*asked) < CARD_TTL).then(|| ShownCard {
                    plugin: plugin.title().to_owned(),
                    name: plugin.name().to_owned(),
                    card: card.clone(),
                })
            })
            .collect();
        (!cards.is_empty()).then(|| (host.clone(), cards))
    }

    /// The badges in an answer of plugin `name` (API 4, right `pane.badge`; `None`: the answer
    /// names none and the old ones stay).
    pub(crate) fn plugin_badges(&mut self, name: &str, badges: Vec<Badge>) {
        let Some(plugin) = self
            .plugins
            .find_running_mut(name)
            .filter(|plugin| plugin.may(Right::PaneBadge))
        else {
            self.plugins
                .record(name, Right::PaneBadge, None, Outcome::Refused);
            return;
        };
        if !plugin.ext.badges_limit.allow(Instant::now()) {
            self.plugins
                .record(name, Right::PaneBadge, None, Outcome::RateLimited);
            return;
        }
        plugin.ext.badges = badges;
        self.plugins
            .record(name, Right::PaneBadge, None, Outcome::Ok);
    }

    /// The header bar entries in an answer of plugin `name` (API 4, right `status.bar`).
    pub(crate) fn plugin_status_bar(&mut self, name: &str, entries: Vec<StatusEntry>) {
        let Some(plugin) = self
            .plugins
            .find_running_mut(name)
            .filter(|plugin| plugin.may(Right::StatusBar))
        else {
            self.plugins
                .record(name, Right::StatusBar, None, Outcome::Refused);
            return;
        };
        if !plugin.ext.status_limit.allow(Instant::now()) {
            self.plugins
                .record(name, Right::StatusBar, None, Outcome::RateLimited);
            return;
        }
        plugin.ext.status_bar = entries;
        self.plugins
            .record(name, Right::StatusBar, None, Outcome::Ok);
        self.sync_plugin_items(Instant::now());
    }

    /// The line plugin `name` sets for the foot of its settings page (API 5 `settings_footer`;
    /// `None` takes it away). No right: only its own page shows it, kept while it runs.
    pub(crate) fn plugin_settings_footer(
        &mut self,
        name: &str,
        footer: Option<(String, crate::plugin::ui::Color)>,
    ) {
        let Some(plugin) = self
            .plugins
            .find_running_mut(name)
            .filter(|plugin| plugin.installed.manifest.api >= 5)
        else {
            return;
        };
        if plugin.ext.settings_footer != footer {
            plugin.ext.settings_footer = footer;
            self.plugin_page_refresh();
        }
    }

    /// The badges for a pane to `host`: the plugin's title (for the tooltip) and its badge.
    pub(crate) fn pane_badges(&self, host: Option<&str>) -> Vec<(&str, &Badge)> {
        let Some(host) = host.map(str::to_ascii_lowercase) else {
            return Vec::new();
        };
        self.plugins
            .list
            .iter()
            .filter(|plugin| plugin.may(Right::PaneBadge))
            .flat_map(|plugin| {
                let title = plugin.title();
                plugin
                    .ext
                    .badges
                    .iter()
                    .filter(|badge| badge.host == host)
                    .map(move |badge| (title, badge))
            })
            .collect()
    }

    /// The pills of the badges for a pane to `host`, for its header row (`None`: none).
    pub(crate) fn pane_badges_view(
        &self,
        host: Option<&str>,
    ) -> Option<iced::Element<'_, Message>> {
        let badges = self.pane_badges(host);
        if badges.is_empty() {
            return None;
        }
        let pills = badges.into_iter().map(|(title, badge)| {
            // Masked before it is cut, so a cut name is still found.
            let text = crate::plugin::shown(
                &crate::present_view::shown(badge.text.as_str()),
                extend::MAX_BADGE_CHARS,
            );
            // API 5: a colour of its own wins over the level's.
            let kind = badge.color.map_or_else(
                || crate::plugin_display::tone_kind(badge.tone),
                crate::plugin_display::color_pill,
            );
            crate::tip::tip(
                crate::overlay::pill(&text, kind),
                fill(tr("Plugin: {plugin}"), &[("plugin", title)]),
                crate::tip::Position::Bottom,
            )
        });
        Some(
            iced::widget::row(pills)
                .spacing(crate::theme::dim::space_xs())
                .align_y(iced::Alignment::Center)
                .into(),
        )
    }

    /// The commands of the plugins that may have commands (`palette`), for the registry; the
    /// manifest's shortcut is the default chord of a command of a plugin that may have shortcuts
    /// (`shortcut`).
    fn plugin_key_commands(&self) -> Vec<PluginCommand> {
        let lang = crate::i18n::language();
        self.plugins
            .list
            .iter()
            .filter(|plugin| plugin.installed.manifest.api >= 4 && plugin.may(Right::Palette))
            .flat_map(|plugin| {
                let shortcuts = plugin.may(Right::Shortcut);
                plugin
                    .installed
                    .manifest
                    .commands
                    .iter()
                    .map(move |command| PluginCommand {
                        plugin: plugin.name().to_owned(),
                        command: command.id.clone(),
                        title: fill(
                            tr("{plugin}: {entry}"),
                            &[
                                ("plugin", plugin.title()),
                                ("entry", command.title_in(lang)),
                            ],
                        ),
                        default: command
                            .shortcut
                            .as_deref()
                            .filter(|_| shortcuts)
                            .and_then(|text| keymap::Chord::parse(text).ok()),
                    })
            })
            .collect()
    }

    /// Hands the registry the commands of the plugins (after plugins loaded or their rights
    /// changed, and after the keymap was built anew).
    pub(crate) fn sync_plugin_keys(&mut self) {
        let commands = self.plugin_key_commands();
        self.keymap.sync_plugin_commands(commands);
    }

    /// A key that is the shortcut of a plugin command: the command runs as from the palette.
    pub(crate) fn plugin_shortcut_key(
        &mut self,
        key: &iced::keyboard::Key,
        modifiers: iced::keyboard::Modifiers,
        text: Option<&str>,
    ) -> Option<Task<Message>> {
        let (id, args) = self.key_command(key, modifiers, text)?;
        id.as_str()
            .starts_with(keymap::PLUGIN_PREFIX)
            .then(|| self.run_key_command(&id, &args))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use iced::keyboard::{Key, Modifiers};

    use crate::plugin::actlog::Outcome;
    use crate::plugin::{fixtures, CallError, Caller, Right};
    use crate::plugin_app::{Kind, Msg as PluginMsg, Plugins};
    use crate::view::ViewEvent;
    use crate::{menu, App, Message};

    /// Every extension of API 4.
    const MANIFEST: &str = r#"api = 4
name = "alarms"
title = "Alarms"
version = "1"
author = "a"
description = "d"
rights = ["palette", "status", "menu.pane", "menu.selection", "menu.host", "hover.host", "pane.badge", "shortcut", "status.bar"]

[[command]]
id = "show"
title = "Show alarms"
shortcut = "ctrl+alt+j"

[[menu]]
id = "pane-alarms"
title = "Alarms of this pane"
on = "pane"

[[menu]]
id = "look-up"
title = "Look up"
on = "selection"

[[menu]]
id = "host-alarms"
title = "Alarms of this host"
on = "host"
"#;

    /// Answers nothing (the calls of these tests are never run).
    struct Silent;

    impl Caller for Silent {
        fn call(&self, _: &str, _: Vec<u8>, _: Duration) -> Result<Vec<u8>, CallError> {
            Err(CallError::Stopped)
        }
    }

    fn app_with(manifest: &str) -> App {
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with(vec![fixtures::installed_from(manifest)], Arc::new(Silent));
        app.sync_plugin_keys();
        app
    }

    fn revoke(app: &mut App, right: Right) {
        let plugin = app.plugins.find_mut("alarms").expect("installed");
        plugin.installed.grants.rights.remove(&right);
    }

    /// The labels of the plugin entries of a right click into the focused pane.
    fn right_click(app: &mut App) -> Vec<String> {
        let id = app.focused().id;
        let _ = app.update(Message::View(
            id,
            ViewEvent::ContextMenu {
                position: iced::Point::new(10.0, 20.0),
                block: None,
            },
        ));
        let state = app.w.menu.expect("the menu opens");
        let rows = menu::choices(&state, &app.keymap);
        let plugin_rows = rows
            .iter()
            .filter(|row| matches!(row, Some(menu::Message::Plugin(_))))
            .count();
        assert_eq!(plugin_rows, app.w.menu_plugins.len());
        app.w
            .menu_plugins
            .iter()
            .map(|entry| entry.label.clone())
            .collect()
    }

    fn busy(app: &App) -> bool {
        app.plugins.find("alarms").is_some_and(|plugin| plugin.busy)
    }

    #[test]
    fn menu_entries_show_with_the_plugin_name_and_only_with_their_right_and_target() {
        let mut app = app_with(MANIFEST);
        // No selection, no host: the pane entry only, named after the plugin.
        assert_eq!(right_click(&mut app), ["Alarms: Alarms of this pane"]);
        // A host name under the pointer brings the host entry.
        let id = app.focused().id;
        app.w.hover_host = Some((id, "web01".into()));
        let labels = right_click(&mut app);
        assert_eq!(labels.len(), 2, "{labels:?}");
        let host = &app.w.menu_plugins[1];
        assert_eq!(host.host.as_deref(), Some("web01"));
        assert!(
            app.w.menu_plugins[0].host.is_none(),
            "a pane entry gets no host"
        );
        // With a selection the selection entry too.
        let mut state = menu::State {
            can_copy: true,
            ..menu::State::at(iced::Point::ORIGIN)
        };
        app.finish_plugin_menu(id, &mut state);
        assert_eq!(state.plugin_entries, 3);
        // A click on the host entry calls the plugin (it is busy until the answer).
        assert_eq!(app.w.menu_plugins[2].on, crate::plugin::extend::On::Host);
        let _ = app.run_plugin_menu(2);
        assert!(busy(&app));
        let _ = app.update(Message::Plugin(PluginMsg::Reply {
            plugin: "alarms".into(),
            load: app.plugins.generation,
            kind: Kind::Menu(crate::plugin::extend::On::Host),
            pane: Some(id),
            result: Ok(br#"{"actions":[]}"#.to_vec()),
        }));
        assert!(!busy(&app));
        assert_eq!(
            fixtures::outcomes(&app, Right::MenuHost).last(),
            Some(&Outcome::Ok)
        );
        // Without a selection the selection entry calls nothing.
        app.w.menu_plugins = app.plugin_menu_entries(id, true);
        let _ = app.run_plugin_menu(1);
        assert!(!busy(&app), "nothing selected");
        // An index from nowhere does nothing.
        let _ = app.run_plugin_menu(9);
        assert!(!busy(&app));
        // Without the rights: nothing.
        for right in [Right::MenuPane, Right::MenuHost] {
            revoke(&mut app, right);
        }
        assert!(right_click(&mut app).is_empty());
        // A right taken away after the menu opened refuses the click.
        let mut app = app_with(MANIFEST);
        let _ = right_click(&mut app);
        revoke(&mut app, Right::MenuPane);
        let _ = app.run_plugin_menu(0);
        assert!(!busy(&app));
        assert_eq!(
            fixtures::outcomes(&app, Right::MenuPane).last(),
            Some(&Outcome::Refused)
        );
    }

    #[test]
    fn cards_come_once_per_host_are_cached_and_limited() {
        let mut app = app_with(MANIFEST);
        assert!(app.plugins_watch_hosts());
        let id = app.focused().id;
        let _ = app.plugin_hover(id, Some("Web01".into()));
        assert_eq!(
            fixtures::outcomes(&app, Right::HoverHost),
            [Outcome::Ok],
            "asked once"
        );
        // While it is asked, another name asks nothing.
        let _ = app.plugin_hover(id, Some("db1".into()));
        assert_eq!(fixtures::outcomes(&app, Right::HoverHost).len(), 1);
        let card = r#"{"card":{"title":"web01","lines":["2 alarms"],"level":"warning"}}"#;
        let answer = |app: &mut App, host: &str, json: &str| {
            let _ = app.update(Message::Plugin(PluginMsg::Hovered {
                plugin: "alarms".into(),
                load: app.plugins.generation,
                host: host.into(),
                result: Arc::new(Ok(json.as_bytes().to_vec())),
            }));
        };
        answer(&mut app, "web01", card);
        // Shown only in that pane, for that name, with the plugin's title.
        let _ = app.plugin_hover(id, Some("web01".into()));
        let (host, cards) = app.plugin_cards(id).expect("a card");
        assert_eq!(host, "web01");
        assert_eq!(cards[0].plugin, "Alarms");
        assert_eq!(cards[0].card.lines, ["2 alarms"]);
        assert_eq!(app.plugin_cards(crate::session::PaneId::default()), None);
        // Cached: hovering it again asks nothing.
        assert_eq!(fixtures::outcomes(&app, Right::HoverHost).len(), 1);
        let _ = app.plugin_hover(id, None);
        assert_eq!(app.plugin_cards(id), None);
        // A broken card counts as the plugin's failure.
        let _ = app.plugin_hover(id, Some("db1".into()));
        answer(&mut app, "db1", r#"{"card":{"html":"<b>"}}"#);
        assert_eq!(
            fixtures::outcomes(&app, Right::HoverHost).last(),
            Some(&Outcome::Failed)
        );
        // At most HOVER_MAX calls a minute.
        for n in 0..super::HOVER_MAX {
            let host = format!("h{n}");
            let _ = app.plugin_hover(id, Some(host.clone()));
            answer(&mut app, &host, "{}");
        }
        assert_eq!(
            fixtures::outcomes(&app, Right::HoverHost).last(),
            Some(&Outcome::RateLimited)
        );
        // The console of an SSH tunnel is never handed to plugins: no call, no host entry.
        let mut tunnel = app_with(MANIFEST);
        let id = tunnel.focused().id;
        tunnel.pane_mut(id).unwrap().tunnel = Some("db".into());
        let _ = tunnel.plugin_hover(id, Some("web01".into()));
        assert!(fixtures::outcomes(&tunnel, Right::HoverHost).is_empty());
        assert_eq!(tunnel.w.hover_host, None);
        // Without the right: no card, no call.
        revoke(&mut app, Right::HoverHost);
        let _ = app.plugin_hover(id, Some("web01".into()));
        assert_eq!(app.plugin_cards(id), None);
    }

    /// API 5: cards with buttons, `open_panel` and the settings footer.
    const FIVE: &str = r#"api = 5
name = "alarms"
title = "Alarms"
version = "1"
author = "a"
description = "d"
rights = ["palette", "status", "hover.host", "panel"]

[[command]]
id = "show"
title = "Show alarms"

[[panel]]
id = "alarms"
title = "Alarms"
"#;

    fn reply_to(app: &mut App, kind: Kind, json: &str) {
        let pane = Some(app.focused().id);
        let _ = app.update(Message::Plugin(PluginMsg::Reply {
            plugin: "alarms".into(),
            load: app.plugins.generation,
            kind,
            pane,
            result: Ok(json.as_bytes().to_vec()),
        }));
    }

    fn sidebar(app: &App) -> Option<(String, String)> {
        app.w
            .plugin_panel
            .open
            .as_ref()
            .map(|open| (open.plugin.clone(), open.panel.clone()))
    }

    #[test]
    fn a_button_of_a_card_calls_its_plugin_and_may_open_its_sidebar() {
        let mut app = app_with(FIVE);
        let id = app.focused().id;
        let _ = app.plugin_hover(id, Some("web01".into()));
        let _ = app.update(Message::Plugin(PluginMsg::Hovered {
            plugin: "alarms".into(),
            load: app.plugins.generation,
            host: "web01".into(),
            result: Arc::new(Ok(br#"{"card":{"title":"web01","color":"orange","actions":[{"id":"open","label":"Open"}]}}"#.to_vec())),
        }));
        let (_, cards) = app.plugin_cards(id).expect("a card");
        assert_eq!(cards[0].name, "alarms");
        assert_eq!(cards[0].card.actions[0].id, "open");
        // A button the card does not have calls nothing.
        let _ = app.update(Message::View(
            id,
            ViewEvent::CardAction {
                plugin: "alarms".into(),
                action: "gone".into(),
                host: "web01".into(),
            },
        ));
        assert!(!busy(&app));
        assert_eq!(
            fixtures::outcomes(&app, Right::HoverHost).last(),
            Some(&Outcome::Refused)
        );
        // Its own button: the plugin is called (busy until the answer).
        let _ = app.update(Message::View(
            id,
            ViewEvent::CardAction {
                plugin: "alarms".into(),
                action: "open".into(),
                host: "WEB01".into(),
            },
        ));
        assert!(busy(&app));
        // Answered with `open_panel`: its sidebar opens.
        reply_to(
            &mut app,
            Kind::CardAction,
            r#"{"actions":[{"open_panel":{"id":"alarms"}}]}"#,
        );
        assert!(!busy(&app));
        assert_eq!(sidebar(&app), Some(("alarms".into(), "alarms".into())));
        assert_eq!(
            fixtures::outcomes(&app, Right::HoverHost).last(),
            Some(&Outcome::Ok)
        );
    }

    #[test]
    fn open_panel_needs_an_answer_the_user_started_and_a_declared_sidebar() {
        // A palette command (or its shortcut) and a menu entry may open it.
        for kind in [Kind::Command, Kind::Menu(crate::plugin::extend::On::Pane)] {
            let mut app = app_with(FIVE);
            reply_to(
                &mut app,
                kind,
                r#"{"actions":[{"open_panel":{"id":"alarms"}}]}"#,
            );
            assert_eq!(
                sidebar(&app),
                Some(("alarms".into(), "alarms".into())),
                "{kind:?}"
            );
        }
        // A sidebar the manifest does not declare refuses the whole answer.
        let mut app = app_with(FIVE);
        reply_to(
            &mut app,
            Kind::Command,
            r#"{"actions":[{"settings_footer":{"text":"x"}},{"open_panel":{"id":"other"}}]}"#,
        );
        assert_eq!(sidebar(&app), None);
        assert_eq!(
            fixtures::outcomes(&app, Right::Palette).last(),
            Some(&Outcome::Failed)
        );
        assert!(app
            .plugins
            .find("alarms")
            .unwrap()
            .ext
            .settings_footer
            .is_none());
        // A background answer never opens one.
        let mut app = app_with(FIVE);
        reply_to(
            &mut app,
            Kind::Status,
            r#"{"actions":[{"open_panel":{"id":"alarms"}}]}"#,
        );
        assert_eq!(sidebar(&app), None);
        assert_eq!(
            fixtures::outcomes(&app, Right::Status).last(),
            Some(&Outcome::Failed)
        );
    }

    #[test]
    fn the_settings_footer_is_kept_until_changed_or_taken_away() {
        let mut app = app_with(FIVE);
        let footer = |app: &App| {
            app.plugins
                .find("alarms")
                .unwrap()
                .ext
                .settings_footer
                .clone()
        };
        reply_to(
            &mut app,
            Kind::Status,
            r#"{"actions":[{"settings_footer":{"text":"last fetch 12:00","color":"success"}}]}"#,
        );
        assert_eq!(
            footer(&app),
            Some(("last fetch 12:00".into(), crate::plugin::ui::Color::Success))
        );
        let rows = app.plugin_snapshot().rows;
        assert_eq!(rows[0].footer, footer(&app));
        assert_eq!(rows[0].panels, [("alarms".to_owned(), "Alarms".to_owned())]);
        // An answer without it keeps it; null takes it away.
        reply_to(&mut app, Kind::Command, r#"{"actions":[]}"#);
        assert!(footer(&app).is_some());
        reply_to(
            &mut app,
            Kind::Timer,
            r#"{"actions":[{"settings_footer":null}]}"#,
        );
        assert_eq!(footer(&app), None);
        // A broken one refuses the answer.
        reply_to(
            &mut app,
            Kind::Status,
            r#"{"actions":[{"settings_footer":{"text":"x","color":"pink"}}]}"#,
        );
        assert_eq!(footer(&app), None);
        assert_eq!(
            fixtures::outcomes(&app, Right::Status).last(),
            Some(&Outcome::Failed)
        );
    }

    #[test]
    fn an_api_four_plugin_gets_nothing_of_api_five() {
        let four = FIVE.replace("api = 5", "api = 4");
        let mut app = app_with(&four);
        reply_to(
            &mut app,
            Kind::Command,
            r#"{"actions":[{"open_panel":{"id":"alarms"}}]}"#,
        );
        assert_eq!(sidebar(&app), None);
        assert_eq!(
            fixtures::outcomes(&app, Right::Palette).last(),
            Some(&Outcome::Failed)
        );
        reply_to(
            &mut app,
            Kind::Status,
            r#"{"actions":[{"settings_footer":{"text":"x"}}]}"#,
        );
        assert!(app
            .plugins
            .find("alarms")
            .unwrap()
            .ext
            .settings_footer
            .is_none());
        // A card with buttons or a colour is refused as before: no card, no button to click.
        let id = app.focused().id;
        let _ = app.plugin_hover(id, Some("web01".into()));
        let _ = app.update(Message::Plugin(PluginMsg::Hovered {
            plugin: "alarms".into(),
            load: app.plugins.generation,
            host: "web01".into(),
            result: Arc::new(Ok(
                br#"{"card":{"title":"web01","actions":[{"id":"open","label":"Open"}]}}"#.to_vec(),
            )),
        }));
        assert_eq!(app.plugin_cards(id), None);
        let _ = app.plugin_card_action(id, "alarms", "open".into(), "web01".into());
        assert!(!busy(&app));
    }

    #[test]
    fn badges_go_to_the_panes_of_the_hosts_they_name() {
        let mut app = app_with(MANIFEST);
        let status = |app: &mut App, json: &str| {
            let _ = app.update(Message::Plugin(PluginMsg::Reply {
                plugin: "alarms".into(),
                load: app.plugins.generation,
                kind: Kind::Status,
                pane: None,
                result: Ok(json.as_bytes().to_vec()),
            }));
        };
        status(
            &mut app,
            r#"{"pane_badges":[{"host":"web01","text":"2 alarms","level":"error"}]}"#,
        );
        let badges = app.pane_badges(Some("WEB01"));
        assert_eq!(badges.len(), 1);
        assert_eq!(badges[0].0, "Alarms");
        assert!(app.pane_badges(Some("db1")).is_empty());
        assert!(app.pane_badges(None).is_empty());
        assert!(app.pane_badges_view(Some("web01")).is_some());
        // An answer without badges keeps them; an empty list takes them away.
        status(&mut app, r#"{"actions":[]}"#);
        assert_eq!(app.pane_badges(Some("web01")).len(), 1);
        // Without the right they are not shown and new ones are refused.
        revoke(&mut app, Right::PaneBadge);
        assert!(app.pane_badges(Some("web01")).is_empty());
        status(&mut app, r#"{"pane_badges":[]}"#);
        assert_eq!(
            fixtures::outcomes(&app, Right::PaneBadge).last(),
            Some(&Outcome::Refused)
        );
    }

    fn reply(app: &mut App, json: &str) {
        let _ = app.update(Message::Plugin(PluginMsg::Reply {
            plugin: "alarms".into(),
            load: app.plugins.generation,
            kind: Kind::Status,
            pane: None,
            result: Ok(json.as_bytes().to_vec()),
        }));
    }

    fn bar_texts(app: &App) -> Vec<String> {
        app.w
            .plugin_items
            .iter()
            .map(crate::plugin_display::item_label)
            .collect()
    }

    #[test]
    fn header_bar_entries_need_their_right_are_limited_and_can_be_hidden() {
        let mut app = app_with(MANIFEST);
        assert!(!app.settings.meter.enabled, "the meter itself stays off");
        reply(
            &mut app,
            r#"{"status_bar":[{"text":"3 open alarms on the night shift","level":"warning","tip":"Open alarms"},{"text":"ok"}]}"#,
        );
        assert_eq!(bar_texts(&app), ["3 open alarms on the ni…", "ok"]);
        let item = &app.w.plugin_items[0];
        assert_eq!(item.tone, crate::plugin::display::Tone::Warning);
        assert!(!item.clickable);
        assert_eq!(
            crate::plugin_display::item_tip(item),
            "Plugin: Alarms\nOpen alarms"
        );
        // Beside its header element of API 3.
        reply(&mut app, r#"{"actions":[{"header":{"text":"7"}}]}"#);
        assert_eq!(bar_texts(&app), ["7", "3 open alarms on the ni…", "ok"]);
        // A third entry refuses the answer; the old ones stay.
        reply(
            &mut app,
            r#"{"status_bar":[{"text":"a"},{"text":"b"},{"text":"c"}]}"#,
        );
        assert_eq!(app.w.plugin_items.len(), 3);
        reply(&mut app, r#"{"status_bar":[{"text":"b"}]}"#);
        assert_eq!(bar_texts(&app), ["7", "b"]);
        // At most two updates a second: with the limit used up, an update is refused.
        let plugin = app.plugins.find_mut("alarms").expect("installed");
        while plugin.ext.status_limit.allow(std::time::Instant::now()) {}
        reply(&mut app, r#"{"status_bar":[{"text":"c"}]}"#);
        assert_eq!(
            fixtures::outcomes(&app, Right::StatusBar).last(),
            Some(&Outcome::RateLimited)
        );
        assert_eq!(bar_texts(&app), ["7", "b"]);
        // Hidden in the meter settings: gone, the header element stays.
        let mut settings = app.settings.clone();
        settings.meter.hidden_plugins = vec!["alarms".into()];
        app.settings = settings;
        app.sync_plugin_items(std::time::Instant::now());
        assert_eq!(bar_texts(&app), ["7"]);
        app.settings.meter.hidden_plugins.clear();
        app.sync_plugin_items(std::time::Instant::now());
        assert_eq!(bar_texts(&app), ["7", "b"]);
        // Without the right: not shown, new ones refused.
        revoke(&mut app, Right::StatusBar);
        app.sync_plugin_items(std::time::Instant::now());
        assert_eq!(bar_texts(&app), ["7"]);
        reply(&mut app, r#"{"status_bar":[{"text":"x"}]}"#);
        assert_eq!(
            fixtures::outcomes(&app, Right::StatusBar).last(),
            Some(&Outcome::Refused)
        );
        assert_eq!(bar_texts(&app), ["7"]);
    }

    #[test]
    fn a_command_shortcut_runs_the_command_only_with_its_rights() {
        let mut app = app_with(MANIFEST);
        assert_eq!(app.keymap.plugin_commands().len(), 1);
        let key = Key::Character("j".into());
        let mods = Modifiers::CTRL | Modifiers::ALT;
        assert!(app.plugin_shortcut_key(&key, mods, None).is_some());
        assert!(busy(&app), "the command runs");
        // A rebuilt keymap knows it again.
        let keys = app.settings.keys.clone();
        let _ = app.rebuild_keymap(&keys);
        assert_eq!(app.keymap.plugin_commands().len(), 1);
        revoke(&mut app, Right::Shortcut);
        app.sync_plugin_keys();
        assert!(app
            .keymap
            .plugin_commands()
            .iter()
            .all(|command| command.default.is_none()));
        assert!(app.plugin_shortcut_key(&key, mods, None).is_none());
    }

    /// Mandatory: an API 3 plugin runs as before and gets none of it (nor can it ask for
    /// `status.bar`: the manifest is refused).
    #[test]
    fn an_api_three_plugin_gets_nothing_of_api_four() {
        let three = "api = 3\nname = \"alarms\"\ntitle = \"Alarms\"\nversion = \"1\"\nauthor = \"a\"\ndescription = \"d\"\nrights = [\"palette\", \"status\"]\n\n[[command]]\nid = \"show\"\ntitle = \"Show alarms\"\n";
        let mut app = app_with(three);
        assert!(!app.plugins_watch_hosts());
        assert!(right_click(&mut app).is_empty());
        assert!(app.keymap.plugin_commands().is_empty());
        // Its answers are read as before: `pane_badges` is no key of API 3.
        let _ = app.update(Message::Plugin(PluginMsg::Reply {
            plugin: "alarms".into(),
            load: app.plugins.generation,
            kind: Kind::Status,
            pane: None,
            result: Ok(br#"{"pane_badges":[{"host":"web01","text":"x"}],"status_bar":[{"text":"y"}],"actions":[{"header":{"text":"3"}}]}"#.to_vec()),
        }));
        assert!(app.pane_badges(Some("web01")).is_empty());
        assert_eq!(
            app.w.plugin_items.len(),
            1,
            "the header element still shows"
        );
        // A command runs as before.
        let _ = app.run_plugin_command("alarms", "show");
        assert!(busy(&app));
    }
}
