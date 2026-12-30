// SPDX-License-Identifier: GPL-3.0-or-later
//! The kinds of pane (`Leaf.kind` of the layout tree). `terminal` is the only kind this build
//! draws; a plugin view in a pane is a terminal leaf with a view in its state.
//!
//! A leaf of another kind, for instance a pane of a module that is off or a plugin that is gone,
//! does not crash anything and is not lost: it comes back as a placeholder that says the pane
//! type is not available, keeps its place in the tree, and is saved again with the kind and the
//! state it had. Closing it works as for any pane.

use iced::widget::{column, container, mouse_area};
use iced::{Element, Length, Padding};
use patina_ids::PaneKind;
use patina_layout::Leaf;

use crate::i18n::tr;
use crate::present_view::text;
use crate::session::GridSize;
use crate::session::PaneId;
use crate::session_state::PaneSnap;
use crate::theme::{self, dim, PaneKind as Look};
use crate::{App, Message, Pane, PaneCtx, Session};

/// A pane of a kind this build does not draw: what it was saved as.
#[derive(Clone, Debug, PartialEq)]
pub struct Foreign {
    pub kind: PaneKind,
    pub state: serde_json::Value,
}

impl Pane {
    /// Whether the pane shows no terminal: a plugin view or a pane of an unknown kind. Nothing
    /// types into it, no broadcast, rule or plugin reads it.
    pub(crate) fn is_content_only(&self) -> bool {
        self.plugin_view.is_some() || self.foreign.is_some()
    }

    /// The leaf the pane is saved as.
    pub(crate) fn saved_leaf(&self, terminal: impl FnOnce() -> PaneSnap) -> Leaf {
        match &self.foreign {
            Some(foreign) => Leaf {
                id: patina_ids::PaneId(self.id),
                kind: foreign.kind.clone(),
                state: foreign.state.clone(),
            },
            None => terminal().leaf(self.id),
        }
    }
}

impl App {
    /// A placeholder pane for a leaf of kind `kind` with `state`. `None` when there is no room
    /// for one more idle pane.
    pub(crate) fn foreign_pane(
        &mut self,
        size: GridSize,
        kind: PaneKind,
        state: serde_json::Value,
    ) -> Option<Pane> {
        // No process, no PTY: only the most panes in all count (see `recovery_app.rs`).
        if self.idle_pane_limit_reached() {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        let session = Session::idle(
            id,
            size,
            crate::cell_pixels(self.metrics),
            self.tx.clone(),
            self.fx.options.clone(),
        );
        let mut pane = Pane::new(id, session);
        // Not a shell: nothing follows its foreground, nothing may type into it.
        pane.launched = true;
        pane.status = crate::connection::Status::Disconnected;
        pane.title = tr("Pane type not available").to_owned();
        pane.foreign = Some(Foreign { kind, state });
        // A preview pane shows its file (the view lives in `App::previews`).
        self.preview_attach(&mut pane);
        Some(pane)
    }

    /// What a pane of an unknown kind shows.
    pub(crate) fn foreign_content<'a>(
        &'a self,
        ctx: &PaneCtx,
        pane: &'a Pane,
        foreign: &'a Foreign,
        focused: bool,
    ) -> Element<'a, Message> {
        let id: PaneId = pane.id;
        if let Some(content) = self.preview_content(ctx, id, focused) {
            return content;
        }
        let body = column![
            text(tr("Pane type not available"))
                .size(dim::font_ui())
                .font(crate::fonts::UI_SEMIBOLD),
            text(foreign.kind.as_str().to_owned()).size(dim::font_ui()),
            text(tr(
                "The module of this pane type is off or missing. The pane keeps its place and its data."
            ))
            .size(dim::font_ui()),
        ]
        .spacing(dim::space_s())
        .width(Length::Fill)
        .height(Length::Fill);
        let look = if focused && ctx.several {
            Look::Active
        } else {
            Look::Normal
        };
        let framed = container(body)
            .padding(Padding {
                top: crate::pane_padding_y(),
                bottom: crate::pane_padding_y(),
                left: crate::pane_padding_x(),
                right: crate::pane_padding_x(),
            })
            .width(Length::Fill)
            .height(Length::Fill)
            .style(theme::pane_style_in(look, None));
        mouse_area(framed).on_press(Message::FocusPane(id)).into()
    }
}
