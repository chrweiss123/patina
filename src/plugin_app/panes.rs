// SPDX-License-Identifier: GPL-3.0-or-later
//! A pane of a plugin's pane type. Without `embeds-terminal` it has no terminal: its session is
//! idle (no process, no PTY, `write` does nothing) and never runs, and the app keeps it out of
//! everything that needs a terminal (see `Pane::is_content_only`): keys go to the pane's widgets
//! and only shortcuts pass, nothing is written to a session, it is never part of a broadcast or
//! a search. With `embeds-terminal` it is a normal shell pane with the plugin's tree above the
//! terminal (a split the user drags): the terminal is any other pane, so the plugin gets no
//! input or output of it unless it holds the `pane.*` rights. The session keeps it
//! (`session_state::ViewSnap`) and brings it back; it then asks the plugin for its tree again.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, mouse_area, row, scrollable};
use iced::{Element, Length, Padding, Task};
use patina_ids::PluginId;

use super::{Msg, TreeKey};
use crate::i18n::{fill, tr};
use crate::icons::Glyph;
use crate::plugin_ui::{self, ViewCtx};
use crate::present_view::text;
use crate::session::Session;
use crate::session_state::ViewSnap;
use crate::theme::{self, dim, PaneKind};
use crate::{
    cell_pixels, connection, grid_size_of, sidebar, App, GridSize, Message, Pane, PaneCtx, PaneId,
    Tab,
};

/// What a pane of a plugin shows: the plugin and the local id of the pane type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneOpen {
    pub plugin: String,
    pub kind: String,
    /// `kind` is a sidebar view the user made a pane or a tab (customise mode): the pane shows
    /// the tree of that view, the same one the sidebar shows.
    pub view: bool,
    /// A terminal of its own below the tree.
    pub terminal: bool,
    /// The share of the tree in the pane, in thousandths (the divider moves it; not saved).
    pub tree_share: u16,
}

/// The tree gets 55 % of a pane with a terminal; a drag stays between these shares.
const TREE_SHARE: u16 = 550;
const SHARE_RANGE: std::ops::RangeInclusive<u16> = 100..=900;

impl PaneOpen {
    pub fn new(plugin: &str, kind: &str, terminal: bool) -> Self {
        Self {
            plugin: plugin.to_owned(),
            kind: kind.to_owned(),
            view: false,
            terminal,
            tree_share: TREE_SHARE,
        }
    }

    /// The divider moved by `delta`, a fraction of the pane.
    fn drag(&mut self, delta: f32) {
        if delta.is_finite() {
            let share = f32::from(self.tree_share) + delta * 1000.0;
            self.tree_share = (share.round() as i32).clamp(
                i32::from(*SHARE_RANGE.start()),
                i32::from(*SHARE_RANGE.end()),
            ) as u16;
        }
    }
}

impl Pane {
    /// Whether the pane shows a plugin's tree and nothing else (no terminal under it).
    pub(crate) fn is_plugin_view(&self) -> bool {
        self.plugin_view.as_deref().is_some_and(|o| !o.terminal)
    }
}

impl PaneOpen {
    /// The tree of the pane `id`.
    pub(crate) fn key(&self, id: PaneId) -> TreeKey {
        if self.view {
            return TreeKey::view(&self.plugin, &self.kind);
        }
        TreeKey::pane(&self.plugin, &self.kind, id)
    }
}

impl App {
    /// The panes of plugins in all windows, with their trees' keys.
    pub(crate) fn plugin_pane_keys(&self) -> Vec<TreeKey> {
        self.all_panes()
            .filter_map(|pane| Some(pane.plugin_view.as_deref()?.key(pane.id)))
            .collect()
    }

    /// The pane type `kind` of `plugin`, when the plugin runs and declares it.
    fn plugin_pane_type(&self, plugin: &str, kind: &str) -> Option<&patina_docks::PaneType> {
        if !self.plugins.find(plugin).is_some_and(|p| p.running()) {
            return None;
        }
        let global = super::global(&PluginId(plugin.to_owned()), kind);
        self.plugins
            .active
            .pane_types
            .iter()
            .find(|t| {
                t.owner.as_str() == format!("plugin.{plugin}") && t.value.kind.as_str() == global
            })
            .map(|t| &t.value)
    }

    /// The sidebar view `view` of `plugin`, when the plugin runs and declares it.
    fn plugin_sidebar_view(&self, plugin: &str, view: &str) -> Option<&patina_docks::SidebarView> {
        if !self.plugins.find(plugin).is_some_and(|p| p.running()) {
            return None;
        }
        let global = super::global(&PluginId(plugin.to_owned()), view);
        self.plugins
            .active
            .views
            .iter()
            .find(|v| {
                v.owner.as_str() == format!("plugin.{plugin}") && v.value.id.as_str() == global
            })
            .map(|v| &v.value)
    }

