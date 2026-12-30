// SPDX-License-Identifier: GPL-3.0-or-later
//! The English titles of the rights of the catalogue, as shown on the card that asks, on the
//! Rights page and in the policy docs. The German texts are in `i18n/de_rights.rs`; a test
//! keeps both in step with the catalogue.

use patina_rights::Subject;

use crate::i18n::{fill, tr};

/// Title and its id of every built-in right.
pub const TITLES: &[(&str, &str)] = &[
    ("dock.sidebar", "Show a sidebar"),
    ("dock.pane", "Show its own pane"),
    ("dock.pane.header", "Add to the pane header"),
    ("dock.pane.footer", "Add to the pane footer"),
    ("dock.mark", "Mark text in the terminal"),
    ("dock.hover", "Show hover cards"),
    ("dock.menu", "Add context menu entries"),
    ("dock.command", "Add commands and shortcuts"),
    ("dock.topbar", "Add to the top bar"),
    ("dock.statusbar", "Add to the status bar"),
    ("dock.settings", "Add a settings page"),
    ("data.channel.publish", "Publish data on a channel"),
    ("data.channel.read", "Read data from a channel"),
    ("events.pane", "Learn when panes open and close"),
    ("events.focus", "Learn which pane has the focus"),
    ("events.host", "Learn which host a pane connects to"),
    ("events.block", "Learn when a command block ends"),
    ("events.cwd", "Learn the working folder of a pane"),
    ("events.prompt", "Learn when the shell shows its prompt"),
    ("events.output", "Learn that a pane produced output"),
    ("events.setting", "Learn when a setting changes"),
    ("events.module", "Learn when a module is switched on or off"),
    ("events.custom", "Receive events of other modules"),
    ("events.rule", "Learn when a rule fires"),
    ("pane.read", "Read the text of a pane"),
    ("pane.selection", "Read the selected text"),
    ("pane.host", "Read the host of a pane"),
    ("pane.send", "Type into a pane"),
    ("pane.git", "Read the git state of a pane"),
    ("commands.invoke", "Run a command of Patina"),
    ("clipboard.write", "Copy to the clipboard"),
    ("clipboard.read", "Read the clipboard"),
    ("clipboard.history", "Keep a clipboard history"),
    ("notify.desktop", "Show desktop notifications"),
    ("notify.toast", "Show messages in the window"),
    ("store.use", "Keep its own data"),
    ("net.fetch", "Reach a server on the network"),
    ("net.token", "Send a stored token to a server"),
    ("inventory.read", "Read the host inventory"),
    ("inventory.provide", "Provide hosts to the inventory"),
    ("snippets.read", "Read the snippets"),
    ("rules.suggest", "Suggest rules"),
    ("ioc.enrich", "Look up indicators of compromise you choose"),
    ("rules.auto", "Run rule commands without asking"),
    ("rules.plugin", "Run rules that came from a plugin"),
    ("fs.read", "Read a file"),
    ("exec.run", "Start a program"),
    ("plugin.fs", "Use the files of the computer"),
    ("secrets.read", "Read a secret"),
    ("secrets.list", "List the names of secrets"),
    ("secrets.write", "Store a secret"),
    ("secrets.export", "Export secrets"),
    ("ai.chat", "Send requests to an AI provider"),
    ("ai.agent.read", "Let the agent read"),
    ("ai.agent.suggest", "Let the agent suggest commands"),
    ("ai.agent.confirm", "Let the agent run commands you confirm"),
    (
        "ai.agent.allowlist",
        "Let the agent run allow-listed commands",
    ),
    (
        "ai.agent.autonomous",
        "Let the agent run commands on its own",
    ),
    ("plugin.install", "Install plugins"),
    ("plugin.run", "Run plugins"),
    ("plugin.trust.repo", "Trust a plugin repository"),
    ("plugin.trust.key", "Trust a signing key"),
    ("plugin.repo.use", "Use a plugin repository"),
    ("plugin.repo.add", "Add a plugin repository"),
    ("updates.check", "Check for new versions"),
    ("updates.install", "Install updates"),
    ("tunnel.start", "Start an SSH tunnel"),
    ("tunnel.listen", "Listen on an address for a tunnel"),
    ("vpn.import", "Import a VPN profile"),
    ("vpn.start", "Start a VPN for a pane"),
    ("vpn.endpoint", "Connect to a VPN server"),
    ("input.history.file", "Keep the input history on disk"),
    ("input.history.memory", "Keep the input history in memory"),
    ("evidence.record", "Record evidence logs"),
    ("session.persist", "Keep shells running in the background"),
    ("ssh.share", "Share ssh connections"),
    ("tmux.connect", "Connect with tmux"),
    ("library.use", "Use a team library"),
    ("remote.relay.connect", "Connect to a relay"),
    ("remote.direct", "Connect directly to a device"),
    ("remote.pair", "Pair with another device"),
    ("remote.view", "Watch panes remotely"),
    ("remote.type", "Type into panes remotely"),
    ("remote.sessions.existing", "Use the open sessions remotely"),
    ("remote.sessions.new", "Start new sessions remotely"),
    ("remote.files", "Reach files remotely"),
    ("share.start", "Share a pane"),
    ("share.guest", "Invite guests to a shared pane"),
    ("share.flagged", "Share a flagged pane"),
    ("share.view", "Watch a shared pane"),
    ("share.type", "Type into a shared pane"),
    ("relay.admin.roles", "Change roles on the relay"),
    ("relay.admin.settings", "Change the settings of the relay"),
    ("relay.admin.features", "Switch features of the relay"),
    ("relay.admin.invite", "Invite people to the relay"),
    ("relay.admin.remove", "Remove people from the relay"),
    ("relay.approve", "Approve new people on the relay"),
    ("relay.block", "Block people on the relay"),
    ("relay.use.remote", "Use remote access over the relay"),
    ("relay.use.session", "Use shared sessions over the relay"),
    ("relay.use.storage", "Use the storage of the relay"),
    ("relay.folder.read", "Read a folder on the relay"),
    ("relay.folder.write", "Write to a folder on the relay"),
    ("relay.folder.manage", "Manage a folder on the relay"),
];

/// Who asks, as a person reads it.
pub fn subject_label(subject: &Subject) -> String {
    match subject {
        Subject::User => tr("You").to_owned(),
        Subject::Plugin(id) => id.to_string(),
        Subject::Lua(id) => fill(tr("{name} (Lua)"), &[("name", id.as_str())]),
        Subject::Ai { .. } => tr("The AI assistant").to_owned(),
        Subject::Script { name } => name.clone(),
        Subject::Relay { role } => role.clone(),
    }
}

/// The title of a right in the language of the user; the id itself for a right without one
/// (a right a module added).
pub fn title(id: &str) -> String {
    TITLES
        .iter()
        .find(|(right, _)| *right == id)
        .map_or_else(|| id.to_owned(), |(_, title)| tr(title).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{tr_in, Lang};
    use patina_rights::Catalog;

    #[test]
    fn every_right_has_a_title_in_both_languages() {
        let catalog = Catalog::builtin();
        let mut ids: Vec<&str> = catalog.entries().map(|e| e.right.as_str()).collect();
        ids.sort_unstable();
        let mut titled: Vec<&str> = TITLES.iter().map(|(id, _)| *id).collect();
        titled.sort_unstable();
        assert_eq!(titled, ids);
        for (id, english) in TITLES {
            assert_ne!(
                tr_in(Lang::De, english),
                *english,
                "{id} has no German title"
            );
        }
    }
}
