// SPDX-License-Identifier: GPL-3.0-or-later
//! The contribution types, one per dock point.

use crate::MarkPattern;
use crate::{Binding, Command, Section};
use patina_ids::{CommandId, DockId, ModuleId, MsgRef, PaneKind, Right, ViewId};
use patina_when::When;
use serde::{Deserialize, Serialize};

/// One dock point. Each has a right of its own (`dock.<point>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockPoint {
    Sidebar,
    Pane,
    PaneHeader,
    PaneFooter,
    Mark,
    Hover,
    Menu,
    /// Commands and key bindings.
    Command,
    TopBar,
    StatusBar,
    Settings,
}

impl DockPoint {
    pub const ALL: [DockPoint; 11] = [
        DockPoint::Sidebar,
        DockPoint::Pane,
        DockPoint::PaneHeader,
        DockPoint::PaneFooter,
        DockPoint::Mark,
        DockPoint::Hover,
        DockPoint::Menu,
        DockPoint::Command,
        DockPoint::TopBar,
        DockPoint::StatusBar,
        DockPoint::Settings,
    ];

    /// The right a plugin needs for this dock point.
    pub fn right(self) -> Right {
        Right(
            match self {
                DockPoint::Sidebar => "dock.sidebar",
                DockPoint::Pane => "dock.pane",
                DockPoint::PaneHeader => "dock.pane.header",
                DockPoint::PaneFooter => "dock.pane.footer",
                DockPoint::Mark => "dock.mark",
                DockPoint::Hover => "dock.hover",
                DockPoint::Menu => "dock.menu",
                DockPoint::Command => "dock.command",
                DockPoint::TopBar => "dock.topbar",
                DockPoint::StatusBar => "dock.statusbar",
                DockPoint::Settings => "dock.settings",
            }
            .to_owned(),
        )
    }
}

/// A view in the left or right dock (mockup 1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SidebarView {
    pub id: ViewId,
    pub title: MsgRef,
    /// An icon name (`[a-z0-9_-]`), never a path or a glyph.
    pub icon: Option<String>,
    pub default_dock: DockId,
    pub min_width: f32,
}

/// A kind of pane (a whole pane or a tab), optionally with a terminal embedded (mockup 2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneType {
    pub kind: PaneKind,
    pub title: MsgRef,
    pub embeds_terminal: bool,
    /// The command that opens a pane of this kind.
    pub opens_with: Option<CommandId>,
}

/// The four bars whose items the user orders in customise mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bar {
    PaneHeader,
    PaneFooter,
    TopBar,
    StatusBar,
}

impl Bar {
    pub const ALL: [Bar; 4] = [
        Bar::TopBar,
        Bar::PaneHeader,
        Bar::PaneFooter,
        Bar::StatusBar,
    ];

    pub fn point(self) -> DockPoint {
        match self {
            Bar::PaneHeader => DockPoint::PaneHeader,
            Bar::PaneFooter => DockPoint::PaneFooter,
            Bar::TopBar => DockPoint::TopBar,
            Bar::StatusBar => DockPoint::StatusBar,
        }
    }
}

/// What a bar item shows. Texts are message ids, colours are token names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemContent {
    Text(MsgRef),
    Badge {
        text: MsgRef,
        color: String,
    },
    /// A button that runs a command (through the rights check of its caller).
    Button {
        label: MsgRef,
        command: CommandId,
    },
    /// A number read from a data channel of the owner.
    Counter {
        label: MsgRef,
        channel: String,
    },
    /// Several numbers of the owner, each with its own label and colour (a counter per
    /// category), read from one data channel as a list.
    Counters {
        labels: Vec<MsgRef>,
        channel: String,
    },
    /// A view tree drawn by the owner.
    View(ViewId),
}

/// An item of a bar.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BarItem {
    /// Unique among the bar items of one owner (over all bars).
    pub id: String,
    pub bar: Bar,
    pub title: MsgRef,
    /// Where it is shown at all, e.g. `pane.is_ssh` for "all ssh panes".
    pub applies: When,
    pub default_on: bool,
    pub order: i32,
    pub content: ItemContent,
}

