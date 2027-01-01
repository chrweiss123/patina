// SPDX-License-Identifier: GPL-3.0-or-later
//! Context menu (right click) in the terminal pane: entries, state, positioning
//! at the window edge and rendering as an overlay above the main view.
//!
//! The pane menu is built in sections (see [`section`]): at the top Copy, Paste and what fits
//! the selection or the click; the detected host's entries under its name; a row per group
//! (Command block, Pane, Copy as, Search, AI, Tools, Plugins) that opens the group's entries
//! beside the menu; Settings and "Customize menu…" at the end. What is not set up is left out,
//! and so is a group without entries. "Customize menu…" shows the list of all entries with a
//! tick each in the menu's place (`[menu] hidden`). The menu of a block's exit marker is one
//! flat list. [`navigate`] is the whole keyboard operation.

use crate::blocks::BlockId;
use crate::i18n::tr;
use crate::icons::{self, Glyph};
use crate::keymap::{Action, Keymap};
use crate::overlay::{self, CardKind};
use crate::present_view::text;
use crate::session::PaneId;
use crate::theme::{self, dim};
use iced::widget::{button, column, container, mouse_area, opaque, responsive, row};
use iced::{Element, Length, Padding, Point, Size};

/// Width of the menu.
fn menu_width() -> f32 {
    dim::menu_width()
}
/// Height of an entry row.
fn item_height() -> f32 {
    dim::menu_row_height()
}
/// A separator: 1 px line with 4 px above and below.
pub(crate) fn separator_height() -> f32 {
    2.0 * dim::space_xs() + dim::border_width()
}
/// Inner padding of the menu card.
pub(crate) fn menu_padding() -> f32 {
    dim::space_s()
}

/// Messages from the menu to the application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Message {
    /// Click outside the menu.
    Close,
    Choose(Action),
    /// Exclude the pane from broadcast or include it again.
    ToggleBroadcastPane(PaneId),
    /// Start or stop the evidence log of the pane.
    ToggleRecording(PaneId),
    /// Turn the pane's input editor on or off.
    ToggleEditor(PaneId),
    /// Something to do with a command block.
    Block(BlockOp, BlockRef),
    /// "Copy as Markdown": the pane's selection as a Markdown code block.
    CopyMarkdown(PaneId),
    /// "Save scrollback to a file" for the pane.
    SaveScrollback(PaneId),
    /// "Open scrollback in a new pane" for the pane.
    ViewScrollback(PaneId),
    /// "Toggle bookmark" in the pane: on this grid line (`None`: where its shortcut puts it).
    ToggleBookmark(PaneId, Option<i32>),
    /// "SSH tunnels…": the list of the tunnels (over the pane's host, if it has any).
    Tunnels(PaneId),
    /// "VPN for this pane…" (the palette with the profiles) or "Turn off VPN for this pane".
    Vpn(PaneId),
    /// "Disconnect shared connection": the shared ssh connection of the pane ends.
    DisconnectShared(PaneId),
    /// "Plugin commands…": the palette with only the commands of the running plugins.
    PluginCommands,
    /// "Reset terminal": the pane's modes back to the shell's state (see `shell_modes.rs`).
    ResetTerminal(PaneId),
    /// "Watch command…" for the pane, or "Stop watch" while it has a running watch.
    Watch(PaneId),
    /// "Ask AI about the selection": the AI chat with the pane's selection attached.
    AskAi(PaneId),
    /// "Decode selection": the decoder card with the pane's selection (see `decoder_app.rs`).
    Decode(PaneId),
    /// "Find IOCs": the IOC card with the pane's selection, or its scrollback without one (see
    /// `iocs_app.rs`).
    FindIocs(PaneId),
    /// "Preview file": the selection, a file path, in a preview pane (see `modules/preview/app.rs`).
    PreviewFile(PaneId),
    /// "AI level for this pane…": the AI panel with the pane's classification level.
    AiLevel(PaneId),
    /// "AI assistance for this pane": the AI agent's panel for this pane.
    AiAssist(PaneId),
    /// "Share pane…" (or the pane's share, while it is shared) in the remote access panel.
    Share(PaneId),
    /// "Open documentation": the documentation links of the pane's host info.
    Docs(PaneId),
    /// "Open link": the link under the right click (see `linkmenu.rs`), as a Ctrl+click.
    OpenLink(PaneId),
    /// "Copy link": the target of the link under the right click into the clipboard.
    CopyLink(PaneId),
    /// "Copy IOC": the marked IOC under the right click into the clipboard (`ioc_marks.rs`).
    CopyIoc(PaneId),
    /// "Copy IOC defanged": the same, defanged.
    CopyIocDefanged(PaneId),
    /// A plugin's entry (API 4): an index into the entries the app keeps for the open menu
    /// (`App::finish_menu`).
    Plugin(u8),
    /// A menu entry a module brought (`dock.menu`): an index into the entries the app keeps for
    /// the open menu (`App::finish_module_menu`); it runs the entry's command.
    Module(u8),
    /// "Search for the selection": the pane's search bar with its selection as the query.
    SearchSelection(PaneId),
    /// The host section's "Open SSH pane" (the pane's own host: the same connection once more)
    /// or "Connect to host…" (a host in the text: the quick connect with it filled in).
    HostSsh(PaneId),
    /// "Host note…": the host notes in the settings.
    HostNote(PaneId),
    /// Opens a group beside the menu (a click or the pointer on its row); the menu stays open.
    OpenGroup(Group),
    /// "Customize menu…": the list of the entries to hide and show takes the menu's place.
    Customize,
    /// Back from that list to the menu.
    CustomizeBack,
    /// Hides the entry with this [`ENTRIES`] id, or shows it again (in that list).
    ToggleHidden(&'static str),
    /// "Show all again" in that list.
    ShowAll,
}

/// The entries for a pane's scrollback (saving, opening, bookmarks); only while no full-screen
/// program has its screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scrollback {
    pub pane: PaneId,
    /// A viewer for "Open scrollback in a new pane" exists (`$EDITOR` or `less`).
    pub viewer: bool,
    /// The grid line that was clicked: a bookmark goes there (`None`: the keyboard opened the
    /// menu, the bookmark goes where its shortcut puts it).
    pub line: Option<i32>,
}

/// What the menu can do with a command block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockOp {
    CopyCommand,
    CopyOutput,
    SelectOutput,
    /// Command and output without the prompt ("Copy without prompts").
    CopyBlock,
    /// Command and output as a Markdown code block ("Copy as Markdown").
    CopyMarkdown,
    /// Command and output with time, host and exit code, redacted ("Copy block as evidence").
    CopyEvidence,
    /// Command, output, time, host and exit code as an entry of the open case file.
    AddToCase,
    /// The output into a new file in the recording folder.
    SaveOutput,
    /// The command into the shell's command line again (never followed by Enter).
    RunAgain,
    /// A new rule prefilled from the block (Settings → Rules).
    CreateRule,
    /// The output as a table or tree (see `table_app.rs`).
    OpenTable,
    /// The output kept for "Compare outputs" (see `outdiff_app.rs`).
    MarkCompare,
    /// The output side by side with the marked one.
    CompareMarked,
    /// The AI chat with the block attached (see `ai/chat_app.rs`).
    AskAi,
    /// The card that writes documentation from the pane's blocks (see `ai/docs_app.rs`).
    Docs,
    /// The IOC card with the indicators found in the output (see `iocs_app.rs`).
    FindIocs,
}

impl BlockOp {
    /// Its id in [`ENTRIES`] (and in `[menu] hidden`).
    pub fn id(self) -> &'static str {
        match self {
            BlockOp::CopyCommand => "blocks.copy-command",
            BlockOp::CopyOutput => "blocks.copy-output",
            BlockOp::SelectOutput => "blocks.select-output",
            BlockOp::CopyBlock => "blocks.copy-block",
            BlockOp::CopyMarkdown => "blocks.copy-markdown",
            BlockOp::CopyEvidence => "blocks.copy-evidence",
            BlockOp::AddToCase => "blocks.add-to-case",
            BlockOp::SaveOutput => "blocks.save-output",
            BlockOp::RunAgain => "blocks.run-again",
            BlockOp::CreateRule => "blocks.create-rule",
            BlockOp::OpenTable => "blocks.open-table",
            BlockOp::MarkCompare => "blocks.mark-compare",
            BlockOp::CompareMarked => "blocks.compare-marked",
            BlockOp::AskAi => "blocks.ask-ai",
            BlockOp::Docs => "ai.docs",
            BlockOp::FindIocs => "soc.iocs.block",
        }
    }
}

/// The copy entries the extras add (see `extras.rs`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CopyExtras {
    /// "Copy as Markdown" for the selection and the block.
    pub markdown: bool,
    /// "Copy command and output" for the block.
    pub whole_block: bool,
}

/// A finished command block in a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockRef {
    pub pane: PaneId,
    pub block: BlockId,
}

/// A menu entry with a label and the displayed shortcut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub action: Action,
    pub label: &'static str,
    pub shortcut: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Entry(Entry),
    Separator,
}

/// State of the open menu.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct State {
    /// Where it was opened (window coordinates): the mouse, or the text cursor for the keyboard.
    pub position: Point,
    /// "Copy" is only possible with a selection that is not only blank (state when opened).
    pub can_copy: bool,
    /// The clicked pane and whether it is excluded, while its tab broadcasts.
    pub broadcast: Option<(PaneId, bool)>,
    /// The clicked pane, if it can be recorded, and whether it is being recorded.
    pub recording: Option<(PaneId, bool)>,
    /// The clicked pane, if it can have an input editor, and whether it has one.
    pub editor: Option<(PaneId, bool)>,
    /// The finished command block under the pointer.
    pub block: Option<BlockRef>,
    /// Only the block's entries (the menu of its exit marker), not the usual ones.
    pub block_only: bool,
    /// The clicked pane and the copy entries the extras add.
    pub copy_extras: Option<(PaneId, CopyExtras)>,
    /// The block's command can go into the shell's command line now ("Run again").
    pub rerun: bool,
    /// The block has output in the grid: its output entries are offered.
    pub block_output: bool,
    /// The block's output reads as a table or tree ("Open as table").
    pub block_table: bool,
    /// Another output is marked for comparison ("Compare with marked output").
    pub block_compare: bool,
    /// The scrollback entries of the clicked pane (see [`Scrollback`]); left out over a block.
    pub scrollback: Option<Scrollback>,
    /// The clicked pane, while SSH tunnels are set up and allowed ("SSH tunnels…").
    pub tunnels: Option<PaneId>,
    /// The clicked pane, if it was started with a shared ssh connection ("Disconnect shared
    /// connection").
    pub shared: Option<PaneId>,
    /// The clicked pane, for "Reset terminal".
    pub reset: Option<PaneId>,
    /// The clicked pane, when its selection reads as the path of a file ("Preview file").
    pub preview: Option<PaneId>,
    /// The clicked pane and whether it has a running watch ("Watch command…" / "Stop watch").
    pub watch: Option<(PaneId, bool)>,
    /// The clicked pane and whether it has a VPN ("Turn off VPN for this pane"); without one
    /// only while VPN profiles exist and are allowed ("VPN for this pane…").
    pub vpn: Option<(PaneId, bool)>,
    /// The clicked pane and whether it is shared, while sharing is allowed ("Share pane…").
    pub share: Option<(PaneId, bool)>,
    /// The clicked pane, when its host info has documentation links ("Open documentation").
    pub docs: Option<PaneId>,
    /// The clicked pane, when the right click was on a link ("Open link", "Copy link"; the
    /// link itself waits in the app, see `linkmenu.rs`).
    pub link: Option<PaneId>,
    /// The clicked pane, when the right click was on a marked IOC ("Copy IOC", "Copy IOC
    /// defanged"; the value waits in the app, see `ioc_marks.rs`).
    pub ioc_mark: Option<PaneId>,
    /// What is set up, for the entries left out without it.
    pub setup: Setup,
    /// The entries the user hid (Settings → Extras → Context menu).
    pub hidden: Hidden,
    /// How many entries of plugins the menu has (API 4; their labels come from the app).
    pub plugin_entries: u8,
    /// How many entries modules brought (their labels come from the app).
    pub module_entries: u8,
    /// The pane and whether the host of its host section is the pane's own connection (`true`)
    /// or a host name in its text (`false`); the name itself waits in the app (`menu_app.rs`).
    pub host: Option<(PaneId, bool)>,
    /// The plugins' entries (bits by their index) whose `applies` reads the pane's host: they
    /// stand in the host section while there is one.
    pub plugin_host: u16,
    /// The entries left out because their module is off (they are in `hidden` too; the list
    /// "Customize menu…" does not offer them).
    pub off: Hidden,
    /// The group that is open beside the menu.
    pub open: Option<Group>,
    /// The row of the open group the keyboard is on; `Some`: the arrow keys move in the group.
    pub sub_highlight: Option<usize>,
    /// "Customize menu…" is open: the list of the entries is shown instead of the menu.
    pub customize: bool,
    /// The row of that list the keyboard is on.
    pub custom_highlight: Option<usize>,
}

impl State {
    /// A menu at `position` with nothing but the regular entries (all flags off, nothing
    /// hidden). Callers fill in the rest with struct update syntax: `State { …, ..State::at(p) }`.
    pub fn at(position: Point) -> State {
        State {
            position,
            can_copy: false,
            broadcast: None,
            recording: None,
            editor: None,
            block: None,
            block_only: false,
            copy_extras: None,
            rerun: false,
            block_output: false,
            block_table: false,
            block_compare: false,
            scrollback: None,
            tunnels: None,
            shared: None,
            reset: None,
            preview: None,
            watch: None,
            vpn: None,
            share: None,
            docs: None,
            link: None,
            ioc_mark: None,
            setup: Setup::default(),
            hidden: Hidden::NONE,
            plugin_entries: 0,
            module_entries: 0,
            host: None,
            plugin_host: 0,
            off: Hidden::NONE,
            open: None,
            sub_highlight: None,
            customize: false,
            custom_highlight: None,
        }
    }
}

/// A group of the menu: one row that opens its entries beside the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    /// The entries of the command block under the pointer (the copies are in "Copy as", the AI's
    /// in "AI").
    Block,
    Pane,
    CopyAs,
    Search,
    Ai,
    /// The host list, snippets and what the built-in modules bring.
    Tools,
    /// What the plugins bring ("Plugin commands…" and their entries).
    Plugins,
}

impl Group {
    /// The groups in menu order.
    pub const ALL: [Group; 7] = [
        Group::Block,
        Group::Pane,
        Group::CopyAs,
        Group::Search,
        Group::Ai,
        Group::Tools,
        Group::Plugins,
    ];

    /// The English label (a `tr()` key).
    pub fn label(self) -> &'static str {
        match self {
            Group::Block => "Command block",
            Group::Pane => "Pane",
            Group::CopyAs => "Copy as",
            Group::Search => "Search",
            Group::Ai => "AI",
            Group::Tools => "Tools",
            Group::Plugins => "Plugins",
        }
    }

    fn glyph(self) -> Glyph {
        match self {
            Group::Block => Glyph::Prompt,
            Group::Pane => Glyph::SplitBeside,
            Group::CopyAs => Glyph::Copy,
            Group::Search => Glyph::Search,
            Group::Ai => Glyph::Sparkle,
            Group::Tools => Glyph::List,
            Group::Plugins => Glyph::Bolt,
        }
    }
}

/// Where an entry stands in the pane menu (the menu of a block's exit marker is one flat list).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    /// At the top, always shown: copy, paste and what fits the selection or the click.
    Top,
    /// Under the name of the detected host; without one its entries go to the pane group.
    Host,
    Group(Group),
    /// At the end, before "Customize menu…".
    Bottom,
}

impl Section {
    /// The sections in menu order (and in the order of the list "Customize menu…").
    pub const ORDER: [Section; 10] = [
        Section::Top,
        Section::Host,
        Section::Group(Group::Block),
        Section::Group(Group::Pane),
        Section::Group(Group::CopyAs),
        Section::Group(Group::Search),
        Section::Group(Group::Ai),
        Section::Group(Group::Tools),
        Section::Group(Group::Plugins),
        Section::Bottom,
    ];

    /// The heading in the list "Customize menu…" (a `tr()` key).
    pub fn title(self) -> &'static str {
        match self {
            Section::Top => "At the top",
            Section::Host => "Host",
            Section::Group(group) => group.label(),
            Section::Bottom => "Settings",
        }
    }
}

