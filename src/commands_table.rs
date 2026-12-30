// SPDX-License-Identifier: GPL-3.0-or-later
//! The table of all commands of the application: the one place that says what a command is
//! called, who owns it, how it reads in English, where it applies, which right a plugin needs
//! and which chord it has by default. `commands_app.rs` turns it into the registry.
//!
//! The first [`ACTIONS`] rows are the 65 shortcuts of Patina 2.x, in the order of
//! [`crate::keymap::Action`] (the typed handle of one of these rows); the rows after them are
//! the fixed entries of the palette and the context menu. `docs/commands.md` lists the 2.x name
//! of each shortcut next to its id.
//!
//! * `when` says where the command runs: from a shortcut, the palette, a menu, a plugin or a
//!   script. It reads the context keys documented in `docs/commands.md`.
//! * `palette` says when the command is offered in the command palette: `None` never, `""`
//!   always, else an expression of the same keys (it may be narrower than `when`: copying runs
//!   without a selection, but the palette offers it only with one).
//! * Titles are English texts of the existing i18n tables; the Fluent id of a title is
//!   `cmd-<id with dashes>` (see [`Row::title_key`]), the form the Fluent catalogues of 3.0 use.

use crate::palette_entries::Command as Fixed;

/// One command.
#[derive(Clone, Copy, Debug)]
pub struct Row {
    /// `pane.split.right`: lower-case words joined by dots.
    pub id: &'static str,
    /// The module that owns it in 3.0; `core` for the shell itself.
    pub owner: &'static str,
    /// The title in English (a key of the i18n tables).
    pub english: &'static str,
    /// Where it runs (a `when` expression).
    pub when: &'static str,
    /// Where the palette offers it (`None`: never).
    pub palette: Option<&'static str>,
    /// The right a plugin, script or the AI needs to run it.
    pub right: &'static str,
    /// The default chord, in the text form of the config.
    pub chord: Option<&'static str>,
    /// A held shortcut repeats it (moving, zooming, word keys).
    pub repeats: bool,
}

impl Row {
    /// The Fluent id of the title.
    pub fn title_key(&self) -> String {
        format!("cmd-{}", self.id.replace('.', "-"))
    }

    /// The first word of the id: the palette's category.
    pub fn category(&self) -> &'static str {
        self.id.split('.').next().unwrap_or(self.id)
    }
}

/// Where the commands of a preview pane apply.
const PREVIEW: &str = "pane.kind == \"preview\"";

/// The right most commands need from a plugin: the user's grant of "run commands by name".
const INVOKE: &str = "commands.invoke";

const fn row(
    id: &'static str,
    english: &'static str,
    chord: Option<&'static str>,
    palette: Option<&'static str>,
) -> Row {
    Row {
        id,
        owner: "core",
        english,
        when: "",
        palette,
        right: INVOKE,
        chord,
        repeats: false,
    }
}

impl Row {
    const fn owner(mut self, owner: &'static str) -> Row {
        self.owner = owner;
        self
    }
    const fn when(mut self, when: &'static str) -> Row {
        self.when = when;
        self
    }
    const fn right(mut self, right: &'static str) -> Row {
        self.right = right;
        self
    }
    const fn repeats(mut self) -> Row {
        self.repeats = true;
        self
    }
}

/// How many rows are shortcuts of 2.x (the rows of `Action::ALL`).
pub const ACTIONS: usize = 65;

