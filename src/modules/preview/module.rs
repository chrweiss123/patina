// SPDX-License-Identifier: GPL-3.0-or-later
//! The module `preview`: what the file preview adds at the dock points. Its commands are the
//! `preview.*` rows of `commands_table.rs` (owned by `preview`; the manifest picks them up) and
//! its settings the section `preview` of the settings table, so the module has only the pane
//! type of its own to bring.
//!
//! Switched off, the module adds nothing: no command in the palette, no shortcut, no entry in the
//! context menu (the app hides it with the module), no settings section, and the open previews
//! are dropped from memory. A pane that is already open keeps its place and its path (it shows
//! the placeholder of an unknown pane type); switched on again, the pane gets its view back.

use patina_docks::{Contributions, PaneType};
use patina_ids::{CommandId, MsgRef, PaneKind};

use crate::modules::Builtin;
use crate::{App, Message};
use iced::Task;

pub const ID: &str = "preview";
/// The `Leaf.kind` of a preview pane.
pub const PANE_KIND: &str = "preview";

pub(crate) const MODULE: Builtin = Builtin {
    id: ID,
    needs: &[],
    default_on: true,
    en: include_str!("locales/en.ftl"),
    de: include_str!("locales/de.ftl"),
    contributes,
    on_enable: |app| app.preview_reattach(),
    on_disable,
    run,
};

fn contributes() -> Contributions {
    Contributions {
        pane_types: vec![PaneType {
            kind: PaneKind(PANE_KIND.into()),
            title: MsgRef::new("pane-title"),
            embeds_terminal: false,
            opens_with: Some(CommandId("preview.open".into())),
        }],
        ..Contributions::default()
    }
}

/// The commands run through the table (`run_handler` sends `preview.*` to the preview code), so
/// the module has no handler of its own.
fn run(_: &mut App, _: &str) -> Option<Task<Message>> {
    None
}

/// Switched off: the views of the open previews and their reads are dropped.
fn on_disable(app: &mut App) {
    app.previews.clear();
}

/// The settings as the module's code reads them.
pub fn settings_of(max_mib: i64, follow: bool, wrap: bool) -> super::view::Settings {
    super::view::Settings {
        max_bytes: (max_mib.clamp(1, 8) as usize) << 20,
        follow,
        wrap,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_are_clamped() {
        assert_eq!(settings_of(100, true, false).max_bytes, 8 << 20);
        assert_eq!(settings_of(0, false, true).max_bytes, 1 << 20);
    }

    #[test]
    fn the_module_has_its_pane_type_and_all_its_rows() {
        let manifest = MODULE.manifest();
        assert_eq!(manifest.contributes.pane_types.len(), 1);
        for name in [
            "open",
            "selection",
            "reload",
            "find",
            "copy",
            "source",
            "wrap",
            "follow",
        ] {
            assert!(
                manifest
                    .contributes
                    .commands
                    .iter()
                    .any(|c| c.id.as_str() == format!("preview.{name}")),
                "{name}"
            );
        }
    }
}
