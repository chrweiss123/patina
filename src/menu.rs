// SPDX-License-Identifier: GPL-3.0-or-later
//! Context menu (right click) in the terminal pane: entries, state, positioning
//! at the window edge and rendering as an overlay above the main view.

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
        }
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
/// 4. the German label in its catalog.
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
        Message::Plugin(_) | Message::Module(_) => None,
    }
}

/// Removes leading, trailing and doubled separators.
fn tidy(items: Vec<Item>) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::with_capacity(items.len());
    for item in items {
        if item == Item::Separator && matches!(out.last(), None | Some(Item::Separator)) {
            continue;
        }
        out.push(item);
    }
    if out.last() == Some(&Item::Separator) {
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
    tidy(shown)
}

/// Height of the extra entries including the separator before them (if entries come before).
fn extras_height(extras: &[Extra], after_items: bool) -> f32 {
    if extras.is_empty() {
        return 0.0;
    }
    let separator = if after_items { separator_height() } else { 0.0 };
    separator + extras.len() as f32 * item_height()
}

/// The menu entries in display order; the shortcut texts come from the keymap.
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
        entry(Action::SelectAll, "Select all", true),
        entry(Action::Search, "Search", true),
        Item::Separator,
        entry(Action::SplitBelow, "Split below", true),
        entry(Action::SplitBeside, "Split beside", true),
        Item::Separator,
        entry(Action::RenamePane, "Rename pane", true),
        entry(Action::ClosePane, "Close pane", true),
        Item::Separator,
        entry(Action::OpenHostList, "Open host list…", true),
        entry(Action::OpenSnippets, "Snippets…", true),
        entry(Action::OpenSettings, "Settings", true),
    ]
}

/// Size of the menu in pixels (fixed width, height from the entries).
pub fn menu_size(items: &[Item]) -> Size {
    let content: f32 = items
        .iter()
        .map(|item| match item {
            Item::Entry(_) => item_height(),
            Item::Separator => separator_height(),
        })
        .sum();
    Size::new(menu_width(), content + 2.0 * menu_padding())
}

/// Size of the menu for `state`: its entries and the extra entries after them.
pub fn size(state: &State, keymap: &Keymap) -> Size {
    size_of(&state_items(state, keymap), &extras(state))
}

/// The size of a card with `items` and `extras`.
fn size_of(items: &[Item], extras: &[Extra]) -> Size {
    let mut size = menu_size(items);
    size.height += extras_height(extras, !items.is_empty());
    size
}

/// Top-left corner of the menu: at the mouse position, but shifted so it lies fully inside
/// the window with `gap` to its right and bottom edge (if the window is too small: 0 at the
/// edge).
fn place(position: Point, menu: Size, window: Size, gap: f32) -> Point {
    let x = position.x.min(window.width - menu.width - gap).max(0.0);
    let y = position.y.min(window.height - menu.height - gap).max(0.0);
    Point::new(x, y)
}

/// `size`, or less where the window is too small for a card with `gap` to its edges: the
/// height shrinks (the card scrolls), the width stays.
fn fit(size: Size, window: Size, gap: f32) -> Size {
    let room = (window.height - 2.0 * gap.max(edge_gap())).max(0.0);
    Size::new(size.width, size.height.min(room))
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
        let positioned = container(opaque(card(size)))
            .padding(Padding {
                top: origin.y,
                left: origin.x,
                right: 0.0,
                bottom: 0.0,
            })
            .width(Length::Fill)
            .height(Length::Fill);
        // Not `None` outside the card: the window below sees no pointer, so no tooltip of
        // its buttons opens over the menu.
        mouse_area(positioned)
            .on_press(close.clone())
            .on_right_press(close.clone())
            .interaction(iced::mouse::Interaction::Idle)
            .into()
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

/// The id of the scrollable of a menu that is taller than the window.
const SCROLL_ID: &str = "context-menu-scroll";

/// The scroll offset that puts row `index` (a position in [`choices`]) in the middle of the
/// shown part of the menu, as far as the content allows. Zero when the whole menu is shown.
fn scroll_offset_of(items: &[Item], extras: &[Extra], index: usize, shown: f32) -> f32 {
    let mut top = 0.0;
    let mut seen = 0;
    let mut row = None;
    for item in items {
        match item {
            Item::Entry(_) if seen == index => {
                row = Some(top);
                break;
            }
            Item::Entry(_) => {
                seen += 1;
                top += item_height();
            }
            Item::Separator => top += separator_height(),
        }
    }
    if row.is_none() && !extras.is_empty() {
        top += if items.is_empty() {
            0.0
        } else {
            separator_height()
        };
        row = Some(top + (index - seen).min(extras.len() - 1) as f32 * item_height());
    }
    let content = items_height(items) + extras_height(extras, !items.is_empty());
    let middle = row.unwrap_or(0.0) + item_height() / 2.0 - shown / 2.0;
    middle.clamp(0.0, (content - shown).max(0.0))
}

fn items_height(items: &[Item]) -> f32 {
    menu_size(items).height - 2.0 * menu_padding()
}

/// Scrolls the open menu so that the highlighted row `index` is in view: nothing to do when the
/// whole menu fits the window.
pub fn scroll_to_row<M: 'static>(
    state: &State,
    keymap: &Keymap,
    window: Size,
    index: usize,
) -> iced::Task<M> {
    let (items, extras) = (state_items(state, keymap), extras(state));
    let full = size_of(&items, &extras);
    let shown = fit(full, window, edge_gap());
    if shown.height >= full.height {
        return iced::Task::none();
    }
    let offset = scroll_offset_of(&items, &extras, index, shown.height - 2.0 * menu_padding());
    iced::widget::operation::scroll_to(
        iced::widget::Id::new(SCROLL_ID),
        iced::widget::operation::AbsoluteOffset {
            x: None,
            y: Some(offset),
        },
    )
}

