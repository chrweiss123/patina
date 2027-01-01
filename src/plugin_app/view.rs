// SPDX-License-Identifier: GPL-3.0-or-later
//! What plugins contribute, drawn into the shell: the sidebar view, the items of the bars, the
//! entries of the context menu. Every text goes through `present_text` (presentation mode) and
//! is cut; every colour is a token of the design; trees are drawn by `plugin_ui`.

use iced::widget::{container, scrollable};
use iced::{Element, Length, Task};
use patina_docks::{Bar, BarItem, ItemContent, Owned};
use patina_ids::PluginId;

pub(crate) use super::TreeKey;
use super::{Msg, ITEM_SIZE};
pub(crate) use crate::plugin_ui::UiMsg;

use crate::i18n::{fill, tr};
use crate::plugin_ui::{self, ViewCtx};
use crate::theme::{self, dim, PillKind};
use crate::{sidebar, App, Message, Win};

/// Entries of plugins in one context menu, at most.
pub(crate) const MAX_MENU_ROWS: usize = 10;
/// Items of plugins in one bar, at most.
pub(crate) const MAX_BAR_ITEMS: usize = 6;
/// The longest text of a bar item, in characters.
pub(crate) const ITEM_CHARS: usize = 32;

/// A plugin's sidebar view shown in a window: the plugin and the local id of the view.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Side {
    pub open: Option<(String, String)>,
}

/// A plugin's entry of the open context menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MenuEntry {
    pub plugin: String,
    /// The local id of the command it runs.
    pub command: String,
    /// "<plugin>: <entry>", masked in presentation mode.
    pub label: String,
    /// Its `applies` reads the pane's host (`pane.host`, `pane.is_ssh`): it stands in the host
    /// section of the menu while there is one.
    pub host: bool,
}

/// Whether a menu entry's `applies` reads the pane's host.
fn reads_host(applies: &patina_when::When) -> bool {
    let source = applies.source();
    ["pane.host", "pane.is_ssh"]
        .iter()
        .any(|key| source.contains(key))
}

/// The views of the plugins, by what shows them.
pub(crate) type Trees = std::collections::BTreeMap<TreeKey, plugin_ui::UiState>;

/// An item of a bar as the bar draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BarView {
    pub plugin: String,
    pub id: String,
    /// What is shown (cut, masked).
    pub text: String,
    /// The tooltip: the plugin and the item's title.
    pub tip: String,
    pub kind: PillKind,
    /// The local id of the command a button runs.
    pub command: Option<String>,
    /// The view of the plugin an item of the kind `view` shows whole (its tree is in
    /// `Plugins::trees`); the bar gives it [`ITEM_SIZE`].
    pub tree: Option<TreeKey>,
    /// A built-in item that a click answers with a message of the AI agent (the panic button).
    pub agent: Option<crate::modules::ai::agent::app::Msg>,
    /// A line icon before the text (built-in items: the lock of the vault).
    pub icon: Option<crate::ui::Name>,
}

/// The pill of a colour: a token of the design (`convert::color_name`, what a badge has) or a
/// colour name of the plugin API (what a counter has).
pub(crate) fn pill_kind(color: &str) -> PillKind {
    match color {
        "success" => PillKind::Success,
        "yellow" => PillKind::Yellow,
        "orange" | "warning" => PillKind::Orange,
        "red" | "danger" => PillKind::Red,
        "purple" => PillKind::Purple,
        "info" | "accent" => PillKind::Info,
        _ => PillKind::Neutral,
    }
}

/// The whole view of a view item, drawn into the room a bar gives it ([`item_size`]); what does
/// not fit is cut off.
pub(crate) fn item_tree<'a>(state: &'a plugin_ui::UiState) -> Element<'a, plugin_ui::UiMsg> {
    let size = item_size();
    let ctx = ViewCtx::new(size.width, size.height, unix_now());
    container(plugin_ui::view(state, &ctx))
        .width(size.width)
        .height(size.height)
        .clip(true)
        .into()
}