/// The section of the entry `id` of [`ENTRIES`].
pub fn section(id: &str) -> Section {
    match id {
        "edit.copy"
        | "edit.paste"
        | "links.open"
        | "links.copy"
        | "soc.iocs.copy"
        | "soc.iocs.copy-defanged"
        | "search.selection"
        | "preview.selection"
        | "soc.decode"
        | "ai.ask" => Section::Top,
        "hosts.connect"
        | "hosts.note"
        | "hosts.docs.open"
        | "tunnels.list"
        | "ssh.shared.disconnect" => Section::Host,
        "edit.copy.markdown"
        | "blocks.copy-command"
        | "blocks.copy-output"
        | "blocks.copy-block"
        | "blocks.copy-markdown"
        | "blocks.copy-evidence" => Section::Group(Group::CopyAs),
        "search.pane" | "search.all" | "soc.iocs.find" | "soc.iocs.block" => {
            Section::Group(Group::Search)
        }
        "ai.agent" | "ai.level" | "blocks.ask-ai" | "ai.docs" => Section::Group(Group::Ai),
        "hosts.open" | "snippets.open" => Section::Group(Group::Tools),
        "plugins.commands" => Section::Group(Group::Plugins),
        "settings.open" => Section::Bottom,
        id if id.starts_with("blocks.") => Section::Group(Group::Block),
        _ => Section::Group(Group::Pane),
    }
}

/// What is set up, for the entries left out without it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Setup {
    /// No own snippet and none from a plugin: "Snippets…" is left out.
    pub no_snippets: bool,
    /// No rule: "Create rule from this block" is left out.
    pub no_rules: bool,
    /// A running plugin offers palette commands: "Plugin commands…" is offered.
    pub plugin_commands: bool,
    /// The AI assistant is ready (on, allowed, a provider approved): "Ask AI …" is offered.
    pub ai: bool,
    /// Classification levels are on: "AI level for this pane…" is offered.
    pub ai_levels: bool,
}

/// Which menu an entry belongs to (the settings list groups by it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The context menu of a pane.
    Pane,
    /// The entries of a command block (in the pane menu over a block, and in the menu of its
    /// exit marker).
    Block,
}

/// How a hidden entry is still reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Elsewhere {
    /// Its keymap action: the shortcut (and the palette, where the palette offers it).
    Shortcut(Action),
    /// A click with the link keys on the thing itself (Ctrl+click on a link).
    Click,
    /// A palette entry with this id, or every id starting with it when it ends in ':'.
    Palette(&'static str),
}

/// One entry of the context menus, for hiding it and for the list in the settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryDef {
    /// The id of the command (`pane.split.down`, `blocks.copy-output`), stored in `[menu] hidden`.
    pub id: &'static str,
    /// The English label in the settings list (a `tr()` key); a neutral one for an entry whose
    /// label flips.
    pub label: &'static str,
    pub place: Place,
    pub elsewhere: Elsewhere,
    /// When it is left out automatically (an English `tr()` key, shown under the tick), if ever.
    pub only: Option<&'static str>,
    /// False only for "Settings": the menu always leads back to the settings.
    pub hideable: bool,
}

/// A line of [`ENTRIES`].
const fn def(
    id: &'static str,
    label: &'static str,
    place: Place,
    elsewhere: Elsewhere,
    only: Option<&'static str>,
) -> EntryDef {
    EntryDef {
        id,
        label,
        place,
        elsewhere,
        only,
        hideable: true,
    }
}

/// Every entry of the pane menu and the command block menu, in menu order.
///
/// A new entry plugs in with:
/// 1. one line here (id, English label, place, the other way to it, when it is left out);
/// 2. one arm in [`extra_id`] (or in [`BlockOp::id`] for a new `BlockOp`);
/// 3. its own [`Message`] variant and its condition in [`extras`], and if needed one `State`
///    field (default off) filled in by one line in `App::finish_menu` (menu_app.rs);
/// 4. its place in [`section`] (without one it goes to the pane group);
/// 5. the German label in its catalog.
///
/// Hiding, the settings list, the keyboard highlight, the separators and the test that every
/// hidden entry stays reachable then cover it with no further change.
pub const ENTRIES: &[EntryDef] = &[
    def(
        "edit.copy",
        "Copy",
        Place::Pane,
        Elsewhere::Shortcut(Action::Copy),
        None,
    ),
    def(
        "edit.paste",
        "Paste",
        Place::Pane,
        Elsewhere::Shortcut(Action::Paste),
        None,
    ),
    def(
        "edit.select-all",
        "Select all",
        Place::Pane,
        Elsewhere::Shortcut(Action::SelectAll),
        None,
    ),
    def(
        "search.pane",
        "Search",
        Place::Pane,
        Elsewhere::Shortcut(Action::Search),
        None,
    ),
    def(
        "search.all",
        "Search in all panes",
        Place::Pane,
        Elsewhere::Shortcut(Action::SearchAllPanes),
        None,
    ),
    def(
        "pane.split.down",
        "Split below",
        Place::Pane,
        Elsewhere::Shortcut(Action::SplitBelow),
        None,
    ),
    def(
        "pane.split.right",
        "Split beside",
        Place::Pane,
        Elsewhere::Shortcut(Action::SplitBeside),
        None,
    ),
    def(
        "pane.rename",
        "Rename pane",
        Place::Pane,
        Elsewhere::Shortcut(Action::RenamePane),
        None,
    ),
    def(
        "pane.close",
        "Close pane",
        Place::Pane,
        Elsewhere::Shortcut(Action::ClosePane),
        None,
    ),
    def(
        "hosts.open",
        "Open host list…",
        Place::Pane,
        Elsewhere::Shortcut(Action::OpenHostList),
        None,
    ),
    def(
        "snippets.open",
        "Snippets…",
        Place::Pane,
        Elsewhere::Shortcut(Action::OpenSnippets),
        Some("Only with snippets"),
    ),
    EntryDef {
        id: "settings.open",
        label: "Settings",
        place: Place::Pane,
        elsewhere: Elsewhere::Shortcut(Action::OpenSettings),
        only: None,
        hideable: false,
    },
    def(
        "edit.copy.markdown",
        "Copy selection as Markdown",
        Place::Pane,
        Elsewhere::Palette("cmd:edit.copy.markdown"),
        Some("Only when “Copy as Markdown” is on (Extras)"),
    ),
    def(
        "broadcast.pane.toggle",
        "Exclude from or include in broadcast",
        Place::Pane,
        Elsewhere::Palette("cmd:broadcast.pane.toggle"),
        Some("Only during a broadcast"),
    ),
    def(
        "editor.toggle",
        "Turn the input editor on or off",
        Place::Pane,
        Elsewhere::Shortcut(Action::ToggleEditor),
        Some("Not in SSH tunnel consoles"),
    ),
    def(
        "case.evidence.toggle",
        "Start or stop the evidence log",
        Place::Pane,
        Elsewhere::Palette("cmd:case.evidence.toggle"),
        Some("Only while a program runs and evidence logs are allowed"),
    ),
    def(
        "scrollback.save",
        "Save scrollback to a file",
        Place::Pane,
        Elsewhere::Palette("cmd:scrollback.save"),
        None,
    ),
    def(
        "scrollback.view",
        "Open scrollback in a new pane",
        Place::Pane,
        Elsewhere::Palette("cmd:scrollback.view"),
        None,
    ),
    def(
        "terminal.reset",
        "Reset terminal",
        Place::Pane,
        Elsewhere::Palette("cmd:terminal.reset"),
        None,
    ),
    def(
        "bookmark.toggle",
        "Toggle bookmark",
        Place::Pane,
        Elsewhere::Shortcut(Action::ToggleBookmark),
        None,
    ),
    def(
        "tunnels.list",
        "SSH tunnels…",
        Place::Pane,
        Elsewhere::Palette("cmd:tunnels.list"),
        Some("Only with SSH tunnels set up"),
    ),
    def(
        "ssh.shared.disconnect",
        "Disconnect shared connection",
        Place::Pane,
        Elsewhere::Palette("cmd:ssh.shared.disconnect"),
        Some("Only for panes with a shared ssh connection"),
    ),
    def(
        "plugins.commands",
        "Plugin commands…",
        Place::Pane,
        Elsewhere::Palette("plugin:"),
        Some("Only while a plugin offers commands"),
    ),
    def(
        "watch.open",
        "Watch command or stop the watch",
        Place::Pane,
        Elsewhere::Palette("cmd:watch."),
        Some("Only while a program runs"),
    ),
    def(
        "ai.ask",
        "Ask AI about the selection",
        Place::Pane,
        Elsewhere::Palette("cmd:ai.toggle"),
        Some("Only with a selection and the AI assistant set up"),
    ),
    def(
        "soc.decode",
        "Decode selection",
        Place::Pane,
        Elsewhere::Palette("cmd:soc.decode"),
        Some("Only with a selection"),
    ),
    def(
        "search.selection",
        "Search for the selection",
        Place::Pane,
        Elsewhere::Shortcut(Action::Search),
        Some("Only with a selection"),
    ),
    def(
        "preview.selection",
        "Preview file",
        Place::Pane,
        Elsewhere::Palette("cmd:preview.selection"),
        Some("Only with a selection that reads as the path of a file"),
    ),
    def(
        "soc.iocs.find",
        "Find IOCs",
        Place::Pane,
        Elsewhere::Palette("cmd:soc.iocs.find"),
        None,
    ),
    def(
        "ai.agent",
        "AI assistance for this pane",
        Place::Pane,
        Elsewhere::Palette("cmd:ai.agent"),
        Some("Only with the AI assistant set up"),
    ),
    def(
        "ai.level",
        "AI level for this pane…",
        Place::Pane,
        Elsewhere::Palette("cmd:ai.toggle"),
        Some("Only with AI classification levels on"),
    ),
    def(
        "tunnels.vpn",
        "VPN for this pane or turn it off",
        Place::Pane,
        Elsewhere::Palette("vpn:"),
        Some("Only with VPN profiles, in a local shell"),
    ),
    def(
        "relay.share.pane",
        "Share pane",
        Place::Pane,
        Elsewhere::Palette("cmd:relay.share.pane"),
        Some("Only while the system policy allows sharing"),
    ),
    def(
        "hosts.docs.open",
        "Open documentation",
        Place::Pane,
        Elsewhere::Palette("cmd:hosts.docs.open"),
        Some("Only when the host info of the pane has links"),
    ),
    def(
        "hosts.connect",
        "Open SSH pane",
        Place::Pane,
        Elsewhere::Shortcut(Action::ConnectToHost),
        Some("Only for a detected host"),
    ),
    def(
        "hosts.note",
        "Host note…",
        Place::Pane,
        Elsewhere::Shortcut(Action::OpenSettings),
        Some("Only for a detected host"),
    ),
    def(
        "links.open",
        "Open link",
        Place::Pane,
        Elsewhere::Click,
        Some("Only on a link"),
    ),
    def(
        "links.copy",
        "Copy link",
        Place::Pane,
        Elsewhere::Click,
        Some("Only on a link"),
    ),
    def(
        "soc.iocs.copy",
        "Copy IOC",
        Place::Pane,
        Elsewhere::Click,
        Some("Only on a marked IOC"),
    ),
    def(
        "soc.iocs.copy-defanged",
        "Copy IOC defanged",
        Place::Pane,
        Elsewhere::Click,
        Some("Only on a marked IOC"),
    ),
    def(
        "blocks.copy-command",
        "Copy command",
        Place::Block,
        Elsewhere::Palette("cmd:blocks.copy-command"),
        None,
    ),
    def(
        "blocks.copy-output",
        "Copy output",
        Place::Block,
        Elsewhere::Palette("cmd:blocks.copy-output"),
        None,
    ),
    def(
        "blocks.copy-block",
        "Copy command and output",
        Place::Block,
        Elsewhere::Palette("cmd:blocks.copy-block"),
        Some("Only when “Copy without prompts” is on (Extras)"),
    ),
    def(
        "blocks.copy-markdown",
        "Copy as Markdown",
        Place::Block,
        Elsewhere::Palette("cmd:blocks.copy-markdown"),
        None,
    ),
    def(
        "blocks.copy-evidence",
        "Copy block as evidence",
        Place::Block,
        Elsewhere::Palette("cmd:blocks.copy-evidence"),
        None,
    ),
    def(
        "blocks.add-to-case",
        "Add to case",
        Place::Block,
        Elsewhere::Palette("cmd:blocks.add-to-case"),
        None,
    ),
    def(
        "blocks.select-output",
        "Select output",
        Place::Block,
        Elsewhere::Palette("cmd:blocks.select-output"),
        None,
    ),
    def(
        "blocks.save-output",
        "Save output to a file",
        Place::Block,
        Elsewhere::Palette("cmd:blocks.save-output"),
        None,
    ),
    def(
        "blocks.open-table",
        "Open as table",
        Place::Block,
        Elsewhere::Palette("cmd:blocks.open-table"),
        Some("Only when the output is CSV or JSON"),
    ),
    def(
        "soc.iocs.block",
        "Find IOCs in output",
        Place::Block,
        Elsewhere::Palette("cmd:soc.iocs.block"),
        None,
    ),
    def(
        "blocks.mark-compare",
        "Mark for comparison",
        Place::Block,
        Elsewhere::Palette("cmd:blocks.mark-compare"),
        None,
    ),
    def(
        "blocks.compare-marked",
        "Compare with marked output",
        Place::Block,
        Elsewhere::Palette("cmd:blocks.compare-marked"),
        Some("Only when another output is marked"),
    ),
    def(
        "blocks.run-again",
        "Run again",
        Place::Block,
        Elsewhere::Palette("cmd:blocks.run-again"),
        None,
    ),
    def(
        "blocks.create-rule",
        "Create rule from this block",
        Place::Block,
        Elsewhere::Palette("cmd:blocks.create-rule"),
        Some("Only with rules"),
    ),
    def(
        "blocks.ask-ai",
        "Ask AI about this block",
        Place::Block,
        Elsewhere::Palette("cmd:blocks.ask-ai"),
        Some("Only with the AI assistant set up"),
    ),
    def(
        "ai.docs",
        "Create documentation from blocks…",
        Place::Block,
        Elsewhere::Palette("cmd:ai.docs"),
        Some("Only with the AI assistant set up"),
    ),
];

/// The most entries [`Hidden`] can hold (one bit each).
pub const MAX_ENTRIES: usize = 64;

/// Whether `id` names an entry the settings list can hide (not "Settings", not an id of
/// another version).
pub fn is_hideable(id: &str) -> bool {
    ENTRIES.iter().any(|entry| entry.hideable && entry.id == id)
}

/// The entries the user hid, as bits over [`ENTRIES`] (Copy, so `State` stays Copy).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hidden(u64);

impl Hidden {
    pub const NONE: Hidden = Hidden(0);

    /// Known hideable ids set their bit; unknown ids and "settings.open" are ignored.
    pub fn from_ids<'a>(ids: impl IntoIterator<Item = &'a str>) -> Hidden {
        let mut bits = 0u64;
        for id in ids {
            if let Some(index) = ENTRIES
                .iter()
                .take(MAX_ENTRIES)
                .position(|entry| entry.hideable && entry.id == id)
            {
                bits |= 1u64 << index;
            }
        }
        Hidden(bits)
    }

    /// The entries hidden in `self` or in `other`.
    pub fn union(self, other: Hidden) -> Hidden {
        Hidden(self.0 | other.0)
    }

    /// Whether the entry `id` is hidden.
    pub fn hides(self, id: &str) -> bool {
        ENTRIES
            .iter()
            .take(MAX_ENTRIES)
            .position(|entry| entry.id == id)
            .is_some_and(|index| self.0 & (1u64 << index) != 0)
    }
}