/// The line under a mark. Colours are token names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Underline {
    #[default]
    None,
    Dotted,
    Dashed,
    Wavy,
    Solid,
}

/// How a mark looks: tokens only.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkStyle {
    pub color: Option<String>,
    pub fill: Option<String>,
    pub underline: Underline,
}

/// A rule that marks text in the terminal (a dotted or coloured mark).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkRule {
    pub id: String,
    pub pattern: MarkPattern,
    pub style: MarkStyle,
    /// The id of a [`HoverCard`] of the same owner shown over a mark.
    pub hover: Option<String>,
    pub applies: When,
}

/// One line of a hover card: a message and an optional colour token. The GUI passes the marked text
/// to the message as the argument `match`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub text: MsgRef,
    pub color: Option<String>,
}

/// A card with text and buttons, from a mark or a link. Never runs code: a button names a command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoverCard {
    pub id: String,
    pub title: MsgRef,
    pub body: Vec<Line>,
    pub buttons: Vec<(MsgRef, CommandId)>,
}

/// Where a context menu entry goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MenuGroup {
    Selection,
    Pane,
    Tools,
    Other,
}

/// An entry of the pane context menu.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MenuItem {
    pub id: String,
    pub title: MsgRef,
    pub command: CommandId,
    pub applies: When,
    pub group: MenuGroup,
}

/// Everything one module adds, by dock point.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Contributions {
    pub views: Vec<SidebarView>,
    pub pane_types: Vec<PaneType>,
    pub header_items: Vec<BarItem>,
    pub footer_items: Vec<BarItem>,
    pub marks: Vec<MarkRule>,
    pub hovers: Vec<HoverCard>,
    pub menu: Vec<MenuItem>,
    pub commands: Vec<Command>,
    pub bindings: Vec<Binding>,
    pub top_items: Vec<BarItem>,
    pub status_items: Vec<BarItem>,
    pub settings: Vec<Section>,
}

impl Contributions {
    /// The dock points this module uses.
    pub fn points(&self) -> Vec<DockPoint> {
        DockPoint::ALL
            .into_iter()
            .filter(|p| self.count(*p) > 0)
            .collect()
    }

    pub(crate) fn count(&self, p: DockPoint) -> usize {
        match p {
            DockPoint::Sidebar => self.views.len(),
            DockPoint::Pane => self.pane_types.len(),
            DockPoint::PaneHeader => self.header_items.len(),
            DockPoint::PaneFooter => self.footer_items.len(),
            DockPoint::Mark => self.marks.len(),
            DockPoint::Hover => self.hovers.len(),
            DockPoint::Menu => self.menu.len(),
            DockPoint::Command => self.commands.len() + self.bindings.len(),
            DockPoint::TopBar => self.top_items.len(),
            DockPoint::StatusBar => self.status_items.len(),
            DockPoint::Settings => self.settings.len(),
        }
    }

    /// Drops what `allowed` refuses; returns the dock points that lost something.
    pub fn retain_points(&mut self, allowed: impl Fn(DockPoint) -> bool) -> Vec<DockPoint> {
        let dropped: Vec<DockPoint> = self.points().into_iter().filter(|p| !allowed(*p)).collect();
        for p in &dropped {
            match p {
                DockPoint::Sidebar => self.views.clear(),
                DockPoint::Pane => self.pane_types.clear(),
                DockPoint::PaneHeader => self.header_items.clear(),
                DockPoint::PaneFooter => self.footer_items.clear(),
                DockPoint::Mark => self.marks.clear(),
                DockPoint::Hover => self.hovers.clear(),
                DockPoint::Menu => self.menu.clear(),
                DockPoint::Command => {
                    self.commands.clear();
                    self.bindings.clear();
                }
                DockPoint::TopBar => self.top_items.clear(),
                DockPoint::StatusBar => self.status_items.clear(),
                DockPoint::Settings => self.settings.clear(),
            }
        }
        dropped
    }

    /// True when `owner` owns `id`: the id is `owner` itself or starts with `owner.`.
    pub fn owns(owner: &ModuleId, id: &str) -> bool {
        id.strip_prefix(owner.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    }
}
