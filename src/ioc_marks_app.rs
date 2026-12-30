// SPDX-License-Identifier: GPL-3.0-or-later
//! IOC marks in the app (see `ioc_marks.rs`): the setting, the marked value under a right
//! click and the menu's copies ("Copy IOC", "Copy IOC defanged"; masked in presentation mode
//! before they are defanged).

use alacritty_terminal::grid::Dimensions;
use iced::{Point, Task};

use crate::ioc_marks::Marker;
use crate::iocs::{self, Kind};
use crate::session::PaneId;
use crate::view::CellMetrics;
use crate::{hostcopy, App, Message, Pane};

/// The marked value under the right click, kept while the menu is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub pane: PaneId,
    pub kind: Kind,
    pub value: String,
}

/// The marked value under `position` (window coordinates) in `pane`, drawn with cells of
/// `metrics`.
pub fn at_click(
    marker: &Marker,
    pane: &Pane,
    position: Point,
    metrics: CellMetrics,
) -> Option<Target> {
    let origin = pane.origin.get()?;
    let column = ((position.x - origin.x) / metrics.width).floor();
    let row = ((position.y - origin.y) / metrics.height).floor();
    let term = pane.session.term.lock();
    if column < 0.0
        || row < 0.0
        || column as usize >= term.columns()
        || row as usize >= term.screen_lines()
    {
        return None;
    }
    let line = row as i32 - term.grid().display_offset() as i32;
    let (kind, value) = marker.value_at(&*term, line, column as usize)?;
    Some(Target {
        pane: pane.id,
        kind,
        value,
    })
}

/// The marks in the app: the shared cache and the switch as last applied.
#[derive(Default)]
pub struct State {
    pub marker: Marker,
    pub(crate) applied: Option<bool>,
}

impl App {
    /// The marker for `pane` while IOC marks are on.
    pub(crate) fn ioc_marker(&self, _pane: &Pane) -> Option<&Marker> {
        self.settings
            .terminal
            .mark_iocs
            .then_some(&self.ioc_marks.marker)
    }

    /// After the settings changed: the panes are drawn anew when the switch changed.
    pub(crate) fn apply_ioc_marks(&mut self) {
        let on = self.settings.terminal.mark_iocs;
        if self.ioc_marks.applied != Some(on) {
            self.ioc_marks.applied = Some(on);
            self.clear_pane_caches();
        }
    }

    /// The marked value of the open menu, if it belongs to `pane`.
    fn take_ioc_mark(&mut self, pane: PaneId) -> Option<Target> {
        self.w
            .ioc_mark_menu
            .take()
            .filter(|target| target.pane == pane)
    }

    /// "Copy IOC" (`defanged`: "Copy IOC defanged"): the marked value into the clipboard. In
    /// presentation mode it is masked first, then defanged.
    pub(crate) fn menu_copy_ioc(&mut self, pane: PaneId, defanged: bool) -> Task<Message> {
        let Some(target) = self.take_ioc_mark(pane) else {
            return Task::none();
        };
        let value = self.present_copy(target.value);
        let value = if defanged {
            iocs::defang(target.kind, &value)
        } else {
            value
        };
        self.show_toast(hostcopy::copied_one_hint(&value));
        self.copy_to_clipboard(value)
    }
}
