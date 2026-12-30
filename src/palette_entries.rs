// SPDX-License-Identifier: GPL-3.0-or-later
//! What the command palette offers: the entries, built by a pure function from a
//! snapshot of the app's state.
//!
//! Each kind of entry has its own producer (`actions`, `settings_pages`, `tabs`,
//! `host_lists`); `build` calls them in the order of [`Kind`]. A later feature
//! (profiles, snippets, layouts, "What's new", recording) adds a `Kind`, a [`Command`],
//! a field in [`Snapshot`] and a producer — nothing else in the palette changes.
//!
//! An entry only names an existing [`Command`]; the app carries it out through the
//! same code as the shortcut, menu or button of that feature (so the live warning,
//! the confirmations and the host checks apply unchanged).

use crate::config::SchemeSetting;
use crate::group::GroupAction;
use crate::i18n::{self, fill, tr, tr_in};
use crate::keymap::{Action, Keymap};
use crate::session::PaneId;
use crate::session_state::TabColor;
use crate::settings_ui::Category;
use crate::tabmenu::{Choice, HostActions};
use crate::titlebar::TabId;

/// Longest title, hint or list name shown, in characters.
const MAX_SHOWN_CHARS: usize = 80;
/// Host lists offered (a file may hold thousands; the palette is for the first ones).
pub const MAX_LISTS: usize = 200;
/// Tabs offered.
pub const MAX_TABS: usize = 200;
/// Profiles offered (the list in the config file is capped far lower).
const MAX_PROFILES: usize = 100;
/// Snippets offered (the file is capped at the same number).
const MAX_SNIPPETS: usize = crate::snippets::MAX_SNIPPETS;
/// Layouts offered (the file is capped at the same number).
const MAX_LAYOUTS: usize = crate::layouts::MAX_LAYOUTS;

/// The kinds of entries, in the order the palette lists them without a query.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Action,
    /// Start or stop a broadcast (the broadcast menu's choices).
    Broadcast,
    /// Start or stop the evidence log of the focused pane, or open the list of the logs.
    Recording,
    /// Open a new tab with a profile.
    Profile,
    /// Insert a snippet into the focused pane.
    Snippet,
    /// A command of a plugin (Settings → Plugins).
    Plugin,
    /// Open a saved layout, or save the tab or the window as one.
    Layout,
    /// Switch to a workspace, leave it, or save the current state as one.
    Workspace,
    /// Start or stop an SSH tunnel, or open their list.
    Tunnel,
    /// Start a VPN profile for a pane or turn its VPN off (see `vpn_app.rs`).
    Vpn,
    /// Connect with tmux, reconnect, detach, open a tmux window (see `tmux_app.rs`).
    Tmux,
    Tab,
    /// Open a closed tab or pane again (the last ten, newest first).
    Reopen,
    /// Jump to a bookmark in the focused pane's scrollback.
    Bookmark,
    Settings,
    /// Switch the colour scheme.
    Scheme,
    HostList,
    /// Information about Patina itself ("What's new").
    Info,
    /// A row of the shortcut overview (F1); only listed there, never in the full palette.
    Shortcut,
    /// A copy of the clipboard history; only listed there (see `cliphistory_app.rs`).
    Clipboard,
    /// A coding agent running in a pane (see `agents_app.rs`).
    Agent,
    /// A secret of the unlocked vault; only listed by "Secret details…" (see `secrets_app.rs`).
    Secret,
}

impl Kind {
    /// The small tag at the end of a row; actions need none.
    pub fn tag(self) -> Option<&'static str> {
        match self {
            Kind::Action | Kind::Recording | Kind::Profile | Kind::Scheme | Kind::Tmux => None,
            Kind::Broadcast => Some(tr("Broadcast")),
            Kind::Snippet => Some(tr("Snippet")),
            Kind::Plugin => Some(tr("Plugin")),
            Kind::Layout => Some(tr("Saved layout")),
            Kind::Workspace => Some(tr("Workspace")),
            Kind::Tunnel => Some(tr("Tunnel")),
            Kind::Vpn => Some(tr("VPN")),
            Kind::Tab => Some(tr("Tab")),
            Kind::Reopen => Some(tr("Closed")),
            Kind::Bookmark => Some(tr("Bookmark")),
            Kind::Settings => Some(tr("Settings")),
            Kind::HostList => Some(tr("Host list")),
            Kind::Agent => Some(tr("Coding agent")),
            Kind::Secret => Some(tr("Secret")),
            Kind::Info | Kind::Shortcut | Kind::Clipboard => None,
        }
    }

    /// The tag's English text (the other language is searched too).
    fn english_tag(self) -> Option<&'static str> {
        match self {
            Kind::Action | Kind::Recording | Kind::Profile | Kind::Scheme | Kind::Tmux => None,
            Kind::Broadcast => Some("Broadcast"),
            Kind::Snippet => Some("Snippet"),
            Kind::Plugin => Some("Plugin"),
            Kind::Layout => Some("Saved layout"),
            Kind::Workspace => Some("Workspace"),
            Kind::Tunnel => Some("Tunnel"),
            Kind::Vpn => Some("VPN"),
            Kind::Tab => Some("Tab"),
            Kind::Reopen => Some("Closed"),
            Kind::Bookmark => Some("Bookmark"),
            Kind::Settings => Some("Settings"),
            Kind::HostList => Some("Host list"),
            Kind::Agent => Some("Coding agent"),
            Kind::Secret => Some("Secret"),
            Kind::Info | Kind::Shortcut | Kind::Clipboard => None,
        }
    }
}

/// What running an entry does. Each variant is an existing feature of the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Anything the keyboard shortcuts can do.
    Action(Action),
    /// Nothing (a fixed key in the shortcut overview): the palette stays open.
    Noop,
    /// Open the closed tab or pane with this number again (see `reopen::History`).
    Reopen(u64),
    /// Save the focused pane's scrollback to a text file in the recording folder.
    SaveScrollback,
    /// Open the focused pane's scrollback in a new pane with `$EDITOR` (or `less`).
    ViewScrollback,
    /// Put the focused pane's terminal modes back to the shell's state (see `shell_modes.rs`).
    ResetTerminal,
    /// Scroll the focused pane to its bookmark with this number.
    JumpBookmark(u64),
    /// Remove all bookmarks of the focused pane.
    ClearBookmarks,
    /// The palette with only the focused pane's bookmarks.
    ShowBookmarks,
    /// Copy the clipboard history's entry with this number again (see `cliphistory_app.rs`).
    PickClip(u64),
    /// Forget every entry of the clipboard history.
    ClearClips,
    /// "Secret details…" and the secret card (see `secrets_app.rs`).
    Secrets(crate::secrets_app::Cmd),
    /// The settings dialog on one page.
    SettingsPage(Category),
    /// The kept shells of a paired device (on the "Remote access" page).
    RemoteShells(patina_link::Fingerprint),
    /// The "Open hosts" dialog, filled with a saved host list (the user still presses "Open").
    OpenHostList(String),
    /// Show a tab.
    SwitchTab(TabId),
    /// Show a pane wherever it is (a running coding agent, see `agents_app.rs`).
    ShowPane(PaneId),
    /// The "What's new" card (the latest releases).
    WhatsNew,
    /// The overview of failed host connections (all of them).
    Failures,
    /// The list of SSH tunnels.
    Tunnels,
    /// Start the SSH tunnel of this name (again, after a failure); a click like the list's.
    TunnelStart(String),
    /// Stop the SSH tunnel of this name.
    TunnelStop(String),
    /// Start the VPN profile of this name for the pane of the menu (else the focused one).
    VpnStart(String),
    /// Turn off the VPN of this pane.
    VpnOff(PaneId),
    /// Live sharing and remote access: share the focused pane, the panel, the emergency stop
    /// (see `remote/share/app.rs`).
    Remote(crate::remote::share::command::Msg),
    /// Attach to tmux on the focused pane's ssh host (see `tmux_app.rs`).
    TmuxConnect,
    /// Attach again to the tmux of the visible tmux tab or the focused pane's host.
    TmuxReconnect,
    /// Open a new tmux window (it comes as a tab).
    TmuxNewWindow,
    /// Detach from the tmux of the visible tab (the session keeps running on the host).
    TmuxDetach,
    /// Starts or stops recording the output of the focused pane (the menu's entry does the same).
    ToggleRecording,
    /// The card "Evidence logs" (list, search, export).
    EvidenceLogs,
    /// Something to do with case files (see `case_app.rs`).
    Case(crate::case_card::Cmd),
    /// The card "Timeline" (see `timeline_app.rs`).
    Timeline,
    /// The card "Triage sets" (see `triage_app.rs`).
    Triage,
    /// A new tab with the profile of this name (the same as a choice in the menu at "+").
    NewTabWithProfile(String),
    /// Insert the snippet of this name into the focused pane (asks for placeholder values first;
    /// the text then takes the path of a paste: broadcast, confirmations, the live host guard).
    InsertSnippet(String),
    /// Insert the snippet `name` a plugin offers (the same path as the user's own snippets, but
    /// it never presses Enter by itself, and one with a line break asks first, showing its whole
    /// text).
    InsertPluginSnippet { plugin: String, name: String },
    /// Run the command `command` of the plugin `plugin`.
    Plugin { plugin: String, command: String },
    /// Show or hide the sidebar `panel` of the plugin `plugin`.
    PluginPanel { plugin: String, panel: String },
    /// Show the sidebar `panel` of the plugin `plugin` in a new pane (`tab`: a new tab).
    PluginView {
        plugin: String,
        panel: String,
        tab: bool,
    },
    /// List the snippets meant for other panes too (dimmed), or hide them again.
    ShowHiddenSnippets(bool),
    /// Open the saved layout of this name: its tabs are added (host panes open disconnected).
    OpenLayout(String),
    /// Save the visible tab as a new layout (the settings then show it, to be named).
    SaveTabAsLayout,
    /// Save all tabs of the window as a new layout.
    SaveWindowAsLayout,
    /// Save the tabs of all windows as a new layout of several windows.
    SaveAllWindowsAsLayout,
    /// Make the workspace of this name the active one and open what it holds (see
    /// `workspaces_app.rs`).
    SwitchWorkspace(String),
    /// Save the window as a layout and a new workspace that opens it (the settings then show it).
    SaveAsWorkspace,
    /// No workspace is active any more (its snippets and variables stop applying).
    LeaveWorkspace,
    /// Switch to the colour scheme with this id (`system` follows the desktop); the same as choosing it in the settings.
    SetScheme(String),
    /// Something from the menu of the visible tab (pin, protect, colour, duplicate, close
    /// others or those to the right); the same as choosing it there.
    TabChoice(Choice),
    /// The focused pane's selection as a Markdown code block ("Copy as Markdown").
    CopyAsMarkdown,
    /// The focused pane's selection marked for "Compare outputs" (`true`), or compared with
    /// the marked output (`false`); see `outdiff_app.rs`.
    SelectionCompare(bool),
    /// The decoder card with the focused pane's selection (see `decoder_app.rs`).
    DecodeSelection,
    /// The IOC card with the focused pane's selection, or its scrollback (see `iocs_app.rs`).
    FindIocs,
    /// A preview pane that asks for the path of a file (see `preview_app.rs`).
    PreviewOpen,
    /// Something to do with the focused pane's selected block, else its newest finished one
    /// (the same as in the block's menu).
    Block(crate::menu::BlockOp),
    /// The focused pane goes back to the window's text size ("Zoom panes with Ctrl+mouse wheel").
    ResetPaneZoom,
    /// A choice of the broadcast menu (start a broadcast for the tab or the group, stop it).
    Broadcast(crate::broadcast_menu::Choice),
    /// Exclude the focused pane from the broadcast or include it again (as its context menu).
    ToggleBroadcastPane,
    /// Start a broadcast over the open panes of the saved selection of this name.
    BroadcastSelection(String),
    /// Forget the input history of the focused pane's host (see `editor/history.rs`).
    ClearEditorHistory,
    /// End the shared ssh connection of the focused pane (as its context menu, see `sshmux.rs`).
    DisconnectShared,
    /// The documentation links of the focused pane's host info (as its context menu).
    HostDocs,
    /// The watch mode card of the focused pane: the form, or the runs while it has a watch
    /// (see `watch_app.rs`).
    Watch,
    /// Stop the focused pane's watch.
    StopWatch,
    /// The AI assistant's request log (in its sidebar panel, see `ai/chat_app.rs`).
    AiLog,
    /// The card that writes documentation from the focused pane's blocks (`ai/docs_app.rs`).
    AiDocs,
    /// "AI agent": its panel.
    AiAgent,
    /// The semantic search's panel, or the question whether to delete its index (see
    /// `semsearch_app.rs`).
    Search(crate::semsearch::Cmd),
}

/// One line of the palette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteEntry {
    /// Stable across openings (for the "recently used" order): `action:new_tab`,
    /// `settings:appearance`, `list:<name>`, `tab:<id>`.
    pub id: String,
    pub kind: Kind,
    /// In the current language, plain text.
    pub title: String,
    /// The title in the other language, searched but not shown.
    pub alt_title: Option<String>,
    /// Second line of text (host, group, count), plain text.
    pub hint: Option<String>,
    /// The shortcut as the keymap has it now (localised, e.g. "Ctrl+Shift+T").
    pub shortcut: Option<String>,
    pub command: Command,
    /// Shown greyed out: a snippet meant for other panes (listed on request).
    pub dimmed: bool,
}

/// A tab as the palette sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabInfo {
    pub id: TabId,
    pub title: String,
    /// The group or host the tab belongs to, if known.
    pub detail: Option<String>,
    pub active: bool,
}

/// A profile as the palette sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileInfo {
    /// The profile's name (what is asked for when the tab opens).
    pub name: String,
    /// The name as shown.
    pub label: String,
    /// New tabs use this one.
    pub is_default: bool,
}

