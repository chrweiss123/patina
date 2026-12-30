// SPDX-License-Identifier: GPL-3.0-or-later
//! The settings dialog: a modal panel over the whole window with a category
//! list on the left and one page per category on the right.
//!
//! The dialog never changes the application state itself. Every control emits
//! `Message::Set(Change)`; `State::update` turns that into the complete new
//! `Settings`, which the application feeds into its single entry point
//! `Message::SettingsChanged` (limits the values, saves, applies).
//!
//! Plug-in contract for a page with its own state (the shortcut editor): keep
//! the page state in `State`, add its messages to `Message`, and let it emit
//! `Message::Set(Change::Keys(..))` for the result; see `settings_pages::keys`.
//! The "Hosts & Broadcast" page (`settings_hosts`) works the same way; its free
//! text fields are applied after a pause in typing, when the page is left and
//! when the dialog closes (`State::finish`).

use crate::present_view::{text, text_input};
use std::collections::BTreeSet;
use std::path::Path;

use iced::keyboard::{Key, Modifiers};
use iced::widget::{
    button, column, container, mouse_area, responsive, row, scrollable, space, stack,
};
use iced::{
    mouse, Alignment, Background, Border, Element, Length, Point, Rectangle, Size, Subscription,
    Task,
};

use crate::config::{
    CursorShapeSetting, DialogPlace, GroupLayout, LanguageSetting, SchemeSetting, Settings,
    MAX_FONT_SIZE, MAX_SCROLLBACK_LINES, MIN_FONT_SIZE,
};
use crate::focus::{self, Effect, Scope, Spec};
use crate::fonts;
use crate::i18n::{fill, tr};
use crate::icons::{self, Glyph};
use crate::keymap::Keymap;
use crate::overlay::{self, CardKind, Place};
use crate::settings_editor;
use crate::settings_extras;
use crate::settings_hosts;
use crate::settings_index;
use crate::settings_keys;
use crate::settings_layouts;
use crate::settings_library;
use crate::settings_meter;
use crate::settings_pages;
use crate::settings_plugins;
use crate::settings_policy;
use crate::settings_profiles;
use crate::settings_rights;
use crate::settings_rules;
use crate::settings_secrets;
use crate::settings_selections;
use crate::settings_snippets;
use crate::settings_transfer;
use crate::settings_tunnels;
use crate::settings_vpn;
use crate::settings_workspaces;
use crate::theme::{self, dim, ButtonKind};
use crate::tip;
use crate::update_check::ManualCheck;

/// Id of the scrollable around a page.
pub(crate) const PAGE_SCROLL: &str = "settings-page";
/// The category list, which scrolls in a low window or at a large interface size.
const SIDEBAR_SCROLL: &str = "settings-sidebar";
/// The id of the search field at the top of the sidebar.
pub const SEARCH_FIELD: &str = "settings-search";
/// The focus stop of the search field: the first of the dialog.
pub const SEARCH_STOP: usize = 0;
/// The focus stops of the sidebar: the search field, then the categories.
pub const SIDEBAR_STOPS: usize = 1 + Section::ALL.len();

/// Preferred height of the panel (design 5); the width is `dim::settings_width`.
/// The panel shrinks with the window.
const PANEL_HEIGHT: f32 = 620.0;
/// Space kept free around the panel.
const PANEL_MARGIN: f32 = 16.0;
/// The smallest panel (design pixels) a drag leaves; a smaller window makes it smaller still.
const MIN_PANEL: Size = Size::new(640.0, 420.0);

/// Preferred size of the panel.
fn preferred_size() -> Size {
    Size::new(dim::settings_width(), dim::scaled(PANEL_HEIGHT))
}

/// The pages, in the order of the sidebar's sections (see [`Section`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Category {
    General,
    Layouts,
    Appearance,
    Meter,
    Terminal,
    Profiles,
    Keys,
    Hosts,
    Tunnels,
    Vpn,
    /// Remote access: paired devices, relays, sharing (see `remote/`).
    Remote,
    /// Presentation mode and the AI classification levels.
    Privacy,
    /// Patina Secrets: the vault (see `settings_secrets.rs`).
    Secrets,
    Policy,
    /// The answers to the rights questions and the audit log (see `settings_rights.rs`).
    Rights,
    Snippets,
    Rules,
    Extras,
    /// Team libraries (see `settings_library.rs`).
    Library,
    /// The AI assistant (see `settings_ai.rs`).
    Ai,
    Plugins,
    /// Program-wide options for experts: one instance, the log level, software rendering.
    System,
    Transfer,
}

impl Category {
    pub const ALL: [Category; 23] = [
        Category::General,
        Category::Layouts,
        Category::Appearance,
        Category::Meter,
        Category::Terminal,
        Category::Profiles,
        Category::Keys,
        Category::Hosts,
        Category::Tunnels,
        Category::Vpn,
        Category::Remote,
        Category::Privacy,
        Category::Secrets,
        Category::Policy,
        Category::Rights,
        Category::Snippets,
        Category::Rules,
        Category::Extras,
        Category::Library,
        Category::Ai,
        Category::Plugins,
        Category::System,
        Category::Transfer,
    ];

    /// English name of the page (the translation key).
    pub const fn english_label(self) -> &'static str {
        match self {
            Category::General => "General",
            Category::Appearance => "Appearance",
            Category::Terminal => "Terminal",
            Category::Meter => "Performance meter",
            Category::Profiles => "Profiles",
            Category::Snippets => "Snippets",
            Category::Layouts => "Layouts",
            Category::Hosts => "Hosts & Broadcast",
            Category::Tunnels => "Tunnels",
            Category::Vpn => "VPN",
            Category::Remote => "Remote access",
            Category::Privacy => "Privacy",
            Category::Secrets => "Secrets",
            Category::Extras => "Extras",
            Category::Keys => "Keyboard shortcuts",
            Category::Rules => "Rules",
            Category::Library => "Team library",
            Category::Plugins => "Plugins",
            Category::Ai => "AI assistant",
            Category::System => "System",
            Category::Transfer => "Export & Import",
            Category::Policy => "Policy",
            Category::Rights => "Rights",
        }
    }

    /// Name of the page (its tab, and where a search hit is).
    pub fn label(self) -> &'static str {
        tr(self.english_label())
    }

    /// The section of the sidebar the page belongs to.
    pub fn section(self) -> Section {
        Section::ALL
            .into_iter()
            .find(|section| section.pages().contains(&self))
            .unwrap_or(Section::General)
    }
}

/// The sections of the sidebar. A section with more than one page shows them as tabs above
/// the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    General,
    Appearance,
    Terminal,
    Connections,
    Security,
    Tools,
    Plugins,
    Advanced,
}

impl Section {
    pub const ALL: [Section; 8] = [
        Section::General,
        Section::Appearance,
        Section::Terminal,
        Section::Connections,
        Section::Security,
        Section::Tools,
        Section::Plugins,
        Section::Advanced,
    ];

    pub fn label(self) -> &'static str {
        tr(match self {
            Section::General => "General",
            Section::Appearance => "Appearance",
            Section::Terminal => "Terminal",
            Section::Connections => "Connections",
            Section::Security => "Security & privacy",
            Section::Tools => "Tools",
            Section::Plugins => "Plugins",
            Section::Advanced => "Advanced",
        })
    }

    /// The pages of the section, in the order of their tabs (the first opens).
    pub const fn pages(self) -> &'static [Category] {
        match self {
            Section::General => &[Category::General, Category::Layouts],
            Section::Appearance => &[Category::Appearance, Category::Meter],
            Section::Terminal => &[Category::Terminal, Category::Profiles, Category::Keys],
            Section::Connections => &[
                Category::Hosts,
                Category::Tunnels,
                Category::Vpn,
                Category::Remote,
            ],
            Section::Security => &[
                Category::Privacy,
                Category::Secrets,
                Category::Policy,
                Category::Rights,
            ],
            Section::Tools => &[
                Category::Snippets,
                Category::Rules,
                Category::Extras,
                Category::Library,
                Category::Ai,
            ],
            Section::Plugins => &[Category::Plugins],
            Section::Advanced => &[Category::System, Category::Transfer],
        }
    }

    /// The icon in the sidebar.
    pub fn glyph(self) -> Glyph {
        match self {
            Section::General => Glyph::Clock,
            Section::Appearance => Glyph::Palette,
            Section::Terminal => Glyph::Prompt,
            Section::Connections => Glyph::Server,
            Section::Security => Glyph::Shield,
            Section::Tools => Glyph::Sparkle,
            Section::Plugins => Glyph::Bolt,
            Section::Advanced => Glyph::Gear,
        }
    }
}

/// What a drag with the mouse does to the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    /// The title moves the panel.
    Move,
    /// An edge or the corner resizes it.
    Resize { right: bool, bottom: bool },
}

impl Drag {
    /// The mouse cursor while it goes on.
    fn interaction(self) -> mouse::Interaction {
        match self {
            Drag::Move => mouse::Interaction::Grabbing,
            Drag::Resize {
                right: true,
                bottom: true,
            } => mouse::Interaction::ResizingDiagonallyDown,
            Drag::Resize { right: true, .. } => mouse::Interaction::ResizingHorizontally,
            Drag::Resize { .. } => mouse::Interaction::ResizingVertically,
        }
    }
}

/// A drag in progress: what it does, where the panel was, and the first cursor position.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Dragging {
    kind: Drag,
    start: DialogPlace,
    from: Option<Point>,
}

/// One change of one setting, as emitted by a control.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Language(LanguageSetting),
    LogLevel(crate::config::LogLevelSetting),
    CheckUpdates(bool),
    RestoreSession(bool),
    PersistentSessions(bool),
    SingleInstance(bool),
    /// The dropdown window's height and width, in percent of the screen.
    DropdownHeight(u32),
    DropdownWidth(u32),
    DropdownScreen(crate::config::DropdownScreen),
    DropdownOnTop(bool),
    DropdownHideOnUnfocus(bool),
    Animations(bool),
    Scheme(SchemeSetting),
    FontFamily(Option<String>),
    FontSize(f32),
    /// Letter combinations as the font's ligatures.
    Ligatures(bool),
    /// Interface size in percent.
    UiScale(u32),
    /// Opacity of the terminal area in percent.
    Opacity(u32),
    /// Blur behind a see-through window.
    Blur(bool),
    /// Draw without the graphics card (after a restart).
    SoftwareRendering(bool),
    CursorShape(CursorShapeSetting),
    CursorBlink(bool),
    ScrollbackLines(u32),
    CopyOnSelect(bool),
    /// The keys for clicking a link.
    LinkModifier(crate::config::LinkModifier),
    /// Minutes copies stay in the clipboard history (0: none).
    ClipboardHistory(u32),
    /// Programs may show images (kitty graphics, Sixel) ...
    Images(bool),
    /// ... also in ssh panes.
    ImagesSsh(bool),
    /// Programs may ask for the kitty keyboard protocol.
    KittyKeyboard(bool),
    /// The prompt's `user@host` in bold colour and in the pane's header row.
    HighlightUserHost(bool),
    /// Log highlighting in panes whose profile has no value of its own.
    LogHighlight(bool),
    /// IOC marks in the output.
    MarkIocs(bool),
    /// Git info in the header row of local panes.
    GitInfo(bool),
    /// The file browser follows the focused pane's folder.
    FilesFollow(bool),
    CsvFormulaGuard(bool),
    TimeHover(bool),
    ShellIntegration(bool),
    /// New panes start with the input editor.
    EditorEnabled(bool),
    /// Show the newest matching command grey after the cursor.
    EditorSuggestions(bool),
    /// Where the input history is kept.
    EditorHistory(crate::config::HistoryMode),
    /// Commands kept per host in the input history.
    EditorHistoryMax(u32),
    NotifyEnabled(bool),
    /// Also a desktop notification.
    NotifyDesktop(bool),
    /// Seconds a command must run to notify.
    NotifyAfterSecs(u32),
    /// Watch coding agents in panes (see `agents.rs`).
    NotifyAgents(bool),
    /// Seconds of silence after which an agent counts as waiting (0: never).
    NotifyAgentQuietSecs(u32),
    /// Folder for recordings (empty: the default).
    RecordingFolder(String),
    /// Days old recordings are kept (0: forever).
    RecordingKeepDays(u32),
    /// Host patterns that start the evidence log by themselves (empty: never).
    RecordingAutoHosts(String),
    /// A redaction category ticked by default (export, "Copy block as evidence") or not.
    RecordingRedact(crate::evidence::redact::Category, bool),
    /// The own redaction patterns.
    RecordingRedactPatterns(Vec<String>),
    /// A category presentation mode masks, or not.
    PresentationMask(crate::evidence::redact::Category, bool),
    HostsSshConfig(bool),
    HostsLists(bool),
    HostsHistory(bool),
    HostsTeleport(bool),
    HostsPerTab(u32),
    HostsLayout(GroupLayout),
    HostsKeepEnded(bool),
    // Shared ssh connections
    HostsShare(bool),
    /// A `[checks]` setting (see `settings_checks.rs`).
    Checks(crate::settings_checks::ChecksChange),
    /// The keep time of an unused shared connection, in seconds.
    HostsShareKeep(u32),
    /// The host patterns that never share.
    HostsShareExcept(String),
    BroadcastGroupsDefault(bool),
    LivePattern(String),
    ConfirmCommands(Vec<String>),
    /// Keep the broadcast history in a file too.
    BroadcastHistoryFile(bool),
    /// Compare the outputs of broadcast input-line commands.
    BroadcastCompareOutputs(bool),
    /// Replaces all shortcut overrides (action ID → chord).
    Keys(std::collections::BTreeMap<String, String>),
    /// The colour scheme of the profile at this index of the list (`None`: the global one).
    ProfileScheme(usize, Option<SchemeSetting>),
    /// "Send Enter" of the snippet at this index of the list.
    SnippetEnter(usize, bool),
    /// "Local panes" in the scope of the snippet at this index of the list.
    SnippetLocal(usize, bool),
    /// What the first window opens at start.
    OnStart(crate::config::OnStart),
    /// One on/off extra.
    Extra(settings_extras::ExtraFlag, bool),
    /// How a double click finds the ends of a word.
    WordBoundaries(crate::extras::WordBoundaries),
    /// How much the panes without the focus are dimmed, in percent.
    DimStrength(u32),
    /// The master switch of the plugins.
    PluginsEnabled(bool),
    /// Hide the context menu entry `id` (see `menu::ENTRIES`) or show it again.
    MenuHidden {
        id: &'static str,
        hidden: bool,
    },
    /// Show every context menu entry again.
    MenuShowAll,
    /// The semantic search on or off.
    SearchEnabled(bool),
    /// The AI provider (its id) that makes the semantic search's embeddings.
    SearchProvider(String),
    /// The semantic search's embedding model.
    SearchModel(String),
}