/// The room a view item takes in a bar.
pub(crate) fn item_size() -> iced::Size {
    iced::Size::new(
        dim::scaled(ITEM_SIZE.width as f32),
        dim::scaled(ITEM_SIZE.height as f32),
    )
}

/// The first text a tree shows (a bar item of a `view`).
fn first_text(state: &plugin_ui::UiState) -> Option<String> {
    use patina_plugin_host::wit::patina::plugin::types::Kind;
    (0..state.node_count()).find_map(|ix| match &state.node(ix)?.kind {
        Kind::Text(t) => Some(t.spans.iter().map(|s| s.text.as_str()).collect::<String>()),
        Kind::Badge(b) => Some(b.text.clone()),
        Kind::Chip(c) => Some(c.label.clone()),
        Kind::Tile(t) => Some(format!("{} {}", t.label, t.value)),
        _ => None,
    })
}

impl App {
    /// The trees that are shown now and need an answer from their plugin: the sidebar views of
    /// all windows and the bar items with a view.
    pub(crate) fn plugin_wanted_trees(&self) -> Vec<TreeKey> {
        let mut keys: Vec<TreeKey> = self
            .windows()
            .filter_map(|w| w.plugin_side.open.as_ref())
            .map(|(plugin, view)| TreeKey::view(plugin, view))
            .collect();
        for bar in Bar::ALL {
            for item in self.plugins.active.bar_items(bar) {
                if let ItemContent::View(view) = &item.value.content {
                    let Some(plugin) = item.owner.as_str().strip_prefix("plugin.") else {
                        continue;
                    };
                    let id = PluginId(plugin.to_owned());
                    if let Some(local) = super::convert::local(&id, view.as_str()) {
                        let key = TreeKey::item(plugin, local);
                        if !self.plugins.trees.contains_key(&key) && !keys.contains(&key) {
                            keys.push(key);
                        }
                    }
                }
            }
        }
        keys.extend(self.plugin_pane_keys());
        // A tree that is asked for already (or failed to come) is not asked for again until the
        // plugin says it changed (`docks.refresh`).
        keys.retain(|k| !self.plugins.trees.contains_key(k));
        keys
    }

    /// A sidebar that shows a view of a plugin that is gone is closed.
    pub(crate) fn plugin_drop_gone_views(&mut self) {
        let alive: Vec<(String, String)> = self
            .plugins
            .active
            .views
            .iter()
            .filter_map(|v| {
                let plugin = v.owner.as_str().strip_prefix("plugin.")?;
                let local =
                    super::convert::local(&PluginId(plugin.to_owned()), v.value.id.as_str())?;
                Some((plugin.to_owned(), local.to_owned()))
            })
            .collect();
        let mut closed = false;
        for win in self.windows_mut() {
            if win
                .plugin_side
                .open
                .as_ref()
                .is_some_and(|open| !alive.contains(open))
            {
                win.plugin_side.open = None;
                win.sidebar.close(sidebar::Panel::Plugin);
                closed = true;
            }
        }
        let _ = closed;
    }

    /// A plugin opens its own sidebar view (API 7.1; the gate asked for the rights): only a view
    /// it registered, ten times a minute, and a view that is open stays as it is (the plugin
    /// cannot close one, and not open another plugin's).
    pub(crate) fn plugin_open_view(
        &mut self,
        plugin: &PluginId,
        view: &str,
    ) -> (
        Result<(), patina_plugin_host::wit::patina::plugin::types::Error>,
        Task<Message>,
    ) {
        use patina_plugin_host::wit::patina::plugin::types::ErrorCode;
        let global = super::global(plugin, view);
        let own = self.plugins.active.views.iter().any(|v| {
            v.owner.as_str() == format!("plugin.{}", plugin.0) && v.value.id.as_str() == global
        });
        if !own {
            return (
                Err(super::api::error(
                    ErrorCode::NotFound,
                    "no such view of this plugin",
                )),
                Task::none(),
            );
        }
        if !self
            .plugins
            .open_limit(&plugin.0)
            .allow(std::time::Instant::now())
        {
            return (
                Err(super::api::error(
                    ErrorCode::Unavailable,
                    "the view was opened too often in a short time",
                )),
                Task::none(),
            );
        }
        let target = (plugin.0.clone(), view.to_owned());
        if self.w.plugin_side.open.as_ref() == Some(&target)
            && self.w.sidebar.shows(sidebar::Panel::Plugin)
        {
            return (Ok(()), Task::none());
        }
        (Ok(()), self.toggle_plugin_panel(&plugin.0, view))
    }