/// A snippet as the palette sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SnippetInfo {
    pub name: String,
    /// Its description, or the first line of its text.
    pub hint: String,
    /// Its scope, described (`None`: offered everywhere).
    pub scope: Option<String>,
    /// The panes it would reach but does not fit (labels); empty: it fits them all.
    pub misses: Vec<String>,
    /// How many panes it would reach (more than one with broadcast on).
    pub panes: usize,
    /// The plugin that offers it (its name and title); `None`: one of the user's own.
    pub plugin: Option<(String, String)>,
}

/// A command of a plugin as the palette sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginCommandInfo {
    pub plugin: String,
    pub plugin_title: String,
    pub id: String,
    pub title: String,
    /// What makes the plugin powerful, if anything.
    pub powerful: Powerful,
    /// One of its sidebars (API 3), not a command: the entry opens it.
    pub panel: bool,
}

/// Why a plugin is powerful (its commands say so in the palette).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Powerful {
    No,
    /// It may read the screen and type into panes.
    Sends,
    /// It may read the screen and reach its servers (it could send what it read there).
    Network,
    /// Both.
    SendsAndNetwork,
    /// API 3: it may read the screen and publish in its channels (through its store).
    Channels,
}

impl Powerful {
    /// From the rights the plugin of manifest API `api` was granted.
    pub fn of(api: u32, rights: &std::collections::BTreeSet<crate::plugin::Right>) -> Powerful {
        use crate::plugin::Right;
        if !rights.iter().any(|right| right.reads_panes()) {
            return Powerful::No;
        }
        match (
            rights.contains(&Right::PaneSend),
            rights.contains(&Right::Network),
        ) {
            (true, true) => Powerful::SendsAndNetwork,
            (true, false) => Powerful::Sends,
            (false, true) => Powerful::Network,
            (false, false) if api >= 3 && rights.contains(&Right::ChannelPublish) => {
                Powerful::Channels
            }
            (false, false) => Powerful::No,
        }
    }
}

/// A saved layout as the palette sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutInfo {
    pub name: String,
    /// What it holds: "2 tabs, 5 panes".
    pub hint: String,
}

/// The workspaces as the palette sees them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspacesInfo {
    /// Name and what it holds, in the user's order.
    pub list: Vec<(String, String)>,
    /// The active one.
    pub active: Option<String>,
}

/// An SSH tunnel as the palette sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TunnelInfo {
    pub name: String,
    /// What it does, in one line.
    pub summary: String,
    pub shown: crate::tunnel_list::Shown,
    /// It may start (the policy allows it and its settings have no problem).
    pub allowed: bool,
}

/// What the tmux entries are built from (`None` in the snapshot: the policy forbids them).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TmuxInfo {
    /// "Connect with tmux" is offered, with this host as the hint.
    pub connect: Option<String>,
    /// "Reconnect tmux" is offered.
    pub reconnect: bool,
    /// The visible tab is a tmux tab of an attached connection ("New tmux window",
    /// "Detach from tmux").
    pub attached_tab: bool,
}

/// A saved host list as the palette sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListInfo {
    pub name: String,
    pub hosts: usize,
}

/// What the entries are built from. Everything is plain data, so the building
/// is a pure function.
#[derive(Clone, Debug)]
pub struct Snapshot<'a> {
    pub keymap: &'a Keymap,
    /// Reopen closed, scrollback and bookmarks (see `ComfortInfo`).
    pub comfort: ComfortInfo,
    pub tabs: Vec<TabInfo>,
    /// The coding agents running in panes, those that wait first.
    pub agents: Vec<crate::agents::AgentInfo>,
    pub lists: Vec<ListInfo>,
    /// The focused pane has command marks to jump between.
    pub can_jump_prompts: bool,
    /// The focused pane has a selection to copy (not only blank cells).
    pub has_selection: bool,
    /// The visible tab has more than one pane.
    pub several_panes: bool,
    /// A pane of the visible tab is maximised.
    pub maximised: bool,
    /// A notice, crash or update bar with buttons is shown.
    pub bars: bool,
    /// The focused pane can be recorded: `Some(true)` while it is being recorded.
    pub recording: Option<bool>,
    /// The profiles, the built-in one first.
    pub profiles: Vec<ProfileInfo>,
    /// The snippets, in the user's order, then those of plugins.
    pub snippets: Vec<SnippetInfo>,
    /// The commands of running plugins with the right `palette`.
    pub plugin_commands: Vec<PluginCommandInfo>,
    /// List the snippets that do not fit the focused pane too (dimmed).
    pub show_hidden_snippets: bool,
    /// "Copy as Markdown" is switched on (offered with a selection).
    pub copy_markdown: bool,
    /// "Copy without prompts" is switched on ("Copy command and output" of a block).
    pub copy_whole_block: bool,
    /// The focused pane has a failed command block to jump to.
    pub can_jump_failed: bool,
    /// The output of the block of the block entries reads as a table or tree ("Open as table").
    pub block_table: bool,
    /// Automatic rules are on (pausing them is offered).
    pub automatic: bool,
    /// The focused pane has a finished command block for the block entries, and whether
    /// "Run again" can put its command into the command line now.
    pub block: Option<bool>,
    /// The focused pane has a text size of its own (Ctrl+mouse wheel).
    pub pane_zoomed: bool,
    /// More than one window is open.
    pub several_windows: bool,
    /// The saved layouts, in the user's order.
    pub layouts: Vec<LayoutInfo>,
    /// The workspaces and the active one.
    pub workspaces: WorkspacesInfo,
    /// The colour scheme setting in use (marked in the list of schemes).
    pub scheme: SchemeSetting,
    /// The visible tab's options, for its entries (pin or unpin, ...).
    pub tab: TabState,
    /// The visible tab's broadcast, for the broadcast entries.
    pub broadcast: BroadcastState,
    /// The saved broadcast selections, in the user's order.
    pub saved_selections: Vec<SelectionInfo>,
    /// The broadcast history, newest first.
    pub broadcast_history: Vec<HistoryInfo>,
    /// The SSH tunnels (none while the policy allows none).
    pub tunnels: Vec<TunnelInfo>,
    /// The VPN profiles the pane of the menu (else the focused one) may start (none while it
    /// has a VPN, is no local shell or the policy forbids it).
    pub vpn_profiles: Vec<String>,
    /// That pane, while it has a VPN to turn off.
    pub vpn_off: Option<PaneId>,
    /// The tmux entries (`None` while the policy forbids the tmux integration).
    pub tmux: Option<TmuxInfo>,
    /// The focused pane's input editor has an input history for its host: how the host is
    /// named ("This computer" for local panes).
    pub editor_history: Option<String>,
    /// The focused pane was started with a shared ssh connection: its target (`user@host`).
    pub shared_connection: Option<String>,
    /// The focused pane's host info has documentation links.
    pub host_docs: bool,
    /// The focused pane can have a watch: `Some(true)` while it has a running one.
    pub watch: Option<bool>,
    /// The paired devices whose kept shells can be asked for (not blocked), with their names.
    pub remote_devices: Vec<(patina_link::Fingerprint, String)>,
}

/// What the comfort features offer (see `comfort_app.rs`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComfortInfo {
    /// The closed tabs and panes that can be opened again, newest first.
    pub closed: Vec<ClosedInfo>,
    /// The focused pane's bookmarks, top to bottom.
    pub bookmarks: Vec<BookmarkInfo>,
    /// The focused pane's scrollback can be saved or opened (no full-screen program has it).
    pub scrollback: bool,
    /// The program that opens the scrollback (`$EDITOR` or `less`), if one was found.
    pub viewer: Option<String>,
}

/// A closed tab or pane as its palette entry shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClosedInfo {
    /// Its number (see `reopen::Closed::seq`).
    pub seq: u64,
    pub title: String,
    /// "Tab · 3 panes", "Pane · web01".
    pub hint: String,
}

/// A bookmark as its palette entry shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookmarkInfo {
    pub id: u64,
    /// The text of the marked line.
    pub label: String,
    /// "120 lines up · 14:03".
    pub hint: String,
}

/// ID prefixes of entries left out of the "recently used" order: they come and go (the
/// broadcast history has its own order; closed tabs, bookmarks and the shortcut overview's
/// rows are no commands to repeat; the clipboard history has its own order).
const NOT_RECENT: [&str; 5] = [
    HISTORY_ID_PREFIX,
    "reopen:",
    "bookmark:",
    "shortcut:",
    "clip:",
];

/// Whether running the entry `id` leaves the "recently used" order alone.
pub fn skips_recent(id: &str) -> bool {
    NOT_RECENT.iter().any(|prefix| id.starts_with(prefix))
}

/// A command of the broadcast history as its palette entry shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryInfo {
    /// The entry's number (see `broadcast_history::Entry::seq`).
    pub seq: u64,
    pub command: String,
    /// "19:49 · 6 hosts".
    pub detail: String,
}

/// The ID prefix of the broadcast history's entries: they are left out of the "recently
/// used" order (the history has its own).
pub const HISTORY_ID_PREFIX: &str = "broadcast:history:";

/// A saved broadcast selection as its palette entry shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectionInfo {
    pub name: String,
    /// "3 hosts · 1 pattern".
    pub summary: String,
}

/// The visible tab's broadcast as its palette entries need it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BroadcastState {
    /// The tab shows a broadcast (it can be stopped).
    pub on: bool,
    /// The tab belongs to a host group.
    pub grouped: bool,
    /// Its broadcast has a comparison of outputs to show.
    pub result: bool,
    /// The focused pane is a member of the broadcast: `Some(true)` while it is excluded.
    pub focused_excluded: Option<bool>,
}

/// The visible tab as its palette entries need it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TabState {
    pub pinned: bool,
    pub protected: bool,
    pub color: Option<TabColor>,
    /// There are tabs to the right of it.
    pub right: bool,
    /// The host actions offered ("Copy host names", the group actions).
    pub hosts: HostActions,
}

/// Text made harmless for a single line: control and bidirectional formatting
/// characters removed, white space collapsed, at most 80 characters.
pub fn plain(raw: &str) -> String {
    crate::cleantext::one_line_max(raw, MAX_SHOWN_CHARS)
}

/// Why an action is not offered right now, as a rule on the snapshot.
///
/// Actions that cannot do anything now are hidden rather than shown disabled: a
/// dead line in a list that is searched by typing only gets in the way.
/// * word editing (`Ctrl+Backspace`, ...) are key presses for the shell's line editor,
///   not commands: never offered;
/// * the palette itself: never offered (it is open); neither is the context menu;
/// * prompt jumps need command marks; Copy needs a selection that is not only blank;
/// * next/previous/move tab need a second tab; focus moves need a second pane;
/// * maximising needs a second pane (or a maximised one, to bring the others back);
/// * moving a pane needs a second pane that is not hidden by a maximised one;
/// * focusing the bars needs a bar.
pub fn action_offered(action: Action, snapshot: &Snapshot<'_>) -> bool {
    match action {
        Action::DeleteWordLeft
        | Action::DeleteWordRight
        | Action::WordLeft
        | Action::WordRight
        | Action::CommandPalette => false,
        // The snippets are listed themselves; "Snippets…" is the shortcut and menu way to this list.
        Action::OpenSnippets => false,
        // The palette is a menu itself: the context menu is for the keyboard at the cursor.
        Action::ContextMenu => false,
        Action::PrevPrompt | Action::NextPrompt => snapshot.can_jump_prompts,
        Action::PrevFailedPrompt | Action::NextFailedPrompt => snapshot.can_jump_failed,
        Action::Copy => snapshot.has_selection,
        Action::NextTab | Action::PrevTab | Action::MoveTabLeft | Action::MoveTabRight => {
            snapshot.tabs.len() > 1
        }
        Action::FocusLeft | Action::FocusRight | Action::FocusUp | Action::FocusDown => {
            snapshot.several_panes
        }
        Action::MaximizePane => snapshot.several_panes || snapshot.maximised,
        Action::MovePaneLeft
        | Action::MovePaneRight
        | Action::MovePaneUp
        | Action::MovePaneDown => snapshot.several_panes && !snapshot.maximised,
        Action::FocusBars => snapshot.bars,
        Action::ReopenClosed => !snapshot.comfort.closed.is_empty(),
        Action::PrevBookmark | Action::NextBookmark => !snapshot.comfort.bookmarks.is_empty(),
        Action::ToggleBookmark => snapshot.comfort.scrollback,
        Action::PauseAutomatic => snapshot.automatic,
        // The recording entry is the palette's way (it shows the shortcut).
        Action::ToggleEvidenceLog => false,
        _ => true,
    }
}

