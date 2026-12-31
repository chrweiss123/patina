// SPDX-License-Identifier: GPL-3.0-or-later
//! Where the views of the docks stand (`docs/customize.md`): the built-in sidebar panels and the
//! plugins' sidebar views, each in the left or the right dock; a plugin view may also be a pane
//! of the layout or a tab. The choice is kept in `bars.toml` (`[docks]`); a view without one
//! stands where it asks (a plugin: its `default_dock`; a built-in panel: right).
//!
//! The pure part (what a built-in panel is, the side and the width a dock gets) is here; the
//! window's part is `impl App` in this file's second half.

use iced::widget::row;
use iced::{Element, Length};

use crate::bars_store::{self, Side, Stored};
use crate::i18n::tr;
use crate::sidebar::{self, Panel};
use crate::theme::{dim, ButtonKind};
use crate::{App, Message, Win};

/// A sidebar panel of Patina itself.
pub struct Builtin {
    /// The id of its view in `bars.toml`.
    pub view: &'static str,
    /// The title in English (a key of the i18n tables).
    pub title: &'static str,
    /// The module whose switch removes it (`""`: Patina itself).
    pub module: &'static str,
    pub panel: Panel,
    /// The dock it stands in until the user moves it.
    pub default_side: Side,
}

pub const BUILTIN: &[Builtin] = &[
    Builtin {
        view: "runbooks.panel",
        title: "Runbooks",
        module: "",
        panel: Panel::Runbooks,
        default_side: Side::Right,
    },
    Builtin {
        view: "hosts.cockpit",
        title: "Hosts",
        module: "",
        panel: Panel::Hosts,
        default_side: Side::Right,
    },
    Builtin {
        view: "files.tree",
        title: "Files",
        module: "files",
        panel: Panel::Files,
        default_side: Side::Left,
    },
    Builtin {
        view: "ai.chat",
        title: "AI assistant",
        module: "ai",
        panel: Panel::Ai,
        default_side: Side::Right,
    },
    Builtin {
        view: "ai.agent",
        title: "AI agent",
        module: "ai",
        panel: Panel::Agent,
        default_side: Side::Right,
    },
    Builtin {
        view: "search.panel",
        title: "Semantic search",
        module: "ai",
        panel: Panel::Search,
        default_side: Side::Right,
    },
    Builtin {
        view: "remote.panel",
        title: "Remote access",
        module: "relay",
        panel: Panel::Remote,
        default_side: Side::Right,
    },
];

pub fn builtin_of(panel: Panel) -> Option<&'static Builtin> {
    BUILTIN.iter().find(|b| b.panel == panel)
}

pub fn builtin_view(view: &str) -> Option<&'static Builtin> {
    BUILTIN.iter().find(|b| b.view == view)
}

/// What a dock tab shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Panel(Panel),
    /// A plugin and the local id of its view.
    Plugin(String, String),
}

/// A view in a dock: its id in `bars.toml`, its title and what it shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DockView {
    pub id: String,
    pub title: String,
    pub target: Target,
}

/// The width a dock has: the user's, within the limits and what the window leaves for the panes.
pub fn width_of(stored: &Stored, side: Side, window_width: f32) -> f32 {
    let wanted = stored.width[side.index()].map_or(sidebar::WIDTH, |w| w as f32);
    let room = if window_width > 0.0 {
        (window_width * 0.6).max(bars_store::MIN_WIDTH as f32)
    } else {
        bars_store::MAX_WIDTH as f32
    };
    wanted.min(room)
}

/// The width after the handle moved by `delta` pixels (unscaled), clamped.
pub fn width_after(current: f32, delta: f32, side: Side) -> u32 {
    bars_store::clamp_width(match side {
        // The handle of a left dock is on its right edge: moving right grows it.
        Side::Left => current + delta,
        Side::Right => current - delta,
    })
}

impl App {
    /// The edge the active sidebar of `win` is at now.
    pub(crate) fn sidebar_side(&self, win: &Win) -> Side {
        win.sidebar
            .open
            .map_or(Side::Right, |panel| self.panel_side(win, panel))
    }

