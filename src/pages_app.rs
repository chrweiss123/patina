// SPDX-License-Identifier: GPL-3.0-or-later
//! What the shell widgets tell the app about the tree of the shown tab (`shell::ShellMsg`),
//! and what the app tells them back (the title of a stack item).
//!
//! Only the messages of the widgets in use today are acted on: the tree of a tab has splits
//! and terminal panes. Stacks, docks and the drag of panes by their frame come with the
//! modules that need them; their messages are ignored until then.

use iced::Task;
use patina_layout::Node;

use crate::shell::ShellMsg;
use crate::{App, Message, Tab};

impl App {
    /// A divider of the shown tab moved, or was double clicked. A tmux tab keeps the sizes tmux
    /// gave it.
    pub(crate) fn shell_message(&mut self, message: ShellMsg) -> Task<Message> {
        if self.tab().tmux.is_some() {
            return Task::none();
        }
        match message {
            ShellMsg::Resize { path, index, delta } => {
                self.tab_mut().panes.resize(&path, index, delta);
            }
            ShellMsg::Equalize { path } => {
                self.tab_mut().panes.equalize_at(&path);
            }
            _ => {}
        }
        Task::none()
    }

    /// The title of an item of a stack: the name or the title of its first pane.
    pub(crate) fn stack_title(&self, tab: &Tab, node: &Node) -> String {
        node.leaves()
            .first()
            .and_then(|leaf| tab.panes.get(leaf.id.0))
            .map(|pane| pane.name.clone().unwrap_or_else(|| pane.title.clone()))
            .unwrap_or_default()
    }
}