/// All entries, in the order of their kinds.
pub fn build(snapshot: &Snapshot<'_>) -> Vec<PaletteEntry> {
    let mut entries = Vec::new();
    actions(snapshot, &mut entries);
    copy_markdown(snapshot, &mut entries);
    selection_compare(snapshot, &mut entries);
    decode_selection(snapshot, &mut entries);
    entries.push(bilingual_entry(
        "iocs:find".to_owned(),
        Kind::Action,
        "Find IOCs",
        None,
        None,
        Command::FindIocs,
    ));
    entries.push(bilingual_entry(
        "preview:open".to_owned(),
        Kind::Action,
        "Open preview…",
        None,
        None,
        Command::PreviewOpen,
    ));
    block_entries(snapshot, &mut entries);
    reset_pane_zoom(snapshot, &mut entries);
    tab_choices(snapshot, &mut entries);
    scrollback(snapshot, &mut entries);
    for (id, english, command) in [
        ("terminal:reset", "Reset terminal", Command::ResetTerminal),
        ("ai:log", "AI request log", Command::AiLog),
        (
            "ai:docs",
            "Create documentation from blocks…",
            Command::AiDocs,
        ),
        ("ai:agent", "AI agent", Command::AiAgent),
        (
            "secrets:show",
            "Secret details…",
            Command::Secrets(crate::secrets_app::Cmd::List),
        ),
        (
            "search:open",
            "Semantic search…",
            Command::Search(crate::semsearch::Cmd::Open),
        ),
        (
            "search:delete",
            "Delete search index…",
            Command::Search(crate::semsearch::Cmd::DeleteIndex),
        ),
    ] {
        entries.push(bilingual_entry(
            id.to_owned(),
            Kind::Action,
            english,
            None,
            None,
            command,
        ));
    }
    remote(&mut entries);
    broadcast(snapshot, &mut entries);
    recording(snapshot, &mut entries);
    shared_connection(snapshot, &mut entries);
    if snapshot.host_docs {
        entries.push(bilingual_entry(
            "host:docs".to_owned(),
            Kind::Action,
            "Open documentation",
            None,
            Some(tr("Opens the documentation links of the host").to_owned()),
            Command::HostDocs,
        ));
    }
    watch(snapshot, &mut entries);
    evidence_logs(&mut entries);
    case_entries(&mut entries);
    soc_entries(&mut entries);
    profiles(snapshot, &mut entries);
    snippets(snapshot, &mut entries);
    plugin_commands(snapshot, &mut entries);
    layouts(snapshot, &mut entries);
    workspaces(snapshot, &mut entries);
    tunnels(snapshot, &mut entries);
    remote_shells(snapshot, &mut entries);
    vpn(snapshot, &mut entries);
    tmux(snapshot, &mut entries);
    tabs(snapshot, &mut entries);
    crate::agents::palette_entries(&snapshot.agents, &mut entries);
    reopen(snapshot, &mut entries);
    bookmarks(snapshot, &mut entries);
    editor_history(snapshot, &mut entries);
    settings_pages(&mut entries);
    schemes(snapshot, &mut entries);
    host_lists(snapshot, &mut entries);
    info(&mut entries);
    entries
}

fn actions(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    let other = i18n::other_language();
    for action in Action::ALL
        .into_iter()
        .filter(|action| action_offered(*action, snapshot))
    {
        out.push(PaletteEntry {
            dimmed: false,
            id: format!("action:{}", action.id()),
            kind: Kind::Action,
            title: action.label().to_owned(),
            alt_title: Some(tr_in(other, action.english_label()).to_owned()),
            hint: None,
            shortcut: Some(snapshot.keymap.shortcut_label(action)).filter(|key| !key.is_empty()),
            command: Command::Action(action),
        });
    }
}

/// "Copy selection as Markdown" while the extra is on and something is selected.
fn copy_markdown(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    if !(snapshot.copy_markdown && snapshot.has_selection) {
        return;
    }
    out.push(bilingual_entry(
        "copy:markdown".to_owned(),
        Kind::Action,
        "Copy selection as Markdown",
        None,
        None,
        Command::CopyAsMarkdown,
    ));
}

/// "Decode selection" (SOC tools), while something is selected.
fn decode_selection(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    if snapshot.has_selection {
        out.push(bilingual_entry(
            "selection:decode".to_owned(),
            Kind::Action,
            "Decode selection",
            None,
            None,
            Command::DecodeSelection,
        ));
    }
}

/// "Compare outputs" with the selection, while something is selected.
fn selection_compare(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    if !snapshot.has_selection {
        return;
    }
    for (id, english, mark) in [
        ("mark", "Mark selection for comparison", true),
        ("compare", "Compare selection with marked output", false),
    ] {
        out.push(bilingual_entry(
            format!("selection-compare:{id}"),
            Kind::Action,
            english,
            None,
            None,
            Command::SelectionCompare(mark),
        ));
    }
}

/// The entries for the focused pane's selected (else newest finished) command block.
fn block_entries(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    use crate::menu::BlockOp;
    let Some(rerun) = snapshot.block else {
        return;
    };
    for (id, english, op, shown) in [
        (
            "copy_output",
            "Command block: copy output",
            BlockOp::CopyOutput,
            true,
        ),
        (
            "copy_command",
            "Command block: copy command",
            BlockOp::CopyCommand,
            true,
        ),
        (
            "copy_block",
            "Command block: copy command and output",
            BlockOp::CopyBlock,
            snapshot.copy_whole_block,
        ),
        (
            "copy_markdown",
            "Command block: copy as Markdown",
            BlockOp::CopyMarkdown,
            true,
        ),
        (
            "copy_evidence",
            "Command block: copy as evidence",
            BlockOp::CopyEvidence,
            true,
        ),
        (
            "add_to_case",
            "Command block: add to case",
            BlockOp::AddToCase,
            true,
        ),
        (
            "save_output",
            "Command block: save output to a file",
            BlockOp::SaveOutput,
            true,
        ),
        (
            "select_output",
            "Command block: select output",
            BlockOp::SelectOutput,
            true,
        ),
        (
            "open_table",
            "Command block: open as table",
            BlockOp::OpenTable,
            snapshot.block_table,
        ),
        (
            "find_iocs",
            "Command block: find IOCs in output",
            BlockOp::FindIocs,
            true,
        ),
        (
            "mark_compare",
            "Command block: mark for comparison",
            BlockOp::MarkCompare,
            true,
        ),
        (
            "compare_marked",
            "Command block: compare with marked output",
            BlockOp::CompareMarked,
            true,
        ),
        (
            "run_again",
            "Command block: run again",
            BlockOp::RunAgain,
            rerun,
        ),
        (
            "create_rule",
            "Command block: create rule",
            BlockOp::CreateRule,
            true,
        ),
        ("ask_ai", "Command block: ask AI", BlockOp::AskAi, true),
    ] {
        if shown {
            out.push(bilingual_entry(
                format!("block:{id}"),
                Kind::Action,
                english,
                None,
                None,
                Command::Block(op),
            ));
        }
    }
}

/// "Reset pane zoom" while the focused pane has a text size of its own.
fn reset_pane_zoom(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    if !snapshot.pane_zoomed {
        return;
    }
    out.push(bilingual_entry(
        "pane:reset-zoom".to_owned(),
        Kind::Action,
        "Reset pane zoom",
        None,
        None,
        Command::ResetPaneZoom,
    ));
}

/// What the menu of the visible tab offers besides renaming and closing (those are actions
/// with shortcuts): pin or unpin, protect or not, duplicate, a colour, close the others or
/// those to the right.
fn tab_choices(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    let other = i18n::other_language();
    let state = snapshot.tab;
    let mut push = |id: String, english: &'static str, name: Option<&'static str>, choice| {
        let (title, alt_title) = match name {
            Some(name) => (
                fill(tr(english), &[("name", tr(name))]),
                fill(tr_in(other, english), &[("name", tr_in(other, name))]),
            ),
            None => (tr(english).to_owned(), tr_in(other, english).to_owned()),
        };
        out.push(PaletteEntry {
            dimmed: false,
            id,
            kind: Kind::Action,
            title,
            alt_title: Some(alt_title),
            hint: None,
            shortcut: None,
            command: Command::TabChoice(choice),
        });
    };
    let pin = if state.pinned { "Unpin tab" } else { "Pin tab" };
    push("tab-option:pin".into(), pin, None, Choice::TogglePin);
    let protect = if state.protected {
        "Unprotect tab"
    } else {
        "Protect tab"
    };
    push(
        "tab-option:protect".into(),
        protect,
        None,
        Choice::ToggleProtect,
    );
    push(
        "tab-option:duplicate".into(),
        "Duplicate tab",
        None,
        Choice::Duplicate,
    );
    if state.hosts.copy {
        push(
            "tab-option:copy-hosts".into(),
            "Copy host names",
            None,
            Choice::CopyHosts,
        );
    }
    // The tab menu's enabled group actions; the failed connections have an entry elsewhere.
    for (choice, _) in crate::tabmenu::group_rows(&state.hosts)
        .into_iter()
        .filter(|(_, enabled)| *enabled)
    {
        let (id, label) = match choice {
            Choice::Group(GroupAction::ReconnectAll) => {
                ("tab-option:reconnect-all", "Reconnect all")
            }
            Choice::Group(GroupAction::ReconnectEnded) => {
                ("tab-option:reconnect-ended", "Reconnect ended connections")
            }
            Choice::Group(GroupAction::DisconnectAll) => {
                ("tab-option:disconnect-all", "Disconnect all")
            }
            _ => continue,
        };
        push(id.into(), label, None, choice);
    }
    for color in TabColor::ALL
        .into_iter()
        .filter(|color| state.color != Some(*color))
    {
        push(
            format!("tab-option:color:{}", color.english_label().to_lowercase()),
            "Tab colour: {name}",
            Some(color.english_label()),
            Choice::Color(Some(color)),
        );
    }
    if state.color.is_some() {
        push(
            "tab-option:color:none".into(),
            "Tab colour: none",
            None,
            Choice::Color(None),
        );
    }
    if snapshot.tabs.len() > 1 {
        push(
            "tab-option:new-window".into(),
            "Move tab to new window",
            None,
            Choice::MoveToNewWindow,
        );
        push(
            "tab-option:close-others".into(),
            "Close other tabs",
            None,
            Choice::CloseOthers,
        );
    }
    if state.right {
        push(
            "tab-option:close-right".into(),
            "Close tabs to the right",
            None,
            Choice::CloseRight,
        );
    }
}

/// "Start evidence log" or "Stop evidence log", depending on the focused pane, with the
/// shortcut of `Action::ToggleEvidenceLog`.
fn recording(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    let Some(active) = snapshot.recording else {
        return;
    };
    let english = if active {
        "Stop evidence log"
    } else {
        "Start evidence log"
    };
    let mut entry = bilingual_entry(
        "recording:toggle".to_owned(),
        Kind::Recording,
        english,
        None,
        None,
        Command::ToggleRecording,
    );
    entry.shortcut = Some(snapshot.keymap.shortcut_label(Action::ToggleEvidenceLog))
        .filter(|key| !key.is_empty());
    out.push(entry);
}

/// "Evidence logs…": the list of the logs, always (the files are the user's own, also when the
/// system policy allows no new ones).
fn evidence_logs(out: &mut Vec<PaletteEntry>) {
    out.push(bilingual_entry(
        "recording:logs".to_owned(),
        Kind::Recording,
        "Evidence logs…",
        None,
        None,
        Command::EvidenceLogs,
    ));
}

/// The case file entries, always: without an open case they open the list of case files
/// (and say so), so the palette needs to know nothing about the case.
fn case_entries(out: &mut Vec<PaletteEntry>) {
    use crate::case_card::Cmd;
    for (id, english, cmd) in [
        ("case:new", "New case…", Cmd::New),
        ("case:open", "Open case…", Cmd::Open),
        ("case:pane", "Add pane to case", Cmd::AddPane),
        ("case:note", "Add note to case", Cmd::AddNote),
        ("case:bookmarks", "Add bookmarks to case", Cmd::AddBookmarks),
        ("case:check", "Check case file", Cmd::Check),
        ("case:export", "Export case…", Cmd::Export),
    ] {
        out.push(bilingual_entry(
            id.to_owned(),
            Kind::Recording,
            english,
            None,
            None,
            Command::Case(cmd),
        ));
    }
}

/// The SOC tools: the timeline of all panes and the triage sets, always.
fn soc_entries(out: &mut Vec<PaletteEntry>) {
    for (id, english, command) in [
        ("soc:timeline", "Timeline of all panes…", Command::Timeline),
        ("soc:triage", "Run a triage set…", Command::Triage),
    ] {
        out.push(bilingual_entry(
            id.to_owned(),
            Kind::Recording,
            english,
            None,
            None,
            command,
        ));
    }
}