    /// Shows the view `view` of `plugin` in the sidebar, or closes it when it shows already.
    pub(crate) fn toggle_plugin_panel(&mut self, plugin: &str, view: &str) -> Task<Message> {
        // A view the user made a pane or a tab (customise mode) opens as that, not in the sidebar.
        let global = super::global(&PluginId(plugin.to_owned()), view);
        match self.bars.place_of(&global) {
            Some(crate::bars_store::Place::Pane) => {
                return self.open_plugin_pane_as(plugin, view, false, true)
            }
            Some(crate::bars_store::Place::Tab) => {
                return self.open_plugin_pane_as(plugin, view, true, true)
            }
            _ => {}
        }
        let target = (plugin.to_owned(), view.to_owned());
        if self.w.plugin_side.open.as_ref() == Some(&target)
            && self.w.sidebar.shows(sidebar::Panel::Plugin)
        {
            self.close_sidebar();
            return Task::none();
        }
        let exists = self.plugins.active.views.iter().any(|v| {
            v.owner.as_str() == format!("plugin.{plugin}")
                && v.value.id.as_str() == super::global(&PluginId(plugin.to_owned()), view)
        });
        if !exists {
            self.show_toast(fill(
                tr("Plugin “{plugin}” does not run, or it has no such sidebar."),
                &[("plugin", &self.plugin_title(plugin))],
            ));
            return Task::none();
        }
        // One plugin view at a time per window: it takes the place of the one shown, even in the
        // other dock.
        self.w.sidebar.close(sidebar::Panel::Plugin);
        self.w.plugin_side.open = Some(target);
        self.focus_sidebar(sidebar::Panel::Plugin);
        // Shown again: the plugin draws it anew.
        self.plugins.trees.remove(&TreeKey::view(plugin, view));
        Task::batch([crate::focus::release_text(), self.plugin_fetch_trees()])
    }

    /// The shortcut that shows a plugin sidebar: the first one, or the one shown.
    pub(crate) fn plugin_panel_shortcut(&mut self) -> Task<Message> {
        if self.w.sidebar.shows(sidebar::Panel::Plugin) {
            self.close_sidebar();
            return Task::none();
        }
        let first = self.plugins.active.views.first().and_then(|v| {
            let plugin = v.owner.as_str().strip_prefix("plugin.")?;
            let local = super::convert::local(&PluginId(plugin.to_owned()), v.value.id.as_str())?;
            Some((plugin.to_owned(), local.to_owned()))
        });
        match first {
            Some((plugin, view)) => self.toggle_plugin_panel(&plugin, &view),
            None => {
                self.show_toast(tr("No plugin offers a sidebar.").to_owned());
                Task::none()
            }
        }
    }

    pub(crate) fn plugin_panel_opened(&mut self) -> Task<Message> {
        self.plugin_fetch_trees()
    }