/// All commands, the 2.x shortcuts first.
pub static ROWS: &[Row] = &[
    // --- the 65 shortcuts of 2.x, in the order of `Action::ALL` ---
    row("tab.new", "New tab", Some("ctrl+shift+t"), Some("")),
    row("window.new", "New window", Some("ctrl+shift+m"), Some("")),
    row(
        "tab.next",
        "Next tab",
        Some("ctrl+pagedown"),
        Some("tabs.several"),
    )
    .repeats(),
    row(
        "tab.prev",
        "Previous tab",
        Some("ctrl+pageup"),
        Some("tabs.several"),
    )
    .repeats(),
    row(
        "tab.move.left",
        "Move tab left",
        Some("ctrl+shift+pageup"),
        Some("tabs.several"),
    )
    .repeats(),
    row(
        "tab.move.right",
        "Move tab right",
        Some("ctrl+shift+pagedown"),
        Some("tabs.several"),
    )
    .repeats(),
    row(
        "pane.split.down",
        "Split below",
        Some("ctrl+shift+o"),
        Some(""),
    ),
    row(
        "pane.split.right",
        "Split beside",
        Some("ctrl+shift+e"),
        Some(""),
    ),
    row("pane.close", "Close pane", Some("ctrl+shift+w"), Some("")),
    row(
        "pane.focus.left",
        "Focus pane left",
        Some("alt+left"),
        Some("panes.several"),
    )
    .repeats(),
    row(
        "pane.focus.right",
        "Focus pane right",
        Some("alt+right"),
        Some("panes.several"),
    )
    .repeats(),
    row(
        "pane.focus.up",
        "Focus pane above",
        Some("alt+up"),
        Some("panes.several"),
    )
    .repeats(),
    row(
        "pane.focus.down",
        "Focus pane below",
        Some("alt+down"),
        Some("panes.several"),
    )
    .repeats(),
    row("edit.copy", "Copy", Some("ctrl+shift+c"), Some("selection")),
    row("edit.paste", "Paste", Some("ctrl+shift+v"), Some("")).right("pane.send"),
    row(
        "edit.select-all",
        "Select all",
        Some("ctrl+shift+a"),
        Some(""),
    ),
    row("search.pane", "Search", Some("ctrl+shift+f"), Some("")),
    row(
        "search.all",
        "Search in all panes",
        Some("ctrl+shift+g"),
        Some(""),
    ),
    row(
        "input.word.delete-left",
        "Delete word left",
        Some("ctrl+backspace"),
        None,
    )
    .when("!pane.alt_screen")
    .right("pane.send")
    .repeats(),
    row(
        "input.word.delete-right",
        "Delete word right",
        Some("ctrl+delete"),
        None,
    )
    .when("!pane.alt_screen")
    .right("pane.send")
    .repeats(),
    row("input.word.left", "Word left", Some("ctrl+left"), None)
        .when("!pane.alt_screen")
        .right("pane.send")
        .repeats(),
    row("input.word.right", "Word right", Some("ctrl+right"), None)
        .when("!pane.alt_screen")
        .right("pane.send")
        .repeats(),
    row("view.zoom.in", "Zoom in", Some("ctrl+plus"), Some("")).repeats(),
    row("view.zoom.out", "Zoom out", Some("ctrl+minus"), Some("")).repeats(),
    row("view.zoom.reset", "Reset zoom", Some("ctrl+0"), Some("")),
    row("pane.rename", "Rename pane", Some("ctrl+shift+r"), Some("")),
    row("settings.open", "Settings", Some("ctrl+comma"), Some("")),
    row(
        "hosts.open",
        "Open host list…",
        Some("ctrl+shift+l"),
        Some(""),
    ),
    row(
        "broadcast.menu",
        "Broadcast menu",
        Some("ctrl+shift+b"),
        Some(""),
    )
    .owner("broadcast"),
    row(
        "broadcast.input.toggle",
        "Toggle broadcast input line",
        Some("ctrl+shift+i"),
        Some(""),
    )
    .owner("broadcast"),
    row(
        "editor.toggle",
        "Toggle input editor",
        Some("ctrl+shift+j"),
        Some(""),
    ),
    row(
        "hosts.connect",
        "Connect to host",
        Some("ctrl+shift+h"),
        Some(""),
    ),
    row(
        "prompt.prev",
        "Previous prompt",
        Some("ctrl+shift+up"),
        Some("pane.prompt_marks"),
    )
    .when("pane.prompt_marks")
    .repeats(),
    row(
        "prompt.next",
        "Next prompt",
        Some("ctrl+shift+down"),
        Some("pane.prompt_marks"),
    )
    .when("pane.prompt_marks")
    .repeats(),
    row(
        "prompt.failed.prev",
        "Previous failed command",
        Some("shift+alt+up"),
        Some("pane.failed_blocks"),
    )
    .when("pane.failed_blocks")
    .repeats(),
    row(
        "prompt.failed.next",
        "Next failed command",
        Some("shift+alt+down"),
        Some("pane.failed_blocks"),
    )
    .when("pane.failed_blocks")
    .repeats(),
    row(
        "palette.open",
        "Command palette",
        Some("ctrl+shift+p"),
        None,
    ),
    row(
        "pane.maximize",
        "Maximise pane",
        Some("ctrl+shift+x"),
        Some("panes.several || panes.maximised"),
    ),
    row(
        "pane.move.left",
        "Move pane left",
        Some("ctrl+shift+alt+left"),
        Some("panes.several && !panes.maximised"),
    )
    .repeats(),
    row(
        "pane.move.right",
        "Move pane right",
        Some("ctrl+shift+alt+right"),
        Some("panes.several && !panes.maximised"),
    )
    .repeats(),
    row(
        "pane.move.up",
        "Move pane up",
        Some("ctrl+shift+alt+up"),
        Some("panes.several && !panes.maximised"),
    )
    .repeats(),
    row(
        "pane.move.down",
        "Move pane down",
        Some("ctrl+shift+alt+down"),
        Some("panes.several && !panes.maximised"),
    )
    .repeats(),
    row(
        "bars.focus",
        "Focus the notice bar",
        Some("ctrl+shift+n"),
        Some("bars"),
    ),
    row("snippets.open", "Snippets…", Some("ctrl+shift+s"), None),
    row("tab.rename", "Rename tab", Some("ctrl+f2"), Some("")),
    row("tab.close", "Close tab", Some("ctrl+f4"), Some("")),
    row("menu.context", "Open context menu", Some("shift+f10"), None),
    row(
        "shortcuts.show",
        "Show keyboard shortcuts",
        Some("f1"),
        Some(""),
    )
    .when("!(key.bare && pane.alt_screen)"),
    row(
        "reopen.closed",
        "Reopen closed tab or pane",
        Some("ctrl+shift+alt+t"),
        Some("closed.any"),
    ),
    row(
        "bookmark.toggle",
        "Toggle bookmark",
        Some("ctrl+shift+k"),
        Some("!pane.alt_screen"),
    )
    .when("!pane.alt_screen"),
    row(
        "bookmark.prev",
        "Previous bookmark",
        Some("alt+pageup"),
        Some("pane.bookmarks"),
    )
    .when("!pane.alt_screen && pane.bookmarks")
    .repeats(),
    row(
        "bookmark.next",
        "Next bookmark",
        Some("alt+pagedown"),
        Some("pane.bookmarks"),
    )
    .when("!pane.alt_screen && pane.bookmarks")
    .repeats(),
    row(
        "case.evidence.toggle",
        "Start or stop the evidence log",
        Some("ctrl+shift+alt+l"),
        Some("pane.recordable"),
    )
    .owner("case")
    .when("pane.recordable")
    .right("evidence.record"),
    row(
        "rules.pause",
        "Pause or resume automatic rules",
        Some("ctrl+shift+z"),
        Some("automatic"),
    )
    .when("automatic")
    .right("rules.auto"),
    row(
        "case.open",
        "Case file…",
        Some("ctrl+shift+alt+c"),
        Some(""),
    )
    .owner("case"),
    row(
        "runbooks.toggle",
        "Show or hide runbooks",
        Some("ctrl+shift+alt+b"),
        Some(""),
    ),
    row(
        "jobs.overview",
        "Job overview",
        Some("ctrl+shift+alt+j"),
        Some(""),
    ),
    row(
        "presentation.toggle",
        "Presentation mode on or off",
        Some("ctrl+shift+alt+p"),
        Some(""),
    )
    .owner("presentation"),
    row(
        "workspace.switch",
        "Switch workspace…",
        Some("ctrl+shift+alt+w"),
        Some(""),
    ),
    row(
        "cockpit.toggle",
        "Show or hide the host cockpit",
        Some("ctrl+shift+alt+h"),
        Some(""),
    ),
    row(
        "files.toggle",
        "Show or hide the file browser",
        Some("ctrl+shift+alt+f"),
        Some(""),
    )
    .owner("files"),
    row(
        "ai.toggle",
        "Show or hide the AI assistant",
        Some("ctrl+shift+alt+a"),
        Some(""),
    )
    .owner("ai")
    .right("ai.chat"),
    row(
        "filler.insert",
        "Insert the saved password",
        Some("ctrl+shift+alt+k"),
        Some(""),
    )
    .owner("filler")
    .when("pane.password_prompt")
    .right("secrets.read"),
    row(
        "panel.plugin.toggle",
        "Show or hide a plugin sidebar",
        Some("ctrl+shift+alt+g"),
        Some(""),
    ),
    row(
        "clipboard.history",
        "Clipboard history…",
        Some("ctrl+shift+alt+v"),
        Some(""),
    )
    .owner("clipboard")
    .right("clipboard.history"),
    // --- the fixed entries of the palette and the context menu ---
    row("terminal.reset", "Reset terminal", None, Some("")),
    row(
        "edit.copy.markdown",
        "Copy selection as Markdown",
        None,
        Some("selection && setting.copy_markdown"),
    )
    .when("selection"),
    row(
        "selection.compare.mark",
        "Mark selection for comparison",
        None,
        Some("selection"),
    )
    .when("selection"),
    row(
        "selection.compare.run",
        "Compare selection with marked output",
        None,
        Some("selection"),
    )
    .when("selection"),
    row(
        "pane.zoom.reset",
        "Reset pane zoom",
        None,
        Some("pane.zoomed"),
    ),
    row(
        "scrollback.save",
        "Save scrollback to a file",
        None,
        Some("!pane.alt_screen"),
    )
    .when("!pane.alt_screen"),
    row(
        "scrollback.view",
        "Open scrollback in a new pane",
        None,
        Some("!pane.alt_screen && pane.viewer"),
    )
    .when("!pane.alt_screen"),
    row(
        "bookmark.show",
        "Show bookmarks",
        None,
        Some("pane.bookmarks"),
    ),
    row(
        "bookmark.clear",
        "Remove all bookmarks",
        None,
        Some("pane.bookmarks"),
    ),
    row(
        "ssh.shared.disconnect",
        "Disconnect shared connection",
        None,
        Some("pane.shared_connection"),
    )
    .when("pane.is_ssh && pane.shared_connection"),
    row(
        "hosts.docs.open",
        "Open documentation",
        None,
        Some("pane.host_docs"),
    ),
    row(
        "watch.open",
        "Watch command…",
        None,
        Some("pane.watchable || pane.watching"),
    ),
    row("watch.stop", "Stop watch", None, Some("pane.watching")),
    row(
        "editor.history.clear",
        "Delete the input history of this host",
        None,
        Some("pane.editor_history"),
    ),
    row(
        "tmux.connect",
        "Connect with tmux",
        None,
        Some("tmux.can_connect"),
    )
    .when("pane.is_ssh")
    .right("tmux.connect"),
    row(
        "tmux.reconnect",
        "Reconnect tmux",
        None,
        Some("tmux.can_reconnect"),
    )
    .when("pane.is_ssh")
    .right("tmux.connect"),
    row(
        "tmux.window.new",
        "New tmux window",
        None,
        Some("tmux.attached"),
    )
    .right("tmux.connect"),
    row(
        "tmux.detach",
        "Detach from tmux",
        None,
        Some("tmux.attached"),
    )
    .right("tmux.connect"),
    row("case.evidence.logs", "Evidence logs…", None, Some("")).owner("case"),
    row("case.new", "New case…", None, Some("")).owner("case"),
    row("case.list", "Open case…", None, Some("")).owner("case"),
    row("case.add.pane", "Add pane to case", None, Some("")).owner("case"),
    row("case.add.note", "Add note to case", None, Some("")).owner("case"),
    row(
        "case.add.bookmarks",
        "Add bookmarks to case",
        None,
        Some(""),
    )
    .owner("case"),
    row("case.check", "Check case file", None, Some("")).owner("case"),
    row("case.export", "Export case…", None, Some("")).owner("case"),
    row("soc.timeline", "Timeline of all panes…", None, Some("")).owner("soc"),
    row("soc.triage", "Run a triage set…", None, Some("")).owner("soc"),
    row("soc.decode", "Decode selection", None, Some("selection"))
        .owner("soc")
        .when("selection"),
    row("soc.iocs.find", "Find IOCs", None, Some("")).owner("soc"),
    row("preview.open", "Open preview…", None, Some("")).owner("preview"),
    row("preview.selection", "Preview file", None, Some("selection"))
        .owner("preview")
        .when("selection"),
    row(
        "preview.reload",
        "Read the previewed file again",
        None,
        Some(PREVIEW),
    )
    .owner("preview")
    .when(PREVIEW),
    row("preview.find", "Search in the preview", None, Some(PREVIEW))
        .owner("preview")
        .when(PREVIEW),
    row("preview.copy", "Copy from the preview", None, Some(PREVIEW))
        .owner("preview")
        .when(PREVIEW),
    row(
        "preview.source",
        "Preview: show the text or the formatted view",
        None,
        Some(PREVIEW),
    )
    .owner("preview")
    .when(PREVIEW),
    row(
        "preview.wrap",
        "Preview: wrap long lines",
        None,
        Some(PREVIEW),
    )
    .owner("preview")
    .when(PREVIEW),
    row(
        "preview.follow",
        "Preview: follow the end of the file",
        None,
        Some(PREVIEW),
    )
    .owner("preview")
    .when(PREVIEW),
    row("soc.iocs.copy", "Copy IOC", None, None).owner("soc"),
    row("soc.iocs.copy-defanged", "Copy IOC defanged", None, None).owner("soc"),
    row(
        "broadcast.start.tab",
        "Broadcast to all panes in this tab",
        None,
        Some("!broadcast.on"),
    )
    .owner("broadcast")
    .when("!broadcast.on"),
    row(
        "broadcast.start.group",
        "Broadcast to all panes of the group",
        None,
        Some("!broadcast.on && broadcast.grouped"),
    )
    .owner("broadcast")
    .when("!broadcast.on"),
    row(
        "broadcast.stop",
        "Stop broadcast",
        None,
        Some("broadcast.on"),
    )
    .owner("broadcast")
    .when("broadcast.on"),
    row("broadcast.pick", "Broadcast: choose panes…", None, Some("")).owner("broadcast"),
    row("broadcast.click", "Broadcast: click panes…", None, Some("")).owner("broadcast"),
    row(
        "broadcast.result",
        "Broadcast: show last result",
        None,
        Some("broadcast.on && broadcast.result"),
    )
    .owner("broadcast")
    .when("broadcast.on"),
    row(
        "broadcast.copy-hosts",
        "Broadcast: copy host names",
        None,
        Some("broadcast.on"),
    )
    .owner("broadcast")
    .when("broadcast.on"),
    row(
        "broadcast.pane.toggle",
        "Exclude or include this pane in the broadcast",
        None,
        Some("pane.broadcast_member"),
    )
    .owner("broadcast")
    .when("pane.broadcast_member"),
    row("ai.log", "AI request log", None, Some(""))
        .owner("ai")
        .right("ai.chat"),
    row(
        "ai.docs",
        "Create documentation from blocks…",
        None,
        Some(""),
    )
    .owner("ai")
    .right("ai.chat"),
    row("ai.agent", "AI agent", None, Some(""))
        .owner("ai")
        .right("ai.agent.suggest"),
    row("ai.ask", "Ask AI about the selection", None, None)
        .owner("ai")
        .right("ai.chat"),
    row("ai.level", "AI level for this pane…", None, None)
        .owner("ai")
        .right("ai.chat"),
    row("secrets.details", "Secret details…", None, Some(""))
        .owner("secrets")
        .right("secrets.list"),
    row("search.semantic.open", "Semantic search…", None, Some("")),
    row(
        "search.semantic.delete",
        "Delete search index…",
        None,
        Some(""),
    ),
    row("tunnels.list", "SSH tunnels…", None, Some("tunnels.any"))
        .owner("tunnels")
        .right("tunnel.start"),
    row("layout.save.tab", "Save tab as layout…", None, Some("")),
    row(
        "layout.save.window",
        "Save window as layout…",
        None,
        Some(""),
    ),
    row(
        "layout.save.windows",
        "Save all windows as layout…",
        None,
        Some("windows.several"),
    ),
    row(
        "workspace.save",
        "Save current as workspace…",
        None,
        Some(""),
    ),
    row(
        "workspace.leave",
        "Leave workspace",
        None,
        Some("workspace.active"),
    ),
    row("info.whats-new", "What's new", None, Some("")),
    row("hosts.failures", "Failed connections", None, Some("")),
    row("tab.pin.toggle", "Pin or unpin tab", None, Some("")),
    row(
        "tab.protect.toggle",
        "Protect or unprotect tab",
        None,
        Some(""),
    ),
    row("tab.duplicate", "Duplicate tab", None, Some("")),
    row(
        "tab.copy-hosts",
        "Copy host names",
        None,
        Some("tab.hosts_copy"),
    ),
    row(
        "tab.reconnect.all",
        "Reconnect all",
        None,
        Some("tab.hosts_any"),
    ),
    row(
        "tab.reconnect.ended",
        "Reconnect ended connections",
        None,
        Some("tab.hosts_stopped"),
    ),
    row(
        "tab.disconnect.all",
        "Disconnect all",
        None,
        Some("tab.hosts_running"),
    ),
    row(
        "tab.window.new",
        "Move tab to new window",
        None,
        Some("tabs.several"),
    ),
    row(
        "tab.close.others",
        "Close other tabs",
        None,
        Some("tabs.several"),
    ),
    row(
        "tab.close.right",
        "Close tabs to the right",
        None,
        Some("tab.has_right"),
    ),
    row("plugins.commands", "Plugin commands…", None, None),
    row("links.open", "Open link", None, None),
    row("links.copy", "Copy link", None, None),
    row("vpn.pane", "VPN for this pane or turn it off", None, None).right("vpn.start"),
    row("relay.share.pane", "Share pane…", None, Some(""))
        .owner("relay")
        .right("ssh.share"),
    row("relay.panel", "Show remote access", None, Some(""))
        .owner("relay")
        .right("remote.relay.connect"),
    row(
        "relay.stop",
        "Emergency stop: end all remote connections and shares",
        None,
        Some(""),
    )
    .owner("relay")
    .right("remote.relay.connect"),
    row(
        "blocks.copy-output",
        "Command block: copy output",
        None,
        Some("pane.block"),
    )
    .owner("blocks"),
    row(
        "blocks.copy-command",
        "Command block: copy command",
        None,
        Some("pane.block"),
    )
    .owner("blocks"),
    row(
        "blocks.copy-block",
        "Command block: copy command and output",
        None,
        Some("pane.block && setting.copy_whole_block"),
    )
    .owner("blocks"),
    row(
        "blocks.copy-markdown",
        "Command block: copy as Markdown",
        None,
        Some("pane.block"),
    )
    .owner("blocks"),
    row(
        "blocks.copy-evidence",
        "Command block: copy as evidence",
        None,
        Some("pane.block"),
    )
    .owner("blocks"),
    row(
        "blocks.add-to-case",
        "Command block: add to case",
        None,
        Some("pane.block"),
    )
    .owner("blocks"),
    row(
        "blocks.save-output",
        "Command block: save output to a file",
        None,
        Some("pane.block"),
    )
    .owner("blocks"),
    row(
        "blocks.select-output",
        "Command block: select output",
        None,
        Some("pane.block"),
    )
    .owner("blocks"),
    row(
        "blocks.open-table",
        "Command block: open as table",
        None,
        Some("pane.block_table"),
    )
    .owner("blocks"),
    row(
        "soc.iocs.block",
        "Command block: find IOCs in output",
        None,
        Some("pane.block"),
    )
    .owner("soc"),
    row(
        "blocks.mark-compare",
        "Command block: mark for comparison",
        None,
        Some("pane.block"),
    )
    .owner("blocks"),
    row(
        "blocks.compare-marked",
        "Command block: compare with marked output",
        None,
        Some("pane.block"),
    )
    .owner("blocks"),
    row(
        "blocks.run-again",
        "Command block: run again",
        None,
        Some("pane.block_rerun"),
    )
    .owner("blocks"),
    row(
        "blocks.create-rule",
        "Command block: create rule",
        None,
        Some("pane.block"),
    )
    .owner("blocks"),
    row(
        "blocks.ask-ai",
        "Command block: ask AI",
        None,
        Some("pane.block"),
    )
    .owner("blocks")
    .right("ai.chat"),
];

