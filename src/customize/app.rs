// SPDX-License-Identifier: GPL-3.0-or-later
//! Customise mode in the app: the stored layout (`bars.toml`), the items that exist now (those of
//! the modules that are on and of the running plugins), the four bars drawn from both, and the
//! mode itself as a state of the window.

use std::path::PathBuf;

use iced::keyboard::{key::Named, Key, Modifiers};
use iced::widget::{container, row};
use iced::{Element, Length, Task};
use patina_docks::{ActiveContributions, Bar, BarItem, ItemContent, ItemRef, Owned};

use super::docks;
use super::items::{self, Core};
use super::{Ctx, DockRow, Entry, Msg, Nav, PluginCard, State};
use crate::bars_store::{self, Place, Side, Stored};
use crate::i18n::{fill, tr};
use crate::panename::HeaderItem;
use crate::plugin_app::view::{pill, BarView};
use crate::theme::{dim, PillKind};
use crate::titlebar::TopEntry;
use crate::{App, Message, Pane, Win};

/// The stored layout and what it is laid over.
pub struct BarsApp {
    pub stored: Stored,
    path: Option<PathBuf>,
    /// The bar items that exist now: the built-in ones of the modules that are on, and the
    /// plugins' (rebuilt by [`App::bars_refresh`]).
    pub active: ActiveContributions,
    /// The plugins' `generation` that `active` was built from.
    seen: u64,
    notices: Vec<String>,
}

impl BarsApp {
    /// The layout in `path` (`bars.toml` beside the config file); `None`: no file (tests).
    pub fn open(path: Option<PathBuf>) -> BarsApp {
        let mut app = BarsApp {
            stored: Stored::default(),
            path,
            active: ActiveContributions::default(),
            seen: 0,
            notices: Vec::new(),
        };
        if let Some(path) = &app.path {
            let read = bars_store::load(path);
            if read.unusable {
                app.notices.push(
                    tr("bars.toml could not be read; it was kept as bars.toml.broken. Patina starts with the default bars.")
                        .to_owned(),
                );
            } else if read.dropped > 0 {
                app.notices.push(fill(
                    tr("{count} entries of bars.toml were not taken over."),
                    &[("count", &read.dropped.to_string())],
                ));
            }
            app.stored = read.stored;
        }
        app
    }

    pub fn notices(&self) -> &[String] {
        &self.notices
    }

    /// Keeps the stored state; false when the file could not be written.
    pub fn save(&self) -> bool {
        match &self.path {
            Some(path) => match bars_store::save(path, &self.stored) {
                Ok(()) => true,
                Err(error) => {
                    log::warn!("bars.toml was not saved: {error}");
                    false
                }
            },
            None => true,
        }
    }

    /// The edge the user chose for a sidebar view, if they did (and did not make it a pane or tab).
    pub fn side_of(&self, view: &str) -> Option<Side> {
        self.stored.docks.get(view).and_then(|p| p.side())
    }

    /// The place the user chose for a sidebar view, if they did.
    pub fn place_of(&self, view: &str) -> Option<Place> {
        self.stored.docks.get(view).copied()
    }
}

/// The role of an item: the colour a badge names, or the warning colour of the host badges.
fn tone_of(owned: &Owned<BarItem>) -> Option<String> {
    match &owned.value.content {
        ItemContent::Badge { color, .. } => Some(color.clone()),
        _ if items::core_of(owned.owner.as_str(), &owned.value.id) == Some(Core::HostBadges) => {
            Some("orange".to_owned())
        }
        _ => None,
    }
}

/// The name of the dock point behind a right, as the cards of the Modules panel list it (keys of
/// the i18n tables).
fn point_name(right: &str) -> Option<&'static str> {
    Some(match right {
        "dock.sidebar" => "Sidebar",
        "dock.pane" => "Own pane type",
        "dock.pane.header" => "Pane header",
        "dock.pane.footer" => "Pane footer",
        "dock.mark" => "Text mark",
        "dock.hover" => "Hover card",
        "dock.menu" => "Pane menu",
        "dock.command" => "Commands",
        "dock.topbar" => "Head bar",
        "dock.statusbar" => "Status bar",
        _ => return None,
    })
}