/// The broadcast menu's choices: start a broadcast for the tab (or its group) while it has none,
/// stop it while it has one.
fn broadcast(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    use crate::broadcast_menu::Choice;
    let state = snapshot.broadcast;
    let mut offered: Vec<(&str, &'static str, Choice)> = Vec::new();
    if state.on {
        offered.push(("broadcast:stop", "Stop broadcast", Choice::Stop));
    } else {
        offered.push((
            "broadcast:tab",
            "Broadcast to all panes in this tab",
            Choice::AllInTab,
        ));
        if state.grouped {
            offered.push((
                "broadcast:group",
                "Broadcast to all panes of the group",
                Choice::AllInGroup,
            ));
        }
    }
    // With a broadcast on, the card opens pre-checked with its members.
    offered.push(("broadcast:pick", "Broadcast: choose panes…", Choice::Pick));
    offered.push(("broadcast:click", "Broadcast: click panes…", Choice::Click));
    if state.on && state.result {
        offered.push((
            "broadcast:result",
            "Broadcast: show last result",
            Choice::ShowResult,
        ));
    }
    if state.on {
        offered.push((
            "broadcast:copy-hosts",
            "Broadcast: copy host names",
            Choice::CopyHosts,
        ));
    }
    for (id, english, choice) in offered {
        out.push(bilingual_entry(
            id.to_owned(),
            Kind::Broadcast,
            english,
            None,
            None,
            Command::Broadcast(choice),
        ));
    }
    // The focused pane's entry of its context menu.
    if let Some(excluded) = state.focused_excluded {
        let english = if excluded {
            "Include this pane in broadcast"
        } else {
            "Exclude this pane from broadcast"
        };
        out.push(bilingual_entry(
            "broadcast:pane".to_owned(),
            Kind::Broadcast,
            english,
            None,
            None,
            Command::ToggleBroadcastPane,
        ));
    }
    for selection in &snapshot.saved_selections {
        out.push(bilingual_entry(
            format!("broadcast:sel:{}", selection.name),
            Kind::Broadcast,
            "Broadcast selection: {name}",
            Some(("name", &plain(&selection.name))),
            Some(selection.summary.clone()),
            Command::BroadcastSelection(selection.name.clone()),
        ));
    }
    for entry in &snapshot.broadcast_history {
        out.push(bilingual_entry(
            format!("{HISTORY_ID_PREFIX}{}", entry.seq),
            Kind::Broadcast,
            "Broadcast history: {command}",
            Some(("command", &plain(&entry.command))),
            Some(entry.detail.clone()),
            Command::Broadcast(crate::broadcast_menu::Choice::Recall(entry.seq)),
        ));
    }
}

/// "New tab: <profile>" for every profile, the built-in one included; the default one says so.
fn profiles(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    let other = i18n::other_language();
    for profile in snapshot.profiles.iter().take(MAX_PROFILES) {
        let label = plain(&profile.label);
        let alt_label = if profile.name == crate::profiles::BUILTIN_NAME {
            tr_in(other, crate::profiles::BUILTIN_NAME).to_owned()
        } else {
            label.clone()
        };
        out.push(PaletteEntry {
            dimmed: false,
            id: format!("profile:{}", profile.name),
            kind: Kind::Profile,
            title: fill(tr("New tab: {name}"), &[("name", &label)]),
            alt_title: Some(fill(
                tr_in(other, "New tab: {name}"),
                &[("name", &alt_label)],
            )),
            hint: profile.is_default.then(|| tr("default profile").to_owned()),
            shortcut: None,
            command: Command::NewTabWithProfile(profile.name.clone()),
        });
    }
}

/// Most pane labels named in the hint of a snippet that does not fit.
const MISSES_IN_HINT: usize = 3;

/// One entry per snippet that fits the focused pane (with broadcast: every participating
/// pane): its name, with the description or the first line as the hint. The others are
/// hidden behind one row "Show hidden snippets", which lists them dimmed, with their scope.
fn snippets(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    let mut hidden = 0;
    let mut dimmed = 0;
    for snippet in snapshot.snippets.iter().take(MAX_SNIPPETS) {
        let title = plain(&snippet.name);
        if title.is_empty() {
            continue;
        }
        let fits = snippet.misses.is_empty();
        if !fits && !snapshot.show_hidden_snippets {
            hidden += 1;
            continue;
        }
        let hint = if fits {
            plain(&snippet.hint)
        } else {
            dimmed += 1;
            let scope = snippet.scope.clone().unwrap_or_default();
            if snippet.panes > 1 {
                let mut panes = snippet
                    .misses
                    .iter()
                    .take(MISSES_IN_HINT)
                    .map(|label| plain(label))
                    .collect::<Vec<_>>()
                    .join(", ");
                if snippet.misses.len() > MISSES_IN_HINT {
                    panes += ", …";
                }
                fill(
                    tr("Only for {scope} · does not fit {panes}"),
                    &[("panes", &panes), ("scope", &scope)],
                )
            } else {
                fill(tr("Only for {scope}"), &[("scope", &scope)])
            }
        };
        let (id, command, hint) = match &snippet.plugin {
            // A plugin's snippet always names the plugin, so it cannot pass for one of the user's.
            Some((plugin, plugin_title)) => (
                format!("plugin-snippet:{plugin}:{}", snippet.name),
                Command::InsertPluginSnippet {
                    plugin: plugin.clone(),
                    name: snippet.name.clone(),
                },
                fill(
                    tr("Plugin: {plugin} · {hint}"),
                    &[("hint", &hint), ("plugin", &plain(plugin_title))],
                ),
            ),
            None => (
                format!("snippet:{}", snippet.name),
                Command::InsertSnippet(snippet.name.clone()),
                hint,
            ),
        };
        out.push(PaletteEntry {
            dimmed: !fits,
            id,
            kind: Kind::Snippet,
            title,
            alt_title: None,
            hint: Some(plain(&hint)).filter(|hint| !hint.is_empty()),
            shortcut: None,
            command,
        });
    }
    let toggle = if hidden > 0 {
        Some((
            fill(
                tr("Show hidden snippets ({count})"),
                &[("count", &hidden.to_string())],
            ),
            Some(tr("Snippets for other hosts, dimmed").to_owned()),
            true,
        ))
    } else if dimmed > 0 {
        Some((tr("Hide snippets for other panes").to_owned(), None, false))
    } else {
        None
    };
    if let Some((title, hint, on)) = toggle {
        out.push(PaletteEntry {
            dimmed: false,
            id: "snippets:show-hidden".to_owned(),
            kind: Kind::Snippet,
            title,
            alt_title: None,
            hint,
            shortcut: None,
            command: Command::ShowHiddenSnippets(on),
        });
    }
}

/// Most plugin commands offered.
const MAX_PLUGIN_COMMANDS: usize = 200;

/// One entry per command of a running plugin; the hint always names the plugin (a plugin cannot
/// pass a command off as one of Patina's own) and marks a powerful one.
fn plugin_commands(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    for command in snapshot.plugin_commands.iter().take(MAX_PLUGIN_COMMANDS) {
        let title = plain(&command.title);
        if title.is_empty() {
            continue;
        }
        let plugin = plain(&command.plugin_title);
        if command.panel {
            out.push(PaletteEntry {
                dimmed: false,
                id: format!("plugin-panel:{}:{}", command.plugin, command.id),
                kind: Kind::Plugin,
                title,
                alt_title: None,
                hint: Some(fill(tr("Plugin sidebar: {plugin}"), &[("plugin", &plugin)])),
                shortcut: None,
                command: Command::PluginPanel {
                    plugin: command.plugin.clone(),
                    panel: command.id.clone(),
                },
            });
            // The same view in a pane or a tab of its own (see `plugin_view_app.rs`).
            for (tab, kind, text) in [
                (false, "pane", tr("Open “{view}” as pane")),
                (true, "tab", tr("Open “{view}” as tab")),
            ] {
                out.push(PaletteEntry {
                    dimmed: false,
                    id: format!("plugin-{kind}:{}:{}", command.plugin, command.id),
                    kind: Kind::Plugin,
                    title: fill(text, &[("view", &plain(&command.title))]),
                    alt_title: None,
                    hint: Some(fill(tr("Plugin sidebar: {plugin}"), &[("plugin", &plugin)])),
                    shortcut: None,
                    command: Command::PluginView {
                        plugin: command.plugin.clone(),
                        panel: command.id.clone(),
                        tab,
                    },
                });
            }
            continue;
        }
        let hint = fill(
            match command.powerful {
                Powerful::No => tr("Plugin: {plugin}"),
                Powerful::Sends => tr("Plugin: {plugin} · reads the screen and sends text"),
                Powerful::Network => {
                    tr("Plugin: {plugin} · reads the screen and can send it to its servers")
                }
                Powerful::SendsAndNetwork => tr(
                    "Plugin: {plugin} · reads the screen, sends text and can send it to its servers",
                ),
                Powerful::Channels => {
                    tr("Plugin: {plugin} · reads the screen and can publish it in its channels")
                }
            },
            &[("plugin", &plugin)],
        );
        out.push(PaletteEntry {
            dimmed: false,
            id: format!("plugin:{}:{}", command.plugin, command.id),
            kind: Kind::Plugin,
            title,
            alt_title: None,
            hint: Some(hint),
            shortcut: None,
            command: Command::Plugin {
                plugin: command.plugin.clone(),
                command: command.id.clone(),
            },
        });
    }
}

/// "Open layout: <name>" per saved layout, then "Save tab as layout…" and "Save window as layout…".
fn layouts(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    for layout in snapshot.layouts.iter().take(MAX_LAYOUTS) {
        let name = plain(&layout.name);
        if name.is_empty() {
            continue;
        }
        out.push(bilingual_entry(
            format!("layout:open:{}", layout.name),
            Kind::Layout,
            "Open layout: {name}",
            Some(("name", &name)),
            Some(plain(&layout.hint)).filter(|hint| !hint.is_empty()),
            Command::OpenLayout(layout.name.clone()),
        ));
    }
    for (id, english, command) in [
        (
            "layout:save-tab",
            "Save tab as layout…",
            Command::SaveTabAsLayout,
        ),
        (
            "layout:save-window",
            "Save window as layout…",
            Command::SaveWindowAsLayout,
        ),
        (
            "layout:save-windows",
            "Save all windows as layout…",
            Command::SaveAllWindowsAsLayout,
        ),
    ] {
        if command == Command::SaveAllWindowsAsLayout && !snapshot.several_windows {
            continue;
        }
        out.push(bilingual_entry(
            id.to_owned(),
            Kind::Layout,
            english,
            None,
            None,
            command,
        ));
    }
}

/// "Switch to workspace: <name>" per workspace (the active one marked), "Leave workspace “<name>”"
/// while one is active and "Save current as workspace…".
fn workspaces(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    let info = &snapshot.workspaces;
    let active = info.active.as_deref();
    for (name, hint) in info.list.iter().take(crate::workspaces::MAX_WORKSPACES) {
        let shown = plain(name);
        if shown.is_empty() {
            continue;
        }
        let mut hint = plain(hint);
        if active.is_some_and(|active| crate::cleantext::same_name(active, name)) {
            hint = format!("{hint} · {}", tr("active"));
        }
        out.push(bilingual_entry(
            format!("workspace:switch:{name}"),
            Kind::Workspace,
            "Switch to workspace: {name}",
            Some(("name", &shown)),
            Some(hint),
            Command::SwitchWorkspace(name.clone()),
        ));
    }
    if let Some(active) = active {
        out.push(bilingual_entry(
            "workspace:leave".to_owned(),
            Kind::Workspace,
            "Leave workspace “{name}”",
            Some(("name", &plain(active))),
            None,
            Command::LeaveWorkspace,
        ));
    }
    out.push(bilingual_entry(
        "workspace:save".to_owned(),
        Kind::Workspace,
        "Save current as workspace…",
        None,
        None,
        Command::SaveAsWorkspace,
    ));
}

/// "VPN for this pane: “x”" per profile the pane may start, or "Turn off VPN for this pane".
fn vpn(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    if let Some(pane) = snapshot.vpn_off {
        out.push(bilingual_entry(
            "vpn:off".to_owned(),
            Kind::Vpn,
            "Turn off VPN for this pane",
            None,
            None,
            Command::VpnOff(pane),
        ));
    }
    for name in snapshot
        .vpn_profiles
        .iter()
        .take(crate::vpn::file::MAX_PROFILES)
    {
        let shown = plain(name);
        if shown.is_empty() {
            continue;
        }
        out.push(bilingual_entry(
            format!("vpn:start:{name}"),
            Kind::Vpn,
            "VPN for this pane: “{name}”",
            Some(("name", &shown)),
            None,
            Command::VpnStart(name.clone()),
        ));
    }
}

/// "Share pane…", "Show remote access" and the emergency stop (see `remote/share/app.rs`).
fn remote(out: &mut Vec<PaletteEntry>) {
    for (id, english, msg) in crate::remote::share::command::palette_entries() {
        out.push(bilingual_entry(
            id.to_owned(),
            Kind::Action,
            english,
            None,
            None,
            Command::Remote(msg),
        ));
    }
}

/// Per paired device: "Kept shells on “x”…" (its list on the "Remote access" page).
fn remote_shells(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    for (fingerprint, name) in &snapshot.remote_devices {
        let name = plain(name);
        out.push(bilingual_entry(
            format!("remote-shells:{fingerprint}"),
            Kind::Action,
            "Kept shells on “{name}”…",
            Some(("name", &name)),
            None,
            Command::RemoteShells(*fingerprint),
        ));
    }
}

/// "SSH tunnels…", then per tunnel "Start tunnel “x”", "Reconnect tunnel “x”" (it failed) or
/// "Stop tunnel “x”" (starting or active), with what it does as the hint. A tunnel that may not
/// start is not offered (the list shows why).
fn tunnels(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    use crate::tunnel_list::Shown;
    if snapshot.tunnels.is_empty() {
        return;
    }
    out.push(bilingual_entry(
        "tunnels".to_owned(),
        Kind::Tunnel,
        "SSH tunnels…",
        None,
        None,
        Command::Tunnels,
    ));
    for tunnel in snapshot.tunnels.iter().take(crate::tunnels::MAX_TUNNELS) {
        let name = plain(&tunnel.name);
        if name.is_empty() {
            continue;
        }
        let start = || {
            (
                format!("tunnel:start:{}", tunnel.name),
                Command::TunnelStart(tunnel.name.clone()),
            )
        };
        let (english, (id, command)) = match tunnel.shown {
            Shown::Starting | Shown::Active => (
                "Stop tunnel “{name}”",
                (
                    format!("tunnel:stop:{}", tunnel.name),
                    Command::TunnelStop(tunnel.name.clone()),
                ),
            ),
            Shown::Failed if tunnel.allowed => ("Reconnect tunnel “{name}”", start()),
            Shown::Stopped if tunnel.allowed => ("Start tunnel “{name}”", start()),
            Shown::Stopping | Shown::Failed | Shown::Stopped => continue,
        };
        out.push(bilingual_entry(
            id,
            Kind::Tunnel,
            english,
            Some(("name", &name)),
            Some(plain(&tunnel.summary)).filter(|hint| !hint.is_empty()),
            command,
        ));
    }
}

/// "Connect with tmux" (with the host as the hint), "Reconnect tmux", and in the tab of an
/// attached tmux connection "New tmux window" and "Detach from tmux".
fn tmux(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    let Some(info) = &snapshot.tmux else {
        return;
    };
    if let Some(host) = &info.connect {
        out.push(bilingual_entry(
            "tmux:connect".to_owned(),
            Kind::Tmux,
            "Connect with tmux",
            None,
            Some(plain(host)).filter(|hint| !hint.is_empty()),
            Command::TmuxConnect,
        ));
    }
    if info.reconnect {
        out.push(bilingual_entry(
            "tmux:reconnect".to_owned(),
            Kind::Tmux,
            "Reconnect tmux",
            None,
            None,
            Command::TmuxReconnect,
        ));
    }
    if info.attached_tab {
        out.push(bilingual_entry(
            "tmux:new_window".to_owned(),
            Kind::Tmux,
            "New tmux window",
            None,
            None,
            Command::TmuxNewWindow,
        ));
        out.push(bilingual_entry(
            "tmux:detach".to_owned(),
            Kind::Tmux,
            "Detach from tmux",
            None,
            None,
            Command::TmuxDetach,
        ));
    }
}

fn tabs(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    for tab in snapshot.tabs.iter().take(MAX_TABS) {
        let mut hint = tab
            .detail
            .as_deref()
            .map(plain)
            .filter(|detail| !detail.is_empty());
        if tab.active {
            hint = Some(match hint {
                Some(detail) => format!("{detail} · {}", tr("current tab")),
                None => tr("current tab").to_owned(),
            });
        }
        out.push(PaletteEntry {
            dimmed: false,
            id: format!("tab:{}", tab.id),
            kind: Kind::Tab,
            title: plain(&tab.title),
            alt_title: None,
            hint,
            shortcut: None,
            command: Command::SwitchTab(tab.id),
        });
    }
}

fn settings_pages(out: &mut Vec<PaletteEntry>) {
    let other = i18n::other_language();
    for category in Category::ALL {
        let page = category.english_label();
        out.push(PaletteEntry {
            dimmed: false,
            id: format!("settings:{page}"),
            kind: Kind::Settings,
            title: fill(tr("Settings: {page}"), &[("page", category.label())]),
            alt_title: Some(fill(
                tr_in(other, "Settings: {page}"),
                &[("page", tr_in(other, page))],
            )),
            hint: None,
            shortcut: None,
            command: Command::SettingsPage(category),
        });
    }
}

fn host_lists(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    for list in snapshot.lists.iter().take(MAX_LISTS) {
        let name = plain(&list.name);
        if name.is_empty() {
            continue;
        }
        let hint = i18n::count_text(list.hosts, "1 host", "{count} hosts");
        out.push(bilingual_entry(
            format!("list:{}", list.name),
            Kind::HostList,
            "Open host list: {name}",
            Some(("name", &name)),
            Some(hint),
            Command::OpenHostList(list.name.clone()),
        ));
    }
}

/// "Color scheme: <name>" for "follow the system", every built-in scheme and every custom one.
fn schemes(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    let other = i18n::other_language();
    for (setting, name) in crate::settings_pages::scheme_choices() {
        let name = plain(&name);
        // The name of "follow the system" is a text of its own, the others are proper names.
        let alt_name = if setting == SchemeSetting::System {
            tr_in(other, "Follow system").to_owned()
        } else {
            name.clone()
        };
        out.push(PaletteEntry {
            dimmed: false,
            id: format!("scheme:{}", setting.id()),
            kind: Kind::Scheme,
            title: fill(tr("Color scheme: {name}"), &[("name", &name)]),
            alt_title: Some(fill(
                tr_in(other, "Color scheme: {name}"),
                &[("name", &alt_name)],
            )),
            hint: (setting == snapshot.scheme).then(|| tr("in use").to_owned()),
            shortcut: None,
            command: Command::SetScheme(setting.id().to_owned()),
        });
    }
}

/// "What's new", the failed connections and the tool check: always offered.
fn info(out: &mut Vec<PaletteEntry>) {
    out.push(bilingual_entry(
        "info:whats_new".to_owned(),
        Kind::Info,
        "What's new",
        None,
        None,
        Command::WhatsNew,
    ));
    out.push(bilingual_entry(
        "info:failed_connections".to_owned(),
        Kind::Info,
        "Failed connections",
        None,
        None,
        Command::Failures,
    ));
    // The tool check is a section of the System page; choosing the page checks again.
    out.push(bilingual_entry(
        "info:tool_check".to_owned(),
        Kind::Info,
        "Tool check",
        None,
        None,
        Command::SettingsPage(Category::System),
    ));
}

/// An entry with its title in both languages; `value` fills one placeholder of the title:
/// `(key, value)` puts `value` in place of `{key}`.
pub(crate) fn bilingual_entry(
    id: String,
    kind: Kind,
    english: &'static str,
    value: Option<(&str, &str)>,
    hint: Option<String>,
    command: Command,
) -> PaletteEntry {
    let title = |language| match value {
        Some((key, value)) => fill(tr_in(language, english), &[(key, value)]),
        None => tr_in(language, english).to_owned(),
    };
    PaletteEntry {
        dimmed: false,
        id,
        kind,
        title: title(i18n::language()),
        alt_title: Some(title(i18n::other_language())),
        hint,
        shortcut: None,
        command,
    }
}

/// "Save scrollback to a file" and "Open scrollback in a new pane" while the focused pane has
/// no full-screen program.
fn scrollback(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    if !snapshot.comfort.scrollback {
        return;
    }
    out.push(bilingual_entry(
        "scrollback:save".to_owned(),
        Kind::Action,
        "Save scrollback to a file",
        None,
        None,
        Command::SaveScrollback,
    ));
    if let Some(viewer) = &snapshot.comfort.viewer {
        out.push(bilingual_entry(
            "scrollback:view".to_owned(),
            Kind::Action,
            "Open scrollback in a new pane",
            None,
            Some(plain(viewer)),
            Command::ViewScrollback,
        ));
    }
}

/// "Reopen: <name>" for each of the last closed tabs and panes, newest first.
fn reopen(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    for closed in &snapshot.comfort.closed {
        out.push(bilingual_entry(
            format!("reopen:{}", closed.seq),
            Kind::Reopen,
            "Reopen: {name}",
            Some(("name", &plain(&closed.title))),
            Some(plain(&closed.hint)),
            Command::Reopen(closed.seq),
        ));
    }
}

/// "Bookmark: <line>" for each bookmark of the focused pane, then "Show bookmarks" and
/// "Remove all bookmarks".
fn bookmarks(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    let marks = &snapshot.comfort.bookmarks;
    if marks.is_empty() {
        return;
    }
    for mark in marks {
        out.push(bilingual_entry(
            format!("bookmark:{}", mark.id),
            Kind::Bookmark,
            "Bookmark: {name}",
            Some(("name", &plain(&mark.label))),
            Some(plain(&mark.hint)),
            Command::JumpBookmark(mark.id),
        ));
    }
    out.push(bilingual_entry(
        "bookmarks:show".to_owned(),
        Kind::Bookmark,
        "Show bookmarks",
        None,
        None,
        Command::ShowBookmarks,
    ));
    out.push(bilingual_entry(
        "bookmarks:clear".to_owned(),
        Kind::Bookmark,
        "Remove all bookmarks",
        None,
        None,
        Command::ClearBookmarks,
    ));
}

/// "Delete the input history of this host" while the focused pane's host has one.
fn editor_history(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    let Some(host) = &snapshot.editor_history else {
        return;
    };
    out.push(bilingual_entry(
        "editor:clear-history".to_owned(),
        Kind::Action,
        "Delete the input history of this host",
        None,
        Some(plain(host)),
        Command::ClearEditorHistory,
    ));
}

/// "Disconnect shared connection" while the focused pane was started with one.
fn shared_connection(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    let Some(host) = &snapshot.shared_connection else {
        return;
    };
    out.push(bilingual_entry(
        "pane:disconnect-shared".to_owned(),
        Kind::Action,
        "Disconnect shared connection",
        None,
        Some(fill(
            tr("Ends the ssh connection the panes to {host} share"),
            &[("host", &plain(host))],
        )),
        Command::DisconnectShared,
    ));
}

/// "Watch command…", or "Show watch" and "Stop watch" while the focused pane has a running
/// watch.
fn watch(snapshot: &Snapshot<'_>, out: &mut Vec<PaletteEntry>) {
    let Some(active) = snapshot.watch else {
        return;
    };
    if !active {
        out.push(bilingual_entry(
            "watch:start".to_owned(),
            Kind::Action,
            "Watch command…",
            None,
            Some(tr("Runs a command again and again and highlights what changed").to_owned()),
            Command::Watch,
        ));
        return;
    }
    out.push(bilingual_entry(
        "watch:show".to_owned(),
        Kind::Action,
        "Show watch",
        None,
        None,
        Command::Watch,
    ));
    out.push(bilingual_entry(
        "watch:stop".to_owned(),
        Kind::Action,
        "Stop watch",
        None,
        None,
        Command::StopWatch,
    ));
}

impl PaletteEntry {
    /// Texts besides the title that find this entry: the title in the other
    /// language, the hint and the kind's tag (in both languages); in the shortcut
    /// overview also the key ("ctrl+shift+k" finds its row).
    pub fn secondary_texts(&self) -> Vec<&str> {
        let mut texts: Vec<&str> = Vec::new();
        texts.extend(self.alt_title.as_deref());
        texts.extend(self.hint.as_deref());
        if self.kind == Kind::Shortcut {
            texts.extend(self.shortcut.as_deref());
        }
        if let Some(tag) = self.kind.tag() {
            texts.push(tag);
        }
        if let Some(tag) = self.kind.english_tag() {
            texts.push(tag);
        }
        texts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(keymap: &Keymap) -> Snapshot<'_> {
        Snapshot {
            keymap,
            agents: Vec::new(),
            comfort: ComfortInfo {
                closed: vec![ClosedInfo {
                    seq: 1,
                    title: "logs".into(),
                    hint: "Tab · 2 panes".into(),
                }],
                bookmarks: vec![BookmarkInfo {
                    id: 1,
                    label: "make test".into(),
                    hint: "12 lines up · 10:00".into(),
                }],
                scrollback: true,
                viewer: Some("less".into()),
            },
            tabs: vec![
                TabInfo {
                    id: 3,
                    title: "bash".into(),
                    detail: None,
                    active: true,
                },
                TabInfo {
                    id: 9,
                    title: "DNS live (1/2)".into(),
                    detail: Some("DNS live".into()),
                    active: false,
                },
            ],
            lists: vec![
                ListInfo {
                    name: "DNS live".into(),
                    hosts: 3,
                },
                ListInfo {
                    name: "Solo".into(),
                    hosts: 1,
                },
            ],
            can_jump_prompts: true,
            has_selection: true,
            several_panes: true,
            maximised: false,
            bars: true,
            recording: Some(false),
            profiles: vec![
                ProfileInfo {
                    name: "Default".into(),
                    label: "Default".into(),
                    is_default: true,
                },
                ProfileInfo {
                    name: "Work".into(),
                    label: "Work".into(),
                    is_default: false,
                },
            ],
            snippets: vec![
                SnippetInfo {
                    name: "Disk usage".into(),
                    hint: "df -h".into(),
                    ..Default::default()
                },
                SnippetInfo {
                    name: "Copy to host".into(),
                    hint: "Copies a file".into(),
                    ..Default::default()
                },
            ],
            show_hidden_snippets: false,
            plugin_commands: Vec::new(),
            copy_markdown: false,
            copy_whole_block: false,
            can_jump_failed: true,
            block_table: false,
            automatic: true,
            block: None,
            pane_zoomed: false,
            several_windows: false,
            layouts: vec![LayoutInfo {
                name: "Ops".into(),
                hint: "2 tabs, 3 panes".into(),
            }],
            workspaces: WorkspacesInfo {
                list: vec![("Lab".into(), "layout “Ops”".into())],
                active: None,
            },
            scheme: SchemeSetting::PatinaDark,
            tab: TabState::default(),
            broadcast: BroadcastState::default(),
            saved_selections: Vec::new(),
            broadcast_history: Vec::new(),
            tunnels: Vec::new(),
            vpn_profiles: Vec::new(),
            vpn_off: None,
            tmux: None,
            editor_history: None,
            shared_connection: None,
            host_docs: false,
            watch: None,
            remote_devices: Vec::new(),
        }
    }

    #[test]
    fn the_visible_tab_offers_its_menu_entries() {
        let keymap = Keymap::default();
        let mut state = snapshot(&keymap);
        let has = |entries: &[PaletteEntry], id: &str| entries.iter().any(|entry| entry.id == id);
        let entries = build(&state);
        for id in [
            "tab-option:pin",
            "tab-option:protect",
            "tab-option:duplicate",
            "tab-option:color:copper",
            "tab-option:close-others",
            "action:rename_tab",
            "action:close_tab",
        ] {
            assert!(has(&entries, id), "{id}");
        }
        assert!(!has(&entries, "tab-option:close-right"));
        assert!(!has(&entries, "tab-option:color:none"));
        assert!(
            !has(&entries, "tab-option:copy-hosts"),
            "no pane with a host"
        );
        let pin = entries
            .iter()
            .find(|entry| entry.id == "tab-option:pin")
            .unwrap();
        assert_eq!(pin.title, "Pin tab");
        assert_eq!(pin.command, Command::TabChoice(Choice::TogglePin));
        assert!(!has(&entries, "tab-option:reconnect-all"), "no host panes");
        state.tab = TabState {
            pinned: true,
            protected: true,
            color: Some(TabColor::Copper),
            right: true,
            hosts: HostActions {
                copy: true,
                ..HostActions::default()
            },
        };
        state.tabs.truncate(1);
        let entries = build(&state);
        let title = |id: &str| {
            entries
                .iter()
                .find(|entry| entry.id == id)
                .unwrap()
                .title
                .clone()
        };
        assert_eq!(title("tab-option:pin"), "Unpin tab");
        assert_eq!(title("tab-option:protect"), "Unprotect tab");
        assert_eq!(title("tab-option:color:none"), "Tab colour: none");
        assert_eq!(title("tab-option:color:blue"), "Tab colour: Blue");
        assert!(
            !has(&entries, "tab-option:color:copper"),
            "the colour in use"
        );
        assert!(!has(&entries, "tab-option:close-others"), "a single tab");
        assert!(has(&entries, "tab-option:close-right"));
        assert_eq!(title("tab-option:copy-hosts"), "Copy host names");
        assert!(!has(&entries, "tab-option:reconnect-all"));
        // A tab with host panes offers the group actions that do something now.
        state.tab.hosts.group = true;
        state.tab.hosts.running = true;
        let entries = build(&state);
        let command = |id: &str| {
            entries
                .iter()
                .find(|entry| entry.id == id)
                .map(|entry| entry.command.clone())
        };
        assert_eq!(
            command("tab-option:reconnect-all"),
            Some(Command::TabChoice(Choice::Group(GroupAction::ReconnectAll)))
        );
        assert_eq!(
            command("tab-option:disconnect-all"),
            Some(Command::TabChoice(Choice::Group(
                GroupAction::DisconnectAll
            )))
        );
        assert_eq!(command("tab-option:reconnect-ended"), None, "nothing ended");
        state.tab.hosts.running = false;
        state.tab.hosts.stopped = true;
        let entries = build(&state);
        assert!(has(&entries, "tab-option:reconnect-ended"));
        assert!(!has(&entries, "tab-option:disconnect-all"), "nothing runs");
    }

    #[test]
    fn the_selection_can_be_compared() {
        let keymap = Keymap::default();
        let mut state = snapshot(&keymap);
        state.has_selection = false;
        let ids = |state: &Snapshot<'_>| -> Vec<String> {
            build(state)
                .into_iter()
                .filter(|entry| entry.id.starts_with("selection-compare:"))
                .map(|entry| entry.id)
                .collect()
        };
        assert!(ids(&state).is_empty());
        state.has_selection = true;
        assert_eq!(
            ids(&state),
            ["selection-compare:mark", "selection-compare:compare"]
        );
    }

    #[test]
    fn block_entries_follow_the_focused_panes_block() {
        use crate::menu::BlockOp;
        let keymap = Keymap::default();
        let mut state = snapshot(&keymap);
        let block_ids = |state: &Snapshot<'_>| -> Vec<String> {
            build(state)
                .into_iter()
                .filter(|entry| entry.id.starts_with("block:"))
                .map(|entry| entry.id)
                .collect()
        };
        state.block = None;
        assert!(block_ids(&state).is_empty(), "no finished block");
        state.block = Some(false);
        assert_eq!(
            block_ids(&state),
            [
                "block:copy_output",
                "block:copy_command",
                "block:copy_markdown",
                "block:copy_evidence",
                "block:add_to_case",
                "block:save_output",
                "block:select_output",
                "block:find_iocs",
                "block:mark_compare",
                "block:compare_marked",
                "block:create_rule",
                "block:ask_ai"
            ]
        );
        state.block = Some(true);
        let entries = build(&state);
        let run = entries
            .iter()
            .find(|entry| entry.id == "block:run_again")
            .expect("offered while the shell waits");
        assert_eq!(run.command, Command::Block(BlockOp::RunAgain));
        assert_eq!(run.title, tr("Command block: run again"));
        // Every title has a translation (searched in the other language).
        for english in [
            "Command block: copy output",
            "Command block: copy command",
            "Command block: copy as Markdown",
            "Command block: save output to a file",
            "Command block: select output",
            "Command block: run again",
            "Command block: create rule",
            "Command block: ask AI",
        ] {
            assert_ne!(tr_in(i18n::Lang::De, english), english);
        }
    }

    fn ids(entries: &[PaletteEntry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.id.as_str()).collect()
    }

    #[test]
    fn every_action_is_offered_when_it_applies() {
        let keymap = Keymap::default();
        let entries = build(&snapshot(&keymap));
        for action in Action::ALL {
            let offered = entries
                .iter()
                .any(|entry| entry.command == Command::Action(action));
            let expected = !matches!(
                action,
                Action::DeleteWordLeft
                    | Action::DeleteWordRight
                    | Action::WordLeft
                    | Action::WordRight
                    | Action::CommandPalette
                    | Action::OpenSnippets
                    | Action::ContextMenu
                    | Action::ToggleEvidenceLog
            );
            assert_eq!(offered, expected, "{action:?}");
        }
        // New actions appear without touching the palette: the list is driven by `Action::ALL`.
        let actions = entries
            .iter()
            .filter(|entry| matches!(entry.command, Command::Action(_)))
            .count();
        assert_eq!(actions, Action::ALL.len() - 8);
    }

    #[test]
    fn actions_that_cannot_do_anything_now_are_hidden() {
        let keymap = Keymap::default();
        let mut state = snapshot(&keymap);
        state.can_jump_prompts = false;
        state.can_jump_failed = false;
        state.has_selection = false;
        state.several_panes = false;
        state.tabs.truncate(1);
        let entries = build(&state);
        let has = |action: Action| {
            entries
                .iter()
                .any(|entry| entry.command == Command::Action(action))
        };
        for hidden in [
            Action::PrevPrompt,
            Action::NextPrompt,
            Action::PrevFailedPrompt,
            Action::NextFailedPrompt,
            Action::Copy,
            Action::NextTab,
            Action::PrevTab,
            Action::MoveTabLeft,
            Action::MoveTabRight,
            Action::FocusLeft,
            Action::FocusRight,
            Action::FocusUp,
            Action::FocusDown,
            Action::MaximizePane,
        ] {
            assert!(!has(hidden), "{hidden:?}");
        }
        for shown in [
            Action::NewTab,
            Action::SplitBelow,
            Action::Paste,
            Action::Search,
            Action::ConnectToHost,
            Action::OpenSettings,
            Action::ToggleBroadcast,
        ] {
            assert!(has(shown), "{shown:?}");
        }
        // A maximised pane can always be brought back, even if the count says otherwise.
        state.maximised = true;
        let entries = build(&state);
        assert!(entries
            .iter()
            .any(|entry| entry.command == Command::Action(Action::MaximizePane)));
    }

    #[test]
    fn shortcuts_follow_the_current_keymap() {
        let mut keymap = Keymap::default();
        let entries = build(&snapshot(&keymap));
        let shortcut = |entries: &[PaletteEntry], action: Action| {
            entries
                .iter()
                .find(|entry| entry.command == Command::Action(action))
                .and_then(|entry| entry.shortcut.clone())
        };
        assert_eq!(
            shortcut(&entries, Action::NewTab).as_deref(),
            Some("Ctrl+Shift+T")
        );
        keymap
            .set(
                Action::NewTab,
                crate::keymap::Chord::parse("ctrl+alt+n").unwrap(),
            )
            .unwrap();
        let entries = build(&snapshot(&keymap));
        assert_eq!(
            shortcut(&entries, Action::NewTab).as_deref(),
            Some("Ctrl+Alt+N")
        );
        // Entries of other kinds have no shortcut (but the evidence log's start and stop).
        assert!(entries
            .iter()
            .filter(|entry| !matches!(entry.kind, Kind::Action | Kind::Recording))
            .all(|entry| entry.shortcut.is_none()));
    }

    #[test]
    fn kinds_come_in_a_fixed_order() {
        let keymap = Keymap::default();
        let entries = build(&snapshot(&keymap));
        let kinds: Vec<Kind> = entries.iter().map(|entry| entry.kind).collect();
        let mut sorted = kinds.clone();
        sorted.sort();
        assert_eq!(kinds, sorted);
        assert_eq!(
            entries
                .iter()
                .filter(|entry| entry.kind == Kind::Settings)
                .count(),
            Category::ALL.len()
        );
    }

    #[test]
    fn settings_pages_open_their_page() {
        let keymap = Keymap::default();
        let entries = build(&snapshot(&keymap));
        for category in Category::ALL {
            let entry = entries
                .iter()
                .find(|entry| entry.command == Command::SettingsPage(category))
                .expect("one entry per page");
            assert_eq!(
                entry.title,
                format!("Settings: {}", category.english_label())
            );
        }
    }

    #[test]
    fn tabs_show_title_and_group_or_host() {
        let keymap = Keymap::default();
        let entries = build(&snapshot(&keymap));
        let tabs: Vec<&PaletteEntry> = entries
            .iter()
            .filter(|entry| entry.kind == Kind::Tab)
            .collect();
        assert_eq!(tabs.len(), 2);
        assert_eq!(
            (tabs[0].title.as_str(), tabs[0].hint.as_deref()),
            ("bash", Some("current tab"))
        );
        assert_eq!(
            (tabs[1].title.as_str(), tabs[1].hint.as_deref()),
            ("DNS live (1/2)", Some("DNS live"))
        );
        assert_eq!(tabs[1].command, Command::SwitchTab(9));
    }

    #[test]
    fn the_input_history_of_the_host_can_be_deleted_while_it_has_commands() {
        let keymap = Keymap::default();
        let find = |entries: &[PaletteEntry]| {
            entries
                .iter()
                .find(|entry| entry.command == Command::ClearEditorHistory)
                .cloned()
        };
        assert_eq!(find(&build(&snapshot(&keymap))), None);
        let entries = build(&Snapshot {
            editor_history: Some("web01".to_owned()),
            ..snapshot(&keymap)
        });
        let entry = find(&entries).expect("offered");
        assert_eq!(entry.title, "Delete the input history of this host");
        assert_eq!(entry.hint.as_deref(), Some("web01"));
        assert_eq!(entry.id, "editor:clear-history");
    }

    #[test]
    fn a_shared_connection_can_be_disconnected_from_its_pane() {
        let keymap = Keymap::default();
        let find = |entries: &[PaletteEntry]| {
            entries
                .iter()
                .find(|entry| entry.command == Command::DisconnectShared)
                .cloned()
        };
        assert_eq!(find(&build(&snapshot(&keymap))), None);
        let entries = build(&Snapshot {
            shared_connection: Some("root@web01".to_owned()),
            ..snapshot(&keymap)
        });
        let entry = find(&entries).expect("offered");
        assert_eq!(entry.title, "Disconnect shared connection");
        assert_eq!(
            entry.hint.as_deref(),
            Some("Ends the ssh connection the panes to root@web01 share")
        );
        assert_eq!(entry.id, "pane:disconnect-shared");
        assert_eq!(entry.kind, Kind::Action);
    }

    #[test]
    fn host_lists_open_the_dialog_with_the_list() {
        let keymap = Keymap::default();
        let entries = build(&snapshot(&keymap));
        let lists: Vec<&PaletteEntry> = entries
            .iter()
            .filter(|entry| entry.kind == Kind::HostList)
            .collect();
        assert_eq!(lists.len(), 2);
        assert_eq!(lists[0].title, "Open host list: DNS live");
        assert_eq!(lists[0].hint.as_deref(), Some("3 hosts"));
        assert_eq!(lists[0].command, Command::OpenHostList("DNS live".into()));
        assert_eq!(lists[1].hint.as_deref(), Some("1 host"));
        // The command carries the list's real name, not the shown text.
        let odd = Snapshot {
            lists: vec![ListInfo {
                name: "a\u{1b}[31m\nb".into(),
                hosts: 2,
            }],
            ..snapshot(&keymap)
        };
        let entries = build(&odd);
        let entry = entries
            .iter()
            .find(|entry| entry.kind == Kind::HostList)
            .unwrap();
        assert!(
            !entry.title.chars().any(char::is_control),
            "{:?}",
            entry.title
        );
        assert_eq!(
            entry.command,
            Command::OpenHostList("a\u{1b}[31m\nb".into())
        );
    }

    #[test]
    fn shown_texts_are_plain() {
        assert_eq!(plain("a\u{1b}[31mb\nc"), "a[31mb c");
        assert_eq!(plain("  many   spaces\t here "), "many spaces here");
        assert_eq!(plain("evil\u{202e}gpj.exe"), "evilgpj.exe");
        assert_eq!(plain("zero\u{200b}width"), "zerowidth");
        let long = "x".repeat(500);
        assert_eq!(plain(&long).chars().count(), MAX_SHOWN_CHARS + 1);
        assert!(plain(&long).ends_with('…'));
        assert_eq!(plain(""), "");
        // Odd tab titles never reach the list as they are.
        let keymap = Keymap::default();
        let state = Snapshot {
            tabs: vec![TabInfo {
                id: 1,
                title: "x\u{7}\u{202e}y".into(),
                detail: Some("h\u{0}ost".into()),
                active: false,
            }],
            ..snapshot(&keymap)
        };
        let entries = build(&state);
        let tab = entries
            .iter()
            .find(|entry| entry.kind == Kind::Tab)
            .unwrap();
        assert_eq!(tab.title, "xy");
        assert_eq!(tab.hint.as_deref(), Some("host"));
    }

    #[test]
    fn broadcast_is_offered_as_start_or_stop_depending_on_the_tab() {
        use crate::broadcast_menu::Choice;
        let keymap = Keymap::default();
        let offered = |on: bool, grouped: bool| {
            build(&Snapshot {
                broadcast: BroadcastState {
                    on,
                    grouped,
                    result: false,
                    focused_excluded: None,
                },
                ..snapshot(&keymap)
            })
            .into_iter()
            .filter(|entry| entry.kind == Kind::Broadcast)
            .map(|entry| (entry.id, entry.title, entry.command))
            .collect::<Vec<_>>()
        };
        let pick = (
            "broadcast:pick".to_owned(),
            "Broadcast: choose panes…".to_owned(),
            Command::Broadcast(Choice::Pick),
        );
        let click = (
            "broadcast:click".to_owned(),
            "Broadcast: click panes…".to_owned(),
            Command::Broadcast(Choice::Click),
        );
        assert_eq!(
            offered(false, false),
            [
                (
                    "broadcast:tab".to_owned(),
                    "Broadcast to all panes in this tab".to_owned(),
                    Command::Broadcast(Choice::AllInTab)
                ),
                pick.clone(),
                click.clone()
            ]
        );
        let grouped = offered(false, true);
        assert_eq!(grouped.len(), 4);
        assert_eq!(grouped[1].2, Command::Broadcast(Choice::AllInGroup));
        assert_eq!(
            offered(true, true),
            [
                (
                    "broadcast:stop".to_owned(),
                    "Stop broadcast".to_owned(),
                    Command::Broadcast(Choice::Stop)
                ),
                pick,
                click,
                (
                    "broadcast:copy-hosts".to_owned(),
                    "Broadcast: copy host names".to_owned(),
                    Command::Broadcast(Choice::CopyHosts)
                ),
            ]
        );
        assert_eq!(Kind::Broadcast.tag(), Some("Broadcast"));
        // The last comparison's result while the broadcast is on.
        let entries = build(&Snapshot {
            broadcast: BroadcastState {
                on: true,
                grouped: false,
                result: true,
                focused_excluded: None,
            },
            ..snapshot(&keymap)
        });
        let result = entries
            .iter()
            .find(|entry| entry.id == "broadcast:result")
            .expect("the result's entry");
        assert_eq!(result.title, "Broadcast: show last result");
        assert_eq!(result.command, Command::Broadcast(Choice::ShowResult));
        // One entry per saved selection, with its summary.
        let entries = build(&Snapshot {
            saved_selections: vec![SelectionInfo {
                name: "DNS live".into(),
                summary: "2 hosts · 1 pattern".into(),
            }],
            ..snapshot(&keymap)
        });
        let entry = entries
            .iter()
            .find(|entry| entry.id == "broadcast:sel:DNS live")
            .expect("the selection's entry");
        assert_eq!(entry.title, "Broadcast selection: DNS live");
        assert_eq!(entry.hint.as_deref(), Some("2 hosts · 1 pattern"));
        assert_eq!(
            entry.command,
            Command::BroadcastSelection("DNS live".into())
        );
        // One entry per command of the broadcast history: it fills the input line again.
        let entries = build(&Snapshot {
            broadcast_history: vec![HistoryInfo {
                seq: 7,
                command: "systemctl status\nnginx".into(),
                detail: "19:49 · 6 hosts".into(),
            }],
            ..snapshot(&keymap)
        });
        let entry = entries
            .iter()
            .find(|entry| entry.id == "broadcast:history:7")
            .expect("the history's entry");
        assert!(entry.id.starts_with(HISTORY_ID_PREFIX));
        assert_eq!(entry.title, "Broadcast history: systemctl status nginx");
        assert_eq!(entry.hint.as_deref(), Some("19:49 · 6 hosts"));
        assert_eq!(entry.command, Command::Broadcast(Choice::Recall(7)));
    }

    #[test]
    fn recording_is_offered_as_start_or_stop_depending_on_the_pane() {
        let keymap = Keymap::default();
        let find = |recording: Option<bool>| {
            let entries = build(&Snapshot {
                recording,
                ..snapshot(&keymap)
            });
            entries
                .into_iter()
                .filter(|entry| entry.command == Command::ToggleRecording)
                .collect::<Vec<_>>()
        };
        let start = find(Some(false));
        assert_eq!(
            start.len(),
            1,
            "exactly one entry, never a second one for the same thing"
        );
        assert_eq!(
            (start[0].title.as_str(), start[0].alt_title.as_deref()),
            ("Start evidence log", Some("Nachweis-Protokoll starten"))
        );
        let stop = find(Some(true));
        assert_eq!(stop.len(), 1);
        assert_eq!(
            (stop[0].title.as_str(), stop[0].alt_title.as_deref()),
            ("Stop evidence log", Some("Nachweis-Protokoll beenden"))
        );
        assert_eq!(start[0].id, stop[0].id, "one id for the recent list");
        // A pane that cannot be recorded (no process, or the policy is against it) offers nothing.
        assert!(find(None).is_empty());
        // It shows the shortcut; the action itself is not listed a second time.
        let shortcut = keymap.shortcut_label(Action::ToggleEvidenceLog);
        assert!(
            shortcut.contains("Alt") && shortcut.ends_with('L'),
            "{shortcut}"
        );
        assert_eq!(start[0].shortcut.as_deref(), Some(shortcut.as_str()));
        let all = build(&snapshot(&keymap));
        assert!(!all
            .iter()
            .any(|entry| entry.command == Command::Action(Action::ToggleEvidenceLog)));
    }

    fn scoped(name: &str, misses: &[&str], panes: usize) -> SnippetInfo {
        SnippetInfo {
            name: name.into(),
            hint: "hint".into(),
            scope: Some("web-*".into()),
            misses: misses.iter().map(|m| (*m).to_owned()).collect(),
            panes,
            plugin: None,
        }
    }

    fn snippet_rows(snapshot: &Snapshot<'_>) -> Vec<PaletteEntry> {
        build(snapshot)
            .into_iter()
            .filter(|entry| entry.kind == Kind::Snippet)
            .collect()
    }

    #[test]
    fn snippets_for_other_panes_are_hidden_behind_one_row() {
        let keymap = Keymap::default();
        let mut state = Snapshot {
            snippets: vec![
                scoped("Fits", &[], 1),
                scoped("Web only", &["#3"], 1),
                scoped("Also web", &["db-01"], 1),
            ],
            ..snapshot(&keymap)
        };
        let rows = snippet_rows(&state);
        let titles: Vec<&str> = rows.iter().map(|row| row.title.as_str()).collect();
        assert_eq!(titles, ["Fits", "Show hidden snippets (2)"]);
        assert!(!rows[0].dimmed);
        assert_eq!(rows[0].hint.as_deref(), Some("hint"));
        assert_eq!(rows[1].command, Command::ShowHiddenSnippets(true));
        assert_eq!(rows[1].id, "snippets:show-hidden");
        assert_eq!(
            rows[1].hint.as_deref(),
            Some("Snippets for other hosts, dimmed")
        );
        // Shown: dimmed with their scope, and the row to hide them again.
        state.show_hidden_snippets = true;
        let rows = snippet_rows(&state);
        let titles: Vec<&str> = rows.iter().map(|row| row.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Fits",
                "Web only",
                "Also web",
                "Hide snippets for other panes"
            ]
        );
        assert_eq!(
            rows.iter().map(|row| row.dimmed).collect::<Vec<_>>(),
            [false, true, true, false]
        );
        assert_eq!(rows[1].hint.as_deref(), Some("Only for web-*"));
        assert_eq!(rows[1].command, Command::InsertSnippet("Web only".into()));
        assert_eq!(rows[3].command, Command::ShowHiddenSnippets(false));
        // Nothing hidden: no extra row, either way.
        for show in [false, true] {
            let all_fit = Snapshot {
                snippets: vec![scoped("Fits", &[], 1)],
                show_hidden_snippets: show,
                ..snapshot(&keymap)
            };
            assert_eq!(snippet_rows(&all_fit).len(), 1);
        }
    }

    #[test]
    fn with_broadcast_the_hint_names_the_panes_that_do_not_fit() {
        let keymap = Keymap::default();
        let state = Snapshot {
            snippets: vec![
                scoped("Two", &["db-01", "#4"], 3),
                scoped("Many", &["a", "b", "c", "d"], 5),
            ],
            show_hidden_snippets: true,
            ..snapshot(&keymap)
        };
        let rows = snippet_rows(&state);
        assert_eq!(
            rows[0].hint.as_deref(),
            Some("Only for web-* · does not fit db-01, #4")
        );
        assert_eq!(
            rows[1].hint.as_deref(),
            Some("Only for web-* · does not fit a, b, c, …")
        );
        // German.
        crate::i18n::set_language(crate::i18n::Lang::De);
        let german = snippet_rows(&Snapshot {
            show_hidden_snippets: false,
            plugin_commands: Vec::new(),
            copy_markdown: false,
            can_jump_failed: false,
            block_table: false,
            automatic: false,
            block: None,
            pane_zoomed: false,
            ..state.clone()
        });
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert_eq!(german[0].title, "Ausgeblendete Snippets anzeigen (2)");
    }

    #[test]
    fn every_snippet_gets_an_entry_with_its_hint_and_runs_by_name() {
        let keymap = Keymap::default();
        let entries = build(&snapshot(&keymap));
        let found: Vec<_> = entries
            .iter()
            .filter(|entry| entry.kind == Kind::Snippet)
            .collect();
        assert_eq!(found.len(), 2);
        assert_eq!(
            (found[0].title.as_str(), found[0].hint.as_deref()),
            ("Disk usage", Some("df -h"))
        );
        assert_eq!(
            found[0].command,
            Command::InsertSnippet("Disk usage".into())
        );
        assert_eq!(found[1].hint.as_deref(), Some("Copies a file"));
        assert_eq!(found[0].id, "snippet:Disk usage");
        // The kind's tag finds them (in both languages).
        assert!(found[0].secondary_texts().contains(&"Snippet"));
        // Names and hints with control characters are cleaned for the list; the command keeps the real name.
        let odd = Snapshot {
            snippets: vec![SnippetInfo {
                name: "a\u{1b}[31m\nb".into(),
                hint: "x\u{7}\u{202e}y".into(),
                ..Default::default()
            }],
            ..snapshot(&keymap)
        };
        let entry = build(&odd)
            .into_iter()
            .find(|entry| entry.kind == Kind::Snippet)
            .unwrap();
        assert!(
            !entry.title.contains('\u{1b}') && !entry.title.contains('\n'),
            "{:?}",
            entry.title
        );
        assert_eq!(entry.hint.as_deref(), Some("xy"));
        assert_eq!(
            entry.command,
            Command::InsertSnippet("a\u{1b}[31m\nb".into())
        );
        // A name that is nothing but control characters is not offered; none at all: nothing.
        let blank = Snapshot {
            snippets: vec![SnippetInfo {
                name: "\u{1b}".into(),
                hint: String::new(),
                ..Default::default()
            }],
            ..snapshot(&keymap)
        };
        assert!(!build(&blank)
            .iter()
            .any(|entry| entry.kind == Kind::Snippet));
        let none = Snapshot {
            snippets: vec![],
            ..snapshot(&keymap)
        };
        assert!(!build(&none).iter().any(|entry| entry.kind == Kind::Snippet));
        // They come after the profiles and before the tabs.
        let order: Vec<Kind> = entries.iter().map(|entry| entry.kind).collect();
        let first = order
            .iter()
            .position(|kind| *kind == Kind::Snippet)
            .unwrap();
        assert!(order[..first].iter().all(|kind| *kind <= Kind::Profile));
        assert!(order[first + 2..].iter().all(|kind| *kind > Kind::Snippet));
        // "Snippets…" itself is not listed as an action (the snippets are).
        assert!(!entries
            .iter()
            .any(|entry| entry.command == Command::Action(Action::OpenSnippets)));
    }

    #[test]
    fn workspaces_are_switched_left_and_saved_from_the_palette() {
        let keymap = Keymap::default();
        let rows = |snapshot: &Snapshot<'_>| -> Vec<PaletteEntry> {
            build(snapshot)
                .into_iter()
                .filter(|entry| entry.kind == Kind::Workspace)
                .collect()
        };
        let found = rows(&snapshot(&keymap));
        let ids: Vec<&str> = found.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, ["workspace:switch:Lab", "workspace:save"]);
        assert_eq!(found[0].title, "Switch to workspace: Lab");
        assert_eq!(found[0].command, Command::SwitchWorkspace("Lab".into()));
        assert_eq!(found[1].command, Command::SaveAsWorkspace);
        assert!(found[0].secondary_texts().contains(&"Workspace"));
        // The active one is marked and can be left.
        let active = Snapshot {
            workspaces: WorkspacesInfo {
                list: vec![
                    ("Lab".into(), "empty".into()),
                    ("b\u{202e}x".into(), String::new()),
                ],
                active: Some("lab".into()),
            },
            ..snapshot(&keymap)
        };
        let found = rows(&active);
        assert_eq!(found[0].hint.as_deref(), Some("empty · active"));
        assert_eq!(found[1].title, "Switch to workspace: bx");
        assert_eq!(
            found[1].command,
            Command::SwitchWorkspace("b\u{202e}x".into())
        );
        assert_eq!(found[2].title, "Leave workspace “lab”");
        assert_eq!(found[2].command, Command::LeaveWorkspace);
        // The shortcut opens the list of workspaces; it is an action with its chord.
        let entries = build(&snapshot(&keymap));
        let switch = entries
            .iter()
            .find(|entry| entry.command == Command::Action(Action::SwitchWorkspace))
            .expect("offered");
        assert_eq!(switch.shortcut.as_deref(), Some("Ctrl+Shift+Alt+W"));
    }

    #[test]
    fn layouts_are_opened_and_saved_from_the_palette() {
        let keymap = Keymap::default();
        let entries = build(&snapshot(&keymap));
        let found: Vec<_> = entries
            .iter()
            .filter(|entry| entry.kind == Kind::Layout)
            .collect();
        assert_eq!(
            found
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>(),
            ["layout:open:Ops", "layout:save-tab", "layout:save-window"]
        );
        assert_eq!(found[0].title, "Open layout: Ops");
        assert_eq!(found[0].hint.as_deref(), Some("2 tabs, 3 panes"));
        assert_eq!(found[0].command, Command::OpenLayout("Ops".into()));
        assert_eq!(found[1].command, Command::SaveTabAsLayout);
        assert_eq!(found[2].command, Command::SaveWindowAsLayout);
        assert!(found[0].secondary_texts().contains(&"Saved layout"));
        // With several windows, all of them can be saved as one layout.
        let several = build(&Snapshot {
            several_windows: true,
            ..snapshot(&keymap)
        });
        assert!(several.iter().any(|entry| entry.id == "layout:save-windows"
            && entry.command == Command::SaveAllWindowsAsLayout));
        // After the snippets, before the tabs.
        let order: Vec<Kind> = entries.iter().map(|entry| entry.kind).collect();
        let first = order.iter().position(|kind| *kind == Kind::Layout).unwrap();
        assert!(order[..first].iter().all(|kind| *kind <= Kind::Snippet));
        assert!(order[first + 3..].iter().all(|kind| *kind > Kind::Layout));
        // A name of nothing but control characters is not offered; the command keeps the real name.
        let odd = Snapshot {
            layouts: vec![
                LayoutInfo {
                    name: "\u{1b}".into(),
                    hint: String::new(),
                },
                LayoutInfo {
                    name: "a\u{202e}b".into(),
                    hint: "x\u{7}".into(),
                },
            ],
            ..snapshot(&keymap)
        };
        let opened: Vec<_> = build(&odd)
            .into_iter()
            .filter(|entry| matches!(entry.command, Command::OpenLayout(_)))
            .collect();
        assert_eq!(opened.len(), 1);
        assert_eq!(opened[0].title, "Open layout: ab");
        assert_eq!(opened[0].hint.as_deref(), Some("x"));
        assert_eq!(opened[0].command, Command::OpenLayout("a\u{202e}b".into()));
        // Without layouts the two save entries stay.
        let none = Snapshot {
            layouts: vec![],
            ..snapshot(&keymap)
        };
        assert_eq!(
            build(&none)
                .iter()
                .filter(|entry| entry.kind == Kind::Layout)
                .count(),
            2
        );
    }

    #[test]
    fn every_scheme_gets_a_color_scheme_entry_that_names_its_setting() {
        let keymap = Keymap::default();
        let entries = build(&snapshot(&keymap));
        let found: Vec<_> = entries
            .iter()
            .filter(|entry| entry.kind == Kind::Scheme)
            .collect();
        let want = crate::settings_pages::scheme_choices();
        assert_eq!(found.len(), want.len());
        assert_eq!(found[0].title, "Color scheme: Patina Dark");
        assert_eq!(found[0].command, Command::SetScheme("patina-dark".into()));
        assert_eq!(
            found[0].hint.as_deref(),
            Some("in use"),
            "the active scheme is marked"
        );
        assert!(found[1..].iter().all(|entry| entry.hint.is_none()));
        let graphite = found
            .iter()
            .find(|entry| entry.id == "scheme:graphite")
            .unwrap();
        assert_eq!(graphite.title, "Color scheme: Graphite");
        assert_eq!(graphite.command, Command::SetScheme("graphite".into()));
        let system = found
            .iter()
            .find(|entry| entry.command == Command::SetScheme("system".into()))
            .unwrap();
        assert_eq!(system.title, "Color scheme: Follow system");
        // They come after the settings pages and before the host lists.
        let order: Vec<Kind> = entries.iter().map(|entry| entry.kind).collect();
        let first = order.iter().position(|kind| *kind == Kind::Scheme).unwrap();
        assert!(order[..first].iter().all(|kind| *kind <= Kind::Settings));
        assert!(order[first + found.len()..]
            .iter()
            .all(|kind| *kind > Kind::Scheme));
        // The marked one follows the setting in use.
        let other = build(&Snapshot {
            scheme: SchemeSetting::from_scheme(crate::schemes::Scheme::Paper),
            ..snapshot(&keymap)
        });
        let marked: Vec<_> = other
            .iter()
            .filter(|entry| entry.hint.as_deref() == Some("in use"))
            .collect();
        assert_eq!(marked.len(), 1);
        assert_eq!(marked[0].id, "scheme:paper");
    }

    #[test]
    fn scheme_entries_are_found_in_both_languages() {
        let keymap = Keymap::default();
        let en = build(&snapshot(&keymap));
        i18n::set_language(i18n::Lang::De);
        let de = build(&snapshot(&keymap));
        i18n::set_language(i18n::Lang::En);
        let german = de.iter().find(|entry| entry.id == "scheme:system").unwrap();
        assert!(
            german.title.starts_with("Farbschema: "),
            "{:?}",
            german.title
        );
        assert!(german
            .alt_title
            .as_deref()
            .is_some_and(|alt| alt.starts_with("Color scheme: ")));
        let english = en.iter().find(|entry| entry.id == "scheme:system").unwrap();
        assert!(english
            .alt_title
            .as_deref()
            .is_some_and(|alt| alt.starts_with("Farbschema")));
    }

    #[test]
    fn counts_are_capped() {
        let keymap = Keymap::default();
        let state = Snapshot {
            tabs: (0..500)
                .map(|id| TabInfo {
                    id,
                    title: format!("t{id}"),
                    detail: None,
                    active: false,
                })
                .collect(),
            lists: (0..500)
                .map(|n| ListInfo {
                    name: format!("l{n}"),
                    hosts: 1,
                })
                .collect(),
            ..snapshot(&keymap)
        };
        let entries = build(&state);
        assert_eq!(
            entries
                .iter()
                .filter(|entry| entry.kind == Kind::Tab)
                .count(),
            MAX_TABS
        );
        assert_eq!(
            entries
                .iter()
                .filter(|entry| entry.kind == Kind::HostList)
                .count(),
            MAX_LISTS
        );
        let many = Snapshot {
            snippets: (0..500)
                .map(|n| SnippetInfo {
                    name: format!("s{n}"),
                    hint: String::new(),
                    ..Default::default()
                })
                .collect(),
            ..snapshot(&keymap)
        };
        assert_eq!(
            build(&many)
                .iter()
                .filter(|entry| entry.kind == Kind::Snippet)
                .count(),
            MAX_SNIPPETS
        );
    }

    #[test]
    fn ids_are_unique_and_stable() {
        let keymap = Keymap::default();
        let first = build(&snapshot(&keymap));
        let again = build(&snapshot(&keymap));
        assert_eq!(ids(&first), ids(&again));
        let mut seen = std::collections::HashSet::new();
        for entry in &first {
            assert!(seen.insert(entry.id.clone()), "duplicate id {}", entry.id);
        }
    }

    #[test]
    fn german_titles_are_searchable_in_english_and_the_other_way_round() {
        let keymap = Keymap::default();
        let entries = build(&snapshot(&keymap));
        let copy = entries
            .iter()
            .find(|entry| entry.command == Command::Action(Action::Copy))
            .unwrap();
        assert_eq!(copy.title, "Copy");
        assert_eq!(copy.alt_title.as_deref(), Some("Kopieren"));
        let page = entries
            .iter()
            .find(|entry| entry.command == Command::SettingsPage(Category::Appearance))
            .unwrap();
        assert_eq!(
            page.alt_title.as_deref(),
            Some("Einstellungen: Darstellung")
        );
        assert!(page.secondary_texts().contains(&"Settings"));
    }

    #[test]
    fn every_profile_gets_a_new_tab_entry() {
        let keymap = Keymap::default();
        let entries = build(&snapshot(&keymap));
        let profile_entries: Vec<_> = entries
            .iter()
            .filter(|entry| entry.kind == Kind::Profile)
            .collect();
        assert_eq!(
            ids(&entries)
                .iter()
                .filter(|id| id.starts_with("profile:"))
                .count(),
            2
        );
        assert_eq!(profile_entries[0].title, "New tab: Default");
        assert_eq!(
            profile_entries[0].command,
            Command::NewTabWithProfile("Default".into())
        );
        assert_eq!(profile_entries[0].hint.as_deref(), Some("default profile"));
        assert_eq!(profile_entries[1].title, "New tab: Work");
        assert_eq!(profile_entries[1].hint, None);
        // They come between the recording entry and the tabs.
        let order: Vec<Kind> = entries.iter().map(|entry| entry.kind).collect();
        let first = order
            .iter()
            .position(|kind| *kind == Kind::Profile)
            .unwrap();
        assert!(order[..first].iter().all(|kind| *kind <= Kind::Profile));
        assert!(order[first..]
            .iter()
            .skip(2)
            .all(|kind| *kind > Kind::Profile));
        // Names with control characters are cleaned for the title; the command keeps the real name.
        let odd = Snapshot {
            profiles: vec![ProfileInfo {
                name: "a\u{1b}[31m\nb".into(),
                label: "a\u{1b}[31m\nb".into(),
                is_default: false,
            }],
            ..snapshot(&keymap)
        };
        let entry = build(&odd)
            .into_iter()
            .find(|entry| entry.kind == Kind::Profile)
            .unwrap();
        assert!(
            !entry.title.contains('\u{1b}') && !entry.title.contains('\n'),
            "{:?}",
            entry.title
        );
        // No profiles at all (a snapshot without any): nothing is offered.
        let none = Snapshot {
            profiles: vec![],
            ..snapshot(&keymap)
        };
        assert!(build(&none).iter().all(|entry| entry.kind != Kind::Profile));
    }

    #[test]
    fn profile_entries_are_found_in_both_languages() {
        use crate::i18n::{set_language, Lang};
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                set_language(Lang::En);
            }
        }
        let _reset = Reset;
        let keymap = Keymap::default();
        set_language(Lang::De);
        // The built-in profile's label is translated by the app that builds the snapshot.
        let german = Snapshot {
            profiles: vec![ProfileInfo {
                name: "Default".into(),
                label: crate::profiles::builtin_label().into(),
                is_default: true,
            }],
            ..snapshot(&keymap)
        };
        let entry = build(&german)
            .into_iter()
            .find(|entry| entry.id == "profile:Default")
            .unwrap();
        assert_eq!(entry.title, "Neuer Tab: Standard");
        assert_eq!(entry.alt_title.as_deref(), Some("New tab: Default"));
        assert_eq!(entry.hint.as_deref(), Some("Standardprofil"));
    }

    /// A snapshot where everything the context menus can offer is there.
    fn everything_on(keymap: &Keymap) -> Snapshot<'_> {
        Snapshot {
            has_selection: true,
            copy_markdown: true,
            copy_whole_block: true,
            block: Some(true),
            block_table: true,
            recording: Some(false),
            broadcast: BroadcastState {
                on: true,
                focused_excluded: Some(false),
                ..BroadcastState::default()
            },
            tunnels: vec![TunnelInfo {
                name: "db".into(),
                summary: "Local (-L)".into(),
                shown: crate::tunnel_list::Shown::Stopped,
                allowed: true,
            }],
            vpn_profiles: vec!["office".into()],
            plugin_commands: vec![PluginCommandInfo {
                plugin: "demo".into(),
                plugin_title: "Demo".into(),
                id: "go".into(),
                title: "Go".into(),
                powerful: Powerful::No,
                panel: false,
            }],
            shared_connection: Some("root@web01".into()),
            host_docs: true,
            watch: Some(false),
            ..snapshot(keymap)
        }
    }

    #[test]
    fn every_context_menu_entry_stays_reachable_when_hidden() {
        use crate::menu::{Elsewhere, ENTRIES};
        let keymap = Keymap::default();
        let snapshot = everything_on(&keymap);
        assert!(snapshot.comfort.scrollback && snapshot.comfort.viewer.is_some());
        let ids: Vec<String> = build(&snapshot).into_iter().map(|entry| entry.id).collect();
        for entry in ENTRIES.iter().filter(|entry| entry.hideable) {
            match entry.elsewhere {
                Elsewhere::Shortcut(action) => {
                    assert!(Action::ALL.contains(&action), "{}", entry.id);
                    assert!(
                        !keymap.shortcut_label(action).is_empty(),
                        "{} has a shortcut",
                        entry.id
                    );
                }
                // The link itself, with the link keys.
                Elsewhere::Click => {}
                Elsewhere::Palette(id) if id.ends_with(':') => {
                    assert!(
                        ids.iter().any(|found| found.starts_with(id)),
                        "{}: {id} in {ids:?}",
                        entry.id
                    );
                }
                Elsewhere::Palette(id) => {
                    assert!(
                        ids.iter().any(|found| found == id),
                        "{}: {id} in {ids:?}",
                        entry.id
                    );
                }
            }
        }
    }

    #[test]
    fn the_block_and_broadcast_gaps_of_the_menu_are_in_the_palette() {
        use crate::menu::BlockOp;
        let keymap = Keymap::default();
        let find = |snapshot: &Snapshot<'_>, id: &str| {
            build(snapshot).into_iter().find(|entry| entry.id == id)
        };
        // "Copy command and output" only with "Copy without prompts".
        let mut state = snapshot(&keymap);
        state.block = Some(false);
        assert!(find(&state, "block:copy_block").is_none());
        state.copy_whole_block = true;
        let entry = find(&state, "block:copy_block").expect("offered");
        assert_eq!(entry.command, Command::Block(BlockOp::CopyBlock));
        assert_eq!(entry.title, "Command block: copy command and output");
        // The focused pane's broadcast entry flips, and is there only for a member.
        assert!(find(&state, "broadcast:pane").is_none());
        state.broadcast = BroadcastState {
            on: true,
            focused_excluded: Some(false),
            ..BroadcastState::default()
        };
        let exclude = find(&state, "broadcast:pane").expect("a member");
        assert_eq!(exclude.title, "Exclude this pane from broadcast");
        assert_eq!(exclude.command, Command::ToggleBroadcastPane);
        assert_eq!(exclude.kind, Kind::Broadcast);
        state.broadcast.focused_excluded = Some(true);
        let include = find(&state, "broadcast:pane").expect("excluded");
        assert_eq!(include.title, "Include this pane in broadcast");
        for text in [
            "Command block: copy command and output",
            "Exclude this pane from broadcast",
            "Include this pane in broadcast",
        ] {
            assert_ne!(tr_in(i18n::Lang::De, text), text);
        }
    }

    #[test]
    fn tmux_entries_follow_the_focused_pane_and_tab() {
        let keymap = Keymap::default();
        let ids = |snapshot: &Snapshot<'_>| -> Vec<String> {
            build(snapshot)
                .into_iter()
                .filter(|entry| entry.kind == Kind::Tmux)
                .map(|entry| entry.id)
                .collect()
        };
        // Forbidden by the policy (or nothing to offer): no entry.
        assert!(ids(&snapshot(&keymap)).is_empty());
        let mut state = snapshot(&keymap);
        state.tmux = Some(TmuxInfo::default());
        assert!(ids(&state).is_empty());
        state.tmux = Some(TmuxInfo {
            connect: Some("admin@web01".to_owned()),
            ..TmuxInfo::default()
        });
        assert_eq!(ids(&state), ["tmux:connect"]);
        let connect = build(&state)
            .into_iter()
            .find(|entry| entry.command == Command::TmuxConnect)
            .expect("offered");
        assert_eq!(connect.title, "Connect with tmux");
        assert_eq!(connect.hint.as_deref(), Some("admin@web01"));
        assert_eq!(connect.shortcut, None);
        assert_eq!(connect.kind.tag(), None);
        state.tmux = Some(TmuxInfo {
            connect: None,
            reconnect: true,
            attached_tab: false,
        });
        assert_eq!(ids(&state), ["tmux:reconnect"]);
        state.tmux = Some(TmuxInfo {
            connect: None,
            reconnect: false,
            attached_tab: true,
        });
        assert_eq!(ids(&state), ["tmux:new_window", "tmux:detach"]);
        for text in [
            "Connect with tmux",
            "Reconnect tmux",
            "New tmux window",
            "Detach from tmux",
        ] {
            assert_ne!(tr_in(i18n::Lang::De, text), text);
        }
    }
}
