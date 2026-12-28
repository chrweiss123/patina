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
use crate::plugin::actlog::Outcome;
use crate::plugin::api::Call;
use crate::plugin::extend::{self, Badge, Card, On};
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

/// A card as a pane draws it: the plugin's title and its card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ShownCard {
    pub(crate) plugin: String,
    pub(crate) card: Card,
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
}

impl Default for PluginExt {
    fn default() -> Self {
        Self {
            hover_limit: RateLimit::new(HOVER_MAX, Duration::from_secs(60)),
            hover_busy: false,
            cards: BTreeMap::new(),
            badges_limit: RateLimit::new(BADGES_MAX, Duration::from_secs(1)),
            badges: Vec::new(),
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
        // The console of an SSH tunnel is never handed to plugins (as rules leave it out).
        if found.is_tunnel() {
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
        let card = match result {
            Ok(bytes) => match extend::parse_card(bytes) {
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
    pub(crate) fn pane_badges_view(&self, host: Option<&str>) -> Option<iced::Element<'_, Message>> {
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
            crate::tip::tip(
                crate::overlay::pill(&text, crate::plugin_display::tone_kind(badge.tone)),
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
}