fn pill_of(id: &str, text: String, tip: String, kind: PillKind) -> BarView {
    BarView {
        plugin: String::new(),
        id: id.to_owned(),
        text,
        tip,
        kind,
        command: None,
        tree: None,
        agent: None,
        icon: None,
    }
}

impl App {
    /// Rebuilds the items that exist (a module went on or off, a plugin came or went) and what
    /// the head bar draws from them.
    pub(crate) fn bars_refresh(&mut self) {
        let mut active = ActiveContributions::default();
        items::add_to(&mut active, |owner| self.modules.is_enabled(owner));
        let plugins = &self.plugins.active;
        active.top_items.extend(plugins.top_items.iter().cloned());
        active
            .header_items
            .extend(plugins.header_items.iter().cloned());
        active
            .footer_items
            .extend(plugins.footer_items.iter().cloned());
        active
            .status_items
            .extend(plugins.status_items.iter().cloned());
        active.views = plugins.views.clone();
        for list in [
            &mut active.top_items,
            &mut active.header_items,
            &mut active.footer_items,
            &mut active.status_items,
        ] {
            list.sort_by(|x, y| {
                (x.value.order, &x.owner, &x.value.id).cmp(&(y.value.order, &y.owner, &y.value.id))
            });
        }
        self.bars.active = active;
        self.bars.seen = self.plugins.generation;
        self.bars_flags();
    }

    /// The plugins changed what they add since the items were collected.
    pub(crate) fn bars_stale(&self) -> bool {
        self.bars.seen != self.plugins.generation
    }

    /// Tells the head bar which of its buttons are placed (and their module is on), and the pane
    /// header which of its items are. A pane header whose items all went needs no row: the panes
    /// whose row appears or goes are fitted to the new height.
    pub(crate) fn bars_flags(&mut self) {
        let before = HeaderItem::set_placed(&self.header_order());
        if before != crate::panename::hidden_mask() {
            self.refit_strips(before);
        }
        crate::titlebar::set_presentation_button(
            self.modules.is_enabled("presentation") && self.bars_placed(Core::Presentation),
        );
        crate::titlebar::set_broadcast_button(
            self.modules.is_enabled("broadcast") && self.bars_placed(Core::Broadcast),
        );
    }

    /// The items of `bar` in the user's order, where they apply and their module is on.
    fn bar_items(&self, bar: Bar) -> Vec<&Owned<BarItem>> {
        self.bars
            .active
            .visible_items(bar, &self.bars.stored.layout, &self.plugin_when_context())
    }

    /// The same for `pane`: `applies` sees that pane, not the focused one (a header of a pane
    /// that is not focused follows its own host).
    pub(crate) fn bar_items_of(&self, bar: Bar, pane: Option<&Pane>) -> Vec<&Owned<BarItem>> {
        let Some(pane) = pane else {
            return self.bar_items(bar);
        };
        self.bars.active.visible_items(
            bar,
            &self.bars.stored.layout,
            &self.plugin_when_context_of(pane),
        )
    }

    /// Whether the built-in item is in its bar now.
    pub(crate) fn bars_placed(&self, core: Core) -> bool {
        let r = items::item_ref(core);
        self.bars
            .active
            .visible_items(
                self.bars
                    .active
                    .item(&r)
                    .map_or(Bar::TopBar, |i| i.value.bar),
                &self.bars.stored.layout,
                &patina_when::Context::default(),
            )
            .iter()
            .any(|i| i.owner == r.owner && i.value.id == r.item)
    }

    /// What stands in the head bar, in order; plugin items by their place in `win.plugin_top`.
    pub(crate) fn top_entries(&self, win: &Win) -> Vec<TopEntry> {
        self.bar_items(Bar::TopBar)
            .into_iter()
            .filter_map(|owned| {
                if let Some(plugin) = owned.owner.as_str().strip_prefix("plugin.") {
                    let at = win
                        .plugin_top
                        .iter()
                        .position(|v| v.plugin == plugin && v.id == owned.value.id)?;
                    return Some(TopEntry::Plugin(at));
                }
                Some(
                    match items::core_of(owned.owner.as_str(), &owned.value.id)? {
                        Core::Tunnels => TopEntry::Tunnels,
                        Core::Automatic => TopEntry::Automatic,
                        Core::Search => TopEntry::Search,
                        Core::Meter => TopEntry::Meter,
                        Core::Presentation => TopEntry::Presentation,
                        Core::Broadcast => TopEntry::Broadcast,
                        Core::Clock => TopEntry::Clock,
                        _ => return None,
                    },
                )
            })
            .collect()
    }