    /// Whether the pane type (or, with `view`, the sidebar view) `kind` of `plugin` runs.
    fn plugin_pane_exists(&self, plugin: &str, kind: &str, view: bool) -> bool {
        if view {
            self.plugin_sidebar_view(plugin, kind).is_some()
        } else {
            self.plugin_pane_type(plugin, kind).is_some()
        }
    }

    fn plugin_pane_title(&self, plugin: &str, kind: &str, view: bool) -> String {
        let name = if view {
            self.plugin_sidebar_view(plugin, kind)
                .map(|v| self.plugins.text(plugin, v.title.as_str()))
        } else {
            self.plugin_pane_type(plugin, kind)
                .map(|t| self.plugins.text(plugin, t.title.as_str()))
        }
        .unwrap_or_else(|| kind.to_owned());
        self.present_text(fill(
            tr("{plugin}: {entry}"),
            &[("plugin", &self.plugin_title(plugin)), ("entry", &name)],
        ))
    }

    /// A pane of the pane type `kind` of `plugin`: an idle terminal that never runs, of `size`.
    /// `None` at the limit of panes.
    fn plugin_pane_new(
        &mut self,
        size: GridSize,
        plugin: &str,
        kind: &str,
        view: bool,
    ) -> Option<Pane> {
        // A pane type with a terminal: a plain shell with the view on top of it.
        if !view
            && self
                .plugin_pane_type(plugin, kind)
                .is_some_and(|t| t.embeds_terminal)
        {
            let cwd = self.focused().session.working_directory();
            let mut pane = self.spawn_pane(size, cwd)?;
            pane.plugin_view = Some(Box::new(PaneOpen::new(plugin, kind, true)));
            return Some(pane);
        }
        // No process, no PTY: only the most panes in all count (see `recovery_app.rs`).
        if self.idle_pane_limit_reached() {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        let session = Session::idle(
            id,
            size,
            cell_pixels(self.metrics),
            self.tx.clone(),
            self.fx.options.clone(),
        );
        let mut pane = Pane::new(id, session);
        // Not a shell: nothing follows its foreground, nothing may type into it.
        pane.launched = true;
        pane.status = connection::Status::Disconnected;
        pane.title = self.plugin_pane_title(plugin, kind, view);
        let mut open = PaneOpen::new(plugin, kind, false);
        open.view = view;
        pane.plugin_view = Some(Box::new(open));
        Some(pane)
    }

    /// Opens a pane of the pane type `kind` of `plugin` beside the focused pane (`tab`: in a new
    /// tab), with the keyboard, and asks the plugin for its tree.
    pub(crate) fn open_plugin_pane(
        &mut self,
        plugin: &str,
        kind: &str,
        tab: bool,
    ) -> Task<Message> {
        self.open_plugin_pane_as(plugin, kind, tab, false)
    }

    /// [`App::open_plugin_pane`]; with `view`, `kind` names a sidebar view (see [`PaneOpen::view`]).
    pub(crate) fn open_plugin_pane_as(
        &mut self,
        plugin: &str,
        kind: &str,
        tab: bool,
        view: bool,
    ) -> Task<Message> {
        if !self.plugin_pane_exists(plugin, kind, view) {
            self.show_toast(fill(
                tr("Plugin “{plugin}” does not run, or it has no such pane type."),
                &[("plugin", &self.plugin_title(plugin))],
            ));
            return Task::none();
        }
        // A view placed as a pane or a tab is one place of the window: a second toggle shows the
        // one that is open instead of adding another.
        if view {
            let open = self
                .w
                .tabs
                .iter()
                .enumerate()
                .flat_map(|(index, tab)| tab.panes.iter().map(move |(_, p)| (index, p)))
                .find(|(_, p)| {
                    p.plugin_view
                        .as_ref()
                        .is_some_and(|o| o.view && o.plugin == plugin && o.kind == kind)
                })
                .map(|(index, p)| (index, p.id));
            if let Some((index, id)) = open {
                self.select_tab(index);
                self.plugin_view_focus(id);
                return Task::none();
            }
        }
        let size = grid_size_of(&self.focused().session);
        let Some(pane) = self.plugin_pane_new(size, plugin, kind, view) else {
            return Task::none();
        };
        let id = pane.id;
        if tab {
            let panes = crate::pages::Panes::new(pane.id, pane);
            let tab = self.new_tab_of(panes);
            self.w.tabs.push(tab);
            self.select_tab(self.w.tabs.len() - 1);
        } else {
            self.split_in(crate::pages::Axis::Vertical, pane);
        }
        // tmux keeps its tabs to itself: the pane may have gone to a tab of its own, or nowhere.
        if self.locate(id).is_none() {
            return Task::none();
        }
        self.w.sidebar.focused = false;
        self.w.input_line_focused = false;
        Task::batch([crate::focus::release_text(), self.plugin_fetch_trees()])
    }

    /// A pane as the session kept it (`view`): it asks the plugin for its tree once the plugin
    /// runs; a plugin missing or switched off is said in the pane.
    pub(crate) fn plugin_view_restored(
        &mut self,
        size: GridSize,
        view: &ViewSnap,
        name: Option<String>,
    ) -> Option<Pane> {
        let mut pane = self.plugin_pane_new(size, &view.plugin, &view.panel, view.view)?;
        pane.name = name.as_deref().and_then(crate::panename::sanitize_name);
        Some(pane)
    }

    /// The pane of a plugin `id` gets the focus (in the visible tab), the sidebar loses it.
    pub(crate) fn plugin_view_focus(&mut self, id: PaneId) {
        let Some((index, handle)) = self.locate(id) else {
            return;
        };
        if index != self.w.active {
            return;
        }
        self.set_focus(handle);
        self.w.sidebar.focused = false;
        self.w.input_line_focused = false;
    }

    /// The terminal focused last in the visible tab gets the focus (otherwise the first one).
    /// False: the tab has no terminal.
    fn plugin_view_to_terminal(&mut self) -> bool {
        let tab = self.tab();
        let terminal = |found: &&Pane| !found.is_content_only() && !found.is_tunnel();
        let last = self.w.terminal_focus;
        let Some(target) = tab
            .ordered_panes()
            .find(|found| Some(found.id) == last && terminal(found))
            .or_else(|| tab.ordered_panes().find(terminal))
            .map(|found| found.id)
        else {
            return false;
        };
        if let Some((_, handle)) = self.locate(target) {
            self.set_focus(handle);
        }
        true
    }

    /// A key while the focused pane shows a plugin's tree: shortcuts pass (`None`), except those
    /// that type into a terminal; every other key ends here, so nothing typed reaches a session.
    pub(crate) fn plugin_view_key(
        &mut self,
        key: &Key,
        modifiers: Modifiers,
        text: Option<&str>,
    ) -> Option<Task<Message>> {
        if !self.focused().is_plugin_view() {
            return None;
        }
        if let Some(action) = self
            .key_action(key, modifiers, text)
            .filter(|action| self.shortcut_applies(*action))
        {
            // A key that types into a terminal has nothing to type into here.
            return action.shell_bytes().map(|_| Task::none());
        }
        // Esc: back to the terminal of the tab used last (a field of the tree gives up the
        // keyboard first).
        if matches!(key, Key::Named(Named::Escape)) && modifiers.is_empty() {
            if self.plugin_view_to_terminal() {
                return Some(crate::focus::release_text());
            }
            return Some(Task::none());
        }
        // The shortcut of a plugin command.
        if self.open_field().is_none() {
            let target = self.key_command(key, modifiers, text).and_then(|(id, _)| {
                let rest = id.as_str().strip_prefix(crate::keymap::PLUGIN_PREFIX)?;
                let (plugin, command) = rest.split_once('.')?;
                Some((plugin.to_owned(), command.to_owned()))
            });
            if let Some((plugin, command)) = target {
                return Some(self.run_plugin_command(&plugin, &command));
            }
        }
        Some(Task::none())
    }

    /// What the plugin's tree of the pane `id` shows: the tree, or a note while there is none.
    fn plugin_tree_body<'a>(&'a self, open: &'a PaneOpen, id: PaneId) -> Element<'a, Message> {
        let key = open.key(id);
        match self.plugins.trees.get(&key) {
            Some(state) if !state.is_empty() => iced::widget::responsive(move |size| {
                let view_ctx =
                    ViewCtx::new(size.width, size.height, crate::plugin_app::view::unix_now());
                let key = key.clone();
                let tree: Element<'_, plugin_ui::UiMsg> = plugin_ui::view(state, &view_ctx);
                scrollable(tree.map(move |msg| {
                    Message::Plugin(Msg::Ui {
                        key: key.clone(),
                        msg,
                    })
                }))
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
            })
            .into(),
            _ if !self.plugin_pane_exists(&open.plugin, &open.kind, open.view) => text(tr(
                "The plugin of this pane does not run. The pane keeps its place.",
            ))
            .size(dim::font_ui())
            .into(),
            _ => text(tr("Waiting for the plugin…"))
                .size(dim::font_ui())
                .into(),
        }
    }

    /// `canvas`, the terminal of a pane type with `embeds-terminal`, under the plugin's tree; the
    /// divider between them is the user's to drag.
    pub(crate) fn with_plugin_tree<'a>(
        &'a self,
        canvas: Element<'a, Message>,
        pane: &'a Pane,
    ) -> Element<'a, Message> {
        let Some(open) = pane.plugin_view.as_deref().filter(|o| o.terminal) else {
            return canvas;
        };
        let id = pane.id;
        let tokens = crate::tokens_iced::tokens();
        let sink: crate::shell::split::Sink<'a, Message> = std::rc::Rc::new(move |msg| match msg {
            crate::shell::ShellMsg::Resize { delta, .. } => {
                Message::Plugin(Msg::PaneSplit(id, delta))
            }
            _ => Message::FocusPane(id),
        });
        let tree = container(self.plugin_tree_body(open, id))
            .padding(Padding {
                bottom: dim::space_s(),
                ..Padding::ZERO
            })
            .width(Length::Fill)
            .height(Length::Fill);
        // A click in the tree (not taken by a control) gives the pane the focus.
        let tree = mouse_area(tree).on_press(Message::FocusPane(id));
        let share = f32::from(open.tree_share);
        crate::shell::split::split(
            crate::pages::Axis::Horizontal,
            Vec::new(),
            vec![share, 1000.0 - share],
            vec![tree.into(), canvas],
            sink,
            crate::shell::style::with_alpha(tokens.color.border_strong, 1.0),
            crate::shell::style::color(tokens.color.accent),
        )
        .min_sizes(vec![dim::scaled(80.0), dim::scaled(80.0)])
        .into()
    }

    /// The divider of a pane with a terminal moved.
    pub(crate) fn plugin_pane_split(&mut self, id: PaneId, delta: f32) {
        if let Some(open) = self
            .any_pane_mut(id)
            .and_then(|p| p.plugin_view.as_deref_mut())
        {
            open.drag(delta);
        }
    }

    /// The content of the pane of a plugin: a small header (title, close) over the plugin's
    /// tree, in the rounded pane frame.
    pub(crate) fn plugin_view_content<'a>(
        &'a self,
        tab: &'a Tab,
        ctx: &PaneCtx,
        pane: &'a Pane,
        open: &'a PaneOpen,
        focused: bool,
    ) -> Element<'a, Message> {
        let id = pane.id;
        let title = text(pane.title.clone())
            .size(dim::font_ui())
            .font(crate::fonts::UI_SEMIBOLD)
            .wrapping(iced::widget::text::Wrapping::None);
        // The title moves the pane (as a terminal's name does) while there are others.
        let press = if ctx.several && tab.panes.maximized().is_none() {
            Message::PaneDragPress(id)
        } else {
            Message::FocusPane(id)
        };
        let title = mouse_area(container(title).width(Length::Fill).clip(true)).on_press(press);
        let mut header = row![title]
            .spacing(dim::space_xs())
            .align_y(iced::Alignment::Center);
        // Maximised: the way back to the other panes (a terminal has its pill for it).
        if tab.panes.maximized().is_some() {
            header = header.push(sidebar::header_button(
                Glyph::Restore,
                tr("Restore"),
                Message::PaneRestore,
            ));
        }
        let header = header.push(sidebar::header_button(
            Glyph::Close,
            tr("Close pane"),
            Message::Plugin(Msg::ClosePane(id)),
        ));
        let body = self.plugin_tree_body(open, id);
        let content = column![header, crate::overlay::divider(), body]
            .spacing(dim::space_s())
            .width(Length::Fill)
            .height(Length::Fill);
        let kind = if focused && ctx.several {
            PaneKind::Active
        } else {
            PaneKind::Normal
        };
        let framed = container(content)
            .padding(Padding {
                top: crate::pane_padding_y(),
                bottom: crate::pane_padding_y(),
                left: crate::pane_padding_x(),
                right: crate::pane_padding_x(),
            })
            .width(Length::Fill)
            .height(Length::Fill)
            .style(theme::pane_style_in(kind, None));
        // A click anywhere in it (not taken by a control) gives it the focus.
        mouse_area(framed).on_press(Message::FocusPane(id)).into()
    }
}
