// SPDX-License-Identifier: GPL-3.0-or-later
//! The `broadcast` module: one input to many panes. A broadcast is a ring of panes (in any tab or
//! window); typing, pasting, snippets and the input line go to every member that takes part.
//!
//! * `module.rs`: the manifest: commands, shortcuts, what happens when it goes off;
//! * `ring.rs`: the ring of panes, the input line, the badge and the confirmation;
//! * `app.rs`: the app side (rings across windows, the menu, the selection, the cards);
//! * `menu.rs`, `pick.rs`, `save.rs`, `saved.rs`, `history.rs`, `filter.rs`: the broadcast menu, the
//!   selection of panes, saved selections, the history of commands and the pane patterns;
//! * `locales/{en,de}.ftl`: the module's own texts.

pub(crate) mod app;
pub(crate) mod filter;
pub(crate) mod history;
pub(crate) mod menu;
mod module;
pub(crate) mod pick;
pub(crate) mod ring;
pub(crate) mod save;
pub(crate) mod saved;

pub(super) use module::MODULE;

/// The title of the palette entry of `id` when it depends on the state: "Exclude / Include this
/// pane" follows whether the focused pane is left out (`excluded`).
pub(crate) fn palette_title(
    id: &str,
    excluded: Option<bool>,
    lang: crate::i18n::Lang,
) -> Option<&'static str> {
    (id == "broadcast.pane.toggle").then_some(())?;
    Some(crate::modules::mt_in(
        lang,
        ID,
        if excluded? {
            "cmd-broadcast-pane-toggle-include"
        } else {
            "cmd-broadcast-pane-toggle-exclude"
        },
    ))
}

/// The module's id, owner of its commands.
pub(crate) const ID: &str = "broadcast";

#[cfg(test)]
mod tests;