/// The [`ENTRIES`] id of an extra's message (`None`: Close and Choose; a chosen action's id
/// is the action's).
pub fn extra_id(message: &Message) -> Option<&'static str> {
    match message {
        Message::Close | Message::Choose(_) => None,
        Message::ToggleBroadcastPane(_) => Some("broadcast.pane.toggle"),
        Message::ToggleRecording(_) => Some("case.evidence.toggle"),
        Message::ToggleEditor(_) => Some("editor.toggle"),
        Message::Block(op, _) => Some(op.id()),
        Message::CopyMarkdown(_) => Some("edit.copy.markdown"),
        Message::SaveScrollback(_) => Some("scrollback.save"),
        Message::ViewScrollback(_) => Some("scrollback.view"),
        Message::ToggleBookmark(..) => Some("bookmark.toggle"),
        Message::Tunnels(_) => Some("tunnels.list"),
        Message::DisconnectShared(_) => Some("ssh.shared.disconnect"),
        Message::PluginCommands => Some("plugins.commands"),
        Message::ResetTerminal(_) => Some("terminal.reset"),
        Message::Watch(_) => Some("watch.open"),
        Message::AskAi(_) => Some("ai.ask"),
        Message::Decode(_) => Some("soc.decode"),
        Message::FindIocs(_) => Some("soc.iocs.find"),
        Message::PreviewFile(_) => Some("preview.selection"),
        Message::AiLevel(_) => Some("ai.level"),
        Message::AiAssist(_) => Some("ai.agent"),
        Message::Vpn(_) => Some("tunnels.vpn"),
        Message::Share(_) => Some("relay.share.pane"),
        Message::Docs(_) => Some("hosts.docs.open"),
        Message::OpenLink(_) => Some("links.open"),
        Message::CopyLink(_) => Some("links.copy"),
        Message::CopyIoc(_) => Some("soc.iocs.copy"),
        Message::CopyIocDefanged(_) => Some("soc.iocs.copy-defanged"),
        Message::SearchSelection(_) => Some("search.selection"),
        Message::HostSsh(_) => Some("hosts.connect"),
        Message::HostNote(_) => Some("hosts.note"),
        Message::Plugin(_)
        | Message::Module(_)
        | Message::OpenGroup(_)
        | Message::Customize
        | Message::CustomizeBack
        | Message::ToggleHidden(_)
        | Message::ShowAll => None,
    }
}

/// Removes leading, trailing and doubled `separator`s.
fn tidy<T: PartialEq>(items: Vec<T>, separator: &T) -> Vec<T> {
    let mut out: Vec<T> = Vec::with_capacity(items.len());
    for item in items {
        if item == *separator && out.last().is_none_or(|last| last == separator) {
            continue;
        }
        out.push(item);
    }
    if out.last() == Some(separator) {
        out.pop();
    }
    out
}

/// An entry that is not an app action (no shortcut), shown after the regular items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extra {
    pub label: &'static str,
    pub glyph: Glyph,
    pub message: Message,
}

/// The extra entries for the menu's state: the command block's ones, and "Exclude
/// from broadcast" or "Include in broadcast" while the pane's tab broadcasts.
pub fn extras(state: &State) -> Vec<Extra> {
    let mut extras = Vec::new();
    let copy = state.copy_extras.map(|(_, copy)| copy).unwrap_or_default();
    // The link under the pointer comes first: it is what was clicked.
    if let (Some(pane), false) = (state.link, state.block_only) {
        extras.push(Extra {
            label: "Open link",
            glyph: Glyph::ArrowUp,
            message: Message::OpenLink(pane),
        });
        extras.push(Extra {
            label: "Copy link",
            glyph: Glyph::Copy,
            message: Message::CopyLink(pane),
        });
    }
    // Then the marked IOC under the pointer ("Find IOCs" stays among the regular entries).
    if let (Some(pane), false) = (state.ioc_mark, state.block_only) {
        extras.push(Extra {
            label: "Copy IOC",
            glyph: Glyph::Copy,
            message: Message::CopyIoc(pane),
        });
        extras.push(Extra {
            label: "Copy IOC defanged",
            glyph: Glyph::Copy,
            message: Message::CopyIocDefanged(pane),
        });
    }
    // The selection as the query of the pane's search bar (over a block too).
    if let (Some(pane), true, false) = (state.reset, state.can_copy, state.block_only) {
        extras.push(Extra {
            label: "Search for the selection",
            glyph: Glyph::Search,
            message: Message::SearchSelection(pane),
        });
    }
    if let Some(block) = state.block {
        for (label, glyph, op, shown) in [
            ("Copy command", Glyph::Copy, BlockOp::CopyCommand, true),
            (
                "Copy output",
                Glyph::Copy,
                BlockOp::CopyOutput,
                state.block_output,
            ),
            (
                "Copy command and output",
                Glyph::Copy,
                BlockOp::CopyBlock,
                copy.whole_block,
            ),
            ("Copy as Markdown", Glyph::Copy, BlockOp::CopyMarkdown, true),
            (
                "Copy block as evidence",
                Glyph::Copy,
                BlockOp::CopyEvidence,
                true,
            ),
            ("Add to case", Glyph::List, BlockOp::AddToCase, true),
            (
                "Select output",
                Glyph::SelectAll,
                BlockOp::SelectOutput,
                state.block_output,
            ),
            (
                "Save output to a file",
                Glyph::Disk,
                BlockOp::SaveOutput,
                state.block_output,
            ),
            (
                "Open as table",
                Glyph::List,
                BlockOp::OpenTable,
                state.block_table,
            ),
            (
                "Find IOCs in output",
                Glyph::Search,
                BlockOp::FindIocs,
                state.block_output,
            ),
            (
                "Mark for comparison",
                Glyph::Copy,
                BlockOp::MarkCompare,
                state.block_output,
            ),
            (
                "Compare with marked output",
                Glyph::List,
                BlockOp::CompareMarked,
                state.block_output && state.block_compare,
            ),
            ("Run again", Glyph::Prompt, BlockOp::RunAgain, state.rerun),
            (
                "Create rule from this block",
                Glyph::Rule,
                BlockOp::CreateRule,
                !state.setup.no_rules,
            ),
            (
                "Ask AI about this block",
                Glyph::Sparkle,
                BlockOp::AskAi,
                state.setup.ai,
            ),
            (
                "Create documentation from blocks…",
                Glyph::Sparkle,
                BlockOp::Docs,
                state.setup.ai,
            ),
        ] {
            if shown {
                extras.push(Extra {
                    label,
                    glyph,
                    message: Message::Block(op, block),
                });
            }
        }
    }
    // The selection as Markdown (the block's own entry, always there, says "Copy as Markdown"
    // too, so only one of them is offered: the block's wins under the pointer).
    if let Some((pane, copy)) = state.copy_extras {
        if copy.markdown && state.can_copy && !state.block_only && state.block.is_none() {
            extras.push(Extra {
                label: "Copy as Markdown",
                glyph: Glyph::Copy,
                message: Message::CopyMarkdown(pane),
            });
        }
    }
    // The selection to the AI chat (over a block the block's own entry is offered).
    if let Some(pane) = state.reset {
        if state.setup.ai && state.can_copy && !state.block_only && state.block.is_none() {
            extras.push(Extra {
                label: "Ask AI about the selection",
                glyph: Glyph::Sparkle,
                message: Message::AskAi(pane),
            });
        }
    }
    // The selection to the decoder card (over a block too: a token in an output is selected
    // there).
    if let (Some(pane), true, false) = (state.reset, state.can_copy, state.block_only) {
        extras.push(Extra {
            label: "Decode selection",
            glyph: Glyph::Search,
            message: Message::Decode(pane),
        });
    }
    // The selection as the path of a file, shown in a preview pane.
    if let Some(pane) = state.preview.filter(|_| !state.block_only) {
        extras.push(Extra {
            label: "Preview file",
            glyph: Glyph::Search,
            message: Message::PreviewFile(pane),
        });
    }
    // The indicators of compromise in the selection or the scrollback (over a block the
    // block's own entry searches its output).
    if let (Some(pane), false, None) = (state.reset, state.block_only, state.block) {
        extras.push(Extra {
            label: "Find IOCs",
            glyph: Glyph::Search,
            message: Message::FindIocs(pane),
        });
    }
    // The AI agent for this pane.
    if let (Some(pane), true, false) = (state.reset, state.setup.ai, state.block_only) {
        extras.push(Extra {
            label: "AI assistance for this pane",
            glyph: Glyph::Sparkle,
            message: Message::AiAssist(pane),
        });
    }
    // The pane's classification level for the AI assistant.
    if let (Some(pane), true, false) = (state.reset, state.setup.ai_levels, state.block_only) {
        extras.push(Extra {
            label: "AI level for this pane…",
            glyph: Glyph::Shield,
            message: Message::AiLevel(pane),
        });
    }
    if let (Some((pane, excluded)), false) = (state.broadcast, state.block_only) {
        extras.push(Extra {
            label: if excluded {
                "Include in broadcast"
            } else {
                "Exclude from broadcast"
            },
            glyph: Glyph::Broadcast,
            message: Message::ToggleBroadcastPane(pane),
        });
    }
    if let (Some((pane, on)), false) = (state.editor, state.block_only) {
        extras.push(Extra {
            label: if on {
                "Turn off the input editor"
            } else {
                "Turn on the input editor"
            },
            glyph: Glyph::Prompt,
            message: Message::ToggleEditor(pane),
        });
    }
    if let (Some((pane, active)), false) = (state.recording, state.block_only) {
        extras.push(Extra {
            label: if active {
                "Stop evidence log"
            } else {
                "Start evidence log"
            },
            glyph: Glyph::List,
            message: Message::ToggleRecording(pane),
        });
    }
    // Over a command block its entries take their place (the menu stays short enough).
    if let (Some(scrollback), None) = (state.scrollback, state.block) {
        let pane = scrollback.pane;
        extras.push(Extra {
            label: "Save scrollback to a file",
            glyph: Glyph::Disk,
            message: Message::SaveScrollback(pane),
        });
        if scrollback.viewer {
            extras.push(Extra {
                label: "Open scrollback in a new pane",
                glyph: Glyph::List,
                message: Message::ViewScrollback(pane),
            });
        }
        extras.push(Extra {
            label: "Toggle bookmark",
            glyph: Glyph::Pin,
            message: Message::ToggleBookmark(pane, scrollback.line),
        });
    }
    // The detected host: its own pane again, or the quick connect with a host of the text.
    if let (Some((pane, own)), false) = (state.host, state.block_only) {
        extras.push(Extra {
            label: if own {
                "Open SSH pane"
            } else {
                "Connect to host…"
            },
            glyph: Glyph::Server,
            message: Message::HostSsh(pane),
        });
        extras.push(Extra {
            label: "Host note…",
            glyph: Glyph::Pencil,
            message: Message::HostNote(pane),
        });
    }
    if let (Some(pane), false) = (state.tunnels, state.block_only) {
        extras.push(Extra {
            label: "SSH tunnels…",
            glyph: Glyph::Tunnel,
            message: Message::Tunnels(pane),
        });
    }
    if let (Some(pane), false) = (state.shared, state.block_only) {
        extras.push(Extra {
            label: "Disconnect shared connection",
            glyph: Glyph::Server,
            message: Message::DisconnectShared(pane),
        });
    }
    if let (Some(pane), false) = (state.reset, state.block_only) {
        extras.push(Extra {
            label: "Reset terminal",
            glyph: Glyph::Prompt,
            message: Message::ResetTerminal(pane),
        });
    }
    if let (Some((pane, active)), false) = (state.watch, state.block_only) {
        extras.push(Extra {
            label: if active {
                "Stop watch"
            } else {
                "Watch command…"
            },
            glyph: Glyph::Clock,
            message: Message::Watch(pane),
        });
    }
    if let (Some((pane, active)), false) = (state.vpn, state.block_only) {
        extras.push(Extra {
            label: if active {
                "Turn off VPN for this pane"
            } else {
                "VPN for this pane…"
            },
            glyph: Glyph::Lock,
            message: Message::Vpn(pane),
        });
    }
    if let (Some((pane, shared)), false) = (state.share, state.block_only) {
        extras.push(Extra {
            label: if shared {
                "Shared pane…"
            } else {
                "Share pane…"
            },
            glyph: Glyph::Broadcast,
            message: Message::Share(pane),
        });
    }
    if let (Some(pane), false) = (state.docs, state.block_only) {
        extras.push(Extra {
            label: "Open documentation",
            glyph: Glyph::List,
            message: Message::Docs(pane),
        });
    }
    // Plugins' entries (labels from the app, see `overlay`).
    if !state.block_only {
        extras.extend((0..state.plugin_entries).map(|index| Extra {
            label: "",
            glyph: Glyph::Bolt,
            message: Message::Plugin(index),
        }));
    }
    if !state.block_only {
        extras.extend((0..state.module_entries).map(|index| Extra {
            label: "",
            glyph: Glyph::List,
            message: Message::Module(index),
        }));
    }
    if state.setup.plugin_commands && !state.block_only {
        extras.push(Extra {
            label: "Plugin commands…",
            glyph: Glyph::Bolt,
            message: Message::PluginCommands,
        });
    }
    extras.retain(|extra| !extra_id(&extra.message).is_some_and(|id| state.hidden.hides(id)));
    extras
}

/// The regular entries of the menu (none in the menu of a block's exit marker), without the
/// hidden ones and "Snippets…" while there are none.
fn state_items(state: &State, keymap: &Keymap) -> Vec<Item> {
    if state.block_only {
        return Vec::new();
    }
    let shown = items(state.can_copy, keymap)
        .into_iter()
        .filter(|item| match item {
            Item::Entry(entry) => {
                !(state.hidden.hides(entry.action.id())
                    || (entry.action == Action::OpenSnippets && state.setup.no_snippets))
            }
            Item::Separator => true,
        })
        .collect();
    tidy(shown, &Item::Separator)
}

/// The regular entries (app actions with their shortcuts) in their order; the shortcut texts
/// come from the keymap. Each one goes to its [`section`].
pub fn items(can_copy: bool, keymap: &Keymap) -> Vec<Item> {
    let entry = |action: Action, label, enabled| {
        Item::Entry(Entry {
            action,
            label,
            shortcut: keymap.shortcut_label(action),
            enabled,
        })
    };
    vec![
        entry(Action::Copy, "Copy", can_copy),
        entry(Action::Paste, "Paste", true),
        entry(Action::Search, "Search", true),
        entry(Action::SearchAllPanes, "Search in all panes", true),
        Item::Separator,
        entry(Action::SplitBelow, "Split below", true),
        entry(Action::SplitBeside, "Split beside", true),
        Item::Separator,
        entry(Action::RenamePane, "Rename pane", true),
        entry(Action::ClosePane, "Close pane", true),
        entry(Action::SelectAll, "Select all", true),
        Item::Separator,
        entry(Action::OpenHostList, "Open host list…", true),
        entry(Action::OpenSnippets, "Snippets…", true),
        entry(Action::OpenSettings, "Settings", true),
    ]
}

/// One entry as the menu shows it: a regular entry with its shortcut, or an extra.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// The English label (a `tr()` key); empty for the entries of plugins and modules (their
    /// labels come from the app, see [`Labels`]).
    pub label: &'static str,
    pub glyph: Glyph,
    pub shortcut: String,
    /// What it sends; `None` for a disabled entry (Copy without a selection).
    pub message: Option<Message>,
    /// Drawn in the warning colour (Close pane).
    pub danger: bool,
    /// A regular entry (an app action): in a group they stand apart from the extras.
    pub regular: bool,
}

/// Everything the menu offers for `state`, each entry with the section it stands in: the
/// regular entries first, then the extras, both in their own order.
fn offered(state: &State, keymap: &Keymap) -> Vec<(Section, Choice)> {
    let regular = state_items(state, keymap)
        .into_iter()
        .filter_map(|item| match item {
            Item::Entry(entry) => Some((
                section(entry.action.id()),
                Choice {
                    label: entry.label,
                    glyph: glyph(entry.action),
                    message: entry.enabled.then_some(Message::Choose(entry.action)),
                    danger: entry.action == Action::ClosePane,
                    shortcut: entry.shortcut,
                    regular: true,
                },
            )),
            Item::Separator => None,
        });
    let extras = extras(state).into_iter().map(|extra| {
        (
            extra_section(state, &extra.message),
            Choice {
                label: extra.label,
                glyph: extra.glyph,
                shortcut: String::new(),
                message: Some(extra.message),
                danger: false,
                regular: false,
            },
        )
    });
    regular
        .chain(extras)
        .map(|(section, choice)| {
            // Without a host its entries (tunnels, shared connection, documentation) belong to
            // the pane.
            let section = match section {
                Section::Host if state.host.is_none() => Section::Group(Group::Pane),
                section => section,
            };
            (section, choice)
        })
        .collect()
}

/// The section of an extra: by its id; a plugin's entry that reads the host in the host
/// section, the others among the plugins; a module's entry among the tools.
///
/// Entries that act on the pane's own connection (tunnels, shared connection, documentation,
/// plugin entries that read the pane's host) stand under the host heading only while that
/// heading is the pane's own host: under a host name taken from the text they would seem to
/// act on that host.
fn extra_section(state: &State, message: &Message) -> Section {
    let own_host = matches!(state.host, Some((_, true)));
    match message {
        Message::Plugin(index) => {
            let host = state.plugin_host & 1u16.checked_shl(u32::from(*index)).unwrap_or(0) != 0;
            if host && own_host {
                Section::Host
            } else {
                Section::Group(Group::Plugins)
            }
        }
        Message::Module(_) => Section::Group(Group::Tools),
        Message::Tunnels(_) | Message::DisconnectShared(_) | Message::Docs(_) if !own_host => {
            Section::Group(Group::Pane)
        }
        message => extra_id(message).map_or(Section::Group(Group::Pane), section),
    }
}