    /// The edge `panel` stands at: the user's choice, or where it asks.
    pub(crate) fn panel_side(&self, win: &Win, panel: Panel) -> Side {
        if panel == Panel::Plugin {
            return if self.plugin_side_left(win) {
                Side::Left
            } else {
                Side::Right
            };
        }
        builtin_of(panel).map_or(Side::Right, |b| {
            self.bars.side_of(b.view).unwrap_or(b.default_side)
        })
    }

    /// The width of the active sidebar of `win` (unscaled pixels).
    #[cfg(test)]
    pub(crate) fn sidebar_width(&self, win: &Win) -> f32 {
        self.dock_width(win, self.sidebar_side(win))
    }

    /// The width of the dock at `side` (unscaled pixels). With two docks open each keeps to
    /// two fifths of the window, so the panes keep their room.
    pub(crate) fn dock_width(&self, win: &Win, side: Side) -> f32 {
        let window = win.window_width / dim::scaled(1.0);
        let width = width_of(&self.bars.stored, side, window);
        let both = self.dock_panel(win, Side::Left).is_some()
            && self.dock_panel(win, Side::Right).is_some();
        if both && window > 0.0 {
            width.min((window * 0.4).max(bars_store::MIN_WIDTH as f32))
        } else {
            width
        }
    }

    /// Where the panels of two docks stand after a change of the docks (customise mode): a panel
    /// that now shares its edge with the active one goes.
    pub(crate) fn docks_settle(&mut self) {
        let sides: Vec<(Option<Side>, Option<Side>)> = self
            .windows()
            .map(|w| {
                (
                    w.sidebar.open.map(|p| self.panel_side(w, p)),
                    w.sidebar.back.map(|p| self.panel_side(w, p)),
                )
            })
            .collect();
        for (win, (open, back)) in self.windows_mut().zip(sides) {
            if open.is_some() && open == back {
                win.sidebar.back = None;
            }
        }
    }

    /// The views that stand at `side`: the panels of the modules that are on, the plugins' views
    /// of the plugins that run.
    pub(crate) fn dock_views(&self, side: Side) -> Vec<DockView> {
        let mut out = Vec::new();
        for b in BUILTIN {
            let on = b.module.is_empty() || self.modules.is_enabled(b.module);
            if on && self.bars.side_of(b.view).unwrap_or(b.default_side) == side {
                out.push(DockView {
                    id: b.view.to_owned(),
                    title: self.present_text(tr(b.title).to_owned()),
                    target: Target::Panel(b.panel),
                });
            }
        }
        for v in &self.plugins.active.views {
            let Some(plugin) = v.owner.as_str().strip_prefix("plugin.") else {
                continue;
            };
            let Some(local) = v
                .value
                .id
                .as_str()
                .strip_prefix(&format!("plugin.{plugin}."))
            else {
                continue;
            };
            if self.plugin_view_side(v) != Some(side)
                || !self.plugins.find(plugin).is_some_and(|p| p.running())
            {
                continue;
            }
            out.push(DockView {
                id: v.value.id.0.clone(),
                title: self.present_text(self.plugins.text(plugin, v.value.title.as_str())),
                target: Target::Plugin(plugin.to_owned(), local.to_owned()),
            });
        }
        out
    }

    /// The edge a plugin's view stands at: the user's choice, or where it asks. `None` for a
    /// view the user made a pane or a tab.
    pub(crate) fn plugin_view_side(
        &self,
        v: &patina_docks::Owned<patina_docks::SidebarView>,
    ) -> Option<Side> {
        match self.bars.stored.docks.get(v.value.id.as_str()) {
            Some(place) => place.side(),
            None if v.value.default_dock == patina_ids::DockId::LEFT => Some(Side::Left),
            None => Some(Side::Right),
        }
    }

    /// Sets the width of a dock (`None`: the usual one); saved when the handle is let go.
    pub(crate) fn dock_set_width(&mut self, side: Side, width: Option<u32>) {
        self.bars.stored.width[side.index()] = width;
    }

