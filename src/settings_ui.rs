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

use crate::present_view::text_input;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;

use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, mouse_area, responsive, row, scrollable, space, stack};
use iced::{
    mouse, Alignment, Background, Border, Element, Length, Padding, Point, Rectangle, Size,
    Subscription, Task,
};

use crate::config::{DialogPlace, GroupLayout, SchemeSetting, Settings};
use crate::focus::{self, Effect, Scope, Spec};
use crate::fonts;
use crate::i18n::{fill, tr};
use crate::keymap::Keymap;
use crate::modules::secrets::settings as settings_secrets;
use crate::overlay::{self, Place};
use crate::settings_app::{self, items, page as app_page, search as app_search, terms};
use crate::settings_editor;
use crate::settings_extras;
use crate::settings_hosts;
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
use crate::settings_save::{self, PageMode};
use crate::settings_selections;
use crate::settings_snippets;
use crate::settings_transfer;
use crate::settings_tunnels;
use crate::settings_vpn;
use crate::settings_workspaces;
use crate::theme::{self, dim};
use crate::tip;
use crate::ui;
use crate::update_card::Help;

/// Id of the scrollable around a page.
pub(crate) const PAGE_SCROLL: &str = "settings-page";
/// The category list, which scrolls in a low window or at a large interface size.
const SIDEBAR_SCROLL: &str = "settings-sidebar";
/// The id of the search field at the top of the sidebar.
pub const SEARCH_FIELD: &str = "settings-search";
/// The focus stop of the search field: the first of the dialog.
pub const SEARCH_STOP: usize = 0;

/// Preferred height of the panel (design 5); the width is `dim::settings_width`.
/// The panel shrinks with the window.
const PANEL_HEIGHT: f32 = 780.0;
/// Space kept free around the panel.
const PANEL_MARGIN: f32 = 16.0;
/// The smallest panel (design pixels) a drag leaves; a smaller window makes it smaller still.
const MIN_PANEL: Size = Size::new(640.0, 420.0);

/// Preferred size of the panel.
fn preferred_size() -> Size {
    Size::new(dim::settings_width(), dim::scaled(PANEL_HEIGHT))
}

/// The pages, in the order of the navigation (see [`Section`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Category {
    General,
    Layouts,
    Appearance,
    /// The theme editor (see `theme_editor.rs`).
    Theme,
    Meter,
    Terminal,
    Profiles,
    Keys,
    Hosts,
    /// The connection checks (`modules/checks/settings.rs`), their own page beside the hosts.
    HostChecks,
    Tunnels,
    Vpn,
    /// Remote access: paired devices, relays, sharing (see `remote/`).
    Remote,
    /// Presentation mode.
    Privacy,
    /// The entries of the password manager and its sources (KeePass and the others).
    SecretsEntries,
    /// Patina Secrets: the vault (see `modules/secrets/settings.rs`).
    Secrets,
    /// Access to secrets by scripts.
    SecretsScripts,
    /// When the vault locks by itself, the notice after it, pending accesses (mockup 06).
    SecretsLock,
    Policy,
    /// The answers to the rights questions and the audit log (see `settings_rights.rs`).
    Rights,
    Snippets,
    Rules,
    Extras,
    /// Team libraries (see `settings_library.rs`).
    Library,
    /// The AI assistant: providers and models (see `modules/ai/settings.rs`).
    Ai,
    /// What the AI agent may do, and its autonomous mode (see `settings_agent.rs`).
    AiRights,
    /// How data is classified before it reaches the AI (the levels).
    AiLevels,
    Plugins,
    /// Which modules are on (see `modules/page.rs`).
    Modules,
    /// Program-wide options for experts: one instance, the log level, software rendering.
    System,
    Transfer,
}

impl Category {
    /// Every page, in the order of the navigation.
    pub const ALL: [Category; 31] = [
        Category::General,
        Category::Appearance,
        Category::Keys,
        Category::Layouts,
        Category::Theme,
        Category::Meter,
        Category::Transfer,
        Category::Terminal,
        Category::Profiles,
        Category::Extras,
        Category::Snippets,
        Category::Rules,
        Category::Library,
        Category::Hosts,
        Category::HostChecks,
        Category::Tunnels,
        Category::Vpn,
        Category::Remote,
        Category::SecretsEntries,
        Category::Secrets,
        Category::SecretsLock,
        Category::SecretsScripts,
        Category::Ai,
        Category::AiRights,
        Category::AiLevels,
        Category::Plugins,
        Category::Modules,
        Category::Privacy,
        Category::Rights,
        Category::Policy,
        Category::System,
    ];

    /// English name of the page (the translation key).
    pub const fn english_label(self) -> &'static str {
        match self {
            Category::General => "General",
            Category::Appearance => "Appearance",
            Category::Terminal => "Terminal",
            Category::Theme => "Theme editor",
            Category::Meter => "Performance meter",
            Category::Profiles => "Profiles",
            Category::Snippets => "Snippets",
            Category::Layouts => "Layouts & workspaces",
            Category::Hosts => "Hosts & Broadcast",
            Category::HostChecks => "Connection checks",
            Category::Tunnels => "Tunnels",
            Category::Vpn => "VPN",
            Category::Remote => "Relay & sharing",
            Category::Privacy => "Presentation mode",
            Category::SecretsEntries => "Entries & sources",
            Category::Secrets => "Vault",
            Category::SecretsLock => "Locking & notices",
            Category::SecretsScripts => "Scripts & access",
            Category::Extras => "Extras",
            Category::Keys => "Keyboard shortcuts",
            Category::Rules => "Rules",
            Category::Library => "Team library",
            Category::Plugins => "Plugins",
            Category::Modules => "Modules",
            Category::Ai => "Providers & models",
            Category::AiRights => "Rights & autonomous mode",
            Category::AiLevels => "Classification",
            Category::System => "System",
            Category::Transfer => "Export & Import",
            Category::Policy => "Policy",
            Category::Rights => "Rights & log",
        }
    }

    /// Name of the page (its tab, and where a search hit is).
    pub fn label(self) -> &'static str {
        tr(self.english_label())
    }

    /// The module that owns the page: switched off, the page is gone (`core`: always there).
    pub const fn owner(self) -> &'static str {
        match self {
            Category::Ai | Category::AiRights | Category::AiLevels => "ai",
            Category::Tunnels | Category::Vpn => "tunnels",
            Category::Remote => "relay",
            Category::SecretsEntries
            | Category::Secrets
            | Category::SecretsLock
            | Category::SecretsScripts => "secrets",
            _ => "core",
        }
    }

    /// The group of the navigation the page belongs to.
    pub fn section(self) -> Section {
        Section::ALL
            .into_iter()
            .find(|section| section.pages().contains(&self))
            .unwrap_or(Section::General)
    }

    /// How the page saves: at once, or after "Apply" (see `settings_save.rs`).
    pub const fn mode(self) -> PageMode {
        match self {
            Category::SecretsEntries
            | Category::Secrets
            | Category::SecretsLock
            | Category::SecretsScripts
            | Category::Remote
            | Category::Policy
            | Category::Rights
            | Category::Ai
            | Category::AiRights
            | Category::Plugins => PageMode::Confirm,
            _ => PageMode::Immediate,
        }
    }

    /// Whether the cards of the page may stand in two columns: not the pages that are a list
    /// beside its editor, which need the width.
    pub const fn two_columns(self) -> bool {
        !matches!(
            self,
            Category::Profiles
                | Category::Snippets
                | Category::Layouts
                | Category::Rules
                | Category::SecretsEntries
                | Category::Tunnels
                | Category::Vpn
                | Category::Keys
                | Category::Library
                | Category::Plugins
                | Category::Rights
        )
    }

    /// The icon of the page in the navigation (a sub-page shows it, a group its own).
    pub const fn icon(self) -> ui::Name {
        match self {
            Category::General => ui::Name::Sliders,
            Category::Layouts => ui::Name::Grid,
            Category::Appearance | Category::Theme => ui::Name::Palette,
            Category::Meter => ui::Name::Clock,
            Category::Terminal => ui::Name::Terminal,
            Category::Profiles => ui::Name::Server,
            Category::Keys => ui::Name::Keyboard,
            Category::Hosts => ui::Name::Server,
            Category::HostChecks => ui::Name::Check,
            Category::Tunnels | Category::Vpn => ui::Name::Links,
            Category::Remote => ui::Name::Share,
            Category::Privacy => ui::Name::EyeOff,
            Category::SecretsEntries => ui::Name::Key,
            Category::Secrets => ui::Name::Lock,
            Category::SecretsLock => ui::Name::Clock,
            Category::SecretsScripts => ui::Name::Terminal,
            Category::Policy => ui::Name::Shield,
            Category::Rights => ui::Name::Lock,
            Category::Snippets => ui::Name::Pencil,
            Category::Rules => ui::Name::Refresh,
            Category::Extras => ui::Name::Sparkles,
            Category::Library => ui::Name::Folder,
            Category::Ai => ui::Name::Sparkles,
            Category::AiRights => ui::Name::Shield,
            Category::AiLevels => ui::Name::Eye,
            Category::Plugins => ui::Name::Plug,
            Category::Modules => ui::Name::Grid,
            Category::System => ui::Name::Gear,
            Category::Transfer => ui::Name::Download,
        }
    }

    /// One line under the title of the page, and how its changes are saved.
    pub fn description(self) -> String {
        let what = tr(match self {
            Category::General => "Start, updates, notifications and everyday behaviour.",
            Category::Layouts => "Saved arrangements of tabs and panes, and workspaces.",
            Category::Appearance => "Colour scheme, accent, font and window look.",
            Category::Theme => {
                "Your own color schemes: edit with a live preview, import and export."
            }
            Category::Meter => "The performance meter in the status bar.",
            Category::Terminal => "Scrollback, cursor, bell, selection and the input editor.",
            Category::Profiles => "Shells, environments and colours per profile.",
            Category::Keys => "Keyboard shortcuts and their conflicts.",
            Category::Hosts => "Host lists, broadcast to several panes and checks when connecting.",
            Category::HostChecks => "Which hosts are checked, how often, and which checks run.",
            Category::Tunnels => "SSH tunnels that start with a host or on demand.",
            Category::Vpn => "VPN profiles and when they connect.",
            Category::Remote => "Paired devices, relays and sharing of sessions.",
            Category::Privacy => "What presentation mode masks on the screen.",
            Category::SecretsEntries => {
                "The entries of all unlocked sources: search, copy, details; the sources themselves."
            }
            Category::Secrets => "The vault: unlock, protection and backups.",
            Category::SecretsScripts => "Which scripts may read secrets, and how they ask.",
            Category::SecretsLock => {
                "When the vault locks, the notice after it and waiting accesses."
            }
            Category::Policy => "What the system policy of your administrator holds.",
            Category::Rights => "Answers given to plugins and the AI, and the audit log.",
            Category::Snippets => "Text and commands you insert with a key or the palette.",
            Category::Rules => "Actions that run when output matches a pattern.",
            Category::Extras => "Small comforts: copying, selection, dimming and more.",
            Category::Library => "Libraries of snippets and runbooks shared with a team.",
            Category::Ai => "Providers, models and the semantic search.",
            Category::AiRights => "What the AI agent may do, where it runs and its autonomous mode.",
            Category::AiLevels => "How data is classified before it reaches the AI.",
            Category::Plugins => "Installed plugins, their rights and repositories.",
            Category::Modules => "Switch parts of Patina on or off.",
            Category::System => "Program-wide options for experts and the tool check.",
            Category::Transfer => "Export and import your settings.",
        });
        let how = match self.mode() {
            PageMode::Immediate => tr("Changes apply immediately."),
            PageMode::Confirm => {
                tr("Sensitive page: setting changes wait for “Apply”; actions ask on their own.")
            }
        };
        format!("{what} {how}")
    }
}

/// The groups of the navigation: eight main entries and "Advanced". A group with more than one
/// page shows them as sub-pages below it while it is the shown one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    General,
    Terminal,
    Automation,
    Connections,
    Passwords,
    Ai,
    Extensions,
    Security,
    Advanced,
}

impl Section {
    pub const ALL: [Section; 9] = [
        Section::General,
        Section::Terminal,
        Section::Automation,
        Section::Connections,
        Section::Passwords,
        Section::Ai,
        Section::Extensions,
        Section::Security,
        Section::Advanced,
    ];