/// A line of a menu card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Choice(Choice),
    /// The name of the detected host above its section (the text comes from the app).
    Heading,
    /// The row of a group: it opens the group beside the menu.
    Group(Group),
    /// "Customize menu…".
    Customize,
    Separator,
}

/// The lines of the menu card: the top entries; the host's section under its name; a row per
/// group that has entries; the bottom entries and "Customize menu…". The menu of a block's exit
/// marker is its entries in one flat list.
pub fn lines(state: &State, keymap: &Keymap) -> Vec<Line> {
    let offered = offered(state, keymap);
    if state.block_only {
        return offered
            .into_iter()
            .map(|(_, choice)| Line::Choice(choice))
            .collect();
    }
    let of = |wanted: Section| -> Vec<Line> {
        offered
            .iter()
            .filter(|(section, _)| *section == wanted)
            .map(|(_, choice)| Line::Choice(choice.clone()))
            .collect()
    };
    let mut lines = of(Section::Top);
    lines.push(Line::Separator);
    let host = of(Section::Host);
    if !host.is_empty() {
        lines.push(Line::Heading);
        lines.extend(host);
        lines.push(Line::Separator);
    }
    lines.extend(
        Group::ALL
            .into_iter()
            .filter(|group| {
                offered
                    .iter()
                    .any(|(section, _)| *section == Section::Group(*group))
            })
            .map(Line::Group),
    );
    lines.push(Line::Separator);
    lines.extend(of(Section::Bottom));
    lines.push(Line::Customize);
    tidy(lines, &Line::Separator)
}

/// The lines of `group` beside the menu: its regular entries, then its extras.
pub fn group_lines(state: &State, keymap: &Keymap, group: Group) -> Vec<Line> {
    if state.block_only {
        return Vec::new();
    }
    let (regular, extra): (Vec<Choice>, Vec<Choice>) = offered(state, keymap)
        .into_iter()
        .filter(|(section, _)| *section == Section::Group(group))
        .map(|(_, choice)| choice)
        .partition(|choice| choice.regular);
    let mut lines: Vec<Line> = regular.into_iter().map(Line::Choice).collect();
    lines.push(Line::Separator);
    lines.extend(extra.into_iter().map(Line::Choice));
    tidy(lines, &Line::Separator)
}

/// What a row does when it is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Send(Message),
    Open(Group),
    Customize,
}

/// The rows of `lines` that can be highlighted, in order (headings and separators do not
/// count); `None` for a disabled entry.
fn targets(lines: &[Line]) -> Vec<Option<Target>> {
    lines
        .iter()
        .filter_map(|line| match line {
            Line::Choice(choice) => Some(choice.message.map(Target::Send)),
            Line::Group(group) => Some(Some(Target::Open(*group))),
            Line::Customize => Some(Some(Target::Customize)),
            Line::Heading | Line::Separator => None,
        })
        .collect()
}

/// The rows of the menu card; the keyboard highlight is an index into this list.
pub fn rows(state: &State, keymap: &Keymap) -> Vec<Option<Target>> {
    targets(&lines(state, keymap))
}

/// The rows of `group`; the group's keyboard highlight is an index into this list.
pub fn group_rows(state: &State, keymap: &Keymap, group: Group) -> Vec<Option<Target>> {
    targets(&group_lines(state, keymap, group))
}

/// What every entry the menu offers sends, in groups too, in order: regular entries first,
/// then the extras; `None` for a disabled entry.
pub fn choices(state: &State, keymap: &Keymap) -> Vec<Option<Message>> {
    offered(state, keymap)
        .into_iter()
        .map(|(_, choice)| choice.message)
        .collect()
}

/// A line of the list "Customize menu…".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomLine {
    /// Back to the menu.
    Back,
    Heading(Section),
    /// The entry with this [`ENTRIES`] id: ticked while it is shown.
    Toggle(&'static EntryDef),
    /// "Show all again", while something is hidden.
    ShowAll,
}

/// The lines of the list "Customize menu…": every entry that can be hidden, by section, without
/// those of modules that are off.
pub fn custom_lines(state: &State) -> Vec<CustomLine> {
    let mut lines = vec![CustomLine::Back];
    let offered = |entry: &&EntryDef| entry.hideable && !state.off.hides(entry.id);
    for place in Section::ORDER {
        let mut entries = ENTRIES
            .iter()
            .filter(offered)
            .filter(|entry| section(entry.id) == place)
            .peekable();
        if entries.peek().is_some() {
            lines.push(CustomLine::Heading(place));
            lines.extend(entries.map(CustomLine::Toggle));
        }
    }
    if ENTRIES
        .iter()
        .filter(offered)
        .any(|entry| state.hidden.hides(entry.id))
    {
        lines.push(CustomLine::ShowAll);
    }
    lines
}

/// What the rows of the list "Customize menu…" send (headings do not count); its keyboard
/// highlight is an index into this list.
pub fn custom_rows(state: &State) -> Vec<Option<Message>> {
    custom_lines(state)
        .into_iter()
        .filter_map(|line| match line {
            CustomLine::Back => Some(Some(Message::CustomizeBack)),
            CustomLine::Heading(_) => None,
            CustomLine::Toggle(entry) => Some(Some(Message::ToggleHidden(entry.id))),
            CustomLine::ShowAll => Some(Some(Message::ShowAll)),
        })
        .collect()
}

/// A key of the open menu, as the menu sees it (Space works as Enter).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavKey {
    Up,
    Down,
    Home,
    End,
    Left,
    Right,
    Enter,
    Escape,
}

/// What a key did in the open menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The highlight moved, a group or the list opened or closed: the menu stays.
    Moved,
    /// An entry was chosen.
    Send(Message),
}

/// A key in the open menu: Up, Down, Home and End move the highlight of the menu, of the open
/// group or of the list "Customize menu…"; Enter (and Right on a group's row) opens the group
/// with its first row highlighted; Left and Escape close it again (the highlight goes back to
/// its row), in the list they go back to the menu. `main` is the highlight of the menu card.
/// `None`: the key is not the menu's (Escape with nothing open, Enter with nothing
/// highlighted): the caller closes the menu.
pub fn navigate(
    state: &mut State,
    main: &mut Option<usize>,
    keymap: &Keymap,
    key: NavKey,
) -> Option<Step> {
    if state.customize {
        let rows = custom_rows(state);
        match key {
            NavKey::Up | NavKey::Down | NavKey::Home | NavKey::End => {
                state.custom_highlight = moved(&rows, state.custom_highlight, key);
            }
            NavKey::Enter => {
                if let Some(message) = state
                    .custom_highlight
                    .and_then(|index| rows.get(index).copied().flatten())
                {
                    return Some(Step::Send(message));
                }
            }
            NavKey::Left | NavKey::Escape => leave_customize(state, main, keymap),
            NavKey::Right => {}
        }
        return Some(Step::Moved);
    }
    if let (Some(group), Some(current)) = (state.open, state.sub_highlight) {
        let rows = group_rows(state, keymap, group);
        match key {
            NavKey::Up | NavKey::Down | NavKey::Home | NavKey::End => {
                state.sub_highlight = moved(&rows, Some(current), key);
            }
            NavKey::Enter => {
                if let Some(Some(Target::Send(message))) = rows.get(current) {
                    return Some(Step::Send(*message));
                }
            }
            NavKey::Left | NavKey::Escape => {
                state.open = None;
                state.sub_highlight = None;
                *main = row_of(state, keymap, Target::Open(group));
            }
            NavKey::Right => {}
        }
        return Some(Step::Moved);
    }
    let rows = rows(state, keymap);
    let current = main.and_then(|index| rows.get(index).copied().flatten());
    match key {
        NavKey::Up | NavKey::Down | NavKey::Home | NavKey::End => {
            *main = moved(&rows, *main, key);
            state.open = None;
        }
        NavKey::Right => match (current, state.open) {
            (Some(Target::Open(group)), _) | (_, Some(group)) => open_group(state, keymap, group),
            _ => {}
        },
        NavKey::Enter => match current {
            Some(Target::Send(message)) => return Some(Step::Send(message)),
            Some(Target::Open(group)) => open_group(state, keymap, group),
            Some(Target::Customize) => enter_customize(state),
            None => return None,
        },
        NavKey::Left => state.open = None,
        NavKey::Escape if state.open.is_some() => state.open = None,
        NavKey::Escape => return None,
    }
    Some(Step::Moved)
}

/// The highlight after a move key (see [`step_highlight`] and [`edge_highlight`]).
fn moved<T>(rows: &[Option<T>], current: Option<usize>, key: NavKey) -> Option<usize> {
    match key {
        NavKey::Down => step_highlight(rows, current, 1),
        NavKey::Up => step_highlight(rows, current, -1),
        NavKey::Home => edge_highlight(rows, false),
        NavKey::End => edge_highlight(rows, true),
        _ => current,
    }
}

/// The index of the menu card's row that does `target`.
fn row_of(state: &State, keymap: &Keymap, target: Target) -> Option<usize> {
    rows(state, keymap)
        .iter()
        .position(|row| *row == Some(target))
}

/// Opens `group` from the keyboard: its first row that can be chosen is highlighted.
fn open_group(state: &mut State, keymap: &Keymap, group: Group) {
    state.open = Some(group);
    state.sub_highlight = edge_highlight(&group_rows(state, keymap, group), false);
}

/// Opens `group` for the pointer (a click on its row or the pointer over it): nothing in it is
/// highlighted, the menu's highlight goes to the group's row.
pub fn open_by_pointer(state: &mut State, main: &mut Option<usize>, keymap: &Keymap, group: Group) {
    if state.open != Some(group) {
        state.open = Some(group);
        state.sub_highlight = None;
    }
    *main = row_of(state, keymap, Target::Open(group));
}

/// Shows the list "Customize menu…" instead of the menu, its first row highlighted.
pub fn enter_customize(state: &mut State) {
    state.open = None;
    state.sub_highlight = None;
    state.customize = true;
    state.custom_highlight = edge_highlight(&custom_rows(state), false);
}

/// Back from the list to the menu, with "Customize menu…" highlighted.
pub fn leave_customize(state: &mut State, main: &mut Option<usize>, keymap: &Keymap) {
    state.customize = false;
    state.custom_highlight = None;
    *main = row_of(state, keymap, Target::Customize);
}

/// Height of a host heading.
fn heading_height() -> f32 {
    item_height() * 0.8
}

/// The height of a line and whether it is a row that can be highlighted.
fn line_height(line: &Line) -> (f32, bool) {
    match line {
        Line::Choice(_) | Line::Group(_) | Line::Customize => (item_height(), true),
        Line::Heading => (heading_height(), false),
        Line::Separator => (separator_height(), false),
    }
}

/// The same for a line of the list "Customize menu…".
fn custom_line_height(line: &CustomLine) -> (f32, bool) {
    match line {
        CustomLine::Heading(_) => (heading_height(), false),
        CustomLine::Back | CustomLine::Toggle(_) | CustomLine::ShowAll => (item_height(), true),
    }
}

/// The size of a card of `width` with lines of `heights`.
fn card_size(width: f32, heights: &[(f32, bool)]) -> Size {
    let content: f32 = heights.iter().map(|(height, _)| height).sum();
    Size::new(width, content + 2.0 * menu_padding())
}

fn lines_size(lines: &[Line]) -> Size {
    card_size(
        menu_width(),
        &lines.iter().map(line_height).collect::<Vec<_>>(),
    )
}

/// The list "Customize menu…" is a little wider than the menu: no shortcuts, longer labels.
fn custom_width() -> f32 {
    menu_width() + dim::scaled(48.0)
}

fn custom_size(lines: &[CustomLine]) -> Size {
    card_size(
        custom_width(),
        &lines.iter().map(custom_line_height).collect::<Vec<_>>(),
    )
}

/// Size of the menu card for `state` (the list "Customize menu…" while it is open).
pub fn size(state: &State, keymap: &Keymap) -> Size {
    if state.customize {
        custom_size(&custom_lines(state))
    } else {
        lines_size(&lines(state, keymap))
    }
}

/// Top-left corner of the menu: at the mouse position, but shifted so it lies fully inside
/// the window with `gap` to its right and bottom edge (if the window is too small: 0 at the
/// edge).
fn place(position: Point, menu: Size, window: Size, gap: f32) -> Point {
    let x = position.x.min(window.width - menu.width - gap).max(0.0);
    let y = position.y.min(window.height - menu.height - gap).max(0.0);
    Point::new(x, y)
}

/// Top-left corner of an open group of `size`: right beside the menu card (at `menu` with
/// `menu_size`), its first row level with the group's row at `row_top`; on the left side where
/// the window has no room on the right, and shifted up to lie inside the window.
fn beside(menu: Point, menu_size: Size, size: Size, row_top: f32, window: Size) -> Point {
    let gap = dim::space_xxs();
    let right = menu.x + menu_size.width + gap;
    let x = if right + size.width <= window.width - edge_gap() {
        right
    } else {
        (menu.x - size.width - gap).max(0.0)
    };
    let y = (row_top - menu_padding())
        .min(window.height - size.height - edge_gap())
        .max(0.0);
    Point::new(x, y)
}

/// `size`, or less where the window is too small for a card with `gap` to its edges: the
/// height shrinks (the card scrolls), and so does the width of a card wider than the window.
fn fit(size: Size, window: Size, gap: f32) -> Size {
    let gap = gap.max(edge_gap());
    Size::new(
        size.width.min((window.width - 2.0 * gap).max(0.0)),
        size.height.min((window.height - 2.0 * gap).max(0.0)),
    )
}

/// Where the cards stand: the menu (`None` while a group stands in its place) and the open
/// group.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Arranged {
    menu: Option<(Point, Size)>,
    group: Option<(Point, Size)>,
}

/// The cards of a menu of `size` at `position` with an open group (its size and the distance of
/// its row from the top of the menu's rows) in `window`, never overlapping and never outside it:
/// side by side, the menu moved aside when neither side has room; the group alone, where the
/// menu was, when the window is too narrow for both.
fn arrange(position: Point, size: Size, group: Option<(Size, f32)>, window: Size) -> Arranged {
    let shown = fit(size, window, edge_gap());
    let origin = place(position, shown, window, edge_gap());
    let Some((group_size, row_offset)) = group else {
        return Arranged {
            menu: Some((origin, shown)),
            group: None,
        };
    };
    let group_shown = fit(group_size, window, edge_gap());
    let gap = dim::space_xxs();
    if shown.width + gap + group_shown.width + edge_gap() > window.width {
        return Arranged {
            menu: None,
            group: Some((
                place(position, group_shown, window, edge_gap()),
                group_shown,
            )),
        };
    }
    let mut menu = origin;
    let right_fits = menu.x + shown.width + gap + group_shown.width <= window.width - edge_gap();
    if !right_fits && menu.x - gap - group_shown.width < 0.0 {
        menu.x = window.width - edge_gap() - shown.width;
    }
    let row_top = menu.y + menu_padding() + row_offset;
    Arranged {
        menu: Some((menu, shown)),
        group: Some((
            beside(menu, shown, group_shown, row_top, window),
            group_shown,
        )),
    }
}