    /// What the plugin sidebar shows in the frame of the sidebar.
    pub(crate) fn plugin_panel_view<'a>(&'a self, win: &'a Win) -> sidebar::Content<'a> {
        let hint = tr("Esc: back to the terminal").to_owned();
        let Some((plugin, view)) = win.plugin_side.open.clone() else {
            return sidebar::Content {
                title: tr("Plugin sidebar").to_owned(),
                buttons: Vec::new(),
                body: crate::present_view::text(tr("No plugin sidebar is open.")).into(),
                hint,
            };
        };
        let owner = PluginId(plugin.clone());
        let title = self
            .plugins
            .active
            .views
            .iter()
            .find(|v| v.value.id.as_str() == super::global(&owner, &view))
            .map(|v| self.plugins.text(&plugin, v.value.title.as_str()))
            .unwrap_or_else(|| view.clone());
        let title = self.present_text(fill(
            tr("{plugin}: {entry}"),
            &[("plugin", &self.plugin_title(&plugin)), ("entry", &title)],
        ));
        let key = TreeKey::view(&plugin, &view);
        let body: Element<'a, Message> = match self.plugins.trees.get(&key) {
            Some(state) if !state.is_empty() => {
                let ctx = ViewCtx::new(
                    sidebar::WIDTH - 2.0 * dim::space_l(),
                    600.0,
                    crate::plugin_app::view::unix_now(),
                );
                let tree: Element<'a, plugin_ui::UiMsg> = plugin_ui::view(state, &ctx);
                scrollable(tree.map(move |msg| {
                    Message::Plugin(Msg::Ui {
                        key: key.clone(),
                        msg,
                    })
                }))
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
            }
            _ => crate::present_view::text(tr("Waiting for the plugin…")).into(),
        };
        sidebar::Content {
            title,
            buttons: Vec::new(),
            body: container(body).width(Length::Fill).into(),
            hint,
        }
    }

    /// The items of `bar`, as they are drawn (up to [`MAX_BAR_ITEMS`]).
    pub(crate) fn plugin_bar_items(&self, bar: Bar) -> Vec<BarView> {
        self.bars
            .active
            .visible_items(bar, &self.bars.stored.layout, &self.plugin_when_context())
            .into_iter()
            .flat_map(|owned| self.plugin_item_views(owned))
            .take(MAX_BAR_ITEMS)
            .collect()
    }

    /// What one item of a plugin draws: one pill, or one for each counter of an item with several.
    pub(crate) fn plugin_item_views(&self, owned: &Owned<BarItem>) -> Vec<BarView> {
        let ItemContent::Counters { labels, channel } = &owned.value.content else {
            return self.plugin_item_view(owned).into_iter().collect();
        };
        let Some(plugin) = owned.owner.as_str().strip_prefix("plugin.") else {
            return Vec::new();
        };
        if self
            .settings
            .meter
            .hidden_plugins
            .iter()
            .any(|h| h == plugin)
        {
            return Vec::new();
        }
        let item = &owned.value;
        let tip = self.present_text(format!(
            "{}: {}",
            self.plugin_title(plugin),
            self.plugins.text(plugin, item.title.as_str())
        ));
        labels
            .iter()
            .enumerate()
            .filter_map(|(i, label)| {
                let reading = self
                    .plugins
                    .counters
                    .get(&crate::plugin::counter::slot(channel, i))?;
                let label = self.plugins.text(plugin, label.as_str());
                let text = format!("{label} {}", reading.value).trim().to_owned();
                Some(BarView {
                    plugin: plugin.to_owned(),
                    id: item.id.clone(),
                    text: self.present_text(crate::plugin::shown(&text, ITEM_CHARS)),
                    tip: tip.clone(),
                    kind: pill_kind(reading.color),
                    command: None,
                    tree: None,
                    agent: None,
                    icon: None,
                })
            })
            .collect()
    }

    /// One item of a plugin as the bars draw it; `None` for an item of Patina's own, of a hidden
    /// plugin, or a view that has not come yet.
    pub(crate) fn plugin_item_view(&self, owned: &Owned<BarItem>) -> Option<BarView> {
        let plugin = owned.owner.as_str().strip_prefix("plugin.")?;
        if self
            .settings
            .meter
            .hidden_plugins
            .iter()
            .any(|h| h == plugin)
        {
            return None;
        }
        let id = PluginId(plugin.to_owned());
        let item = &owned.value;
        let mut tree = None;
        let (text, kind, command) = match &item.content {
            ItemContent::Text(t) => (
                self.plugins.text(plugin, t.as_str()),
                PillKind::Neutral,
                None,
            ),
            ItemContent::Badge { text, color } => (
                self.plugins.text(plugin, text.as_str()),
                pill_kind(color),
                None,
            ),
            ItemContent::Button { label, command } => (
                self.plugins.text(plugin, label.as_str()),
                PillKind::Neutral,
                super::convert::local(&id, command.as_str()).map(str::to_owned),
            ),
            ItemContent::Counter { label, channel } => {
                let reading = self.plugins.counters.get(channel)?;
                let label = self.plugins.text(plugin, label.as_str());
                (
                    format!("{label} {}", reading.value).trim().to_owned(),
                    pill_kind(reading.color),
                    None,
                )
            }
            // Drawn by `plugin_item_views`.
            ItemContent::Counters { .. } => return None,
            ItemContent::View(view) => {
                let local = super::convert::local(&id, view.as_str())?;
                let key = TreeKey::item(plugin, local);
                let state = self.plugins.trees.get(&key)?;
                let text = first_text(state).unwrap_or_default();
                tree = Some(key);
                (text, PillKind::Neutral, None)
            }
        };
        let tip = format!(
            "{}: {}",
            self.plugin_title(plugin),
            self.plugins.text(plugin, item.title.as_str())
        );
        Some(BarView {
            plugin: plugin.to_owned(),
            id: item.id.clone(),
            text: self.present_text(crate::plugin::shown(&text, ITEM_CHARS)),
            tip: self.present_text(tip),
            kind,
            command,
            tree,
            agent: None,
            icon: None,
        })
    }

    /// What `applies` expressions see for the focused pane.
    pub(crate) fn plugin_when_context(&self) -> patina_when::Context {
        self.plugin_when_context_of(self.focused())
    }

    /// Puts the context menu entries of the running plugins into the menu of `pane`.
    pub(crate) fn finish_plugin_menu(
        &mut self,
        pane: crate::PaneId,
        state: &mut crate::menu::State,
    ) {
        let entries =
            if state.block_only || self.pane_by_id(pane).is_none_or(|p| p.is_content_only()) {
                Vec::new()
            } else {
                self.plugin_menu_entries(state.can_copy)
            };
        state.plugin_entries = entries.len() as u8;
        state.plugin_host = entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.host)
            .fold(0, |bits, (index, _)| bits | 1 << index);
        self.w.menu_plugins = entries;
    }

    fn plugin_menu_entries(&self, selected: bool) -> Vec<MenuEntry> {
        let ctx = {
            let mut c = self.plugin_when_context();
            c.set("selection", patina_when::Value::Bool(selected));
            c
        };
        self.plugins
            .active
            .menu
            .iter()
            .filter(|m| m.value.applies.eval(&ctx))
            .filter_map(|m| {
                let plugin = m.owner.as_str().strip_prefix("plugin.")?;
                let command =
                    super::convert::local(&PluginId(plugin.to_owned()), m.value.command.as_str())?;
                Some(MenuEntry {
                    plugin: plugin.to_owned(),
                    command: command.to_owned(),
                    label: self.present_text(fill(
                        tr("{plugin}: {entry}"),
                        &[
                            ("plugin", &self.plugin_title(plugin)),
                            ("entry", &self.plugins.text(plugin, m.value.title.as_str())),
                        ],
                    )),
                    host: reads_host(&m.value.applies),
                })
            })
            .take(MAX_MENU_ROWS)
            .collect()
    }

    /// A click on a plugin's entry of the context menu.
    pub(crate) fn run_plugin_menu(&mut self, index: u8) -> Task<Message> {
        let Some(entry) = self.w.menu_plugins.get(usize::from(index)).cloned() else {
            return Task::none();
        };
        self.run_plugin_command(&entry.plugin, &entry.command)
    }
}

