// SPDX-License-Identifier: GPL-3.0-or-later
//! Text a plugin types into a pane (`pane.send`). The right is asked at every use (the rights
//! engine), and the text goes through the same question as text of a rule: a pane that is live
//! (or several panes) asks first, showing the whole text and naming the plugin. The plugin's call
//! returns when the question is on screen, not when the user answered.

use std::time::Instant;

use patina_ids::PluginId;
use patina_plugin_host::wit::patina::plugin::types::{Error, ErrorCode};

use super::api::error;
use crate::guard;
use crate::i18n::{fill, tr};
use crate::modules::broadcast::ring::Origin;
use crate::App;

/// Whether `text` may be typed into a pane: not empty, at most 64 KiB, no control characters
/// except line break and tab, nothing that reorders or hides text.
pub(crate) fn send_text_ok(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= patina_plugin_host::limits::MAX_SEND
        && !text.chars().any(|c| {
            (c.is_control() && c != '\n' && c != '\t') || crate::cleantext::is_invisible_format(c)
        })
}

fn first_line(text: &str) -> String {
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    if lines.next().is_some() {
        format!("{first} …")
    } else {
        first.to_owned()
    }
}

impl App {
    pub(crate) fn plugin_send(
        &mut self,
        plugin: &PluginId,
        pane: crate::PaneId,
        text: &str,
    ) -> Result<(), Error> {
        let refused = |m: &str| Err(error(ErrorCode::Denied, m));
        if !send_text_ok(text) {
            return refused("this text cannot be typed");
        }
        let Some(target) = self.any_pane(pane) else {
            return Err(error(ErrorCode::Unavailable, "no such pane"));
        };
        // Plugins never type into a tunnel console or a pane without a terminal.
        if target.is_tunnel() || target.is_content_only() {
            return refused("this pane takes no text");
        }
        let sender = crate::plugin::Sender {
            name: plugin.0.clone(),
            title: self.plugin_title(&plugin.0),
        };
        let limit = self.plugins.send_limit(&plugin.0);
        if !limit.allow(Instant::now()) {
            return Err(error(
                ErrorCode::Unavailable,
                "too much text sent in a short time",
            ));
        }
        // One question at a time: nothing is typed while another one is open.
        if self.w.pending_run.is_some()
            || self.w.pending_paste.is_some()
            || self.w.snippet_card.is_some()
            || self.w.snippet_scope_confirm.is_some()
            || self.w.link_confirm.is_some()
        {
            self.show_toast(fill(
                tr("Plugin “{plugin}” wanted to send text while a question was open."),
                &[("plugin", &sender.title)],
            ));
            return Err(error(ErrorCode::Unavailable, "another question is open"));
        }
        // A line break at the end is the Enter key; the text itself is typed as it is.
        let enter = text.ends_with('\n');
        let body = text.strip_suffix('\n').unwrap_or(text);
        let origin = Origin::Plugin(pane, enter);
        let targets = self.input_targets(origin);
        // A question in another window may hold some of the targets (a broadcast spans windows).
        if targets.is_empty() || self.held_elsewhere(&targets) {
            return Err(error(
                ErrorCode::Unavailable,
                "the pane cannot take text now",
            ));
        }
        // The targets can be in any window: the question names all of them.
        let live = targets
            .iter()
            .any(|id| self.any_pane(*id).is_some_and(|p| self.guard_live(p)));
        if live || targets.len() > 1 || body.contains('\n') {
            let hosts = targets
                .iter()
                .filter_map(|id| self.any_pane(*id))
                .map(Self::pane_label)
                .collect();
            self.w.menu = None;
            self.w.profile_menu = None;
            self.w.pending_run = Some(guard::PendingRun {
                origin,
                bytes: body.as_bytes().to_vec(),
                targets,
                warning: guard::LiveWarning {
                    line: first_line(body),
                    rule: String::new(),
                    hosts,
                    uncertain: false,
                    plugin: Some(sender),
                    from_rule: None,
                    after_rule: None,
                },
            });
            // Cancel (the first button) has the focus; Enter keeps cancelling.
            self.w.confirm_focus = crate::focus::Ring::starting_at(0);
            crate::focus::clear(crate::focus::Scope::RunConfirm);
            return Ok(());
        }
        self.deliver(&targets, body.as_bytes(), origin);
        Ok(())
    }
}