impl Change {
    /// The settings with this change made (values are limited by the caller).
    pub fn applied_to(self, current: &Settings) -> Settings {
        let mut settings = current.clone();
        match self {
            Change::Language(value) => settings.general.language = value,
            Change::LogLevel(value) => settings.general.log_level = value,
            Change::CheckUpdates(value) => settings.general.check_updates = value,
            Change::RestoreSession(value) => settings.general.restore_session = value,
            Change::PersistentSessions(value) => settings.general.persistent_sessions = value,
            Change::SingleInstance(value) => settings.general.single_instance = value,
            Change::DropdownHeight(value) => settings.dropdown.height = value,
            Change::DropdownWidth(value) => settings.dropdown.width = value,
            Change::DropdownScreen(value) => settings.dropdown.screen = value,
            Change::DropdownOnTop(value) => settings.dropdown.always_on_top = value,
            Change::DropdownHideOnUnfocus(value) => settings.dropdown.hide_on_unfocus = value,
            Change::Animations(value) => settings.general.animations = value,
            Change::Scheme(value) => settings.appearance.scheme = value,
            Change::FontFamily(value) => settings.appearance.font_family = value,
            Change::FontSize(value) => settings.appearance.font_size = value,
            Change::Ligatures(value) => settings.appearance.ligatures = value,
            Change::UiScale(value) => settings.appearance.ui_scale = value,
            Change::CursorShape(value) => settings.terminal.cursor_shape = value,
            Change::CursorBlink(value) => settings.terminal.cursor_blink = value,
            Change::ScrollbackLines(value) => settings.terminal.scrollback_lines = value,
            Change::CopyOnSelect(value) => settings.terminal.copy_on_select = value,
            Change::LinkModifier(value) => settings.terminal.link_modifier = value,
            Change::ClipboardHistory(value) => settings.terminal.clipboard_history_minutes = value,
            Change::Opacity(value) => settings.appearance.background_opacity = value,
            Change::Blur(value) => settings.appearance.blur = value,
            Change::SoftwareRendering(value) => settings.appearance.software_rendering = value,
            Change::Images(value) => settings.terminal.images = value,
            Change::ImagesSsh(value) => settings.terminal.images_ssh = value,
            Change::KittyKeyboard(value) => settings.terminal.kitty_keyboard = value,
            Change::HighlightUserHost(value) => settings.terminal.highlight_user_host = value,
            Change::LogHighlight(value) => settings.terminal.log_highlight = value,
            Change::MarkIocs(value) => settings.terminal.mark_iocs = value,
            Change::GitInfo(value) => settings.terminal.git_info = value,
            Change::FilesFollow(value) => settings.terminal.files_follow = value,
            Change::CsvFormulaGuard(value) => settings.terminal.csv_formula_guard = value,
            Change::TimeHover(value) => settings.terminal.time_hover = value,
            Change::ShellIntegration(value) => settings.shell.integration = value,
            Change::EditorEnabled(value) => settings.editor.enabled = value,
            Change::EditorSuggestions(value) => settings.editor.suggestions = value,
            Change::EditorHistory(value) => settings.editor.history = value,
            Change::EditorHistoryMax(value) => settings.editor.history_max = value,
            Change::NotifyEnabled(value) => settings.notifications.enabled = value,
            Change::NotifyDesktop(value) => settings.notifications.desktop = value,
            Change::NotifyAfterSecs(value) => settings.notifications.finished_after_secs = value,
            Change::NotifyAgents(value) => settings.notifications.agents = value,
            Change::NotifyAgentQuietSecs(value) => {
                settings.notifications.agent_quiet_secs = value;
            }
            Change::RecordingFolder(value) => settings.recording.folder = value,
            Change::RecordingKeepDays(value) => settings.recording.keep_days = value,
            Change::RecordingAutoHosts(value) => settings.recording.auto_hosts = value,
            Change::RecordingRedact(category, on) => {
                let mut ticked = std::mem::take(&mut settings.recording.redact);
                ticked.retain(|known| *known != category);
                if on {
                    ticked.push(category);
                }
                settings.recording.redact = crate::evidence::redact::Category::ALL
                    .into_iter()
                    .filter(|known| ticked.contains(known))
                    .collect();
            }
            Change::RecordingRedactPatterns(value) => settings.recording.redact_patterns = value,
            Change::PresentationMask(category, on) => {
                settings.presentation.mask = crate::present_settings::ticked(
                    std::mem::take(&mut settings.presentation.mask),
                    category,
                    on,
                );
            }
            Change::HostsSshConfig(value) => settings.hosts.ssh_config = value,
            Change::HostsLists(value) => settings.hosts.lists = value,
            Change::HostsHistory(value) => settings.hosts.history = value,
            Change::HostsTeleport(value) => settings.hosts.teleport = value,
            Change::HostsPerTab(value) => settings.hosts.per_tab = value,
            Change::HostsLayout(value) => settings.hosts.layout = value,
            Change::HostsKeepEnded(value) => settings.hosts.keep_ended_connections = value,
            // Shared ssh connections
            Change::HostsShare(value) => settings.hosts.share_connections = value,
            Change::Checks(change) => change.apply(&mut settings.checks),
            Change::HostsShareKeep(value) => settings.hosts.share_keep_seconds = value,
            Change::HostsShareExcept(value) => settings.hosts.share_except = value,
            Change::BroadcastGroupsDefault(value) => settings.broadcast.groups_default = value,
            Change::LivePattern(value) => settings.broadcast.live_pattern = value,
            Change::ConfirmCommands(value) => settings.broadcast.confirm_commands = value,
            Change::BroadcastHistoryFile(value) => settings.broadcast.history_file = value,
            Change::BroadcastCompareOutputs(value) => settings.broadcast.compare_outputs = value,
            Change::Keys(value) => {
                // Ids of other versions stay for the version that knows them (like
                // `[menu] hidden`); the page only ever sends ids of this version.
                let foreign: Vec<(String, String)> = settings
                    .keys
                    .iter()
                    .filter(|(id, _)| crate::keymap::Action::from_id(id).is_none())
                    .map(|(id, chord)| (id.clone(), chord.clone()))
                    .collect();
                settings.keys = value;
                settings.keys.extend(foreign);
            }
            Change::ProfileScheme(index, value) => {
                if let Some(profile) = settings.profiles.list.get_mut(index) {
                    profile.scheme = value;
                }
            }
            Change::SnippetEnter(index, value) => {
                if let Some(snippet) = settings.snippets.list.get_mut(index) {
                    snippet.enter = value;
                }
            }
            Change::SnippetLocal(index, value) => {
                if let Some(snippet) = settings.snippets.list.get_mut(index) {
                    snippet.scope.local = value;
                }
            }
            Change::OnStart(value) => settings.general.on_start = value,
            Change::Extra(flag, on) => flag.set(&mut settings.extras, on),
            Change::WordBoundaries(value) => settings.extras.word_boundaries = value,
            Change::DimStrength(value) => settings.extras.dim_strength = value,
            Change::PluginsEnabled(value) => settings.plugins.enabled = value,
            Change::MenuHidden { id, hidden } => {
                let list = &mut settings.menu.hidden;
                let known = list.iter().any(|entry| entry == id);
                if hidden && !known {
                    list.push(id.to_owned());
                } else if !hidden {
                    list.retain(|entry| entry != id);
                }
            }
            // Ids of other versions (and "settings.open") stay for the version that knows them.
            Change::MenuShowAll => settings
                .menu
                .hidden
                .retain(|id| !crate::menu::is_hideable(id)),
            Change::SearchEnabled(value) => settings.search.enabled = value,
            Change::SearchProvider(value) => settings.search.provider = value,
            Change::SearchModel(value) => settings.search.model = value,
        }
        settings.clamped()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// "×", a click on the backdrop.
    Close,
    Select(Category),
    /// Enter was pressed in a text field: nothing to do, but the field keeps the key
    /// (it must not reach the keyboard focus of the dialog).
    FieldSubmitted,
    /// The text field with this id has the keyboard focus (after a click into it): the ring
    /// moves there, so the keys belong to the field.
    FieldFocused(iced::widget::Id),
    /// After a click no text field has the keyboard focus (a field the cursor was in lost it).
    FieldBlurred,
    /// A control changed a setting.
    Set(Change),
    /// "Check for updates now" on the General page.
    CheckUpdatesNow,
    /// "Show evidence logs…" on the Terminal page.
    ShowEvidenceLogs,
    /// "Check again" in the tool check of the System page.
    CheckTools,
    /// Put this text on the clipboard (the tool check's install command).
    CopyText(String),
    /// Text typed into the font size field.
    FontSizeInput(String),
    /// Text typed into the scrollback field.
    ScrollbackInput(String),
    /// Text typed into the interface size field; it applies on Enter or when the field is left.
    UiScaleInput(String),
    /// Enter in the interface size field.
    UiScaleSubmit,
    /// A message of the shortcut editor page.
    Keys(settings_keys::Msg),
    /// A message of the "Hosts & Broadcast" page.
    Hosts(settings_hosts::Msg),
    /// A message of the "Tunnels" page.
    Tunnels(settings_tunnels::Msg),
    /// A message of the "VPN" page.
    Vpn(settings_vpn::Msg),
    /// A message of the "Secrets" page.
    Secrets(settings_secrets::Msg),
    /// A message of the "Sharing" section of the "Remote access" page.
    Sharing(crate::remote::share::settings::Msg),
    /// A message of the "Remote access" page (its devices sections).
    RemoteDevices(crate::remote::devices::page::Msg),
    /// A message of the "Remote access" page (its relay sections).
    RemotePaths(crate::remote::paths::page::Msg),
    /// A message of the "Team library" page.
    Library(settings_library::Msg),
    /// A message of the "Rights" page.
    Rights(settings_rights::Msg),
    /// A message of the "Profiles" page.
    Profiles(settings_profiles::Msg),
    /// A message of the "Snippets" page.
    Snippets(settings_snippets::Msg),
    /// A message of the "Layouts" page.
    Layouts(settings_layouts::Msg),
    /// A message of the "Workspaces" section on the "Layouts" page.
    Workspaces(settings_workspaces::Msg),
    /// A message of the "Performance meter" page.
    Meter(settings_meter::Msg),
    /// A message of the "Extras" page.
    Extras(settings_extras::Msg),
    /// A message of the "Rules" page.
    Rules(settings_rules::Msg),
    /// A message of the "Plugins" page.
    Plugins(settings_plugins::Msg),
    /// A message of the "AI assistant" page.
    Ai(crate::settings_ai::Msg),
    /// A message of the "Semantic search" section of the "AI assistant" page.
    Search(crate::settings_search::Msg),
    /// A message of the broadcast sections of the "Hosts & Broadcast" page (saved selections).
    Selections(settings_selections::Msg),
    /// A message of the "Input editor" section of the "Terminal" page (its history).
    Editor(settings_editor::Msg),
    /// A message of the "Export & Import" page.
    Transfer(settings_transfer::Msg),
    /// The header of a page's "Advanced" block: open or close it.
    ToggleAdvanced(Category),
    /// Text typed into the search field of the sidebar.
    SearchInput(String),
    /// Enter in the search field: the first hit opens.
    SearchSubmit,
    /// A search hit (an index into `settings_index::ENTRIES`) was chosen.
    SearchOpen(usize),
    /// "Reset" of a changed option: its config key goes back to the default.
    Reset(&'static str),
    /// The mouse went down on the title (move) or an edge (resize).
    DragStart(Drag),
    /// The mouse moved during a drag: where, in a window of this size.
    DragMove(Point, Size),
    /// The mouse button went up (or the cursor left the window): the place is kept.
    DragEnd,
    /// A double click on the title: preferred size, centred.
    ResetPlace,
}

/// What the application has to do after a dialog message.
#[derive(Clone, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "a short-lived return value, never stored or collected"
)]
pub enum Outcome {
    Nothing,
    Close,
    /// Feed these settings into `Message::SettingsChanged`.
    Apply(Settings),
    /// "Check for updates now": the application runs one check and shows its result here.
    CheckUpdates,
    /// "Show evidence logs…": the dialog closes and the card "Evidence logs" opens.
    EvidenceLogs,
    /// Put this text on the clipboard.
    Copy(String),
    /// Something for the rules only the application can do (resume automatic, clear the log).
    Rules(settings_rules::Request),
    /// Something for the plugins (installing, removing, rights): files and the runtime are the
    /// application's.
    Plugins(settings_plugins::Request),
    /// Something for the AI assistant (its file, the keyring, requests are the application's).
    Ai(crate::settings_ai::Request),
    /// Something for the broadcast (the saved selections changed): its file is the
    /// application's.
    Broadcast(settings_selections::Request),
    /// Something for the input history (deleting): its file is the application's.
    Editor(settings_editor::Request),
    /// Something for the export or import (the files are the application's).
    Transfer(settings_transfer::Request),
    /// "Delete search index…" was confirmed (the index is the application's).
    DeleteSearchIndex,
    /// Something for the VPN profiles (their file and keys are the application's).
    Vpn(settings_vpn::Request),
    /// Something for the vault (it is the application's).
    Secrets(settings_secrets::Request),
    /// Something for the paired devices (the registry is the application's).
    RemoteDevices(crate::remote::devices::page::Request),
    /// Something for the relays and the direct path (`relays.toml` is the application's).
    RemotePaths(crate::remote::paths::page::Request),
    /// Something for the team libraries (their clones and state are the application's).
    Library(settings_library::Request),
}

/// Text typed into the number fields that has not (yet) become a valid value.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Edits {
    pub font_size: Option<String>,
    pub scrollback: Option<String>,
    /// Typed into the interface size field and not applied yet (Enter or leaving the field does).
    pub ui_scale: Option<String>,
}

/// The id of the interface size field (keyboard focus, leaving the field).
pub const UI_SCALE_FIELD: &str = "ui-scale";

pub struct State {
    pub category: Category,
    /// The keyboard focus (which control the ring is on).
    pub focus: focus::Ring,
    pub edits: Edits,
    /// Installed monospace fonts (read when the dialog opens).
    pub fonts: settings_pages::FontList,
    /// What the environment says about some settings (read when the dialog opens).
    env: settings_pages::Environment,
    /// State of the shortcut editor page (capture mode, last error).
    pub keys: settings_keys::State,
    /// State of the "Hosts & Broadcast" page (text being edited, host lists, history).
    pub hosts: settings_hosts::State,
    /// State of the "Tunnels" page (the selected tunnel, text being edited).
    pub tunnels: settings_tunnels::State,
    /// State of the "Profiles" page (the selected profile, text being edited).
    pub profiles: settings_profiles::State,
    /// State of the "Snippets" page (the selected snippet, text being edited).
    pub snippets: settings_snippets::State,
    /// State of the "Layouts" page (the selected layout, its name being edited).
    pub layouts: settings_layouts::State,
    /// State of the "Workspaces" section on the "Layouts" page.
    pub workspaces: settings_workspaces::State,
    /// State of the "Performance meter" page (text being edited, what the machine has).
    pub meter: settings_meter::State,
    /// State of the "Extras" page (the word separators being typed).
    pub extras: settings_extras::State,
    /// State of the "Rules" page (the form, the dry run, what the application shows).
    pub rules: settings_rules::State,
    /// State of the "Plugins" page (the path typed, the review, what the application shows).
    pub plugins: settings_plugins::State,
    /// State of the "AI assistant" page (the form; the application fills in what it shows).
    pub ai: crate::settings_ai::State,
    /// State of the "Semantic search" section of the "AI assistant" page.
    pub semsearch: crate::settings_search::State,
    /// State of the broadcast sections of the "Hosts & Broadcast" page (saved selections; the
    /// application fills in its list).
    pub selections: settings_selections::State,
    /// State of the "Input editor" section of the "Terminal" page (the history's hosts; the
    /// application fills them in).
    pub editor: settings_editor::State,
    /// State of the "Export & Import" page (the areas and paths, what the application shows).
    pub transfer: settings_transfer::State,
    pub vpn: settings_vpn::State,
    /// The "Secrets" page (what the application shows of the vault, the forms).
    pub secrets: settings_secrets::State,
    pub sharing: crate::remote::share::settings::State,
    /// The devices sections of the "Remote access" page (what the application shows).
    pub remote_devices: crate::remote::devices::page::State,
    /// The relay sections of the "Remote access" page.
    pub remote_paths: crate::remote::paths::page::State,
    pub library: settings_library::State,
    /// The last tool check of the System page (`None`: not checked since the dialog opened).
    pub tools: Option<crate::toolcheck::Report>,
    /// A list box to scroll (its id and offset) because its selection moved out of view.
    reveal: Option<(&'static str, f32)>,
    /// The pages whose "Advanced" block is open (all closed at every opening of the dialog).
    pub advanced: BTreeSet<Category>,
    /// Parts of the page to scroll into view, in this order, after the last message.
    scroll_to: Vec<&'static str>,
    /// The text in the search field; from `settings_index::MIN_QUERY_CHARS` characters on
    /// the page area shows the hits instead of the page.
    pub search: String,
    /// The hits of `search` (indices into `settings_index::ENTRIES`), best first.
    hits: Vec<usize>,
    /// The chosen hit, highlighted on its page until the next change.
    target: Option<usize>,
    /// A drag of the panel in progress.
    dragging: Option<Dragging>,
    /// The panel's place during a drag (saved when it ends).
    place: Option<DialogPlace>,
}

impl State {
    pub fn new() -> Self {
        Self::with_hosts(settings_hosts::State::new())
    }

    /// A dialog whose hosts page uses the given state (tests: temporary files).
    pub fn with_hosts(hosts: settings_hosts::State) -> Self {
        Self {
            category: Category::General,
            // The category list (after the search field) has the focus first; the ring shows
            // after the first key.
            focus: focus::Ring::starting_at(SEARCH_STOP + 1),
            edits: Edits::default(),
            fonts: settings_pages::FontList::new(crate::fonts::installed_monospace()),
            env: settings_pages::Environment::read(),
            keys: settings_keys::State::default(),
            hosts,
            tunnels: settings_tunnels::State::new(),
            profiles: settings_profiles::State::new(),
            snippets: settings_snippets::State::new(),
            layouts: settings_layouts::State::new(),
            workspaces: settings_workspaces::State::new(),
            meter: settings_meter::State::new(),
            extras: settings_extras::State::default(),
            rules: settings_rules::State::default(),
            plugins: settings_plugins::State::default(),
            ai: crate::settings_ai::State::default(),
            semsearch: crate::settings_search::State::default(),
            selections: settings_selections::State::default(),
            editor: settings_editor::State::default(),
            transfer: settings_transfer::State::default(),
            vpn: settings_vpn::State::default(),
            secrets: settings_secrets::State::default(),
            sharing: crate::remote::share::settings::State::default(),
            remote_devices: crate::remote::devices::page::State::default(),
            remote_paths: crate::remote::paths::page::State::default(),
            library: settings_library::State::default(),
            tools: None,
            reveal: None,
            advanced: BTreeSet::new(),
            scroll_to: Vec::new(),
            search: String::new(),
            hits: Vec::new(),
            target: None,
            dragging: None,
            place: None,
        }
    }

    /// The settings with the text edits of the pages that are still pending (the hosts page's,
    /// then the profiles page's, the snippets page's and the layouts page's), if any.
    fn flush_pending(&mut self, current: &Settings) -> Option<Settings> {
        /// One flush on top of the previous ones: it sees their result, the latest one wins.
        fn step(
            out: &mut Option<Settings>,
            current: &Settings,
            flush: impl FnOnce(&Settings) -> Option<Settings>,
        ) {
            if let Some(next) = flush(out.as_ref().unwrap_or(current)) {
                *out = Some(next);
            }
        }
        let mut out = None;
        step(&mut out, current, |s| self.hosts.flush(s));
        step(&mut out, current, |s| self.profiles.flush(s));
        step(&mut out, current, |s| self.snippets.flush(s));
        step(&mut out, current, |s| self.layouts.flush(s));
        step(&mut out, current, |s| self.workspaces.flush(s));
        step(&mut out, current, |s| self.tunnels.flush(s));
        step(&mut out, current, |s| self.meter.flush(s));
        step(&mut out, current, |s| self.extras.flush(s));
        step(&mut out, current, |s| self.sharing.flush(s));
        step(&mut out, current, |s| self.commit_ui_scale(s));
        out
    }

    /// Applies the number typed into the interface size field, if any: the settings with it, or
    /// `None` when nothing was typed, the value is unchanged or the text is no valid size (the
    /// field then shows the old value again).
    fn commit_ui_scale(&mut self, current: &Settings) -> Option<Settings> {
        let percent = parse_ui_scale(&self.edits.ui_scale.take()?)?;
        (percent != current.appearance.ui_scale)
            .then(|| Change::UiScale(percent).applied_to(current))
    }

    /// Is slot `index` of the last view the interface size field?
    fn is_ui_scale_field(index: Option<usize>, slots: &[focus::Slot]) -> bool {
        let field = iced::widget::Id::from(UI_SCALE_FIELD);
        index
            .and_then(|index| slots.get(index))
            .is_some_and(|slot| slot.text.as_ref() == Some(&field))
    }