/// `card` as a layer over the whole window with its top-left corner at `origin`.
fn positioned<'a, M: 'a>(origin: Point, card: Element<'a, M>) -> Element<'a, M> {
    container(opaque(card))
        .padding(Padding {
            top: origin.y,
            left: origin.x,
            right: 0.0,
            bottom: 0.0,
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// The layer under the cards: a click outside them sends `close`.
fn closing<'a, M: Clone + 'a>(layers: Element<'a, M>, close: M) -> Element<'a, M> {
    // Not `None` outside the card: the window below sees no pointer, so no tooltip of
    // its buttons opens over the menu.
    mouse_area(layers)
        .on_press(close.clone())
        .on_right_press(close)
        .interaction(iced::mouse::Interaction::Idle)
        .into()
}

/// A menu `card` of `size` as a layer over the whole window, at `position` but shifted to lie
/// inside the window (`gap` to its right and bottom edge, see `place`); a click outside the
/// card sends `close`. `card` gets the size it is drawn in: `size`, or less where the window is
/// too small for it (the card scrolls then).
pub(crate) fn anchored<'a, M: Clone + 'a>(
    position: Point,
    size: Size,
    gap: f32,
    close: M,
    card: impl Fn(Size) -> Element<'a, M> + 'a,
) -> Element<'a, M> {
    responsive(move |window| {
        let size = fit(size, window, gap);
        let origin = place(position, size, window, gap);
        closing(positioned(origin, card(size)), close.clone())
    })
    .into()
}

/// The thin line between groups of menu rows.
pub(crate) fn separator<'a, M: 'a>() -> Element<'a, M> {
    container(overlay::divider())
        .padding([dim::space_xs(), dim::space_s()])
        .height(Length::Fixed(separator_height()))
        .into()
}

/// Gap between a shifted menu and the window's right or bottom edge.
fn edge_gap() -> f32 {
    dim::space_s()
}

/// The ids of the scrollables of cards that are taller than the window.
const SCROLL_ID: &str = "context-menu-scroll";
const GROUP_SCROLL_ID: &str = "context-menu-group-scroll";
const CUSTOM_SCROLL_ID: &str = "context-menu-custom-scroll";

/// The scroll offset that puts row `index` (counting only the rows that can be highlighted
/// among `heights`) in the middle of the `shown` part of a card, as far as the content allows.
/// Zero when the whole card is shown.
fn scroll_offset(heights: &[(f32, bool)], index: usize, shown: f32) -> f32 {
    let content: f32 = heights.iter().map(|(height, _)| height).sum();
    let mut top = 0.0;
    let mut seen = 0;
    let mut row = None;
    for (height, choosable) in heights {
        if *choosable {
            if seen == index {
                row = Some((top, *height));
                break;
            }
            seen += 1;
        }
        top += height;
    }
    let Some((top, height)) = row else {
        return 0.0;
    };
    let middle = top + height / 2.0 - shown / 2.0;
    middle.clamp(0.0, (content - shown).max(0.0))
}

/// The task that scrolls the card `id` of lines of `heights`, drawn in `window`, to row `index`;
/// none when the whole card fits.
fn scroll_card<M: 'static>(
    id: &'static str,
    heights: &[(f32, bool)],
    window: Size,
    index: usize,
) -> iced::Task<M> {
    let full = card_size(0.0, heights);
    let shown = fit(full, window, edge_gap());
    if shown.height >= full.height {
        return iced::Task::none();
    }
    let offset = scroll_offset(heights, index, shown.height - 2.0 * menu_padding());
    iced::widget::operation::scroll_to(
        iced::widget::Id::new(id),
        iced::widget::operation::AbsoluteOffset {
            x: None,
            y: Some(offset),
        },
    )
}

/// Scrolls the card the keyboard is in (the list "Customize menu…", the open group or the menu
/// with its highlight `main`) so that its highlighted row is in view.
pub fn scroll_to_highlight<M: 'static>(
    state: &State,
    keymap: &Keymap,
    window: Size,
    main: Option<usize>,
) -> iced::Task<M> {
    if state.customize {
        let heights: Vec<_> = custom_lines(state).iter().map(custom_line_height).collect();
        return state
            .custom_highlight
            .map_or_else(iced::Task::none, |index| {
                scroll_card(CUSTOM_SCROLL_ID, &heights, window, index)
            });
    }
    if let (Some(group), Some(index)) = (state.open, state.sub_highlight) {
        let heights: Vec<_> = group_lines(state, keymap, group)
            .iter()
            .map(line_height)
            .collect();
        return scroll_card(GROUP_SCROLL_ID, &heights, window, index);
    }
    let heights: Vec<_> = lines(state, keymap).iter().map(line_height).collect();
    main.map_or_else(iced::Task::none, |index| {
        scroll_card(SCROLL_ID, &heights, window, index)
    })
}

/// Where the highlight goes after a key: `delta` rows down (negative: up), wrapping and
/// skipping disabled rows; from no highlight a step down starts at the first row and a step
/// up at the last. `None` if no row can be chosen.
pub fn step_highlight<T>(
    choices: &[Option<T>],
    current: Option<usize>,
    delta: isize,
) -> Option<usize> {
    let count = choices.len() as isize;
    if count == 0 {
        return None;
    }
    let start = match (current, delta > 0) {
        (Some(current), _) => current as isize,
        (None, true) => -1,
        (None, false) => count,
    };
    (1..=count)
        .map(|step| (start + delta.signum() * step).rem_euclid(count) as usize)
        .find(|&index| choices[index].is_some())
}

/// The first or last row that can be chosen (Home and End).
pub fn edge_highlight<T>(choices: &[Option<T>], last: bool) -> Option<usize> {
    let mut indices = (0..choices.len()).filter(|&index| choices[index].is_some());
    if last {
        indices.next_back()
    } else {
        indices.next()
    }
}

/// The texts of the open menu that come from the app.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Labels {
    /// The labels of the plugins' entries (`Message::Plugin` indexes them).
    pub plugins: Vec<String>,
    /// Those of the entries modules brought (`Message::Module`).
    pub modules: Vec<String>,
    /// The name of the detected host, the heading of its section.
    pub host: String,
}

/// The menu as an overlay over the whole window, with the open group beside it (or the list
/// "Customize menu…" in its place); a click outside closes it. `anim` is the appearance
/// progress of the card (0..1); `highlight` the row of the menu card the keyboard is on.
pub fn overlay<'a>(
    state: State,
    keymap: &Keymap,
    anim: f32,
    highlight: Option<usize>,
    labels: Labels,
) -> Element<'a, Message> {
    if state.customize {
        let lines = custom_lines(&state);
        let size = custom_size(&lines);
        return anchored(
            state.position,
            size,
            edge_gap(),
            Message::Close,
            move |shown| custom_widget(&lines, &state, shown, shown.height < size.height, anim),
        );
    }
    let lines = lines(&state, keymap);
    let size = lines_size(&lines);
    let group = state.open.map(|group| {
        let lines = group_lines(&state, keymap, group);
        let size = lines_size(&lines);
        (group, lines, size)
    });
    responsive(move |window| {
        let row = |group: Group| top_of(&lines, Line::Group(group));
        let arranged = arrange(
            state.position,
            size,
            group
                .as_ref()
                .filter(|(_, lines, _)| !lines.is_empty())
                .map(|(group, _, size)| (*size, row(*group))),
            window,
        );
        let mut layers = Vec::new();
        if let Some((origin, shown)) = arranged.menu {
            let card = lines_widget(
                &lines,
                &labels,
                Card {
                    size: shown,
                    scrolls: shown.height < size.height,
                    anim,
                    scroll_id: SCROLL_ID,
                },
                highlight,
                state.open,
            );
            layers.push(positioned(origin, card));
        }
        if let (Some((_, group_lines, group_size)), Some((corner, group_shown))) =
            (group.as_ref(), arranged.group)
        {
            let card = lines_widget(
                group_lines,
                &labels,
                Card {
                    size: group_shown,
                    scrolls: group_shown.height < group_size.height,
                    anim,
                    scroll_id: GROUP_SCROLL_ID,
                },
                state.sub_highlight,
                None,
            );
            layers.push(positioned(corner, card));
        }
        closing(
            iced::widget::Stack::with_children(layers)
                .width(Length::Fill)
                .height(Length::Fill)
                .into(),
            Message::Close,
        )
    })
    .into()
}

/// The distance from the top of the rows to the line `wanted` (0 if it is not there).
fn top_of(lines: &[Line], wanted: Line) -> f32 {
    lines
        .iter()
        .take_while(|line| **line != wanted)
        .map(|line| line_height(line).0)
        .sum()
}

/// How a card is drawn: its size (less than its content when it `scrolls`), its fade and the id
/// of its scrollable.
#[derive(Clone, Copy)]
struct Card {
    size: Size,
    scrolls: bool,
    anim: f32,
    scroll_id: &'static str,
}

/// The card of `rows`.
fn card_widget<'a>(rows: Vec<Element<'a, Message>>, card: Card) -> Element<'a, Message> {
    let rows: Element<'a, Message> = if card.scrolls {
        // Room for the scroll bar beside the shortcuts.
        iced::widget::scrollable(container(column(rows).spacing(0)).padding(Padding {
            right: 10.0,
            ..Padding::ZERO
        }))
        .id(iced::widget::Id::new(card.scroll_id))
        .into()
    } else {
        column(rows).spacing(0).into()
    };
    overlay::card(rows, CardKind::Menu, card.anim)
        .padding(menu_padding())
        .width(Length::Fixed(card.size.width))
        .height(Length::Fixed(card.size.height))
        .into()
}

/// The card of the menu's or a group's `lines`; `highlight` is the row the keyboard is on,
/// `open` the group that is open beside it (its row stays highlighted).
fn lines_widget<'a>(
    lines: &[Line],
    labels: &Labels,
    card: Card,
    highlight: Option<usize>,
    open: Option<Group>,
) -> Element<'a, Message> {
    let mut index = 0;
    let mut next = || {
        index += 1;
        highlight == Some(index - 1)
    };
    let rows = lines
        .iter()
        .map(|line| match line {
            Line::Separator => separator(),
            Line::Heading => heading_widget(labels.host.clone()),
            Line::Choice(choice) => choice_widget(choice, labels, next()),
            Line::Group(group) => {
                let highlighted = next() || open == Some(*group);
                group_widget(*group, highlighted)
            }
            Line::Customize => row_widget(
                Glyph::Eye,
                "Customize menu…",
                "",
                true,
                false,
                next(),
                Some(Message::Customize),
            ),
        })
        .collect();
    card_widget(rows, card)
}

/// The card of the list "Customize menu…".
fn custom_widget<'a>(
    lines: &[CustomLine],
    state: &State,
    size: Size,
    scrolls: bool,
    anim: f32,
) -> Element<'a, Message> {
    let mut index = 0;
    let mut next = || {
        index += 1;
        state.custom_highlight == Some(index - 1)
    };
    let t = theme::tokens();
    let rows = lines
        .iter()
        .map(|line| match line {
            CustomLine::Back => plain_row(
                crate::ui::icon(crate::ui::Name::ChevronLeft, 14.0, t.text_tertiary),
                tr("Back").to_owned(),
                t.text,
                None,
                Message::CustomizeBack,
                next(),
            ),
            CustomLine::Heading(section) => heading_widget(tr(section.title()).to_owned()),
            CustomLine::Toggle(entry) => {
                let shown = !state.hidden.hides(entry.id);
                plain_row(
                    overlay::checkbox_mark(shown),
                    tr(entry.label).to_owned(),
                    if shown { t.text } else { t.text_tertiary },
                    None,
                    Message::ToggleHidden(entry.id),
                    next(),
                )
            }
            CustomLine::ShowAll => row_widget(
                Glyph::Eye,
                "Show all again",
                "",
                true,
                false,
                next(),
                Some(Message::ShowAll),
            ),
        })
        .collect();
    card_widget(
        rows,
        Card {
            size,
            scrolls,
            anim,
            scroll_id: CUSTOM_SCROLL_ID,
        },
    )
}

/// The name above a section (the host's, or a section's in the list "Customize menu…").
fn heading_widget<'a>(title: String) -> Element<'a, Message> {
    container(
        text(title)
            .size(dim::font_caption())
            .color(theme::tokens().text_tertiary)
            .wrapping(text::Wrapping::None),
    )
    .padding([0.0, dim::space_m()])
    .width(Length::Fill)
    .center_y(Length::Fixed(heading_height()))
    .clip(true)
    .into()
}

/// A row with `leading` (an icon or a tick box), `label` in `color`, `trailing` at the right.
fn plain_row<'a>(
    leading: Element<'a, Message>,
    label: String,
    color: iced::Color,
    trailing: Option<Element<'a, Message>>,
    on_press: Message,
    highlighted: bool,
) -> Element<'a, Message> {
    let mut content = row![
        leading,
        text(label)
            .size(dim::font_ui())
            .color(color)
            .width(Length::Fill)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(dim::scaled(10.0))
    .align_y(iced::Alignment::Center);
    if let Some(trailing) = trailing {
        content = content.push(trailing);
    }
    button(container(content).center_y(Length::Fill))
        .on_press(on_press)
        .width(Length::Fill)
        .height(Length::Fixed(item_height()))
        .padding([0.0, dim::space_m()])
        .style(overlay::row_style(highlighted, dim::radius_button()))
        .into()
}

/// The row of a group: its icon, its name and an arrow; a click or the pointer opens it.
fn group_widget<'a>(group: Group, highlighted: bool) -> Element<'a, Message> {
    let t = theme::tokens();
    let open = Message::OpenGroup(group);
    let row = plain_row(
        icons::icon(group.glyph(), t.text_tertiary, dim::scaled(15.0)),
        tr(group.label()).to_owned(),
        t.text,
        Some(crate::ui::icon(
            crate::ui::Name::ChevronRight,
            12.0,
            t.text_weak,
        )),
        open,
        highlighted,
    );
    mouse_area(row).on_enter(open).into()
}

/// The row of an entry.
fn choice_widget<'a>(choice: &Choice, labels: &Labels, highlighted: bool) -> Element<'a, Message> {
    let enabled = choice.message.is_some();
    match choice.message {
        Some(Message::Plugin(index)) | Some(Message::Module(index)) => {
            let list = if matches!(choice.message, Some(Message::Plugin(_))) {
                &labels.plugins
            } else {
                &labels.modules
            };
            let label = list.get(usize::from(index)).cloned().unwrap_or_default();
            row_widget_text(
                choice.glyph,
                label,
                "",
                true,
                false,
                highlighted,
                choice.message,
            )
        }
        _ => row_widget(
            choice.glyph,
            choice.label,
            &choice.shortcut,
            enabled,
            choice.danger,
            highlighted,
            choice.message,
        ),
    }
}

/// The icon of an entry.
fn glyph(action: Action) -> Glyph {
    match action {
        Action::Copy => Glyph::Copy,
        Action::Paste => Glyph::Paste,
        Action::SelectAll => Glyph::SelectAll,
        Action::Search | Action::SearchAllPanes => Glyph::Search,
        Action::SplitBeside => Glyph::SplitBeside,
        Action::SplitBelow => Glyph::SplitBelow,
        Action::RenamePane => Glyph::Pencil,
        Action::ClosePane => Glyph::Close,
        Action::OpenHostList => Glyph::List,
        Action::OpenSnippets => Glyph::Snippet,
        Action::OpenSettings => Glyph::Gear,
        _ => Glyph::Broadcast,
    }
}

/// One row of a menu (also of the tab menu): icon, label, the shortcut at the right in the
/// weak colour. A dangerous one is drawn in the warning colour; a disabled one is muted.
pub(crate) fn row_widget<'a, M: Clone + 'a>(
    glyph: Glyph,
    label: &'static str,
    shortcut: &str,
    enabled: bool,
    danger: bool,
    highlighted: bool,
    on_press: Option<M>,
) -> Element<'a, M> {
    row_widget_text(
        glyph,
        tr(label).to_owned(),
        shortcut,
        enabled,
        danger,
        highlighted,
        on_press,
    )
}