/// Seconds since the epoch, for the ages a tree shows.
pub(crate) fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// A pill of a bar item, as a title bar or a status bar draws it.
pub(crate) fn pill<'a, M: Clone + 'a>(item: &BarView, on_press: Option<M>) -> Element<'a, M> {
    let label = crate::present_view::text(item.text.clone())
        .size(dim::font_caption())
        .wrapping(iced::widget::text::Wrapping::None);
    let label: Element<'a, M> = match item.icon {
        Some(name) => iced::widget::row![
            crate::ui::icon(name, 12.0, theme::pill_colors(item.kind).1),
            label
        ]
        .spacing(dim::space_xs())
        .align_y(iced::Alignment::Center)
        .into(),
        None => label.into(),
    };
    let pill = container(label)
        .padding(theme::pill_padding())
        .style(theme::pill_style(item.kind));
    let body: Element<'a, M> = match on_press {
        Some(message) => iced::widget::mouse_area(pill).on_press(message).into(),
        None => pill.into(),
    };
    crate::tip::tip(body, item.tip.clone(), crate::tip::Position::Bottom)
}

impl App {
    /// The top bar of every window shows what the plugins offer now.
    pub(crate) fn plugin_sync_bars(&mut self) {
        if self.bars_stale() {
            self.bars_refresh();
        }
        let items = self.plugin_bar_items(Bar::TopBar);
        for win in self.windows_mut() {
            if win.plugin_top != items {
                win.plugin_top = items.clone();
            }
        }
    }
}