    pub fn update(&mut self, message: Message, current: &Settings, keymap: &Keymap) -> Outcome {
        // The highlight of a search hit lasts until the next change (focus moves keep it).
        if !matches!(
            message,
            Message::FieldFocused(_)
                | Message::FieldBlurred
                | Message::FieldSubmitted
                | Message::ToggleAdvanced(_)
                // The tunnel page's hosts arrive on their own after it opened.
                | Message::Tunnels(settings_tunnels::Msg::Hosts(_))
        ) {
            self.target = None;
        }
        match message {
            Message::Close => Outcome::Close,
            Message::FieldSubmitted => Outcome::Nothing,
            Message::CheckUpdatesNow => Outcome::CheckUpdates,
            Message::ShowEvidenceLogs => Outcome::EvidenceLogs,
            Message::CheckTools => {
                self.tools = Some(crate::toolcheck::check_now());
                Outcome::Nothing
            }
            Message::CopyText(text) => Outcome::Copy(text),
            Message::FieldFocused(id) => {
                let slots = focus::slots(Scope::Settings);
                if let Some(index) = slots
                    .iter()
                    .position(|slot| slot.text.as_ref() == Some(&id))
                {
                    self.focus.set(index, &slots);
                }
                // Another field got the focus: the interface size field was left.
                let left = (id != iced::widget::Id::from(UI_SCALE_FIELD))
                    .then(|| self.commit_ui_scale(current))
                    .flatten();
                left.map_or(Outcome::Nothing, Outcome::Apply)
            }
            Message::FieldBlurred => {
                // The click left the field: the keys belong to the dialog again.
                self.focus.leave_text();
                self.commit_ui_scale(current)
                    .map_or(Outcome::Nothing, Outcome::Apply)
            }
            Message::UiScaleSubmit => self
                .commit_ui_scale(current)
                .map_or(Outcome::Nothing, Outcome::Apply),
            Message::UiScaleInput(text) => {
                self.edits.ui_scale = Some(text);
                Outcome::Nothing
            }
            Message::Select(category) => {
                // Choosing a page ends a search.
                self.clear_search();
                // Leaving a page applies its pending text edits.
                let flushed = self.flush_pending(current);
                // The page that is shown already stays as it is (an unsaved editor, the selected entry).
                let changed = category != self.category;
                // The controls of the new page are others; only a move within the section list
                // or the tabs of one section keeps the ring.
                let section = self.category.section();
                let tabs = if category.section() == section {
                    section.pages().len()
                } else {
                    0
                };
                if changed
                    && self
                        .focus
                        .current()
                        .is_none_or(|index| index >= SIDEBAR_STOPS + tabs)
                {
                    self.focus.reset();
                }
                self.category = category;
                // The tool check looks again each time its page is chosen (the palette, too).
                if category == Category::System {
                    self.tools = Some(crate::toolcheck::check_now());
                }
                if changed {
                    // Leaving the shortcut page ends a running key capture.
                    self.keys = settings_keys::State::default();
                    let base = flushed.as_ref().unwrap_or(current);
                    match category {
                        Category::Hosts => {
                            self.hosts.open(base);
                            self.selections.reopen();
                        }
                        // Its evidence log rows are fields of the hosts page's state.
                        Category::Terminal => self.hosts.open(base),
                        Category::Profiles => self.profiles.open(base),
                        Category::Snippets => self.snippets.open(base),
                        Category::Layouts => {
                            self.layouts.open(base);
                            self.workspaces.open(base);
                        }
                        Category::Tunnels => self.tunnels.open(base),
                        Category::Meter => self.meter.open(base),
                        Category::Extras => self.extras.open(),
                        Category::Rules => self.rules.open(base),
                        Category::Transfer => self.transfer.open(self.hosts.lists_path()),
                        _ => {}
                    }
                }
                flushed.map_or(Outcome::Nothing, Outcome::Apply)
            }
            Message::Set(change) => {
                // A button or zoom changed the value: the typed text is obsolete.
                match change {
                    Change::FontSize(_) => self.edits.font_size = None,
                    Change::ScrollbackLines(_) => self.edits.scrollback = None,
                    Change::UiScale(_) => self.edits.ui_scale = None,
                    Change::HostsPerTab(_) => self.hosts.clear_edits(),
                    _ => {}
                }
                // Pending text edits go along, so this change does not undo them.
                let base = self.flush_pending(current);
                Outcome::Apply(change.applied_to(base.as_ref().unwrap_or(current)))
            }
            Message::Hosts(msg) => self
                .hosts
                .update(msg, current)
                .map_or(Outcome::Nothing, Outcome::Apply),
            Message::Profiles(msg) => self
                .profiles
                .update(msg, current)
                .map_or(Outcome::Nothing, Outcome::Apply),
            Message::Snippets(msg) => {
                let before = (self.snippets.selected, current.snippets.list.len());
                let applied = self.snippets.update(msg, current);
                let count = applied.as_ref().unwrap_or(current).snippets.list.len();
                // Only a selection that moved scrolls the box, not a scroll by the user.
                if (self.snippets.selected, count) != before {
                    self.reveal = self.snippets.reveal(count);
                }
                applied.map_or(Outcome::Nothing, Outcome::Apply)
            }
            Message::Layouts(msg) => {
                let before = (self.layouts.selected, current.layouts.list.len());
                let applied = self.layouts.update(msg, current);
                let count = applied.as_ref().unwrap_or(current).layouts.list.len();
                if (self.layouts.selected, count) != before {
                    self.reveal = self.layouts.reveal(count);
                }
                applied.map_or(Outcome::Nothing, Outcome::Apply)
            }
            Message::Workspaces(msg) => {
                let before = (self.workspaces.selected, current.workspaces.list.len());
                let applied = self.workspaces.update(msg, current);
                let count = applied.as_ref().unwrap_or(current).workspaces.list.len();
                if (self.workspaces.selected, count) != before {
                    self.reveal = self.workspaces.reveal(count);
                }
                applied.map_or(Outcome::Nothing, Outcome::Apply)
            }
            Message::Tunnels(msg) => {
                let before = (self.tunnels.selected, current.tunnels.list.len());
                let applied = self.tunnels.update(msg, current);
                let count = applied.as_ref().unwrap_or(current).tunnels.list.len();
                if (self.tunnels.selected, count) != before {
                    self.reveal = self.tunnels.reveal(count);
                }
                applied.map_or(Outcome::Nothing, Outcome::Apply)
            }
            Message::Meter(msg) => self
                .meter
                .update(msg, current)
                .map_or(Outcome::Nothing, Outcome::Apply),
            Message::Sharing(msg) => self
                .sharing
                .update(msg, current)
                .map_or(Outcome::Nothing, Outcome::Apply),
            Message::Extras(msg) => self
                .extras
                .update(msg, current)
                .map_or(Outcome::Nothing, Outcome::Apply),
            Message::Selections(msg) => self
                .selections
                .update(msg)
                .map_or(Outcome::Nothing, Outcome::Broadcast),
            Message::Editor(msg) => self
                .editor
                .update(msg)
                .map_or(Outcome::Nothing, Outcome::Editor),
            Message::Rules(msg) => match self.rules.update(msg, current) {
                None => Outcome::Nothing,
                Some(settings_rules::Out::Apply(settings)) => Outcome::Apply(*settings),
                Some(settings_rules::Out::Request(request)) => Outcome::Rules(request),
            },
            Message::Plugins(msg) => self
                .plugins
                .update(msg)
                .map_or(Outcome::Nothing, Outcome::Plugins),
            Message::Ai(msg) => self.ai.update(msg).map_or(Outcome::Nothing, Outcome::Ai),
            Message::Search(msg) => {
                if self.semsearch.update(msg) {
                    Outcome::DeleteSearchIndex
                } else {
                    Outcome::Nothing
                }
            }
            Message::Transfer(msg) => self
                .transfer
                .update(msg)
                .map_or(Outcome::Nothing, Outcome::Transfer),
            Message::Vpn(msg) => self.vpn.update(msg).map_or(Outcome::Nothing, Outcome::Vpn),
            Message::Secrets(msg) => self
                .secrets
                .update(msg)
                .map_or(Outcome::Nothing, Outcome::Secrets),
            Message::RemoteDevices(msg) => self
                .remote_devices
                .update(msg)
                .map_or(Outcome::Nothing, Outcome::RemoteDevices),
            Message::RemotePaths(msg) => self
                .remote_paths
                .update(msg)
                .map_or(Outcome::Nothing, Outcome::RemotePaths),
            Message::Rights(msg) => {
                settings_rights::update(msg);
                Outcome::Nothing
            }
            Message::Library(msg) => self
                .library
                .update(msg)
                .map_or(Outcome::Nothing, Outcome::Library),
            Message::SearchInput(text) => {
                self.hits = settings_index::search(&text, |feature| self.ready(feature));
                self.search = text;
                Outcome::Nothing
            }
            Message::DragStart(kind) => {
                self.dragging = Some(Dragging {
                    kind,
                    start: self.place.unwrap_or(current.general.settings_dialog),
                    from: None,
                });
                Outcome::Nothing
            }
            Message::DragMove(at, window) => {
                if let Some(drag) = &mut self.dragging {
                    // The press itself carries no position: the first move is the anchor.
                    match drag.from {
                        None => drag.from = Some(at),
                        Some(from) => {
                            self.place = Some(dragged(drag.kind, drag.start, at - from, window));
                        }
                    }
                }
                Outcome::Nothing
            }
            Message::DragEnd => {
                self.dragging = None;
                match self.place.take() {
                    Some(place) if place != current.general.settings_dialog => {
                        let mut settings = current.clone();
                        settings.general.settings_dialog = place;
                        Outcome::Apply(settings)
                    }
                    _ => Outcome::Nothing,
                }
            }
            Message::ResetPlace => {
                self.dragging = None;
                self.place = None;
                let mut settings = current.clone();
                settings.general.settings_dialog = DialogPlace::default();
                Outcome::Apply(settings)
            }
            Message::Reset(key) => {
                let base = self.flush_pending(current);
                let reset = settings_index::reset(base.as_ref().unwrap_or(current), key);
                if let Some(reset) = &reset {
                    // The typed numbers and texts would show the old value.
                    self.clear_edits();
                    self.hosts.settings_reloaded(reset);
                    self.meter.settings_reloaded(reset);
                    self.focus_control_of_reset(key);
                }
                reset.or(base).map_or(Outcome::Nothing, Outcome::Apply)
            }
            Message::SearchSubmit => match self.hits.first() {
                Some(&first) => self.update(Message::SearchOpen(first), current, keymap),
                None => Outcome::Nothing,
            },
            Message::SearchOpen(index) => {
                let Some(entry) = settings_index::ENTRIES.get(index) else {
                    return Outcome::Nothing;
                };
                let outcome = self.update(Message::Select(entry.page), current, keymap);
                // The hit replaced the page's controls: the ring starts again (Enter must not
                // press whatever control took the hit's place).
                self.focus.reset();
                // A plugin's page or the rule editor would hide the row: back to the list (an
                // edited rule stays, with a note).
                if entry.anchor != settings_index::Anchor::Page {
                    match entry.page {
                        Category::Plugins => self.plugins.show_list(),
                        Category::Rules => self.rules.leave_unchanged_editor(current),
                        _ => {}
                    }
                }
                if entry.advanced {
                    self.advanced.insert(entry.page);
                }
                self.target = Some(index);
                self.scroll_to = match entry.anchor {
                    settings_index::Anchor::Page => Vec::new(),
                    _ => vec![settings_pages::SEARCH_TARGET_ID],
                };
                outcome
            }
            Message::ToggleAdvanced(page) => {
                if !self.advanced.remove(&page) {
                    self.advanced.insert(page);
                    // The block, then its header: the new rows come into view below the header.
                    self.scroll_to = vec![
                        settings_pages::ADVANCED_ID,
                        settings_pages::ADVANCED_HEADER_ID,
                    ];
                }
                Outcome::Nothing
            }
            Message::FontSizeInput(text) => {
                let parsed = parse_font_size(&text);
                self.edits.font_size = Some(text);
                parsed.map_or(Outcome::Nothing, |size| {
                    Outcome::Apply(Change::FontSize(size).applied_to(current))
                })
            }
            Message::Keys(msg) => settings_keys::update(&mut self.keys, msg, keymap)
                .map_or(Outcome::Nothing, |keys| {
                    Outcome::Apply(Change::Keys(keys).applied_to(current))
                }),
            Message::ScrollbackInput(text) => {
                let parsed = parse_scrollback(&text);
                self.edits.scrollback = Some(text);
                parsed.map_or(Outcome::Nothing, |lines| {
                    Outcome::Apply(Change::ScrollbackLines(lines).applied_to(current))
                })
            }
        }
    }

    /// The list box to scroll after the last message (its id and offset), once.
    pub fn take_reveal(&mut self) -> Option<(&'static str, f32)> {
        self.reveal.take()
    }

    /// The keyboard pressed "Reset" of `key`: the button goes away, so the focus moves to the
    /// row's control before it (not to the control of the next row, which a second Enter
    /// would then work).
    fn focus_control_of_reset(&mut self, key: &'static str) {
        let Some(index) = self.focus.shown() else {
            return;
        };
        if focus::press::<Message>(Scope::Settings, index) != Some(Message::Reset(key)) {
            return;
        }
        let slots = focus::slots(Scope::Settings);
        if let Some(control) = focus::next_stop(&slots, Some(index), false) {
            self.focus.set(control, &slots);
            // Shown on a text field, not entered: Enter does nothing there.
            self.focus.leave_text();
        }
    }

    /// A drag of the panel ends without being saved (the dialog moved to another window, whose
    /// pointer positions would move it from the old one's).
    pub fn stop_drag(&mut self) {
        self.dragging = None;
        self.place = None;
    }

    /// A drag of the panel is in progress.
    #[cfg(test)]
    pub fn dragging(&self) -> bool {
        self.dragging.is_some()
    }

    /// Whether `feature` is set up, so its options show.
    pub fn ready(&self, feature: settings_index::Feature) -> bool {
        match feature {
            settings_index::Feature::AiProvider => !self.ai.data.config.providers.is_empty(),
        }
    }

    /// The rows of the shown page that differ from the default and can be reset, by their
    /// label as shown.
    fn changed_rows(&self, settings: &Settings) -> Vec<(String, &'static str)> {
        let changed = settings_index::changed_keys(settings);
        settings_index::ENTRIES
            .iter()
            // A keyed entry is always a row of its own (`settings_index` tests).
            .filter(|entry| entry.page == self.category)
            .filter_map(|entry| {
                let key = entry.key?;
                (changed.contains(key) && settings_index::resettable(key))
                    .then(|| (tr(entry.label).to_owned(), key))
            })
            .collect()
    }

    /// Whether the page area shows the hits of a search instead of the page.
    fn searching(&self) -> bool {
        self.search.trim().chars().count() >= settings_index::MIN_QUERY_CHARS
    }

    /// Empties the search field (and the hits).
    fn clear_search(&mut self) {
        self.search.clear();
        self.hits.clear();
    }

    /// Whether a key is Ctrl+F, the dialog's own key for its search field.
    pub fn is_search_chord(key: &Key, modifiers: Modifiers) -> bool {
        modifiers == Modifiers::CTRL
            && matches!(key, Key::Character(c) if c.as_str().eq_ignore_ascii_case("f"))
    }

    /// Ctrl+F: the keyboard focus moves to the search field (the application moves iced's
    /// focus there).
    pub fn focus_search(&mut self) {
        let slots = focus::slots(Scope::Settings);
        self.focus.set(SEARCH_STOP, &slots);
    }

    /// The parts of the page to scroll into view after the last message, in order, once.
    pub fn take_scroll_to(&mut self) -> Vec<&'static str> {
        std::mem::take(&mut self.scroll_to)
    }

    /// Forgets typed text, e.g. after the value changed from outside (config file).
    pub fn clear_edits(&mut self) {
        self.edits = Edits::default();
        self.hosts.clear_edits();
    }

    /// Zoom changed the font size: the text typed into the font size field is obsolete. Other
    /// typed values (the interface size) stay.
    pub fn font_size_changed(&mut self) {
        self.edits.font_size = None;
    }

    /// Escape left a text field (the field took the key itself): the keys belong to the dialog
    /// again, and a number typed into the interface size field is given up.
    pub fn leave_field(&mut self) {
        self.focus.leave_text();
        self.edits.ui_scale = None;
    }

    /// The config file was reloaded: forget typed numbers and show the new
    /// values in the text fields that are not being edited.
    pub fn settings_reloaded(&mut self, settings: &Settings) {
        self.clear_edits();
        self.hosts.settings_reloaded(settings);
        self.profiles.settings_reloaded(settings);
        self.snippets.settings_reloaded(settings);
        self.layouts.settings_reloaded(settings);
        self.workspaces.settings_reloaded(settings);
        self.tunnels.settings_reloaded(settings);
        self.meter.settings_reloaded(settings);
        self.extras.settings_reloaded();
        self.rules.settings_reloaded(settings);
    }

    /// The dialog closes: the settings with the edits that are still pending, if any.
    pub fn finish(&mut self, current: &Settings) -> Option<Settings> {
        self.flush_pending(current)
    }