/// What each selectable row sends, in display order (separators do not count); `None` for a
/// disabled entry. The keyboard highlight is an index into this list.
pub fn choices(state: &State, keymap: &Keymap) -> Vec<Option<Message>> {
    let entries = state_items(state, keymap)
        .into_iter()
        .filter_map(|item| match item {
            Item::Entry(entry) => Some(entry.enabled.then_some(Message::Choose(entry.action))),
            Item::Separator => None,
        });
    entries
        .chain(extras(state).into_iter().map(|extra| Some(extra.message)))
        .collect()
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

/// The menu as an overlay over the whole window; a click outside closes it.
/// `anim` is the appearance progress of the card (0..1); `highlight` the row the keyboard is on;
/// `plugins` the labels of the plugins' entries (`Message::Plugin`), `modules` those of the
/// entries modules brought (`Message::Module`).
pub fn overlay<'a>(
    state: State,
    keymap: &Keymap,
    anim: f32,
    highlight: Option<usize>,
    plugins: Vec<String>,
    modules: Vec<String>,
) -> Element<'a, Message> {
    let items = state_items(&state, keymap);
    let extras = extras(&state);
    let size = size_of(&items, &extras);
    anchored(
        state.position,
        size,
        edge_gap(),
        Message::Close,
        move |shown| {
            menu_widget(
                &items,
                &extras,
                &plugins,
                &modules,
                shown,
                shown.height < size.height,
                anim,
                highlight,
            )
        },
    )
}

/// The card of `items` and `extras`, drawn in `size` (`size_of` them, or less: then the rows
/// scroll, `scrolls`).
#[allow(
    clippy::too_many_arguments,
    reason = "one card: its rows, their sources, size, scrolling, fade and highlight"
)]
fn menu_widget<'a>(
    items: &[Item],
    extras: &[Extra],
    plugins: &[String],
    modules: &[String],
    size: Size,
    scrolls: bool,
    anim: f32,
    highlight: Option<usize>,
) -> Element<'a, Message> {
    let mut row_index = 0;
    let mut rows: Vec<Element<'a, Message>> = items
        .iter()
        .map(|item| match item {
            Item::Entry(entry) => {
                row_index += 1;
                entry_widget(entry.clone(), highlight == Some(row_index - 1))
            }
            Item::Separator => separator(),
        })
        .collect();
    if !extras.is_empty() {
        if !items.is_empty() {
            rows.push(separator());
        }
        for extra in extras {
            row_index += 1;
            rows.push(extra_widget(
                extra,
                plugins,
                modules,
                highlight == Some(row_index - 1),
            ));
        }
    }
    let rows: Element<'a, Message> = if scrolls {
        // Room for the scroll bar beside the shortcuts.
        iced::widget::scrollable(container(column(rows).spacing(0)).padding(Padding {
            right: 10.0,
            ..Padding::ZERO
        }))
        .id(iced::widget::Id::new(SCROLL_ID))
        .into()
    } else {
        column(rows).spacing(0).into()
    };
    overlay::card(rows, CardKind::Menu, anim)
        .padding(menu_padding())
        .width(Length::Fixed(size.width))
        .height(Length::Fixed(size.height))
        .into()
}