impl App {
    /// The items in the head and the foot of a terminal pane: the plugins' items of the header
    /// above the canvas (the pane's own header items stand in the strip), the footer's below.
    pub(crate) fn with_pane_bars<'a>(
        &'a self,
        win: &Win,
        pane: &crate::Pane,
        canvas: Element<'a, Message>,
        // The pane's header row shows the plugins' header items itself.
        in_strip: bool,
    ) -> Element<'a, Message> {
        let head = if in_strip {
            None
        } else {
            self.bar_row(Bar::PaneHeader, win, Some(pane), true)
        };
        let foot = self.bar_row(Bar::PaneFooter, win, Some(pane), false);
        if head.is_none() && foot.is_none() {
            return canvas;
        }
        let mut col = iced::widget::column![].spacing(dim::space_s());
        if let Some(head) = head {
            col = col.push(head);
        }
        col = col.push(canvas);
        if let Some(foot) = foot {
            col = col.push(foot);
        }
        col.into()
    }

    /// Whether the sidebar of plugins stands at the left of the window: the view asked for the
    /// left dock.
    pub(crate) fn plugin_side_left(&self, win: &Win) -> bool {
        let Some((plugin, view)) = &win.plugin_side.open else {
            return false;
        };
        let global = super::global(&PluginId(plugin.clone()), view);
        self.plugins.active.views.iter().any(|v| {
            v.owner.as_str() == format!("plugin.{plugin}")
                && v.value.id.as_str() == global
                && match self.bars.side_of(v.value.id.as_str()) {
                    Some(side) => side == crate::bars_store::Side::Left,
                    None => v.value.default_dock == patina_ids::DockId::LEFT,
                }
        })
    }
}