    /// The pane header's own items (user and host, Git, badges, note) in the user's order.
    pub(crate) fn header_order(&self) -> Vec<HeaderItem> {
        self.bar_items(Bar::PaneHeader)
            .into_iter()
            .filter_map(
                |owned| match items::core_of(owned.owner.as_str(), &owned.value.id)? {
                    Core::UserHost => Some(HeaderItem::UserHost),
                    Core::Git => Some(HeaderItem::Git),
                    Core::HostBadges => Some(HeaderItem::Badges),
                    Core::HostNote => Some(HeaderItem::Note),
                    _ => None,
                },
            )
            .collect()
    }

    /// A built-in status or footer item as a pill, `None` when there is nothing to say now.
    fn core_view(&self, core: Core, win: &Win, pane: Option<&Pane>) -> Option<BarView> {
        let id = items::item_ref(core).item;
        match core {
            Core::PaneSize => {
                let size = pane.unwrap_or_else(|| win.focused()).session.window_size();
                let text = format!("{}×{}", size.num_cols, size.num_lines);
                Some(pill_of(
                    &id,
                    text,
                    tr("Size of the pane in characters").to_owned(),
                    PillKind::Neutral,
                ))
            }
            Core::BroadcastTargets => {
                let ring = win.tab().ring()?;
                let members: Vec<&Pane> = self.ring_members(ring).collect();
                let targets = members
                    .iter()
                    .filter(|p| !p.broadcast_excluded && p.status.is_running())
                    .count();
                let text = fill(
                    tr("Broadcast: {targets} of {total} panes"),
                    &[
                        ("targets", &targets.to_string()),
                        ("total", &members.len().to_string()),
                    ],
                );
                Some(pill_of(
                    &id,
                    text,
                    tr("Panes the next input reaches").to_owned(),
                    PillKind::Copper,
                ))
            }
            Core::TunnelsRunning => {
                let pill = self.tunnel_pill()?;
                let text = fill(
                    tr("Tunnels {active} of {total}"),
                    &[
                        ("active", &pill.active.to_string()),
                        ("total", &pill.total.to_string()),
                    ],
                );
                let kind = if pill.alert {
                    PillKind::Live
                } else if pill.active > 0 {
                    PillKind::Success
                } else {
                    PillKind::Neutral
                };
                Some(pill_of(
                    &id,
                    text,
                    tr("SSH tunnels that run").to_owned(),
                    kind,
                ))
            }
            Core::AiAgent => self.agent_status_item(&id, win),
            Core::ClockStatus => Some(pill_of(
                &id,
                self.clock_text(),
                tr("Time of the clock in the performance meter").to_owned(),
                PillKind::Neutral,
            )),
            Core::SecretsState => {
                // The vault counts: "locked" must never be shown while its entries are open.
                let open = self.secrets.is_unlocked() || self.secret_sources.any_open();
                let left_minutes = self.secrets.status(&self.secret_rules()).minutes_left;
                let left = left_minutes.map(|minutes| minutes.to_string());
                let waiting = self.secrets_pending().len();
                let label = match (open, left, waiting) {
                    (true, Some(minutes), _) => {
                        fill(tr("Secrets open · {minutes} min"), &[("minutes", &minutes)])
                    }
                    (true, None, _) => tr("Secrets open").to_owned(),
                    (false, _, 0) => tr("Secrets locked").to_owned(),
                    (false, _, count) => fill(
                        tr("Secrets locked · {count} waiting"),
                        &[("count", &count.to_string())],
                    ),
                };
                let tip = match (open, left_minutes) {
                    (true, Some(minutes)) => fill(
                        tr("The vault is open and locks itself in {minutes} min. Click to open the Secrets page."),
                        &[("minutes", &minutes.to_string())],
                    ),
                    (true, None) => tr("The vault is open. Click to open the Secrets page.").to_owned(),
                    (false, _) => tr("The vault is locked. Click to unlock it on the Secrets page.").to_owned(),
                };
                let mut view = pill_of(
                    &id,
                    label,
                    tip,
                    if !open || waiting > 0 {
                        PillKind::Orange
                    } else {
                        PillKind::Success
                    },
                );
                view.icon = Some(if open {
                    crate::ui::Name::Unlock
                } else {
                    crate::ui::Name::Lock
                });
                Some(view)
            }
            _ => None,
        }
    }