/// The icon of an entry.
fn glyph(action: Action) -> Glyph {
    match action {
        Action::Copy => Glyph::Copy,
        Action::Paste => Glyph::Paste,
        Action::SelectAll => Glyph::SelectAll,
        Action::Search => Glyph::Search,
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

fn entry_widget<'a>(entry: Entry, highlighted: bool) -> Element<'a, Message> {
    let danger = entry.action == Action::ClosePane;
    let on_press = entry.enabled.then_some(Message::Choose(entry.action));
    row_widget(
        glyph(entry.action),
        entry.label,
        &entry.shortcut,
        entry.enabled,
        danger,
        highlighted,
        on_press,
    )
}

fn extra_widget<'a>(
    extra: &Extra,
    plugins: &[String],
    modules: &[String],
    highlighted: bool,
) -> Element<'a, Message> {
    if let Message::Plugin(index) | Message::Module(index) = extra.message {
        let labels = if matches!(extra.message, Message::Plugin(_)) {
            plugins
        } else {
            modules
        };
        let label = labels.get(usize::from(index)).cloned().unwrap_or_default();
        return row_widget_text(
            extra.glyph,
            label,
            "",
            true,
            false,
            highlighted,
            Some(extra.message),
        );
    }
    row_widget(
        extra.glyph,
        extra.label,
        "",
        true,
        false,
        highlighted,
        Some(extra.message),
    )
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

    #[test]
    fn the_highlight_walks_the_enabled_rows_and_wraps() {
        let keymap = Keymap::default();
        let choices = choices(&state(false), &keymap);
        assert_eq!(choices.len(), 11, "all entries, separators do not count");
        assert!(choices[0].is_none(), "Copy is disabled without a selection");
        // Down from nothing: the first row that can be chosen; up from nothing: the last.
        assert_eq!(step_highlight(&choices, None, 1), Some(1));
        assert_eq!(step_highlight(&choices, None, -1), Some(10));
        assert_eq!(
            step_highlight(&choices, Some(10), 1),
            Some(1),
            "wraps past the disabled first row"
        );
        assert_eq!(step_highlight(&choices, Some(1), -1), Some(10));
        assert_eq!(step_highlight(&choices, Some(3), 1), Some(4));
        assert_eq!(edge_highlight(&choices, false), Some(1));
        assert_eq!(edge_highlight(&choices, true), Some(10));
        // With a selection Copy is the first row.
        let with_copy = super::choices(&state(true), &keymap);
        assert_eq!(step_highlight(&with_copy, None, 1), Some(0));
        assert_eq!(with_copy[0], Some(Message::Choose(Action::Copy)));
        assert_eq!(step_highlight::<Message>(&[], None, 1), None);
        assert_eq!(step_highlight::<Message>(&[None, None], Some(0), 1), None);
    }

    #[test]
    fn choices_include_the_extra_entries_after_the_regular_ones() {
        let keymap = Keymap::default();
        let mut state = state(true);
        state.broadcast = Some((7, false));
        let choices = choices(&state, &keymap);
        assert_eq!(choices.len(), 12);
        assert_eq!(choices[11], Some(Message::ToggleBroadcastPane(7)));
        state.block_only = true;
        assert_eq!(
            super::choices(&state, &keymap).len(),
            0,
            "the marker menu has only its block entries"
        );
    }

    #[test]
    fn the_highlighted_row_of_a_scrolled_menu_is_scrolled_into_view() {
        let items = items(true, &Keymap::default());
        let full = menu_size(&items).height - 2.0 * menu_padding();
        // A window that shows about half of the menu.
        let shown = full / 2.0;
        let rows = items
            .iter()
            .filter(|item| matches!(item, Item::Entry(_)))
            .count();
        let top = scroll_offset_of(&items, &[], 0, shown);
        let bottom = scroll_offset_of(&items, &[], rows - 1, shown);
        assert_eq!(top, 0.0, "the first row needs no scrolling");
        assert!(
            (bottom - (full - shown)).abs() < 0.01,
            "the last row shows at the end"
        );
        // Every row is inside the shown part after the scroll (top of the row ... its bottom).
        let mut at = 0.0;
        let mut index = 0;
        for item in &items {
            match item {
                Item::Separator => at += separator_height(),
                Item::Entry(_) => {
                    let offset = scroll_offset_of(&items, &[], index, shown);
                    assert!(
                        at >= offset - 0.01 && at + item_height() <= offset + shown + 0.01,
                        "row {index} at {at} is out of view at offset {offset}"
                    );
                    at += item_height();
                    index += 1;
                }
            }
        }
        // A menu that fits needs none.
        assert_eq!(scroll_offset_of(&items, &[], rows - 1, full + 10.0), 0.0);
    }

    #[test]
    fn the_menu_builds_with_a_highlight() {
        let keymap = Keymap::default();
        for highlight in [None, Some(0), Some(3), Some(9)] {
            let _ = overlay(
                state(false),
                &keymap,
                1.0,
                highlight,
                Vec::new(),
                Vec::new(),
            );
            let items = items(true, &keymap);
            let _ = menu_widget(
                &items,
                &[],
                &[],
                &[],
                size_of(&items, &[]),
                false,
                1.0,
                highlight,
            );
        }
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
                "Select all [Ctrl+Shift+A]",
                "Search [Ctrl+Shift+F]",
                "-",
                "Split below [Ctrl+Shift+O]",
                "Split beside [Ctrl+Shift+E]",
                "-",
                "Rename pane [Ctrl+Shift+R]",
                "Close pane [Ctrl+Shift+W]",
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
    fn menu_size_adds_items_separators_and_padding() {
        let size = menu_size(&items(true, &Keymap::default()));
        assert_eq!(size.width, menu_width());
        assert_eq!(
            size.height,
            11.0 * item_height() + 3.0 * separator_height() + 2.0 * menu_padding()
        );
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
        assert_eq!(
            extras_height(&include, true),
            separator_height() + item_height()
        );
        assert_eq!(extras_height(&[], true), 0.0);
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
        // No separator without entries before it.
        assert_eq!(extras_height(&extras(&state), false), 10.0 * item_height());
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

    /// The labels of the regular entries and the extras, `-` for a separator.
    fn shape(state: &State) -> Vec<String> {
        let keymap = Keymap::default();
        let mut shape: Vec<String> = state_items(state, &keymap)
            .iter()
            .map(|item| match item {
                Item::Entry(entry) => entry.label.to_owned(),
                Item::Separator => "-".to_owned(),
            })
            .collect();
        shape.extend(extras(state).iter().map(|extra| extra.label.to_owned()));
        shape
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
        ]);
        for message in messages {
            let id = extra_id(&message).expect("an id");
            assert!(ENTRIES.iter().any(|def| def.id == id), "{id}");
        }
        assert_eq!(extra_id(&Message::Close), None);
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
    fn hidden_regular_entries_leave_no_doubled_separator() {
        let keymap = Keymap::default();
        let full = state(true);
        let hidden = State {
            hidden: Hidden::from_ids(["pane.split.down", "pane.split.right"]),
            ..full
        };
        assert_eq!(
            shape(&hidden),
            [
                "Copy",
                "Paste",
                "Select all",
                "Search",
                "-",
                "Rename pane",
                "Close pane",
                "-",
                "Open host list…",
                "Snippets…",
                "Settings",
            ]
        );
        assert_eq!(
            size(&full, &keymap).height - size(&hidden, &keymap).height,
            2.0 * item_height() + separator_height()
        );
        assert_eq!(
            choices(&full, &keymap).len() - choices(&hidden, &keymap).len(),
            2
        );
        // The keyboard highlight walks the shown rows: "Rename pane" follows "Search".
        let rows = choices(&hidden, &keymap);
        assert_eq!(rows[4], Some(Message::Choose(Action::RenamePane)));
        assert_eq!(step_highlight(&rows, Some(3), 1), Some(4));
        // Everything hidden that can be: only "Settings", no separator.
        let all = State {
            hidden: Hidden::from_ids(ENTRIES.iter().map(|entry| entry.id)),
            broadcast: Some((1, false)),
            recording: Some((1, false)),
            ..full
        };
        assert_eq!(shape(&all), ["Settings"]);
        assert_eq!(
            choices(&all, &keymap),
            [Some(Message::Choose(Action::OpenSettings))]
        );
        let _ = overlay(all, &keymap, 1.0, Some(0), Vec::new(), Vec::new());
    }

    #[test]
    fn entries_for_things_not_set_up_are_left_out() {
        let target = BlockRef { pane: 3, block: 11 };
        let block = State {
            block: Some(target),
            ..state(false)
        };
        // No snippets: "Snippets…" goes, its separator stays where it belongs.
        let no_snippets = State {
            setup: Setup {
                no_snippets: true,
                ..Setup::default()
            },
            ..state(false)
        };
        let labels = shape(&no_snippets);
        assert!(!labels.contains(&"Snippets…".to_owned()), "{labels:?}");
        assert_eq!(labels.last().map(String::as_str), Some("Settings"));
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
        // A plugin with commands: "Plugin commands…" after "SSH tunnels…", never at a marker.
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
            assert_eq!(tidy(input.clone()), expected, "{input:?}");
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