    pub fn label(self) -> &'static str {
        tr(match self {
            Section::General => "General",
            Section::Terminal => "Terminal",
            Section::Automation => "Snippets & automation",
            Section::Connections => "Connections",
            Section::Passwords => "Password manager",
            Section::Ai => "AI assistant",
            Section::Extensions => "Plugins & modules",
            Section::Security => "Security & privacy",
            Section::Advanced => "Advanced",
        })
    }

    /// The pages of the group, in the order of the sub-pages (the first opens).
    pub const fn pages(self) -> &'static [Category] {
        match self {
            Section::General => &[
                Category::General,
                Category::Appearance,
                Category::Keys,
                Category::Layouts,
                Category::Theme,
                Category::Meter,
                Category::Transfer,
            ],
            Section::Terminal => &[Category::Terminal, Category::Profiles, Category::Extras],
            Section::Automation => &[Category::Snippets, Category::Rules, Category::Library],
            Section::Connections => &[
                Category::Hosts,
                Category::HostChecks,
                Category::Tunnels,
                Category::Vpn,
                Category::Remote,
            ],
            Section::Passwords => &[
                Category::SecretsEntries,
                Category::Secrets,
                Category::SecretsLock,
                Category::SecretsScripts,
            ],
            Section::Ai => &[Category::Ai, Category::AiRights, Category::AiLevels],
            Section::Extensions => &[Category::Plugins, Category::Modules],
            Section::Security => &[Category::Privacy, Category::Rights, Category::Policy],
            Section::Advanced => &[Category::System],
        }
    }

    /// The icon in the navigation.
    pub const fn icon(self) -> ui::Name {
        match self {
            Section::General => ui::Name::Sliders,
            Section::Terminal => ui::Name::Terminal,
            Section::Automation => ui::Name::Pencil,
            Section::Connections => ui::Name::Server,
            Section::Passwords => ui::Name::Key,
            Section::Ai => ui::Name::Sparkles,
            Section::Extensions => ui::Name::Plug,
            Section::Security => ui::Name::Shield,
            Section::Advanced => ui::Name::Gear,
        }
    }

    /// A page of the group confirms its changes first: the lock in the navigation.
    pub fn locked(self) -> bool {
        self.pages()
            .iter()
            .any(|page| page.mode() == PageMode::Confirm)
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
    pub fn interaction(self) -> mouse::Interaction {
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
    Scheme(SchemeSetting),
    FontFamily(Option<String>),
    /// New panes start with the input editor.
    EditorEnabled(bool),
    /// Show the newest matching command grey after the cursor.
    EditorSuggestions(bool),
    /// Where the input history is kept.
    EditorHistory(crate::config::HistoryMode),
    /// Commands kept per host in the input history.
    EditorHistoryMax(u32),
    /// Folder for recordings (empty: the default).
    RecordingFolder(String),
    /// Days old recordings are kept (0: forever).
    RecordingKeepDays(u32),
    /// Host patterns that start the evidence log by themselves (empty: never).
    RecordingAutoHosts(String),
    /// A redaction category ticked by default (export, "Copy block as evidence") or not.
    RecordingRedact(crate::modules::case::evidence::redact::Category, bool),
    /// The own redaction patterns.
    RecordingRedactPatterns(Vec<String>),
    /// A category presentation mode masks, or not.
    PresentationMask(crate::modules::case::evidence::redact::Category, bool),
    HostsSshConfig(bool),
    HostsLists(bool),
    HostsHistory(bool),
    HostsTeleport(bool),
    HostsPerTab(u32),
    HostsLayout(GroupLayout),
    HostsKeepEnded(bool),
    // Shared ssh connections
    HostsShare(bool),
    /// A `[checks]` setting (see `modules/checks/settings.rs`).
    Checks(crate::modules::checks::settings::ChecksChange),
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
    /// Where the AI agent's read commands run.
    AgentPlace(crate::modules::ai::rights::ExecPlace),
    AgentKeepHistory(crate::modules::ai::rights::KeepHistory),
    /// A plugin whose data the AI agent may read: on or off the list.
    AgentPlugin(String, bool),
    /// The level "Autonomous" is offered in the agent's panel.
    AgentAutonomous(bool),
    /// Event hints go to the model.
    AgentHints(bool),
    /// The reach a new run starts with.
    AgentReach(crate::modules::ai::rights::AgentReach),
}

impl Change {
    /// The settings with this change made (values are limited by the caller).
    pub fn applied_to(self, current: &Settings) -> Settings {
        let mut settings = current.clone();
        match self {
            Change::Scheme(value) => settings.appearance.scheme = value,
            Change::FontFamily(value) => settings.appearance.font_family = value,
            Change::EditorEnabled(value) => settings.editor.enabled = value,
            Change::EditorSuggestions(value) => settings.editor.suggestions = value,
            Change::EditorHistory(value) => settings.editor.history = value,
            Change::EditorHistoryMax(value) => settings.editor.history_max = value,
            Change::RecordingFolder(value) => settings.recording.folder = value,
            Change::RecordingKeepDays(value) => settings.recording.keep_days = value,
            Change::RecordingAutoHosts(value) => settings.recording.auto_hosts = value,
            Change::RecordingRedact(category, on) => {
                let mut ticked = std::mem::take(&mut settings.recording.redact);
                ticked.retain(|known| *known != category);
                if on {
                    ticked.push(category);
                }
                settings.recording.redact = crate::modules::case::evidence::redact::Category::ALL
                    .into_iter()
                    .filter(|known| ticked.contains(known))
                    .collect();
            }
            Change::RecordingRedactPatterns(value) => settings.recording.redact_patterns = value,
            Change::PresentationMask(category, on) => {
                settings.presentation.mask = crate::modules::presentation::settings::ticked(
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
                    .filter(|(id, _)| !crate::keymap::is_own_id(id))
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
            Change::AgentPlace(value) => settings.agent.place = value,
            Change::AgentAutonomous(value) => settings.agent.autonomous = value,
            Change::AgentHints(value) => settings.agent.hints = value,
            Change::AgentReach(value) => settings.agent.reach = value,
            Change::AgentKeepHistory(value) => settings.agent.keep_history = value,
            Change::AgentPlugin(name, on) => {
                settings.agent.plugins.retain(|id| *id != name);
                if on {
                    settings.agent.plugins.push(name);
                }
            }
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
    /// A button of the Updates card on the General page (`update_card.rs`).
    Updates(crate::update_card::Msg),
    /// A control of the "Report a problem" card on the General page (`report.rs`).
    Report(crate::report::Msg),
    /// "Show evidence logs…" on the Terminal page.
    ShowEvidenceLogs,
    /// "Check again" in the tool check of the System page.
    CheckTools,
    /// Put this text on the clipboard (the tool check's install command).
    CopyText(String),
    /// A control of a page generated from the schema.
    Item(items::Msg),
    /// A message of the shortcut editor page.
    Keys(settings_keys::Msg),
    /// A message of the "Theme" page.
    Theme(crate::theme_editor::Msg),
    /// A message of the "Hosts & Broadcast" page.
    Hosts(settings_hosts::Msg),
    /// A message of the "Tunnels" page.
    Tunnels(settings_tunnels::Msg),
    /// A message of the "VPN" page.
    Vpn(settings_vpn::Msg),
    /// A message of the "Secrets" page.
    Secrets(settings_secrets::Msg),
    /// The warning before a lock rule gets weaker (page "Locking & notices").
    SecretsLock(crate::modules::secrets::vaultui::lock::Msg),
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
    /// A message of the "Modules" page.
    Modules(crate::modules::page::Msg),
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
    Ai(crate::modules::ai::settings::Msg),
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
    /// A search hit (an index into the hits shown) was chosen.
    SearchOpen(usize),
    /// "Reset" of a changed option: its config key goes back to the default.
    Reset(&'static str),
    /// Open the "⋯" menu of the card with this title, or close it (`None`).
    CardMenu(Option<String>),
    /// The mouse went down on the title (move) or an edge (resize).
    DragStart(Drag),
    /// The mouse moved during a drag: where, in a window of this size.
    DragMove(Point, Size),
    /// The mouse button went up (or the cursor left the window): the place is kept.
    DragEnd,
    /// A double click on the title: preferred size, centred.
    ResetPlace,
    /// "Undo" in the toast: the changes it names go back.
    Undo,
    DismissToast,
    /// "Apply" of the confirm bar: what waits is applied.
    ApplyPending,
    /// "Discard" of the confirm bar: what waits is dropped.
    DiscardPending,
    /// An answer of the dialog "Unsaved changes".
    Leave(settings_save::Choice),
    /// Time passes (the toast expires, "Apply" pulses): sent only while one of them shows.
    Tick(Instant),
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
    /// Values of settings that modules and plugins own, by key.
    Extra(Vec<(String, patina_settings::Value)>),
    /// "Check for updates now": the application runs one check and shows its result here.
    CheckUpdates,
    /// The Updates card: the application keeps the update state.
    Updates(crate::update_card::Msg),
    /// The "Report a problem" card: the application collects, copies, saves and opens.
    Report(crate::report::Msg),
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
    Ai(crate::modules::ai::settings::Request),
    /// Something for the broadcast (the saved selections changed): its file is the
    /// application's.
    Broadcast(settings_selections::Request),
    /// Something for the input history (deleting): its file is the application's.
    Editor(settings_editor::Request),
    /// Something for the export or import (the files are the application's).
    Transfer(settings_transfer::Request),
    /// "Delete search index…" was confirmed (the index is the application's).
    DeleteSearchIndex,
    /// Something for the theme editor (the folder was changed: reload it, use a scheme).
    Theme(crate::theme_editor::Request),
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
    /// A module was switched (the modules are the application's).
    Modules(crate::modules::page::Request),
    /// Several, in this order ("Apply" of a confirm page).
    Many(Vec<Outcome>),
    /// Patina is to end (the dialog "Unsaved changes" was answered).
    Quit,
}

/// The id of the interface size field (keyboard focus, leaving the field).
pub const UI_SCALE_FIELD: &str = "appearance.ui_scale";

pub struct State {
    pub category: Category,
    /// The keyboard focus (which control the ring is on).
    pub focus: focus::Ring,
    /// The settings of the core and of the active modules and plugins.
    pub schema: patina_settings::Schema,
    /// The texts of the schema.
    pub catalog: settings_app::Catalog,
    /// Typed text and list editors of the generated pages.
    pub items: items::State,
    /// The values of items that modules and plugins own.
    pub extra_values: std::collections::BTreeMap<String, patina_settings::Value>,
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
    pub ai: crate::modules::ai::settings::State,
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
    /// The theme editor.
    pub theme: crate::theme_editor::State,
    pub vpn: settings_vpn::State,
    /// The "Modules" page.
    pub modules: crate::modules::page::State,
    /// Which modules are on: the pages of the ones that are off are not shown.
    on: crate::commands_facts::ModuleSet,
    /// The "Secrets" page (what the application shows of the vault, the forms).
    pub secrets: settings_secrets::State,
    pub secrets_lock: crate::modules::secrets::vaultui::lock::State,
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
    /// The card whose "⋯" menu is open (by its title), if any.
    pub card_menu: Option<String>,
    /// Parts of the page to scroll into view, in this order, after the last message.
    scroll_to: Vec<&'static str>,
    /// The text in the search field; from `terms::MIN_QUERY_CHARS` characters on
    /// the page area shows the hits instead of the page.
    pub search: String,
    /// The hits of `search`, best first.
    hits: Vec<app_search::Found>,
    /// The chosen hit, highlighted on its page until the next change.
    target: Option<app_search::Goal>,
    /// A drag of the panel in progress.
    dragging: Option<Dragging>,
    /// The panel's place during a drag (saved when it ends).
    place: Option<DialogPlace>,
    /// What a confirm page changed and has not applied yet.
    pub pending: settings_save::Pending,
    /// "Saved: … · Undo" at the bottom of the dialog.
    pub toast: Option<settings_save::Toast>,
    /// The dialog "Unsaved changes" while it asks.
    pub leaving: Option<settings_save::Leaving>,
    /// The time of the last tick (the pulse and the toast read it, so a view is a function of
    /// the state).
    now: Instant,
    /// A staged message is being run by "Apply".
    replaying: bool,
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
            schema: settings_app::core_schema(),
            catalog: settings_app::Catalog::default(),
            items: items::State::default(),
            extra_values: std::collections::BTreeMap::new(),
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
            ai: crate::modules::ai::settings::State::default(),
            semsearch: crate::settings_search::State::default(),
            selections: settings_selections::State::default(),
            editor: settings_editor::State::default(),
            transfer: settings_transfer::State::default(),
            theme: crate::theme_editor::State::default(),
            vpn: settings_vpn::State::default(),
            modules: crate::modules::page::State::default(),
            on: crate::commands_facts::ModuleSet::default(),
            secrets: settings_secrets::State::default(),
            secrets_lock: crate::modules::secrets::vaultui::lock::State::default(),
            sharing: crate::remote::share::settings::State::default(),
            remote_devices: crate::remote::devices::page::State::default(),
            remote_paths: crate::remote::paths::page::State::default(),
            library: settings_library::State::default(),
            tools: None,
            reveal: None,
            advanced: BTreeSet::new(),
            card_menu: None,
            scroll_to: Vec::new(),
            search: String::new(),
            hits: Vec::new(),
            target: None,
            dragging: None,
            place: None,
            pending: settings_save::Pending::default(),
            toast: None,
            leaving: None,
            now: Instant::now(),
            replaying: false,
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
        step(&mut out, current, |s| {
            let values = self.values(s);
            self.items.flush(&self.schema, s, &values)
        });
        out
    }

    /// A message of a generated page. Changes go along with the text edits that wait on other
    /// pages, so they are not undone.
    fn item_message(&mut self, msg: items::Msg, current: &Settings) -> Outcome {
        // A button of a plugin's page: the application runs the command.
        if let items::Msg::Press(key) = &msg {
            return Outcome::Plugins(settings_plugins::Request::Press((*key).to_owned()));
        }
        let base = matches!(msg, items::Msg::Set(..) | items::Msg::ResetGroup(..))
            .then(|| self.flush_pending(current))
            .flatten();
        let from = base.as_ref().unwrap_or(current);
        let values = self.values(from);
        match self.items.update(msg, &self.schema, from, &values) {
            Some(items::Out::Apply(settings)) => Outcome::Apply(settings),
            Some(items::Out::Extra(changes)) => {
                for (key, value) in &changes {
                    self.extra_values.insert(key.clone(), value.clone());
                }
                Outcome::Extra(changes)
            }
            None => base.map_or(Outcome::Nothing, Outcome::Apply),
        }
    }

    /// `current` with the item `key` back at its default; `None` when it cannot be reset (the
    /// policy holds it, it is at its default).
    fn reset_item(&mut self, key: &'static str, current: &Settings) -> Option<Settings> {
        let values = self.values(current);
        match self.items.update(
            items::Msg::ResetGroup(vec![key]),
            &self.schema,
            current,
            &values,
        ) {
            Some(items::Out::Apply(settings)) => Some(settings),
            _ => None,
        }
    }

    /// The settings of the active modules and plugins (`texts`: message id and text, in the shown
    /// language): the schema is the core's (without the sections of modules that are off) plus
    /// theirs; a section that clashes with another is
    /// left out and reported.
    pub fn set_active(
        &mut self,
        active: &patina_docks::ActiveContributions,
        texts: &[(String, String)],
        settings: &Settings,
        modules: &crate::commands_facts::ModuleSet,
    ) -> Vec<patina_settings::SchemaError> {
        let mut schema = settings_app::core_schema_for(modules);
        self.on = modules.clone();
        if !self.page_on(self.category) {
            // The first page of the group that is still shown, else the first of all.
            self.category = self
                .pages_of(self.category.section())
                .first()
                .copied()
                .unwrap_or(Category::General);
        }
        let mut errors = Vec::new();
        for owned in &active.settings {
            if let Err(mut e) = schema.add_section(owned.value.clone()) {
                errors.append(&mut e);
            }
        }
        let mut catalog = settings_app::Catalog::default();
        for (id, text) in texts {
            catalog.add(id, text);
        }
        self.extra_values
            .retain(|key, _| schema.item(key).is_some());
        self.schema = schema;
        self.catalog = catalog;
        let values = self.values(settings);
        self.items.clear(&self.schema, &values);
        // The hits of a search that is shown follow the modules that are on now.
        self.refresh_hits(settings);
        errors
    }

    /// The hits of the query in the box, looked for anew (it was typed, or the pages changed).
    fn refresh_hits(&mut self, current: &Settings) {
        let values = self.values(current);
        let when = app_page::when_of(&values, self.ready(terms::Feature::AiProvider));
        let mut hits = app_search::find(
            &self.schema,
            &self.catalog,
            &when,
            &self.search,
            |feature| self.ready(feature),
        );
        hits.retain(|hit| self.page_on(hit.page));
        self.hits = hits;
    }

    /// The labels of the search hits (tests).
    #[cfg(test)]
    pub(crate) fn hit_labels(&self) -> Vec<&str> {
        self.hits.iter().map(|hit| hit.label.as_str()).collect()
    }

    /// The pages the search hits lead to (tests).
    #[cfg(test)]
    pub(crate) fn hits_pages(&self) -> impl Iterator<Item = Category> + '_ {
        self.hits.iter().map(|hit| hit.page)
    }

    /// Whether the page is shown: the module that owns it is on.
    pub(crate) fn page_on(&self, page: Category) -> bool {
        self.on.is_enabled(page.owner())
    }

    /// The pages of a section that are shown, in the order of their tabs.
    pub(crate) fn pages_of(&self, section: Section) -> Vec<Category> {
        section
            .pages()
            .iter()
            .copied()
            .filter(|page| self.page_on(*page))
            .collect()
    }

    /// The value of every item of the schema in force.
    pub(crate) fn values(
        &self,
        settings: &Settings,
    ) -> std::collections::BTreeMap<String, patina_settings::Value> {
        if self.pending.is_empty() {
            return app_page::values_of(&self.schema, settings, &self.extra_values);
        }
        let mut extra = self.extra_values.clone();
        extra.extend(self.pending.extras().map(|(k, v)| (k.clone(), v.clone())));
        app_page::values_of(&self.schema, settings, &extra)
    }

    /// Applies the number typed into the interface size field, if any: the settings with it, or
    /// `None` when nothing was typed, the value is unchanged or the text is no valid size (the
    /// field then shows the old value again).
    fn commit_ui_scale(&mut self, current: &Settings) -> Option<Settings> {
        let values = self.values(current);
        match self
            .items
            .commit_deferred(&self.schema, current, &values, None)?
        {
            items::Out::Apply(settings) => Some(settings),
            items::Out::Extra(_) => None,
        }
    }

    /// Is slot `index` of the last view the interface size field?
    fn is_ui_scale_field(index: Option<usize>, slots: &[focus::Slot]) -> bool {
        let field = iced::widget::Id::from(UI_SCALE_FIELD);
        index
            .and_then(|index| slots.get(index))
            .is_some_and(|slot| slot.text.as_ref() == Some(&field))
    }

    /// A message of the dialog. The save rules (`settings_save.rs`) sit around the page's own
    /// `update_page`: a confirm page's changes are staged, an immediate page's changes make the
    /// toast, and leaving a page, closing or quitting with something staged asks first.
    pub fn update(&mut self, message: Message, current: &Settings, keymap: &Keymap) -> Outcome {
        // A card's "⋯" menu closes with whatever the user does next.
        if !matches!(
            message,
            Message::Tick(_) | Message::DragMove(..) | Message::CardMenu(_)
        ) {
            self.card_menu = None;
        }
        match message {
            Message::CardMenu(card) => {
                self.card_menu = card;
                return Outcome::Nothing;
            }
            Message::Tick(at) => {
                self.now = at;
                if self.toast.as_ref().is_some_and(|t| t.expired(at)) {
                    self.toast = None;
                }
                return Outcome::Nothing;
            }
            Message::DismissToast => {
                self.toast = None;
                return Outcome::Nothing;
            }
            Message::Undo => return self.undo(current),
            Message::ApplyPending => return self.apply_pending(current, keymap),
            Message::DiscardPending => {
                self.discard_pending(current);
                return Outcome::Nothing;
            }
            Message::Leave(choice) => return self.leave(choice, current, keymap),
            _ => {}
        }
        // While the dialog asks, nothing else happens (the keys and clicks are its own).
        if self.leaving.is_some() {
            return Outcome::Nothing;
        }
        let then = match &message {
            Message::Close => Some(settings_save::Then::Close),
            Message::Select(page) if *page != self.category && self.page_on(*page) => {
                Some(settings_save::Then::Select(*page))
            }
            _ => None,
        };
        if let Some(then) = then {
            if self.ask_before_leaving(then, current) {
                return Outcome::Nothing;
            }
        }
        let mode = self.category.mode();
        if mode == PageMode::Confirm && !self.replaying {
            if let Some(row) = settings_save::stage_label(self.category, &message) {
                self.pending.stage_message(row, message, self.now);
                return Outcome::Nothing;
            }
        }
        // The panel's place is not a setting of the page: it never waits and has no toast.
        let own = matches!(
            message,
            Message::DragStart(_) | Message::DragMove(..) | Message::DragEnd | Message::ResetPlace
        );
        if own {
            return self.update_page(message, current, keymap);
        }
        let confirm = mode == PageMode::Confirm;
        // A confirm page works on the staged settings, so its next change adds to the last.
        let effective = if confirm {
            self.pending.effective(current).clone()
        } else {
            current.clone()
        };
        let old_values = self.values(current);
        let stored = confirm.then(|| self.extra_values.clone());
        let outcome = self.update_page(message, &effective, keymap);
        // A confirm page's values of plugins and modules wait instead of being kept at once.
        if let Some(stored) = stored {
            self.extra_values = stored;
        }
        self.after_page(outcome, confirm, current, &old_values)
    }

    /// What the page's outcome means under the save rule of its mode.
    fn after_page(
        &mut self,
        outcome: Outcome,
        confirm: bool,
        current: &Settings,
        old: &std::collections::BTreeMap<String, patina_settings::Value>,
    ) -> Outcome {
        match outcome {
            Outcome::Apply(new) if confirm => {
                self.pending
                    .stage_settings(current, new, &self.schema, &self.catalog, self.now);
                Outcome::Nothing
            }
            Outcome::Extra(changes) if confirm => {
                self.pending
                    .stage_extra(changes, old, &self.schema, &self.catalog, self.now);
                Outcome::Nothing
            }
            Outcome::Apply(new) => {
                let rows = settings_save::diff_rows(current, &new, &self.schema, &self.catalog);
                let undo = settings_save::Undo::Settings {
                    before: Box::new(current.clone()),
                    after: Box::new(new.clone()),
                };
                if let Some(toast) = settings_save::Toast::of(&rows, undo, self.now) {
                    self.toast = Some(toast);
                }
                Outcome::Apply(new)
            }
            Outcome::Extra(changes) => {
                let rows: Vec<settings_save::Row> = changes
                    .iter()
                    .filter_map(|(key, value)| {
                        let before = old.get(key)?;
                        let item = self.schema.item(key)?;
                        (before != value).then(|| settings_save::Row {
                            label: self.catalog.shown(&item.title),
                            from: settings_save::value_text(
                                &self.schema,
                                &self.catalog,
                                key,
                                before,
                            ),
                            to: settings_save::value_text(&self.schema, &self.catalog, key, value),
                            key: Some(key.clone()),
                        })
                    })
                    .collect();
                let undo = settings_save::Undo::Extra(
                    changes
                        .iter()
                        .filter_map(|(key, _)| Some((key.clone(), old.get(key)?.clone())))
                        .collect(),
                );
                if let Some(toast) = settings_save::Toast::of(&rows, undo, self.now) {
                    self.toast = Some(toast);
                }
                Outcome::Extra(changes)
            }
            other => other,
        }
    }

    /// The dialog is about to close, the page to change or Patina to end: with changes waiting
    /// on a confirm page the dialog "Unsaved changes" opens instead (`true`).
    pub fn ask_before_leaving(&mut self, then: settings_save::Then, current: &Settings) -> bool {
        if self.category.mode() != PageMode::Confirm {
            return false;
        }
        // Text typed and not yet applied counts as a change.
        let effective = self.pending.effective(current).clone();
        if let Some(flushed) = self.flush_pending(&effective) {
            self.pending
                .stage_settings(current, flushed, &self.schema, &self.catalog, self.now);
        }
        let extra = self.take_plugin_changes();
        if !extra.is_empty() {
            let old = self.values(current);
            self.pending
                .stage_extra(extra, &old, &self.schema, &self.catalog, self.now);
        }
        if self.pending.is_empty() {
            return false;
        }
        self.leaving = Some(settings_save::Leaving::new(then));
        true
    }

    /// Drops what waits and shows the stored values again.
    fn discard_pending(&mut self, current: &Settings) {
        self.pending.discard();
        self.settings_reloaded(current);
    }

    /// "Apply": what waits is applied (and written by the application), the page stays.
    fn apply_pending(&mut self, current: &Settings, keymap: &Keymap) -> Outcome {
        let count = self.pending.count();
        let taken = self.pending.take(current);
        let mut out = Vec::new();
        if let Some(settings) = taken.settings {
            out.push(Outcome::Apply(settings));
        }
        if !taken.extra.is_empty() {
            for (key, value) in &taken.extra {
                self.extra_values.insert(key.clone(), value.clone());
            }
            out.push(Outcome::Extra(taken.extra));
        }
        self.replaying = true;
        for message in taken.messages {
            out.push(self.update(message, current, keymap));
        }
        self.replaying = false;
        if count > 0 {
            self.toast = Some(settings_save::Toast {
                text: settings_save::applied_text(count),
                undo: None,
                since: self.now,
            });
        }
        match out.len() {
            0 => Outcome::Nothing,
            1 => out.remove(0),
            _ => Outcome::Many(out),
        }
    }

    /// An answer of the dialog "Unsaved changes".
    fn leave(
        &mut self,
        choice: settings_save::Choice,
        current: &Settings,
        keymap: &Keymap,
    ) -> Outcome {
        let Some(leaving) = self.leaving.take() else {
            return Outcome::Nothing;
        };
        let mut out = Vec::new();
        match choice {
            settings_save::Choice::Cancel => return Outcome::Nothing,
            settings_save::Choice::Discard => self.discard_pending(current),
            settings_save::Choice::Apply => out.push(self.apply_pending(current, keymap)),
        }
        // What was asked for goes on (the page of an applied change shows the new values).
        let applied = out.iter().find_map(|o| match o {
            Outcome::Apply(s) => Some(s.clone()),
            Outcome::Many(list) => list.iter().find_map(|o| match o {
                Outcome::Apply(s) => Some(s.clone()),
                _ => None,
            }),
            _ => None,
        });
        let after = applied.unwrap_or_else(|| current.clone());
        match leaving.then {
            settings_save::Then::Close => out.push(Outcome::Close),
            settings_save::Then::Quit => out.push(Outcome::Quit),
            settings_save::Then::Select(page) => {
                out.push(self.update(Message::Select(page), &after, keymap));
            }
        }
        out.retain(|o| *o != Outcome::Nothing);
        match out.len() {
            0 => Outcome::Nothing,
            1 => out.remove(0),
            _ => Outcome::Many(out),
        }
    }

    /// "Undo" of the toast: the old values go back and are written.
    fn undo(&mut self, current: &Settings) -> Outcome {
        let Some(toast) = self.toast.take() else {
            return Outcome::Nothing;
        };
        match toast.undo {
            Some(settings_save::Undo::Settings { before, after }) => {
                let back = settings_save::undone(current, &before, &after);
                self.settings_reloaded(&back);
                Outcome::Apply(back)
            }
            Some(settings_save::Undo::Extra(old)) => {
                for (key, value) in &old {
                    self.extra_values.insert(key.clone(), value.clone());
                }
                self.items.refresh(&self.schema, &self.values(current));
                Outcome::Extra(old)
            }
            None => Outcome::Nothing,
        }
    }

    /// A key while the dialog "Unsaved changes" asks: Tab and the arrows move between the
    /// buttons, Enter and Space press the focused one (none until the focus moved), Escape
    /// cancels. `None` when it does not ask or the key is not one of these.
    pub fn leaving_key(&mut self, key: &Key, modifiers: Modifiers) -> Option<Message> {
        use iced::keyboard::key::Named;
        let leaving = self.leaving.as_mut()?;
        match key {
            Key::Named(Named::Escape) => Some(Message::Leave(settings_save::Choice::Cancel)),
            Key::Named(Named::Tab) => {
                leaving.step(!modifiers.shift());
                None
            }
            Key::Named(Named::ArrowRight | Named::ArrowDown) => {
                leaving.step(true);
                None
            }
            Key::Named(Named::ArrowLeft | Named::ArrowUp) => {
                leaving.step(false);
                None
            }
            Key::Named(Named::Enter | Named::Space) => leaving.enter().map(Message::Leave),
            _ => None,
        }
    }

    /// Whether a dialog of the vault (create, parameters, recovery code …) is open.
    pub fn vault_dialog_open(&self) -> bool {
        self.secrets.dialogs.is_open() || self.secrets_lock.is_open()
    }

    /// Opens a dialog of the vault from the application (the question about a vault of 3.0);
    /// what it asks of the application comes back.
    pub fn open_vault_dialog(
        &mut self,
        kind: crate::modules::secrets::vaultui::dialogs::Open,
    ) -> Option<crate::modules::secrets::vaultui::dialogs::Request> {
        use crate::modules::secrets::settings::{Msg, Request};
        use crate::modules::secrets::vaultui::dialogs;
        let request = self.secrets.update(Msg::Dialog(dialogs::Msg::Open(kind)));
        self.focus.reset();
        match request {
            Some(Request::Dialog(request)) => Some(request),
            _ => None,
        }
    }

    /// Whether the dialog "Unsaved changes" asks.
    pub fn is_leaving(&self) -> bool {
        self.leaving.is_some()
    }

    fn update_page(&mut self, message: Message, current: &Settings, keymap: &Keymap) -> Outcome {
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
            Message::FieldSubmitted | Message::CardMenu(_) => Outcome::Nothing,
            Message::CheckUpdatesNow => Outcome::CheckUpdates,
            Message::Updates(message) => Outcome::Updates(message),
            Message::Report(message) => Outcome::Report(message),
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
                } else if id == iced::widget::Id::from(focus::ANONYMOUS_FIELD) {
                    // A field outside the ring: "/", Enter and the arrows are its own.
                    self.focus.enter_text();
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
            Message::Item(msg) => self.item_message(msg, current),
            // The page of a module that is off is not there (a stale link or the palette).
            Message::Select(category) if !self.page_on(category) => Outcome::Nothing,
            Message::Select(category) => {
                // Choosing a page ends a search.
                self.clear_search();
                // Leaving a page applies its pending text edits.
                let flushed = self.flush_pending(current);
                // The page that is shown already stays as it is (an unsaved editor, the selected entry).
                let changed = category != self.category;
                // The controls of the new page are others; only a move within the navigation
                // keeps the ring.
                let stops = self.sidebar_stops();
                if changed && self.focus.current().is_none_or(|index| index >= stops) {
                    self.focus.reset();
                }
                self.category = category;
                if changed {
                    let values = self.values(flushed.as_ref().unwrap_or(current));
                    self.items.refresh(&self.schema, &values);
                }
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
                        // The checks are a part of the hosts page's state.
                        Category::HostChecks => self.hosts.open(base),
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
                        Category::Theme => self.theme.open(self.theme.dir.clone()),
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
                if let Change::HostsPerTab(_) = change {
                    self.hosts.clear_edits();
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
            Message::Theme(msg) => self
                .theme
                .update(msg, current.appearance.scheme.id())
                .map_or(Outcome::Nothing, Outcome::Theme),
            Message::Vpn(msg) => self.vpn.update(msg).map_or(Outcome::Nothing, Outcome::Vpn),
            Message::SecretsLock(msg) => {
                let before = self.secrets_lock.is_open();
                let out = match self.secrets_lock.update(msg) {
                    Some((key, value)) => self.item_message(items::Msg::Set(key, value), current),
                    None => Outcome::Nothing,
                };
                if before != self.secrets_lock.is_open() {
                    self.focus.reset();
                }
                out
            }
            Message::Secrets(msg) => {
                // Escape (sent as a cancel of the dialogs) also ends the lock warning.
                if matches!(
                    msg,
                    settings_secrets::Msg::Dialog(
                        crate::modules::secrets::vaultui::dialogs::Msg::Cancel
                    )
                ) {
                    self.secrets_lock.ask = None;
                    self.focus.reset();
                }
                let before = self.secrets.dialogs.is_open();
                let out = self
                    .secrets
                    .update(msg)
                    .map_or(Outcome::Nothing, Outcome::Secrets);
                // A dialog opened or closed: the ring starts afresh (Tab goes to its first stop).
                if before != self.secrets.dialogs.is_open() {
                    self.focus.reset();
                }
                out
            }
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
            Message::Modules(msg) => self
                .modules
                .update(msg)
                .map_or(Outcome::Nothing, Outcome::Modules),
            Message::SearchInput(text) => {
                self.search = text;
                self.refresh_hits(current);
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
                let reset = self.reset_item(key, base.as_ref().unwrap_or(current));
                if let Some(reset) = &reset {
                    // The typed numbers and texts would show the old value.
                    self.clear_edits();
                    self.hosts.settings_reloaded(reset);
                    self.meter.settings_reloaded(reset);
                    self.focus_control_of_reset(key);
                }
                reset.or(base).map_or(Outcome::Nothing, Outcome::Apply)
            }
            Message::SearchSubmit => {
                if self.hits.is_empty() {
                    Outcome::Nothing
                } else {
                    self.update(Message::SearchOpen(0), current, keymap)
                }
            }
            Message::SearchOpen(index) => {
                let Some(entry) = self.hits.get(index).cloned() else {
                    return Outcome::Nothing;
                };
                let outcome = self.update(Message::Select(entry.page), current, keymap);
                // The hit replaced the page's controls: the ring starts again (Enter must not
                // press whatever control took the hit's place).
                self.focus.reset();
                // A plugin's page or the rule editor would hide the row: back to the list (an
                // edited rule stays, with a note).
                if entry.goal != app_search::Goal::Page {
                    match entry.page {
                        Category::Plugins => self.plugins.show_list(),
                        Category::Rules => self.rules.leave_unchanged_editor(current),
                        _ => {}
                    }
                }
                if entry.advanced {
                    self.advanced.insert(entry.page);
                }
                self.target = (entry.goal != app_search::Goal::Page).then(|| entry.goal.clone());
                self.scroll_to = match entry.goal {
                    app_search::Goal::Page => Vec::new(),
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
            Message::Keys(msg) => settings_keys::update(&mut self.keys, msg, keymap)
                .map_or(Outcome::Nothing, |keys| {
                    Outcome::Apply(Change::Keys(keys).applied_to(current))
                }),
            // Handled by `update` before the page sees them.
            Message::Undo
            | Message::DismissToast
            | Message::ApplyPending
            | Message::DiscardPending
            | Message::Leave(_)
            | Message::Tick(_) => Outcome::Nothing,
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
    pub fn ready(&self, feature: terms::Feature) -> bool {
        match feature {
            terms::Feature::AiProvider => !self.ai.data.config.providers.is_empty(),
        }
    }

    /// The rows of the shown page that differ from the default and can be reset, by their
    /// label as shown.
    fn changed_rows(&self, settings: &Settings) -> Vec<settings_pages::Changed> {
        let values = self.values(settings);
        app_page::changed_rows(&self.schema, &self.catalog, &values, self.category)
    }

    /// Whether the page area shows the hits of a search instead of the page.
    fn searching(&self) -> bool {
        self.search.trim().chars().count() >= terms::MIN_QUERY_CHARS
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
        self.items.text.clear();
        self.items.errors.clear();
        self.hosts.clear_edits();
    }

    /// Zoom changed the font size: the text typed into the font size field is obsolete. Other
    /// typed values (the interface size) stay.
    pub fn font_size_changed(&mut self) {
        self.items.text.remove("appearance.font_size");
    }

    /// Escape left a text field (the field took the key itself): the keys belong to the dialog
    /// again, and a number typed into the interface size field is given up.
    pub fn leave_field(&mut self) {
        self.focus.leave_text();
        self.items.text.remove("appearance.ui_scale");
        self.items.errors.remove("appearance.ui_scale");
    }

    /// The config file was reloaded: forget typed numbers and show the new
    /// values in the text fields that are not being edited.
    pub fn settings_reloaded(&mut self, settings: &Settings) {
        self.clear_edits();
        let values = self.values(settings);
        self.items.clear(&self.schema, &values);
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

    /// The values of modules and plugins that edits flushed along with other changes (a page was
    /// left, the dialog closes): for the app to hand to their owners.
    pub fn take_plugin_changes(&mut self) -> Vec<(String, patina_settings::Value)> {
        let changes = self.items.take_extra();
        for (key, value) in &changes {
            self.extra_values.insert(key.clone(), value.clone());
        }
        changes
    }

    /// The dialog closes: the settings with the edits that are still pending, if any.
    pub fn finish(&mut self, current: &Settings) -> Option<Settings> {
        // A confirm page writes only on "Apply": text typed there and never applied is dropped
        // when the dialog ends without asking (a signal, the end of the session).
        if self.category.mode() == PageMode::Confirm {
            return None;
        }
        self.flush_pending(current)
    }

    /// The clock of the toast and of the pulse of "Apply": only while one of them shows.
    pub fn clock(&self) -> Subscription<Message> {
        let pulsing = self.category.mode() == PageMode::Confirm
            && !self.pending.is_empty()
            && !ui::reduce_motion();
        if self.toast.is_some() || pulsing {
            Subscription::run(|| {
                crate::ticker::every(crate::anim::TICK_INTERVAL * 3, || {
                    Message::Tick(Instant::now())
                })
            })
        } else {
            Subscription::none()
        }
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
            self.items.subscription().map(Message::Item),
        ])
    }

    /// The modal dialog over the whole window; `help` is the state of the Updates and "Report a
    /// problem" cards on the General page, as the application reports it.
    pub fn view<'a>(
        &'a self,
        settings: &'a Settings,
        keymap: &'a Keymap,
        help: Help<'a>,
        anim: f32,
    ) -> Element<'a, Message> {
        // A confirm page is drawn with what it staged: its controls show the pending values.
        let settings = self.shown_settings(settings);
        responsive(move |window| {
            let place = self.place.unwrap_or(settings.general.settings_dialog);
            let rect = panel_rect(window, place);
            let wide = two_columns(window.width);
            // A click beside the panel closes the dialog; the layer keeps everything below inert.
            let (panel, dialog) = self.panel(settings, keymap, help, rect.size(), anim, wide);
            let layer =
                overlay::modal(panel, Place::At(rect.x, rect.y), Some(Message::Close), anim);
            let layer = match dialog {
                Some(dialog) => stack![layer, dialog].into(),
                None => layer,
            };
            let layer = match &self.leaving {
                Some(leaving) => stack![layer, self.leaving_dialog(leaving, settings)].into(),
                None => layer,
            };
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

    /// The settings the shown page is drawn with: the staged ones on a confirm page.
    fn shown_settings<'a>(&'a self, settings: &'a Settings) -> &'a Settings {
        if self.category.mode() == PageMode::Confirm {
            self.pending.effective(settings)
        } else {
            settings
        }
    }

    /// The entries of the navigation: a group per page group that has a page shown; the shown
    /// group with several pages is followed by them, indented.
    fn nav_entries(&self) -> Vec<NavEntry> {
        let shown = self.category.section();
        let mut out = Vec::new();
        for section in Section::ALL {
            let mut pages = self.pages_of(section);
            let Some(first) = pages.first().copied() else {
                continue;
            };
            // The first page that bears the name of its group, or the only page of a group, is
            // the group's entry itself.
            let merged = first.label() == section.label() || pages.len() == 1;
            if merged {
                pages.remove(0);
            }
            let subs = !pages.is_empty();
            out.push(NavEntry {
                icon: section.icon(),
                label: section.label().to_owned(),
                page: first,
                selected: if merged {
                    self.category == first
                } else {
                    !subs && section == shown
                },
                locked: section.locked(),
                sub: false,
            });
            if section == shown {
                out.extend(pages.into_iter().map(|page| NavEntry {
                    icon: page.icon(),
                    label: page.label().to_owned(),
                    page,
                    selected: page == self.category,
                    locked: false,
                    sub: true,
                }));
            }
        }
        out
    }

    /// The focus stops of the navigation: the search field and one per entry.
    pub(crate) fn sidebar_stops(&self) -> usize {
        1 + self.nav_entries().len()
    }

    fn sidebar(&self) -> Element<'_, Message> {
        let look = ui::tokens();
        let c = &look.c;
        // The search field first: it is the first focus stop of the dialog (`SEARCH_STOP`).
        let field = text_input(tr("Search settings"), &self.search)
            .id(SEARCH_FIELD)
            .on_input(Message::SearchInput)
            .on_submit(Message::SearchSubmit)
            .size(look.font.body)
            .padding([look.space.s + look.space.xxs, look.space.m])
            .width(Length::Fill)
            .style(ui::input_style(look.radius.l));
        let search = row![
            ui::icon(ui::Name::Search, 18.0, c.muted),
            focus::control(field, Spec::text(SEARCH_FIELD.into()), look.radius.l),
        ]
        .spacing(look.space.s)
        .align_y(Alignment::Center);
        // Up and Down move along the entries and show their pages; Tab stops at the shown one.
        let group = focus::new_group();
        let items = self.nav_entries().into_iter().map(|entry| {
            let message = Message::Select(entry.page);
            let item = ui::NavItem::new(entry.icon, entry.label, message.clone())
                .selected(entry.selected)
                .locked(entry.locked)
                .sub(entry.sub);
            focus::control(
                item,
                Spec::radio(group, entry.selected, message),
                look.radius.l,
            )
        });
        container(
            column![
                search,
                // Scrolls when the window is too low for all entries.
                scrollable(column(items).spacing(look.space.xxs))
                    .id(SIDEBAR_SCROLL)
                    .direction(theme::scroll_vertical())
                    .height(Length::Fill)
                    .style(theme::scrollbar_style),
            ]
            .spacing(look.space.m),
        )
        .padding(look.space.m)
        .width(Length::Fixed(dim::settings_sidebar_width()))
        .height(Length::Fill)
        .style(boxed_side(look.c.window))
        .into()
    }

    fn panel<'a>(
        &'a self,
        settings: &'a Settings,
        keymap: &'a Keymap,
        help: Help<'a>,
        size: Size,
        anim: f32,
        wide: bool,
    ) -> (Element<'a, Message>, Option<Element<'a, Message>>) {
        let build = settings_pages::BuildCtx::opened(self.advanced.clone());
        let (panel, dialog, _) = self.panel_built(settings, keymap, help, size, anim, wide, build);
        (panel, dialog)
    }

    /// The panel, with the page built in the build context `build` (given back afterwards).
    #[allow(clippy::too_many_arguments, reason = "the panel's inputs, passed once")]
    fn panel_built<'a>(
        &'a self,
        settings: &'a Settings,
        keymap: &'a Keymap,
        help: Help<'a>,
        size: Size,
        anim: f32,
        wide: bool,
        build: settings_pages::BuildCtx,
    ) -> (
        Element<'a, Message>,
        Option<Element<'a, Message>>,
        settings_pages::BuildCtx,
    ) {
        let look = ui::tokens();
        let c = &look.c;
        let mut built = settings_pages::BuildCtx::default();
        // The controls register for the keyboard focus in the order they are built:
        // the navigation, the page, the confirm bar, then the close button.
        let searching = self.searching();
        let panel = focus::scoped(Scope::Settings, self.focus.shown(), || {
            let sidebar = self.sidebar();
            // Built before the page, so the keyboard reaches it right after the navigation.
            let head_action = (!searching && self.category == Category::Secrets)
                .then(|| crate::modules::secrets::vaultui::page::header_action(&self.secrets))
                .flatten();
            let (title, description) = if searching {
                (tr("Search results").to_owned(), String::new())
            } else {
                (
                    self.category.label().to_owned(),
                    self.category.description(),
                )
            };
            let page = if searching {
                self.search_results()
            } else {
                let target = self.target.as_ref().and_then(|goal| match goal {
                    app_search::Goal::Row(label) => {
                        Some(settings_pages::Target::Row(label.clone()))
                    }
                    app_search::Goal::Section(label) => {
                        Some(settings_pages::Target::Section(label.clone()))
                    }
                    app_search::Goal::Page => None,
                });
                let build = settings_pages::BuildCtx {
                    target,
                    changed: self.changed_rows(settings),
                    pending: self.pending.keyed(),
                    card_menu: self.card_menu.clone(),
                    columns: if wide && self.category.two_columns() {
                        2
                    } else {
                        1
                    },
                    width: size.width,
                    ..build
                };
                let (page, ctx) =
                    settings_pages::with_build(build, || self.page(settings, keymap, help));
                built = ctx;
                page
            };
            let head = ui::page_header(title, description, head_action);
            // The shortcut page scrolls its own list and keeps its buttons in view.
            let body: Element<'a, Message> = if self.category == Category::Keys && !searching {
                column![head, page]
                    .spacing(look.space.xl)
                    .padding(Padding::from([look.space.xl, look.space.xxl]))
                    .height(Length::Fill)
                    .into()
            } else {
                scrollable(
                    column![head, page]
                        .spacing(look.space.xl)
                        .padding(Padding::from([look.space.xl, look.space.xxl]))
                        .width(Length::Fill),
                )
                .id(PAGE_SCROLL)
                .direction(theme::scroll_vertical())
                .height(Length::Fill)
                .style(theme::scrollbar_style)
                .into()
            };
            // A click beside an open card menu closes it.
            let body: Element<'a, Message> = if self.card_menu.is_some() {
                iced::widget::mouse_area(body)
                    .on_press(Message::CardMenu(None))
                    .into()
            } else {
                body
            };
            let bottom = self.bottom_bar();
            let close = focus::control(
                ui::icon_button(
                    ui::Name::Close,
                    tip::with_key("Close", "Escape"),
                    ui::Kind::Secondary,
                    Some(Message::Close),
                ),
                Spec::press(Some(Message::Close)),
                look.radius.l,
            );
            let header = container(
                row![
                    // The whole header up to the close button moves the panel, not only its text.
                    grip(
                        row![
                            ui::label(tr("Settings"), look.font.heading, c.text)
                                .font(fonts::UI_SEMIBOLD),
                            ui::label(
                                format!("Patina {}", env!("CARGO_PKG_VERSION")),
                                look.font.body,
                                c.muted
                            ),
                            space::horizontal(),
                        ]
                        .spacing(look.space.m)
                        .align_y(Alignment::Center)
                        .width(Length::Fill)
                    ),
                    close,
                ]
                .align_y(Alignment::Center),
            )
            .padding(Padding::from([look.space.s, look.space.l]))
            .width(Length::Fill);
            let right = column![body, bottom].width(Length::Fill);
            let inner = column![
                header,
                rule(c.border),
                row![sidebar, vrule(c.border), right].height(Length::Fill)
            ];
            let card = container(inner)
                .padding(1.0)
                .width(Length::Fixed(size.width))
                .height(Length::Fixed(size.height))
                .style(move |_| {
                    let look = ui::tokens();
                    overlay::faded(
                        container::Style {
                            background: Some(Background::Color(look.c.window)),
                            border: Border {
                                color: look.c.border_strong,
                                width: 1.0,
                                radius: look.radius.xl.into(),
                            },
                            shadow: iced::Shadow {
                                color: look.c.shadow,
                                offset: iced::Vector::new(0.0, 8.0),
                                blur_radius: 32.0,
                            },
                            ..container::Style::default()
                        },
                        anim,
                    )
                });
            // A dialog of the vault stands over the whole window; while it is open its
            // controls are the only stops of the keyboard focus.
            let mark = focus::mark();
            let dialog = self
                .secrets
                .dialogs
                .view(&self.secrets.shown, size.height)
                .or_else(|| self.secrets_lock.view());
            if dialog.is_some() {
                focus::disable_before(mark);
            }
            (
                stack![card, resize_edges(Message::DragStart)].into(),
                dialog,
            )
        });
        (panel.0, panel.1, built)
    }

    /// The bottom of the page area: the confirm bar while a confirm page has changes waiting,
    /// else the toast at the left and the config file at the right.
    fn bottom_bar(&self) -> Element<'_, Message> {
        let look = ui::tokens();
        let c = &look.c;
        if self.category.mode() == PageMode::Confirm && !self.pending.is_empty() {
            let rows = self.pending.rows();
            let summary = rows
                .iter()
                .map(|r| {
                    if r.from.is_empty() {
                        format!("{} {}", r.label, r.to)
                    } else {
                        format!("{} → {}", r.label, r.to)
                    }
                })
                .collect::<Vec<_>>()
                .join(" · ");
            let phase = look.motion.pulse(self.pending.elapsed(self.now));
            return ui::ConfirmBar::new(
                self.pending.count(),
                Message::DiscardPending,
                Message::ApplyPending,
            )
            .summary(summary)
            .pulse(phase)
            .wrap(|button, apply| {
                let message = if apply {
                    Message::ApplyPending
                } else {
                    Message::DiscardPending
                };
                focus::control(button, Spec::press(Some(message)), ui::tokens().radius.l)
            })
            .into();
        }
        let mut line = row![].align_y(Alignment::Center);
        if let Some(toast) = &self.toast {
            let undo = toast
                .undo
                .as_ref()
                .map(|_| (tr("Undo").to_owned(), Message::Undo));
            line = line.push(ui::toast(toast.text.clone(), undo, Message::DismissToast));
        }
        line = line.push(space::horizontal()).push(ui::label(
            self.env.config_location(),
            look.font.small,
            c.muted,
        ));
        column![
            rule(c.border),
            container(line)
                .padding(Padding::from([look.space.m, look.space.xxl]))
                .width(Length::Fill)
        ]
        .into()
    }

    /// The dialog "Unsaved changes" (mockup 02): what waits, and Cancel, Discard, Apply.
    fn leaving_dialog<'a>(
        &'a self,
        leaving: &settings_save::Leaving,
        _settings: &'a Settings,
    ) -> Element<'a, Message> {
        use settings_save::Choice;
        let look = ui::tokens();
        let c = &look.c;
        let rows = self.pending.rows();
        let n = self.pending.count();
        let intro =
            tr("On the page “{page}” {changes} not applied yet. What should happen to them?")
                .replace("{page}", self.category.label())
                .replace(
                    "{changes}",
                    &if n == 1 {
                        tr("1 change is").to_owned()
                    } else {
                        tr("{count} changes are").replace("{count}", &n.to_string())
                    },
                );
        let list = column(rows.into_iter().map(|r| {
            let value: Element<'a, Message> = if r.from.is_empty() {
                ui::label(r.to.clone(), look.font.body, c.text)
                    .font(fonts::UI_SEMIBOLD)
                    .into()
            } else {
                row![
                    struck(r.from.clone(), look.font.body, c.muted),
                    ui::label("→", look.font.body, c.muted),
                    ui::label(r.to.clone(), look.font.body, c.text).font(fonts::UI_SEMIBOLD),
                ]
                .spacing(look.space.s)
                .align_y(Alignment::Center)
                .into()
            };
            row![
                container(ui::label(r.label.clone(), look.font.body, c.muted))
                    .width(Length::FillPortion(1)),
                container(value).width(Length::FillPortion(1)),
            ]
            .spacing(look.space.m)
            .into()
        }))
        .spacing(look.space.xs);
        let button = |choice: Choice| -> Element<'a, Message> {
            let (label, kind) = match choice {
                Choice::Cancel => (tr("Cancel"), ui::Kind::Secondary),
                Choice::Discard => (tr("Discard"), ui::Kind::Danger),
                Choice::Apply => (tr("Apply"), ui::Kind::Primary),
            };
            let index = Choice::ALL.iter().position(|x| *x == choice);
            let focused = leaving.focus.is_some() && leaving.focus == index;
            ui::ring(
                ui::button_of(label, kind).on_press(Message::Leave(choice)),
                focused,
                look.radius.l,
            )
        };
        ui::Dialog::new(tr("Unsaved changes"))
            .mark(ui::Name::Warning, ui::Hue::Warning)
            .body(
                column![
                    ui::label(intro, look.font.body, c.muted),
                    container(list)
                        .padding(look.space.m)
                        .width(Length::Fill)
                        .style(ui::boxed(c.inset, c.border, 1.0, look.radius.l)),
                ]
                .spacing(look.space.m),
            )
            .buttons(Choice::ALL.into_iter().map(button).collect())
            .footnote(tr(
                "Appears when you close the settings or switch to another page.",
            ))
            .modal(None)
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
        let rows = self.hits.iter().enumerate().map(|(index, entry)| {
            settings_pages::search_row(
                group,
                Message::SearchOpen(index),
                entry.label.clone(),
                entry.advanced.then(|| tr("Advanced")),
                entry.place.clone(),
            )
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
        help: Help<'a>,
    ) -> Element<'a, Message> {
        match self.category {
            Category::General | Category::System | Category::Appearance | Category::Terminal => {
                app_page::core_page(&self.view_of(settings, keymap, help), self.category)
            }
            Category::Privacy => settings_pages::page(vec![settings_pages::section(
                Some(tr("Presentation mode")),
                crate::modules::presentation::settings::settings_rows(settings, keymap),
            )]),
            Category::AiLevels => {
                // Without an AI provider the levels have nothing to apply to.
                if self.ready(terms::Feature::AiProvider) {
                    settings_pages::page(crate::modules::ai::settings::levels_sections(&self.ai))
                } else {
                    needs_provider()
                }
            }
            Category::Meter => settings_meter::view(&self.meter, settings, &self.plugins.rows),
            Category::Theme => self.theme.view(settings),
            Category::Profiles => settings_profiles::view(&self.profiles, settings),
            Category::Snippets => settings_snippets::view(&self.snippets, settings),
            Category::Layouts => settings_layouts::view(
                &self.layouts,
                settings,
                settings_workspaces::view(&self.workspaces, settings),
            ),
            // One "Advanced" block for the hosts and the broadcast sections, at the end.
            Category::HostChecks => column![
                settings_hosts::view_checks(&self.hosts, settings),
                app_page::rows_of(
                    &self.view_of(settings, keymap, help),
                    tr("System state when connecting"),
                    &[
                        "checks.state_mode",
                        "checks.state_hosts",
                        "checks.state_checks",
                        "checks.state_fs"
                    ]
                ),
                app_page::rows_of(
                    &self.view_of(settings, keymap, help),
                    tr("Checks in the background"),
                    &["hosts.auto_check"]
                ),
            ]
            .spacing(dim::space_xxl())
            .width(Length::Fill)
            .into(),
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
            Category::SecretsEntries | Category::Secrets | Category::SecretsScripts => {
                let view = self.view_of(settings, keymap, help);
                let removing: Vec<String> = self
                    .pending
                    .messages()
                    .filter_map(|message| match message {
                        Message::Secrets(settings_secrets::Msg::Sources(
                            crate::modules::secrets::sources::page::Msg::Remove(id, _),
                        )) => Some(id.clone()),
                        _ => None,
                    })
                    .collect();
                use crate::modules::secrets::vaultui::page as vault;
                let (part, title, rows): (Element<'a, Message>, &str, &[&str]) = match self.category
                {
                    Category::SecretsEntries => (
                        vault::entries_view(&self.secrets, &view, &removing),
                        tr("Clipboard"),
                        &["secrets.clipboard_clear_seconds"],
                    ),
                    Category::Secrets => (
                        vault::vault_view(&self.secrets, &view, &removing),
                        tr("Backups"),
                        &["secrets.backup_dir", "secrets.backup_weekly"],
                    ),
                    _ => (
                        vault::scripts_view(&self.secrets, &view, &removing),
                        tr("Script access"),
                        &["secrets.script_access"],
                    ),
                };
                let mut cards = column![part, app_page::rows_of(&view, title, rows)]
                    .spacing(ui::tokens().space.l)
                    .width(Length::Fill);
                if self.category == Category::SecretsEntries {
                    cards = cards.push(app_page::rows_of(
                        &view,
                        tr("Entries table"),
                        &["secrets.table_columns"],
                    ));
                }
                cards.into()
            }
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
            Category::Plugins => {
                let mut sections = vec![settings_plugins::view(&self.plugins, settings)];
                sections.extend(app_page::extra_sections(
                    &self.view_of(settings, keymap, help),
                ));
                column(sections)
                    .spacing(dim::space_xxl())
                    .width(Length::Fill)
                    .into()
            }
            Category::Ai => {
                let mut sections = crate::modules::ai::settings::sections(&self.ai);
                // The semantic search needs a provider for its embeddings.
                if self.ready(terms::Feature::AiProvider) {
                    sections.push((
                        4.0,
                        crate::settings_search::view(&self.semsearch, &self.ai.data, settings),
                    ));
                }
                crate::settings_pages::page_weighted(sections)
            }
            Category::AiRights => crate::settings_pages::page_weighted(
                crate::settings_agent::sections(&self.plugins, settings),
            ),
            Category::Transfer => settings_transfer::view(&self.transfer),
            Category::Policy => settings_policy::view(),
            Category::SecretsLock => {
                app_page::core_page(&self.view_of(settings, keymap, help), Category::SecretsLock)
            }
            Category::Rights => settings_rights::view(),
            Category::Modules => self.modules.view(),
        }
    }

    /// What the generated pages need to be drawn.
    fn view_of<'a>(
        &'a self,
        settings: &'a Settings,
        keymap: &'a Keymap,
        help: Help<'a>,
    ) -> app_page::View<'a> {
        let values = self.values(settings);
        let ai_provider = self.ready(terms::Feature::AiProvider);
        let when = app_page::when_of(&values, ai_provider);
        app_page::View {
            schema: &self.schema,
            catalog: &self.catalog,
            settings,
            values,
            when,
            items: &self.items,
            env: &self.env,
            help,
            fonts: &self.fonts,
            hosts: &self.hosts,
            editor: &self.editor,
            keymap,
            tools: self.tools.as_ref(),
            lock: &self.secrets_lock,
        }
    }

    /// Builds the panel once, so the controls register for the keyboard focus (tests: the
    /// view builds lazily inside `responsive`, which the tests do not lay out).
    #[cfg(test)]
    pub fn rebuild(&self, settings: &Settings, keymap: &Keymap) {
        let idle = Help::idle();
        let _ = self.panel(settings, keymap, idle, preferred_size(), 1.0, false);
    }

    /// [`State::rebuild`] with the two-column layout of a wide window.
    #[cfg(test)]
    pub fn rebuild_wide(&self, settings: &Settings, keymap: &Keymap) {
        let idle = Help::idle();
        let _ = self.panel(settings, keymap, idle, preferred_size(), 1.0, true);
    }

    /// Builds the panel like `rebuild` and returns what the page builders made.
    #[cfg(test)]
    pub fn rebuild_recorded(
        &self,
        settings: &Settings,
        keymap: &Keymap,
    ) -> Vec<settings_pages::Recorded> {
        let idle = Help::idle();
        let build = settings_pages::BuildCtx {
            record: Some(Vec::new()),
            ..settings_pages::BuildCtx::opened(self.advanced.clone())
        };
        let (_, _, built) =
            self.panel_built(settings, keymap, idle, preferred_size(), 1.0, false, build);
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
        if index < self.sidebar_stops() {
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
            && self.items.text.contains_key(UI_SCALE_FIELD);
        (
            if left {
                message.or(Some(Message::Item(items::Msg::Submit(UI_SCALE_FIELD))))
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
        // A card's "⋯" menu closes first.
        if self.card_menu.take().is_some() {
            return true;
        }
        // The password generator's popover closes first; the editor below it stays.
        if self.secrets.extras.generator_open() {
            let _ = self.secrets.update(settings_secrets::Msg::Extras(
                crate::modules::secrets::vaultui::extras::Msg::GenClose,
            ));
            self.focus.reset();
            return true;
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

/// From this window width (design pixels, so it follows the interface size) the cards of a
/// page stand in two columns.
pub const TWO_COLUMNS_FROM: f32 = 1100.0;

/// Whether a window of this width (logical pixels) gets two columns of cards.
pub fn two_columns(window_width: f32) -> bool {
    window_width / dim::scaled(1.0) >= TWO_COLUMNS_FROM
}

/// One entry of the navigation.
struct NavEntry {
    icon: ui::Name,
    label: String,
    page: Category,
    selected: bool,
    locked: bool,
    sub: bool,
}

/// A line of one pixel across.
fn rule<'a>(color: iced::Color) -> Element<'a, Message> {
    container(space::horizontal())
        .width(Length::Fill)
        .height(1)
        .style(ui::boxed(color, color, 0.0, 0.0))
        .into()
}

/// A line of one pixel down.
fn vrule<'a>(color: iced::Color) -> Element<'a, Message> {
    container(space::vertical())
        .width(1)
        .height(Length::Fill)
        .style(ui::boxed(color, color, 0.0, 0.0))
        .into()
}

/// The ground of the navigation.
fn boxed_side(color: iced::Color) -> impl Fn(&iced::Theme) -> container::Style {
    ui::boxed(color, color, 0.0, 0.0)
}

/// Text with a line through it (the old value in a list of changes).
fn struck<'a>(content: String, size: f32, color: iced::Color) -> Element<'a, Message> {
    stack![
        ui::label(content, size, color),
        container(
            container(space::horizontal())
                .width(Length::Fill)
                .height(1)
                .style(ui::boxed(color, color, 0.0, 0.0))
        )
        .center_y(Length::Fill)
    ]
    .into()
}

/// The title of the panel: dragging it moves the panel, a double click puts it back.
fn grip<'a>(title: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    mouse_area(title)
        .on_press(Message::DragStart(Drag::Move))
        .on_double_click(Message::ResetPlace)
        .interaction(mouse::Interaction::Grab)
        .into()
}

/// A page of the AI assistant that needs a provider first: what to do about it.
fn needs_provider<'a>() -> Element<'a, Message> {
    settings_pages::page(vec![settings_pages::section(
        Some(tr("AI provider")),
        vec![ui::Notice::new(
            ui::Severity::Info,
            tr("Set up an AI provider first (AI assistant › Providers & models)."),
        )
        .into()],
    )])
}

/// The right and bottom edge and the corner between them, which resize a panel; a press sends
/// `start` with what the drag does. (The settings panel and "What's new" use it.)
pub fn resize_edges<'a, M: Clone + 'a>(start: impl Fn(Drag) -> M) -> Element<'a, M> {
    let edge = dim::scaled(6.0);
    let corner = dim::scaled(14.0);
    // The handle fills its zone. (`space::horizontal()` is as high as nothing: a handle built
    // on it had no area, so the panel could not be resized.)
    let handle = |right: bool, bottom: bool| {
        let kind = Drag::Resize { right, bottom };
        mouse_area(space().width(Length::Fill).height(Length::Fill))
            .on_press(start(kind))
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
        // The grip drawn in the corner (the handle above is what takes the mouse).
        container(
            container(ui::icon(ui::Name::Grip, 14.0, ui::tokens().c.muted))
                .padding(dim::scaled(3.0))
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
        for index in 0..state.sidebar_stops() {
            assert_eq!(state.scroll_id_for(index), sidebar, "{index}");
        }
        assert_eq!(state.scroll_id_for(state.sidebar_stops()), page);
        state.category = Category::Keys;
        let keys: iced::widget::Id = settings_keys::LIST_ID.into();
        assert_eq!(state.scroll_id_for(0), sidebar);
        assert_eq!(state.scroll_id_for(state.sidebar_stops() + 3), keys);
        // While a search shows its hits, they are in the page's scrollable.
        state.search = "keys".into();
        assert_eq!(state.scroll_id_for(state.sidebar_stops() + 3), page);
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
    fn keys_page_changes_and_resets_commands_that_are_not_2x_actions() {
        let current = Settings {
            keys: [
                ("foo", "ctrl+alt+f"),
                ("tab.pin.toggle", "ctrl+alt+1"),
                ("ai.toggle", "ctrl+alt+3"),
                ("plugin.demo.run", "ctrl+alt+4"),
            ]
            .into_iter()
            .map(|(id, chord)| (id.to_owned(), chord.to_owned()))
            .collect(),
            ..Settings::default()
        };
        // The page sends all lines of this version; the line of another version stays.
        let page = |lines: &[(&str, &str)]| {
            Change::Keys(
                lines
                    .iter()
                    .map(|(id, chord)| ((*id).to_owned(), (*chord).to_owned()))
                    .collect(),
            )
            .applied_to(&current)
            .keys
        };
        let changed = page(&[
            ("tab.pin.toggle", "ctrl+alt+2"),
            ("ai.toggle", "ctrl+alt+3"),
            ("plugin.demo.run", "ctrl+alt+4"),
        ]);
        assert_eq!(changed["tab.pin.toggle"], "ctrl+alt+2");
        assert_eq!(changed["foo"], "ctrl+alt+f");
        // Reset of two of them: their lines are gone, not put back.
        let reset = page(&[("plugin.demo.run", "ctrl+alt+4")]);
        assert_eq!(
            reset.keys().map(String::as_str).collect::<Vec<_>>(),
            ["foo", "plugin.demo.run"]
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
    fn values_outside_the_bounds_are_refused() {
        let base = Settings::default();
        let keymap = Keymap::default();
        for (key, value) in [
            ("appearance.font_size", patina_settings::Value::Float(500.0)),
            ("appearance.font_size", patina_settings::Value::Float(1.0)),
            (
                "terminal.scrollback_lines",
                patina_settings::Value::Int(i64::from(u32::MAX)),
            ),
            (
                "notifications.finished_after_secs",
                patina_settings::Value::Int(0),
            ),
            (
                "notifications.finished_after_secs",
                patina_settings::Value::Int(i64::from(u32::MAX)),
            ),
        ] {
            let mut state = State::new();
            let out = state.update(
                Message::Item(items::Msg::Set(key, value.clone())),
                &base,
                &keymap,
            );
            assert_eq!(out, Outcome::Nothing, "{key} {value:?}");
            assert!(state.items.errors.contains_key(key), "{key} {value:?}");
        }
    }

    fn typed(key: &'static str, text: &str) -> Message {
        Message::Item(items::Msg::Input(key, text.to_owned()))
    }

    #[test]
    fn number_fields_check_their_bounds() {
        let settings = Settings::default();
        let keymap = Keymap::default();
        let mut state = State::new();
        for (key, good, bad) in [
            (
                "appearance.font_size",
                &[" 12 ", "12.5", "8", "32"][..],
                &["", "abc", "7", "33", "-1", "NaN", "inf", "1e9"][..],
            ),
            (
                "terminal.scrollback_lines",
                &["0", "100000", " 42 "][..],
                &["", "-1", "100001", "1.5", "x", "99999999999"][..],
            ),
        ] {
            for text in good {
                state.clear_edits();
                let out = state.update(typed(key, text), &Settings::default(), &keymap);
                assert!(
                    matches!(out, Outcome::Apply(_)) || state.items.errors.is_empty(),
                    "{key} {text:?}"
                );
                assert!(!state.items.errors.contains_key(key), "{key} {text:?}");
            }
            for text in bad {
                state.clear_edits();
                let out = state.update(typed(key, text), &settings, &keymap);
                assert_eq!(out, Outcome::Nothing, "{key} {text:?}");
                assert!(state.items.errors.contains_key(key), "{key} {text:?}");
            }
        }
    }

    #[test]
    fn typed_numbers_apply_only_when_valid() {
        let mut state = State::new();
        let settings = Settings::default();
        // Invalid input: nothing is applied, but the text stays visible with its hint.
        assert_eq!(
            state.update(
                typed("terminal.scrollback_lines", "12x"),
                &settings,
                &Keymap::default()
            ),
            Outcome::Nothing
        );
        assert_eq!(
            state
                .items
                .text
                .get("terminal.scrollback_lines")
                .map(String::as_str),
            Some("12x")
        );
        for (key, text) in [
            ("terminal.scrollback_lines", "100001"),
            ("appearance.font_size", ""),
            ("appearance.font_size", "40"),
        ] {
            assert_eq!(
                state.update(typed(key, text), &settings, &Keymap::default()),
                Outcome::Nothing
            );
        }
        // Valid input applies at once.
        let new = apply(
            &mut state,
            typed("terminal.scrollback_lines", "250"),
            &settings,
        );
        assert_eq!(new.terminal.scrollback_lines, 250);
        let new = apply(&mut state, typed("appearance.font_size", "20"), &settings);
        assert_eq!(new.appearance.font_size, 20.0);
        // A button press discards the typed text.
        let _ = apply(
            &mut state,
            Message::Item(items::Msg::Set(
                "appearance.font_size",
                patina_settings::Value::Float(15.0),
            )),
            &new,
        );
        assert!(!state.items.text.contains_key("appearance.font_size"));
        state.clear_edits();
        assert!(state.items.text.is_empty());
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
        // The cards pass their messages on.
        let message = crate::update_card::Msg::Install;
        assert_eq!(
            state.update(
                Message::Updates(message.clone()),
                &Settings::default(),
                &Keymap::default()
            ),
            Outcome::Updates(message)
        );
        // The page shows what the application reports, built in every state.
        let settings = Settings::default();
        let offer = crate::updater::Available {
            tag: "v9.9.9".into(),
            version: "9.9.9".into(),
            kind: crate::updater::InstallKind::Repo(crate::updater::RepoTool::Apt),
            asset: None,
        };
        let phases = [
            crate::update_card::Phase::Available(offer.clone()),
            crate::update_card::Phase::Working {
                offer: offer.clone(),
                work: crate::update_card::Work::Download {
                    done: 5,
                    total: Some(10),
                },
            },
            crate::update_card::Phase::Installed("9.9.9".into()),
            crate::update_card::Phase::Failed {
                offer: Some(offer),
                step: crate::update_log::Step::Signature,
                detail: "invalid".into(),
            },
        ];
        let searches = [
            crate::update_card::Search::Running,
            crate::update_card::Search::UpToDate,
            crate::update_card::Search::Failed("offline".into()),
        ];
        let states = searches
            .into_iter()
            .map(|search| (crate::update_card::Phase::Idle, search))
            .chain(
                phases
                    .into_iter()
                    .map(|phase| (phase, crate::update_card::Search::Idle)),
            );
        for (phase, search) in states {
            let mut updates = crate::update_card::Updates::default();
            updates.phase = phase;
            updates.search = search;
            updates.log = Some(vec!["update: search: up to date".into()]);
            let report = crate::report::State {
                draft: Some(crate::report::Draft::new(
                    crate::report::Parts::default(),
                    "~/r.txt".into(),
                )),
                ..Default::default()
            };
            let help = Help {
                updates: &updates,
                report: &report,
            };
            let _ = state.panel(
                &settings,
                &Keymap::default(),
                help,
                preferred_size(),
                1.0,
                false,
            );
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
    fn interface_size_input_validates() {
        let keymap = Keymap::default();
        let settings = Settings::default();
        for good in ["70", " 125 ", "150%", "150 %", "200"] {
            let mut state = State::new();
            let _ = state.update(typed(UI_SCALE_FIELD, good), &settings, &keymap);
            assert!(!state.items.errors.contains_key(UI_SCALE_FIELD), "{good:?}");
        }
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
            let mut state = State::new();
            let _ = state.update(typed(UI_SCALE_FIELD, bad), &settings, &keymap);
            assert!(state.items.errors.contains_key(UI_SCALE_FIELD), "{bad:?}");
        }
    }

    #[test]
    fn the_typed_interface_size_applies_on_enter_and_when_the_field_is_left() {
        let keymap = Keymap::default();
        let settings = Settings::default();
        let mut state = state();
        // Typing alone changes nothing (each key would rescale the dialog under the cursor).
        assert_eq!(
            state.update(
                Message::Item(items::Msg::Input(UI_SCALE_FIELD, "15".into())),
                &settings,
                &keymap
            ),
            Outcome::Nothing
        );
        assert_eq!(
            state.update(
                Message::Item(items::Msg::Input(UI_SCALE_FIELD, "150".into())),
                &settings,
                &keymap
            ),
            Outcome::Nothing
        );
        // Enter applies it, and the field shows the setting again.
        let applied = apply(
            &mut state,
            Message::Item(items::Msg::Submit(UI_SCALE_FIELD)),
            &settings,
        );
        assert_eq!(applied.appearance.ui_scale, 150);
        assert!(!state.items.text.contains_key(UI_SCALE_FIELD));
        // Invalid or out of range: the old value comes back, nothing is applied.
        for bad in ["abc", "69", "201", ""] {
            let _ = state.update(
                Message::Item(items::Msg::Input(UI_SCALE_FIELD, bad.into())),
                &applied,
                &keymap,
            );
            assert_eq!(
                state.update(
                    Message::Item(items::Msg::Submit(UI_SCALE_FIELD)),
                    &applied,
                    &keymap
                ),
                Outcome::Nothing,
                "{bad:?}"
            );
            assert!(!state.items.text.contains_key(UI_SCALE_FIELD), "{bad:?}");
        }
        // The same value again is no change.
        let _ = state.update(
            Message::Item(items::Msg::Input(UI_SCALE_FIELD, "150".into())),
            &applied,
            &keymap,
        );
        assert_eq!(
            state.update(
                Message::Item(items::Msg::Submit(UI_SCALE_FIELD)),
                &applied,
                &keymap
            ),
            Outcome::Nothing
        );
        // A click elsewhere (no field focused, or another field) applies it as well.
        let _ = state.update(
            Message::Item(items::Msg::Input(UI_SCALE_FIELD, "90".into())),
            &applied,
            &keymap,
        );
        assert_eq!(
            apply(&mut state, Message::FieldBlurred, &applied)
                .appearance
                .ui_scale,
            90
        );
        let _ = state.update(
            Message::Item(items::Msg::Input(UI_SCALE_FIELD, "110".into())),
            &applied,
            &keymap,
        );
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
        let _ = state.update(
            Message::Item(items::Msg::Input(UI_SCALE_FIELD, "120".into())),
            &applied,
            &keymap,
        );
        assert_eq!(
            state.update(
                Message::FieldFocused(UI_SCALE_FIELD.into()),
                &applied,
                &keymap
            ),
            Outcome::Nothing
        );
        assert_eq!(
            state.items.text.get(UI_SCALE_FIELD).map(String::as_str),
            Some("120")
        );
        // Another page, closing the dialog, or a button take it along.
        assert_eq!(
            apply(&mut state, Message::Select(Category::Terminal), &applied)
                .appearance
                .ui_scale,
            120
        );
        let _ = state.update(
            Message::Item(items::Msg::Input(UI_SCALE_FIELD, "130".into())),
            &applied,
            &keymap,
        );
        assert_eq!(
            state.finish(&applied).map(|s| s.appearance.ui_scale),
            Some(130)
        );
        let _ = state.update(
            Message::Item(items::Msg::Input(UI_SCALE_FIELD, "140".into())),
            &applied,
            &keymap,
        );
        let both = apply(
            &mut state,
            Message::Item(items::Msg::Set(
                "terminal.copy_on_select",
                patina_settings::Value::Bool(true),
            )),
            &applied,
        );
        assert_eq!(
            (both.appearance.ui_scale, both.terminal.copy_on_select),
            (140, true)
        );
        // The stepper buttons replace what was typed.
        let _ = state.update(
            Message::Item(items::Msg::Input(UI_SCALE_FIELD, "180".into())),
            &applied,
            &keymap,
        );
        assert_eq!(
            apply(
                &mut state,
                Message::Item(items::Msg::Set(
                    UI_SCALE_FIELD,
                    patina_settings::Value::Int(160),
                )),
                &applied,
            )
            .appearance
            .ui_scale,
            160
        );
        assert!(!state.items.text.contains_key(UI_SCALE_FIELD));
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
        let _ = state.update(
            Message::Item(items::Msg::Input(UI_SCALE_FIELD, "175".into())),
            &settings,
            &keymap,
        );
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
        assert_eq!(
            message,
            Some(Message::Item(items::Msg::Submit(UI_SCALE_FIELD)))
        );
        assert_ne!(state.focus.current(), Some(field));
        assert_eq!(
            apply(
                &mut state,
                Message::Item(items::Msg::Submit(UI_SCALE_FIELD)),
                &settings
            )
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
        let _ = state.update(
            Message::Item(items::Msg::Input(UI_SCALE_FIELD, "80".into())),
            &settings,
            &keymap,
        );
        assert!(state.escape_consumed());
        assert!(!state.items.text.contains_key(UI_SCALE_FIELD));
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
    fn a_card_menu_closes_with_the_next_action_and_with_escape() {
        let keymap = Keymap::default();
        let settings = Settings::default();
        let mut state = state();
        let open = Message::CardMenu(Some("Language and start".into()));
        let _ = state.update(open.clone(), &settings, &keymap);
        assert_eq!(state.card_menu.as_deref(), Some("Language and start"));
        // The clock ticking leaves it open; a page change closes it.
        let _ = state.update(Message::Tick(Instant::now()), &settings, &keymap);
        assert!(state.card_menu.is_some());
        let _ = state.update(Message::Select(Category::Terminal), &settings, &keymap);
        assert_eq!(state.card_menu, None);
        // Escape closes only the menu; the dialog stays.
        let _ = state.update(open, &settings, &keymap);
        assert!(state.escape_consumed());
        assert_eq!(state.card_menu, None);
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
        assert_eq!(changed, ["Cursor blink", "Scrollback lines"]);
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
            assert_eq!(
                state.update(Message::Reset(key), &settings, &keymap),
                Outcome::Nothing,
                "{key}"
            );
        }
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
        assert!(matches!(
            state.update(Message::Reset("general.check_updates"), &settings, &keymap),
            Outcome::Apply(_)
        ));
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
                .any(|found| found.page == Category::AiLevels)
        };
        assert!(!found(&mut state));
        let _ = state.update(Message::Select(Category::AiLevels), &settings, &keymap);
        let headings = |state: &State| {
            state
                .rebuild_recorded(&settings, &keymap)
                .into_iter()
                .filter(|seen| seen.kind == settings_pages::RecordKind::Section)
                .map(|seen| seen.label)
                .collect::<Vec<_>>()
        };
        // Without a provider the page says what to set up first.
        assert_eq!(headings(&state), ["AI provider"]);
        state.ai.data.config.providers = vec![a_provider()];
        assert!(found(&mut state));
        let _ = state.update(Message::Select(Category::AiLevels), &settings, &keymap);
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
            let n = state.sidebar_stops();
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
            let entries = state.nav_entries();
            assert_eq!(
                chosen,
                [entries.iter().position(|e| e.selected).unwrap()],
                "{category:?}: one tab stop, the shown page"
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
            // The policy page only shows text, the modules page its rows (none in a test), the
            // classification asks for an AI provider first (none in a test).
            if !matches!(
                category,
                Category::Policy | Category::Rights | Category::Modules | Category::AiLevels
            ) {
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
        // The entries of the navigation (with the sub-pages of the shown group).
        let navigation = |page: Category| {
            let mut probe = State::with_hosts(settings_hosts::State::with_paths(None, None));
            probe.category = page;
            probe.sidebar_stops() - 1
        };
        let general = slots_of(&mut state, Category::General, &settings);
        // The language segments; the dropdown screen is a list.
        assert_eq!(
            count(&general, focus::Kind::Radio) - navigation(Category::General),
            3
        );
        assert_eq!(
            count(&general, focus::Kind::Press),
            7 + 2 + 2 + 2 + 1,
            "seven switches, \"Check for updates now\" and \"Show update log\" (Updates), \
             \"Open log folder\" and \"Create diagnostic report …\" (Report a problem), the \
             \"⋯\" of the two cards of settings and the \
             close button"
        );
        let system = slots_of(&mut state, Category::System, &settings);
        assert_eq!(
            count(&system, focus::Kind::Radio) - navigation(Category::System),
            5,
            "the log level"
        );
        assert_eq!(
            count(&system, focus::Kind::Press),
            2 + 1 + 1 + 1,
            "one instance, software rendering, the \"⋯\" of their card, the tool check and the \
             close button"
        );
        let appearance = slots_of(&mut state, Category::Appearance, &settings);
        assert_eq!(
            count(&appearance, focus::Kind::Radio) - navigation(Category::Appearance),
            crate::settings_pages::scheme_choices().len(),
            "a card for every scheme and for following the system"
        );
        assert_eq!(
            count(&appearance, focus::Kind::Text),
            1 + 3,
            "the search field, the accent, the font size and the interface size"
        );
        assert_eq!(
            count(&appearance, focus::Kind::Adjust),
            4,
            "font choice, font size, interface size, background opacity"
        );
        let terminal = slots_of(&mut state, Category::Terminal, &settings);
        assert_eq!(
            count(&terminal, focus::Kind::Adjust),
            4,
            "scrollback, the commands the input history keeps per host, the coding agents' \
             silence delay and the preview's size"
        );
        state.advanced.insert(Category::Terminal);
        let terminal = slots_of(&mut state, Category::Terminal, &settings);
        assert_eq!(
            count(&terminal, focus::Kind::Adjust),
            6,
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
            Category::Ai => Some(Message::Ai(crate::modules::ai::settings::Msg::Add)),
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
        assert_eq!(advanced_changed(&changed, Category::Terminal), 2);
        focus::clear(Scope::Settings);
    }

    /// How many items of the page's "Advanced" block differ from their default.
    fn advanced_changed(settings: &Settings, page: Category) -> usize {
        let state = State::new();
        app_page::advanced_changed(&state.schema, &state.values(settings), page)
    }

    #[test]
    fn the_advanced_headers_count_the_options_that_differ_from_the_default() {
        let default = Settings::default();
        assert_eq!(advanced_changed(&default, Category::Appearance), 0);
        assert_eq!(advanced_changed(&default, Category::Terminal), 0);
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
        assert_eq!(advanced_changed(&changed, Category::Appearance), 1);
        assert_eq!(advanced_changed(&changed, Category::Terminal), 3);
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
    const MAY_BE_ABSENT: &[&str] = &[
        "Network of one interface",
        "Plugin entries",
        "Embeddings from",
    ];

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
    fn a_provider() -> crate::modules::ai::provider::Provider {
        crate::modules::ai::provider::Provider {
            id: "p1".into(),
            name: "Here".into(),
            kind: crate::modules::ai::provider::Kind::Ollama,
            url: "http://localhost:11434".into(),
            model: "m".into(),
            approved: Some("http://localhost:11434".into()),
        }
    }

    #[test]
    fn the_search_list_and_the_rows_of_the_pages_agree() {
        use settings_pages::RecordKind;
        use terms::{Anchor, ENTRIES};
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
        let dir = crate::test_dir::TempDir::new();
        let state = State::new();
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
            // Each item of the schema on the page is a row of it, with the title the search
            // shows, inside the "Advanced" block exactly when the table says so.
            for (key, advanced) in settings_app::page::keys_of(category) {
                // Drawn under a heading of their own (the search terms lead there).
                if matches!(key, "appearance.scheme" | "appearance.font_size") {
                    continue;
                }
                // The KeePass files are the rows of the "Sources" card of the Secrets page.
                if key == "secrets.kdbx_files" {
                    continue;
                }
                let title = state
                    .catalog
                    .shown(&state.schema.item(key).expect("in the schema").title);
                match recorded.iter().find(|seen| {
                    matches!(seen.kind, RecordKind::Row | RecordKind::Section)
                        && seen.label == title
                }) {
                    Some(seen) => assert_eq!(seen.advanced, advanced, "{category:?}: {key}"),
                    None => assert!(
                        MAY_BE_ABSENT.contains(&title.as_str()) || hidden_by_default(key),
                        "{category:?}: the row “{title}” of {key} is not on the page"
                    ),
                }
            }
            // Each row of the program's own texts has its line in the list.
            for seen in recorded.iter().filter(|seen| {
                seen.kind == RecordKind::Row
                    && crate::i18n::tests::has_german(&seen.label)
                    && !unlisted(category, &seen.label)
            }) {
                let in_schema = settings_app::page::keys_of(category)
                    .iter()
                    .any(|(key, _)| {
                        state
                            .schema
                            .item(key)
                            .is_some_and(|item| state.catalog.shown(&item.title) == seen.label)
                    });
                assert!(
                    in_schema
                        || entries.iter().any(|entry| entry.label == seen.label
                            || matches!(entry.anchor, Anchor::Row(label) if label == seen.label)),
                    "{category:?}: the row “{}” is neither in the schema nor in the search terms",
                    seen.label
                );
            }
        }
        focus::clear(Scope::Settings);
    }

    /// Items that show only while another one is on or a feature is set up.
    fn hidden_by_default(key: &str) -> bool {
        matches!(
            key,
            "terminal.images_ssh" | "notifications.desktop" | "extras.dim_strength"
        )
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
    fn a_plugin_page_with_coloured_choices_a_button_and_rows_draws_and_a_press_goes_to_plugins() {
        use patina_settings::{Choice, Item, Kind, Section, Value};
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
        let settings = Settings::default();
        let keymap = Keymap::default();
        let mut state = state();
        let rows = r#"[{"label":"web-01","value":"3","color":"danger","children":[{"label":"disk full"}]}]"#;
        let section = Section::new("plugin.demo.general", "plugin.demo", "demo.title", 900)
            .item(Item::new(
                "plugin.demo.state",
                "demo.state",
                Kind::Choice(vec![
                    Choice::new("ok", "demo.ok").coloured("success"),
                    Choice::new("bad", "demo.bad").coloured("danger"),
                    Choice::new("plain", "demo.plain"),
                ]),
                Value::Text("ok".into()),
            ))
            .item(Item::new(
                "plugin.demo.go",
                "demo.go",
                Kind::Button(None),
                Value::Text(String::new()),
            ))
            .item(Item::new(
                "plugin.demo.rows",
                "demo.rows",
                Kind::Tree,
                Value::Text(String::new()),
            ));
        let mut active = patina_docks::ActiveContributions::default();
        active.settings.push(patina_docks::Owned {
            owner: patina_ids::ModuleId::parse("plugin.demo").unwrap(),
            value: section,
        });
        let texts = [
            ("demo.title", "Demo"),
            ("demo.state", "State"),
            ("demo.ok", "Fine"),
            ("demo.bad", "Broken"),
            ("demo.plain", "Plain"),
            ("demo.go", "Go"),
            ("demo.rows", "Alarms"),
        ]
        .map(|(a, b)| (a.to_owned(), b.to_owned()));
        let errors = state.set_active(
            &active,
            &texts,
            &settings,
            &crate::commands_facts::ModuleSet::default(),
        );
        assert!(errors.is_empty(), "{errors:?}");
        state
            .extra_values
            .insert("plugin.demo.rows".to_owned(), Value::Text(rows.to_owned()));
        let _ = state.update(Message::Select(Category::Plugins), &settings, &keymap);
        state.rebuild(&settings, &keymap);
        // The press of the button is for the plugins, not a change of a setting.
        let out = state.update(
            Message::Item(items::Msg::Press("plugin.demo.go")),
            &settings,
            &keymap,
        );
        assert!(
            matches!(&out, Outcome::Plugins(settings_plugins::Request::Press(k)) if k == "plugin.demo.go"),
            "{out:?}"
        );
        // Neither the button nor the rows ever count as a changed value.
        assert!(state.take_plugin_changes().is_empty());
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
            .position(|found| found.label == "Blur behind the terminal")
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
        assert!(state.target.is_some());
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
        assert!(state.target.is_some());
        let _ = state.update(Message::Select(Category::General), &settings, &keymap);
        assert_eq!(state.target, None);

        // A page hit scrolls nothing; Enter in the field opens the best hit.
        let _ = state.update(
            Message::SearchInput("keyboard shortcuts".into()),
            &settings,
            &keymap,
        );
        let first = state.hits.first().cloned().expect("a hit");
        let _ = state.update(Message::SearchSubmit, &settings, &keymap);
        assert_eq!(state.category, first.page);
        assert_eq!(state.target.is_some(), first.goal != app_search::Goal::Page);
        if first.goal == app_search::Goal::Page {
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
                    Some(Message::Item(items::Msg::Set("general.language", _)))
                )
            })
            .collect();
        let language_is = |value: &str| {
            Some(Message::Item(items::Msg::Set(
                "general.language",
                patina_settings::Value::Text(value.to_owned()),
            )))
        };
        assert_eq!(language.len(), 3);
        state.focus.set(language[0], &slots);
        let (message, _) = state.key(
            &Key::Named(iced::keyboard::key::Named::ArrowRight),
            Modifiers::empty(),
        );
        assert_eq!(message, language_is("en"));
        assert_eq!(state.focus.current(), Some(language[1]));
        let (message, _) = state.key(
            &Key::Named(iced::keyboard::key::Named::ArrowUp),
            Modifiers::empty(),
        );
        assert_eq!(message, language_is("auto"));
        let (message, _) = state.key(
            &Key::Named(iced::keyboard::key::Named::ArrowLeft),
            Modifiers::empty(),
        );
        assert_eq!(message, language_is("de"), "wraps");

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
        state.focus.set(state.sidebar_stops(), &slots);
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
            Some(Message::Item(items::Msg::Set(
                "terminal.scrollback_lines",
                patina_settings::Value::Int(i64::from(settings.terminal.scrollback_lines) + 1000)
            )))
        );
        let (less, _) = state.key(
            &Key::Named(iced::keyboard::key::Named::ArrowDown),
            Modifiers::empty(),
        );
        assert_eq!(
            less,
            Some(Message::Item(items::Msg::Set(
                "terminal.scrollback_lines",
                patina_settings::Value::Int(i64::from(settings.terminal.scrollback_lines) - 1000)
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
                semantic: schemes::Semantic::NONE,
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
            let _ = state.view(&settings, &Keymap::default(), Help::idle(), 1.0);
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
                            let _ = state.view(&settings, &Keymap::default(), Help::idle(), 1.0);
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
                "Appearance",
                "Keyboard shortcuts",
                "Layouts & workspaces",
                "Theme editor",
                "Performance meter",
                "Export & Import",
                "Terminal",
                "Profiles",
                "Extras",
                "Snippets",
                "Rules",
                "Team library",
                "Hosts & Broadcast",
                "Connection checks",
                "Tunnels",
                "VPN",
                "Relay & sharing",
                "Entries & sources",
                "Vault",
                "Locking & notices",
                "Scripts & access",
                "Providers & models",
                "Rights & autonomous mode",
                "Classification",
                "Plugins",
                "Modules",
                "Presentation mode",
                "Rights & log",
                "Policy",
                "System",
            ]
        );
        let sections: Vec<_> = Section::ALL.iter().map(|s| s.label()).collect();
        assert_eq!(
            sections,
            [
                "General",
                "Terminal",
                "Snippets & automation",
                "Connections",
                "Password manager",
                "AI assistant",
                "Plugins & modules",
                "Security & privacy",
                "Advanced",
            ]
        );
        // Every page belongs to exactly one section, in the order of the pages.
        let listed: Vec<Category> = Section::ALL
            .iter()
            .flat_map(|section| section.pages().iter().copied())
            .collect();
        assert_eq!(listed, Category::ALL);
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
                    let _ = state.view(&settings, &keymap, Help::idle(), 1.0);
                    let _ = state.panel(
                        &settings,
                        &keymap,
                        Help::idle(),
                        preferred_size(),
                        1.0,
                        false,
                    );
                }
            }
            for (key, text) in [
                ("appearance.font_size", "x"),
                ("terminal.scrollback_lines", "-1"),
                (UI_SCALE_FIELD, "5"),
            ] {
                let _ = state.update(typed(key, text), &settings, &keymap);
            }
            let _ = state.panel(
                &settings,
                &keymap,
                Help::idle(),
                preferred_size(),
                1.0,
                false,
            );
        }
        crate::i18n::set_language(crate::i18n::Lang::En);
    }

    #[test]
    fn sections_have_their_own_icons_and_every_page_one_section() {
        for (i, a) in Section::ALL.iter().enumerate() {
            for b in &Section::ALL[i + 1..] {
                assert_ne!(a.icon(), b.icon(), "{a:?} and {b:?}");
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
                let _ = state.view(&settings, &keymap, Help::idle(), 1.0);
                let _ = state.panel(
                    &settings,
                    &keymap,
                    Help::idle(),
                    preferred_size(),
                    1.0,
                    false,
                );
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
    }

    #[test]
    fn every_page_builds_at_both_widths_in_every_scheme_scale_and_language() {
        use crate::colors::{self, Scheme};
        let _ = crate::view::measure_cell(14.0);
        let keymap = Keymap::default();
        let settings = Settings::default();
        for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_language(language);
            for scheme in crate::schemes::BUILT_IN {
                colors::set_scheme(scheme);
                for scale in [70, 100, 200] {
                    theme::dim::with_ui_scale(scale, || {
                        let mut state = State::new();
                        state.advanced = Category::ALL.into_iter().collect();
                        for category in Category::ALL {
                            state.category = category;
                            for wide in [false, true] {
                                let _ = state.panel(
                                    &settings,
                                    &keymap,
                                    Help::idle(),
                                    preferred_size(),
                                    1.0,
                                    wide,
                                );
                            }
                        }
                    });
                }
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
        crate::i18n::set_language(crate::i18n::Lang::En);
    }

    #[test]
    fn two_columns_start_at_1100_logical_pixels_of_the_window() {
        assert!(!two_columns(1099.0));
        assert!(two_columns(1100.0));
        theme::dim::with_ui_scale(200, || {
            assert!(!two_columns(2199.0), "the width counts in interface units");
            assert!(two_columns(2200.0));
        });
        // The pages that are a list beside an editor keep one column.
        assert!(!Category::Profiles.two_columns());
        assert!(Category::Hosts.two_columns());
    }

    #[test]
    fn every_page_is_reachable_through_the_navigation() {
        let state = State::new();
        for page in Category::ALL {
            let mut state = State::new();
            state.category = page;
            let entries = state.nav_entries();
            // Exactly one entry shows the page as the chosen one, and clicking it leads there.
            let chosen: Vec<_> = entries.iter().filter(|e| e.selected).collect();
            assert_eq!(chosen.len(), 1, "{page:?}");
            // The group of the page is in the navigation, and its page list contains the page
            // (as the group's entry or as a sub-page shown while the group is open).
            let group = page.section();
            assert!(
                entries.iter().any(|e| e.label == group.label() && !e.sub),
                "{page:?}: group {}",
                group.label()
            );
            assert!(
                entries.iter().any(|e| e.page == page),
                "{page:?} has no entry while its group is open"
            );
        }
        // Every group is in the navigation, each with the page it opens.
        let groups: Vec<_> = state.nav_entries().into_iter().filter(|e| !e.sub).collect();
        let shown: Vec<_> = Section::ALL
            .into_iter()
            .filter(|s| !state.pages_of(*s).is_empty())
            .collect();
        assert_eq!(groups.len(), shown.len());
        for (entry, section) in groups.iter().zip(&shown) {
            assert_eq!(entry.page, state.pages_of(*section)[0]);
        }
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

    /// Searches for `label` and gives the index of the hit with that label on `page`.
    fn entry_of(state: &mut State, page: Category, label: &str) -> usize {
        let _ = state.update(
            Message::SearchInput(label.to_owned()),
            &Settings::default(),
            &Keymap::default(),
        );
        state
            .hits
            .iter()
            .position(|found| found.page == page && found.label == label)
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
        let index = entry_of(&mut state, Category::Terminal, "Scrollback lines");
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
        let mut state = state();
        let _ = state.update(Message::Select(Category::Rules), &settings, &keymap);
        state.rules.editor = Some(settings_rules::Editor::new(
            None,
            crate::rule_form::Form::default(),
        ));
        let index = entry_of(&mut state, Category::Rules, "Run without asking");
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
        let index = entry_of(&mut state, Category::Rules, "Run without asking");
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
        let mut state = state();
        let index = entry_of(&mut state, Category::Tunnels, "Jump hosts (optional)");
        let _ = state.update(Message::SearchOpen(index), &settings, &keymap);
        assert!(state.target.is_some());
        let _ = state.update(
            Message::Tunnels(settings_tunnels::Msg::Hosts(Vec::new())),
            &settings,
            &keymap,
        );
        assert!(state.target.is_some());
    }
}