    /// The time the clock items show: "14:05" in the zone the meter's clock is set to.
    pub(crate) fn clock_text(&self) -> String {
        let unix = crate::clock::now_secs();
        crate::clock::fmt_hm(unix, self.settings.meter.clock.offset(unix))
    }

    /// One bar of the window as a row of pills: the built-in items and the plugins', in the
    /// user's order. `None` when nothing is shown. Head bar and the pane header's own items are
    /// drawn by `titlebar` and `panename`.
    pub(crate) fn bar_row<'a>(
        &'a self,
        bar: Bar,
        win: &Win,
        pane: Option<&Pane>,
        plugins_only: bool,
    ) -> Option<Element<'a, Message>> {
        let views: Vec<BarView> = self
            .bar_items_of(bar, pane)
            .into_iter()
            .filter_map(|owned| {
                if owned.owner.as_str().starts_with("plugin.") {
                    return self.plugin_item_view(owned);
                }
                let core = items::core_of(owned.owner.as_str(), &owned.value.id)
                    .filter(|_| !plugins_only)?;
                self.core_view(core, win, pane)
            })
            .take(crate::plugin_app::view::MAX_BAR_ITEMS)
            .collect();
        if views.is_empty() {
            return None;
        }
        Some(
            row(views.iter().map(|item| {
                // A view item shows its whole view.
                if let Some((key, state)) = item
                    .tree
                    .as_ref()
                    .and_then(|key| Some((key, self.plugins.trees.get(key)?)))
                {
                    let key = key.clone();
                    let tree = crate::plugin_app::view::item_tree(state).map(move |msg| {
                        Message::Plugin(crate::plugin_app::Msg::Ui {
                            key: key.clone(),
                            msg,
                        })
                    });
                    return crate::tip::tip(tree, item.tip.clone(), crate::tip::Position::Bottom);
                }
                if let Some(msg) = &item.agent {
                    return pill(
                        item,
                        Some(Message::Sidebar(crate::sidebar::Msg::Agent(msg.clone()))),
                    );
                }
                let press = if item.plugin.is_empty() {
                    // The lock of the vault opens the Secrets page.
                    (item.id == items::item_ref(Core::SecretsState).item).then(|| {
                        Message::Secrets(crate::modules::secrets::app::Msg::Bar(
                            crate::modules::secrets::vaultui::lock::bar::BarMsg::OpenPage,
                        ))
                    })
                } else {
                    Some(Message::Title(crate::titlebar::Event::PluginItem {
                        plugin: item.plugin.clone(),
                        command: item.command.clone(),
                    }))
                };
                pill(item, press)
            }))
            .spacing(dim::bar_gap())
            .align_y(iced::Alignment::Center)
            .into(),
        )
    }

    /// The status bar at the bottom of the window, `None` without items.
    pub(crate) fn status_bar<'a>(&'a self, win: &Win) -> Option<Element<'a, Message>> {
        let row = self.bar_row(Bar::StatusBar, win, None, false)?;
        Some(
            container(row)
                .padding([dim::space_xs(), dim::space_m()])
                .width(Length::Fill)
                .into(),
        )
    }

    // ---- the mode ----

    /// The text of an item in the shown language.
    fn item_title(&self, owned: &Owned<BarItem>) -> String {
        let id = owned.value.title.as_str();
        match owned.owner.as_str().strip_prefix("plugin.") {
            Some(plugin) => self.plugins.text(plugin, id),
            None => match items::title_of(owned.owner.as_str(), &owned.value.id) {
                Some(english) => tr(english).to_owned(),
                None => self.modules.shown(&owned.owner, &owned.value.title),
            },
        }
    }

    /// Every item that exists now, with the texts the list shows.
    fn customize_entries(&self) -> Vec<Entry> {
        let mut out = Vec::new();
        for bar in Bar::ALL {
            for owned in self.bars.active.bar_items(bar) {
                let owner = owned.owner.as_str();
                let (group, rank) = match owner.strip_prefix("plugin.") {
                    Some(plugin) => (self.plugin_title(plugin), 2),
                    None if owner == "core" => (tr("Patina").to_owned(), 0),
                    None => (self.modules.title_of(&owned.owner), 1),
                };
                out.push(Entry {
                    r: ItemRef {
                        owner: owned.owner.clone(),
                        item: owned.value.id.clone(),
                    },
                    bar,
                    title: self.present_text(self.item_title(owned)),
                    group: self.present_text(group),
                    rank,
                    tone: tone_of(owned),
                });
            }
        }
        out
    }

    /// The sidebar views, the panels of Patina and the plugins', with the place they stand at.
    fn customize_docks(&self) -> Vec<DockRow> {
        let built_in = docks::BUILTIN
            .iter()
            .filter(|b| b.module.is_empty() || self.modules.is_enabled(b.module))
            .map(|b| DockRow {
                view: b.view.to_owned(),
                title: self.present_text(tr(b.title).to_owned()),
                place: self
                    .bars
                    .place_of(b.view)
                    .map_or(Place::from(b.default_side), |p| {
                        if p.side().is_some() {
                            p
                        } else {
                            Place::from(b.default_side)
                        }
                    }),
                built_in: true,
            });
        let plugins = self.plugins.active.views.iter().filter_map(|v| {
            let plugin = v.owner.as_str().strip_prefix("plugin.")?;
            let view = v.value.id.0.clone();
            let place = self.bars.place_of(&view).unwrap_or(
                if v.value.default_dock == patina_ids::DockId::LEFT {
                    Place::Left
                } else {
                    Place::Right
                },
            );
            let title = fill(
                tr("{plugin}: {view}"),
                &[
                    ("plugin", &self.plugin_title(plugin)),
                    ("view", &self.plugins.text(plugin, v.value.title.as_str())),
                ],
            );
            Some(DockRow {
                view,
                title: self.present_text(title),
                place,
                built_in: false,
            })
        });
        built_in.chain(plugins).collect()
    }

    /// The plugins that are on, with what they use of the dock points.
    fn customize_plugins(&self) -> Vec<PluginCard> {
        self.plugins
            .list
            .iter()
            .filter(|p| p.installed.enabled())
            .map(|p| {
                let manifest = &p.installed.package.manifest;
                PluginCard {
                    name: self.present_text(crate::plugin::shown(&manifest.name, 60)),
                    api: crate::plugin::manifest::API,
                    kind: match manifest.entry {
                        crate::plugin::manifest::Entry::Component(_) => "WASM",
                        crate::plugin::manifest::Entry::Script(_) => "Lua",
                    }
                    .to_owned(),
                    points: manifest
                        .docks
                        .used()
                        .into_iter()
                        .filter_map(|(right, _)| point_name(right))
                        .collect(),
                }
            })
            .collect()
    }

    /// Hands the texts, the layout and the Modules page their current state.
    pub(crate) fn customize_sync(&mut self) {
        let entries = self.customize_entries();
        let docks = self.customize_docks();
        let rows = self.modules.rows();
        let plugins = self.customize_plugins();
        if let Some(state) = self.w.customize.as_mut() {
            state.entries = entries;
            state.docks = docks;
            state.plugins = plugins;
            state.modules.set_rows(rows);
            state.refresh(&Ctx {
                stored: &mut self.bars.stored,
                active: &self.bars.active,
            });
        }
    }

    /// Enters customise mode (`ui.customize`).
    pub(crate) fn customize_open(&mut self) -> Task<Message> {
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.palette = None;
        self.w.customize = Some(State::default());
        self.customize_sync();
        crate::focus::release_text()
    }

    pub(crate) fn customize_message(&mut self, msg: Msg) -> Task<Message> {
        if matches!(msg, Msg::DragWindow) {
            return self.update(Message::Title(crate::titlebar::Event::BarPress));
        }
        let Some(mut state) = self.w.customize.take() else {
            return Task::none();
        };
        let outcome = state.update(
            msg,
            &mut Ctx {
                stored: &mut self.bars.stored,
                active: &self.bars.active,
            },
        );
        self.w.customize = (!outcome.done).then_some(state);
        let mut task = Task::none();
        if outcome.changed {
            self.bars_changed();
        }
        if let Some(crate::modules::page::Request::Switch { id, on }) = outcome.request {
            task = self.switch_module(&id, on);
        }
        self.customize_sync();
        task
    }

    /// The pane header's items changed (`before` was the mask of the hidden ones): the panes whose
    /// header row appeared or went away follow with their size.
    fn refit_strips(&mut self, before: u8) {
        let now = crate::panename::hidden_mask();
        let metrics = self.metrics;
        for tab in crate::all_tabs_mut(&mut self.w, &mut self.parked) {
            let maximised = tab.panes.maximized();
            for (handle, pane) in tab.panes.iter_mut() {
                let shown = maximised == Some(handle);
                crate::panename::restore_hidden(before);
                let had = pane.has_strip(shown);
                crate::panename::restore_hidden(now);
                if had != pane.has_strip(shown) {
                    pane.strip_changed(had, shown, metrics);
                }
            }
        }
    }

    /// The layout changed: keep it, draw the bars from it.
    pub(crate) fn bars_changed(&mut self) {
        self.docks_settle();
        if !self.bars.save() {
            self.add_notice(tr("bars.toml could not be saved.").to_owned());
        }
        self.bars_flags();
        self.plugin_sync_bars();
    }

    /// The keys of customise mode: nothing reaches a shell. Escape leaves; Tab and the arrows
    /// pick, Enter puts in, Left and Right move, Delete takes out.
    pub(crate) fn customize_key(
        &mut self,
        key: &Key,
        _modifiers: Modifiers,
    ) -> Option<Task<Message>> {
        self.w.customize.as_ref()?;
        let nav = match key {
            Key::Named(Named::Escape) => {
                let dragging = self.w.customize.as_ref().is_some_and(|s| s.drag.is_some());
                return Some(self.customize_message(if dragging {
                    Msg::Shell(crate::shell::ShellMsg::DragCancel)
                } else {
                    Msg::Done
                }));
            }
            Key::Named(Named::ArrowUp) => Nav::Up,
            Key::Named(Named::ArrowDown) => Nav::Down,
            Key::Named(Named::ArrowLeft) => Nav::Left,
            Key::Named(Named::ArrowRight) => Nav::Right,
            Key::Named(Named::Enter | Named::Space) => Nav::Enter,
            Key::Named(Named::Delete | Named::Backspace) => Nav::Delete,
            Key::Named(Named::Tab) => Nav::Switch,
            _ => return Some(Task::none()),
        };
        let changed = match self.w.customize.as_mut() {
            Some(state) => state.nav(
                nav,
                &mut Ctx {
                    stored: &mut self.bars.stored,
                    active: &self.bars.active,
                },
            ),
            None => false,
        };
        if changed {
            self.bars_changed();
        }
        Some(Task::none())
    }

    /// The window while it is in customise mode: the picture, the resize edges, the toasts.
    pub(crate) fn customize_render<'a>(
        &'a self,
        win: &'a Win,
        state: &'a State,
    ) -> Element<'a, Message> {
        let picture = super::view(super::Data {
            state,
            t: crate::tokens_iced::tokens(),
        })
        .map(Message::Customize);
        let edges = crate::titlebar::resize_edges(!win.maximized).map(Message::Title);
        let mut layers = vec![picture, edges];
        layers.extend(self.overlay_layers(win, std::time::Instant::now()));
        iced::widget::stack(layers).into()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_secrets_pill_says_open_while_the_vault_is_unlocked() {
        let mut app = crate::test_env::app();
        let dir = crate::test_dir::TempDir::sub("pill");
        let path = dir.join("vault");
        let text = |app: &crate::App| {
            app.core_view(super::Core::SecretsState, &app.w, None)
                .unwrap()
                .text
        };
        assert_eq!(text(&app), "Secrets locked");
        let vault = crate::modules::secrets::session::testing::create(
            &path,
            crate::modules::secrets::session::testing::PASSWORD,
        );
        app.secrets = crate::modules::secrets::session::Secrets::new(Some(path));
        app.secrets.opened(vault);
        // The minutes left: the idle time of 15 minutes, rounded up.
        assert_eq!(text(&app), "Secrets open · 15 min");
    }
}