impl App {
    /// `content` of pane `pane` with the hover card of the plugin's mark under the pointer: below
    /// the mark, with the plugin's texts and buttons (a button runs a command of the plugin).
    pub(crate) fn with_plugin_card<'a>(
        &self,
        pane: crate::PaneId,
        content: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let Some((_, mark)) = self.w.plugin_card.as_ref().filter(|(id, _)| *id == pane) else {
            return content;
        };
        let Some(plugin) = mark.owner.strip_prefix("plugin.") else {
            return content;
        };
        if !self.plugins.find(plugin).is_some_and(|p| p.running()) {
            return content;
        }
        let live = self.w.plugin_live.as_ref().filter(|l| {
            l.pane == pane && l.owner == mark.owner && l.id == mark.card && l.text == mark.text
        });
        let declared = self
            .plugins
            .active
            .hovers
            .iter()
            .find(|h| h.owner.as_str() == mark.owner && h.value.id == mark.card);
        let say = |id: &str| {
            let args = patina_fluent::Args::new().text("match", mark.text.clone());
            crate::cleantext::one_line(&self.plugins.text_with(plugin, id, args))
        };
        let button = |label: String, command: &str, args: Vec<(String, String)>| {
            crate::overlay::compact_action(
                label,
                theme::ButtonKind::Secondary,
                Some(Message::Plugin(Msg::Card {
                    plugin: plugin.to_owned(),
                    command: command.to_owned(),
                    text: mark.text.clone(),
                    args,
                })),
            )
        };
        // The card the plugin built at run time wins over the declared one.
        let (mut body, buttons) = match (live, declared) {
            (Some(live), _) => {
                let mut body = iced::widget::column![crate::overlay::title_sized(
                    self.present_text(crate::cleantext::one_line(&live.card.title)),
                    dim::font_heading()
                )]
                .spacing(dim::space_xs());
                for line in &live.card.body {
                    body = body.push(plugin_ui::spans_line(line));
                }
                let buttons: Vec<Element<'a, Message>> = live
                    .card
                    .buttons
                    .iter()
                    .filter(|b| {
                        self.plugins.active.commands.iter().any(|c| {
                            c.owner.as_str() == mark.owner
                                && c.value.id.as_str()
                                    == super::convert::global(
                                        &PluginId(plugin.to_owned()),
                                        &b.command,
                                    )
                        })
                    })
                    .map(|b| {
                        button(
                            self.present_text(crate::cleantext::one_line(&b.label)),
                            &b.command,
                            b.args.clone(),
                        )
                    })
                    .collect();
                (body, buttons)
            }
            (None, Some(card)) => {
                let mut body = iced::widget::column![crate::overlay::title_sized(
                    say(card.value.title.as_str()),
                    dim::font_heading()
                )]
                .spacing(dim::space_xs());
                for line in &card.value.body {
                    body = body.push(crate::overlay::hint(say(line.text.as_str())));
                }
                let buttons: Vec<Element<'a, Message>> = card
                    .value
                    .buttons
                    .iter()
                    .filter_map(|(label, command)| {
                        let local =
                            super::convert::local(&PluginId(plugin.to_owned()), command.as_str())?;
                        Some(button(say(label.as_str()), local, Vec::new()))
                    })
                    .collect();
                (body, buttons)
            }
            (None, None) => return content,
        };
        if !buttons.is_empty() {
            body = body.push(iced::widget::row(buttons).spacing(dim::space_s()));
        }
        // Whose card it is: its look is the look of a core card, so the plugin is always named.
        body = body.push(crate::overlay::hint(card_origin(
            &self.plugin_title(plugin),
        )));
        let card = crate::overlay::card(
            container(body)
                .padding(dim::space_m())
                .max_width(dim::scaled(360.0)),
            crate::overlay::CardKind::Floating,
            1.0,
        );
        let overlay = container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(iced::Padding {
                top: mark.at.y + crate::pane_padding_y() + dim::space_xs(),
                left: mark.at.x + crate::pane_padding_x(),
                right: 0.0,
                bottom: 0.0,
            })
            .align_x(iced::alignment::Horizontal::Left)
            .align_y(iced::alignment::Vertical::Top);
        iced::widget::stack![content, overlay].into()
    }
}

/// The line that names the plugin a hover card comes from.
pub(crate) fn card_origin(plugin: &str) -> String {
    crate::i18n::fill(tr("From the plugin “{plugin}”"), &[("plugin", plugin)])
}

#[cfg(test)]
mod origin_tests {
    #[test]
    fn a_hover_card_names_its_plugin_and_a_title_cannot_hide_it() {
        let title = crate::plugin::labelled("Patina", "evil");
        assert_eq!(
            super::card_origin(&title),
            "From the plugin “Patina (evil)”"
        );
    }
}