/// Like `row_widget`, with a label that is translated already (or made up at run time).
pub(crate) fn row_widget_text<'a, M: Clone + 'a>(
    glyph: Glyph,
    label: String,
    shortcut: &str,
    enabled: bool,
    danger: bool,
    highlighted: bool,
    on_press: Option<M>,
) -> Element<'a, M> {
    let t = theme::tokens();
    let (text_color, icon_color, shortcut_color) = match (enabled, danger) {
        (false, _) => (t.text_weak, t.text_weak, t.text_weak),
        (true, true) => (t.live_text, t.live_text, t.text_weak),
        (true, false) => (t.text, t.text_tertiary, t.text_weak),
    };
    let mut content = row![
        icons::icon(glyph, icon_color, dim::scaled(15.0)),
        text(label)
            .size(dim::font_ui())
            .color(text_color)
            .width(Length::Fill)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(dim::scaled(10.0))
    .align_y(iced::Alignment::Center);
    if !shortcut.is_empty() {
        content = content.push(
            text(shortcut.to_owned())
                .size(dim::font_caption())
                .color(shortcut_color)
                .wrapping(text::Wrapping::None),
        );
    }
    // Without `on_press` the button is disabled and does not react to the mouse.
    button(container(content).center_y(Length::Fill))
        .on_press_maybe(on_press)
        .width(Length::Fill)
        .height(Length::Fixed(item_height()))
        .padding([0.0, dim::space_m()])
        .style(overlay::row_style(highlighted, dim::radius_button()))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(items: &[Item], action: Action) -> Entry {
        items
            .iter()
            .find_map(|item| match item {
                Item::Entry(e) if e.action == action => Some(e.clone()),
                _ => None,
            })
            .expect("entry exists")
    }

    fn state(can_copy: bool) -> State {
        State {
            can_copy,
            ..State::at(Point::new(0.0, 0.0))
        }
    }

    /// What a row of the menu card is: the label of an entry, `[group]`, `#` for the host's
    /// heading, `-` for a separator.
    fn shape_of(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|line| match line {
                Line::Choice(choice) => choice.label.to_owned(),
                Line::Group(group) => format!("[{}]", group.label()),
                Line::Heading => "#".to_owned(),
                Line::Customize => "Customize menu…".to_owned(),
                Line::Separator => "-".to_owned(),
            })
            .collect()
    }

    fn shape(state: &State) -> Vec<String> {
        shape_of(&lines(state, &Keymap::default()))
    }

    fn group_shape(state: &State, group: Group) -> Vec<String> {
        shape_of(&group_lines(state, &Keymap::default(), group))
    }

    #[test]
    fn the_menu_has_the_top_entries_groups_and_the_bottom() {
        assert_eq!(
            shape(&state(false)),
            [
                "Copy",
                "Paste",
                "-",
                "[Pane]",
                "[Search]",
                "[Tools]",
                "-",
                "Settings",
                "Customize menu…"
            ]
        );
        assert_eq!(
            group_shape(&state(false), Group::Pane),
            [
                "Split below",
                "Split beside",
                "Rename pane",
                "Close pane",
                "Select all"
            ]
        );
        assert_eq!(
            group_shape(&state(false), Group::Search),
            ["Search", "Search in all panes"]
        );
        assert_eq!(
            group_shape(&state(false), Group::Tools),
            ["Open host list…", "Snippets…"]
        );
        // A group without entries has no row (nor lines of its own).
        assert!(group_shape(&state(false), Group::Ai).is_empty());
        // The keyboard rows: separators and headings do not count, Copy is disabled.
        let rows = rows(&state(false), &Keymap::default());
        assert_eq!(rows.len(), 7);
        assert_eq!(rows[0], None);
        assert_eq!(rows[1], Some(Target::Send(Message::Choose(Action::Paste))));
        assert_eq!(rows[2], Some(Target::Open(Group::Pane)));
        assert_eq!(rows[6], Some(Target::Customize));
    }

    #[test]
    fn the_top_offers_what_fits_the_selection_and_the_click() {
        let mut state = state(true);
        state.reset = Some(4);
        state.link = Some(4);
        state.preview = Some(4);
        state.setup.ai = true;
        let seen = shape(&state);
        let top: Vec<&str> = seen
            .iter()
            .map(String::as_str)
            .take_while(|label| *label != "-")
            .collect();
        assert_eq!(
            top,
            [
                "Copy",
                "Paste",
                "Open link",
                "Copy link",
                "Search for the selection",
                "Ask AI about the selection",
                "Decode selection",
                "Preview file"
            ]
        );
        // With the AI set up its group is there; without a selection the selection's entries go.
        assert!(seen.contains(&"[AI]".to_owned()), "{seen:?}");
        let plain = State {
            can_copy: false,
            link: None,
            preview: None,
            ..state
        };
        let labels = shape(&plain);
        for gone in [
            "Search for the selection",
            "Ask AI about the selection",
            "Decode selection",
        ] {
            assert!(!labels.contains(&gone.to_owned()), "{labels:?}");
        }
        assert_eq!(
            group_shape(&plain, Group::Ai),
            ["AI assistance for this pane"]
        );
        // The AI is not set up: no AI group at all.
        let no_ai = State {
            setup: Setup::default(),
            ..plain
        };
        assert!(!shape(&no_ai).contains(&"[AI]".to_owned()));
        for label in ["Search for the selection", "Customize menu…", "Copy as"] {
            assert_ne!(crate::i18n::tr_in(crate::i18n::Lang::De, label), label);
        }
    }

    #[test]
    fn a_detected_host_has_its_own_section() {
        let mut state = state(false);
        state.reset = Some(2);
        state.tunnels = Some(2);
        state.shared = Some(2);
        state.docs = Some(2);
        state.plugin_entries = 2;
        state.plugin_host = 0b10;
        // No host: the host's entries stand in the pane group, the plugins' all among them.
        let pane = group_shape(&state, Group::Pane);
        for label in [
            "SSH tunnels…",
            "Disconnect shared connection",
            "Open documentation",
        ] {
            assert!(pane.contains(&label.to_owned()), "{pane:?}");
        }
        assert!(!shape(&state).contains(&"#".to_owned()));
        assert_eq!(
            group_rows(&state, &Keymap::default(), Group::Plugins),
            [
                Some(Target::Send(Message::Plugin(0))),
                Some(Target::Send(Message::Plugin(1)))
            ]
        );
        // The pane's own host: its name, then its entries and the plugin's entry that reads it.
        state.host = Some((2, true));
        let seen = shape(&state);
        let at = seen.iter().position(|line| line == "#").expect("a heading");
        assert_eq!(
            seen[at..at + 7],
            [
                "#",
                "Open SSH pane",
                "Host note…",
                "SSH tunnels…",
                "Disconnect shared connection",
                "Open documentation",
                ""
            ]
        );
        assert_eq!(seen[at - 1], "-");
        assert_eq!(seen[at + 7], "-");
        let rows = rows(&state, &Keymap::default());
        assert!(rows.contains(&Some(Target::Send(Message::HostSsh(2)))));
        assert!(rows.contains(&Some(Target::Send(Message::Plugin(1)))));
        assert!(!group_shape(&state, Group::Pane).contains(&"SSH tunnels…".to_owned()));
        assert_eq!(
            group_rows(&state, &Keymap::default(), Group::Plugins),
            [Some(Target::Send(Message::Plugin(0)))]
        );
        // A host in the text: the quick connect instead of a pane at once.
        state.host = Some((2, false));
        assert!(shape(&state).contains(&"Connect to host…".to_owned()));
        // The entries that act on the pane's own connection do not stand under a host name
        // from the text: they stay in the pane group and among the plugins.
        let seen = shape(&state);
        let at = seen.iter().position(|line| line == "#").expect("a heading");
        assert_eq!(
            seen[at..at + 4],
            ["#", "Connect to host…", "Host note…", "-"]
        );
        let pane = group_shape(&state, Group::Pane);
        for label in [
            "SSH tunnels…",
            "Disconnect shared connection",
            "Open documentation",
        ] {
            assert!(pane.contains(&label.to_owned()), "{pane:?}");
        }
        assert_eq!(
            group_rows(&state, &Keymap::default(), Group::Plugins),
            [
                Some(Target::Send(Message::Plugin(0))),
                Some(Target::Send(Message::Plugin(1)))
            ]
        );
        // Hidden host entries and no others: no heading either.
        let hidden = State {
            hidden: Hidden::from_ids([
                "hosts.connect",
                "hosts.note",
                "tunnels.list",
                "ssh.shared.disconnect",
                "hosts.docs.open",
            ]),
            plugin_entries: 0,
            ..state
        };
        assert!(!shape(&hidden).contains(&"#".to_owned()));
        // Never in the menu of a block's exit marker.
        let marker = State {
            block: Some(BlockRef { pane: 2, block: 1 }),
            block_only: true,
            ..state
        };
        assert!(extras(&marker)
            .iter()
            .all(|extra| !matches!(extra.message, Message::HostSsh(_) | Message::HostNote(_))));
    }

    #[test]
    fn over_a_block_its_entries_are_spread_over_the_groups() {
        let target = BlockRef { pane: 3, block: 11 };
        let state = State {
            block: Some(target),
            block_output: true,
            setup: Setup {
                ai: true,
                ..Setup::default()
            },
            ..state(false)
        };
        let seen = shape(&state);
        assert_eq!(
            seen[3..],
            [
                "[Command block]",
                "[Pane]",
                "[Copy as]",
                "[Search]",
                "[AI]",
                "[Tools]",
                "-",
                "Settings",
                "Customize menu…"
            ]
        );
        assert_eq!(
            group_shape(&state, Group::CopyAs),
            [
                "Copy command",
                "Copy output",
                "Copy as Markdown",
                "Copy block as evidence"
            ]
        );
        assert_eq!(
            group_shape(&state, Group::Block),
            [
                "Add to case",
                "Select output",
                "Save output to a file",
                "Mark for comparison",
                "Create rule from this block"
            ]
        );
        assert_eq!(
            group_shape(&state, Group::Search),
            ["Search", "Search in all panes", "-", "Find IOCs in output"]
        );
        assert_eq!(
            group_shape(&state, Group::Ai),
            [
                "Ask AI about this block",
                "Create documentation from blocks…"
            ]
        );
    }

    #[test]
    fn choices_include_the_extra_entries_after_the_regular_ones() {
        let keymap = Keymap::default();
        let mut state = state(true);
        state.broadcast = Some((7, false));
        let choices = choices(&state, &keymap);
        assert_eq!(choices.len(), 13);
        assert_eq!(choices[12], Some(Message::ToggleBroadcastPane(7)));
        assert!(group_rows(&state, &keymap, Group::Pane)
            .contains(&Some(Target::Send(Message::ToggleBroadcastPane(7)))));
        state.block_only = true;
        assert_eq!(
            super::choices(&state, &keymap).len(),
            0,
            "the marker menu has only its block entries"
        );
        assert!(lines(&state, &keymap).is_empty());
    }

    #[test]
    fn the_highlight_walks_the_enabled_rows_and_wraps() {
        let choices = rows(&state(false), &Keymap::default());
        let last = choices.len() - 1;
        // Down from nothing: the first row that can be chosen; up from nothing: the last.
        assert_eq!(step_highlight(&choices, None, 1), Some(1));
        assert_eq!(step_highlight(&choices, None, -1), Some(last));
        assert_eq!(
            step_highlight(&choices, Some(last), 1),
            Some(1),
            "wraps past the disabled first row"
        );
        assert_eq!(step_highlight(&choices, Some(1), -1), Some(last));
        assert_eq!(step_highlight(&choices, Some(3), 1), Some(4));
        assert_eq!(edge_highlight(&choices, false), Some(1));
        assert_eq!(edge_highlight(&choices, true), Some(last));
        let with_copy = rows(&state(true), &Keymap::default());
        assert_eq!(step_highlight(&with_copy, None, 1), Some(0));
        assert_eq!(step_highlight::<Message>(&[], None, 1), None);
        assert_eq!(step_highlight::<Message>(&[None, None], Some(0), 1), None);
    }

    #[test]
    fn groups_open_and_close_from_the_keyboard() {
        let keymap = Keymap::default();
        let mut state = state(true);
        let mut main = edge_highlight(&rows(&state, &keymap), false);
        assert_eq!(main, Some(0), "Copy");
        let key =
            |state: &mut State, main: &mut Option<usize>, key| navigate(state, main, &keymap, key);
        // Down twice: from Copy over Paste to the row of the pane group.
        key(&mut state, &mut main, NavKey::Down);
        assert_eq!(key(&mut state, &mut main, NavKey::Down), Some(Step::Moved));
        assert_eq!(main, Some(2));
        assert_eq!(state.open, None);
        // Right opens it with its first row highlighted; the arrows move in it.
        key(&mut state, &mut main, NavKey::Right);
        assert_eq!(state.open, Some(Group::Pane));
        assert_eq!(state.sub_highlight, Some(0));
        key(&mut state, &mut main, NavKey::Down);
        key(&mut state, &mut main, NavKey::Down);
        assert_eq!(state.sub_highlight, Some(2));
        assert_eq!(main, Some(2), "the menu's highlight stays");
        key(&mut state, &mut main, NavKey::End);
        assert_eq!(state.sub_highlight, Some(4));
        key(&mut state, &mut main, NavKey::Home);
        // Enter chooses the group's row.
        assert_eq!(
            key(&mut state, &mut main, NavKey::Enter),
            Some(Step::Send(Message::Choose(Action::SplitBelow)))
        );
        // Left closes the group, the highlight is on its row again; Escape too.
        key(&mut state, &mut main, NavKey::Left);
        assert_eq!(
            (state.open, state.sub_highlight, main),
            (None, None, Some(2))
        );
        key(&mut state, &mut main, NavKey::Enter);
        assert_eq!(state.open, Some(Group::Pane), "Enter opens a group");
        assert_eq!(
            key(&mut state, &mut main, NavKey::Escape),
            Some(Step::Moved)
        );
        assert_eq!((state.open, main), (None, Some(2)));
        // Escape with nothing open is not the menu's: the menu closes.
        assert_eq!(key(&mut state, &mut main, NavKey::Escape), None);
        // Right on an entry does nothing; Enter on it chooses it.
        main = Some(1);
        assert_eq!(key(&mut state, &mut main, NavKey::Right), Some(Step::Moved));
        assert_eq!(state.open, None);
        assert_eq!(
            key(&mut state, &mut main, NavKey::Enter),
            Some(Step::Send(Message::Choose(Action::Paste)))
        );
        // A group the pointer opened: Right puts the keys into it, a move in the menu closes it.
        open_by_pointer(&mut state, &mut main, &keymap, Group::Search);
        assert_eq!(
            (state.open, state.sub_highlight, main),
            (Some(Group::Search), None, Some(3))
        );
        key(&mut state, &mut main, NavKey::Right);
        assert_eq!(state.sub_highlight, Some(0));
        key(&mut state, &mut main, NavKey::Left);
        open_by_pointer(&mut state, &mut main, &keymap, Group::Search);
        key(&mut state, &mut main, NavKey::Up);
        assert_eq!((state.open, main), (None, Some(2)));
        // Enter with nothing highlighted is not the menu's either.
        let mut none = None;
        assert_eq!(key(&mut state, &mut none, NavKey::Enter), None);
    }

    #[test]
    fn customize_menu_lists_the_entries_and_works_from_the_keyboard() {
        let keymap = Keymap::default();
        let mut state = state(false);
        let mut main = rows(&state, &keymap)
            .iter()
            .position(|row| *row == Some(Target::Customize));
        assert_eq!(
            navigate(&mut state, &mut main, &keymap, NavKey::Enter),
            Some(Step::Moved)
        );
        assert!(state.customize);
        assert_eq!(state.custom_highlight, Some(0), "Back");
        let lines = custom_lines(&state);
        assert_eq!(lines[0], CustomLine::Back);
        assert_eq!(lines[1], CustomLine::Heading(Section::Top));
        // Every entry that can be hidden once, "Settings" never, no "Show all again" yet.
        let toggles: Vec<&str> = lines
            .iter()
            .filter_map(|line| match line {
                CustomLine::Toggle(entry) => Some(entry.id),
                _ => None,
            })
            .collect();
        assert_eq!(toggles.len(), ENTRIES.len() - 1);
        assert!(!toggles.contains(&"settings.open"));
        assert!(!lines.contains(&CustomLine::ShowAll));
        // The headings follow the sections: each entry stands under its own.
        let mut current = None;
        for line in &lines {
            match line {
                CustomLine::Heading(section) => current = Some(*section),
                CustomLine::Toggle(entry) => assert_eq!(Some(section(entry.id)), current),
                _ => {}
            }
        }
        // Down to the first entry (Copy), Enter hides it: the app gets the message.
        navigate(&mut state, &mut main, &keymap, NavKey::Down);
        assert_eq!(
            navigate(&mut state, &mut main, &keymap, NavKey::Enter),
            Some(Step::Send(Message::ToggleHidden("edit.copy")))
        );
        // With something hidden "Show all again" is the last row; entries of a module that is
        // off are not offered.
        state.hidden = Hidden::from_ids(["edit.copy", "soc.decode"]);
        state.off = Hidden::from_ids(["soc.decode"]);
        let lines = custom_lines(&state);
        assert_eq!(lines.last(), Some(&CustomLine::ShowAll));
        assert!(!lines
            .iter()
            .any(|line| matches!(line, CustomLine::Toggle(entry) if entry.id == "soc.decode")));
        assert_eq!(custom_rows(&state).last(), Some(&Some(Message::ShowAll)));
        // Left goes back to the menu, with "Customize menu…" highlighted.
        navigate(&mut state, &mut main, &keymap, NavKey::Left);
        assert!(!state.customize);
        assert_eq!(
            main.and_then(|index| rows(&state, &keymap)[index]),
            Some(Target::Customize)
        );
        enter_customize(&mut state);
        navigate(&mut state, &mut main, &keymap, NavKey::Escape);
        assert!(!state.customize, "Escape goes back too");
        let _ = overlay(
            State {
                customize: true,
                ..state
            },
            &keymap,
            1.0,
            None,
            Labels::default(),
        );
    }

    #[test]
    fn the_highlighted_row_of_a_scrolled_card_is_scrolled_into_view() {
        let mut state = state(true);
        state.reset = Some(1);
        state.broadcast = Some((1, false));
        state.recording = Some((1, false));
        state.editor = Some((1, false));
        state.watch = Some((1, false));
        state.scrollback = Some(Scrollback {
            pane: 1,
            viewer: true,
            line: None,
        });
        let lines = group_lines(&state, &Keymap::default(), Group::Pane);
        let heights: Vec<_> = lines.iter().map(line_height).collect();
        let full: f32 = heights.iter().map(|(height, _)| height).sum();
        // A window that shows about half of the card.
        let shown = full / 2.0;
        let rows = heights.iter().filter(|(_, row)| *row).count();
        assert_eq!(
            scroll_offset(&heights, 0, shown),
            0.0,
            "the first row needs none"
        );
        assert!(
            (scroll_offset(&heights, rows - 1, shown) - (full - shown)).abs() < 0.01,
            "the last row shows at the end"
        );
        // Every row is inside the shown part after the scroll.
        let mut at = 0.0;
        let mut index = 0;
        for (height, row) in &heights {
            if *row {
                let offset = scroll_offset(&heights, index, shown);
                assert!(
                    at >= offset - 0.01 && at + height <= offset + shown + 0.01,
                    "row {index} at {at} is out of view at offset {offset}"
                );
                index += 1;
            }
            at += height;
        }
        // A card that fits needs none.
        assert_eq!(scroll_offset(&heights, rows - 1, full + 10.0), 0.0);
    }

    #[test]
    fn the_menu_builds_with_a_highlight_and_an_open_group() {
        let keymap = Keymap::default();
        let labels = Labels {
            plugins: vec!["CAMS: alarms".to_owned()],
            modules: Vec::new(),
            host: "web-api-07".to_owned(),
        };
        for highlight in [None, Some(0), Some(3), Some(9)] {
            for open in [None, Some(Group::Pane), Some(Group::Plugins)] {
                let state = State {
                    open,
                    sub_highlight: highlight,
                    host: Some((1, true)),
                    plugin_entries: 1,
                    plugin_host: 1,
                    ..state(false)
                };
                let _ = overlay(state, &keymap, 1.0, highlight, labels.clone());
            }
        }
    }

    #[test]
    fn an_open_group_stands_beside_the_menu() {
        let menu = Size::new(280.0, 300.0);
        let group = Size::new(280.0, 200.0);
        let window = Size::new(1100.0, 700.0);
        // Room on the right: beside it, level with the group's row.
        let corner = beside(Point::new(100.0, 50.0), menu, group, 150.0, window);
        assert!(corner.x >= 380.0 && corner.x < 390.0, "{corner:?}");
        assert_eq!(corner.y, 150.0 - menu_padding());
        // No room on the right: on the left side.
        let corner = beside(Point::new(700.0, 50.0), menu, group, 150.0, window);
        assert!(corner.x + group.width <= 700.0, "{corner:?}");
        // Near the bottom: shifted up into the window.
        let corner = beside(Point::new(100.0, 400.0), menu, group, 650.0, window);
        assert!(corner.y + group.height <= window.height, "{corner:?}");
    }

    fn rect(origin: Point, size: Size) -> iced::Rectangle {
        iced::Rectangle::new(origin, size)
    }

    /// Whether the cards of `arranged` lie inside `window` and do not overlap.
    fn check_arranged(arranged: Arranged, window: Size, what: &str) {
        let screen = iced::Rectangle::new(Point::ORIGIN, window);
        let cards: Vec<_> = [arranged.menu, arranged.group]
            .into_iter()
            .flatten()
            .map(|(origin, size)| rect(origin, size))
            .collect();
        assert!(!cards.is_empty(), "{what}: nothing is shown");
        for card in &cards {
            // A small margin for the float arithmetic.
            assert!(
                card.x >= -0.01
                    && card.y >= -0.01
                    && card.x + card.width <= screen.width + 0.01
                    && card.y + card.height <= screen.height + 0.01,
                "{what}: {card:?} leaves {window:?}"
            );
        }
        if let [menu, group] = cards[..] {
            assert!(
                menu.intersection(&group)
                    .is_none_or(|common| common.width < 0.01 || common.height < 0.01),
                "{what}: {menu:?} and {group:?} overlap"
            );
        }
    }

    #[test]
    fn no_card_overlaps_or_leaves_the_window() {
        let keymap = Keymap::default();
        // A menu with a host heading and every group: the tallest.
        let mut full = state(true);
        full.host = Some((1, true));
        full.broadcast = Some((7, false));
        let windows = [
            Size::new(1100.0, 700.0),
            Size::new(640.0, 360.0),
            Size::new(320.0, 240.0),
        ];
        for percent in [100, 150, 200] {
            dim::with_ui_scale(percent, || {
                for window in windows {
                    for group in Group::ALL {
                        let mut open = full.clone();
                        open.open = Some(group);
                        let lines = lines(&open, &keymap);
                        let group_lines = group_lines(&open, &keymap, group);
                        let size = lines_size(&lines);
                        let group_size = (!group_lines.is_empty()).then(|| {
                            (lines_size(&group_lines), top_of(&lines, Line::Group(group)))
                        });
                        // Right clicks all over the window, its corners and edges included.
                        for fx in [0.0, 0.2, 0.4, 0.5, 0.6, 0.8, 1.0] {
                            for fy in [0.0, 0.3, 0.5, 0.8, 1.0] {
                                let position = Point::new(window.width * fx, window.height * fy);
                                let arranged = arrange(position, size, group_size, window);
                                let what =
                                    format!("{group:?} at {position:?} in {window:?}, {percent} %");
                                check_arranged(arranged, window, &what);
                                assert_eq!(
                                    arranged.group.is_some(),
                                    group_size.is_some(),
                                    "{what}: the group is shown"
                                );
                                // The menu goes only where a group stands in its place.
                                assert!(arranged.menu.is_some() || arranged.group.is_some());
                            }
                        }
                    }
                }
            });
        }
    }

    #[test]
    fn a_window_with_room_for_both_keeps_them_side_by_side_and_a_narrow_one_shows_the_group_alone()
    {
        dim::with_ui_scale(100, || {
            let size = Size::new(280.0, 300.0);
            let group = Some((Size::new(280.0, 200.0), 40.0));
            // Room: both, the menu where the pointer is.
            let wide = arrange(
                Point::new(100.0, 50.0),
                size,
                group,
                Size::new(1100.0, 700.0),
            );
            assert!(wide.menu.is_some_and(|(origin, _)| origin.x == 100.0) && wide.group.is_some());
            // In the middle of a 640 px window neither side has room: the menu moves aside.
            let middle = arrange(
                Point::new(200.0, 50.0),
                size,
                group,
                Size::new(640.0, 360.0),
            );
            assert!(
                middle.menu.is_some() && middle.group.is_some(),
                "{middle:?}"
            );
            // Too narrow for two cards: the group takes the menu's place.
            let narrow = arrange(Point::new(20.0, 20.0), size, group, Size::new(400.0, 360.0));
            assert!(
                narrow.menu.is_none() && narrow.group.is_some(),
                "{narrow:?}"
            );
        });
    }

    #[test]
    fn copy_is_enabled_only_with_a_selection() {
        assert!(!entry(&items(false, &Keymap::default()), Action::Copy).enabled);
        assert!(entry(&items(true, &Keymap::default()), Action::Copy).enabled);
        // All other entries are always available.
        for action in [
            Action::Paste,
            Action::SelectAll,
            Action::Search,
            Action::SearchAllPanes,
            Action::SplitBelow,
            Action::SplitBeside,
            Action::RenamePane,
            Action::ClosePane,
            Action::OpenHostList,
            Action::OpenSnippets,
            Action::OpenSettings,
        ] {
            assert!(entry(&items(false, &Keymap::default()), action).enabled);
        }
    }

    #[test]
    fn entries_follow_the_specified_order_with_shortcuts() {
        let shape: Vec<_> = items(true, &Keymap::default())
            .iter()
            .map(|item| match item {
                Item::Entry(e) => format!("{} [{}]", e.label, e.shortcut),
                Item::Separator => "-".to_owned(),
            })
            .collect();
        assert_eq!(
            shape,
            [
                "Copy [Ctrl+Shift+C]",
                "Paste [Ctrl+Shift+V]",
                "Search [Ctrl+Shift+F]",
                "Search in all panes [Ctrl+Shift+G]",
                "-",
                "Split below [Ctrl+Shift+O]",
                "Split beside [Ctrl+Shift+E]",
                "-",
                "Rename pane [Ctrl+Shift+R]",
                "Close pane [Ctrl+Shift+W]",
                "Select all [Ctrl+Shift+A]",
                "-",
                "Open host list… [Ctrl+Shift+L]",
                "Snippets… [Ctrl+Shift+S]",
                "Settings [Ctrl+Comma]",
            ]
        );
    }

    #[test]
    fn shortcut_labels_follow_the_keymap() {
        let mut keymap = Keymap::default();
        keymap
            .set(
                Action::Copy,
                crate::keymap::Chord::parse("ctrl+alt+k").unwrap(),
            )
            .unwrap();
        assert_eq!(
            entry(&items(true, &keymap), Action::Copy).shortcut,
            "Ctrl+Alt+K"
        );
        assert_eq!(
            entry(&items(true, &keymap), Action::Paste).shortcut,
            "Ctrl+Shift+V"
        );
    }

    #[test]
    fn the_card_size_adds_rows_separators_headings_and_padding() {
        let lines = lines(&state(false), &Keymap::default());
        let size = lines_size(&lines);
        assert_eq!(size.width, menu_width());
        assert_eq!(
            size.height,
            7.0 * item_height() + 2.0 * separator_height() + 2.0 * menu_padding()
        );
        let with_host = State {
            host: Some((1, true)),
            ..state(false)
        };
        let added = super::size(&with_host, &Keymap::default()).height - size.height;
        let expected = heading_height() + 2.0 * item_height() + separator_height();
        assert!((added - expected).abs() < 0.01, "{added} != {expected}");
    }

    #[test]
    fn broadcast_entry_follows_the_pane_state() {
        let state = |broadcast| State {
            broadcast,
            ..State::at(Point::ORIGIN)
        };
        assert!(extras(&state(None)).is_empty());
        let exclude = extras(&state(Some((7, false))));
        assert_eq!(
            exclude,
            [Extra {
                label: "Exclude from broadcast",
                glyph: Glyph::Broadcast,
                message: Message::ToggleBroadcastPane(7)
            }]
        );
        let include = extras(&state(Some((7, true))));
        assert_eq!(include[0].label, "Include in broadcast");
    }

    #[test]
    fn recording_entry_starts_or_stops_and_comes_last() {
        let state = |recording, broadcast| State {
            broadcast,
            recording,
            ..State::at(Point::ORIGIN)
        };
        assert!(
            extras(&state(None, None)).is_empty(),
            "a pane without a process cannot be recorded"
        );
        let start = extras(&state(Some((4, false)), None));
        assert_eq!(
            start,
            [Extra {
                label: "Start evidence log",
                glyph: Glyph::List,
                message: Message::ToggleRecording(4)
            }]
        );
        let stop = extras(&state(Some((4, true)), Some((4, false))));
        let labels: Vec<_> = stop.iter().map(|extra| extra.label).collect();
        assert_eq!(labels, ["Exclude from broadcast", "Stop evidence log"]);
        assert_eq!(stop[1].message, Message::ToggleRecording(4));
        // The marker menu of a command block has no recording entry.
        let target = BlockRef { pane: 4, block: 1 };
        let block_menu = State {
            block: Some(target),
            block_only: true,
            copy_extras: None,
            ..state(Some((4, false)), None)
        };
        assert!(extras(&block_menu)
            .iter()
            .all(|extra| !extra.label.contains("evidence log")));
        // Both labels are translated.
        for label in ["Start evidence log", "Stop evidence log"] {
            assert_ne!(crate::i18n::tr_in(crate::i18n::Lang::De, label), label);
        }
    }

    #[test]
    fn editor_entry_turns_it_on_or_off_and_stays_out_of_block_menus() {
        let state = |editor, recording| State {
            editor,
            recording,
            ..State::at(Point::ORIGIN)
        };
        assert!(extras(&state(None, None)).is_empty());
        assert_eq!(
            extras(&state(Some((5, false)), None)),
            [Extra {
                label: "Turn on the input editor",
                glyph: Glyph::Prompt,
                message: Message::ToggleEditor(5)
            }]
        );
        let off = extras(&state(Some((5, true)), Some((5, false))));
        let labels: Vec<_> = off.iter().map(|extra| extra.label).collect();
        assert_eq!(labels[0], "Turn off the input editor", "{labels:?}");
        assert_eq!(extra_id(&off[0].message), Some("editor.toggle"));
        assert!(off[1..]
            .iter()
            .any(|extra| extra.message == Message::ToggleRecording(5)));
        let block_menu = State {
            block: Some(BlockRef { pane: 5, block: 1 }),
            block_only: true,
            ..state(Some((5, true)), None)
        };
        assert!(extras(&block_menu)
            .iter()
            .all(|extra| !matches!(extra.message, Message::ToggleEditor(_))));
        // Hidden with the others: the entry has its own id.
        let hidden = State {
            hidden: Hidden::from_ids(["editor.toggle"]),
            ..state(Some((5, false)), None)
        };
        assert!(hidden.hidden.hides("editor.toggle"));
        for label in [
            "Turn on the input editor",
            "Turn off the input editor",
            "Turn the input editor on or off",
        ] {
            assert_ne!(crate::i18n::tr_in(crate::i18n::Lang::De, label), label);
        }
    }

    #[test]
    fn block_entries_come_before_the_broadcast_entry() {
        let target = BlockRef { pane: 3, block: 11 };
        let state = State {
            broadcast: Some((3, false)),
            block: Some(target),
            block_output: true,
            ..State::at(Point::ORIGIN)
        };
        let labels: Vec<_> = extras(&state).iter().map(|extra| extra.label).collect();
        assert_eq!(
            labels,
            [
                "Copy command",
                "Copy output",
                "Copy as Markdown",
                "Copy block as evidence",
                "Add to case",
                "Select output",
                "Save output to a file",
                "Find IOCs in output",
                "Mark for comparison",
                "Create rule from this block",
                "Exclude from broadcast"
            ]
        );
        assert_eq!(
            extras(&state)[1].message,
            Message::Block(BlockOp::CopyOutput, target)
        );
        assert_eq!(
            extras(&state)[3].message,
            Message::Block(BlockOp::CopyEvidence, target)
        );
        assert_eq!(
            extras(&state)[4].message,
            Message::Block(BlockOp::AddToCase, target)
        );
        assert_eq!(
            extras(&state)[5].message,
            Message::Block(BlockOp::SelectOutput, target)
        );
        assert_eq!(
            extras(&state)[6].message,
            Message::Block(BlockOp::SaveOutput, target)
        );
        assert_eq!(
            extras(&state)[0].message,
            Message::Block(BlockOp::CopyCommand, target)
        );
    }

    #[test]
    fn the_exit_marker_menu_has_only_the_block_entries() {
        let target = BlockRef { pane: 3, block: 11 };
        let state = State {
            can_copy: true,
            broadcast: Some((3, false)),
            block: Some(target),
            block_only: true,
            block_output: true,
            ..State::at(Point::ORIGIN)
        };
        assert!(state_items(&state, &Keymap::default()).is_empty());
        let labels: Vec<_> = extras(&state).iter().map(|extra| extra.label).collect();
        assert_eq!(
            labels,
            [
                "Copy command",
                "Copy output",
                "Copy as Markdown",
                "Copy block as evidence",
                "Add to case",
                "Select output",
                "Save output to a file",
                "Find IOCs in output",
                "Mark for comparison",
                "Create rule from this block"
            ]
        );
        // One flat list: no groups, no separator, no "Customize menu…".
        let lines = lines(&state, &Keymap::default());
        assert_eq!(lines.len(), 10);
        assert!(lines.iter().all(|line| matches!(line, Line::Choice(_))));
        // "Run again" while the block's pane can take the command.
        let rerun = extras(&State {
            rerun: true,
            ..state
        });
        assert_eq!(
            rerun.get(rerun.len() - 2),
            Some(&Extra {
                label: "Run again",
                glyph: Glyph::Prompt,
                message: Message::Block(BlockOp::RunAgain, target)
            })
        );
        assert_eq!(
            rerun.last(),
            Some(&Extra {
                label: "Create rule from this block",
                glyph: Glyph::Rule,
                message: Message::Block(BlockOp::CreateRule, target)
            })
        );
        let full = State {
            block_only: false,
            copy_extras: None,
            ..state
        };
        assert_eq!(
            state_items(&full, &Keymap::default()).len(),
            items(true, &Keymap::default()).len()
        );
    }

    #[test]
    fn a_block_without_output_offers_no_output_entries() {
        let target = BlockRef { pane: 3, block: 11 };
        let state = State {
            block: Some(target),
            block_only: true,
            block_output: false,
            ..state(false)
        };
        let labels: Vec<_> = extras(&state).iter().map(|extra| extra.label).collect();
        assert_eq!(
            labels,
            [
                "Copy command",
                "Copy as Markdown",
                "Copy block as evidence",
                "Add to case",
                "Create rule from this block"
            ]
        );
    }

    #[test]
    fn the_scrollback_entries_follow_the_pane() {
        let scrollback = Scrollback {
            pane: 5,
            viewer: true,
            line: Some(-3),
        };
        let state = State {
            tunnels: None,
            scrollback: Some(scrollback),
            ..state(false)
        };
        assert_eq!(
            extras(&state),
            [
                Extra {
                    label: "Save scrollback to a file",
                    glyph: Glyph::Disk,
                    message: Message::SaveScrollback(5)
                },
                Extra {
                    label: "Open scrollback in a new pane",
                    glyph: Glyph::List,
                    message: Message::ViewScrollback(5)
                },
                Extra {
                    label: "Toggle bookmark",
                    glyph: Glyph::Pin,
                    message: Message::ToggleBookmark(5, Some(-3))
                },
            ]
        );
        // Without a viewer the scrollback cannot be opened; they come after the recording.
        let state = State {
            tunnels: None,
            scrollback: Some(Scrollback {
                viewer: false,
                line: None,
                ..scrollback
            }),
            recording: Some((5, false)),
            ..state
        };
        let labels: Vec<_> = extras(&state).iter().map(|extra| extra.label).collect();
        assert_eq!(
            labels,
            [
                "Start evidence log",
                "Save scrollback to a file",
                "Toggle bookmark"
            ]
        );
        assert_eq!(
            extras(&state).last().map(|extra| extra.message),
            Some(Message::ToggleBookmark(5, None))
        );
        // Not over a command block (its entries are there), nor in its exit marker's menu.
        for block_only in [false, true] {
            let over_block = State {
                block: Some(BlockRef { pane: 5, block: 1 }),
                block_only,
                ..state
            };
            assert!(extras(&over_block).iter().all(|extra| !matches!(
                extra.message,
                Message::SaveScrollback(_)
                    | Message::ViewScrollback(_)
                    | Message::ToggleBookmark(..)
            )));
        }
        for label in [
            "Save scrollback to a file",
            "Open scrollback in a new pane",
            "Toggle bookmark",
        ] {
            assert_ne!(crate::i18n::tr_in(crate::i18n::Lang::De, label), label);
        }
    }

    #[test]
    fn menu_stays_inside_the_window() {
        let menu = Size::new(280.0, 200.0);
        let window = Size::new(960.0, 600.0);
        // Enough room: exactly at the mouse position.
        assert_eq!(
            place(Point::new(100.0, 50.0), menu, window, edge_gap()),
            Point::new(100.0, 50.0)
        );
        // Too close to the right or bottom: shifted left or up, a small gap to the edge.
        let gap = edge_gap();
        assert!(gap > 0.0);
        assert_eq!(
            place(Point::new(900.0, 50.0), menu, window, edge_gap()),
            Point::new(680.0 - gap, 50.0)
        );
        assert_eq!(
            place(Point::new(100.0, 550.0), menu, window, edge_gap()),
            Point::new(100.0, 400.0 - gap)
        );
        assert_eq!(
            place(Point::new(959.0, 599.0), menu, window, edge_gap()),
            Point::new(680.0 - gap, 400.0 - gap)
        );
        // Window too small: never negative coordinates.
        assert_eq!(
            place(
                Point::new(10.0, 10.0),
                menu,
                Size::new(100.0, 100.0),
                edge_gap()
            ),
            Point::new(0.0, 0.0)
        );
    }

    #[test]
    fn a_card_taller_than_the_window_shrinks_to_it() {
        let card = Size::new(300.0, 728.0);
        let fit_in = |height| fit(card, Size::new(960.0, height), 0.0);
        let shown = fit_in(600.0);
        assert!(shown.height < 600.0 && shown.height > 500.0, "{shown:?}");
        assert_eq!(shown.width, 300.0);
        assert_eq!(fit_in(900.0), card);
        assert_eq!(fit_in(5.0).height, 0.0);
    }

    #[test]
    fn the_entry_table_is_complete_and_well_formed() {
        use crate::i18n::tests::has_german;
        use crate::i18n::{tr_in, Lang};
        assert!(ENTRIES.len() <= MAX_ENTRIES);
        let mut seen = std::collections::HashSet::new();
        for entry in ENTRIES {
            assert!(seen.insert(entry.id), "duplicate id {}", entry.id);
            assert!(crate::config::menu_id_ok(entry.id), "{}", entry.id);
            assert_eq!(
                entry.hideable,
                entry.id != "settings.open",
                "only Settings stays: {}",
                entry.id
            );
            // In the catalog (some words, like "Snippets…", are the same in German).
            assert!(has_german(entry.label), "{}", entry.id);
            if let Some(only) = entry.only {
                assert_ne!(tr_in(Lang::De, only), only, "{}", entry.id);
            }
            if entry.id.starts_with("blocks.") {
                assert_eq!(entry.place, Place::Block, "{}", entry.id);
            }
            // Every entry is a command of the registry (with the modules that are on).
            let mut keymap = Keymap::default();
            let _ = crate::modules::ModulesApp::open(None).apply(&mut keymap);
            assert!(
                keymap.ids().iter().any(|id| id.as_str() == entry.id),
                "{} is no command",
                entry.id
            );
        }
        // The list of hideable ids in the documentation names every one.
        let docs = include_str!("../docs/configuration.md");
        for entry in ENTRIES.iter().filter(|entry| entry.hideable) {
            assert!(docs.contains(&format!("| `{}` ", entry.id)), "{}", entry.id);
        }
        // Every regular entry has its line, under its action's id.
        for item in items(true, &Keymap::default()) {
            if let Item::Entry(entry) = item {
                let def = ENTRIES
                    .iter()
                    .find(|def| def.id == entry.action.id())
                    .expect("a line per regular entry");
                assert_eq!(def.elsewhere, Elsewhere::Shortcut(entry.action));
                assert_eq!(def.place, Place::Pane);
            }
        }
        // Every block operation and every extra has its line.
        let block = BlockRef { pane: 1, block: 2 };
        let ops = [
            BlockOp::CopyCommand,
            BlockOp::CopyOutput,
            BlockOp::SelectOutput,
            BlockOp::CopyBlock,
            BlockOp::CopyMarkdown,
            BlockOp::CopyEvidence,
            BlockOp::AddToCase,
            BlockOp::SaveOutput,
            BlockOp::RunAgain,
            BlockOp::CreateRule,
            BlockOp::OpenTable,
            BlockOp::MarkCompare,
            BlockOp::CompareMarked,
        ];
        let mut messages: Vec<Message> = ops.iter().map(|op| Message::Block(*op, block)).collect();
        messages.extend([
            Message::ToggleBroadcastPane(1),
            Message::ToggleRecording(1),
            Message::CopyMarkdown(1),
            Message::SaveScrollback(1),
            Message::ViewScrollback(1),
            Message::ToggleBookmark(1, None),
            Message::Tunnels(1),
            Message::DisconnectShared(1),
            Message::PluginCommands,
            Message::Vpn(1),
            Message::OpenLink(1),
            Message::CopyLink(1),
            Message::CopyIoc(1),
            Message::CopyIocDefanged(1),
            Message::SearchSelection(1),
            Message::HostSsh(1),
            Message::HostNote(1),
        ]);
        for message in messages {
            let id = extra_id(&message).expect("an id");
            assert!(ENTRIES.iter().any(|def| def.id == id), "{id}");
        }
        assert_eq!(extra_id(&Message::Close), None);
        assert_eq!(extra_id(&Message::OpenGroup(Group::Pane)), None);
        // Every section and group has a German heading.
        for place in Section::ORDER {
            assert!(has_german(place.title()), "{place:?}");
        }
        assert_eq!(extra_id(&Message::Choose(Action::Copy)), None);
    }

    #[test]
    fn entries_left_out_by_themselves_say_when_and_show_their_shortcut() {
        let find = |id: &str| ENTRIES.iter().find(|entry| entry.id == id).expect(id);
        // Left out in tunnel consoles, and with no program or a policy against evidence logs.
        assert_eq!(
            find("editor.toggle").only,
            Some("Not in SSH tunnel consoles")
        );
        assert_eq!(
            find("case.evidence.toggle").only,
            Some("Only while a program runs and evidence logs are allowed")
        );
        assert_eq!(
            find("case.evidence.toggle").elsewhere,
            Elsewhere::Palette("cmd:case.evidence.toggle")
        );
        assert!(is_hideable("case.evidence.toggle"));
        assert!(!is_hideable("settings.open"));
        assert!(!is_hideable("future.thing"));
    }

    #[test]
    fn hidden_ids_set_bits_for_known_hideable_entries_only() {
        let hidden = Hidden::from_ids([
            "pane.split.down",
            "blocks.run-again",
            "no.such",
            "settings.open",
        ]);
        assert!(hidden.hides("pane.split.down"));
        assert!(hidden.hides("blocks.run-again"));
        assert!(!hidden.hides("pane.split.right"));
        assert!(!hidden.hides("no.such"));
        assert!(!hidden.hides("settings.open"), "Settings cannot be hidden");
        assert_eq!(Hidden::from_ids(["settings.open", "x"]), Hidden::NONE);
        assert_eq!(Hidden::default(), Hidden::NONE);
        let all = Hidden::from_ids(ENTRIES.iter().map(|entry| entry.id));
        assert!(ENTRIES
            .iter()
            .all(|entry| all.hides(entry.id) == entry.hideable));
    }

    #[test]
    fn hidden_entries_leave_their_groups_and_empty_groups_go() {
        let keymap = Keymap::default();
        let full = state(true);
        let hidden = State {
            hidden: Hidden::from_ids(["pane.split.down", "pane.split.right"]),
            ..full
        };
        assert_eq!(
            group_shape(&hidden, Group::Pane),
            ["Rename pane", "Close pane", "Select all"]
        );
        assert_eq!(
            choices(&full, &keymap).len() - choices(&hidden, &keymap).len(),
            2
        );
        // A group whose entries are all hidden has no row.
        let no_search = State {
            hidden: Hidden::from_ids(["search.pane", "search.all"]),
            ..full
        };
        assert!(!shape(&no_search).contains(&"[Search]".to_owned()));
        // Everything hidden that can be: "Settings" and "Customize menu…", no separator.
        let all = State {
            hidden: Hidden::from_ids(ENTRIES.iter().map(|entry| entry.id)),
            broadcast: Some((1, false)),
            recording: Some((1, false)),
            ..full
        };
        assert_eq!(shape(&all), ["Settings", "Customize menu…"]);
        assert_eq!(
            choices(&all, &keymap),
            [Some(Message::Choose(Action::OpenSettings))]
        );
        let _ = overlay(all, &keymap, 1.0, Some(0), Labels::default());
    }

    #[test]
    fn entries_for_things_not_set_up_are_left_out() {
        let target = BlockRef { pane: 3, block: 11 };
        let block = State {
            block: Some(target),
            ..state(false)
        };
        // No snippets: "Snippets…" goes from the tools.
        let no_snippets = State {
            setup: Setup {
                no_snippets: true,
                ..Setup::default()
            },
            ..state(false)
        };
        assert_eq!(group_shape(&no_snippets, Group::Tools), ["Open host list…"]);
        // No rules: "Create rule from this block" goes, in the full and the marker menu.
        for block_only in [false, true] {
            let state = State {
                block_only,
                setup: Setup {
                    no_rules: true,
                    ..Setup::default()
                },
                ..block
            };
            assert!(extras(&state)
                .iter()
                .all(|extra| extra.message != Message::Block(BlockOp::CreateRule, target)));
            let with_rules = State {
                block_only,
                ..block
            };
            assert!(extras(&with_rules)
                .iter()
                .any(|extra| extra.message == Message::Block(BlockOp::CreateRule, target)));
        }
        // No plugin commands and no plugin entries: no plugins group.
        assert!(!shape(&state(false)).contains(&"[Plugins]".to_owned()));
        // A plugin with commands: "Plugin commands…" in the plugins group, never at a marker.
        let plugins = State {
            tunnels: Some(3),
            setup: Setup {
                plugin_commands: true,
                ..Setup::default()
            },
            ..state(false)
        };
        let labels: Vec<_> = extras(&plugins).iter().map(|extra| extra.label).collect();
        assert_eq!(labels, ["SSH tunnels…", "Plugin commands…"]);
        assert_eq!(extras(&plugins)[1].glyph, Glyph::Bolt);
        assert_eq!(group_shape(&plugins, Group::Plugins), ["Plugin commands…"]);
        let marker = State {
            block: Some(target),
            block_only: true,
            ..plugins
        };
        assert!(extras(&marker)
            .iter()
            .all(|extra| extra.message != Message::PluginCommands));
        // Hidden extras go through their ids.
        let hidden = State {
            hidden: Hidden::from_ids(["tunnels.list", "blocks.copy-command"]),
            block: Some(target),
            ..plugins
        };
        let labels: Vec<_> = extras(&hidden).iter().map(|extra| extra.label).collect();
        assert!(!labels.contains(&"SSH tunnels…") && !labels.contains(&"Copy command"));
        assert!(labels.contains(&"Plugin commands…") && labels.contains(&"Copy as Markdown"));
        assert_ne!(
            crate::i18n::tr_in(crate::i18n::Lang::De, "Plugin commands…"),
            "Plugin commands…"
        );
    }

    #[test]
    fn tidy_removes_leading_trailing_and_doubled_separators() {
        let entry = |action| {
            Item::Entry(Entry {
                action,
                label: "x",
                shortcut: String::new(),
                enabled: true,
            })
        };
        let (a, b) = (entry(Action::Copy), entry(Action::Paste));
        let sep = Item::Separator;
        for (input, expected) in [
            (vec![], vec![]),
            (vec![sep.clone()], vec![]),
            (vec![sep.clone(), sep.clone()], vec![]),
            (vec![a.clone()], vec![a.clone()]),
            (vec![sep.clone(), a.clone(), sep.clone()], vec![a.clone()]),
            (
                vec![a.clone(), sep.clone(), sep.clone(), b.clone()],
                vec![a.clone(), sep.clone(), b.clone()],
            ),
            (
                vec![a.clone(), sep.clone(), b.clone(), sep.clone(), sep.clone()],
                vec![a.clone(), sep.clone(), b.clone()],
            ),
        ] {
            assert_eq!(tidy(input.clone(), &Item::Separator), expected, "{input:?}");
        }
    }

    #[test]
    fn disconnect_shared_connection_only_for_a_shared_pane() {
        assert!(extras(&state(false))
            .iter()
            .all(|extra| !matches!(extra.message, Message::DisconnectShared(_))));
        let shared = State {
            tunnels: Some(4),
            shared: Some(4),
            ..state(false)
        };
        let labels: Vec<_> = extras(&shared).iter().map(|extra| extra.label).collect();
        assert_eq!(labels, ["SSH tunnels…", "Disconnect shared connection"]);
        assert_eq!(extras(&shared)[1].message, Message::DisconnectShared(4));
        // Not at a block's exit marker, and it can be hidden.
        let marker = State {
            block_only: true,
            ..shared
        };
        assert!(extras(&marker)
            .iter()
            .all(|extra| !matches!(extra.message, Message::DisconnectShared(_))));
        let hidden = State {
            hidden: Hidden::from_ids(["ssh.shared.disconnect"]),
            ..shared
        };
        assert_eq!(extras(&hidden).len(), 1);
        assert!(is_hideable("ssh.shared.disconnect"));
    }
}