/// The row of a command id.
pub fn row_of(id: &str) -> Option<&'static Row> {
    ROWS.iter().find(|row| row.id == id)
}

/// The palette's `Command` of a fixed row (an entry that is no shortcut), or `None` for a row
/// that has no palette handler of its own (the `Action` rows, and the menu-only rows, which the
/// context menu runs itself).
pub fn fixed(id: &str) -> Option<Fixed> {
    use crate::broadcast_menu::Choice as Broadcast;
    use crate::case_card::Cmd as Case;
    use crate::menu::BlockOp;
    use crate::tabmenu::Choice as TabChoice;
    Some(match id {
        "terminal.reset" => Fixed::ResetTerminal,
        "edit.copy.markdown" => Fixed::CopyAsMarkdown,
        "selection.compare.mark" => Fixed::SelectionCompare(true),
        "selection.compare.run" => Fixed::SelectionCompare(false),
        "pane.zoom.reset" => Fixed::ResetPaneZoom,
        "scrollback.save" => Fixed::SaveScrollback,
        "scrollback.view" => Fixed::ViewScrollback,
        "bookmark.show" => Fixed::ShowBookmarks,
        "bookmark.clear" => Fixed::ClearBookmarks,
        "ssh.shared.disconnect" => Fixed::DisconnectShared,
        "hosts.docs.open" => Fixed::HostDocs,
        "watch.open" => Fixed::Watch,
        "watch.stop" => Fixed::StopWatch,
        "editor.history.clear" => Fixed::ClearEditorHistory,
        "tmux.connect" => Fixed::TmuxConnect,
        "tmux.reconnect" => Fixed::TmuxReconnect,
        "tmux.window.new" => Fixed::TmuxNewWindow,
        "tmux.detach" => Fixed::TmuxDetach,
        "case.evidence.logs" => Fixed::EvidenceLogs,
        "case.new" => Fixed::Case(Case::New),
        "case.list" => Fixed::Case(Case::Open),
        "case.add.pane" => Fixed::Case(Case::AddPane),
        "case.add.note" => Fixed::Case(Case::AddNote),
        "case.add.bookmarks" => Fixed::Case(Case::AddBookmarks),
        "case.check" => Fixed::Case(Case::Check),
        "case.export" => Fixed::Case(Case::Export),
        "soc.timeline" => Fixed::Timeline,
        "soc.triage" => Fixed::Triage,
        "soc.decode" => Fixed::DecodeSelection,
        "soc.iocs.find" => Fixed::FindIocs,
        "broadcast.start.tab" => Fixed::Broadcast(Broadcast::AllInTab),
        "broadcast.start.group" => Fixed::Broadcast(Broadcast::AllInGroup),
        "broadcast.stop" => Fixed::Broadcast(Broadcast::Stop),
        "broadcast.pick" => Fixed::Broadcast(Broadcast::Pick),
        "broadcast.click" => Fixed::Broadcast(Broadcast::Click),
        "broadcast.result" => Fixed::Broadcast(Broadcast::ShowResult),
        "broadcast.copy-hosts" => Fixed::Broadcast(Broadcast::CopyHosts),
        "broadcast.pane.toggle" => Fixed::ToggleBroadcastPane,
        "ai.log" => Fixed::AiLog,
        "ai.docs" => Fixed::AiDocs,
        "ai.agent" => Fixed::AiAgent,
        "secrets.details" => Fixed::Secrets(crate::secrets_app::Cmd::List),
        "search.semantic.open" => Fixed::Search(crate::semsearch::Cmd::Open),
        "search.semantic.delete" => Fixed::Search(crate::semsearch::Cmd::DeleteIndex),
        "tunnels.list" => Fixed::Tunnels,
        "layout.save.tab" => Fixed::SaveTabAsLayout,
        "layout.save.window" => Fixed::SaveWindowAsLayout,
        "layout.save.windows" => Fixed::SaveAllWindowsAsLayout,
        "workspace.save" => Fixed::SaveAsWorkspace,
        "workspace.leave" => Fixed::LeaveWorkspace,
        "info.whats-new" => Fixed::WhatsNew,
        "hosts.failures" => Fixed::Failures,
        "tab.pin.toggle" => Fixed::TabChoice(TabChoice::TogglePin),
        "tab.protect.toggle" => Fixed::TabChoice(TabChoice::ToggleProtect),
        "tab.duplicate" => Fixed::TabChoice(TabChoice::Duplicate),
        "tab.copy-hosts" => Fixed::TabChoice(TabChoice::CopyHosts),
        "tab.reconnect.all" => {
            Fixed::TabChoice(TabChoice::Group(crate::group::GroupAction::ReconnectAll))
        }
        "tab.reconnect.ended" => {
            Fixed::TabChoice(TabChoice::Group(crate::group::GroupAction::ReconnectEnded))
        }
        "tab.disconnect.all" => {
            Fixed::TabChoice(TabChoice::Group(crate::group::GroupAction::DisconnectAll))
        }
        "tab.window.new" => Fixed::TabChoice(TabChoice::MoveToNewWindow),
        "tab.close.others" => Fixed::TabChoice(TabChoice::CloseOthers),
        "tab.close.right" => Fixed::TabChoice(TabChoice::CloseRight),
        "relay.share.pane" => Fixed::Remote(crate::remote::share::command::Msg::Open(None)),
        "relay.panel" => Fixed::Remote(crate::remote::share::command::Msg::ShowPanel),
        "relay.stop" => Fixed::Remote(crate::remote::share::command::Msg::EmergencyStop),
        "blocks.copy-output" => Fixed::Block(BlockOp::CopyOutput),
        "blocks.copy-command" => Fixed::Block(BlockOp::CopyCommand),
        "blocks.copy-block" => Fixed::Block(BlockOp::CopyBlock),
        "blocks.copy-markdown" => Fixed::Block(BlockOp::CopyMarkdown),
        "blocks.copy-evidence" => Fixed::Block(BlockOp::CopyEvidence),
        "blocks.add-to-case" => Fixed::Block(BlockOp::AddToCase),
        "blocks.save-output" => Fixed::Block(BlockOp::SaveOutput),
        "blocks.select-output" => Fixed::Block(BlockOp::SelectOutput),
        "blocks.open-table" => Fixed::Block(BlockOp::OpenTable),
        "soc.iocs.block" => Fixed::Block(BlockOp::FindIocs),
        "blocks.mark-compare" => Fixed::Block(BlockOp::MarkCompare),
        "blocks.compare-marked" => Fixed::Block(BlockOp::CompareMarked),
        "blocks.run-again" => Fixed::Block(BlockOp::RunAgain),
        "blocks.create-rule" => Fixed::Block(BlockOp::CreateRule),
        "blocks.ask-ai" => Fixed::Block(BlockOp::AskAi),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use patina_ids::{valid_id, Right};
    use patina_when::When;

    #[test]
    fn ids_are_unique_and_follow_their_owner() {
        let mut seen = std::collections::BTreeSet::new();
        for row in ROWS {
            assert!(valid_id(row.id), "{}", row.id);
            assert!(seen.insert(row.id), "{} twice", row.id);
            assert!(valid_id(row.owner), "{}", row.id);
            assert!(row.id.contains('.'), "{}: a category and a verb", row.id);
            // A feature that is a module in Etappe 6 uses its module id as owner and prefix; the
            // core owns the rest and never the prefix of a module or of the plugins.
            if row.owner == "core" {
                let word = row.category();
                assert!(
                    !crate::commands_facts::MODULES.contains(&word) && word != "plugin",
                    "{}: core command with the prefix of a module",
                    row.id
                );
            } else if row.owner != "blocks" || !row.id.starts_with("ai.") {
                assert_eq!(row.owner, row.category(), "{}", row.id);
            }
        }
        assert_eq!(ROWS.len(), seen.len());
        assert!(ROWS.len() > ACTIONS);
    }

    #[test]
    fn when_and_palette_read_only_known_keys_and_parse() {
        let known = |expr: &str, what: &str| {
            When::parse(expr).unwrap_or_else(|err| panic!("{what}: {expr}: {err:?}"));
            // The keys are the words outside quotes.
            let mut outside = String::new();
            let mut quoted = false;
            for c in expr.chars() {
                if c == '"' {
                    quoted = !quoted;
                } else if !quoted {
                    outside.push(c);
                }
            }
            for word in outside
                .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
            {
                if word.is_empty() || matches!(word, "true" | "false") {
                    continue;
                }
                assert!(
                    crate::commands_facts::KEYS.contains(&word) || word.starts_with("module."),
                    "{what}: unknown context key {word}"
                );
            }
        };
        for row in ROWS {
            known(row.when, row.id);
            if let Some(expr) = row.palette {
                known(expr, row.id);
            }
        }
    }

    #[test]
    fn every_right_exists_in_the_catalog() {
        let catalog = patina_rights::Catalog::builtin();
        for row in ROWS {
            assert!(
                catalog.get(&Right(row.right.to_owned())).is_some(),
                "{}: unknown right {}",
                row.id,
                row.right
            );
        }
    }

    #[test]
    fn every_command_has_a_handler_and_both_titles() {
        let keymap = crate::keymap::Keymap::default();
        for row in ROWS {
            let typed = crate::keymap::Action::from_id(row.id).is_some();
            let menu_only = matches!(
                row.id,
                "ai.ask"
                    | "ai.level"
                    | "links.open"
                    | "links.copy"
                    | "soc.iocs.copy"
                    | "soc.iocs.copy-defanged"
                    | "vpn.pane"
                    | "plugins.commands"
            );
            assert!(
                typed || menu_only || row.owner == "preview" || fixed(row.id).is_some(),
                "{} has no handler",
                row.id
            );
            assert!(crate::i18n::tests::has_german(row.english), "{}", row.id);
            assert!(keymap
                .registry()
                .get(&patina_ids::CommandId(row.id.to_owned()))
                .is_some());
            assert_eq!(row.title_key(), format!("cmd-{}", row.id.replace('.', "-")));
        }
    }

    #[test]
    fn the_commands_page_lists_every_context_key_module_and_shortcut_id() {
        let page = include_str!("../docs/commands.md");
        for key in crate::commands_facts::KEYS {
            assert!(page.contains(&format!("`{key}`")), "{key}");
        }
        for module in crate::commands_facts::MODULES {
            assert!(page.contains(&format!("`{module}`")), "{module}");
        }
        for row in &ROWS[..ACTIONS] {
            assert!(page.contains(&format!("| `{}` |", row.id)), "{}", row.id);
        }
    }
}