    /// Shows the view `id` of a dock (a click on its tab): it takes its dock's place and the
    /// keyboard; the panel of the other dock stays.
    pub(crate) fn dock_show(&mut self, id: &str) -> iced::Task<Message> {
        let Some(view) = [Side::Left, Side::Right]
            .into_iter()
            .flat_map(|side| self.dock_views(side))
            .find(|v| v.id == id)
        else {
            return iced::Task::none();
        };
        if self.dock_view_open(&self.w, &view) {
            if let Target::Panel(panel) = view.target {
                self.w.sidebar.activate(panel);
            }
            self.w.sidebar.focused = true;
            return iced::Task::none();
        }
        match view.target {
            Target::Panel(panel) => self.toggle_sidebar(panel),
            Target::Plugin(plugin, local) => self.toggle_plugin_panel(&plugin, &local),
        }
    }

    /// Whether `view` is the one its dock shows.
    fn dock_view_open(&self, win: &Win, view: &DockView) -> bool {
        match &view.target {
            Target::Panel(panel) => win.sidebar.shows(*panel),
            Target::Plugin(plugin, local) => {
                win.sidebar.shows(Panel::Plugin)
                    && win.plugin_side.open.as_ref() == Some(&(plugin.clone(), local.clone()))
            }
        }
    }

    /// The tabs of the dock the active sidebar stands in: `None` while one view stands there.
    #[cfg(test)]
    pub(crate) fn dock_tabs<'a>(&'a self, win: &Win) -> Option<Element<'a, Message>> {
        self.dock_tabs_at(win, self.sidebar_side(win))
    }

    /// The tabs of the dock at `side`: `None` while one view stands there.
    pub(crate) fn dock_tabs_at<'a>(
        &'a self,
        win: &Win,
        side: Side,
    ) -> Option<Element<'a, Message>> {
        let views = self.dock_views(side);
        if views.len() < 2 {
            return None;
        }
        let tabs = views.into_iter().map(|v| {
            let kind = if self.dock_view_open(win, &v) {
                ButtonKind::Secondary
            } else {
                ButtonKind::Ghost
            };
            let msg = Message::Sidebar(sidebar::Msg::Show(v.id.clone()));
            crate::overlay::compact_action(v.title, kind, Some(msg))
        });
        // Many views: the tabs wrap to more lines, so the open one is never out of sight.
        Some(
            row(tabs)
                .spacing(dim::space_xs())
                .width(Length::Fill)
                .wrap()
                .vertical_spacing(dim::space_xs())
                .into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_built_in_panel_has_one_id_and_one_title() {
        let mut ids: Vec<&str> = BUILTIN.iter().map(|b| b.view).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), BUILTIN.len());
        for b in BUILTIN {
            assert!(patina_ids::valid_id(b.view), "{}", b.view);
            assert_eq!(builtin_of(b.panel).map(|x| x.view), Some(b.view));
            assert!(!tr(b.title).is_empty());
        }
        // Panel::Plugin is the plugins' frame, not a panel of Patina.
        assert!(builtin_of(Panel::Plugin).is_none());
    }

    #[test]
    fn the_width_is_the_users_within_the_limits_and_the_room() {
        let mut stored = Stored::default();
        assert_eq!(width_of(&stored, Side::Right, 1600.0), sidebar::WIDTH);
        stored.width[Side::Right.index()] = Some(700);
        assert_eq!(width_of(&stored, Side::Right, 1600.0), 700.0);
        assert_eq!(width_of(&stored, Side::Left, 1600.0), sidebar::WIDTH);
        // a small window leaves the panes room
        assert_eq!(width_of(&stored, Side::Right, 1000.0), 600.0);
        assert_eq!(
            width_of(&stored, Side::Right, 100.0),
            bars_store::MIN_WIDTH as f32
        );
        assert_eq!(width_of(&stored, Side::Right, 0.0), 700.0, "size unknown");
    }

    #[test]
    fn the_handle_grows_a_left_dock_to_the_right_and_a_right_one_to_the_left() {
        assert_eq!(width_after(340.0, 30.0, Side::Left), 370);
        assert_eq!(width_after(340.0, 30.0, Side::Right), 310);
        assert_eq!(
            width_after(340.0, -1000.0, Side::Left),
            bars_store::MIN_WIDTH
        );
        assert_eq!(
            width_after(340.0, -5000.0, Side::Right),
            bars_store::MAX_WIDTH
        );
        assert_eq!(
            width_after(340.0, f32::NAN, Side::Left),
            bars_store::MIN_WIDTH
        );
    }
}