    /// Timers the dialog needs (only while a text edit waits to be applied).
    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            self.hosts.subscription().map(Message::Hosts),
            self.profiles.subscription().map(Message::Profiles),
            self.snippets.subscription().map(Message::Snippets),
            self.layouts.subscription().map(Message::Layouts),
            self.workspaces.subscription().map(Message::Workspaces),
            self.tunnels.subscription().map(Message::Tunnels),
            self.meter.subscription().map(Message::Meter),
            self.extras.subscription().map(Message::Extras),
        ])
    }

    /// The modal dialog over the whole window; `update_check` is the state of "Check for
    /// updates now" on the General page, as the application reports it.
    pub fn view<'a>(
        &'a self,
        settings: &'a Settings,
        keymap: &'a Keymap,
        update_check: &'a ManualCheck,
        anim: f32,
    ) -> Element<'a, Message> {
        responsive(move |window| {
            let place = self.place.unwrap_or(settings.general.settings_dialog);
            let rect = panel_rect(window, place);
            // A click beside the panel closes the dialog; the layer keeps everything below inert.
            let layer = overlay::modal(
                self.panel(settings, keymap, update_check, rect.size(), anim),
                Place::At(rect.x, rect.y),
                Some(Message::Close),
                anim,
            );
            // Always there (the tree keeps its shape); it only listens during a drag, so the
            // mouse does not rebuild the dialog on every move.
            let area = mouse_area(layer);
            match self.dragging {
                Some(drag) => area
                    .on_move(move |at| Message::DragMove(at, window))
                    .on_release(Message::DragEnd)
                    .on_exit(Message::DragEnd)
                    .interaction(drag.kind.interaction())
                    .into(),
                None => area.into(),
            }
        })
        .into()
    }

    fn sidebar(&self) -> Element<'_, Message> {
        let t = theme::tokens();
        // The search field first: it is the first focus stop of the dialog (`SEARCH_STOP`).
        let radius = dim::radius_button_large();
        let field = text_input(tr("Search settings"), &self.search)
            .id(SEARCH_FIELD)
            .on_input(Message::SearchInput)
            .on_submit(Message::SearchSubmit)
            .size(dim::font_ui())
            .padding([dim::scaled(8.0), dim::space_s()])
            .width(Length::Fill)
            .style(overlay::input_style(radius));
        let search = row![
            icons::icon(Glyph::Search, t.text_tertiary, dim::scaled(14.0)),
            focus::control(field, Spec::text(SEARCH_FIELD.into()), radius),
        ]
        .spacing(dim::space_s())
        .align_y(Alignment::Center)
        .padding(iced::Padding {
            bottom: dim::space_m(),
            left: dim::scaled(10.0),
            ..iced::Padding::ZERO
        });
        // Up and Down move between the sections and show their first pages; Tab stops at the
        // shown one.
        let group = focus::new_group();
        let shown = self.category.section();
        let items = Section::ALL.map(|section| {
            let selected = section == shown;
            let category = section.pages()[0];
            let icon_color = if selected {
                t.verdigris_text
            } else {
                t.text_secondary
            };
            let label = text(section.label())
                .size(dim::font_ui())
                .font(if selected {
                    fonts::UI_MEDIUM
                } else {
                    fonts::UI_FONT
                });
            let content = row![
                icons::icon(section.glyph(), icon_color, dim::scaled(16.0)),
                label
            ]
            .spacing(dim::space_m() + dim::space_xxs())
            .align_y(Alignment::Center);
            let item = button(container(content).center_y(Length::Fill))
                .width(Length::Fill)
                .height(Length::Fixed(dim::scaled(36.0)))
                .padding([0.0, dim::space_m()])
                .on_press(Message::Select(category))
                .style(move |_theme, status| category_style(selected, status));
            focus::control(
                item,
                Spec::radio(group, selected, Message::Select(category)),
                dim::radius_button_large(),
            )
        });
        let radius = dim::radius_card_large() - dim::border_width();
        container(column![
            container(grip(overlay::title(tr("Settings")))).padding(iced::Padding {
                bottom: dim::scaled(14.0),
                left: dim::scaled(10.0),
                right: dim::scaled(10.0),
                top: 0.0
            }),
            search,
            // Scrolls when the window is too low for all categories.
            scrollable(column(items).spacing(dim::space_xxs()))
                .id(SIDEBAR_SCROLL)
                .direction(theme::scroll_vertical())
                .height(Length::Fill)
                .style(theme::scrollbar_style),
        ])
        .padding([dim::scaled(18.0), dim::space_m()])
        .width(Length::Fixed(dim::settings_sidebar_width()))
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(theme::tokens().inset)),
            border: Border {
                radius: iced::border::Radius {
                    top_left: radius,
                    bottom_left: radius,
                    top_right: 0.0,
                    bottom_right: 0.0,
                },
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
    }

    fn panel<'a>(
        &'a self,
        settings: &'a Settings,
        keymap: &'a Keymap,
        update_check: &'a ManualCheck,
        size: Size,
        anim: f32,
    ) -> Element<'a, Message> {
        let build = settings_pages::BuildCtx::opened(self.advanced.clone());
        self.panel_built(settings, keymap, update_check, size, anim, build)
            .0
    }

    /// The panel, with the page built in the build context `build` (given back afterwards).
    fn panel_built<'a>(
        &'a self,
        settings: &'a Settings,
        keymap: &'a Keymap,
        update_check: &'a ManualCheck,
        size: Size,
        anim: f32,
        build: settings_pages::BuildCtx,
    ) -> (Element<'a, Message>, settings_pages::BuildCtx) {
        let mut built = settings_pages::BuildCtx::default();
        // The controls register for the keyboard focus in the order they are built:
        // the category list, the page, then the close button.
        let searching = self.searching();
        let panel = focus::scoped(Scope::Settings, self.focus.shown(), || {
            let sidebar = self.sidebar();
            // The pages of a section with several: tabs above the page (after the sidebar in
            // the order of the keyboard focus, before the page).
            let pages = self.category.section().pages();
            let tabs = (!searching && pages.len() > 1).then(|| {
                let options = pages
                    .iter()
                    .map(|&page| (page, page.label().to_owned()))
                    .collect();
                settings_pages::segmented_of(options, self.category, Message::Select)
            });
            let page = if searching {
                self.search_results()
            } else {
                let target = self.target.and_then(|index| {
                    let entry = settings_index::ENTRIES.get(index)?;
                    match entry.anchor {
                        settings_index::Anchor::Row(label) => {
                            Some(settings_pages::Target::Row(tr(label).to_owned()))
                        }
                        settings_index::Anchor::Section(label) => {
                            Some(settings_pages::Target::Section(tr(label).to_owned()))
                        }
                        settings_index::Anchor::Page => None,
                    }
                });
                let build = settings_pages::BuildCtx {
                    target,
                    changed: self.changed_rows(settings),
                    ..build
                };
                let (page, ctx) =
                    settings_pages::with_build(build, || self.page(settings, keymap, update_check));
                built = ctx;
                page
            };
            // The shortcut page scrolls its own list and keeps its buttons in view.
            let body: Element<'a, Message> = if self.category == Category::Keys && !searching {
                page
            } else {
                scrollable(
                    container(page)
                        .padding(iced::Padding {
                            right: dim::space_l(),
                            ..iced::Padding::ZERO
                        })
                        .width(Length::Fill),
                )
                .id(PAGE_SCROLL)
                .direction(theme::scroll_vertical())
                .height(Length::Fill)
                .style(theme::scrollbar_style)
                .into()
            };
            let close = button(
                container(icons::icon(
                    Glyph::Close,
                    theme::tokens().text_tertiary,
                    dim::scaled(30.0),
                ))
                .center(Length::Fill),
            )
            .padding(0)
            .width(Length::Fixed(dim::scaled(30.0)))
            .height(Length::Fixed(dim::scaled(30.0)))
            .on_press(Message::Close)
            .style(theme::button_style_with_radius(
                ButtonKind::Secondary,
                dim::radius_button(),
            ));
            let close = focus::control(
                close,
                Spec::press(Some(Message::Close)),
                dim::radius_button(),
            );
            let close = tip::tip(
                close,
                tip::with_key("Close", "Escape"),
                tip::Position::Bottom,
            );
            let heading = if searching {
                tr("Search results")
            } else {
                self.category.section().label()
            };
            let title = row![
                grip(
                    container(overlay::title_sized(heading, dim::font_title())).width(Length::Fill)
                ),
                close
            ]
            .align_y(Alignment::Center);
            let footer = overlay::hint(fill(
                tr("Changes apply immediately and are saved to {path}"),
                &[("path", &self.env.config_location())],
            ));
            let content = column![title]
                .push(tabs)
                .push(body)
                .push(footer)
                .spacing(dim::space_xxl())
                .padding([dim::scaled(22.0), dim::scaled(28.0)])
                .width(Length::Fill)
                .height(Length::Fill);
            let card = overlay::card(row![sidebar, content], CardKind::Dialog, anim)
                .padding(dim::border_width())
                .width(Length::Fixed(size.width))
                .height(Length::Fixed(size.height));
            stack![card, resize_edges()].into()
        });
        (panel, built)
    }

    /// The hits of the search, best first, in place of the page: the option, "Advanced" when
    /// it is in a page's "Advanced" block, and where it is.
    fn search_results(&self) -> Element<'_, Message> {
        if self.hits.is_empty() {
            return settings_pages::muted(fill(
                tr("No settings match “{query}”."),
                &[("query", self.search.trim())],
            ));
        }
        let group = focus::new_group();
        let rows = self.hits.iter().filter_map(|&index| {
            let entry = settings_index::ENTRIES.get(index)?;
            Some(settings_pages::search_row(
                group,
                Message::SearchOpen(index),
                tr(entry.label).to_owned(),
                entry.advanced.then(|| tr("Advanced")),
                entry.location(),
            ))
        });
        column(rows)
            .spacing(dim::space_xs())
            .width(Length::Fill)
            .into()
    }

    /// The shown page (built inside the panel's build context).
    fn page<'a>(
        &'a self,
        settings: &'a Settings,
        keymap: &'a Keymap,
        update_check: &'a ManualCheck,
    ) -> Element<'a, Message> {
        match self.category {
            Category::General => settings_pages::general(settings, update_check, &self.env),
            Category::System => settings_pages::system(
                settings,
                &self.env,
                crate::settings_tools::tool_check(self.tools.as_ref()),
            ),
            Category::Privacy => {
                let mut sections = vec![settings_pages::section(
                    Some(tr("Presentation mode")),
                    crate::present_settings::settings_rows(settings, keymap),
                )];
                // Without an AI provider the levels have nothing to apply to.
                if self.ready(settings_index::Feature::AiProvider) {
                    sections.extend(crate::settings_ai::levels_sections(&self.ai));
                }
                settings_pages::page(sections)
            }
            Category::Appearance => {
                settings_pages::appearance(settings, &self.edits, &self.fonts, &self.env)
            }
            Category::Terminal => {
                settings_pages::terminal(settings, &self.edits, &self.hosts, &self.editor, keymap)
            }
            Category::Meter => settings_meter::view(&self.meter, settings, &self.plugins.data.rows),
            Category::Profiles => settings_profiles::view(&self.profiles, settings),
            Category::Snippets => settings_snippets::view(&self.snippets, settings),
            Category::Layouts => settings_layouts::view(
                &self.layouts,
                settings,
                settings_workspaces::view(&self.workspaces, settings),
            ),
            // One "Advanced" block for the hosts and the broadcast sections, at the end.
            Category::Hosts => column![
                settings_hosts::view_main(&self.hosts, settings),
                settings_selections::view_main(&self.selections),
                settings_pages::advanced(
                    Category::Hosts,
                    settings_hosts::changed(settings),
                    || {
                        let mut sections = settings_hosts::advanced_sections(settings);
                        sections.extend(settings_selections::advanced_sections(
                            &self.selections,
                            settings,
                        ));
                        sections
                    }
                ),
            ]
            .spacing(dim::space_xxl())
            .width(Length::Fill)
            .into(),
            Category::Tunnels => settings_tunnels::view(&self.tunnels, settings),
            Category::Vpn => settings_vpn::view(&self.vpn),
            Category::Secrets => settings_secrets::view(&self.secrets),
            Category::Remote => {
                let mut sections = crate::remote::devices::page::sections(&self.remote_devices);
                sections.push(crate::remote::share::settings::sharing_section(
                    &self.sharing,
                    settings,
                ));
                sections.extend(crate::remote::paths::page::sections(&self.remote_paths));
                crate::settings_pages::page(sections)
            }
            Category::Library => settings_library::view(&self.library),
            Category::Extras => settings_extras::view(&self.extras, settings, keymap),
            Category::Keys => settings_keys::view(&self.keys, keymap).map(Message::Keys),
            Category::Rules => settings_rules::view(&self.rules, settings),
            Category::Plugins => settings_plugins::view(&self.plugins, settings),
            Category::Ai => column![crate::settings_ai::view(&self.ai)]
                // The semantic search needs a provider for its embeddings.
                .push(self.ready(settings_index::Feature::AiProvider).then(|| {
                    crate::settings_search::view(&self.semsearch, &self.ai.data, settings)
                }))
                .spacing(dim::space_xxl())
                .width(Length::Fill)
                .into(),
            Category::Transfer => settings_transfer::view(&self.transfer),
            Category::Policy => settings_policy::view(),
            Category::Rights => settings_rights::view(),
        }
    }

    /// Builds the panel once, so the controls register for the keyboard focus (tests: the
    /// view builds lazily inside `responsive`, which the tests do not lay out).
    #[cfg(test)]
    pub fn rebuild(&self, settings: &Settings, keymap: &Keymap) {
        let idle = ManualCheck::Idle;
        let _ = self.panel(settings, keymap, &idle, preferred_size(), 1.0);
    }

    /// Builds the panel like `rebuild` and returns what the page builders made.
    #[cfg(test)]
    pub fn rebuild_recorded(
        &self,
        settings: &Settings,
        keymap: &Keymap,
    ) -> Vec<settings_pages::Recorded> {
        let idle = ManualCheck::Idle;
        let build = settings_pages::BuildCtx {
            record: Some(Vec::new()),
            ..settings_pages::BuildCtx::opened(self.advanced.clone())
        };
        let (_, built) = self.panel_built(settings, keymap, &idle, preferred_size(), 1.0, build);
        built.record.unwrap_or_default()
    }

    /// The id of the scrollable that holds the current page.
    fn scroll_id(&self) -> iced::widget::Id {
        if self.category == Category::Keys && !self.searching() {
            settings_keys::LIST_ID.into()
        } else {
            PAGE_SCROLL.into()
        }
    }

    /// The scrollable that holds focus stop `index`: the categories are the first stops.
    fn scroll_id_for(&self, index: usize) -> iced::widget::Id {
        if index < SIDEBAR_STOPS {
            SIDEBAR_SCROLL.into()
        } else {
            self.scroll_id()
        }
    }

    /// Feeds a key to the keyboard focus (Tab, Shift+Tab, arrows, Enter, Space). Returns the
    /// message of the activated control, if any, and what to do with the iced focus and scrolling.
    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> (Option<Message>, Task<Message>) {
        let slots = focus::slots(Scope::Settings);
        let before = self.focus.current();
        let effect = self.focus.key(key, modifiers, &slots);

        let moved = |this: &Self, index: usize| {
            Task::batch([
                focus::move_task(&slots, index),
                focus::scroll_into_view(
                    this.scroll_id_for(index),
                    focus::slot_id(Scope::Settings, index),
                ),
            ])
        };
        let (message, task) = match effect {
            Effect::Ignored => (None, Task::none()),
            Effect::Moved => (
                None,
                self.focus
                    .current()
                    .map_or_else(Task::none, |index| moved(self, index)),
            ),
            Effect::Press(index) => (self.activation(index), Task::none()),
            Effect::Choose(index) => (self.activation(index), moved(self, index)),
            Effect::Adjust(index, delta) => (self.adjustment(index, delta), Task::none()),
        };
        // Leaving the interface size field with the keyboard applies what was typed there.
        let left = Self::is_ui_scale_field(before, &slots)
            && self.focus.current() != before
            && self.edits.ui_scale.is_some();
        (
            if left {
                message.or(Some(Message::UiScaleSubmit))
            } else {
                message
            },
            task,
        )
    }

    /// The message slot `index` sends when pressed. The shortcut page's controls speak
    /// their own message type.
    fn activation(&self, index: usize) -> Option<Message> {
        focus::press::<Message>(Scope::Settings, index).or_else(|| {
            focus::press::<settings_keys::Msg>(Scope::Settings, index).map(Message::Keys)
        })
    }

    fn adjustment(&self, index: usize, delta: i32) -> Option<Message> {
        focus::adjust::<Message>(Scope::Settings, index, delta)
    }

    /// Escape is pressed. True if it only ended an inline edit (text field, key capture) and
    /// the dialog stays open.
    pub fn escape_consumed(&mut self) -> bool {
        if settings_keys::capturing(&self.keys) {
            return false;
        }
        if self.focus.in_text() {
            let _ = self.escape_in_field();
            return true;
        }
        false
    }

    /// Escape in a text field: in the search field with text it empties the field first (the
    /// focus stays there: `true`, the caller gives the field its keyboard focus back, which the
    /// text field dropped on Escape); otherwise it leaves the field.
    pub fn escape_in_field(&mut self) -> bool {
        if self.focus.current() == Some(SEARCH_STOP) && !self.search.is_empty() {
            self.clear_search();
            true
        } else {
            self.leave_field();
            false
        }
    }
}

/// The title of the panel: dragging it moves the panel, a double click puts it back.
fn grip<'a>(title: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    mouse_area(title)
        .on_press(Message::DragStart(Drag::Move))
        .on_double_click(Message::ResetPlace)
        .interaction(mouse::Interaction::Grab)
        .into()
}

/// The right and bottom edge and the corner between them, which resize the panel.
fn resize_edges<'a>() -> Element<'a, Message> {
    let edge = dim::scaled(6.0);
    let corner = dim::scaled(14.0);
    let handle = |right: bool, bottom: bool| {
        let kind = Drag::Resize { right, bottom };
        mouse_area(space::horizontal())
            .on_press(Message::DragStart(kind))
            .interaction(kind.interaction())
    };
    stack![
        container(
            container(handle(true, false))
                .width(Length::Fixed(edge))
                .height(Length::Fill)
        )
        .align_right(Length::Fill),
        container(
            container(handle(false, true))
                .width(Length::Fill)
                .height(Length::Fixed(edge))
        )
        .align_bottom(Length::Fill),
        container(
            container(handle(true, true))
                .width(Length::Fixed(corner))
                .height(Length::Fixed(corner))
        )
        .align_right(Length::Fill)
        .align_bottom(Length::Fill),
    ]
    .into()
}

/// The room for the panel in a window of size `window`: all of it but the margin.
fn room(window: Size) -> Size {
    let margin = dim::scaled(PANEL_MARGIN);
    Size::new(
        (window.width - 2.0 * margin).max(0.0),
        (window.height - 2.0 * margin).max(0.0),
    )
}

/// [`MIN_PANEL`] at the interface size.
fn min_panel() -> Size {
    Size::new(dim::scaled(MIN_PANEL.width), dim::scaled(MIN_PANEL.height))
}

/// Where the panel is in a window of size `window`: the stored size (the preferred one for 0),
/// at least [`MIN_PANEL`] and never larger than the window minus a margin, placed in the free
/// room as `place` says.
pub fn panel_rect(window: Size, place: DialogPlace) -> Rectangle {
    let margin = dim::scaled(PANEL_MARGIN);
    let room = room(window);
    let preferred = preferred_size();
    let min = min_panel();
    let side = |stored: u32, preferred: f32, min: f32, room: f32| {
        let wanted = if stored == 0 {
            preferred
        } else {
            stored as f32
        };
        wanted.max(min).min(room)
    };
    let size = Size::new(
        side(place.width, preferred.width, min.width, room.width),
        side(place.height, preferred.height, min.height, room.height),
    );
    let along = |free: f32, percent: u32| free * percent.min(100) as f32 / 100.0;
    Rectangle::new(
        iced::Point::new(
            margin + along(room.width - size.width, place.x),
            margin + along(room.height - size.height, place.y),
        ),
        size,
    )
}

/// The place (in percent of the free room) of a panel whose top left corner is `offset` from
/// the margin, with `free` room beside it; 50 when there is none.
fn percent_of(offset: f32, free: f32) -> u32 {
    if free < 1.0 {
        50
    } else {
        (offset / free * 100.0).round().clamp(0.0, 100.0) as u32
    }
}

/// The place after a drag of `kind` by `delta` from a panel placed at `place`, in a window of
/// size `window`: moved, or resized at its right and/or bottom edge with its top left corner
/// kept. A side the drag does not change keeps its stored size (0, the preferred one, follows
/// the interface size and the window).
fn dragged(kind: Drag, place: DialogPlace, delta: iced::Vector, window: Size) -> DialogPlace {
    let start = panel_rect(window, place);
    let margin = dim::scaled(PANEL_MARGIN);
    let room = room(window);
    let (left, top) = (start.x - margin, start.y - margin);
    let (width, height, left, top) = match kind {
        Drag::Move => (
            start.width,
            start.height,
            (left + delta.x).clamp(0.0, (room.width - start.width).max(0.0)),
            (top + delta.y).clamp(0.0, (room.height - start.height).max(0.0)),
        ),
        Drag::Resize { right, bottom } => {
            let min = min_panel();
            let grow = |on: bool, size: f32, by: f32, min: f32, max: f32| {
                if on {
                    (size + by).min(max).max(min.min(max))
                } else {
                    size
                }
            };
            (
                grow(right, start.width, delta.x, min.width, room.width - left),
                grow(bottom, start.height, delta.y, min.height, room.height - top),
                left,
                top,
            )
        }
    };
    let (right, bottom) = match kind {
        Drag::Move => (false, false),
        Drag::Resize { right, bottom } => (right, bottom),
    };
    DialogPlace {
        width: if right {
            width.round() as u32
        } else {
            place.width
        },
        height: if bottom {
            height.round() as u32
        } else {
            place.height
        },
        x: percent_of(left, room.width - width),
        y: percent_of(top, room.height - height),
    }
}

/// The config file as shown in the footer: `~` for the home folder, a note when there is none.
pub fn config_location(path: Option<&Path>, home: Option<&Path>) -> String {
    let Some(path) = path else {
        return tr("the config file").to_owned();
    };
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

fn category_style(selected: bool, status: button::Status) -> button::Style {
    let t = theme::tokens();
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let (background, text_color) = if selected {
        (Some(Background::Color(t.verdigris_soft)), t.text)
    } else if hovered {
        (Some(Background::Color(t.fill_subtle)), t.text)
    } else {
        (None, t.text_secondary)
    };
    button::Style {
        background,
        text_color,
        border: Border {
            radius: dim::radius_button_large().into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

/// A font size typed by the user: a number within the allowed range.
pub fn parse_font_size(text: &str) -> Option<f32> {
    let size: f32 = text.trim().parse().ok()?;
    (size.is_finite() && (MIN_FONT_SIZE..=MAX_FONT_SIZE).contains(&size)).then_some(size)
}

/// An interface size typed by the user: a whole number of percent (a `%` after it is fine)
/// within `UI_SCALE_MIN..=UI_SCALE_MAX`.
pub fn parse_ui_scale(text: &str) -> Option<u32> {
    let text = text.trim();
    let percent: u32 = text
        .strip_suffix('%')
        .unwrap_or(text)
        .trim_end()
        .parse()
        .ok()?;
    (dim::UI_SCALE_MIN..=dim::UI_SCALE_MAX)
        .contains(&percent)
        .then_some(percent)
}

/// A scrollback length typed by the user: a whole number within the allowed range.
pub fn parse_scrollback(text: &str) -> Option<u32> {
    let lines: u32 = text.trim().parse().ok()?;
    (lines <= MAX_SCROLLBACK_LINES).then_some(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(state: &mut State, message: Message, settings: &Settings) -> Settings {
        match state.update(message, settings, &Keymap::default()) {
            Outcome::Apply(new) => new,
            other => panic!("expected Apply, got {other:?}"),
        }
    }

    #[test]
    fn the_category_list_scrolls_to_the_category_with_the_focus() {
        let mut state = State::new();
        let sidebar: iced::widget::Id = SIDEBAR_SCROLL.into();
        let page: iced::widget::Id = PAGE_SCROLL.into();
        for index in 0..SIDEBAR_STOPS {
            assert_eq!(state.scroll_id_for(index), sidebar, "{index}");
        }
        assert_eq!(state.scroll_id_for(SIDEBAR_STOPS), page);
        state.category = Category::Keys;
        let keys: iced::widget::Id = settings_keys::LIST_ID.into();
        assert_eq!(state.scroll_id_for(0), sidebar);
        assert_eq!(state.scroll_id_for(SIDEBAR_STOPS + 3), keys);
        // While a search shows its hits, they are in the page's scrollable.
        state.search = "keys".into();
        assert_eq!(state.scroll_id_for(SIDEBAR_STOPS + 3), page);
    }

    #[test]
    fn a_switch_right_after_typing_word_separators_keeps_them() {
        let mut state = State::new();
        let mut current = Settings::default();
        current.extras.word_boundaries = crate::extras::WordBoundaries::Custom;
        // Typed, and within the pause a switch of the same page.
        let typed = state.update(
            Message::Extras(settings_extras::Msg::Separators(",;".into())),
            &current,
            &Keymap::default(),
        );
        assert!(matches!(typed, Outcome::Nothing), "{typed:?}");
        let switched = Change::Extra(settings_extras::ExtraFlag::VisualBell, true);
        let applied = apply(&mut state, Message::Set(switched), &current);
        assert_eq!(applied.extras.word_separators, ",;");
        assert!(applied.extras.visual_bell);
    }

    #[test]
    fn every_control_changes_exactly_its_setting() {
        let mut state = State::new();
        let base = Settings::default();
        type Expect = Box<dyn Fn(&mut Settings)>;
        let cases: Vec<(Change, Expect)> = vec![
            (
                Change::Language(LanguageSetting::German),
                Box::new(|s| s.general.language = LanguageSetting::German),
            ),
            (
                Change::CheckUpdates(false),
                Box::new(|s| s.general.check_updates = false),
            ),
            (
                Change::RestoreSession(false),
                Box::new(|s| s.general.restore_session = false),
            ),
            (
                Change::PersistentSessions(true),
                Box::new(|s| s.general.persistent_sessions = true),
            ),
            (
                Change::SingleInstance(false),
                Box::new(|s| s.general.single_instance = false),
            ),
            (
                Change::DropdownHeight(60),
                Box::new(|s| s.dropdown.height = 60),
            ),
            (
                Change::DropdownWidth(80),
                Box::new(|s| s.dropdown.width = 80),
            ),
            (
                Change::DropdownScreen(crate::config::DropdownScreen::Primary),
                Box::new(|s| s.dropdown.screen = crate::config::DropdownScreen::Primary),
            ),
            (
                Change::DropdownOnTop(false),
                Box::new(|s| s.dropdown.always_on_top = false),
            ),
            (
                Change::DropdownHideOnUnfocus(true),
                Box::new(|s| s.dropdown.hide_on_unfocus = true),
            ),
            (
                Change::Animations(false),
                Box::new(|s| s.general.animations = false),
            ),
            (
                Change::LogLevel(crate::config::LogLevelSetting::Trace),
                Box::new(|s| s.general.log_level = crate::config::LogLevelSetting::Trace),
            ),
            (
                Change::Scheme(SchemeSetting::PatinaLight),
                Box::new(|s| s.appearance.scheme = SchemeSetting::PatinaLight),
            ),
            (
                Change::Scheme(SchemeSetting::System),
                Box::new(|s| s.appearance.scheme = SchemeSetting::System),
            ),
            (
                Change::FontFamily(Some("Hack".into())),
                Box::new(|s| s.appearance.font_family = Some("Hack".into())),
            ),
            (
                Change::FontSize(18.0),
                Box::new(|s| s.appearance.font_size = 18.0),
            ),
            (
                Change::UiScale(130),
                Box::new(|s| s.appearance.ui_scale = 130),
            ),
            (
                Change::CursorShape(CursorShapeSetting::Beam),
                Box::new(|s| s.terminal.cursor_shape = CursorShapeSetting::Beam),
            ),
            (
                Change::CursorBlink(true),
                Box::new(|s| s.terminal.cursor_blink = true),
            ),
            (
                Change::ScrollbackLines(500),
                Box::new(|s| s.terminal.scrollback_lines = 500),
            ),
            (
                Change::CopyOnSelect(true),
                Box::new(|s| s.terminal.copy_on_select = true),
            ),
            (
                Change::LinkModifier(crate::config::LinkModifier::CtrlShift),
                Box::new(|s| s.terminal.link_modifier = crate::config::LinkModifier::CtrlShift),
            ),
            (
                Change::ClipboardHistory(60),
                Box::new(|s| s.terminal.clipboard_history_minutes = 60),
            ),
            (
                Change::Opacity(85),
                Box::new(|s| s.appearance.background_opacity = 85),
            ),
            (Change::Blur(true), Box::new(|s| s.appearance.blur = true)),
            (
                Change::SoftwareRendering(true),
                Box::new(|s| s.appearance.software_rendering = true),
            ),
            (
                Change::Images(false),
                Box::new(|s| s.terminal.images = false),
            ),
            (
                Change::ImagesSsh(true),
                Box::new(|s| s.terminal.images_ssh = true),
            ),
            (
                Change::KittyKeyboard(false),
                Box::new(|s| s.terminal.kitty_keyboard = false),
            ),
            (
                Change::Ligatures(true),
                Box::new(|s| s.appearance.ligatures = true),
            ),
            (
                Change::HighlightUserHost(false),
                Box::new(|s| s.terminal.highlight_user_host = false),
            ),
            (
                Change::GitInfo(false),
                Box::new(|s| s.terminal.git_info = false),
            ),
            (
                Change::FilesFollow(false),
                Box::new(|s| s.terminal.files_follow = false),
            ),
            (
                Change::CsvFormulaGuard(false),
                Box::new(|s| s.terminal.csv_formula_guard = false),
            ),
            (
                Change::TimeHover(false),
                Box::new(|s| s.terminal.time_hover = false),
            ),
            (
                Change::ShellIntegration(false),
                Box::new(|s| s.shell.integration = false),
            ),
            (
                Change::NotifyEnabled(false),
                Box::new(|s| s.notifications.enabled = false),
            ),
            (
                Change::NotifyDesktop(true),
                Box::new(|s| s.notifications.desktop = true),
            ),
            (
                Change::NotifyAfterSecs(90),
                Box::new(|s| s.notifications.finished_after_secs = 90),
            ),
            (
                Change::NotifyAgents(false),
                Box::new(|s| s.notifications.agents = false),
            ),
            (
                Change::NotifyAgentQuietSecs(0),
                Box::new(|s| s.notifications.agent_quiet_secs = 0),
            ),
            (
                Change::RecordingFolder("/tmp/x".into()),
                Box::new(|s| s.recording.folder = "/tmp/x".into()),
            ),
            (
                Change::RecordingKeepDays(30),
                Box::new(|s| s.recording.keep_days = 30),
            ),
            (
                Change::RecordingAutoHosts("*-live-*".into()),
                Box::new(|s| s.recording.auto_hosts = "*-live-*".into()),
            ),
            (
                Change::RecordingRedact(crate::evidence::redact::Category::Ip, true),
                Box::new(|s| {
                    s.recording.redact = vec![
                        crate::evidence::redact::Category::Ip,
                        crate::evidence::redact::Category::Secret,
                    ]
                }),
            ),
            (
                Change::RecordingRedact(crate::evidence::redact::Category::Secret, false),
                Box::new(|s| s.recording.redact = Vec::new()),
            ),
            (
                Change::RecordingRedactPatterns(vec!["ticket-[0-9]+".into()]),
                Box::new(|s| s.recording.redact_patterns = vec!["ticket-[0-9]+".into()]),
            ),
            (
                Change::HostsSshConfig(false),
                Box::new(|s| s.hosts.ssh_config = false),
            ),
            (
                Change::HostsLists(false),
                Box::new(|s| s.hosts.lists = false),
            ),
            (
                Change::HostsHistory(false),
                Box::new(|s| s.hosts.history = false),
            ),
            (
                Change::HostsTeleport(false),
                Box::new(|s| s.hosts.teleport = false),
            ),
            (Change::HostsPerTab(30), Box::new(|s| s.hosts.per_tab = 30)),
            (
                Change::HostsLayout(GroupLayout::SingleTab),
                Box::new(|s| s.hosts.layout = GroupLayout::SingleTab),
            ),
            (
                Change::HostsKeepEnded(false),
                Box::new(|s| s.hosts.keep_ended_connections = false),
            ),
            (
                Change::HostsShare(false),
                Box::new(|s| s.hosts.share_connections = false),
            ),
            (
                Change::HostsShareKeep(900),
                Box::new(|s| s.hosts.share_keep_seconds = 900),
            ),
            (
                Change::HostsShareExcept("db-*".into()),
                Box::new(|s| s.hosts.share_except = "db-*".into()),
            ),
            (
                Change::BroadcastGroupsDefault(false),
                Box::new(|s| s.broadcast.groups_default = false),
            ),
            (
                Change::LivePattern("prod-*".into()),
                Box::new(|s| s.broadcast.live_pattern = "prod-*".into()),
            ),
            (
                Change::ConfirmCommands(vec!["dd".into()]),
                Box::new(|s| s.broadcast.confirm_commands = vec!["dd".into()]),
            ),
            (
                Change::BroadcastHistoryFile(true),
                Box::new(|s| s.broadcast.history_file = true),
            ),
            (
                Change::BroadcastCompareOutputs(false),
                Box::new(|s| s.broadcast.compare_outputs = false),
            ),
            (
                Change::Extra(settings_extras::ExtraFlag::PuttyMode, true),
                Box::new(|s| s.extras.putty_mode = true),
            ),
            (
                Change::WordBoundaries(crate::extras::WordBoundaries::Hosts),
                Box::new(|s| s.extras.word_boundaries = crate::extras::WordBoundaries::Hosts),
            ),
            (
                Change::DimStrength(70),
                Box::new(|s| s.extras.dim_strength = 70),
            ),
            (
                Change::MenuHidden {
                    id: "pane.split.down",
                    hidden: true,
                },
                Box::new(|s| s.menu.hidden = vec!["pane.split.down".into()]),
            ),
            (
                Change::MenuHidden {
                    id: "pane.split.down",
                    hidden: false,
                },
                Box::new(|_| {}),
            ),
            (Change::MenuShowAll, Box::new(|_| {})),
        ];
        for (change, expected) in cases {
            let mut want = base.clone();
            expected(&mut want);
            assert_eq!(
                apply(&mut state, Message::Set(change.clone()), &base),
                want,
                "{change:?}"
            );
        }
        let keys = [("copy".to_owned(), "ctrl+alt+k".to_owned())]
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>();
        let mut want = base.clone();
        want.keys = keys.clone();
        assert_eq!(
            apply(&mut state, Message::Set(Change::Keys(keys)), &base),
            want
        );
    }

    #[test]
    fn keys_page_keeps_shortcuts_of_unknown_actions() {
        let current = Settings {
            keys: [("foo", "ctrl+alt+f"), ("edit.copy", "ctrl+alt+x")]
                .into_iter()
                .map(|(id, chord)| (id.to_owned(), chord.to_owned()))
                .collect(),
            ..Settings::default()
        };
        let (keymap, _) = Keymap::from_overrides(&current.keys);
        let foo_only = [("foo".to_owned(), "ctrl+alt+f".to_owned())]
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>();
        let mut state = State::new();
        let reset = Message::Keys(settings_keys::Msg::Reset(
            settings_keys::row_of(&crate::keymap::Keymap::default(), "edit.copy").unwrap(),
        ));
        let Outcome::Apply(after_reset) = state.update(reset, &current, &keymap) else {
            panic!("expected Apply");
        };
        assert_eq!(after_reset.keys, foo_only);
        let mut state = State::new();
        let reset_all = Message::Keys(settings_keys::Msg::ResetAll);
        let Outcome::Apply(after_reset_all) = state.update(reset_all, &current, &keymap) else {
            panic!("expected Apply");
        };
        assert_eq!(after_reset_all.keys, foo_only);
        // The path of a captured chord (main.rs) applies the same change.
        let without_foo = [("tab.new".to_owned(), "ctrl+alt+n".to_owned())]
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>();
        let applied = Change::Keys(without_foo).applied_to(&current);
        assert_eq!(
            applied.keys.get("foo").map(String::as_str),
            Some("ctrl+alt+f")
        );
        assert_eq!(
            applied.keys.get("tab.new").map(String::as_str),
            Some("ctrl+alt+n")
        );
        assert!(!applied.keys.contains_key("edit.copy"));
    }

    #[test]
    fn changes_are_limited_to_the_valid_range() {
        let base = Settings::default();
        assert_eq!(
            Change::FontSize(500.0)
                .applied_to(&base)
                .appearance
                .font_size,
            MAX_FONT_SIZE
        );
        assert_eq!(
            Change::FontSize(1.0).applied_to(&base).appearance.font_size,
            MIN_FONT_SIZE
        );
        assert_eq!(
            Change::ScrollbackLines(u32::MAX)
                .applied_to(&base)
                .terminal
                .scrollback_lines,
            MAX_SCROLLBACK_LINES
        );
        assert_eq!(
            Change::NotifyAfterSecs(0)
                .applied_to(&base)
                .notifications
                .finished_after_secs,
            1
        );
        assert_eq!(
            Change::NotifyAfterSecs(u32::MAX)
                .applied_to(&base)
                .notifications
                .finished_after_secs,
            3600
        );
    }

    #[test]
    fn number_parsing_validates() {
        assert_eq!(parse_font_size(" 12 "), Some(12.0));
        assert_eq!(parse_font_size("12.5"), Some(12.5));
        assert_eq!(parse_font_size("8"), Some(8.0));
        assert_eq!(parse_font_size("32"), Some(32.0));
        for bad in ["", "abc", "7", "33", "-1", "NaN", "inf", "1e9"] {
            assert_eq!(parse_font_size(bad), None, "{bad:?}");
        }
        assert_eq!(parse_scrollback("0"), Some(0));
        assert_eq!(parse_scrollback("100000"), Some(100_000));
        assert_eq!(parse_scrollback(" 42 "), Some(42));
        for bad in ["", "-1", "100001", "1.5", "x", "99999999999"] {
            assert_eq!(parse_scrollback(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn typed_numbers_apply_only_when_valid() {
        let mut state = State::new();
        let settings = Settings::default();
        // Invalid input: nothing is applied, but the text stays visible with its hint.
        assert_eq!(
            state.update(
                Message::ScrollbackInput("12x".into()),
                &settings,
                &Keymap::default()
            ),
            Outcome::Nothing
        );
        assert_eq!(state.edits.scrollback.as_deref(), Some("12x"));
        assert_eq!(
            state.update(
                Message::ScrollbackInput("100001".into()),
                &settings,
                &Keymap::default()
            ),
            Outcome::Nothing
        );
        assert_eq!(
            state.update(
                Message::FontSizeInput("".into()),
                &settings,
                &Keymap::default()
            ),
            Outcome::Nothing
        );
        assert_eq!(
            state.update(
                Message::FontSizeInput("40".into()),
                &settings,
                &Keymap::default()
            ),
            Outcome::Nothing
        );
        // Valid input applies at once.
        let new = apply(
            &mut state,
            Message::ScrollbackInput("250".into()),
            &settings,
        );
        assert_eq!(new.terminal.scrollback_lines, 250);
        let new = apply(&mut state, Message::FontSizeInput("20".into()), &settings);
        assert_eq!(new.appearance.font_size, 20.0);
        // A button press discards the typed text.
        let _ = apply(&mut state, Message::Set(Change::FontSize(15.0)), &new);
        assert_eq!(state.edits.font_size, None);
        state.clear_edits();
        assert_eq!(state.edits, Edits::default());
    }

    /// Types into the command list of the hosts page (replacing its text).
    fn type_commands(state: &mut State, text: &str, settings: &Settings) {
        use iced::widget::text_editor::{Action, Edit};
        for action in [
            Action::SelectAll,
            Action::Edit(Edit::Delete),
            Action::Edit(Edit::Paste(std::sync::Arc::new(text.into()))),
        ] {
            assert_eq!(
                state.update(
                    Message::Hosts(settings_hosts::Msg::Commands(action)),
                    settings,
                    &Keymap::default()
                ),
                Outcome::Nothing
            );
        }
    }

    #[test]
    fn the_terminal_page_shows_the_stored_redaction_patterns_and_keeps_them() {
        use iced::widget::text_editor::{Action, Edit};
        let mut settings = Settings::default();
        settings.recording.redact_patterns = vec!["ticket-[0-9]+".into()];
        let mut state = State::with_hosts(settings_hosts::State::with_paths(None, None));
        // Straight to the Terminal page, without the Hosts page first.
        let _ = state.update(
            Message::Select(Category::Terminal),
            &settings,
            &Keymap::default(),
        );
        assert_eq!(
            state.hosts.redact_patterns.text().trim_end(),
            "ticket-[0-9]+"
        );
        // A pattern typed at the end is added, the stored one stays.
        let edit = |edit| Message::Hosts(settings_hosts::Msg::RedactPatterns(Action::Edit(edit)));
        let _ = state.update(
            Message::Hosts(settings_hosts::Msg::RedactPatterns(Action::Move(
                iced::widget::text_editor::Motion::DocumentEnd,
            ))),
            &settings,
            &Keymap::default(),
        );
        let _ = state.update(
            edit(Edit::Paste(std::sync::Arc::new(
                "\ncustomer [0-9]{6}".to_owned(),
            ))),
            &settings,
            &Keymap::default(),
        );
        let applied = state.finish(&settings).expect("the patterns are applied");
        assert_eq!(
            applied.recording.redact_patterns,
            ["ticket-[0-9]+", "customer [0-9]{6}"]
        );
    }

    #[test]
    fn reset_shows_the_default_in_the_text_field_of_the_row() {
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
        let keymap = Keymap::default();
        let settings = Settings::default();
        let mut state = State::with_hosts(settings_hosts::State::with_paths(None, None));
        let _ = state.update(Message::Select(Category::Hosts), &settings, &keymap);
        let _ = state.update(
            Message::Hosts(settings_hosts::Msg::PatternInput("prod-*".into())),
            &settings,
            &keymap,
        );
        let _ = state.update(
            Message::Hosts(settings_hosts::Msg::ShareExceptInput("db-*".into())),
            &settings,
            &keymap,
        );
        let Outcome::Apply(typed) =
            state.update(Message::Select(Category::Hosts), &settings, &keymap)
        else {
            panic!("the typed patterns are applied");
        };
        assert_eq!(typed.broadcast.live_pattern, "prod-*");
        assert_eq!(typed.hosts.share_except, "db-*");
        for key in ["broadcast.live_pattern", "hosts.share_except"] {
            let Outcome::Apply(reset) = state.update(Message::Reset(key), &typed, &keymap) else {
                panic!("{key} resets");
            };
            // The fields show what is stored now, not the text typed before.
            assert_eq!(state.hosts.pattern, reset.broadcast.live_pattern, "{key}");
            assert_eq!(
                state
                    .hosts
                    .share_except
                    .as_deref()
                    .unwrap_or(&reset.hosts.share_except),
                reset.hosts.share_except,
                "{key}"
            );
        }
        focus::clear(Scope::Settings);
    }

    #[test]
    fn hosts_page_text_is_applied_when_leaving_the_page_or_closing() {
        let mut state = State::with_hosts(settings_hosts::State::with_paths(None, None));
        let settings = Settings::default();
        assert_eq!(
            state.update(
                Message::Select(Category::Hosts),
                &settings,
                &Keymap::default()
            ),
            Outcome::Nothing
        );
        assert_eq!(
            state.hosts.pattern, "-live-",
            "the page shows the current values"
        );
        type_commands(&mut state, "halt\n", &settings);
        // Leaving the page applies the pending edit.
        let new = apply(&mut state, Message::Select(Category::General), &settings);
        assert_eq!(new.broadcast.confirm_commands, ["halt"]);
        // A toggle while text is pending keeps the text.
        let _ = state.update(Message::Select(Category::Hosts), &new, &Keymap::default());
        type_commands(&mut state, "dd", &new);
        let toggled = apply(&mut state, Message::Set(Change::HostsTeleport(false)), &new);
        assert!(!toggled.hosts.teleport);
        assert_eq!(toggled.broadcast.confirm_commands, ["dd"]);
        // Closing hands over what is still pending.
        let _ = state.update(
            Message::Hosts(settings_hosts::Msg::PatternInput("prod-*".into())),
            &toggled,
            &Keymap::default(),
        );
        assert_eq!(
            state.subscription().units(),
            1,
            "a timer runs while an edit is pending"
        );
        assert_eq!(
            state.update(Message::Close, &toggled, &Keymap::default()),
            Outcome::Close
        );
        assert_eq!(
            state.finish(&toggled).map(|s| s.broadcast.live_pattern),
            Some("prod-*".to_owned())
        );
        assert_eq!(state.finish(&toggled), None);
        assert_eq!(state.subscription().units(), 0);
    }

    #[test]
    fn the_update_check_button_asks_the_application() {
        let mut state = State::new();
        assert_eq!(
            state.update(
                Message::CheckUpdatesNow,
                &Settings::default(),
                &Keymap::default()
            ),
            Outcome::CheckUpdates
        );
        // The page shows what the application reports, built in every state.
        let settings = Settings::default();
        for check in [
            ManualCheck::Checking,
            ManualCheck::UpToDate,
            ManualCheck::Failed("offline".into()),
        ] {
            let _ = state.panel(&settings, &Keymap::default(), &check, preferred_size(), 1.0);
        }
        focus::clear(Scope::Settings);
    }

    #[test]
    fn close_and_select() {
        let mut state = State::new();
        assert_eq!(
            state.update(
                Message::Select(Category::Terminal),
                &Settings::default(),
                &Keymap::default()
            ),
            Outcome::Nothing
        );
        assert_eq!(state.category, Category::Terminal);
        assert_eq!(
            state.update(Message::Close, &Settings::default(), &Keymap::default()),
            Outcome::Close
        );
    }

    #[test]
    fn interface_size_parsing_validates() {
        assert_eq!(parse_ui_scale("70"), Some(70));
        assert_eq!(parse_ui_scale(" 125 "), Some(125));
        assert_eq!(parse_ui_scale("150%"), Some(150));
        assert_eq!(parse_ui_scale("150 %"), Some(150));
        assert_eq!(parse_ui_scale("200"), Some(200));
        for bad in [
            "",
            " ",
            "%",
            "abc",
            "69",
            "201",
            "-100",
            "1.5",
            "120.0",
            "1e2",
            "99999999999",
            "1 20",
            "%120",
        ] {
            assert_eq!(parse_ui_scale(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_typed_interface_size_applies_on_enter_and_when_the_field_is_left() {
        let keymap = Keymap::default();
        let settings = Settings::default();
        let mut state = state();
        // Typing alone changes nothing (each key would rescale the dialog under the cursor).
        assert_eq!(
            state.update(Message::UiScaleInput("15".into()), &settings, &keymap),
            Outcome::Nothing
        );
        assert_eq!(
            state.update(Message::UiScaleInput("150".into()), &settings, &keymap),
            Outcome::Nothing
        );
        // Enter applies it, and the field shows the setting again.
        let applied = apply(&mut state, Message::UiScaleSubmit, &settings);
        assert_eq!(applied.appearance.ui_scale, 150);
        assert_eq!(state.edits.ui_scale, None);
        // Invalid or out of range: the old value comes back, nothing is applied.
        for bad in ["abc", "69", "201", ""] {
            let _ = state.update(Message::UiScaleInput(bad.into()), &applied, &keymap);
            assert_eq!(
                state.update(Message::UiScaleSubmit, &applied, &keymap),
                Outcome::Nothing,
                "{bad:?}"
            );
            assert_eq!(state.edits.ui_scale, None, "{bad:?}");
        }
        // The same value again is no change.
        let _ = state.update(Message::UiScaleInput("150".into()), &applied, &keymap);
        assert_eq!(
            state.update(Message::UiScaleSubmit, &applied, &keymap),
            Outcome::Nothing
        );
        // A click elsewhere (no field focused, or another field) applies it as well.
        let _ = state.update(Message::UiScaleInput("90".into()), &applied, &keymap);
        assert_eq!(
            apply(&mut state, Message::FieldBlurred, &applied)
                .appearance
                .ui_scale,
            90
        );
        let _ = state.update(Message::UiScaleInput("110".into()), &applied, &keymap);
        assert_eq!(
            apply(
                &mut state,
                Message::FieldFocused("font-size".into()),
                &applied
            )
            .appearance
            .ui_scale,
            110
        );
        // A click into the field itself is no leaving.
        let _ = state.update(Message::UiScaleInput("120".into()), &applied, &keymap);
        assert_eq!(
            state.update(
                Message::FieldFocused(UI_SCALE_FIELD.into()),
                &applied,
                &keymap
            ),
            Outcome::Nothing
        );
        assert_eq!(state.edits.ui_scale.as_deref(), Some("120"));
        // Another page, closing the dialog, or a button take it along.
        assert_eq!(
            apply(&mut state, Message::Select(Category::Terminal), &applied)
                .appearance
                .ui_scale,
            120
        );
        let _ = state.update(Message::UiScaleInput("130".into()), &applied, &keymap);
        assert_eq!(
            state.finish(&applied).map(|s| s.appearance.ui_scale),
            Some(130)
        );
        let _ = state.update(Message::UiScaleInput("140".into()), &applied, &keymap);
        let both = apply(
            &mut state,
            Message::Set(Change::CopyOnSelect(true)),
            &applied,
        );
        assert_eq!(
            (both.appearance.ui_scale, both.terminal.copy_on_select),
            (140, true)
        );
        // The stepper buttons replace what was typed.
        let _ = state.update(Message::UiScaleInput("180".into()), &applied, &keymap);
        assert_eq!(
            apply(&mut state, Message::Set(Change::UiScale(160)), &applied)
                .appearance
                .ui_scale,
            160
        );
        assert_eq!(state.edits.ui_scale, None);
    }

    #[test]
    fn tab_out_of_the_interface_size_field_applies_it_and_escape_gives_it_up() {
        let keymap = Keymap::default();
        let settings = Settings::default();
        let mut state = state();
        let slots = slots_of(&mut state, Category::Appearance, &settings);
        let field = slots
            .iter()
            .position(|slot| slot.text == Some(UI_SCALE_FIELD.into()))
            .expect("the field has a slot");
        state.focus.set(field, &slots);
        assert!(state.focus.in_text());
        let _ = state.update(Message::UiScaleInput("175".into()), &settings, &keymap);
        // Keys inside the field (arrows, Enter) leave the ring where it is: nothing is sent for them.
        let (message, _) = state.key(
            &Key::Named(iced::keyboard::key::Named::ArrowUp),
            Modifiers::empty(),
        );
        assert_eq!(message, None);
        let (message, _) = state.key(
            &Key::Named(iced::keyboard::key::Named::Tab),
            Modifiers::empty(),
        );
        assert_eq!(message, Some(Message::UiScaleSubmit));
        assert_ne!(state.focus.current(), Some(field));
        assert_eq!(
            apply(&mut state, Message::UiScaleSubmit, &settings)
                .appearance
                .ui_scale,
            175
        );
        // Shift+Tab back into the field and out again without typing: nothing to apply.
        state.focus.set(field, &slots);
        let (message, _) = state.key(
            &Key::Named(iced::keyboard::key::Named::Tab),
            Modifiers::SHIFT,
        );
        assert_eq!(message, None);
        // Escape gives up what was typed.
        state.focus.set(field, &slots);
        let _ = state.update(Message::UiScaleInput("80".into()), &settings, &keymap);
        assert!(state.escape_consumed());
        assert_eq!(state.edits.ui_scale, None);
    }

    /// The registered slots after building the page of `category`.
    fn slots_of(state: &mut State, category: Category, settings: &Settings) -> Vec<focus::Slot> {
        state.category = category;
        state.rebuild(settings, &Keymap::default());
        focus::slots(Scope::Settings)
    }

    fn state() -> State {
        State::with_hosts(settings_hosts::State::with_paths(None, None))
    }

    #[test]
    fn a_changed_option_is_marked_and_reset_puts_back_only_its_default() {
        use settings_pages::RecordKind;
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
        let keymap = Keymap::default();
        let mut settings = Settings::default();
        settings.terminal.scrollback_lines = 500;
        settings.terminal.cursor_blink = !settings.terminal.cursor_blink;
        let mut state = state();
        let _ = state.update(Message::Select(Category::Terminal), &settings, &keymap);
        let changed: Vec<_> = state
            .rebuild_recorded(&settings, &keymap)
            .into_iter()
            .filter(|seen| seen.kind == RecordKind::Changed)
            .map(|seen| seen.label)
            .collect();
        assert_eq!(changed, ["Scrollback lines", "Cursor blink"]);
        // "Reset" is a keyboard stop right after the control.
        let slots = slots_of(&mut state, Category::Terminal, &settings);
        let reset = (0..slots.len())
            .find(|&i| {
                focus::press::<Message>(Scope::Settings, i)
                    == Some(Message::Reset("terminal.scrollback_lines"))
            })
            .expect("a reset button");
        assert!(slots[reset].tab_stop && slots[reset].enabled);
        let Outcome::Apply(after) = state.update(
            Message::Reset("terminal.scrollback_lines"),
            &settings,
            &keymap,
        ) else {
            panic!("reset applies");
        };
        let default = Settings::default();
        assert_eq!(
            after.terminal.scrollback_lines,
            default.terminal.scrollback_lines
        );
        assert_eq!(after.terminal.cursor_blink, settings.terminal.cursor_blink);
        // An unknown key changes nothing.
        assert_eq!(
            state.update(Message::Reset("terminal.nothing"), &settings, &keymap),
            Outcome::Nothing
        );
        focus::clear(Scope::Settings);
    }

    #[test]
    fn after_a_reset_by_keyboard_the_focus_is_on_the_control_of_the_row() {
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
        let keymap = Keymap::default();
        let mut settings = Settings::default();
        settings.terminal.scrollback_lines = 500;
        let mut state = state();
        let _ = state.update(Message::Select(Category::Terminal), &settings, &keymap);
        let slots = slots_of(&mut state, Category::Terminal, &settings);
        let reset = (0..slots.len())
            .find(|&i| {
                focus::press::<Message>(Scope::Settings, i)
                    == Some(Message::Reset("terminal.scrollback_lines"))
            })
            .expect("a reset button");
        let control = focus::next_stop(&slots, Some(reset), false).expect("the row's control");
        let row_control = focus::press::<Message>(Scope::Settings, control);
        state.focus.set(reset, &slots);
        let enter = Key::Named(iced::keyboard::key::Named::Enter);
        let (message, _) = state.key(&enter, Modifiers::empty());
        assert_eq!(message, Some(Message::Reset("terminal.scrollback_lines")));
        let Outcome::Apply(after) = state.update(message.unwrap(), &settings, &keymap) else {
            panic!("reset applies");
        };
        assert_eq!(state.focus.shown(), Some(control));
        // The focused slot is still the row's control once the button is gone.
        state.rebuild(&after, &keymap);
        assert_eq!(
            focus::press::<Message>(Scope::Settings, control),
            row_control
        );
        focus::clear(Scope::Settings);
    }

    #[test]
    fn what_the_policy_holds_shows_a_lock_and_never_a_reset() {
        use settings_pages::RecordKind;
        crate::policy::set_policy_for_test(crate::policy::Policy::strictest());
        let keymap = Keymap::default();
        let mut settings = Settings::default();
        settings.general.check_updates = false;
        settings.general.persistent_sessions = true;
        settings.editor.history = crate::config::HistoryMode::Off;
        settings.recording.auto_hosts = "db-*".into();
        settings.terminal.clipboard_history_minutes = 60;
        settings.hosts.share_keep_seconds = 60;
        let dir = crate::test_dir::TempDir::new();
        for category in Category::ALL {
            let recorded = every_row_of(category, &dir);
            // A row with a locked control: no "Reset" (the lock comes first, then the row).
            for pair in recorded.windows(3) {
                if pair[0].kind == RecordKind::Locked && pair[1].kind == RecordKind::Row {
                    assert!(
                        !(pair[2].kind == RecordKind::Changed && pair[2].label == pair[1].label),
                        "{category:?}: “{}” is held and offers a reset",
                        pair[1].label
                    );
                }
            }
        }
        let mut state = state();
        for key in [
            "general.check_updates",
            "general.persistent_sessions",
            "editor.history",
            "recording.auto_hosts",
            "terminal.clipboard_history_minutes",
            "hosts.share_keep_seconds",
        ] {
            assert!(!settings_index::resettable(key), "{key}");
            assert_eq!(
                state.update(Message::Reset(key), &settings, &keymap),
                Outcome::Nothing,
                "{key}"
            );
        }
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
        assert!(settings_index::resettable("general.check_updates"));
        focus::clear(Scope::Settings);
    }

    #[test]
    fn options_of_a_feature_not_set_up_stay_hidden() {
        let settings = Settings::default();
        let keymap = Keymap::default();
        let mut state = state();
        let found = |state: &mut State| {
            let _ = state.update(
                Message::SearchInput("classification".into()),
                &settings,
                &keymap,
            );
            state
                .hits
                .iter()
                .any(|&i| settings_index::ENTRIES[i].page == Category::Privacy)
        };
        assert!(!found(&mut state));
        let _ = state.update(Message::Select(Category::Privacy), &settings, &keymap);
        let headings = |state: &State| {
            state
                .rebuild_recorded(&settings, &keymap)
                .into_iter()
                .filter(|seen| seen.kind == settings_pages::RecordKind::Section)
                .map(|seen| seen.label)
                .collect::<Vec<_>>()
        };
        assert_eq!(headings(&state), ["Presentation mode"]);
        state.ai.data.config.providers = vec![a_provider()];
        assert!(found(&mut state));
        let _ = state.update(Message::Select(Category::Privacy), &settings, &keymap);
        assert!(headings(&state).contains(&"Classification levels".to_owned()));
        focus::clear(Scope::Settings);
    }

    #[test]
    fn the_panel_keeps_its_size_and_place_within_the_window() {
        let window = Size::new(1600.0, 1000.0);
        let margin = dim::scaled(PANEL_MARGIN);
        let centred = panel_rect(window, DialogPlace::default());
        assert_eq!(centred.size(), preferred_size());
        assert!((centred.center_x() - 800.0).abs() < 0.5);
        // Too small grows to the minimum, too large shrinks to the window.
        let tiny = DialogPlace {
            width: 10,
            height: 10,
            ..DialogPlace::default()
        };
        let rect = panel_rect(window, tiny);
        assert_eq!(rect.size(), min_panel());
        let huge = DialogPlace {
            width: 9000,
            height: 9000,
            x: 0,
            y: 100,
        };
        let rect = panel_rect(window, huge);
        assert_eq!(
            rect.size(),
            Size::new(1600.0 - 2.0 * margin, 1000.0 - 2.0 * margin)
        );
        // Top left and bottom right.
        let corner = panel_rect(
            window,
            DialogPlace {
                x: 0,
                y: 100,
                ..DialogPlace::default()
            },
        );
        assert_eq!(
            (corner.x, corner.y + corner.height),
            (margin, 1000.0 - margin)
        );
    }

    #[test]
    fn dragging_moves_and_resizes_the_panel_and_saves_it_at_the_end() {
        let keymap = Keymap::default();
        let settings = Settings::default();
        let window = Size::new(1600.0, 1000.0);
        let mut state = state();
        // A move: the first position is the anchor, the next one moves.
        let _ = state.update(Message::DragStart(Drag::Move), &settings, &keymap);
        let _ = state.update(
            Message::DragMove(Point::new(500.0, 100.0), window),
            &settings,
            &keymap,
        );
        assert_eq!(state.place, None);
        let _ = state.update(
            Message::DragMove(Point::new(-5000.0, -5000.0), window),
            &settings,
            &keymap,
        );
        let moved = state.place.expect("moved");
        assert_eq!((moved.x, moved.y), (0, 0), "to the top left, not beyond");
        // A move keeps the preferred size (it follows the interface size and the window).
        assert_eq!((moved.width, moved.height), (0, 0));
        let Outcome::Apply(saved) = state.update(Message::DragEnd, &settings, &keymap) else {
            panic!("the end saves the place");
        };
        assert_eq!(saved.general.settings_dialog, moved);
        assert!(state.dragging.is_none() && state.place.is_none());
        // A resize at the corner keeps the top left corner.
        let before = panel_rect(window, saved.general.settings_dialog);
        let _ = state.update(
            Message::DragStart(Drag::Resize {
                right: true,
                bottom: true,
            }),
            &saved,
            &keymap,
        );
        for at in [Point::new(100.0, 100.0), Point::new(150.0, 80.0)] {
            let _ = state.update(Message::DragMove(at, window), &saved, &keymap);
        }
        let Outcome::Apply(resized) = state.update(Message::DragEnd, &saved, &keymap) else {
            panic!("the end saves the size");
        };
        let after = panel_rect(window, resized.general.settings_dialog);
        assert!((after.x - before.x).abs() < 1.0 && (after.y - before.y).abs() < 1.0);
        assert!((after.width - (before.width + 50.0)).abs() < 1.0);
        assert!((after.height - (before.height - 20.0)).abs() < 1.0);
        // A drag without a move saves nothing; a double click puts the panel back.
        let _ = state.update(Message::DragStart(Drag::Move), &resized, &keymap);
        assert_eq!(
            state.update(Message::DragEnd, &resized, &keymap),
            Outcome::Nothing
        );
        let Outcome::Apply(back) = state.update(Message::ResetPlace, &resized, &keymap) else {
            panic!("a double click applies");
        };
        assert_eq!(back.general.settings_dialog, DialogPlace::default());
        // The right edge changes the width only: the height stays the preferred one.
        let wider = dragged(
            Drag::Resize {
                right: true,
                bottom: false,
            },
            DialogPlace::default(),
            iced::Vector::new(10.0, 30.0),
            window,
        );
        assert_eq!(wider.height, 0, "the bottom edge was not dragged");
        assert_eq!(wider.width as f32, (preferred_size().width + 10.0).round());
    }

    #[test]
    fn the_policy_page_is_in_the_security_section() {
        assert_eq!(Category::Policy.section(), Section::Security);
        assert_eq!(Category::Privacy.section(), Section::Security);
    }

    #[test]
    fn a_switch_the_policy_holds_is_skipped_by_the_focus() {
        let settings = Settings::default();
        let disabled = |policy: crate::policy::Policy| {
            crate::policy::set_policy_for_test(policy);
            let mut state = state();
            slots_of(&mut state, Category::General, &settings)
                .iter()
                .filter(|slot| !slot.enabled)
                .count()
        };
        let free = disabled(crate::policy::Policy::unrestricted());
        let held = disabled(crate::policy::Policy::strictest());
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
        // The update check and persistent sessions.
        assert_eq!(held, free + 2);
    }

    #[test]
    fn a_snippet_added_below_the_box_is_scrolled_into_view() {
        let mut settings = Settings::default();
        for _ in 0..20 {
            settings.snippets.add_new();
        }
        let mut state = state();
        state.category = Category::Snippets;
        state.snippets.open(&settings);
        let view = crate::listwindow::View {
            offset: 0.0,
            height: 200.0,
        };
        // The user scrolls: nothing to do.
        let _ = state.update(
            Message::Snippets(settings_snippets::Msg::ListScrolled(view)),
            &settings,
            &Keymap::default(),
        );
        assert_eq!(state.take_reveal(), None);
        let Outcome::Apply(added) = state.update(
            Message::Snippets(settings_snippets::Msg::Add),
            &settings,
            &Keymap::default(),
        ) else {
            panic!("a snippet was added");
        };
        assert_eq!(state.snippets.selected, Some(20));
        let (id, offset) = state.take_reveal().expect("the new row is below the box");
        assert!(offset > 200.0, "{offset}");
        assert_eq!(state.take_reveal(), None, "once");
        // Selecting a visible row again scrolls nothing.
        let _ = state.update(
            Message::Snippets(settings_snippets::Msg::ListScrolled(
                crate::listwindow::View {
                    offset,
                    height: 200.0,
                },
            )),
            &added,
            &Keymap::default(),
        );
        let _ = state.update(
            Message::Snippets(settings_snippets::Msg::Select(19)),
            &added,
            &Keymap::default(),
        );
        assert_eq!(state.take_reveal(), None);
        assert_eq!(id, "settings-snippet-list");
    }

    #[test]
    fn the_sidebar_comes_first_then_the_page_then_the_close_button() {
        let settings = Settings::default();
        for category in Category::ALL {
            let mut state = state();
            let slots = slots_of(&mut state, category, &settings);
            let n = SIDEBAR_STOPS;
            // The search field first, then the categories.
            assert_eq!(slots[SEARCH_STOP].kind, focus::Kind::Text);
            assert_eq!(slots[SEARCH_STOP].text, Some(SEARCH_FIELD.into()));
            assert!(
                slots[1..n]
                    .iter()
                    .all(|slot| slot.kind == focus::Kind::Radio && slot.group == slots[1].group),
                "{category:?}"
            );
            let chosen: Vec<_> = slots[1..n]
                .iter()
                .enumerate()
                .filter(|(_, slot)| slot.tab_stop)
                .map(|(i, _)| i)
                .collect();
            assert_eq!(
                chosen,
                [Section::ALL
                    .iter()
                    .position(|section| *section == category.section())
                    .unwrap()],
                "one tab stop: the shown section"
            );
            let last = slots.last().unwrap();
            assert_eq!(
                last.kind,
                focus::Kind::Press,
                "{category:?}: the close button is last"
            );
            assert_eq!(
                focus::press::<Message>(Scope::Settings, slots.len() - 1),
                Some(Message::Close)
            );
            // The policy page only shows text.
            if category != Category::Policy && category != Category::Rights {
                assert!(slots.len() > n + 1, "{category:?} has controls");
            }
        }
    }

    #[test]
    fn tab_visits_every_tab_stop_of_every_page_in_order_and_wraps() {
        let settings = Settings::default();
        for (category, open) in Category::ALL
            .into_iter()
            .flat_map(|category| [(category, false), (category, true)])
        {
            let mut state = state();
            if open {
                state.advanced.insert(category);
            }
            let slots = slots_of(&mut state, category, &settings);
            let stops: Vec<usize> = (0..slots.len())
                .filter(|&i| slots[i].tab_stop && slots[i].enabled)
                .collect();
            state.focus.reset();
            let mut seen = Vec::new();
            for _ in 0..stops.len() {
                let _ = state.key(
                    &Key::Named(iced::keyboard::key::Named::Tab),
                    Modifiers::empty(),
                );
                seen.push(state.focus.current().unwrap());
                state.rebuild(&settings, &Keymap::default());
            }
            assert_eq!(seen, stops, "{category:?}");
            assert_eq!(
                state.focus.shown(),
                stops.last().copied(),
                "the ring is shown on the focused control"
            );
            // One more Tab wraps to the first; Shift+Tab goes back to the last.
            let _ = state.key(
                &Key::Named(iced::keyboard::key::Named::Tab),
                Modifiers::empty(),
            );
            assert_eq!(state.focus.current(), Some(stops[0]), "{category:?}");
            let _ = state.key(
                &Key::Named(iced::keyboard::key::Named::Tab),
                Modifiers::SHIFT,
            );
            assert_eq!(state.focus.current(), stops.last().copied(), "{category:?}");
            let _ = state.key(
                &Key::Named(iced::keyboard::key::Named::Tab),
                Modifiers::SHIFT,
            );
            assert_eq!(
                state.focus.current(),
                Some(stops[stops.len() - 2]),
                "{category:?}"
            );
        }
    }

    #[test]
    fn long_lists_keep_one_stop_per_row_and_reach_rows_out_of_view() {
        let mut settings = Settings::default();
        settings.snippets.list = (0..crate::snippets::MAX_SNIPPETS)
            .map(|n| crate::snippets::Snippet {
                name: format!("snippet {n}"),
                text: "echo".into(),
                ..crate::snippets::Snippet::default()
            })
            .collect();
        let mut state = state();
        let count = |slots: &[focus::Slot], kind: focus::Kind| {
            slots.iter().filter(|slot| slot.kind == kind).count()
        };
        let slots = slots_of(&mut state, Category::Snippets, &settings);
        assert_eq!(
            count(&slots, focus::Kind::List),
            crate::snippets::MAX_SNIPPETS
        );
        // The last row is far out of the box; its stop selects it all the same.
        let last = slots
            .iter()
            .rposition(|slot| slot.kind == focus::Kind::List)
            .unwrap();
        assert_eq!(
            focus::press::<Message>(Scope::Settings, last),
            Some(Message::Snippets(settings_snippets::Msg::Select(
                crate::snippets::MAX_SNIPPETS - 1
            )))
        );
        // With the ring on it, it is built and the stops stay where they were.
        state.focus.set(last, &slots);
        let again = slots_of(&mut state, Category::Snippets, &settings);
        assert_eq!(again, slots);
        // Thousands of host lists: two buttons each, whether built or not.
        let dir = crate::test_dir::TempDir::new();
        let lists_file = dir.join("lists.toml");
        let mut state = State::with_hosts(settings_hosts::State::with_paths(
            Some(lists_file.clone()),
            None,
        ));
        let plain = {
            let mut fresh =
                State::with_hosts(settings_hosts::State::with_paths(Some(lists_file), None));
            count(
                &slots_of(&mut fresh, Category::Hosts, &settings),
                focus::Kind::Press,
            )
        };
        state.hosts.lists = (0..3000)
            .map(|n| crate::hosts::lists::HostList {
                name: format!("list {n}"),
                hosts: vec!["web-01".into()],
                ..Default::default()
            })
            .collect();
        let slots = slots_of(&mut state, Category::Hosts, &settings);
        assert_eq!(count(&slots, focus::Kind::Press), plain + 2 * 3000);
        // Scrolling the box changes nothing about the stops.
        let _ = state.hosts.update(
            settings_hosts::Msg::ListsScrolled(crate::listwindow::View {
                offset: 64.0 * 2000.0,
                height: 400.0,
            }),
            &settings,
        );
        assert_eq!(slots_of(&mut state, Category::Hosts, &settings), slots);
        focus::clear(Scope::Settings);
    }

    #[test]
    fn every_page_has_the_kinds_of_controls_the_design_shows() {
        let settings = Settings::default();
        let mut state = state();
        let count = |slots: &[focus::Slot], kind: focus::Kind| {
            slots.iter().filter(|slot| slot.kind == kind).count()
        };
        // The sections of the sidebar and the tabs of the section's pages.
        let navigation = |page: Category| Section::ALL.len() + page.section().pages().len();
        let general = slots_of(&mut state, Category::General, &settings);
        // Language (3) and dropdown screen (5) segments, six switches.
        assert_eq!(
            count(&general, focus::Kind::Radio) - navigation(Category::General),
            3 + 5
        );
        assert_eq!(
            count(&general, focus::Kind::Press),
            6 + 1 + 1,
            "six switches, \"Check for updates now\" and the close button"
        );
        let system = slots_of(&mut state, Category::System, &settings);
        assert_eq!(
            count(&system, focus::Kind::Radio) - navigation(Category::System),
            5,
            "the log level"
        );
        assert_eq!(
            count(&system, focus::Kind::Press),
            2 + 1 + 1,
            "one instance, software rendering, the tool check and the close button"
        );
        let appearance = slots_of(&mut state, Category::Appearance, &settings);
        assert_eq!(
            count(&appearance, focus::Kind::Radio) - navigation(Category::Appearance),
            crate::settings_pages::scheme_choices().len(),
            "a card for every scheme and for following the system"
        );
        assert_eq!(
            count(&appearance, focus::Kind::Text),
            1 + 2,
            "the search field, the font size and the interface size"
        );
        assert_eq!(
            count(&appearance, focus::Kind::Adjust),
            4,
            "font choice, font size, interface size, background opacity"
        );
        let terminal = slots_of(&mut state, Category::Terminal, &settings);
        assert_eq!(
            count(&terminal, focus::Kind::Adjust),
            3,
            "scrollback, the commands the input history keeps per host and the coding agents' \
             silence delay"
        );
        state.advanced.insert(Category::Terminal);
        let terminal = slots_of(&mut state, Category::Terminal, &settings);
        assert_eq!(
            count(&terminal, focus::Kind::Adjust),
            5,
            "and the notification delay and the days evidence logs are kept in the \"Advanced\" \
             block"
        );
        let keys = slots_of(&mut state, Category::Keys, &settings);
        assert_eq!(
            count(&keys, focus::Kind::List),
            crate::keymap::Keymap::default().ids().len(),
            "one chord field per command"
        );
    }

    #[test]
    fn the_context_menu_list_hides_and_shows_entries() {
        let mut state = state();
        let presses = |slots: &[focus::Slot]| -> Vec<Option<Message>> {
            (0..slots.len())
                .map(|index| focus::press::<Message>(Scope::Settings, index))
                .collect()
        };
        let disabled = |slots: &[focus::Slot]| slots.iter().filter(|slot| !slot.enabled).count();
        let settings = Settings::default();
        let slots = slots_of(&mut state, Category::Extras, &settings);
        let messages = presses(&slots);
        let ticks = messages
            .iter()
            .filter(|message| matches!(message, Some(Message::Set(Change::MenuHidden { .. }))))
            .count();
        assert_eq!(
            ticks,
            crate::menu::ENTRIES
                .iter()
                .filter(|entry| entry.hideable)
                .count(),
            "a tick per entry, none for Settings"
        );
        assert!(!messages.contains(&Some(Message::Set(Change::MenuShowAll))));
        // Unticking hides.
        let hide = Some(Message::Set(Change::MenuHidden {
            id: "pane.split.down",
            hidden: true,
        }));
        let at = messages
            .iter()
            .position(|message| *message == hide)
            .expect("the tick of Split below");
        assert!(slots[at].enabled);
        let hidden = apply(&mut state, hide.clone().unwrap(), &settings);
        assert_eq!(hidden.menu.hidden, ["pane.split.down"]);
        // Now it shows again, and "Show all again" is offered.
        let again = slots_of(&mut state, Category::Extras, &hidden);
        let messages = presses(&again);
        assert_eq!(
            messages[at],
            Some(Message::Set(Change::MenuHidden {
                id: "pane.split.down",
                hidden: false,
            }))
        );
        assert!(messages.contains(&Some(Message::Set(Change::MenuShowAll))));
        assert_eq!(
            disabled(&slots),
            disabled(&again) + 1,
            "the button was the other skipped stop besides Settings"
        );
        assert!(disabled(&again) >= 1, "the locked tick of Settings");
        let all = apply(&mut state, Message::Set(Change::MenuShowAll), &hidden);
        assert!(all.menu.hidden.is_empty());
        // Hiding twice keeps one id.
        let twice = Change::MenuHidden {
            id: "pane.split.down",
            hidden: true,
        }
        .applied_to(&hidden);
        assert_eq!(twice.menu.hidden, ["pane.split.down"]);
        focus::clear(Scope::Settings);
    }

    #[test]
    fn show_all_again_keeps_the_ids_of_other_versions() {
        let mut state = state();
        let offered = |state: &mut State, settings: &Settings| {
            let slots = slots_of(state, Category::Extras, settings);
            (0..slots.len()).any(|index| {
                focus::press::<Message>(Scope::Settings, index)
                    == Some(Message::Set(Change::MenuShowAll))
            })
        };
        // Only ids this version does not know (or cannot hide): every tick is set, nothing to
        // show again.
        let mut foreign = Settings::default();
        foreign.menu.hidden = vec!["future.thing".to_owned(), "settings.open".to_owned()];
        assert!(!offered(&mut state, &foreign));
        // With a known one too, the button clears that one and keeps the others.
        let mut mixed = foreign.clone();
        mixed
            .menu
            .hidden
            .insert(1, "case.evidence.toggle".to_owned());
        assert!(offered(&mut state, &mixed));
        let all = apply(&mut state, Message::Set(Change::MenuShowAll), &mixed);
        assert_eq!(all.menu.hidden, ["future.thing", "settings.open"]);
        focus::clear(Scope::Settings);
    }

    /// The pages with an "Advanced" block.
    const ADVANCED_PAGES: [Category; 9] = [
        Category::Appearance,
        Category::Terminal,
        Category::Meter,
        Category::Profiles,
        Category::Snippets,
        Category::Hosts,
        Category::Tunnels,
        Category::Extras,
        Category::Rules,
    ];

    /// Shows `category`, with a new item selected on the list pages whose block belongs to the
    /// item editor; the settings with that item.
    fn shown_with_an_item(state: &mut State, category: Category, settings: &Settings) -> Settings {
        state.category = category;
        let add = match category {
            Category::Profiles => Some(Message::Profiles(settings_profiles::Msg::Add)),
            Category::Snippets => Some(Message::Snippets(settings_snippets::Msg::Add)),
            Category::Tunnels => Some(Message::Tunnels(settings_tunnels::Msg::Add)),
            Category::Layouts => Some(Message::Workspaces(settings_workspaces::Msg::Add)),
            Category::Ai => Some(Message::Ai(crate::settings_ai::Msg::Add)),
            _ => None,
        };
        match add.map(|add| state.update(add, settings, &Keymap::default())) {
            Some(Outcome::Apply(added)) => added,
            // Nothing to add (a policy that holds the page): the page as it is.
            _ => settings.clone(),
        }
    }

    #[test]
    fn advanced_blocks_are_closed_until_opened_and_build_their_rows_only_then() {
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
        let keymap = Keymap::default();
        for category in ADVANCED_PAGES {
            let mut state = state();
            let settings = shown_with_an_item(&mut state, category, &Settings::default());
            let closed = slots_of(&mut state, category, &settings);
            let header = (0..closed.len())
                .find(|&i| {
                    focus::press::<Message>(Scope::Settings, i)
                        == Some(Message::ToggleAdvanced(category))
                })
                .unwrap_or_else(|| panic!("{category:?}: the header"));
            assert_eq!(closed[header].kind, focus::Kind::Press, "{category:?}");
            assert!(closed[header].tab_stop && closed[header].enabled);
            assert!(
                state
                    .rebuild_recorded(&settings, &keymap)
                    .iter()
                    .all(|seen| !seen.advanced),
                "{category:?}: nothing inside is built while it is closed"
            );
            // Opening scrolls to the block, then keeps its header in view.
            assert_eq!(
                state.update(Message::ToggleAdvanced(category), &settings, &keymap),
                Outcome::Nothing
            );
            assert!(state.advanced.contains(&category));
            assert_eq!(
                state.take_scroll_to(),
                [
                    settings_pages::ADVANCED_ID,
                    settings_pages::ADVANCED_HEADER_ID
                ]
            );
            assert!(state.take_scroll_to().is_empty(), "once");
            let open = slots_of(&mut state, category, &settings);
            assert_eq!(
                open[..=header],
                closed[..=header],
                "{category:?}: the block is at the end of the page"
            );
            assert!(
                state
                    .rebuild_recorded(&settings, &keymap)
                    .iter()
                    .any(|seen| seen.advanced),
                "{category:?}: rows inside"
            );
            // The rule log may have nothing to press here.
            if category != Category::Rules {
                assert!(open.len() > closed.len(), "{category:?}: controls inside");
            }
            // Closing scrolls nothing and leaves the page as it was.
            let _ = state.update(Message::ToggleAdvanced(category), &settings, &keymap);
            assert!(!state.advanced.contains(&category));
            assert!(state.take_scroll_to().is_empty());
            assert_eq!(slots_of(&mut state, category, &settings), closed);
        }
        focus::clear(Scope::Settings);
    }

    #[test]
    fn rows_the_policy_holds_are_never_behind_advanced() {
        crate::policy::set_policy_for_test(crate::policy::Policy::strictest());
        let keymap = Keymap::default();
        let mut locked = 0;
        for category in Category::ALL {
            let mut state = state();
            let settings = shown_with_an_item(&mut state, category, &Settings::default());
            state.advanced = Category::ALL.into_iter().collect();
            let recorded = state.rebuild_recorded(&settings, &keymap);
            for seen in recorded
                .iter()
                .filter(|seen| seen.kind == settings_pages::RecordKind::Locked)
            {
                locked += 1;
                assert!(!seen.advanced, "{category:?}: {seen:?}");
            }
        }
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
        assert!(locked > 0, "the strict policy locks something");
        focus::clear(Scope::Settings);
    }

    #[test]
    fn the_evidence_log_folder_and_retention_are_behind_advanced() {
        let keymap = Keymap::default();
        let mut state = state();
        let settings = shown_with_an_item(&mut state, Category::Terminal, &Settings::default());
        state.advanced.insert(Category::Terminal);
        let recorded = state.rebuild_recorded(&settings, &keymap);
        let advanced = |label: &str| {
            recorded
                .iter()
                .find(|seen| seen.label == label)
                .map(|seen| seen.advanced)
        };
        assert_eq!(advanced("Folder for evidence logs"), Some(true));
        assert_eq!(advanced("Delete evidence logs after"), Some(true));
        assert_eq!(advanced("Saved evidence logs"), Some(false));
        assert_eq!(advanced("Start automatically for hosts"), Some(false));
        let mut changed = Settings::default();
        changed.recording.folder = "/data/logs".into();
        changed.recording.keep_days = 30;
        assert_eq!(settings_pages::terminal_changed(&changed), 2);
        focus::clear(Scope::Settings);
    }

    #[test]
    fn the_advanced_headers_count_the_options_that_differ_from_the_default() {
        let default = Settings::default();
        assert_eq!(settings_pages::appearance_changed(&default), 0);
        assert_eq!(settings_pages::terminal_changed(&default), 0);
        assert_eq!(settings_meter::changed(&default.meter), 0);
        assert_eq!(settings_hosts::changed(&default), 0);
        assert_eq!(settings_extras::changed(&default.extras), 0);
        assert_eq!(
            settings_profiles::changed(&crate::profiles::Profile::default()),
            0
        );
        assert_eq!(
            settings_snippets::changed(&crate::snippets::Snippet::default()),
            0
        );
        assert_eq!(
            settings_tunnels::changed(&crate::tunnels::Tunnel::default()),
            0
        );

        let mut changed = default.clone();
        changed.appearance.blur = true;
        changed.shell.integration = false;
        changed.terminal.highlight_user_host = false;
        changed.notifications.finished_after_secs = 90;
        changed.meter.interval_ms = default.meter.interval_ms + 500;
        changed.meter.mount = "/home".into();
        changed.meter.vpn_by_type = false;
        changed.hosts.teleport = false;
        changed.broadcast.history_file = true;
        changed.extras.word_boundaries = crate::extras::WordBoundaries::Hosts;
        assert_eq!(settings_pages::appearance_changed(&changed), 1);
        assert_eq!(settings_pages::terminal_changed(&changed), 3);
        assert_eq!(settings_meter::changed(&changed.meter), 3);
        assert_eq!(settings_hosts::changed(&changed), 2);
        assert_eq!(settings_extras::changed(&changed.extras), 1);
        let profile = crate::profiles::Profile {
            args: vec!["-l".into()],
            env: vec![("EDITOR".into(), "vim".into())],
            ..crate::profiles::Profile::default()
        };
        assert_eq!(settings_profiles::changed(&profile), 2);
        let mut snippet = crate::snippets::Snippet::default();
        snippet.scope.local = true;
        assert_eq!(settings_snippets::changed(&snippet), 1);
        let tunnel = crate::tunnels::Tunnel {
            user: Some("deploy".into()),
            ssh_port: Some(2222),
            jump: vec!["bastion".into()],
            bind: "0.0.0.0".into(),
            ..crate::tunnels::Tunnel::default()
        };
        assert_eq!(settings_tunnels::changed(&tunnel), 4);
    }

    /// Rows a page builds that the search leaves out on purpose: the plugin master switch
    /// (the page hit leads there) and the areas of an export or import file.
    fn unlisted(page: Category, label: &str) -> bool {
        match page {
            Category::Plugins => label == "Plugins",
            Category::Transfer => crate::transfer::Area::ALL
                .iter()
                .any(|area| area.label() == label),
            _ => false,
        }
    }

    /// Anchors of the search that this fixture may not build: the meter offers a single
    /// network interface only when the computer has one that is not shown yet.
    const MAY_BE_ABSENT: &[&str] = &["Network of one interface"];

    /// Every page with every "Advanced" block open, each row that depends on another shown
    /// (images, notifications, dimming, start times, own word boundaries), the host files in a
    /// temporary folder and an item selected on the list pages: what the builders recorded.
    fn every_row_of(
        category: Category,
        dir: &crate::test_dir::TempDir,
    ) -> Vec<settings_pages::Recorded> {
        let mut state = State::with_hosts(settings_hosts::State::with_paths(
            Some(dir.join("hosts.toml")),
            Some(dir.join("history.json")),
        ));
        let mut base = Settings::default();
        base.terminal.images = true;
        base.notifications.enabled = true;
        base.extras.dim_inactive_panes = true;
        base.extras.block_timestamps = true;
        base.extras.word_boundaries = crate::extras::WordBoundaries::Custom;
        // With an AI provider, so the options that need one show.
        state.ai.data.config.providers = vec![a_provider()];
        let settings = shown_with_an_item(&mut state, category, &base);
        state.advanced = Category::ALL.into_iter().collect();
        state.rebuild_recorded(&settings, &Keymap::default())
    }

    /// An approved Ollama provider on this computer.
    fn a_provider() -> crate::ai::provider::Provider {
        crate::ai::provider::Provider {
            id: "p1".into(),
            name: "Here".into(),
            kind: crate::ai::provider::Kind::Ollama,
            url: "http://localhost:11434".into(),
            model: "m".into(),
            approved: Some("http://localhost:11434".into()),
        }
    }

    #[test]
    fn the_search_list_and_the_rows_of_the_pages_agree() {
        use settings_index::{Anchor, ENTRIES};
        use settings_pages::RecordKind;
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
        let dir = crate::test_dir::TempDir::new();
        for category in Category::ALL {
            let recorded = every_row_of(category, &dir);
            let entries: Vec<_> = ENTRIES
                .iter()
                .filter(|entry| entry.page == category)
                .collect();
            // Each row and heading the search leads to is built, and in the "Advanced" block
            // exactly when the list says so.
            for entry in &entries {
                let (kind, label) = match entry.anchor {
                    Anchor::Row(label) => (RecordKind::Row, label),
                    Anchor::Section(label) => (RecordKind::Section, label),
                    Anchor::Page => continue,
                };
                match recorded
                    .iter()
                    .find(|seen| seen.kind == kind && seen.label == label)
                {
                    Some(seen) => assert_eq!(
                        seen.advanced, entry.advanced,
                        "{category:?}: “{}” leads to “{label}”, advanced {}",
                        entry.label, seen.advanced
                    ),
                    None => assert!(
                        MAY_BE_ABSENT.contains(&label),
                        "{category:?}: “{label}” ({kind:?}) is not on the page"
                    ),
                }
            }
            // Each row of the program's own texts has its line in the list.
            for seen in recorded.iter().filter(|seen| {
                seen.kind == RecordKind::Row
                    && crate::i18n::tests::has_german(&seen.label)
                    && !unlisted(category, &seen.label)
            }) {
                assert!(
                    entries.iter().any(|entry| entry.label == seen.label
                        || matches!(entry.anchor, Anchor::Row(label) if label == seen.label)),
                    "{category:?}: the row “{}” has no line in settings_index::ENTRIES",
                    seen.label
                );
            }
        }
        focus::clear(Scope::Settings);
    }

    /// Row labels and headings read alike on every page: a capital first letter, no final
    /// period or colon (hints carry the sentences).
    #[test]
    fn the_labels_of_the_pages_share_one_form() {
        use settings_pages::RecordKind;
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
        let dir = crate::test_dir::TempDir::new();
        for category in Category::ALL {
            for seen in every_row_of(category, &dir) {
                if matches!(seen.kind, RecordKind::Row | RecordKind::Section) {
                    let label = &seen.label;
                    assert!(
                        label.starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit())
                            && !label.ends_with(['.', ':']),
                        "{category:?}: “{label}”"
                    );
                }
            }
        }
        focus::clear(Scope::Settings);
    }

    #[test]
    fn a_search_hit_opens_its_page_and_block_and_highlights_the_row() {
        use settings_pages::RecordKind;
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
        let settings = Settings::default();
        let keymap = Keymap::default();
        let mut state = state();
        let _ = state.update(Message::Select(Category::Terminal), &settings, &keymap);

        // One character searches nothing and keeps the page.
        let _ = state.update(Message::SearchInput("l".into()), &settings, &keymap);
        assert!(!state.searching() && state.hits.is_empty());
        let _ = state.update(Message::SearchInput("blur".into()), &settings, &keymap);
        assert!(state.searching());
        let index = state
            .hits
            .iter()
            .copied()
            .find(|&index| settings_index::ENTRIES[index].label == "Blur behind the terminal")
            .expect("the blur is found");
        // The panel shows the hits, one press per hit (the field first).
        state.rebuild(&settings, &keymap);
        let presses = (0..focus::slots(Scope::Settings).len())
            .filter_map(|i| focus::press::<Message>(Scope::Settings, i))
            .filter(|message| matches!(message, Message::SearchOpen(_)))
            .count();
        assert_eq!(presses, state.hits.len());

        assert_eq!(
            state.update(Message::SearchOpen(index), &settings, &keymap),
            Outcome::Nothing
        );
        assert_eq!(state.category, Category::Appearance);
        assert!(state.advanced.contains(&Category::Appearance));
        assert_eq!(state.target, Some(index));
        assert!(state.search.is_empty() && state.hits.is_empty());
        assert_eq!(state.take_scroll_to(), [settings_pages::SEARCH_TARGET_ID]);
        let recorded = state.rebuild_recorded(&settings, &keymap);
        let targets: Vec<_> = recorded
            .iter()
            .filter(|seen| seen.kind == RecordKind::Target)
            .collect();
        assert_eq!(targets.len(), 1, "{recorded:?}");
        assert_eq!(targets[0].label, "Blur behind the terminal");
        assert!(targets[0].advanced);
        // The highlight lasts through focus moves, not through the next change.
        let _ = state.update(Message::FieldBlurred, &settings, &keymap);
        assert_eq!(state.target, Some(index));
        let _ = state.update(Message::Select(Category::General), &settings, &keymap);
        assert_eq!(state.target, None);

        // A page hit scrolls nothing; Enter in the field opens the best hit.
        let _ = state.update(
            Message::SearchInput("keyboard shortcuts".into()),
            &settings,
            &keymap,
        );
        let first = *state.hits.first().expect("a hit");
        let _ = state.update(Message::SearchSubmit, &settings, &keymap);
        assert_eq!(state.category, settings_index::ENTRIES[first].page);
        assert_eq!(state.target, Some(first));
        if settings_index::ENTRIES[first].anchor == settings_index::Anchor::Page {
            assert!(state.take_scroll_to().is_empty());
        }
        // Nothing found: Enter does nothing, the panel says so.
        let _ = state.update(
            Message::SearchInput("qqqqxxxzzz".into()),
            &settings,
            &keymap,
        );
        assert!(state.searching() && state.hits.is_empty());
        let shown = state.category;
        assert_eq!(
            state.update(Message::SearchSubmit, &settings, &keymap),
            Outcome::Nothing
        );
        assert_eq!(state.category, shown);
        state.rebuild(&settings, &keymap);

        // Choosing a page ends the search.
        let _ = state.update(Message::SearchInput("cursor".into()), &settings, &keymap);
        let _ = state.update(Message::Select(Category::Meter), &settings, &keymap);
        assert!(state.search.is_empty() && state.hits.is_empty());

        // Ctrl+F puts the ring on the field; Escape there empties it first, then leaves it.
        assert!(State::is_search_chord(
            &Key::Character("f".into()),
            Modifiers::CTRL
        ));
        assert!(!State::is_search_chord(
            &Key::Character("f".into()),
            Modifiers::CTRL | Modifiers::SHIFT
        ));
        assert!(!State::is_search_chord(
            &Key::Character("g".into()),
            Modifiers::CTRL
        ));
        state.rebuild(&settings, &keymap);
        state.focus_search();
        assert_eq!(state.focus.current(), Some(SEARCH_STOP));
        assert!(state.focus.in_text());
        let _ = state.update(Message::SearchInput("tab".into()), &settings, &keymap);
        assert!(state.escape_consumed());
        assert!(state.search.is_empty());
        assert_eq!(state.focus.current(), Some(SEARCH_STOP));
        assert!(state.escape_consumed());
        assert!(!state.focus.in_text());
        assert!(
            !state.escape_consumed(),
            "the next Escape closes the dialog"
        );
        focus::clear(Scope::Settings);
    }

    #[test]
    fn arrows_choose_segments_and_step_values_and_the_sidebar_shows_pages() {
        let settings = Settings::default();
        let mut state = state();
        let slots = slots_of(&mut state, Category::General, &settings);
        // Language: the chosen segment is the tab stop; Right chooses the next one.
        let language: Vec<usize> = (0..slots.len())
            .filter(|&i| {
                matches!(
                    focus::press::<Message>(Scope::Settings, i),
                    Some(Message::Set(Change::Language(_)))
                )
            })
            .collect();
        assert_eq!(language.len(), 3);
        state.focus.set(language[0], &slots);
        let (message, _) = state.key(
            &Key::Named(iced::keyboard::key::Named::ArrowRight),
            Modifiers::empty(),
        );
        assert_eq!(
            message,
            Some(Message::Set(Change::Language(LanguageSetting::English)))
        );
        assert_eq!(state.focus.current(), Some(language[1]));
        let (message, _) = state.key(
            &Key::Named(iced::keyboard::key::Named::ArrowUp),
            Modifiers::empty(),
        );
        assert_eq!(
            message,
            Some(Message::Set(Change::Language(LanguageSetting::Auto)))
        );
        let (message, _) = state.key(
            &Key::Named(iced::keyboard::key::Named::ArrowLeft),
            Modifiers::empty(),
        );
        assert_eq!(
            message,
            Some(Message::Set(Change::Language(LanguageSetting::German))),
            "wraps"
        );

        // The sidebar: Down shows the next page and keeps the ring in the sidebar.
        state.focus.set(1, &slots);
        let (message, _) = state.key(
            &Key::Named(iced::keyboard::key::Named::ArrowDown),
            Modifiers::empty(),
        );
        assert_eq!(message, Some(Message::Select(Category::Appearance)));
        assert_eq!(
            state.update(
                Message::Select(Category::Appearance),
                &settings,
                &Keymap::default()
            ),
            Outcome::Nothing
        );
        assert_eq!(
            state.focus.current(),
            Some(2),
            "the ring stays on the category list"
        );
        // A page change by the mouse forgets a ring that was inside the old page.
        state.focus.set(SIDEBAR_STOPS, &slots);
        let _ = state.update(
            Message::Select(Category::Terminal),
            &settings,
            &Keymap::default(),
        );
        assert_eq!(state.focus.current(), None);

        // Steppers: Left and Down make less, Right and Up more.
        let terminal = slots_of(&mut state, Category::Terminal, &settings);
        let scrollback = terminal
            .iter()
            .position(|slot| slot.kind == focus::Kind::Adjust)
            .unwrap();
        state.focus.set(scrollback, &terminal);
        let (more, _) = state.key(
            &Key::Named(iced::keyboard::key::Named::ArrowRight),
            Modifiers::empty(),
        );
        assert_eq!(
            more,
            Some(Message::Set(Change::ScrollbackLines(
                settings.terminal.scrollback_lines + 1000
            )))
        );
        let (less, _) = state.key(
            &Key::Named(iced::keyboard::key::Named::ArrowDown),
            Modifiers::empty(),
        );
        assert_eq!(
            less,
            Some(Message::Set(Change::ScrollbackLines(
                settings.terminal.scrollback_lines - 1000
            )))
        );
        let (up, _) = state.key(
            &Key::Named(iced::keyboard::key::Named::ArrowUp),
            Modifiers::empty(),
        );
        assert_eq!(up, more);
        // Enter on a stepper does nothing.
        let (none, _) = state.key(
            &Key::Named(iced::keyboard::key::Named::Enter),
            Modifiers::empty(),
        );
        assert_eq!(none, None);
    }

    #[test]
    fn the_arrow_keys_walk_through_the_scheme_cards_in_reading_order() {
        use crate::schemes::{self, CustomDef};
        let settings = Settings::default();
        // Two custom schemes make the grid longer than the built-ins (and the last row short).
        let make = |stem: &str| {
            schemes::intern(CustomDef {
                id: format!("custom:{stem}"),
                name: format!("Grid {stem}"),
                light: false,
                tokens: *schemes::Scheme::Graphite.tokens(),
                palette: schemes::Scheme::Graphite.palette().clone(),
            })
            .unwrap()
        };
        schemes::set_custom(vec![make("grid-a"), make("grid-b")]);
        let mut state = state();
        let slots = slots_of(&mut state, Category::Appearance, &settings);
        let cards: Vec<usize> = (0..slots.len())
            .filter(|&i| {
                matches!(
                    focus::press::<Message>(Scope::Settings, i),
                    Some(Message::Set(Change::Scheme(_)))
                )
            })
            .collect();
        let choices = crate::settings_pages::scheme_choices();
        assert_eq!(cards.len(), choices.len());
        assert_eq!(
            choices.len(),
            schemes::BUILT_IN.len() + 1 + 2,
            "the built-ins, following the system, two custom schemes"
        );
        assert_eq!(
            choices[2].0,
            crate::config::SchemeSetting::System,
            "Patina Dark, Patina Light, then system"
        );
        assert_eq!(
            choices.last().unwrap().1,
            "Grid grid-b",
            "custom schemes come last"
        );
        assert!(
            slots[cards[0]].tab_stop && cards[1..].iter().all(|&i| !slots[i].tab_stop),
            "Tab stops at the chosen card only"
        );
        // Right and Down move forward through the cards, Left and Up back; the ends wrap.
        state.focus.set(cards[0], &slots);
        for (n, (setting, _)) in choices.iter().enumerate().skip(1) {
            let (message, _) = state.key(
                &Key::Named(iced::keyboard::key::Named::ArrowRight),
                Modifiers::empty(),
            );
            assert_eq!(
                message,
                Some(Message::Set(Change::Scheme(*setting))),
                "card {n}"
            );
        }
        let (message, _) = state.key(
            &Key::Named(iced::keyboard::key::Named::ArrowDown),
            Modifiers::empty(),
        );
        assert_eq!(
            message,
            Some(Message::Set(Change::Scheme(choices[0].0))),
            "wraps to the first card"
        );
        let (message, _) = state.key(
            &Key::Named(iced::keyboard::key::Named::ArrowLeft),
            Modifiers::empty(),
        );
        assert_eq!(
            message,
            Some(Message::Set(Change::Scheme(choices.last().unwrap().0))),
            "and back to the last"
        );
        let (message, _) = state.key(
            &Key::Named(iced::keyboard::key::Named::ArrowUp),
            Modifiers::empty(),
        );
        assert_eq!(
            message,
            Some(Message::Set(Change::Scheme(choices[choices.len() - 2].0)))
        );
        // The page builds with the longer grid in every scheme (it scrolls).
        for scheme in schemes::BUILT_IN {
            crate::colors::set_scheme(scheme);
            state.rebuild(&settings, &Keymap::default());
            let _ = state.view(&settings, &Keymap::default(), &ManualCheck::Idle, 1.0);
        }
        crate::colors::set_scheme(crate::colors::Scheme::PatinaDark);
        schemes::set_custom(Vec::new());
    }

    #[test]
    fn every_page_builds_with_the_ring_on_any_control_in_every_scheme_and_scales() {
        use crate::colors::{self, Scheme};
        let _ = crate::view::measure_cell(14.0);
        let settings = Settings::default();
        for scheme in crate::schemes::BUILT_IN {
            colors::set_scheme(scheme);
            for scale in [70, 200] {
                theme::dim::with_ui_scale(scale, || {
                    for category in Category::ALL {
                        let mut state = state();
                        let slots = slots_of(&mut state, category, &settings);
                        for index in [0, slots.len() / 2, slots.len() - 1] {
                            state.focus.set(index, &slots);
                            state.rebuild(&settings, &Keymap::default());
                            let _ =
                                state.view(&settings, &Keymap::default(), &ManualCheck::Idle, 1.0);
                        }
                    }
                });
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
    }

    #[test]
    fn categories_come_in_the_specified_order() {
        let labels: Vec<_> = Category::ALL.iter().map(|c| c.label()).collect();
        assert_eq!(
            labels,
            [
                "General",
                "Layouts",
                "Appearance",
                "Performance meter",
                "Terminal",
                "Profiles",
                "Keyboard shortcuts",
                "Hosts & Broadcast",
                "Tunnels",
                "VPN",
                "Remote access",
                "Privacy",
                "Secrets",
                "Policy",
                "Rights",
                "Snippets",
                "Rules",
                "Extras",
                "Team library",
                "AI assistant",
                "Plugins",
                "System",
                "Export & Import",
            ]
        );
        let sections: Vec<_> = Section::ALL.iter().map(|s| s.label()).collect();
        assert_eq!(
            sections,
            [
                "General",
                "Appearance",
                "Terminal",
                "Connections",
                "Security & privacy",
                "Tools",
                "Plugins",
                "Advanced",
            ]
        );
    }

    #[test]
    fn all_pages_build_in_both_languages() {
        let _ = crate::view::measure_cell(14.0);
        let keymap = Keymap::default();
        let mut settings = Settings::default();
        settings.appearance.font_family = Some("Not Installed Mono".into());
        for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_language(language);
            let mut state = State::new();
            // Every "Advanced" block closed, then open.
            for open in [false, true] {
                state.advanced = if open {
                    Category::ALL.into_iter().collect()
                } else {
                    BTreeSet::new()
                };
                for category in Category::ALL {
                    state.category = category;
                    let _ = state.view(&settings, &keymap, &ManualCheck::Idle, 1.0);
                    let _ = state.panel(
                        &settings,
                        &keymap,
                        &ManualCheck::Idle,
                        preferred_size(),
                        1.0,
                    );
                }
            }
            state.edits = Edits {
                font_size: Some("x".into()),
                scrollback: Some("-1".into()),
                ui_scale: Some("5".into()),
            };
            let _ = state.panel(
                &settings,
                &keymap,
                &ManualCheck::Idle,
                preferred_size(),
                1.0,
            );
        }
        crate::i18n::set_language(crate::i18n::Lang::En);
    }

    #[test]
    fn sections_have_their_own_icons_and_every_page_one_section() {
        for (i, a) in Section::ALL.iter().enumerate() {
            for b in &Section::ALL[i + 1..] {
                assert_ne!(a.glyph(), b.glyph(), "{a:?} and {b:?}");
            }
        }
        // Each page is in exactly one section, in the order of `Category::ALL`.
        let pages: Vec<Category> = Section::ALL
            .iter()
            .flat_map(|section| section.pages().iter().copied())
            .collect();
        assert_eq!(pages, Category::ALL);
        for page in Category::ALL {
            assert!(page.section().pages().contains(&page));
        }
    }

    #[test]
    fn every_page_builds_in_every_scheme() {
        use crate::colors::{self, Scheme};
        let _ = crate::view::measure_cell(14.0);
        let keymap = Keymap::default();
        let settings = Settings::default();
        for scheme in crate::schemes::BUILT_IN {
            colors::set_scheme(scheme);
            let mut state = State::with_hosts(settings_hosts::State::with_paths(None, None));
            for category in Category::ALL {
                state.category = category;
                let _ = state.view(&settings, &keymap, &ManualCheck::Idle, 1.0);
                let _ = state.panel(
                    &settings,
                    &keymap,
                    &ManualCheck::Idle,
                    preferred_size(),
                    1.0,
                );
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
    }

    #[test]
    fn config_location_uses_the_home_shorthand() {
        let home = Path::new("/home/a");
        assert_eq!(
            config_location(
                Some(Path::new("/home/a/.config/patina/config.toml")),
                Some(home)
            ),
            "~/.config/patina/config.toml"
        );
        assert_eq!(
            config_location(Some(Path::new("/etc/patina/config.toml")), Some(home)),
            "/etc/patina/config.toml"
        );
        assert_eq!(
            config_location(Some(Path::new("/home/a/.config/patina/config.toml")), None),
            "/home/a/.config/patina/config.toml"
        );
        assert_eq!(config_location(None, Some(home)), "the config file");
    }

    #[test]
    fn panel_fits_into_small_windows() {
        let size = |window| panel_rect(window, DialogPlace::default()).size();
        assert_eq!(size(Size::new(1920.0, 1080.0)), preferred_size());
        assert_eq!(size(Size::new(500.0, 300.0)), Size::new(468.0, 268.0));
        assert_eq!(size(Size::new(10.0, 10.0)), Size::new(0.0, 0.0));
    }

    /// The index of the search entry with `label` on `page`.
    fn entry_of(page: Category, label: &str) -> usize {
        settings_index::ENTRIES
            .iter()
            .position(|entry| entry.page == page && entry.label == label)
            .expect("listed")
    }

    #[test]
    fn a_search_hit_on_the_shown_page_leaves_no_control_under_the_ring() {
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
        let settings = Settings::default();
        let keymap = Keymap::default();
        let mut state = state();
        let _ = state.update(Message::Select(Category::Terminal), &settings, &keymap);
        let _ = state.update(
            Message::SearchInput("scrollback".into()),
            &settings,
            &keymap,
        );
        let index = entry_of(Category::Terminal, "Scrollback lines");
        assert!(state.hits.contains(&index));
        state.rebuild(&settings, &keymap);
        let slots = focus::slots(Scope::Settings);
        let at = (0..slots.len())
            .find(|&i| {
                focus::press::<Message>(Scope::Settings, i) == Some(Message::SearchOpen(index))
            })
            .expect("the hit is a control");
        state.focus.set(at, &slots);
        let _ = state.update(Message::SearchOpen(index), &settings, &keymap);
        assert_eq!(state.category, Category::Terminal);
        assert_eq!(state.focus.current(), None, "Enter presses nothing now");
        focus::clear(Scope::Settings);
    }

    #[test]
    fn a_rules_hit_closes_an_unchanged_rule_editor_and_keeps_a_changed_one() {
        use settings_pages::RecordKind;
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
        let settings = Settings::default();
        let keymap = Keymap::default();
        let index = entry_of(Category::Rules, "Run without asking");
        let mut state = state();
        let _ = state.update(Message::Select(Category::Rules), &settings, &keymap);
        state.rules.editor = Some(settings_rules::Editor::new(
            None,
            crate::rule_form::Form::default(),
        ));
        let _ = state.update(Message::SearchOpen(index), &settings, &keymap);
        assert!(state.rules.editor.is_none());
        let recorded = state.rebuild_recorded(&settings, &keymap);
        let targets: Vec<_> = recorded
            .iter()
            .filter(|seen| seen.kind == RecordKind::Target)
            .collect();
        assert_eq!(targets.len(), 1, "{recorded:?}");
        // Changes are never dropped: the editor stays and says why.
        let form = crate::rule_form::Form {
            name: "Disk".to_owned(),
            ..Default::default()
        };
        state.rules.editor = Some(settings_rules::Editor::new(None, form));
        let _ = state.update(Message::SearchOpen(index), &settings, &keymap);
        let editor = state.rules.editor.as_ref().expect("kept");
        assert_eq!(editor.form.name, "Disk");
        assert!(editor.error.is_some());
        focus::clear(Scope::Settings);
    }

    #[test]
    fn the_tunnel_hosts_arriving_keep_the_search_highlight() {
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
        let settings = Settings::default();
        let keymap = Keymap::default();
        let index = entry_of(Category::Tunnels, "Jump hosts (optional)");
        let mut state = state();
        let _ = state.update(Message::SearchOpen(index), &settings, &keymap);
        assert_eq!(state.target, Some(index));
        let _ = state.update(
            Message::Tunnels(settings_tunnels::Msg::Hosts(Vec::new())),
            &settings,
            &keymap,
        );
        assert_eq!(state.target, Some(index));
    }
}
