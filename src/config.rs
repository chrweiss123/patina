// SPDX-License-Identifier: GPL-3.0-or-later
//! User settings: data model plus a small, strict reader and writer for the
//! `config.toml` file.
//!
//! The file uses a subset of TOML: `version = 1`, the tables `[general]`,
//! `[appearance]`, `[terminal]`, `[keys]`, `[hosts]` and `[broadcast]`, the array
//! of tables `[[profile]]` (see `profiles.rs`), values
//! that are strings, booleans, integers, floats or arrays of strings (which may
//! span several lines, with comments and a trailing comma), and `#` comments.
//! No external TOML crate is used.
//!
//! Reading never fails and never panics: a missing file means defaults, and
//! every missing or unusable value falls back to a default and produces one
//! user-facing notice. Writing is atomic (temp file + rename) with mode 600 in
//! a directory with mode 700.

// Parts of the data model are only consumed by the settings dialog (later work).

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use iced::futures::channel::mpsc;
use iced::futures::Stream;
use iced::Subscription;

use crate::theme::dim::{UI_SCALE_DEFAULT, UI_SCALE_MAX, UI_SCALE_MIN};

use crate::i18n::{fill, tr};
use crate::layouts::Layouts;
use crate::modules::case::evidence::redact::{Category, MAX_REDACT_PATTERNS};
use crate::profiles::{self, Profile, Profiles};
use crate::schemes::{self, Scheme};
use crate::snippets::Snippets;

/// Schema version written to and expected in the file.
pub const SCHEMA_VERSION: i64 = 1;
pub const MIN_FONT_SIZE: f32 = 8.0;
pub const MAX_FONT_SIZE: f32 = 32.0;
pub const DEFAULT_FONT_SIZE: f32 = 14.0;
pub const MAX_SCROLLBACK_LINES: u32 = 100_000;
/// Longest time a copy stays in the clipboard history, in minutes.
pub const MAX_CLIPBOARD_HISTORY_MINUTES: u32 = 120;
pub const DEFAULT_SCROLLBACK_LINES: u32 = 10_000;
/// Opacity of the terminal area in percent (`appearance.background_opacity`).
pub const MIN_OPACITY: u32 = 30;
pub const MAX_OPACITY: u32 = 100;
pub const MIN_HOSTS_PER_TAB: u32 = 1;
pub const MAX_HOSTS_PER_TAB: u32 = 64;
pub const DEFAULT_HOSTS_PER_TAB: u32 = 12;
/// How long an unused shared ssh connection stays open (`hosts.share_keep_seconds`,
/// OpenSSH's `ControlPersist`): never forever.
pub const MIN_SHARE_KEEP_SECONDS: u32 = 10;
pub const MAX_SHARE_KEEP_SECONDS: u32 = 3600;
pub const DEFAULT_SHARE_KEEP_SECONDS: u32 = 300;
pub const MIN_FINISHED_AFTER_SECS: u32 = 1;
pub const MAX_FINISHED_AFTER_SECS: u32 = 3600;
/// Most days old recordings can be kept before the clean-up deletes them (0: never deleted).
pub const MAX_RECORDING_KEEP_DAYS: u32 = 3650;
pub const DEFAULT_FINISHED_AFTER_SECS: u32 = 10;
/// Seconds of silence after which a coding agent counts as waiting even without a question on
/// its screen (`notifications.agent_quiet_secs`; 0: silence never counts, see `modules/agents`).
pub const MIN_AGENT_QUIET_SECS: u32 = 10;
pub const MAX_AGENT_QUIET_SECS: u32 = 3600;
pub const DEFAULT_AGENT_QUIET_SECS: u32 = 60;
pub const DEFAULT_LIVE_PATTERN: &str = "-live-";
/// Most entries kept from `broadcast.confirm_commands`.
pub const MAX_CONFIRM_COMMANDS: usize = 100;
/// Larger files are not read at all.
pub(crate) const MAX_FILE_BYTES: u64 = 1 << 20;
/// Limits that keep a hostile or broken file from blowing up memory or the notice bar.
pub(crate) const MAX_KEY_ENTRIES: usize = 256;
pub(crate) const MAX_TEXT_LEN: usize = 200;
const MAX_NOTICES: usize = 20;
/// How often the file is checked for outside changes.
const POLL_INTERVAL: Duration = Duration::from_secs(2);

// ---------------------------------------------------------------------------
// Data model
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub general: General,
    pub appearance: Appearance,
    pub terminal: Terminal,
    /// Action ID → chord such as `ctrl+shift+t`. Only user overrides are stored.
    pub keys: BTreeMap<String, String>,
    pub hosts: Hosts,
    pub broadcast: Broadcast,
    pub shell: ShellSettings,
    pub notifications: Notifications,
    pub recording: RecordingSettings,
    /// Presentation mode: what it masks (see `present.rs`).
    pub presentation: Presentation,
    /// The input editor under the terminal (see `editor/`).
    pub editor: EditorSettings,
    /// The semantic search (see `semsearch_app.rs`).
    pub search: SearchSettings,
    /// The dropdown window (`patina --toggle`, see `dropdown.rs`).
    pub dropdown: Dropdown,
    /// The performance meter in the header bar (see `meter/`).
    pub meter: MeterSettings,
    /// Small conveniences, all off by default (see `extras.rs`).
    pub extras: crate::extras::Extras,
    /// Plugins (see `plugin/`).
    pub plugins: PluginSettings,
    /// The context menu: the entries the user hid (see `menu.rs`).
    pub menu: MenuSettings,
    /// The AI agent (see `modules/ai/agent`).
    pub agent: AgentSettings,
    /// The `[[profile]]` entries and `general.default_profile` (see `profiles.rs`).
    pub profiles: Profiles,
    /// The command snippets. They live in their own file (`snippets.toml`, see
    /// `snippets.rs`), never in `config.toml`: this field is neither read from nor
    /// written to the config file; it only travels with the settings so that the
    /// settings dialog can edit them like everything else.
    pub snippets: Snippets,
    /// The saved layouts (see `layouts.rs`). Like the snippets, the list lives in its own file
    /// (`layouts.toml`) and is neither read from nor written to the config file; only the name
    /// of the start layout (`layouts.start`) is `general.start_layout` here.
    pub layouts: Layouts,
    /// The rules (see `rules/`). Like the snippets they live in their own file (`rules.toml`)
    /// and are neither read from nor written to the config file.
    pub rules: crate::rules::RuleSet,
    /// The SSH tunnels (see `tunnels/`). Like the rules they live in their own file
    /// (`tunnels.toml`) and are neither read from nor written to the config file.
    pub tunnels: crate::tunnels::TunnelSet,
    /// The workspaces (see `workspaces.rs`). Like the tunnels they live in their own file
    /// (`workspaces.toml`) and are neither read from nor written to the config file.
    pub workspaces: crate::workspaces::Workspaces,
    /// Live sharing: hints, guests' times, the outer layer (see `modules/relay/share/settings.rs`).
    pub sharing: crate::remote::share::settings::ShareSettings,
    /// Patina Secrets: when the vault locks itself (see `secrets/`).
    pub secrets: crate::modules::secrets::session::SecretSettings,
    /// Connection checks of host panes (see `modules/checks`).
    pub checks: crate::modules::checks::engine::Settings,
    /// The file preview pane (see `preview/`).
    pub preview: PreviewSettings,
}

/// The file preview pane: the most it reads of a file, whether a log follows its end and
/// whether long lines wrap (`[preview]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewSettings {
    /// MiB read of a file (`crate::modules::preview::MIB_RANGE`).
    pub max_size_mib: u32,
    pub follow: bool,
    pub wrap: bool,
}

impl Default for PreviewSettings {
    fn default() -> Self {
        Self {
            max_size_mib: crate::modules::preview::MIB_RANGE.0,
            follow: false,
            wrap: false,
        }
    }
}

/// Plugins: the master switch. Which plugins are installed, enabled and allowed what lives
/// with each plugin (`$XDG_DATA_HOME/patina/plugins/<name>/grants.toml`), not here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginSettings {
    /// Off: no plugin is loaded (as with `patina --no-plugins`).
    pub enabled: bool,
}

impl Default for PluginSettings {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// The context menu (Settings → Extras → Context menu).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuSettings {
    /// Ids of `menu::ENTRIES` the user hid, in the order they were hidden. Unknown but
    /// well-formed ids are kept (entries of other versions).
    pub hidden: Vec<String>,
}

/// The AI agent (Settings → AI assistant): where its read commands run and which plugins'
/// data it may read. What it may do is chosen in its panel, never here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentSettings {
    /// Where read commands run (`channel`: beside the pane; `pane`: typed into it).
    pub place: crate::modules::ai::rights::ExecPlace,
    /// Ids of the plugins whose published `ai.*` data the agent may read.
    pub plugins: Vec<String>,
    /// The level "Autonomous" is offered in the panel at all (off by default; the policy can
    /// close it for good). Switching it on in a window still needs the warning.
    pub autonomous: bool,
    /// Short event hints (a command finished, an error, new output) go to the model.
    pub hints: bool,
    /// The reach a new run starts with.
    pub reach: crate::modules::ai::rights::AgentReach,
    /// What happens to the conversation when a session ends (`off`, `ask`, `case`).
    pub keep_history: crate::modules::ai::rights::KeepHistory,
}

impl Default for AgentSettings {
    fn default() -> Self {
        Self {
            place: Default::default(),
            plugins: Vec::new(),
            autonomous: false,
            hints: true,
            reach: Default::default(),
            keep_history: Default::default(),
        }
    }
}

/// The most plugins `[agent] plugins` names.
pub const MAX_AGENT_PLUGINS: usize = 16;

/// The most ids `[menu] hidden` keeps.
pub const MAX_MENU_HIDDEN: usize = 64;
/// The longest id of a context menu entry.
const MAX_MENU_ID_CHARS: usize = 48;

/// The longest value of a choice setting that is taken for an id of a later version.
const MAX_CHOICE_ID_CHARS: usize = 32;

/// Whether `text` looks like the id of a choice setting (`"block"`, `"on-start"`): 1 to 32 of
/// `a-z`, `0-9`, `_` and `-`.
fn choice_id_like(text: &str) -> bool {
    (1..=MAX_CHOICE_ID_CHARS).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// Whether `id` is a well-formed id of a context menu entry (the id of its command): 1 to 48 of
/// `a-z`, `0-9`, `_`, `-` and `.`, starting with a letter.
pub fn menu_id_ok(id: &str) -> bool {
    id.len() <= MAX_MENU_ID_CHARS
        && id.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.'))
}

/// Recording the output of a pane to a file (see `recorder.rs`).
#[derive(Clone, Debug, PartialEq)]
pub struct RecordingSettings {
    /// Where the files go; empty: `<documents folder>/patina-protokolle`. An absolute path
    /// (or one starting with `~/`); anything else is refused when a recording starts.
    pub folder: String,
    /// Recordings older than this many days are deleted (at start and once a day);
    /// 0: never (the default). At most `MAX_RECORDING_KEEP_DAYS`.
    pub keep_days: u32,
    /// Host patterns (as `broadcast.live_pattern`) for which the evidence log starts by
    /// itself; empty (the default): never.
    pub auto_hosts: String,
    /// What is redacted by default: ticked in the export, used by "Copy block as evidence"
    /// (in the order of `Category::ALL`, no repeats; default: tokens and passwords).
    pub redact: Vec<Category>,
    /// The user's own redaction patterns (regular expressions), at most
    /// `MAX_REDACT_PATTERNS`; compiled where they are used.
    pub redact_patterns: Vec<String>,
}

impl Default for RecordingSettings {
    fn default() -> Self {
        Self {
            folder: String::new(),
            keep_days: 0,
            auto_hosts: String::new(),
            redact: vec![Category::Secret],
            redact_patterns: Vec::new(),
        }
    }
}

/// Presentation mode (`[presentation]`, see `present.rs`). Whether it is on is not saved:
/// every start begins with it off.
#[derive(Clone, Debug, PartialEq)]
pub struct Presentation {
    /// What is masked (in the order of `Category::ALL`, no repeats; default: everything).
    /// The own patterns are `recording.redact_patterns`.
    pub mask: Vec<Category>,
}

impl Default for Presentation {
    fn default() -> Self {
        Self {
            mask: Category::ALL.to_vec(),
        }
    }
}

/// Where the input editor's history is kept. Ordered: a stricter mode is greater (the system
/// policy can demand at least one, see `policy::Policy::editor_history`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum HistoryMode {
    /// In memory and in `input-history.json` in the state folder.
    #[default]
    File,
    /// In memory only, for this session.
    Memory,
    /// Not kept at all.
    Off,
}

impl HistoryMode {
    pub const ALL: [HistoryMode; 3] = [HistoryMode::File, HistoryMode::Memory, HistoryMode::Off];

    /// The identifier used in the config file and the policy.
    pub fn id(self) -> &'static str {
        match self {
            HistoryMode::File => "file",
            HistoryMode::Memory => "memory",
            HistoryMode::Off => "off",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|mode| mode.id().eq_ignore_ascii_case(id))
    }
}

/// The fewest and the most commands the input history keeps per host.
pub const EDITOR_HISTORY_RANGE: (u32, u32) = (10, 10_000);

/// The input editor (see `editor/`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorSettings {
    /// New panes start with the editor (Ctrl+Shift+J switches it per pane).
    pub enabled: bool,
    /// Where the commands sent with it are kept.
    pub history: HistoryMode,
    /// Commands kept per host (`EDITOR_HISTORY_RANGE`).
    pub history_max: u32,
    /// The newest matching command shows grey after the cursor.
    pub suggestions: bool,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            history: HistoryMode::File,
            history_max: 1000,
            suggestions: true,
        }
    }
}

/// The embedding model the semantic search asks for by default.
pub const DEFAULT_SEARCH_MODEL: &str = "nomic-embed-text";

/// The semantic search (see `semsearch_app.rs`): off by default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchSettings {
    /// On: the history, evidence logs and case files are indexed (embeddings from a local
    /// Ollama of the AI assistant's providers) and can be searched.
    pub enabled: bool,
    /// The AI provider (its id) that makes the embeddings; empty: the first that may.
    pub provider: String,
    /// The embedding model.
    pub model: String,
}

impl Default for SearchSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: String::new(),
            model: DEFAULT_SEARCH_MODEL.to_owned(),
        }
    }
}

/// Smallest and largest height of the dropdown window, in percent of the screen.
pub const DROPDOWN_HEIGHT_RANGE: (u32, u32) = (10, 100);
/// Smallest and largest width of the dropdown window, in percent of the screen.
pub const DROPDOWN_WIDTH_RANGE: (u32, u32) = (20, 100);
/// The highest screen number the dropdown can be put on.
pub const MAX_DROPDOWN_SCREEN: u8 = 8;

/// The dropdown window (`patina --toggle`): its size, where it opens and how it behaves. Where
/// it opens and "always on top" only work where the window system lets an app decide (X11).
#[derive(Clone, Debug, PartialEq)]
pub struct Dropdown {
    /// Percent of the screen height (`DROPDOWN_HEIGHT_RANGE`).
    pub height: u32,
    /// Percent of the screen width (`DROPDOWN_WIDTH_RANGE`).
    pub width: u32,
    pub screen: DropdownScreen,
    pub always_on_top: bool,
    /// Hide it when another app gets the keyboard focus.
    pub hide_on_unfocus: bool,
}

impl Default for Dropdown {
    fn default() -> Self {
        Self {
            height: 40,
            width: 100,
            screen: DropdownScreen::Follow,
            always_on_top: true,
            hide_on_unfocus: false,
        }
    }
}

impl Dropdown {
    fn clamped(mut self) -> Self {
        self.height = self
            .height
            .clamp(DROPDOWN_HEIGHT_RANGE.0, DROPDOWN_HEIGHT_RANGE.1);
        self.width = self
            .width
            .clamp(DROPDOWN_WIDTH_RANGE.0, DROPDOWN_WIDTH_RANGE.1);
        if let DropdownScreen::Number(number) = self.screen {
            self.screen = DropdownScreen::Number(number.clamp(1, MAX_DROPDOWN_SCREEN));
        }
        self
    }
}

/// The screen the dropdown window opens on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DropdownScreen {
    /// The screen of the last Patina window (the primary one without any).
    #[default]
    Follow,
    Primary,
    /// The screen with this number (1 = the first one the window system lists).
    Number(u8),
}

impl DropdownScreen {
    pub fn id(self) -> String {
        match self {
            DropdownScreen::Follow => "follow".to_owned(),
            DropdownScreen::Primary => "primary".to_owned(),
            DropdownScreen::Number(number) => number.to_string(),
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id.to_ascii_lowercase().as_str() {
            "follow" => Some(DropdownScreen::Follow),
            "primary" => Some(DropdownScreen::Primary),
            number => number
                .parse::<u8>()
                .ok()
                .filter(|number| (1..=MAX_DROPDOWN_SCREEN).contains(number))
                .map(DropdownScreen::Number),
        }
    }
}

/// The most entries of the meter's interface pattern lists.
pub const MAX_METER_PATTERNS: usize = 16;
/// The longest interface pattern, device, sensor or card name of the meter.
pub const MAX_METER_NAME: usize = 64;

/// The performance meter in the header bar (see `meter/`). Off by default.
#[derive(Clone, Debug, PartialEq)]
pub struct MeterSettings {
    pub enabled: bool,
    /// Milliseconds between samples (`meter::INTERVAL_MS`).
    pub interval_ms: u32,
    /// The shown items in their order (`meter::Item` ids; empty: the defaults).
    pub items: Vec<String>,
    /// The zone of the clock (also used for the start times of command blocks).
    pub clock: crate::clock::ClockZone,
    /// Patterns (`*`, `?`) of the interfaces that count as VPN.
    pub vpn_interfaces: Vec<String>,
    /// Also count tun/tap and WireGuard interfaces as VPN, whatever their name.
    pub vpn_by_type: bool,
    /// Display names of VPN tunnels (this computer only, never exported).
    pub vpn_names: Vec<VpnName>,
    /// Patterns of the interfaces the network value adds up (empty: the physical ones).
    pub net_interfaces: Vec<String>,
    /// The disk of the disk rate (`nvme0n1`; empty: all physical disks).
    pub disk_device: String,
    /// The mount point whose fill is shown (absolute).
    pub mount: String,
    /// The temperature sensor as `<hwmon name>/<label>` (empty: the CPU package).
    pub temp_sensor: String,
    /// The graphics card (`card0`; empty: found automatically).
    pub gpu_card: String,
    /// Thresholds set by the user: item id, warn, critical (only those differing from the defaults).
    pub thresholds: Vec<(String, f32, f32)>,
    /// Plugins (by name) whose header bar entries the user hid (plugin API 4).
    pub hidden_plugins: Vec<String>,
}

/// The VPN interfaces the meter looks for unless the user set others: Cisco AnyConnect
/// (`cscotun*`), OpenVPN and other tunnels (`tun*`), NetworkManager VPNs such as openconnect
/// (`vpn0`, a tun device) and WireGuard (`wg*`).
pub const DEFAULT_VPN_INTERFACES: [&str; 4] = ["cscotun*", "tun*", "vpn*", "wg*"];

/// The default list up to 0.8.0. A config that has exactly this list was written with the old
/// default, so it is read as the new one; any other list is the user's own and stays.
const OLD_DEFAULT_VPN_INTERFACES: [&str; 3] = ["cscotun*", "tun*", "wg*"];

/// `list` as the meter uses it: the list of 0.8.0's default becomes today's default.
fn current_vpn_default(list: Vec<String>) -> Vec<String> {
    if list
        .iter()
        .map(String::as_str)
        .eq(OLD_DEFAULT_VPN_INTERFACES)
    {
        DEFAULT_VPN_INTERFACES.map(String::from).to_vec()
    } else {
        list
    }
}

impl Default for MeterSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_ms: crate::meter::INTERVAL_MS.0,
            items: crate::meter::DEFAULT_ITEMS.map(String::from).to_vec(),
            clock: crate::clock::ClockZone::Utc,
            vpn_interfaces: DEFAULT_VPN_INTERFACES.map(String::from).to_vec(),
            vpn_by_type: true,
            vpn_names: Vec::new(),
            net_interfaces: Vec::new(),
            disk_device: String::new(),
            mount: "/".to_owned(),
            temp_sensor: String::new(),
            gpu_card: String::new(),
            thresholds: Vec::new(),
            hidden_plugins: Vec::new(),
        }
    }
}

/// Plugins whose header bar entries can be hidden (as many as can be installed).
pub const MAX_HIDDEN_PLUGINS: usize = crate::plugin::MAX_INSTALLED;

impl MeterSettings {
    fn clamped(mut self) -> Self {
        let (_, min, max) = crate::meter::INTERVAL_MS;
        self.interval_ms = self.interval_ms.clamp(min, max);
        self.items.truncate(crate::meter::MAX_ITEMS);
        self.vpn_interfaces.truncate(MAX_METER_PATTERNS);
        self.net_interfaces.truncate(MAX_METER_PATTERNS);
        self.vpn_names.retain(VpnName::usable);
        self.vpn_names.truncate(MAX_VPN_NAMES);
        self.thresholds.truncate(crate::meter::Item::ALL.len());
        self.hidden_plugins.truncate(MAX_HIDDEN_PLUGINS);
        self
    }
}

/// The most VPN display names, and the most characters of one.
pub const MAX_VPN_NAMES: usize = 16;
pub const MAX_VPN_NAME_CHARS: usize = 16;

/// A display name of VPN tunnels: the meter shows interfaces matching `pattern` as `name`
/// (`meter.vpn_names = ["wg0=Firma"]`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct VpnName {
    /// An interface name, or a pattern with `*` and `?`.
    pub pattern: String,
    pub name: String,
}

impl VpnName {
    /// `pattern=name` (split at the first `=`, both parts trimmed); `None` if a part cannot be
    /// used.
    pub fn parse(entry: &str) -> Option<Self> {
        let (pattern, name) = entry.split_once('=')?;
        let entry = Self {
            pattern: pattern.trim().to_owned(),
            name: name.trim().to_owned(),
        };
        entry.usable().then_some(entry)
    }

    /// Both parts are usable as they are.
    fn usable(&self) -> bool {
        vpn_pattern_ok(&self.pattern) && vpn_name_ok(&self.name) && self.name.trim() == self.name
    }
}

/// An interface name or pattern for a display name: interface characters, `*` and `?`.
pub(crate) fn vpn_pattern_ok(pattern: &str) -> bool {
    !pattern.is_empty()
        && pattern.len() <= MAX_METER_NAME
        && pattern
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'*' | b'?'))
}

/// `notifications.agent_quiet_secs` within its limits: 0 (silence never counts) stays 0.
pub(crate) fn clamp_agent_quiet_secs(secs: u32) -> u32 {
    if secs == 0 {
        0
    } else {
        secs.clamp(MIN_AGENT_QUIET_SECS, MAX_AGENT_QUIET_SECS)
    }
}

/// A display name the meter can show: 1 to [`MAX_VPN_NAME_CHARS`] characters after trimming,
/// none that is a control character or hides or reorders text.
pub(crate) fn vpn_name_ok(name: &str) -> bool {
    let name = name.trim();
    (1..=MAX_VPN_NAME_CHARS).contains(&name.chars().count())
        && !name.chars().any(crate::cleantext::is_hidden)
}

/// A name the meter may use as an interface pattern, device, sensor or card: short, no
/// control characters, no path separators except inside a sensor name.
pub(crate) fn meter_name_ok(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_METER_NAME && !text.chars().any(char::is_control)
}

/// Notices for long commands that finish out of sight (see `notify.rs` and `done_notice.rs`).
#[derive(Clone, Debug, PartialEq)]
pub struct Notifications {
    /// A notice in Patina and a tab mark when a long command finishes where it cannot be seen.
    pub enabled: bool,
    /// Also a desktop notification (`notify-send`); only acts while `enabled` is on. Off by default.
    pub desktop: bool,
    /// A command counts as long when it ran at least this many seconds
    /// (`MIN_FINISHED_AFTER_SECS..=MAX_FINISHED_AFTER_SECS`).
    pub finished_after_secs: u32,
    /// Watch coding-agent CLIs in panes (`claude`, `codex`, ...): a mark and a notice when one
    /// waits for input, and the offer to resume it after a restart (see `modules/agents`). On by
    /// default; independent of `enabled`.
    pub agents: bool,
    /// Silence alone makes an agent count as waiting after this many seconds (a question on its
    /// screen is the main signal); 0: never, otherwise
    /// `MIN_AGENT_QUIET_SECS..=MAX_AGENT_QUIET_SECS`.
    pub agent_quiet_secs: u32,
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            enabled: true,
            desktop: false,
            finished_after_secs: DEFAULT_FINISHED_AFTER_SECS,
            agents: true,
            agent_quiet_secs: DEFAULT_AGENT_QUIET_SECS,
        }
    }
}

/// How shells started by Patina are set up.
#[derive(Clone, Debug, PartialEq)]
pub struct ShellSettings {
    /// Start a plain local bash, zsh or fish with the shell integration (prompts and
    /// commands are marked; see `shellint.rs`).
    pub integration: bool,
}

impl Default for ShellSettings {
    fn default() -> Self {
        Self { integration: true }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct General {
    pub language: LanguageSetting,
    pub check_updates: bool,
    pub restore_session: bool,
    /// Kept shells: a background service keeps the shells running when Patina closes (see
    /// `persist_app.rs`); off by default.
    pub persistent_sessions: bool,
    /// A second start opens a window in the running Patina (see `instance.rs`); off: every
    /// start is a Patina of its own.
    pub single_instance: bool,
    /// What the first window opens at start (see `layouts::start`).
    pub on_start: OnStart,
    /// Subtle fades and slides (overlays, tabs); also off when the system turns animations off.
    pub animations: bool,
    /// Show "What's new" once after an update (never on the first start).
    pub whats_new: bool,
    /// How much `patina.log` records (the environment variable `PATINA_LOG` overrides it).
    pub log_level: LogLevelSetting,
    /// Size and place of the settings dialog, as it was left.
    pub settings_dialog: DialogPlace,
}

/// Size and place of the settings dialog inside its window (it can be resized and moved).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DialogPlace {
    /// In logical pixels; 0: the preferred size. Never larger than the window.
    pub width: u32,
    pub height: u32,
    /// Where the free room of the window is: 0 left (top), 50 centred, 100 right (bottom).
    pub x: u32,
    pub y: u32,
}

impl Default for DialogPlace {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            x: 50,
            y: 50,
        }
    }
}

/// Limits of the settings dialog's stored size (logical pixels; 0 for the preferred one).
pub const DIALOG_SIZE_RANGE: (u32, u32) = (0, 16_384);
/// Limits of its stored place (percent of the free room).
pub const DIALOG_PLACE_RANGE: (u32, u32) = (0, 100);

#[derive(Clone, Debug, PartialEq)]
pub struct Appearance {
    pub scheme: SchemeSetting,
    /// `None`: the bundled monospace font.
    pub font_family: Option<String>,
    /// Also the zoom level; clamped to `MIN_FONT_SIZE..=MAX_FONT_SIZE`.
    pub font_size: f32,
    /// Draw letter combinations (`=>`, `==`) as one symbol where the font has them.
    pub ligatures: bool,
    /// Size of the interface (bars, buttons, dialogs) in percent; the terminal text
    /// has its own size. Clamped to `UI_SCALE_MIN..=UI_SCALE_MAX`.
    pub ui_scale: u32,
    /// Opacity of the terminal area in percent; below `MAX_OPACITY` the desktop shows through
    /// (bars and menus stay opaque, see `theme::surface`). Clamped to
    /// `MIN_OPACITY..=MAX_OPACITY`.
    pub background_opacity: u32,
    /// The accent colour: empty (the scheme's own), a preset name or `#rrggbb` (see `accent.rs`).
    pub accent: String,
    /// Ask the desktop to blur what is behind a see-through window (only KDE Plasma on
    /// Wayland offers it).
    pub blur: bool,
    /// Draw without the graphics card (tiny-skia instead of wgpu); applies after a restart
    /// (see `render_mode`).
    pub software_rendering: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Terminal {
    pub cursor_shape: CursorShapeSetting,
    pub cursor_blink: bool,
    /// Clamped to `0..=MAX_SCROLLBACK_LINES`.
    pub scrollback_lines: u32,
    /// Also copy to the clipboard when selecting (the primary selection is always set).
    pub copy_on_select: bool,
    /// The keys held for clicking a link (see `links.rs`), or off.
    pub link_modifier: LinkModifier,
    /// Minutes Patina keeps its copies in the clipboard history (0: no history, see
    /// `modules/clipboard/history.rs`). Clamped to `0..=MAX_CLIPBOARD_HISTORY_MINUTES`.
    pub clipboard_history_minutes: u32,
    /// The prompt's `user@host` in bold colour in the terminal and in the pane's header row
    /// (see `userhost.rs`).
    pub highlight_user_host: bool,
    /// Programs may show images (kitty graphics, Sixel) in local panes (see `graphics/`).
    pub images: bool,
    /// ... and in panes of a host or with ssh/tsh in the foreground (only with `images`).
    pub images_ssh: bool,
    /// Programs may ask for the kitty keyboard protocol (see `kitty_keys.rs`); off: every
    /// program gets the classic keys.
    pub kitty_keyboard: bool,
    /// Log highlighting (see `loghl/`) in panes whose profile has no value of its own.
    pub log_highlight: bool,
    /// IOC marks: the indicators of compromise in the visible output get a dotted underline
    /// (see `ioc_marks.rs`).
    pub mark_iocs: bool,
    /// The IOC list files of log highlighting (absolute or `~/`), at most
    /// `loghl::ioc::MAX_FILES`.
    pub ioc_files: Vec<String>,
    /// Branch, changes and last commit of a local pane's folder in its header row (read-only git
    /// commands, see `git_info.rs`).
    pub git_info: bool,
    /// The file browser shows the folder of the focused pane when it changes (OSC 7 or the
    /// kernel's view of a local shell, see `modules/files/follow.rs`).
    pub files_follow: bool,
    /// The CSV copy of the table view puts a `'` before cells a spreadsheet would run as a
    /// formula (`table::formula_guard`).
    pub csv_formula_guard: bool,
    /// A timestamp under the pointer shows in UTC and local time (see `timestamp.rs`).
    pub time_hover: bool,
}

/// Host sources for the quick picker and how opened groups are laid out.
#[derive(Clone, Debug, PartialEq)]
pub struct Hosts {
    /// Host entries from `~/.ssh/config`.
    pub ssh_config: bool,
    /// The user's own host lists (groups of the inventory).
    pub lists: bool,
    /// Hosts opened before.
    pub history: bool,
    /// `tsh ls`, when `tsh` is installed and logged in.
    pub teleport: bool,
    /// Hosts per tab when a group is opened; clamped to `MIN_HOSTS_PER_TAB..=MAX_HOSTS_PER_TAB`.
    pub per_tab: u32,
    pub layout: GroupLayout,
    /// A pane started for a host stays open when its ssh/tsh ends, showing the
    /// exit code with Reconnect and Close; off: it closes like a shell.
    pub keep_ended_connections: bool,
    // Shared ssh connections
    /// Panes to the same host share one ssh connection (OpenSSH `ControlMaster`, see
    /// `sshmux.rs`), unless the ssh configuration sets that up itself.
    pub share_connections: bool,
    /// How long an unused shared connection stays open (`ControlPersist`); clamped to
    /// `MIN_SHARE_KEEP_SECONDS..=MAX_SHARE_KEEP_SECONDS`.
    pub share_keep_seconds: u32,
    /// Comma-separated host patterns that never share (as for live hosts, see
    /// `guard::is_live`). Empty: every host shares.
    pub share_except: String,
    /// The host cockpit checks the first hosts it shows by itself when it reads them (see
    /// `cockpit_app.rs`); off: only when the user asks.
    pub auto_check: bool,
}

/// Typing into several panes at once, and the guard for live hosts.
#[derive(Clone, Debug, PartialEq)]
pub struct Broadcast {
    /// Broadcast starts switched on for a freshly opened group.
    pub groups_default: bool,
    /// Comma-separated host patterns that mark a live host (see `guard::is_live`).
    /// Empty: no host is live.
    pub live_pattern: String,
    /// Command prefixes that need a confirmation on live hosts (see `guard::dangerous`).
    /// Empty: no confirmation.
    pub confirm_commands: Vec<String>,
    /// The commands of the broadcast input line are also kept in a file (see
    /// `broadcast_history`), so the history survives a restart. Off: memory only.
    pub history_file: bool,
    /// After a command of the broadcast input line to two panes or more, their outputs are
    /// collected (in memory) and compared (see `compare.rs`).
    pub compare_outputs: bool,
}

/// How the panes of an opened group are arranged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GroupLayout {
    /// An even grid; more than `per_tab` hosts are spread over several tabs.
    #[default]
    Distributed,
    /// All hosts in one tab.
    SingleTab,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LanguageSetting {
    #[default]
    Auto,
    English,
    German,
}

/// What the first window opens at start: the last session, the start layout, or both
/// (the start layout, then the other tabs of the last session). See `layouts::start`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OnStart {
    #[default]
    Session,
    Layout,
    Both,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LogLevelSetting {
    Error,
    Warn,
    #[default]
    Info,
    Debug,
    Trace,
}

/// The colour scheme setting: one of the schemes, or "follow the system" (which picks Patina Dark or
/// Light). `Named` holds any other scheme of the registry (the new built-ins and custom ones); the two
/// Patina schemes are always `PatinaDark` and `PatinaLight`, never `Named`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SchemeSetting {
    #[default]
    PatinaDark,
    PatinaLight,
    System,
    Named(Scheme),
}

impl SchemeSetting {
    /// The identifier used in the config file: `system` or the id of the scheme.
    pub fn id(self) -> &'static str {
        match self {
            SchemeSetting::PatinaDark => Scheme::PatinaDark.id(),
            SchemeSetting::PatinaLight => Scheme::PatinaLight.id(),
            SchemeSetting::System => "system",
            SchemeSetting::Named(scheme) => scheme.id(),
        }
    }

    /// `system`, or the id of a built-in or loaded custom scheme (any case).
    pub fn from_id(id: &str) -> Option<Self> {
        let id = id.trim();
        if id.eq_ignore_ascii_case("system") {
            return Some(SchemeSetting::System);
        }
        schemes::find(id).map(Self::from_scheme)
    }

    pub fn from_scheme(scheme: Scheme) -> Self {
        if scheme == Scheme::PatinaDark {
            SchemeSetting::PatinaDark
        } else if scheme == Scheme::PatinaLight {
            SchemeSetting::PatinaLight
        } else {
            SchemeSetting::Named(scheme)
        }
    }

    /// The scheme itself; `None` for "follow the system".
    pub fn scheme(self) -> Option<Scheme> {
        match self {
            SchemeSetting::PatinaDark => Some(Scheme::PatinaDark),
            SchemeSetting::PatinaLight => Some(Scheme::PatinaLight),
            SchemeSetting::System => None,
            SchemeSetting::Named(scheme) => Some(scheme),
        }
    }

    /// The same setting after the registry changed: a custom scheme is replaced by its current version.
    /// One that is gone is replaced by its stand-in (see `schemes::placeholder`), so the configured id
    /// survives and is written back unchanged. The flag is `true` when the scheme has just gone missing
    /// (not when it already was a stand-in).
    pub fn refreshed_keeping_id(self) -> (Self, bool) {
        match self {
            SchemeSetting::Named(scheme) => match schemes::current_version(scheme) {
                Some(now) => (Self::from_scheme(now), false),
                None => match schemes::placeholder(scheme.id()) {
                    Some(stand_in) => (
                        SchemeSetting::Named(stand_in),
                        !schemes::is_placeholder(scheme),
                    ),
                    None => (SchemeSetting::PatinaDark, true),
                },
            },
            other => (other, false),
        }
    }

    /// Reads a scheme id of the config file: a scheme that exists, or the stand-in of a custom scheme
    /// that does not exist (now). `None`: not a scheme id at all (a typo, or the stand-ins are used up).
    fn from_config_id(id: &str) -> Option<Self> {
        Self::from_id(id).or_else(|| schemes::placeholder(id).map(SchemeSetting::Named))
    }

    /// The built-in settings plus "system" (for tests).
    #[cfg(test)]
    pub fn built_in() -> Vec<SchemeSetting> {
        std::iter::once(SchemeSetting::System)
            .chain(schemes::BUILT_IN.iter().copied().map(Self::from_scheme))
            .collect()
    }
}

/// What opens a link in the terminal with a click: Ctrl+click (the default), Ctrl+Shift+click,
/// or nothing (links are then plain text; the context menu still offers them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinkModifier {
    #[default]
    Ctrl,
    CtrlShift,
    Off,
}

impl LinkModifier {
    /// Are the link keys held, given the state of Ctrl and Shift?
    pub fn held(self, ctrl: bool, shift: bool) -> bool {
        match self {
            LinkModifier::Ctrl => ctrl,
            LinkModifier::CtrlShift => ctrl && shift,
            LinkModifier::Off => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShapeSetting {
    #[default]
    Block,
    Beam,
    Underline,
}

impl Default for General {
    fn default() -> Self {
        Self {
            language: LanguageSetting::Auto,
            check_updates: true,
            restore_session: true,
            persistent_sessions: false,
            single_instance: true,
            on_start: OnStart::Session,
            animations: true,
            whats_new: true,
            log_level: LogLevelSetting::Info,
            settings_dialog: DialogPlace::default(),
        }
    }
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            scheme: SchemeSetting::PatinaDark,
            font_family: None,
            font_size: DEFAULT_FONT_SIZE,
            ligatures: false,
            ui_scale: UI_SCALE_DEFAULT,
            background_opacity: MAX_OPACITY,
            accent: String::new(),
            blur: false,
            software_rendering: false,
        }
    }
}

impl Default for Terminal {
    fn default() -> Self {
        Self {
            cursor_shape: CursorShapeSetting::Block,
            cursor_blink: false,
            scrollback_lines: DEFAULT_SCROLLBACK_LINES,
            copy_on_select: false,
            link_modifier: LinkModifier::Ctrl,
            clipboard_history_minutes: 15,
            highlight_user_host: true,
            log_highlight: false,
            mark_iocs: false,
            ioc_files: Vec::new(),
            images: true,
            images_ssh: false,
            kitty_keyboard: true,
            git_info: true,
            files_follow: true,
            csv_formula_guard: true,
            time_hover: true,
        }
    }
}

impl Default for Hosts {
    fn default() -> Self {
        Self {
            ssh_config: true,
            lists: true,
            history: true,
            teleport: true,
            per_tab: DEFAULT_HOSTS_PER_TAB,
            layout: GroupLayout::Distributed,
            keep_ended_connections: true,
            // Shared ssh connections
            share_connections: true,
            share_keep_seconds: DEFAULT_SHARE_KEEP_SECONDS,
            share_except: String::new(),
            auto_check: false,
        }
    }
}

impl Default for Broadcast {
    fn default() -> Self {
        Self {
            groups_default: true,
            live_pattern: DEFAULT_LIVE_PATTERN.to_owned(),
            confirm_commands: default_confirm_commands(),
            history_file: false,
            compare_outputs: true,
        }
    }
}

/// The built-in list of commands that need a confirmation on live hosts (also
/// what "reset" restores). Rules are command prefixes compared word by word;
/// see `guard::dangerous`. Option order and bundling do not matter there, so
/// "rm -rf" also covers "rm -fr" and "rm -r -f".
pub fn default_confirm_commands() -> Vec<String> {
    [
        "rm -rf",
        "reboot",
        "shutdown",
        "poweroff",
        "halt",
        "init 0",
        "init 6",
        "systemctl stop",
        "systemctl restart",
        "systemctl disable",
        "systemctl reboot",
        "systemctl poweroff",
        "systemctl halt",
        "dnf remove",
        "dnf erase",
        "yum remove",
        "yum erase",
        "apt remove",
        "apt purge",
        "apt-get remove",
        "apt-get purge",
        "zypper remove",
        "mkfs",
        "wipefs",
        "dd",
        "kill -9 1",
        "kill -9 -1",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

impl Settings {
    /// Brings numeric values into their valid range (for values that come from the UI).
    pub fn clamped(mut self) -> Self {
        self.appearance.font_size = clamp_font_size(self.appearance.font_size);
        self.appearance.ui_scale = crate::theme::dim::clamp_ui_scale(self.appearance.ui_scale);
        self.appearance.background_opacity = clamp_opacity(self.appearance.background_opacity);
        self.terminal.scrollback_lines = self.terminal.scrollback_lines.min(MAX_SCROLLBACK_LINES);
        self.hosts.per_tab = self
            .hosts
            .per_tab
            .clamp(MIN_HOSTS_PER_TAB, MAX_HOSTS_PER_TAB);
        self.notifications.finished_after_secs = self
            .notifications
            .finished_after_secs
            .clamp(MIN_FINISHED_AFTER_SECS, MAX_FINISHED_AFTER_SECS);
        self.notifications.agent_quiet_secs =
            clamp_agent_quiet_secs(self.notifications.agent_quiet_secs);
        self.recording.keep_days = self.recording.keep_days.min(MAX_RECORDING_KEEP_DAYS);
        self.extras.dim_strength = self
            .extras
            .dim_strength
            .clamp(crate::extras::DIM_MIN, crate::extras::DIM_MAX);
        self.dropdown = self.dropdown.clamped();
        self.editor.history_max = self
            .editor
            .history_max
            .clamp(EDITOR_HISTORY_RANGE.0, EDITOR_HISTORY_RANGE.1);
        self.meter = self.meter.clamped();
        self.sharing = self.sharing.clone().clamped();
        self.secrets = self.secrets.clone().clamped();
        self.broadcast
            .confirm_commands
            .truncate(MAX_CONFIRM_COMMANDS);
        self.profiles.limited();
        self.snippets.limited();
        self.layouts.limited();
        self.rules.limited();
        self.tunnels.list.truncate(crate::tunnels::MAX_TUNNELS);
        self.workspaces
            .list
            .truncate(crate::workspaces::MAX_WORKSPACES);
        self.menu.hidden.truncate(MAX_MENU_HIDDEN);
        self
    }
}

/// Limits a background opacity (percent) to the allowed range.
pub fn clamp_opacity(percent: u32) -> u32 {
    percent.clamp(MIN_OPACITY, MAX_OPACITY)
}

/// Limits a font size to the allowed range (NaN and infinity give the default).
pub fn clamp_font_size(size: f32) -> f32 {
    if size.is_finite() {
        size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)
    } else {
        DEFAULT_FONT_SIZE
    }
}

/// Stable file identifiers of the enum settings.
macro_rules! id_enum {
    ($ty:ident { $($variant:ident => $id:literal),+ $(,)? }) => {
        impl $ty {
            #[cfg(test)]
            pub const ALL: &'static [$ty] = &[$($ty::$variant),+];

            /// The identifier used in the config file.
            pub fn id(self) -> &'static str {
                match self { $($ty::$variant => $id),+ }
            }

            pub fn from_id(id: &str) -> Option<Self> {
                match id.to_ascii_lowercase().as_str() {
                    $($id => Some($ty::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

id_enum!(LanguageSetting { Auto => "auto", English => "en", German => "de" });
id_enum!(LogLevelSetting { Error => "error", Warn => "warn", Info => "info", Debug => "debug", Trace => "trace" });
id_enum!(CursorShapeSetting { Block => "block", Beam => "beam", Underline => "underline" });
id_enum!(LinkModifier { Ctrl => "ctrl", CtrlShift => "ctrl_shift", Off => "off" });
id_enum!(GroupLayout { Distributed => "distributed", SingleTab => "single_tab" });
id_enum!(OnStart { Session => "session", Layout => "layout", Both => "both" });

// ---------------------------------------------------------------------------
// Result of reading
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadReport {
    pub settings: Settings,
    /// User-facing hints about problems in the file (already translated).
    pub notices: Vec<String>,
}

/// Outcome of re-reading the file while the program runs.
#[derive(Clone, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "a short-lived return value, never stored or collected"
)]
pub enum Reload {
    /// The file does not exist (any more): keep the current settings.
    Missing,
    /// The file cannot be used at all: keep the current settings and show the notice.
    Unusable(String),
    Loaded(LoadReport),
}

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

/// `$XDG_CONFIG_HOME/patina/config.toml`, default `~/.config/patina/config.toml`.
pub fn config_path() -> Option<PathBuf> {
    path_from(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
}

fn path_from(
    xdg_config_home: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    // Per the XDG spec, a relative XDG_CONFIG_HOME is invalid and ignored; a relative HOME is no home.
    Some(
        crate::envpath::config_home_from(xdg_config_home, home)?
            .join("patina")
            .join("config.toml"),
    )
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// Parses file content; invalid values fall back to the defaults. (Also the entry point
/// of the fuzz target, see `fuzz/`.)
#[cfg(any(test, fuzzing))]
pub fn parse(text: &str) -> LoadReport {
    parse_onto(text, &Settings::default()).report
}

/// Reads a config file. Never fails: problems become notices.
pub fn load_from(path: &Path) -> LoadReport {
    match reload_from(path, &Settings::default()) {
        Reload::Missing => LoadReport::default(),
        Reload::Unusable(notice) => LoadReport {
            settings: Settings::default(),
            notices: vec![notice],
        },
        Reload::Loaded(report) => report,
    }
}

/// Re-reads the settings: the config file (profiles, shortcuts and what is not a plain value)
/// and `settings.toml` beside it (the plain values, see `settings_app`). Values that are present
/// but invalid keep their value from `current`, so a typo while editing does not reset a
/// setting.
pub fn reload_from(path: &Path, current: &Settings) -> Reload {
    use crate::settings_app::file;
    let own = file::read(&file::path_beside(path));
    let config = reload_config(path, current);
    match (config, own) {
        (Reload::Missing, None) => Reload::Missing,
        (Reload::Unusable(notice), _) => Reload::Unusable(notice),
        (Reload::Missing, Some(own)) => Reload::Loaded(file::overlay(
            LoadReport {
                settings: Settings::default(),
                notices: Vec::new(),
            },
            current,
            own,
        )),
        // No settings.toml (any more): the running plain values stay until the next save.
        (Reload::Loaded(report), None) => Reload::Loaded(file::keep_current(report, current)),
        (Reload::Loaded(report), Some(own)) => Reload::Loaded(file::overlay(report, current, own)),
    }
}

/// The config file alone (see [`reload_from`]).
fn reload_config(path: &Path, current: &Settings) -> Reload {
    let bytes = match read_capped(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Reload::Missing,
        Err(err) => {
            return Reload::Unusable(
                tr("The config file could not be read: {error}")
                    .replace("{error}", &err.to_string()),
            )
        }
        Ok(bytes) => bytes,
    };
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Reload::Unusable(tr("The config file is too large and was ignored.").to_owned());
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return Reload::Unusable(
            tr("The config file is not valid UTF-8 text and was ignored.").to_owned(),
        );
    };
    // The plain values live in settings.toml (`settings_app::file`), not here.
    let text = crate::settings_app::file::without_plain(&text);
    let parsed = parse_onto(&text, current);
    if parsed.syntax_errors > 0 && parsed.recognized == 0 {
        return Reload::Unusable(
            tr("The config file could not be understood; the settings stay as they are.")
                .to_owned(),
        );
    }
    Reload::Loaded(parsed.report)
}

/// Identifies a state of the file (modification time and size) to detect outside changes.
pub type Stamp = (SystemTime, u64);

pub fn stamp_of(path: &Path) -> Option<Stamp> {
    // The config file's state includes `settings.toml` beside it (see `settings_app::file`).
    if path.file_name().is_some_and(|name| name == "config.toml") {
        let own = single_stamp(&crate::settings_app::file::path_beside(path));
        return match (single_stamp(path), own) {
            (Some(a), Some(b)) => Some((a.0.max(b.0), a.1.wrapping_mul(1_000_003) ^ b.1)),
            (a, b) => a.or(b),
        };
    }
    single_stamp(path)
}

fn single_stamp(path: &Path) -> Option<Stamp> {
    let meta = fs::metadata(path).ok()?;
    // A folder (the colour scheme files) is stamped by what is in it.
    if meta.is_dir() {
        return crate::themefile::dir_stamp(path);
    }
    Some((meta.modified().ok()?, meta.len()))
}

/// Emits a unit value when one of the files at `paths` has changed (or appeared or
/// vanished), checked every two seconds in the subscription's own thread; the app then
/// compares the stamps itself. One timer serves all files (the config file and the
/// snippets). Staying silent while nothing changes matters: every message makes the
/// window rebuild and redraw. The first check always reports once.
pub fn poll(paths: Vec<PathBuf>) -> Subscription<()> {
    Subscription::run_with(paths, ticks)
}

#[allow(
    clippy::ptr_arg,
    reason = "`Subscription::run_with` hands over its data as `&Vec<PathBuf>`"
)]
fn ticks(paths: &Vec<PathBuf>) -> impl Stream<Item = ()> {
    let (tx, rx) = mpsc::unbounded();
    let paths = paths.clone();
    // One idle thread; it ends once the subscription (the receiver) is gone.
    std::thread::spawn(move || {
        let mut seen = None;
        loop {
            std::thread::sleep(POLL_INTERVAL);
            let now: Vec<Option<Stamp>> = paths.iter().map(|path| stamp_of(path)).collect();
            if changed(&mut seen, now) && tx.unbounded_send(()).is_err() || tx.is_closed() {
                break;
            }
        }
    });
    rx
}

/// Remembers `now` in `seen` and tells whether it differs from what was seen
/// before (the first time always counts as a change).
fn changed(seen: &mut Option<Vec<Option<Stamp>>>, now: Vec<Option<Stamp>>) -> bool {
    let different = seen.as_ref() != Some(&now);
    *seen = Some(now);
    different
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    Str(String),
    Bool(bool),
    Int(i64),
    Float(f32),
    /// An array of strings (the only kind of array the subset knows).
    Array(Vec<String>),
}

pub(crate) enum Line<'a> {
    Blank,
    Table(String),
    /// `[[name]]`: starts a new entry of an array of tables.
    TableArray(String),
    Pair(String, Value),
    /// `key = [`: the text after the bracket; the array may go on in the next lines.
    ArrayStart(String, &'a str),
}

/// Whether a line that could not be parsed was meant as a table header (`[...`): the keys after it belong to
/// that table, which is unknown, so a reader skips them instead of applying them to the table before.
pub(crate) fn is_header_line(line: &str) -> bool {
    line.trim_start().starts_with('[')
}

/// Parses one line; `None` if it is not valid in the supported subset.
pub(crate) fn parse_line(line: &str) -> Option<Line<'_>> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return Some(Line::Blank);
    }
    if let Some(rest) = line.strip_prefix("[[") {
        let (name, rest) = rest.split_once("]]")?;
        let name = name.trim();
        if !is_bare_key(name) || !only_comment(rest) {
            return None;
        }
        return Some(Line::TableArray(name.to_owned()));
    }
    if let Some(rest) = line.strip_prefix('[') {
        let (name, rest) = rest.split_once(']')?;
        let name = name.trim();
        if !is_bare_key(name) || !only_comment(rest) {
            return None;
        }
        return Some(Line::Table(name.to_owned()));
    }
    let (key, rest) = if line.starts_with(['"', '\'']) {
        parse_string(line)?
    } else {
        let end = line.find(|c: char| !is_bare_char(c)).unwrap_or(line.len());
        (line[..end].to_owned(), &line[end..])
    };
    if key.is_empty() {
        return None;
    }
    let rest = rest.trim_start().strip_prefix('=')?.trim_start();
    if let Some(items) = rest.strip_prefix('[') {
        return Some(Line::ArrayStart(key, items));
    }
    let (value, rest) = if rest.starts_with(['"', '\'']) {
        let (text, rest) = parse_string(rest)?;
        (Value::Str(text), rest)
    } else {
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '#')
            .unwrap_or(rest.len());
        (parse_scalar(&rest[..end])?, &rest[end..])
    };
    only_comment(rest).then_some(Line::Pair(key, value))
}

/// Reads an array of strings that starts after the `[` in `first` and may go on
/// in the `following` lines. Whitespace, line breaks, `#` comments and a
/// trailing comma are allowed between the items.
///
/// `Ok((items, used))`: `used` of the following lines belong to the array.
/// `Err(skip)`: not a valid array; the first `skip` following lines were part of
/// it and are skipped, the line after them is read normally again (so that a
/// missing `]` costs only the array, not the table header after it).
pub(crate) fn scan_array(first: &str, following: &[&str]) -> Result<(Vec<String>, usize), usize> {
    let mut items = Vec::new();
    // True right after `[` or a comma: an item or `]` may follow, but no comma.
    let mut want_item = true;
    for (offset, line) in std::iter::once(first)
        .chain(following.iter().copied())
        .enumerate()
    {
        // On the opening line, a failure resumes at the next line.
        let failed = offset.saturating_sub(1);
        let mut rest = line;
        loop {
            rest = rest.trim_start();
            if rest.is_empty() || rest.starts_with('#') {
                break;
            }
            if let Some(after) = rest.strip_prefix(']') {
                return if only_comment(after) {
                    Ok((items, offset))
                } else {
                    Err(offset)
                };
            }
            if let Some(after) = rest.strip_prefix(',') {
                if want_item {
                    return Err(failed);
                }
                want_item = true;
                rest = after;
                continue;
            }
            if !want_item || !rest.starts_with(['"', '\'']) {
                return Err(failed);
            }
            let Some((item, after)) = parse_string(rest) else {
                return Err(failed);
            };
            items.push(item);
            want_item = false;
            rest = after;
        }
    }
    Err(following.len())
}

fn only_comment(rest: &str) -> bool {
    let rest = rest.trim_start();
    rest.is_empty() || rest.starts_with('#')
}

fn is_bare_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

fn is_bare_key(key: &str) -> bool {
    !key.is_empty() && key.chars().all(is_bare_char)
}

fn parse_scalar(token: &str) -> Option<Value> {
    match token {
        "true" => return Some(Value::Bool(true)),
        "false" => return Some(Value::Bool(false)),
        "" => return None,
        _ => {}
    }
    if !token
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E'))
    {
        return None;
    }
    if token
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-'))
    {
        return token.parse().ok().map(Value::Int);
    }
    // Rejects `inf` and overflow; `NaN` cannot get here (letters are filtered above).
    token
        .parse::<f32>()
        .ok()
        .filter(|f| f.is_finite())
        .map(Value::Float)
}

/// Parses a `"basic"` or `'literal'` string at the start of `input`; returns the text and the rest.
fn parse_string(input: &str) -> Option<(String, &str)> {
    let mut chars = input.char_indices();
    let (_, quote) = chars.next()?;
    let mut out = String::new();
    while let Some((index, c)) = chars.next() {
        if c == quote {
            return Some((out, &input[index + c.len_utf8()..]));
        }
        // A tab is allowed in a string (TOML does); other control characters are not.
        if c.is_control() && c != '\t' {
            return None;
        }
        if c != '\\' || quote == '\'' {
            out.push(c);
            continue;
        }
        let (_, escape) = chars.next()?;
        match escape {
            'b' => out.push('\u{8}'),
            't' => out.push('\t'),
            'n' => out.push('\n'),
            'f' => out.push('\u{c}'),
            'r' => out.push('\r'),
            '"' => out.push('"'),
            '\\' => out.push('\\'),
            'u' => {
                let mut code = 0u32;
                for _ in 0..4 {
                    code = code * 16 + chars.next()?.1.to_digit(16)?;
                }
                out.push(char::from_u32(code)?);
            }
            _ => return None,
        }
    }
    None
}

struct Parsed {
    report: LoadReport,
    /// Lines that could not be understood at all.
    syntax_errors: usize,
    /// Known settings that were read from the file (valid or not).
    recognized: usize,
    /// Content a rewrite would silently drop: syntax errors, unknown sections and
    /// settings, duplicates, shortcuts over the limit, a newer schema version, ids of a later
    /// version (meter items and thresholds, redaction categories).
    /// (Invalid values of known settings do not count: the effective value is kept.)
    dropped: usize,
}

/// A name from a file for a notice: no control characters, at most 40 characters.
fn shown_name(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(40).collect()
}

/// Where invalid values take their fallback from: `base`.
fn parse_onto(text: &str, base: &Settings) -> Parsed {
    parse_from(text, base, Settings::default())
}

/// [`parse_onto`], with `out` as the settings that keys the text does not have keep.
fn parse_from(text: &str, base: &Settings, out: Settings) -> Parsed {
    let mut reader = Reader {
        out,
        base,
        notices: Vec::new(),
        seen: HashSet::new(),
        syntax_errors: 0,
        recognized: 0,
        dropped: 0,
        profile: None,
        profiles_seen: 0,
    };
    let mut section = String::new();
    // Unknown sections are reported once; their content is skipped.
    let mut skipping = false;
    each_line(text, |number, line, taken| {
        match line {
            None => {
                if is_header_line(taken[0]) {
                    // A header that is not understood (like `[hosts.extra]`): its keys are skipped, not
                    // applied to the section before it.
                    reader.finish_profile();
                    skipping = true;
                }
                reader.syntax_errors += 1;
                reader.dropped += 1;
                let number = number.to_string();
                reader.notice(
                    tr("Config file, line {line}: not understood and ignored.")
                        .replace("{line}", &number),
                );
            }
            // `ArrayStart` has been turned into a pair (or an error) above.
            Some(Line::Blank | Line::ArrayStart(..)) => {}
            Some(Line::TableArray(name)) => {
                reader.finish_profile();
                skipping = name != "profile";
                if skipping {
                    reader.dropped += 1;
                    reader
                        .notice(tr("Unknown section [[{name}]] ignored.").replace("{name}", &name));
                } else {
                    reader.profiles_seen += 1;
                    reader.profile = Some(RawProfile::default());
                    section = PROFILE_SECTION.to_owned();
                }
            }
            Some(Line::Table(name)) => {
                reader.finish_profile();
                skipping = !matches!(
                    name.as_str(),
                    "general"
                        | "appearance"
                        | "terminal"
                        | "keys"
                        | "hosts"
                        | "broadcast"
                        | "shell"
                        | "notifications"
                        | "recording"
                        | "presentation"
                        | "editor"
                        | "search"
                        | "dropdown"
                        | "meter"
                        | "extras"
                        | "plugins"
                        | "menu"
                        | "agent"
                        | "sharing"
                        | "secrets"
                        | "checks"
                        | "preview"
                );
                if skipping {
                    reader.dropped += 1;
                    reader.notice(tr("Unknown section [{name}] ignored.").replace("{name}", &name));
                }
                section = name;
            }
            Some(Line::Pair(key, value)) => {
                if skipping {
                    // The content of an unknown section is skipped.
                } else if section == PROFILE_SECTION {
                    reader.profile_pair(&key, value);
                } else {
                    reader.pair(&section, &key, value);
                }
            }
        }
    });
    reader.finish_profile();
    reader.check_default_profile();
    Parsed {
        report: LoadReport {
            settings: reader.out,
            notices: reader.notices,
        },
        syntax_errors: reader.syntax_errors,
        recognized: reader.recognized,
        dropped: reader.dropped,
    }
}

/// Goes through the logical lines of a config text (after a BOM): `visit` gets the number of the
/// first line (from 1), the parsed line and the lines it took. An array over several lines comes
/// as one `Pair` with the whole array; a line that is not understood (or a broken array) as `None`.
pub(crate) fn each_line<'a>(
    text: &'a str,
    mut visit: impl FnMut(usize, Option<Line<'a>>, &[&'a str]),
) {
    let lines: Vec<&str> = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .lines()
        .collect();
    let mut index = 0;
    while index < lines.len() {
        let start = index;
        let line = parse_line(lines[index]);
        index += 1;
        let line = match line {
            Some(Line::ArrayStart(key, first)) => match scan_array(first, &lines[index..]) {
                Ok((items, used)) => {
                    index += used;
                    Some(Line::Pair(key, Value::Array(items)))
                }
                Err(skip) => {
                    index += skip;
                    None
                }
            },
            other => other,
        };
        visit(start + 1, line, &lines[start..index]);
    }
}

/// Marks the lines of a `[[profile]]` entry (not a possible table name).
const PROFILE_SECTION: &str = "[[profile]]";

/// A `[[profile]]` entry as it was read, before it is checked.
#[derive(Default)]
struct RawProfile {
    name: Option<Value>,
    shell: Option<Value>,
    args: Option<Value>,
    cwd: Option<Value>,
    scheme: Option<Value>,
    env: Option<Value>,
    log_highlight: Option<Value>,
    /// Keys read so far (a second one is ignored).
    seen: HashSet<String>,
}

struct Reader<'a> {
    out: Settings,
    base: &'a Settings,
    notices: Vec<String>,
    seen: HashSet<String>,
    syntax_errors: usize,
    recognized: usize,
    dropped: usize,
    /// The `[[profile]]` entry being read.
    profile: Option<RawProfile>,
    /// How many `[[profile]]` entries the file has (for the notices about nameless ones).
    profiles_seen: usize,
}

impl Reader<'_> {
    fn notice(&mut self, text: String) {
        if self.notices.len() < MAX_NOTICES && !self.notices.contains(&text) {
            self.notices.push(text);
        }
    }

    fn invalid(&mut self, name: &str) {
        self.notice(
            tr("Setting '{name}' has an invalid value and was ignored.").replace("{name}", name),
        );
    }

    /// A choice setting whose value is not one of this version's: ignored with a notice. A
    /// well-formed id is likely one of a later version, which the next save would lose, so that
    /// save makes a backup first; a wrong type or a malformed text loses nothing.
    fn unknown_choice(&mut self, name: &str, value: &Value) {
        self.invalid(name);
        if matches!(value, Value::Str(text) if choice_id_like(text.trim())) {
            self.dropped += 1;
        }
    }

    /// The notice for a custom scheme that is missing now (Patina Dark is shown meanwhile).
    fn placeholder_notice(&mut self, setting: SchemeSetting) {
        if setting.scheme().is_some_and(schemes::is_placeholder) {
            self.notice(tr("The color scheme '{name}' was not found; Patina Dark is shown until it is back.").replace("{name}", setting.id()));
        }
    }

    /// The notice for `count` entries of the list `name` that cannot be used (none for 0).
    fn left_out(&mut self, name: &str, count: usize) {
        if count > 0 {
            self.notice(fill(
                tr("Setting '{name}': entries that cannot be used were left out ({count})."),
                &[("name", name), ("count", &count.to_string())],
            ));
        }
    }

    fn limited(&mut self, name: &str, limit: &str) {
        self.notice(
            tr("Setting '{name}' is out of range and was limited to {value}.")
                .replace("{name}", name)
                .replace("{value}", limit),
        );
    }

    fn pair(&mut self, section: &str, key: &str, value: Value) {
        let name = if section.is_empty() {
            key.to_owned()
        } else {
            format!("{section}.{key}")
        };
        if !self.seen.insert(name.clone()) {
            self.dropped += 1;
            self.notice(
                tr("Setting '{name}' appears more than once; the later one is ignored.")
                    .replace("{name}", &name),
            );
            return;
        }
        if section == "keys" {
            return self.shortcut(key, &name, value);
        }
        let base = self.base;
        let known = match (section, key) {
            ("", "version") => {
                match value {
                    Value::Int(v) if v > SCHEMA_VERSION => {
                        self.dropped += 1;
                        self.notice(
                            tr("The config file is from a newer Patina (schema {version}); unknown settings are ignored.")
                                .replace("{version}", &v.to_string()),
                        )
                    }
                    Value::Int(v) if v >= 1 => {}
                    _ => self.invalid(&name),
                }
                true
            }
            ("general", "language") => {
                self.out.general.language = self.choice(
                    &name,
                    &value,
                    LanguageSetting::from_id,
                    base.general.language,
                );
                true
            }
            ("general", "check_updates") => {
                self.out.general.check_updates =
                    self.boolean(&name, &value, base.general.check_updates);
                true
            }
            ("general", "restore_session") => {
                self.out.general.restore_session =
                    self.boolean(&name, &value, base.general.restore_session);
                true
            }
            ("general", "single_instance") => {
                self.out.general.single_instance =
                    self.boolean(&name, &value, base.general.single_instance);
                true
            }
            ("general", "on_start") => {
                self.out.general.on_start =
                    self.choice(&name, &value, OnStart::from_id, base.general.on_start);
                true
            }
            ("general", "start_layout") => {
                // Whether the layout exists is only known once layouts.toml is read (at start).
                self.out.layouts.start = self.text(&name, &value, &base.layouts.start);
                true
            }
            ("general", "animations") => {
                self.out.general.animations = self.boolean(&name, &value, base.general.animations);
                true
            }
            ("general", "whats_new") => {
                self.out.general.whats_new = self.boolean(&name, &value, base.general.whats_new);
                true
            }
            ("general", "persistent_sessions") => {
                self.out.general.persistent_sessions =
                    self.boolean(&name, &value, base.general.persistent_sessions);
                true
            }
            ("general", "settings_width") => {
                self.out.general.settings_dialog.width = self.int_in(
                    &name,
                    &value,
                    DIALOG_SIZE_RANGE,
                    base.general.settings_dialog.width,
                );
                true
            }
            ("general", "settings_height") => {
                self.out.general.settings_dialog.height = self.int_in(
                    &name,
                    &value,
                    DIALOG_SIZE_RANGE,
                    base.general.settings_dialog.height,
                );
                true
            }
            ("general", "settings_x") => {
                self.out.general.settings_dialog.x = self.int_in(
                    &name,
                    &value,
                    DIALOG_PLACE_RANGE,
                    base.general.settings_dialog.x,
                );
                true
            }
            ("general", "settings_y") => {
                self.out.general.settings_dialog.y = self.int_in(
                    &name,
                    &value,
                    DIALOG_PLACE_RANGE,
                    base.general.settings_dialog.y,
                );
                true
            }
            ("general", "default_profile") => {
                self.out.profiles.default = self.text(&name, &value, &base.profiles.default);
                true
            }
            ("general", "log_level") => {
                self.out.general.log_level = self.choice(
                    &name,
                    &value,
                    LogLevelSetting::from_id,
                    base.general.log_level,
                );
                true
            }
            ("appearance", "scheme") => {
                self.out.appearance.scheme = match &value {
                    Value::Str(text) => match SchemeSetting::from_config_id(text) {
                        Some(setting) => {
                            // A custom scheme that is not there now (its file is broken, renamed or still missing):
                            // the id stays, so the setting is not lost; Patina Dark colours are shown meanwhile.
                            self.placeholder_notice(setting);
                            setting
                        }
                        None => {
                            // Not a scheme id at all: the current value stays. The file's value would be lost on
                            // the next save, so that save makes a backup first.
                            self.dropped += 1;
                            self.notice(
                                tr("The color scheme '{name}' was not found and is not used.")
                                    .replace("{name}", &shown_name(text)),
                            );
                            base.appearance.scheme
                        }
                    },
                    _ => self.choice(
                        &name,
                        &value,
                        SchemeSetting::from_id,
                        base.appearance.scheme,
                    ),
                };
                true
            }
            ("appearance", "font_family") => {
                match &value {
                    Value::Str(family) if usable_text(family) => {
                        let family = family.trim();
                        self.out.appearance.font_family =
                            (!family.is_empty()).then(|| family.to_owned());
                    }
                    _ => {
                        self.invalid(&name);
                        self.out.appearance.font_family = base.appearance.font_family.clone();
                    }
                }
                true
            }
            ("appearance", "font_size") => {
                let number = match value {
                    Value::Float(f) => Some(f),
                    Value::Int(i) => Some(i as f32),
                    _ => None,
                };
                self.out.appearance.font_size = match number {
                    Some(size) => {
                        let clamped = clamp_font_size(size);
                        if clamped != size {
                            self.limited(&name, &clamped.to_string());
                        }
                        clamped
                    }
                    None => {
                        self.invalid(&name);
                        base.appearance.font_size
                    }
                };
                true
            }
            ("appearance", "ligatures") => {
                self.out.appearance.ligatures =
                    self.boolean(&name, &value, base.appearance.ligatures);
                true
            }
            ("appearance", "ui_scale") => {
                self.out.appearance.ui_scale = self.int_in(
                    &name,
                    &value,
                    (UI_SCALE_MIN, UI_SCALE_MAX),
                    base.appearance.ui_scale,
                );
                true
            }
            ("appearance", "background_opacity") => {
                self.out.appearance.background_opacity = self.int_in(
                    &name,
                    &value,
                    (MIN_OPACITY, MAX_OPACITY),
                    base.appearance.background_opacity,
                );
                true
            }
            ("appearance", "accent") => {
                match &value {
                    Value::Str(text) => match crate::accent::normalize(text) {
                        Some(accent) => self.out.appearance.accent = accent,
                        None => {
                            self.invalid(&name);
                            self.out
                                .appearance
                                .accent
                                .clone_from(&base.appearance.accent);
                        }
                    },
                    _ => {
                        self.invalid(&name);
                        self.out
                            .appearance
                            .accent
                            .clone_from(&base.appearance.accent);
                    }
                }
                true
            }
            ("appearance", "blur") => {
                self.out.appearance.blur = self.boolean(&name, &value, base.appearance.blur);
                true
            }
            ("appearance", "software_rendering") => {
                self.out.appearance.software_rendering =
                    self.boolean(&name, &value, base.appearance.software_rendering);
                true
            }
            ("terminal", "cursor_shape") => {
                self.out.terminal.cursor_shape = self.choice(
                    &name,
                    &value,
                    CursorShapeSetting::from_id,
                    base.terminal.cursor_shape,
                );
                true
            }
            ("terminal", "cursor_blink") => {
                self.out.terminal.cursor_blink =
                    self.boolean(&name, &value, base.terminal.cursor_blink);
                true
            }
            ("terminal", "scrollback_lines") => {
                self.out.terminal.scrollback_lines = self.int_in(
                    &name,
                    &value,
                    (0, MAX_SCROLLBACK_LINES),
                    base.terminal.scrollback_lines,
                );
                true
            }
            ("terminal", "copy_on_select") => {
                self.out.terminal.copy_on_select =
                    self.boolean(&name, &value, base.terminal.copy_on_select);
                true
            }
            ("terminal", "link_modifier") => {
                self.out.terminal.link_modifier = self.choice(
                    &name,
                    &value,
                    LinkModifier::from_id,
                    base.terminal.link_modifier,
                );
                true
            }
            ("terminal", "clipboard_history_minutes") => {
                self.out.terminal.clipboard_history_minutes = self.int_in(
                    &name,
                    &value,
                    (0, MAX_CLIPBOARD_HISTORY_MINUTES),
                    base.terminal.clipboard_history_minutes,
                );
                true
            }
            ("terminal", "images") => {
                self.out.terminal.images = self.boolean(&name, &value, base.terminal.images);
                true
            }
            ("terminal", "images_ssh") => {
                self.out.terminal.images_ssh =
                    self.boolean(&name, &value, base.terminal.images_ssh);
                true
            }
            ("terminal", "kitty_keyboard") => {
                self.out.terminal.kitty_keyboard =
                    self.boolean(&name, &value, base.terminal.kitty_keyboard);
                true
            }
            ("terminal", "git_info") => {
                self.out.terminal.git_info = self.boolean(&name, &value, base.terminal.git_info);
                true
            }
            ("terminal", "files_follow") => {
                self.out.terminal.files_follow =
                    self.boolean(&name, &value, base.terminal.files_follow);
                true
            }
            ("terminal", "csv_formula_guard") => {
                self.out.terminal.csv_formula_guard =
                    self.boolean(&name, &value, base.terminal.csv_formula_guard);
                true
            }
            ("terminal", "time_hover") => {
                self.out.terminal.time_hover =
                    self.boolean(&name, &value, base.terminal.time_hover);
                true
            }
            ("terminal", "highlight_user_host") => {
                self.out.terminal.highlight_user_host =
                    self.boolean(&name, &value, base.terminal.highlight_user_host);
                true
            }
            ("terminal", "log_highlight") => {
                self.out.terminal.log_highlight =
                    self.boolean(&name, &value, base.terminal.log_highlight);
                true
            }
            ("terminal", "mark_iocs") => {
                self.out.terminal.mark_iocs = self.boolean(&name, &value, base.terminal.mark_iocs);
                true
            }
            ("terminal", "ioc_files") => {
                self.out.terminal.ioc_files = match value {
                    Value::Array(items) if items.iter().all(|item| usable_text(item)) => {
                        let mut files: Vec<String> = items
                            .iter()
                            .map(|item| item.trim())
                            .filter(|item| !item.is_empty())
                            .map(String::from)
                            .collect();
                        self.cut_list(&name, &mut files, crate::loghl::ioc::MAX_FILES);
                        files
                    }
                    _ => {
                        self.invalid(&name);
                        base.terminal.ioc_files.clone()
                    }
                };
                true
            }
            ("shell", "integration") => {
                self.out.shell.integration = self.boolean(&name, &value, base.shell.integration);
                true
            }
            ("notifications", "enabled") => {
                self.out.notifications.enabled =
                    self.boolean(&name, &value, base.notifications.enabled);
                true
            }
            ("notifications", "desktop") => {
                self.out.notifications.desktop =
                    self.boolean(&name, &value, base.notifications.desktop);
                true
            }
            ("notifications", "agents") => {
                self.out.notifications.agents =
                    self.boolean(&name, &value, base.notifications.agents);
                true
            }
            ("notifications", "agent_quiet_secs") => {
                self.out.notifications.agent_quiet_secs = match value {
                    Value::Int(0) => 0,
                    _ => self.int_in(
                        &name,
                        &value,
                        (MIN_AGENT_QUIET_SECS, MAX_AGENT_QUIET_SECS),
                        base.notifications.agent_quiet_secs,
                    ),
                };
                true
            }
            ("notifications", "finished_after_secs") => {
                self.out.notifications.finished_after_secs = self.int_in(
                    &name,
                    &value,
                    (MIN_FINISHED_AFTER_SECS, MAX_FINISHED_AFTER_SECS),
                    base.notifications.finished_after_secs,
                );
                true
            }
            ("editor", "enabled") => {
                self.out.editor.enabled = self.boolean(&name, &value, base.editor.enabled);
                true
            }
            ("editor", "history") => {
                self.out.editor.history =
                    self.choice(&name, &value, HistoryMode::from_id, base.editor.history);
                true
            }
            ("editor", "history_max") => {
                self.out.editor.history_max =
                    self.int_in(&name, &value, EDITOR_HISTORY_RANGE, base.editor.history_max);
                true
            }
            ("editor", "suggestions") => {
                self.out.editor.suggestions = self.boolean(&name, &value, base.editor.suggestions);
                true
            }
            ("search", "enabled") => {
                self.out.search.enabled = self.boolean(&name, &value, base.search.enabled);
                true
            }
            ("search", "provider") => {
                self.out.search.provider = self.text(&name, &value, &base.search.provider);
                true
            }
            ("search", "model") => {
                let model = self.text(&name, &value, &base.search.model);
                self.out.search.model = if crate::modules::ai::provider::valid_model(&model) {
                    model
                } else {
                    self.invalid(&name);
                    base.search.model.clone()
                };
                true
            }
            ("dropdown", "height") => {
                self.out.dropdown.height =
                    self.int_in(&name, &value, DROPDOWN_HEIGHT_RANGE, base.dropdown.height);
                true
            }
            ("dropdown", "width") => {
                self.out.dropdown.width =
                    self.int_in(&name, &value, DROPDOWN_WIDTH_RANGE, base.dropdown.width);
                true
            }
            ("dropdown", "screen") => {
                self.out.dropdown.screen = match &value {
                    Value::Str(id) => DropdownScreen::from_id(id.trim()),
                    Value::Int(number) => u8::try_from(*number)
                        .ok()
                        .and_then(|number| DropdownScreen::from_id(&number.to_string())),
                    _ => None,
                }
                .unwrap_or_else(|| {
                    self.unknown_choice(&name, &value);
                    base.dropdown.screen
                });
                true
            }
            ("dropdown", "always_on_top") => {
                self.out.dropdown.always_on_top =
                    self.boolean(&name, &value, base.dropdown.always_on_top);
                true
            }
            ("plugins", "enabled") => {
                self.out.plugins.enabled = self.boolean(&name, &value, base.plugins.enabled);
                true
            }
            ("menu", "hidden") => {
                self.out.menu.hidden = self.menu_hidden(&name, value, &base.menu.hidden);
                true
            }
            ("agent", "place") => {
                let fallback = base.agent.place;
                self.out.agent.place = self.choice(
                    &name,
                    &value,
                    crate::modules::ai::rights::ExecPlace::from_id,
                    fallback,
                );
                true
            }
            ("agent", "plugins") => {
                self.out.agent.plugins = self.agent_plugins(&name, value, &base.agent.plugins);
                true
            }
            ("agent", "autonomous") => {
                self.out.agent.autonomous = self.boolean(&name, &value, base.agent.autonomous);
                true
            }
            ("agent", "hints") => {
                self.out.agent.hints = self.boolean(&name, &value, base.agent.hints);
                true
            }
            ("agent", "reach") => {
                let fallback = base.agent.reach;
                self.out.agent.reach = self.choice(
                    &name,
                    &value,
                    crate::modules::ai::rights::AgentReach::from_id,
                    fallback,
                );
                true
            }
            ("agent", "keep_history") => {
                let fallback = base.agent.keep_history;
                self.out.agent.keep_history = self.choice(
                    &name,
                    &value,
                    crate::modules::ai::rights::KeepHistory::from_id,
                    fallback,
                );
                true
            }
            ("dropdown", "hide_on_unfocus") => {
                self.out.dropdown.hide_on_unfocus =
                    self.boolean(&name, &value, base.dropdown.hide_on_unfocus);
                true
            }
            ("meter", _) => self.meter_pair(key, &name, value),
            ("extras", _) => self.extras_pair(key, &name, value),
            ("sharing", _) => self.sharing_pair(key, &name, value),
            ("secrets", "lock_after_minutes") => {
                use crate::modules::secrets::session::settings::LOCK_MINUTES;
                self.out.secrets.lock_after_minutes = self.int_in(
                    &name,
                    &value,
                    (LOCK_MINUTES.0, LOCK_MINUTES.2),
                    base.secrets.lock_after_minutes,
                );
                true
            }
            ("secrets", "lock_on_screen_lock") => {
                self.out.secrets.lock_on_screen_lock =
                    self.boolean(&name, &value, base.secrets.lock_on_screen_lock);
                true
            }
            ("secrets", "max_unlocked_hours") => {
                use crate::modules::secrets::session::settings::MAX_HOURS;
                // A number, or its text as the settings page's choice gives it.
                let number = match &value {
                    Value::Str(text) => text.trim().parse::<i64>().ok().map(Value::Int),
                    _ => None,
                };
                let hours = self.int_in(
                    &name,
                    number.as_ref().unwrap_or(&value),
                    (MAX_HOURS[0], 720),
                    base.secrets.max_unlocked_hours,
                );
                // Snapped to a choice, so what is read and what is shown agree.
                self.out.secrets.max_unlocked_hours = MAX_HOURS
                    .into_iter()
                    .find(|choice| *choice >= hours)
                    .unwrap_or(MAX_HOURS[MAX_HOURS.len() - 1]);
                true
            }
            ("secrets", "lock_notice") => {
                self.out.secrets.lock_notice =
                    self.boolean(&name, &value, base.secrets.lock_notice);
                true
            }
            ("secrets", "pending_minutes") => {
                use crate::modules::secrets::session::settings::PENDING_MINUTES;
                self.out.secrets.pending_minutes = self.int_in(
                    &name,
                    &value,
                    (PENDING_MINUTES.0, PENDING_MINUTES.2),
                    base.secrets.pending_minutes,
                );
                true
            }
            ("secrets", "quick_unlock") => {
                self.out.secrets.quick_unlock = self.choice(
                    &name,
                    &value,
                    crate::modules::secrets::session::QuickMode::from_id,
                    base.secrets.quick_unlock,
                );
                true
            }
            ("secrets", "quick_unlock_minutes") => {
                use crate::modules::secrets::session::settings::QUICK_MINUTES;
                self.out.secrets.quick_unlock_minutes = self.int_in(
                    &name,
                    &value,
                    (QUICK_MINUTES.0, QUICK_MINUTES.2),
                    base.secrets.quick_unlock_minutes,
                );
                true
            }
            ("secrets", "clipboard_clear_seconds") => {
                use crate::modules::secrets::session::settings::CLIPBOARD_SECONDS;
                self.out.secrets.clipboard_clear_seconds = self.int_in(
                    &name,
                    &value,
                    (0, CLIPBOARD_SECONDS.2),
                    base.secrets.clipboard_clear_seconds,
                );
                true
            }
            ("secrets", "rotation_days") => {
                self.out.secrets.rotation_days =
                    self.int_in(&name, &value, (0, 3650), base.secrets.rotation_days);
                true
            }
            ("secrets", "backup_dir") => {
                self.out.secrets.backup_dir = match &value {
                    Value::Str(text) if text.is_empty() => String::new(),
                    Value::Str(text) if text.trim().starts_with('/') && usable_text(text) => {
                        text.trim().to_owned()
                    }
                    _ => {
                        self.invalid(&name);
                        base.secrets.backup_dir.clone()
                    }
                };
                true
            }
            ("secrets", "backup_weekly") => {
                self.out.secrets.backup_weekly =
                    self.boolean(&name, &value, base.secrets.backup_weekly);
                true
            }
            ("secrets", "kdbx_files") => {
                self.out.secrets.kdbx_files =
                    self.kdbx_files(&name, value, &base.secrets.kdbx_files);
                true
            }
            ("secrets", "table_columns") => {
                self.out.secrets.table_columns =
                    self.table_columns(&name, value, &base.secrets.table_columns);
                true
            }
            ("secrets", "script_access") => {
                self.out.secrets.script_access = self.choice(
                    &name,
                    &value,
                    crate::modules::secrets::vault::Approval::from_id,
                    base.secrets.script_access,
                );
                true
            }
            ("checks", _) => self.checks_pair(key, &name, value),
            ("preview", "max_size_mib") => {
                let (_, min, max) = crate::modules::preview::MIB_RANGE;
                self.out.preview.max_size_mib =
                    self.int_in(&name, &value, (min, max), base.preview.max_size_mib);
                true
            }
            ("preview", "follow") => {
                self.out.preview.follow = self.boolean(&name, &value, base.preview.follow);
                true
            }
            ("preview", "wrap") => {
                self.out.preview.wrap = self.boolean(&name, &value, base.preview.wrap);
                true
            }
            ("recording", "folder") => {
                self.out.recording.folder = self.text(&name, &value, &base.recording.folder);
                true
            }
            ("recording", "keep_days") => {
                self.out.recording.keep_days = self.int_in(
                    &name,
                    &value,
                    (0, MAX_RECORDING_KEEP_DAYS),
                    base.recording.keep_days,
                );
                true
            }
            ("recording", "auto_hosts") => {
                self.out.recording.auto_hosts =
                    self.text(&name, &value, &base.recording.auto_hosts);
                true
            }
            ("recording", "redact") => {
                self.out.recording.redact =
                    self.redact_categories(&name, value, &base.recording.redact);
                true
            }
            ("presentation", "mask") => {
                self.out.presentation.mask =
                    self.redact_categories(&name, value, &base.presentation.mask);
                true
            }
            ("recording", "redact_patterns") => {
                self.out.recording.redact_patterns =
                    self.redact_patterns(&name, value, &base.recording.redact_patterns);
                true
            }
            ("hosts", "ssh_config") => {
                self.out.hosts.ssh_config = self.boolean(&name, &value, base.hosts.ssh_config);
                true
            }
            ("hosts", "lists") => {
                self.out.hosts.lists = self.boolean(&name, &value, base.hosts.lists);
                true
            }
            ("hosts", "history") => {
                self.out.hosts.history = self.boolean(&name, &value, base.hosts.history);
                true
            }
            ("hosts", "teleport") => {
                self.out.hosts.teleport = self.boolean(&name, &value, base.hosts.teleport);
                true
            }
            ("hosts", "per_tab") => {
                self.out.hosts.per_tab = self.int_in(
                    &name,
                    &value,
                    (MIN_HOSTS_PER_TAB, MAX_HOSTS_PER_TAB),
                    base.hosts.per_tab,
                );
                true
            }
            ("hosts", "layout") => {
                self.out.hosts.layout =
                    self.choice(&name, &value, GroupLayout::from_id, base.hosts.layout);
                true
            }
            ("hosts", "keep_ended_connections") => {
                self.out.hosts.keep_ended_connections =
                    self.boolean(&name, &value, base.hosts.keep_ended_connections);
                true
            }
            // Shared ssh connections
            ("hosts", "share_connections") => {
                self.out.hosts.share_connections =
                    self.boolean(&name, &value, base.hosts.share_connections);
                true
            }
            ("hosts", "share_keep_seconds") => {
                self.out.hosts.share_keep_seconds = self.int_in(
                    &name,
                    &value,
                    (MIN_SHARE_KEEP_SECONDS, MAX_SHARE_KEEP_SECONDS),
                    base.hosts.share_keep_seconds,
                );
                true
            }
            ("hosts", "share_except") => {
                self.out.hosts.share_except = self.text(&name, &value, &base.hosts.share_except);
                true
            }
            ("hosts", "auto_check") => {
                self.out.hosts.auto_check = self.boolean(&name, &value, base.hosts.auto_check);
                true
            }
            ("broadcast", "groups_default") => {
                self.out.broadcast.groups_default =
                    self.boolean(&name, &value, base.broadcast.groups_default);
                true
            }
            ("broadcast", "compare_outputs") => {
                self.out.broadcast.compare_outputs =
                    self.boolean(&name, &value, base.broadcast.compare_outputs);
                true
            }
            ("broadcast", "history_file") => {
                self.out.broadcast.history_file =
                    self.boolean(&name, &value, base.broadcast.history_file);
                true
            }
            ("broadcast", "live_pattern") => {
                self.out.broadcast.live_pattern =
                    self.text(&name, &value, &base.broadcast.live_pattern);
                true
            }
            ("broadcast", "confirm_commands") => {
                self.out.broadcast.confirm_commands = match value {
                    Value::Array(items) if items.iter().all(|item| usable_text(item)) => {
                        let mut commands: Vec<String> = items
                            .iter()
                            .map(|item| item.trim())
                            .filter(|item| !item.is_empty())
                            .map(String::from)
                            .collect();
                        self.cut_list(&name, &mut commands, MAX_CONFIRM_COMMANDS);
                        commands
                    }
                    _ => {
                        self.invalid(&name);
                        base.broadcast.confirm_commands.clone()
                    }
                };
                true
            }
            _ => false,
        };
        if known {
            self.recognized += 1;
        } else {
            self.dropped += 1;
            self.notice(tr("Unknown setting '{name}' ignored.").replace("{name}", &name));
        }
    }

    /// A key of `[sharing]`; false if it is not known.
    fn sharing_pair(&mut self, key: &str, name: &str, value: Value) -> bool {
        use crate::remote::share::settings::{GUEST_MINUTES, IDLE_MINUTES};
        let all = self.base;
        let base = &all.sharing;
        match key {
            "hint_hosts" => {
                // As the page applies it: one line, no invisible characters, cut at its limit.
                let text = self.text(name, &value, &base.hint_hosts);
                self.out.sharing.hint_hosts = crate::remote::share::settings::ShareSettings {
                    hint_hosts: text,
                    ..Default::default()
                }
                .clamped()
                .hint_hosts;
            }
            "hint_vpn" => self.out.sharing.hint_vpn = self.boolean(name, &value, base.hint_vpn),
            "guest_minutes" => {
                self.out.sharing.guest_minutes = self.int_in(
                    name,
                    &value,
                    (GUEST_MINUTES.0, GUEST_MINUTES.2),
                    base.guest_minutes,
                );
            }
            "idle_minutes" => {
                self.out.sharing.idle_minutes = self.int_in(
                    name,
                    &value,
                    (IDLE_MINUTES.0, IDLE_MINUTES.2),
                    base.idle_minutes,
                );
            }
            // Older files: the outer layer of relay connections is always post-quantum now.
            "outer_pq_only" => {
                if value == Value::Bool(false) {
                    log::warn!(
                        "{name} = false is ignored: relay connections are always post-quantum"
                    );
                }
            }
            _ => return false,
        }
        true
    }

    /// A key of `[checks]`; false if it is not known.
    fn checks_pair(&mut self, key: &str, name: &str, value: Value) -> bool {
        use crate::modules::checks::engine::{key_ok, INTERVAL_MINUTES, MAX_OFF, MAX_SCOPE_CHARS};
        let all = self.base;
        let base = &all.checks;
        match key {
            "hosts" | "lists" => {
                let fallback = if key == "hosts" {
                    base.hosts.clone()
                } else {
                    base.lists.clone()
                };
                let text = match &value {
                    Value::Str(text)
                        if text.chars().count() <= MAX_SCOPE_CHARS
                            && !text.chars().any(crate::cleantext::is_hidden) =>
                    {
                        text.trim().to_owned()
                    }
                    _ => {
                        self.invalid(name);
                        fallback
                    }
                };
                if key == "hosts" {
                    self.out.checks.hosts = text;
                } else {
                    self.out.checks.lists = text;
                }
            }
            "interval_minutes" => {
                let (_, min, max) = INTERVAL_MINUTES;
                let fallback = base.interval_minutes;
                self.out.checks.interval_minutes = self.int_in(name, &value, (min, max), fallback);
            }
            "off" => {
                let fallback = base.off.clone();
                self.out.checks.off = match value {
                    Value::Array(items) if items.iter().all(|item| key_ok(item.trim())) => {
                        let mut off: Vec<String> = Vec::new();
                        for item in items {
                            let item = item.trim().to_owned();
                            if !off.contains(&item) {
                                off.push(item);
                            }
                        }
                        self.cut_list(name, &mut off, MAX_OFF);
                        off
                    }
                    _ => {
                        self.invalid(name);
                        fallback
                    }
                };
            }
            "state_mode" => {
                use crate::modules::checks::state::Mode;
                self.out.checks.state_mode =
                    self.choice(name, &value, Mode::from_id, base.state_mode);
            }
            "state_hosts" => {
                self.out.checks.state_hosts = match &value {
                    Value::Str(text)
                        if text.chars().count() <= MAX_SCOPE_CHARS
                            && !text.chars().any(crate::cleantext::is_hidden) =>
                    {
                        text.trim().to_owned()
                    }
                    _ => {
                        self.invalid(name);
                        base.state_hosts.clone()
                    }
                };
            }
            "state_fs" => {
                let (fallback, min, max) = crate::modules::checks::state::FS_THRESHOLD;
                self.out.checks.state_fs = self.int_in(name, &value, (min, max), fallback);
            }
            "state_checks" => {
                use crate::modules::checks::state::Check;
                let fallback = base.state_checks.clone();
                self.out.checks.state_checks = match value {
                    Value::Array(items) => {
                        // An unknown check (of a later version) is left out with a notice and
                        // kept in the backup, as the meter's items are; the known ones stay.
                        let unknown = items
                            .iter()
                            .filter(|item| !Check::ALL.iter().any(|c| c.key() == item.trim()))
                            .count();
                        if unknown > 0 {
                            self.dropped += 1;
                        }
                        self.left_out(name, unknown);
                        // In the order of the checks, none twice.
                        Check::ALL
                            .iter()
                            .filter(|c| items.iter().any(|item| item.trim() == c.key()))
                            .map(|c| c.key().to_owned())
                            .collect()
                    }
                    _ => {
                        self.invalid(name);
                        fallback
                    }
                };
            }
            _ => return false,
        }
        true
    }

    /// A key of `[extras]`; false if it is not known.
    fn extras_pair(&mut self, key: &str, name: &str, value: Value) -> bool {
        use crate::extras::{valid_separators, WordBoundaries};
        let all = self.base;
        let base = &all.extras;
        if let Some(fallback) = extras_flag(&mut base.clone(), key).map(|on| *on) {
            let on = self.boolean(name, &value, fallback);
            if let Some(slot) = extras_flag(&mut self.out.extras, key) {
                *slot = on;
            }
            true
        } else if key == "word_boundaries" {
            let fallback = base.word_boundaries;
            self.out.extras.word_boundaries =
                self.choice(name, &value, WordBoundaries::from_id, fallback);
            true
        } else if key == "dim_strength" {
            use crate::extras::{DIM_MAX, DIM_MIN};
            self.out.extras.dim_strength =
                self.int_in(name, &value, (DIM_MIN, DIM_MAX), base.dim_strength);
            true
        } else if key == "copy_group_hosts" {
            // Retired in 0.9.0: the tab menu always offers "Copy host names". Accepted and
            // ignored, so an older file or export gives no notice and no backup.
            true
        } else if key == "word_separators" {
            self.out.extras.word_separators = match &value {
                Value::Str(text) if valid_separators(text) => text.clone(),
                _ => {
                    let fallback = base.word_separators.clone();
                    self.invalid(name);
                    fallback
                }
            };
            true
        } else {
            false
        }
    }

    /// A key of `[meter]`; false if it is not known.
    fn meter_pair(&mut self, key: &str, name: &str, value: Value) -> bool {
        let all = self.base;
        let base = &all.meter;
        match key {
            "enabled" => {
                let enabled = self.boolean(name, &value, base.enabled);
                self.out.meter.enabled = enabled;
                true
            }
            "interval_ms" => {
                let (_, min, max) = crate::meter::INTERVAL_MS;
                self.out.meter.interval_ms =
                    self.int_in(name, &value, (min, max), base.interval_ms);
                true
            }
            "items" => {
                let fallback = base.items.clone();
                self.out.meter.items = match self.meter_list(name, value, crate::meter::MAX_ITEMS) {
                    Some(list) => {
                        let mut items: Vec<String> = Vec::new();
                        let mut unknown = false;
                        for id in list {
                            match crate::meter::Item::from_id(&id) {
                                Some(item) if !items.contains(&item.id()) => items.push(item.id()),
                                Some(_) => {}
                                None => {
                                    unknown = true;
                                    self.notice(fill(
                                        tr("Setting '{name}': '{value}' is not known and was left out."),
                                        &[("name", name), ("value", &shown_name(&id))],
                                    ));
                                }
                            }
                        }
                        // An item of a later version would be lost on the next save, so that
                        // save makes a backup first.
                        if unknown {
                            self.dropped += 1;
                        }
                        items
                    }
                    None => fallback,
                };
                true
            }
            "clock" => {
                let zone = self.choice(name, &value, crate::clock::ClockZone::from_id, base.clock);
                self.out.meter.clock = zone;
                true
            }
            "vpn_by_type" => {
                let on = self.boolean(name, &value, base.vpn_by_type);
                self.out.meter.vpn_by_type = on;
                true
            }
            "vpn_names" => {
                let names = self.vpn_names(name, value, &base.vpn_names);
                self.out.meter.vpn_names = names;
                true
            }
            "hidden_plugins" => {
                let list = self
                    .meter_list(name, value, MAX_HIDDEN_PLUGINS)
                    .unwrap_or_else(|| base.hidden_plugins.clone());
                self.out.meter.hidden_plugins = list;
                true
            }
            "vpn_interfaces" | "net_interfaces" => {
                let fallback = if key == "vpn_interfaces" {
                    base.vpn_interfaces.clone()
                } else {
                    base.net_interfaces.clone()
                };
                let list = self
                    .meter_list(name, value, MAX_METER_PATTERNS)
                    .unwrap_or(fallback);
                if key == "vpn_interfaces" {
                    self.out.meter.vpn_interfaces = current_vpn_default(list);
                } else {
                    self.out.meter.net_interfaces = list;
                }
                true
            }
            "disk_device" | "temp_sensor" | "gpu_card" | "mount" => {
                let fallback = match key {
                    "disk_device" => &base.disk_device,
                    "temp_sensor" => &base.temp_sensor,
                    "gpu_card" => &base.gpu_card,
                    _ => &base.mount,
                }
                .clone();
                let text = match &value {
                    Value::Str(text) if text.trim().is_empty() && key != "mount" => String::new(),
                    Value::Str(text)
                        if meter_name_ok(text.trim())
                            && (key != "mount" || text.trim().starts_with('/')) =>
                    {
                        text.trim().to_owned()
                    }
                    _ => {
                        self.invalid(name);
                        fallback
                    }
                };
                match key {
                    "disk_device" => self.out.meter.disk_device = text,
                    "temp_sensor" => self.out.meter.temp_sensor = text,
                    "gpu_card" => self.out.meter.gpu_card = text,
                    _ => self.out.meter.mount = text,
                }
                true
            }
            "thresholds" => {
                let fallback = base.thresholds.clone();
                self.out.meter.thresholds = match self.meter_list(
                    name,
                    value,
                    crate::meter::Item::ALL.len(),
                ) {
                    Some(list) => {
                        let mut thresholds: Vec<(String, f32, f32)> = Vec::new();
                        let mut unknown = false;
                        for entry in list {
                            let well_formed = crate::meter::sample::parse_threshold(&entry);
                            let parsed = well_formed.clone().filter(|(id, _, _)| {
                                crate::meter::Item::from_id(id)
                                    .is_some_and(|item| item.default_thresholds().is_some())
                            });
                            // Well formed, but for an item this version has no threshold for:
                            // a later version's entry (a malformed one is not counted).
                            unknown |= well_formed.is_some() && parsed.is_none();
                            let parsed = parsed.filter(|(id, _, _)| {
                                !thresholds.iter().any(|(seen, _, _)| seen == id)
                            });
                            match parsed {
                                    Some(threshold) => thresholds.push(threshold),
                                    None => self.notice(fill(
                                        tr("Setting '{name}': '{value}' is not known and was left out."),
                                        &[("name", name), ("value", &shown_name(&entry))],
                                    )),
                                }
                        }
                        if unknown {
                            self.dropped += 1;
                        }
                        thresholds
                    }
                    None => fallback,
                };
                true
            }
            _ => false,
        }
    }

    /// The VPN display names (`pattern=name`): unusable entries and repeated patterns are left
    /// out with one notice, more than [`MAX_VPN_NAMES`] are cut; `fallback` for a value that is
    /// not a list.
    fn vpn_names(&mut self, name: &str, value: Value, fallback: &[VpnName]) -> Vec<VpnName> {
        let Value::Array(items) = value else {
            self.invalid(name);
            return fallback.to_vec();
        };
        let mut names: Vec<VpnName> = Vec::new();
        let mut unusable = 0usize;
        for item in items
            .iter()
            .map(|item| item.trim())
            .filter(|item| !item.is_empty())
        {
            match VpnName::parse(item) {
                Some(entry) if !names.iter().any(|known| known.pattern == entry.pattern) => {
                    names.push(entry);
                }
                _ => unusable += 1,
            }
        }
        self.left_out(name, unusable);
        self.cut_list(name, &mut names, MAX_VPN_NAMES);
        names
    }

    /// The optional columns of the entries table: the known names, in table order; an unknown
    /// name is left out with a notice (and kept in the backup); `fallback` for a non-list.
    fn table_columns(&mut self, name: &str, value: Value, fallback: &[String]) -> Vec<String> {
        use crate::modules::secrets::session::settings::TABLE_COLUMNS;
        let Value::Array(items) = value else {
            self.invalid(name);
            return fallback.to_vec();
        };
        let ids: Vec<&str> = items.iter().map(|item| item.trim()).collect();
        let unknown = ids.iter().filter(|id| !TABLE_COLUMNS.contains(id)).count();
        if unknown > 0 {
            self.dropped += 1;
        }
        self.left_out(name, unknown);
        TABLE_COLUMNS
            .iter()
            .filter(|id| ids.contains(id))
            .map(|id| (*id).to_owned())
            .collect()
    }

    /// The KeePass files of the Secrets page: unusable items (not absolute paths) are left out
    /// with a notice, repeats dropped, at most `secret_sources::MAX_FILES`.
    fn kdbx_files(&mut self, name: &str, value: Value, fallback: &[String]) -> Vec<String> {
        use crate::modules::secrets::sources::{KdbxFile, MAX_FILES};
        let Value::Array(items) = value else {
            self.invalid(name);
            return fallback.to_vec();
        };
        let mut files: Vec<String> = Vec::new();
        for item in &items {
            match KdbxFile::from_config(item) {
                None => self.notice(fill(
                    tr("Setting '{name}': '{value}' is not known and was left out."),
                    &[("name", name), ("value", &shown_name(item))],
                )),
                Some(file) => {
                    let item = file.to_config();
                    if !files.contains(&item) {
                        files.push(item);
                    }
                }
            }
        }
        self.cut_list(name, &mut files, MAX_FILES);
        files
    }

    /// `[menu] hidden`: the well-formed ids (kept even when unknown, for other versions), each
    /// once, at most [`MAX_MENU_HIDDEN`]; a malformed one is left out with a notice; `fallback`
    /// for a value that is not a list.
    /// The plugins the agent may read: valid plugin ids only, repeats dropped.
    fn agent_plugins(&mut self, name: &str, value: Value, fallback: &[String]) -> Vec<String> {
        let Value::Array(items) = value else {
            self.invalid(name);
            return fallback.to_vec();
        };
        let mut ids: Vec<String> = Vec::new();
        for item in items.iter().map(|item| item.trim()) {
            if !crate::plugin::manifest::valid_plugin_id(item) {
                self.notice(fill(
                    tr("Setting '{name}': '{value}' is not known and was left out."),
                    &[("name", name), ("value", &shown_name(item))],
                ));
            } else if !ids.iter().any(|id| id == item) {
                ids.push(item.to_owned());
            }
        }
        self.cut_list(name, &mut ids, MAX_AGENT_PLUGINS);
        ids
    }

    fn menu_hidden(&mut self, name: &str, value: Value, fallback: &[String]) -> Vec<String> {
        let Value::Array(items) = value else {
            self.invalid(name);
            return fallback.to_vec();
        };
        let mut ids: Vec<String> = Vec::new();
        for item in items.iter().map(|item| item.trim()) {
            if !menu_id_ok(item) {
                self.notice(fill(
                    tr("Setting '{name}': '{value}' is not known and was left out."),
                    &[("name", name), ("value", &shown_name(item))],
                ));
            } else if !ids.iter().any(|id| id == item) {
                ids.push(item.to_owned());
            }
        }
        self.cut_list(name, &mut ids, MAX_MENU_HIDDEN);
        ids
    }

    /// The redaction categories by id: unknown ids are left out with one notice, repeats
    /// dropped, the order is that of `Category::ALL`; `fallback` for a value that is not a list.
    fn redact_categories(
        &mut self,
        name: &str,
        value: Value,
        fallback: &[Category],
    ) -> Vec<Category> {
        let Value::Array(items) = value else {
            self.invalid(name);
            return fallback.to_vec();
        };
        let ids: Vec<&str> = items.iter().map(|item| item.trim()).collect();
        let unknown = ids
            .iter()
            .filter(|id| Category::from_id(id).is_none())
            .count();
        if unknown > 0 {
            // A category of a later version would be lost on the next save: back up first.
            self.dropped += 1;
        }
        self.left_out(name, unknown);
        Category::ALL
            .into_iter()
            .filter(|category| ids.contains(&category.id()))
            .collect()
    }

    /// The own redaction patterns: one line each, at most `rules::MAX_PATTERN_CHARS`
    /// characters, no hidden characters (others are left out with one notice), at most
    /// [`MAX_REDACT_PATTERNS`]; `fallback` for a value that is not a list.
    fn redact_patterns(&mut self, name: &str, value: Value, fallback: &[String]) -> Vec<String> {
        let Value::Array(items) = value else {
            self.invalid(name);
            return fallback.to_vec();
        };
        let mut patterns: Vec<String> = Vec::new();
        let mut unusable = 0usize;
        for item in items.iter().filter(|item| !item.trim().is_empty()) {
            if redact_pattern_ok(item) {
                patterns.push(item.clone());
            } else {
                unusable += 1;
            }
        }
        self.left_out(name, unusable);
        self.cut_list(name, &mut patterns, MAX_REDACT_PATTERNS);
        // Patterns the redaction cannot compile (look-around, backreferences) are kept, as
        // the Settings editor keeps them, and skipped by the redaction: said here too, since
        // an import or a hand edit never shows the editor's report.
        let skipped = patterns
            .iter()
            .filter(|item| crate::rules::pattern::compile(item, true, false).is_err())
            .count();
        if skipped > 0 {
            self.notice(fill(
                tr("Setting '{name}': own patterns that cannot be used are skipped ({count}); see Settings → Terminal → Redaction."),
                &[("name", name), ("count", &skipped.to_string())],
            ));
        }
        patterns
    }

    /// Cuts `list` to `max` entries, with a notice (the cut entries are lost on the next save).
    fn cut_list<T>(&mut self, name: &str, list: &mut Vec<T>, max: usize) {
        if list.len() > max {
            list.truncate(max);
            self.dropped += 1;
            self.notice(fill(
                tr("Setting '{name}' has more than {count} entries; only the first {count} are used."),
                &[("name", name), ("count", &max.to_string())],
            ));
        }
    }

    /// A list of short names (meter settings): trimmed, empty entries dropped, at most `max`;
    /// `None` (with a notice) for a value that is not a list of usable names.
    fn meter_list(&mut self, name: &str, value: Value, max: usize) -> Option<Vec<String>> {
        let Value::Array(items) = value else {
            self.invalid(name);
            return None;
        };
        let mut list: Vec<String> = items
            .iter()
            .map(|item| item.trim())
            .filter(|item| !item.is_empty())
            .map(String::from)
            .collect();
        if !list.iter().all(|item| meter_name_ok(item)) {
            self.invalid(name);
            return None;
        }
        self.cut_list(name, &mut list, max);
        Some(list)
    }

    /// A text setting: a usable text (trimmed), else `fallback` with a notice.
    fn text(&mut self, name: &str, value: &Value, fallback: &str) -> String {
        match value {
            Value::Str(text) if usable_text(text) => text.trim().to_owned(),
            _ => {
                self.invalid(name);
                fallback.to_owned()
            }
        }
    }

    /// A whole number in `range` (a number outside is limited to it, with a notice).
    fn int_in(&mut self, name: &str, value: &Value, range: (u32, u32), fallback: u32) -> u32 {
        match value {
            Value::Int(number) => {
                let clamped = (*number).clamp(i64::from(range.0), i64::from(range.1));
                if clamped != *number {
                    self.limited(name, &clamped.to_string());
                }
                clamped as u32
            }
            _ => {
                self.invalid(name);
                fallback
            }
        }
    }

    fn boolean(&mut self, name: &str, value: &Value, fallback: bool) -> bool {
        match value {
            Value::Bool(b) => *b,
            _ => {
                self.invalid(name);
                fallback
            }
        }
    }

    fn choice<T>(
        &mut self,
        name: &str,
        value: &Value,
        parse: fn(&str) -> Option<T>,
        fallback: T,
    ) -> T {
        match value {
            Value::Str(text) => parse(text.trim()),
            _ => None,
        }
        .unwrap_or_else(|| {
            self.unknown_choice(name, value);
            fallback
        })
    }

    /// A key of the `[[profile]]` entry being read. Values are checked in `finish_profile`.
    fn profile_pair(&mut self, key: &str, value: Value) {
        let Some(raw) = self.profile.as_mut() else {
            return;
        };
        if !raw.seen.insert(key.to_owned()) {
            self.dropped += 1;
            let name = format!("profile.{key}");
            self.notice(
                tr("Setting '{name}' appears more than once; the later one is ignored.")
                    .replace("{name}", &name),
            );
            return;
        }
        let slot = match key {
            "name" => &mut raw.name,
            "shell" => &mut raw.shell,
            "args" => &mut raw.args,
            "cwd" => &mut raw.cwd,
            "scheme" => &mut raw.scheme,
            "env" => &mut raw.env,
            "log_highlight" => &mut raw.log_highlight,
            _ => {
                self.dropped += 1;
                let name = format!("profile.{key}");
                self.notice(tr("Unknown setting '{name}' ignored.").replace("{name}", &name));
                return;
            }
        };
        *slot = Some(value);
        self.recognized += 1;
    }

    /// Checks the finished `[[profile]]` entry and adds it to the list. A bad value costs
    /// that value (with a notice), a bad name costs the entry; the rest of the file is not affected.
    fn finish_profile(&mut self) {
        let Some(raw) = self.profile.take() else {
            return;
        };
        let number = self.profiles_seen;
        let Some(name) = self.profile_name(&raw, number) else {
            self.dropped += 1;
            return;
        };
        if self.out.profiles.list.len() >= profiles::MAX_PROFILES {
            self.dropped += 1;
            self.notice(fill(
                tr("There are more than {count} profiles; the rest is ignored."),
                &[("count", &profiles::MAX_PROFILES.to_string())],
            ));
            return;
        }
        let mut profile = Profile {
            name: name.clone(),
            ..Profile::default()
        };
        let bad = |this: &mut Self, key: &str| {
            // The value is not kept: a rewrite of the file would lose it.
            this.dropped += 1;
            this.notice(fill(
                tr("Profile “{name}”: setting '{key}' has an invalid value and was ignored."),
                &[("name", &name), ("key", key)],
            ));
        };
        let path_text = |value: &Value| match value {
            Value::Str(text)
                if text.chars().count() <= profiles::MAX_PATH_CHARS
                    && !text.chars().any(char::is_control) =>
            {
                Some(text.trim().to_owned())
            }
            _ => None,
        };
        if let Some(value) = &raw.shell {
            match path_text(value) {
                Some(shell) => profile.shell = shell,
                None => bad(self, "shell"),
            }
        }
        if let Some(value) = &raw.cwd {
            match path_text(value) {
                Some(cwd) => profile.cwd = cwd,
                None => bad(self, "cwd"),
            }
        }
        if let Some(value) = &raw.args {
            match value {
                Value::Array(items)
                    if items.len() <= profiles::MAX_ARGS
                        && items.iter().all(|arg| profiles::arg_ok(arg)) =>
                {
                    profile.args = items.clone();
                }
                _ => bad(self, "args"),
            }
        }
        if let Some(value) = &raw.scheme {
            match value {
                Value::Str(text) if matches!(text.trim(), "" | "global") => {}
                Value::Str(text) => match SchemeSetting::from_config_id(text.trim()) {
                    Some(setting) => {
                        self.placeholder_notice(setting);
                        profile.scheme = Some(setting);
                    }
                    None => bad(self, "scheme"),
                },
                _ => bad(self, "scheme"),
            }
        }
        if let Some(value) = &raw.env {
            match value {
                Value::Array(items) => profile.env = self.profile_env(&name, items),
                _ => bad(self, "env"),
            }
        }
        match &raw.log_highlight {
            None => {}
            Some(Value::Str(text)) if matches!(text.trim(), "" | "global") => {}
            Some(Value::Bool(on)) => profile.log_highlight = Some(*on),
            Some(_) => bad(self, "log_highlight"),
        }
        self.out.profiles.list.push(profile);
    }

    /// The name of an entry, or `None` (with a notice) if the entry cannot be used.
    fn profile_name(&mut self, raw: &RawProfile, number: usize) -> Option<String> {
        let number = number.to_string();
        let name = match &raw.name {
            Some(Value::Str(text)) => profiles::sanitize_name(text),
            _ => None,
        };
        let Some(name) = name else {
            self.notice(fill(
                tr("Profile {number} has no valid name and was ignored."),
                &[("number", &number)],
            ));
            return None;
        };
        if profiles::is_reserved(&name) {
            self.notice(fill(tr("Profile “{name}”: this name is used by the built-in profile; the entry was ignored."), &[("name", &name)]));
            return None;
        }
        if self.out.profiles.name_taken(&name, None) {
            self.notice(fill(
                tr("Profile “{name}” appears more than once; the later one is ignored."),
                &[("name", &name)],
            ));
            return None;
        }
        Some(name)
    }

    /// The usable `KEY=VALUE` entries of a profile; the others are left out with a notice
    /// that names the variable (never its value).
    fn profile_env(&mut self, name: &str, items: &[String]) -> Vec<(String, String)> {
        let mut env: Vec<(String, String)> = Vec::new();
        for item in items {
            match profiles::parse_env_entry(item) {
                Ok((key, value)) => match env.iter().position(|(known, _)| *known == key) {
                    Some(position) => {
                        // The earlier entry of the same variable is replaced; a rewrite would not keep it.
                        self.dropped += 1;
                        env[position].1 = value;
                    }
                    None if env.len() >= profiles::MAX_ENV_VARS => {
                        self.dropped += 1;
                        self.notice(fill(
                            tr("Profile “{name}”: more than {count} variables; the rest is ignored."),
                            &[("name", name), ("count", &profiles::MAX_ENV_VARS.to_string())],
                        ));
                        break;
                    }
                    None => env.push((key, value)),
                },
                Err(problem) => {
                    self.dropped += 1;
                    let key = item
                        .split_once('=')
                        .map(|(key, _)| key.trim())
                        .filter(|key| {
                            key.len() <= 64
                                && (profiles::check_env(key, "").is_ok()
                                    || profiles::is_denied_key(key))
                        });
                    let text = match (problem, key) {
                        (profiles::EnvProblem::Denied, Some(key)) => fill(
                            tr("Profile “{name}”: the variable {key} is not allowed and was left out."),
                            &[("name", name), ("key", key)],
                        ),
                        (_, Some(key)) => fill(
                            tr("Profile “{name}”: the value of {key} is not usable and was left out."),
                            &[("name", name), ("key", key)],
                        ),
                        (_, None) => fill(
                            tr("Profile “{name}”: an environment entry is not valid (NAME=value) and was left out."),
                            &[("name", name)],
                        ),
                    };
                    self.notice(text);
                }
            }
        }
        env
    }

    /// A default profile that does not exist means the built-in one.
    fn check_default_profile(&mut self) {
        let default = &self.out.profiles.default;
        if !default.is_empty() && self.out.profiles.get(default).is_none() {
            let text = fill(
                tr("The default profile “{name}” does not exist; the built-in profile is used."),
                &[("name", default.as_str())],
            );
            self.dropped += 1;
            self.notice(text);
            self.out.profiles.default.clear();
        }
    }

    /// An entry of `[keys]`: command id → chord. The id is kept as it is (short, no control
    /// characters); the keymap reports an id that is no command and a chord it cannot use, and
    /// the settings never write them back (`Keymap::overrides` holds only known commands). An
    /// empty chord means "no shortcut".
    fn shortcut(&mut self, action: &str, name: &str, value: Value) {
        self.recognized += 1;
        let usable = |text: &str| text.chars().count() <= 64 && !text.chars().any(char::is_control);
        match value {
            Value::Str(chord) if usable(&chord) && !action.is_empty() && usable(action) => {
                if self.out.keys.len() < MAX_KEY_ENTRIES {
                    self.out.keys.insert(action.to_owned(), chord);
                } else {
                    self.dropped += 1;
                    self.notice(
                        tr("Too many shortcuts in the config file; the rest is ignored.")
                            .to_owned(),
                    );
                }
            }
            _ => {
                self.invalid(name);
                if let Some(chord) = self.base.keys.get(action) {
                    self.out.keys.insert(action.to_owned(), chord.clone());
                }
            }
        }
    }
}

/// The switch of `[extras]` named `key`, if it is one.
fn extras_flag<'a>(extras: &'a mut crate::extras::Extras, key: &str) -> Option<&'a mut bool> {
    Some(match key {
        "copy_markdown" => &mut extras.copy_markdown,
        "copy_without_prompt" => &mut extras.copy_without_prompt,
        "clean_paste" => &mut extras.clean_paste,
        "putty_mode" => &mut extras.putty_mode,
        "ctrl_click_hosts" => &mut extras.ctrl_click_hosts,
        "tab_name_from_host" => &mut extras.tab_name_from_host,
        "dim_inactive_panes" => &mut extras.dim_inactive_panes,
        "block_timestamps" => &mut extras.block_timestamps,
        "tab_progress" => &mut extras.tab_progress,
        "visual_bell" => &mut extras.visual_bell,
        "focus_follows_mouse" => &mut extras.focus_follows_mouse,
        "pane_zoom" => &mut extras.pane_zoom,
        "confirm_close_running" => &mut extras.confirm_close_running,
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

/// The file content for `settings`.
pub fn serialize(settings: &Settings) -> String {
    let mut out = format!("{}\n{}\n\n", HEADER[0], HEADER[1]);
    out.push_str(&format!("version = {SCHEMA_VERSION}\n\n"));

    out.push_str("[general]\n");
    out.push_str(&format!(
        "language = {}\n",
        quote(settings.general.language.id())
    ));
    out.push_str(&format!(
        "check_updates = {}\n",
        settings.general.check_updates
    ));
    out.push_str(&format!(
        "restore_session = {}\n",
        settings.general.restore_session
    ));
    out.push_str(&format!(
        "single_instance = {}\n",
        settings.general.single_instance
    ));
    out.push_str(&format!(
        "on_start = {}\n",
        quote(settings.general.on_start.id())
    ));
    if !settings.layouts.start.is_empty() {
        out.push_str(&format!(
            "start_layout = {}\n",
            quote(&settings.layouts.start)
        ));
    }
    out.push_str(&format!("animations = {}\n", settings.general.animations));
    out.push_str(&format!("whats_new = {}\n", settings.general.whats_new));
    out.push_str(&format!(
        "persistent_sessions = {}\n",
        settings.general.persistent_sessions
    ));
    out.push_str(&format!(
        "log_level = {}\n",
        quote(settings.general.log_level.id())
    ));
    let dialog = settings.general.settings_dialog;
    for (key, value, (min, max)) in [
        ("settings_width", dialog.width, DIALOG_SIZE_RANGE),
        ("settings_height", dialog.height, DIALOG_SIZE_RANGE),
        ("settings_x", dialog.x, DIALOG_PLACE_RANGE),
        ("settings_y", dialog.y, DIALOG_PLACE_RANGE),
    ] {
        out.push_str(&format!("{key} = {}\n", value.clamp(min, max)));
    }
    if !settings.profiles.default.is_empty() {
        out.push_str(&format!(
            "default_profile = {}\n",
            quote(&settings.profiles.default)
        ));
    }
    out.push('\n');

    out.push_str("[appearance]\n");
    out.push_str(&format!(
        "scheme = {}\n",
        quote(settings.appearance.scheme.id())
    ));
    if let Some(family) = &settings.appearance.font_family {
        out.push_str(&format!("font_family = {}\n", quote(family)));
    }
    out.push_str(&format!(
        "font_size = {}\n",
        float(clamp_font_size(settings.appearance.font_size))
    ));
    out.push_str(&format!("ligatures = {}\n", settings.appearance.ligatures));
    out.push_str(&format!(
        "ui_scale = {}\n",
        crate::theme::dim::clamp_ui_scale(settings.appearance.ui_scale)
    ));
    out.push_str(&format!(
        "background_opacity = {}\n",
        clamp_opacity(settings.appearance.background_opacity)
    ));
    if !settings.appearance.accent.is_empty() {
        out.push_str(&format!(
            "accent = {}\n",
            quote(&settings.appearance.accent)
        ));
    }
    out.push_str(&format!("blur = {}\n", settings.appearance.blur));
    out.push_str(&format!(
        "software_rendering = {}\n\n",
        settings.appearance.software_rendering
    ));

    out.push_str("[terminal]\n");
    out.push_str(&format!(
        "cursor_shape = {}\n",
        quote(settings.terminal.cursor_shape.id())
    ));
    out.push_str(&format!(
        "cursor_blink = {}\n",
        settings.terminal.cursor_blink
    ));
    out.push_str(&format!(
        "scrollback_lines = {}\n",
        settings.terminal.scrollback_lines.min(MAX_SCROLLBACK_LINES)
    ));
    out.push_str(&format!(
        "copy_on_select = {}\n",
        settings.terminal.copy_on_select
    ));
    out.push_str(&format!(
        "link_modifier = {}\n",
        quote(settings.terminal.link_modifier.id())
    ));
    out.push_str(&format!(
        "clipboard_history_minutes = {}\n",
        settings
            .terminal
            .clipboard_history_minutes
            .min(MAX_CLIPBOARD_HISTORY_MINUTES)
    ));
    out.push_str(&format!(
        "highlight_user_host = {}\n",
        settings.terminal.highlight_user_host
    ));
    out.push_str(&format!("images = {}\n", settings.terminal.images));
    out.push_str(&format!("images_ssh = {}\n", settings.terminal.images_ssh));
    out.push_str(&format!(
        "kitty_keyboard = {}\n",
        settings.terminal.kitty_keyboard
    ));
    out.push_str(&format!(
        "log_highlight = {}\n",
        settings.terminal.log_highlight
    ));
    out.push_str(&format!("mark_iocs = {}\n", settings.terminal.mark_iocs));
    out.push_str(&format!(
        "ioc_files = {}\n",
        array(&settings.terminal.ioc_files)
    ));
    out.push_str(&format!("git_info = {}\n", settings.terminal.git_info));
    out.push_str(&format!(
        "files_follow = {}\n",
        settings.terminal.files_follow
    ));
    out.push_str(&format!(
        "csv_formula_guard = {}\n",
        settings.terminal.csv_formula_guard
    ));
    out.push_str(&format!(
        "time_hover = {}\n\n",
        settings.terminal.time_hover
    ));

    out.push_str("[shell]\n");
    out.push_str(&format!("integration = {}\n\n", settings.shell.integration));

    let notifications = &settings.notifications;
    out.push_str("[notifications]\n");
    out.push_str(&format!("enabled = {}\n", notifications.enabled));
    out.push_str(&format!("desktop = {}\n", notifications.desktop));
    out.push_str(&format!(
        "finished_after_secs = {}\n",
        notifications
            .finished_after_secs
            .clamp(MIN_FINISHED_AFTER_SECS, MAX_FINISHED_AFTER_SECS)
    ));
    out.push_str(&format!("agents = {}\n", notifications.agents));
    out.push_str(&format!(
        "agent_quiet_secs = {}\n\n",
        clamp_agent_quiet_secs(notifications.agent_quiet_secs)
    ));

    out.push_str("[recording]\n");
    out.push_str(&format!("folder = {}\n", quote(&settings.recording.folder)));
    out.push_str(&format!(
        "keep_days = {}\n",
        settings.recording.keep_days.min(MAX_RECORDING_KEEP_DAYS)
    ));
    out.push_str(&format!(
        "auto_hosts = {}\n",
        quote(&settings.recording.auto_hosts)
    ));
    let redact: Vec<String> = Category::ALL
        .into_iter()
        .filter(|category| settings.recording.redact.contains(category))
        .map(|category| category.id().to_owned())
        .collect();
    out.push_str(&format!("redact = {}\n", array(&redact)));
    let patterns: Vec<String> = settings
        .recording
        .redact_patterns
        .iter()
        .filter(|pattern| redact_pattern_ok(pattern))
        .take(MAX_REDACT_PATTERNS)
        .cloned()
        .collect();
    out.push_str(&format!("redact_patterns = {}\n\n", array(&patterns)));

    out.push_str("[presentation]\n");
    let mask: Vec<String> = Category::ALL
        .into_iter()
        .filter(|category| settings.presentation.mask.contains(category))
        .map(|category| category.id().to_owned())
        .collect();
    out.push_str(&format!("mask = {}\n\n", array(&mask)));

    let editor = &settings.editor;
    out.push_str("[editor]\n");
    out.push_str(&format!("enabled = {}\n", editor.enabled));
    out.push_str(&format!("history = {}\n", quote(editor.history.id())));
    out.push_str(&format!(
        "history_max = {}\n",
        editor
            .history_max
            .clamp(EDITOR_HISTORY_RANGE.0, EDITOR_HISTORY_RANGE.1)
    ));
    out.push_str(&format!("suggestions = {}\n\n", editor.suggestions));

    let search = &settings.search;
    out.push_str("[search]\n");
    out.push_str(&format!("enabled = {}\n", search.enabled));
    out.push_str(&format!("provider = {}\n", quote(&search.provider)));
    out.push_str(&format!("model = {}\n\n", quote(&search.model)));

    let dropdown = settings.dropdown.clone().clamped();
    out.push_str("[dropdown]\n");
    out.push_str(&format!("height = {}\n", dropdown.height));
    out.push_str(&format!("width = {}\n", dropdown.width));
    out.push_str(&format!("screen = {}\n", quote(&dropdown.screen.id())));
    out.push_str(&format!("always_on_top = {}\n", dropdown.always_on_top));
    out.push_str(&format!(
        "hide_on_unfocus = {}\n\n",
        dropdown.hide_on_unfocus
    ));

    out.push_str("[plugins]\n");
    out.push_str(&format!("enabled = {}\n\n", settings.plugins.enabled));

    let sharing = settings.sharing.clone().clamped();
    out.push_str("[sharing]\n");
    out.push_str(&format!("hint_hosts = {}\n", quote(&sharing.hint_hosts)));
    out.push_str(&format!("hint_vpn = {}\n", sharing.hint_vpn));
    out.push_str(&format!("guest_minutes = {}\n", sharing.guest_minutes));
    out.push_str(&format!("idle_minutes = {}\n\n", sharing.idle_minutes));

    let secrets = settings.secrets.clone().clamped();
    out.push_str("[secrets]\n");
    out.push_str(&format!(
        "lock_after_minutes = {}\n",
        secrets.lock_after_minutes
    ));
    out.push_str(&format!(
        "lock_on_screen_lock = {}\n",
        secrets.lock_on_screen_lock
    ));
    out.push_str(&format!(
        "max_unlocked_hours = \"{}\"\n",
        secrets.max_unlocked_hours
    ));
    out.push_str(&format!("lock_notice = {}\n", secrets.lock_notice));
    out.push_str(&format!("pending_minutes = {}\n", secrets.pending_minutes));
    out.push_str(&format!(
        "quick_unlock = \"{}\"\n",
        secrets.quick_unlock.id()
    ));
    out.push_str(&format!(
        "quick_unlock_minutes = {}\n",
        secrets.quick_unlock_minutes
    ));
    out.push_str(&format!(
        "clipboard_clear_seconds = {}\n",
        secrets.clipboard_clear_seconds
    ));
    out.push_str(&format!("rotation_days = {}\n", secrets.rotation_days));
    out.push_str(&format!(
        "script_access = \"{}\"\n",
        secrets.script_access.id()
    ));
    out.push_str(&format!("backup_dir = {}\n", quote(&secrets.backup_dir)));
    out.push_str(&format!("backup_weekly = {}\n", secrets.backup_weekly));
    out.push_str(&format!(
        "table_columns = {}\n",
        array(&secrets.table_columns)
    ));
    out.push_str(&format!("kdbx_files = {}\n\n", array(&secrets.kdbx_files)));
    let checks = &settings.checks;
    out.push_str("[checks]\n");
    out.push_str(&format!("hosts = {}\n", quote(&checks.hosts)));
    out.push_str(&format!("lists = {}\n", quote(&checks.lists)));
    out.push_str(&format!("interval_minutes = {}\n", checks.interval_minutes));
    out.push_str(&format!("off = {}\n", array(&checks.off)));
    out.push_str(&format!("state_mode = \"{}\"\n", checks.state_mode.id()));
    out.push_str(&format!("state_hosts = {}\n", quote(&checks.state_hosts)));
    out.push_str(&format!("state_checks = {}\n", array(&checks.state_checks)));
    out.push_str(&format!("state_fs = {}\n\n", checks.state_fs));
    let preview = &settings.preview;
    out.push_str("[preview]\n");
    out.push_str(&format!("max_size_mib = {}\n", preview.max_size_mib));
    out.push_str(&format!("follow = {}\n", preview.follow));
    out.push_str(&format!("wrap = {}\n\n", preview.wrap));

    let hidden: Vec<String> = settings
        .menu
        .hidden
        .iter()
        .filter(|id| menu_id_ok(id))
        .take(MAX_MENU_HIDDEN)
        .cloned()
        .collect();
    out.push_str("[agent]\n");
    out.push_str(&format!("place = {}\n", quote(settings.agent.place.id())));
    out.push_str(&format!("autonomous = {}\n", settings.agent.autonomous));
    out.push_str(&format!("hints = {}\n", settings.agent.hints));
    out.push_str(&format!("reach = {}\n", quote(settings.agent.reach.id())));
    let plugins: Vec<String> = settings
        .agent
        .plugins
        .iter()
        .filter(|id| crate::plugin::manifest::valid_plugin_id(id))
        .take(MAX_AGENT_PLUGINS)
        .cloned()
        .collect();
    out.push_str(&format!("plugins = {}\n", array(&plugins)));
    out.push_str(&format!(
        "keep_history = {}\n\n",
        quote(settings.agent.keep_history.id())
    ));
    out.push_str("[menu]\n");
    out.push_str(&format!("hidden = {}\n\n", array(&hidden)));

    let meter = settings.meter.clone().clamped();
    out.push_str("[meter]\n");
    out.push_str(&format!("enabled = {}\n", meter.enabled));
    out.push_str(&format!("interval_ms = {}\n", meter.interval_ms));
    out.push_str(&format!("items = {}\n", array(&meter.items)));
    out.push_str(&format!("clock = {}\n", quote(meter.clock.id())));
    out.push_str(&format!(
        "vpn_interfaces = {}\n",
        array(&meter.vpn_interfaces)
    ));
    out.push_str(&format!("vpn_by_type = {}\n", meter.vpn_by_type));
    let vpn_names: Vec<String> = meter
        .vpn_names
        .iter()
        .map(|entry| format!("{}={}", entry.pattern, entry.name))
        .collect();
    out.push_str(&format!("vpn_names = {}\n", array(&vpn_names)));
    out.push_str(&format!(
        "net_interfaces = {}\n",
        array(&meter.net_interfaces)
    ));
    out.push_str(&format!("disk_device = {}\n", quote(&meter.disk_device)));
    out.push_str(&format!("mount = {}\n", quote(&meter.mount)));
    out.push_str(&format!("temp_sensor = {}\n", quote(&meter.temp_sensor)));
    out.push_str(&format!("gpu_card = {}\n", quote(&meter.gpu_card)));
    let thresholds: Vec<String> = meter
        .thresholds
        .iter()
        .map(|(id, warn, crit)| format!("{id}={},{}", float(*warn), float(*crit)))
        .collect();
    out.push_str(&format!("thresholds = {}\n", array(&thresholds)));
    out.push_str(&format!(
        "hidden_plugins = {}\n\n",
        array(&meter.hidden_plugins)
    ));

    let hosts = &settings.hosts;
    out.push_str("[hosts]\n");
    out.push_str(&format!("ssh_config = {}\n", hosts.ssh_config));
    out.push_str(&format!("lists = {}\n", hosts.lists));
    out.push_str(&format!("history = {}\n", hosts.history));
    out.push_str(&format!("teleport = {}\n", hosts.teleport));
    out.push_str(&format!(
        "per_tab = {}\n",
        hosts.per_tab.clamp(MIN_HOSTS_PER_TAB, MAX_HOSTS_PER_TAB)
    ));
    out.push_str(&format!("layout = {}\n", quote(hosts.layout.id())));
    out.push_str(&format!(
        "keep_ended_connections = {}\n",
        hosts.keep_ended_connections
    ));
    // Shared ssh connections
    out += &format!("share_connections = {}\n", hosts.share_connections);
    out += &format!(
        "share_keep_seconds = {}\n",
        hosts
            .share_keep_seconds
            .clamp(MIN_SHARE_KEEP_SECONDS, MAX_SHARE_KEEP_SECONDS)
    );
    out += &format!("share_except = {}\n", quote(&hosts.share_except));
    out += &format!("auto_check = {}\n\n", hosts.auto_check);

    let broadcast = &settings.broadcast;
    out.push_str("[broadcast]\n");
    out.push_str(&format!("groups_default = {}\n", broadcast.groups_default));
    out.push_str(&format!(
        "live_pattern = {}\n",
        quote(&broadcast.live_pattern)
    ));
    let commands =
        &broadcast.confirm_commands[..broadcast.confirm_commands.len().min(MAX_CONFIRM_COMMANDS)];
    out.push_str(&format!("confirm_commands = {}\n", array(commands)));
    out.push_str(&format!("history_file = {}\n", broadcast.history_file));
    out.push_str(&format!(
        "compare_outputs = {}\n",
        broadcast.compare_outputs
    ));

    let extras = &settings.extras;
    out.push_str("\n[extras]\n");
    for (key, on) in [
        ("copy_markdown", extras.copy_markdown),
        ("copy_without_prompt", extras.copy_without_prompt),
        ("clean_paste", extras.clean_paste),
        ("putty_mode", extras.putty_mode),
        ("ctrl_click_hosts", extras.ctrl_click_hosts),
    ] {
        out.push_str(&format!("{key} = {on}\n"));
    }
    out.push_str(&format!(
        "word_boundaries = {}\n",
        quote(extras.word_boundaries.id())
    ));
    let separators = if crate::extras::valid_separators(&extras.word_separators) {
        extras.word_separators.as_str()
    } else {
        ""
    };
    out.push_str(&format!("word_separators = {}\n", quote(separators)));
    out.push_str(&format!(
        "tab_name_from_host = {}\n",
        extras.tab_name_from_host
    ));
    out.push_str(&format!(
        "dim_inactive_panes = {}\n",
        extras.dim_inactive_panes
    ));
    out.push_str(&format!(
        "dim_strength = {}\n",
        extras
            .dim_strength
            .clamp(crate::extras::DIM_MIN, crate::extras::DIM_MAX)
    ));
    for (key, on) in [
        ("block_timestamps", extras.block_timestamps),
        ("tab_progress", extras.tab_progress),
        ("visual_bell", extras.visual_bell),
        ("focus_follows_mouse", extras.focus_follows_mouse),
        ("pane_zoom", extras.pane_zoom),
        ("confirm_close_running", extras.confirm_close_running),
    ] {
        out.push_str(&format!("{key} = {on}\n"));
    }

    if !settings.keys.is_empty() {
        out.push_str("\n[keys]\n");
        for (action, chord) in &settings.keys {
            let action = if is_bare_key(action) {
                action.clone()
            } else {
                quote(action)
            };
            out.push_str(&format!("{action} = {}\n", quote(chord)));
        }
    }
    for profile in settings.profiles.list.iter().take(profiles::MAX_PROFILES) {
        out.push_str("\n[[profile]]\n");
        out.push_str(&format!("name = {}\n", quote(&profile.name)));
        out.push_str(&format!("shell = {}\n", quote(&profile.shell)));
        out.push_str(&format!("args = {}\n", array(&profile.args)));
        out.push_str(&format!("cwd = {}\n", quote(&profile.cwd)));
        let scheme = profile.scheme.map_or("global", SchemeSetting::id);
        out.push_str(&format!("scheme = {}\n", quote(scheme)));
        let env: Vec<String> = profile
            .env
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect();
        out.push_str(&format!("env = {}\n", array(&env)));
        if let Some(on) = profile.log_highlight {
            out.push_str(&format!("log_highlight = {on}\n"));
        }
    }
    out
}

/// An own redaction pattern that can be kept: one line of at most `rules::MAX_PATTERN_CHARS`
/// characters without hidden characters (whether it compiles is checked where it is used).
pub(crate) fn redact_pattern_ok(pattern: &str) -> bool {
    !pattern.trim().is_empty()
        && pattern.chars().count() <= crate::rules::MAX_PATTERN_CHARS
        && !pattern.chars().any(crate::cleantext::is_hidden)
}

/// A short text without control characters (font names, patterns, commands).
pub(crate) fn usable_text(text: &str) -> bool {
    text.chars().count() <= MAX_TEXT_LEN && !text.chars().any(char::is_control)
}

/// An array of strings, one item per line (`[]` when empty).
pub(crate) fn array(items: &[String]) -> String {
    if items.is_empty() {
        return "[]".to_owned();
    }
    let mut out = String::from("[\n");
    for item in items {
        out.push_str(&format!("    {},\n", quote(item)));
    }
    out.push(']');
    out
}

/// A float that is read back as a float (always with a decimal point).
pub(crate) fn float(value: f32) -> String {
    let text = value.to_string();
    if text.contains(['.', 'e', 'E']) {
        text
    } else {
        format!("{text}.0")
    }
}

/// A key as written: bare when it can be, else quoted.
pub(crate) fn key_text(key: &str) -> String {
    let bare = !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if bare {
        key.to_owned()
    } else {
        quote(key)
    }
}

/// A value as written (read back as the same value).
pub(crate) fn value_text(value: &Value) -> String {
    match value {
        Value::Str(text) => quote(text),
        Value::Bool(flag) => flag.to_string(),
        Value::Int(number) => number.to_string(),
        Value::Float(number) => float(*number),
        Value::Array(items) => array(items),
    }
}

/// A basic TOML string (for config.toml, snippets.toml and hosts.toml).
pub(crate) fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ---------------------------------------------------------------------------
// Portable settings (export and import, see `transfer/`)
// ---------------------------------------------------------------------------

/// Keys of config.toml that belong to this machine or its desktop: never exported, never
/// imported. `"profile.env"` stands for the `env` key of every `[[profile]]` (it may hold
/// tokens). A new key is portable unless it is listed here. Each comes with how its value is
/// copied from one `Settings` (the second) to another (see [`with_device_values`]).
pub const DEVICE_KEYS: &[(&str, CopyValue)] = &[
    // Paths of this machine's files.
    ("terminal.ioc_files", |to, from| {
        to.terminal.ioc_files.clone_from(&from.terminal.ioc_files);
    }),
    ("general.log_level", |to, from| {
        to.general.log_level = from.general.log_level;
    }),
    // The settings dialog's size and place fit this machine's screen.
    ("general.settings_width", |to, from| {
        to.general.settings_dialog.width = from.general.settings_dialog.width;
    }),
    ("general.settings_height", |to, from| {
        to.general.settings_dialog.height = from.general.settings_dialog.height;
    }),
    ("general.settings_x", |to, from| {
        to.general.settings_dialog.x = from.general.settings_dialog.x;
    }),
    ("general.settings_y", |to, from| {
        to.general.settings_dialog.y = from.general.settings_dialog.y;
    }),
    ("appearance.font_size", |to, from| {
        to.appearance.font_size = from.appearance.font_size;
    }),
    ("appearance.ui_scale", |to, from| {
        to.appearance.ui_scale = from.appearance.ui_scale;
    }),
    ("appearance.blur", |to, from| {
        to.appearance.blur = from.appearance.blur;
    }),
    ("appearance.software_rendering", |to, from| {
        to.appearance.software_rendering = from.appearance.software_rendering;
    }),
    // Where this computer's weekly vault backup goes: a settings file from elsewhere must not
    // start copies of the vault into a folder it names.
    ("secrets.backup_dir", |to, from| {
        to.secrets.backup_dir.clone_from(&from.secrets.backup_dir);
    }),
    ("secrets.backup_weekly", |to, from| {
        to.secrets.backup_weekly = from.secrets.backup_weekly;
    }),
    ("recording.folder", |to, from| {
        to.recording.folder.clone_from(&from.recording.folder);
    }),
    ("dropdown.screen", |to, from| {
        to.dropdown.screen = from.dropdown.screen;
    }),
    ("meter.vpn_interfaces", |to, from| {
        to.meter
            .vpn_interfaces
            .clone_from(&from.meter.vpn_interfaces);
    }),
    ("meter.vpn_names", |to, from| {
        to.meter.vpn_names.clone_from(&from.meter.vpn_names);
    }),
    ("meter.net_interfaces", |to, from| {
        to.meter
            .net_interfaces
            .clone_from(&from.meter.net_interfaces);
    }),
    ("meter.disk_device", |to, from| {
        to.meter.disk_device.clone_from(&from.meter.disk_device);
    }),
    ("meter.mount", |to, from| {
        to.meter.mount.clone_from(&from.meter.mount);
    }),
    ("meter.temp_sensor", |to, from| {
        to.meter.temp_sensor.clone_from(&from.meter.temp_sensor);
    }),
    ("meter.gpu_card", |to, from| {
        to.meter.gpu_card.clone_from(&from.meter.gpu_card);
    }),
    ("profile.env", |to, from| {
        for profile in &mut to.profiles.list {
            profile.env = from
                .profiles
                .get(&profile.name)
                .map(|known| known.env.clone())
                .unwrap_or_default();
        }
    }),
];

/// Copies the value of one setting from the second `Settings` to the first.
pub type CopyValue = fn(&mut Settings, &Settings);

/// Whether `name` (as in [`DEVICE_KEYS`]) is a setting of this device.
pub fn is_device_key(name: &str) -> bool {
    DEVICE_KEYS.iter().any(|(key, _)| *key == name)
}

/// Walks the lines of a config text and calls `visit(setting, lines)` for each line or array:
/// `setting` is `Some((name, value))` for a setting, with `name` as in [`DEVICE_KEYS`]
/// (`section.key`, `profile.key` inside a `[[profile]]` entry, `key` at the top), else `None`
/// (headers, comments, blank lines, lines that are not understood); `lines` are the lines it
/// takes (more than one for an array over several lines).
fn walk<'a>(text: &'a str, mut visit: impl FnMut(Option<(&str, &Value)>, &[&'a str])) {
    let mut section = String::new();
    each_line(text, |_, line, taken| {
        let pair = match line {
            Some(Line::Table(name) | Line::TableArray(name)) => {
                section = name;
                None
            }
            Some(Line::Pair(key, value)) => Some((key, value)),
            // `each_line` turns `ArrayStart` into a pair (or `None`).
            Some(Line::Blank | Line::ArrayStart(..)) => None,
            None => {
                if is_header_line(taken[0]) {
                    // An unknown table: no key after it matches a known name.
                    section = "\0".to_owned();
                }
                None
            }
        };
        let name = pair.as_ref().map(|(key, _)| {
            if section.is_empty() {
                key.clone()
            } else {
                format!("{section}.{key}")
            }
        });
        let setting = name.as_deref().zip(pair.as_ref().map(|(_, value)| value));
        visit(setting, taken);
    });
}

/// The settings of a config text as `(name, value)` in file order, named as in
/// [`DEVICE_KEYS`]. Lines that are not understood are left out.
pub(crate) fn entries(text: &str) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    walk(text, |setting, _| {
        if let Some((name, value)) = setting {
            out.push((name.to_owned(), value.clone()));
        }
    });
    out
}

/// `text` without the settings of [`DEVICE_KEYS`] (arrays over several lines included); every
/// other line stays as it is. A foreign file may hold them, so the import strips them too.
pub fn strip_device_keys(text: &str) -> String {
    strip_keys(text, is_device_key)
}

/// `text` without the settings whose name (as in [`DEVICE_KEYS`]) `drop` says yes to.
pub(crate) fn strip_keys(text: &str, drop: impl Fn(&str) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    walk(text, |setting, lines| {
        if setting.is_some_and(|(name, _)| drop(name)) {
            return;
        }
        for line in lines {
            out.push_str(line);
            out.push('\n');
        }
    });
    out
}

/// `serialize(settings)` without the [`DEVICE_KEYS`] (the export).
pub fn serialize_portable(settings: &Settings) -> String {
    strip_device_keys(&serialize(settings))
}

/// Reads an exported config text over `base`: the [`DEVICE_KEYS`] are stripped first and keep
/// the values of `base`, like every other key the text does not have, and an invalid value
/// falls back to that of `base`. Profiles and shortcuts are only those of the text; the three
/// keys Patina writes only when they are set (`general.start_layout`,
/// `general.default_profile`, `appearance.font_family`) mean "not set" when missing. Snippets
/// and layouts (not part of config.toml) are those of `base`.
pub fn parse_over(text: &str, base: &Settings) -> LoadReport {
    let mut start = base.clone();
    start.profiles.list.clear();
    start.profiles.default.clear();
    start.keys.clear();
    start.appearance.font_family = None;
    start.layouts.start.clear();
    parse_from(&strip_device_keys(text), base, start).report
}

/// `base` with the keys of `text` applied, everything else as it is (the settings dialog's
/// "Reset" writes one key with its default value). An invalid value keeps that of `base`.
pub(crate) fn apply_keys(text: &str, base: &Settings) -> Settings {
    parse_from(text, base, base.clone()).report.settings
}

/// Puts back the values of `running` that the settings `read` from a changed file would loosen:
/// whoever edits `config.toml` behind the running Patina's back (a script in a pane, a program
/// of the user) may make the vault and the AI agent stricter, never looser; that takes the
/// settings page (with the vault unlocked for the level for scripts) or a restart. `true`:
/// something was put back.
pub fn keep_tighter(read: &mut Settings, running: &Settings) -> bool {
    use crate::modules::ai::rights::{AgentReach, KeepHistory};
    use crate::modules::secrets::session::QuickMode;
    let (new, old) = (&mut read.secrets, &running.secrets);
    let mut held = false;
    let mut hold = |loosened: bool| {
        held |= loosened;
        loosened
    };
    if hold(new.script_access < old.script_access) {
        new.script_access = old.script_access;
    }
    if hold(new.lock_after_minutes > old.lock_after_minutes) {
        new.lock_after_minutes = old.lock_after_minutes;
    }
    if hold(old.lock_on_screen_lock && !new.lock_on_screen_lock) {
        new.lock_on_screen_lock = true;
    }
    if hold(new.max_unlocked_hours > old.max_unlocked_hours) {
        new.max_unlocked_hours = old.max_unlocked_hours;
    }
    if hold(new.pending_minutes > old.pending_minutes) {
        new.pending_minutes = old.pending_minutes;
    }
    // Off, then only the TPM, then the keyring too.
    let rank = |mode: QuickMode| match mode {
        QuickMode::Off => 0,
        QuickMode::Tpm => 1,
        QuickMode::Keyring => 2,
    };
    if hold(rank(new.quick_unlock) > rank(old.quick_unlock)) {
        new.quick_unlock = old.quick_unlock;
    }
    if hold(new.quick_unlock_minutes > old.quick_unlock_minutes) {
        new.quick_unlock_minutes = old.quick_unlock_minutes;
    }
    // 0 is "never": the loosest.
    let wait = |seconds: u32| if seconds == 0 { u32::MAX } else { seconds };
    if hold(wait(new.clipboard_clear_seconds) > wait(old.clipboard_clear_seconds)) {
        new.clipboard_clear_seconds = old.clipboard_clear_seconds;
    }
    // A copy of the vault goes where the running settings say, not where a file says.
    if hold(new.backup_weekly && (new.backup_dir != old.backup_dir || !old.backup_weekly)) {
        new.backup_dir.clone_from(&old.backup_dir);
        new.backup_weekly = old.backup_weekly;
    }
    let (new, old) = (&mut read.agent, &running.agent);
    if hold(new.autonomous && !old.autonomous) {
        new.autonomous = false;
    }
    if hold(new.hints && !old.hints) {
        new.hints = false;
    }
    if hold(new.reach == AgentReach::All && old.reach == AgentReach::One) {
        new.reach = AgentReach::One;
    }
    let keep = |mode: KeepHistory| match mode {
        KeepHistory::Off => 0,
        KeepHistory::Ask => 1,
        KeepHistory::Case => 2,
    };
    if hold(keep(new.keep_history) > keep(old.keep_history)) {
        new.keep_history = old.keep_history;
    }
    if hold(new.plugins.iter().any(|id| !old.plugins.contains(id))) {
        new.plugins.retain(|id| old.plugins.contains(id));
    }
    held
}

/// `target` with the values of the [`DEVICE_KEYS`] of `from`; each profile of `target` gets
/// the environment of the profile of `from` with the same name (none if `from` has no such
/// profile).
pub fn with_device_values(mut target: Settings, from: &Settings) -> Settings {
    for (_, copy) in DEVICE_KEYS {
        copy(&mut target, from);
    }
    target
}

// Protecting a file Patina did not fully understand
//
// Before a save replaces a config file whose content Patina could not fully
// take in (not readable as UTF-8, over the size limit, lines it cannot parse,
// unknown sections or settings, duplicates, a newer schema version, comments
// of the user's own), that file
// is first copied to `config.toml.bak` (mode 600, written atomically); then the
// save goes ahead and a notice names the backup. Saves are not refused instead:
// zoom and the settings dialog save on their own, and changes that silently do
// not persist would surprise the user too, while the backup keeps every byte.
//
// The check looks at the file on disk at the moment of the save, not at what
// was read at startup or on the last reload: what must not get lost is exactly
// what is about to be replaced. That also covers edits made since the last poll
// and a second Patina window that already rewrote the file.
//
// Rule for the backup file: a backup that this process wrote is never
// overwritten with different content. If the file needs a backup a second time
// in the same run while that backup still exists, the save is refused with a
// notice; nothing is lost, and fixing the file or moving the backup away lets
// saves go through again. A backup left over from an earlier run is replaced.

/// Backup files written by this process (see above).
#[derive(Debug, Default)]
pub struct Backups {
    written: Vec<PathBuf>,
}

impl Backups {
    pub const fn new() -> Self {
        Self {
            written: Vec::new(),
        }
    }
}

/// Whether `text` has comments of the user's own, which a rewrite as `written` drops: it has more
/// `#` than `written`, not counting Patina's own `header` lines. A `#` inside a value is in both
/// texts (values are written back as they were read); one that starts a comment only in `text`.
pub(crate) fn has_own_comments(text: &str, written: &str, header: &[&str]) -> bool {
    let count = |text: &str| -> usize {
        text.lines()
            .filter(|line| !header.contains(&line.trim()))
            .map(|line| line.matches('#').count())
            .sum()
    };
    count(text) > count(written)
}

/// What a successful `save` did.
#[derive(Debug, PartialEq)]
pub enum Saved {
    Written,
    /// The replaced file had content Patina could not keep; it is preserved at this path.
    BackedUp(PathBuf),
    /// The replaced file had an older format; it is kept at this path (see `formats.rs`).
    Migrated(PathBuf),
}

#[derive(Debug)]
pub enum SaveError {
    Io(io::Error),
    /// The file needs a backup, but this path already holds a different backup from this run.
    BackupInUse(PathBuf),
    /// The file has an older format, and all names of its migration backup are taken (see
    /// `formats::migration_backup`).
    MigrationBackupsFull,
}

impl From<io::Error> for SaveError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

/// The file a save was for; the notices name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SavedFile {
    Config,
    Snippets,
    Layouts,
    Rules,
    Tunnels,
    Workspaces,
}

impl SavedFile {
    /// The format kind of the file.
    pub fn kind(self) -> crate::formats::Kind {
        match self {
            Self::Config => crate::formats::Kind::Config,
            Self::Snippets => crate::formats::Kind::Snippets,
            Self::Layouts => crate::formats::Kind::Layouts,
            Self::Rules => crate::formats::Kind::Rules,
            Self::Tunnels => crate::formats::Kind::Tunnels,
            Self::Workspaces => crate::formats::Kind::Workspaces,
        }
    }
}

impl Saved {
    /// The notice to show, if any (already translated).
    pub fn notice(&self, file: SavedFile) -> Option<String> {
        match self {
            Self::Written => None,
            Self::Migrated(backup) => Some(crate::formats::migrated_notice(file.kind(), backup)),
            Self::BackedUp(backup) => Some(fill(
                match file {
                    SavedFile::Config => tr("The config file had content Patina could not keep; the previous version was saved as {path}."),
                    SavedFile::Snippets => tr("The snippets file had content Patina could not keep; the previous version was saved as {path}."),
                    SavedFile::Layouts => tr("The layouts file had content Patina could not keep; the previous version was saved as {path}."),
                    SavedFile::Rules => tr("The rules file had content Patina could not keep; the previous version was saved as {path}."),
                    SavedFile::Tunnels => tr("The tunnels file had content Patina could not keep; the previous version was saved as {path}."),
                    SavedFile::Workspaces => tr("The workspaces file had content Patina could not keep; the previous version was saved as {path}."),
                },
                &[("path", &backup.display().to_string())],
            )),
        }
    }
}

impl SaveError {
    /// The notice to show (already translated).
    pub fn notice(&self, file: SavedFile) -> String {
        match (self, file) {
            (Self::Io(err), SavedFile::Config) => fill(tr("Settings could not be saved: {error}"), &[("error", &err.to_string())]),
            (Self::Io(err), SavedFile::Snippets) => fill(tr("Snippets could not be saved: {error}"), &[("error", &err.to_string())]),
            (Self::Io(err), SavedFile::Layouts) => fill(tr("Layouts could not be saved: {error}"), &[("error", &err.to_string())]),
            (Self::Io(err), SavedFile::Rules) => fill(tr("Rules could not be saved: {error}"), &[("error", &err.to_string())]),
            (Self::Io(err), SavedFile::Tunnels) => fill(tr("Tunnels could not be saved: {error}"), &[("error", &err.to_string())]),
            (Self::Io(err), SavedFile::Workspaces) => fill(tr("Workspaces could not be saved: {error}"), &[("error", &err.to_string())]),
            (Self::BackupInUse(backup), SavedFile::Config) => fill(
                tr("Settings were not saved: the config file has content Patina could not keep, and {path} already holds an earlier backup. Fix the file or move the backup away."),
                &[("path", &backup.display().to_string())],
            ),
            (Self::BackupInUse(backup), SavedFile::Snippets) => fill(
                tr("Snippets were not saved: the snippets file has content Patina could not keep, and {path} already holds an earlier backup. Fix the file or move the backup away."),
                &[("path", &backup.display().to_string())],
            ),
            (Self::BackupInUse(backup), SavedFile::Layouts) => fill(
                tr("Layouts were not saved: the layouts file has content Patina could not keep, and {path} already holds an earlier backup. Fix the file or move the backup away."),
                &[("path", &backup.display().to_string())],
            ),
            (Self::BackupInUse(backup), SavedFile::Rules) => fill(
                tr("Rules were not saved: the rules file has content Patina could not keep, and {path} already holds an earlier backup. Fix the file or move the backup away."),
                &[("path", &backup.display().to_string())],
            ),
            (Self::BackupInUse(backup), SavedFile::Tunnels) => fill(
                tr("Tunnels were not saved: the tunnels file has content Patina could not keep, and {path} already holds an earlier backup. Fix the file or move the backup away."),
                &[("path", &backup.display().to_string())],
            ),
            (Self::BackupInUse(backup), SavedFile::Workspaces) => fill(
                tr("Workspaces were not saved: the workspaces file has content Patina could not keep, and {path} already holds an earlier backup. Fix the file or move the backup away."),
                &[("path", &backup.display().to_string())],
            ),
            (Self::MigrationBackupsFull, file) => Self::Io(io::Error::other(
                crate::formats::backups_full_reason(),
            ))
            .notice(file),
        }
    }

    /// Why the save failed, for the log: the kind of error, no paths or texts of the system.
    pub fn log_reason(&self) -> String {
        match self {
            Self::Io(err) => format!("{:?}", err.kind()),
            Self::BackupInUse(_) => "an earlier backup is in the way".to_owned(),
            Self::MigrationBackupsFull => "the migration backups are all taken".to_owned(),
        }
    }
}

/// `config.toml` → `config.toml.bak` next to it.
pub fn backup_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map_or_else(|| "config.toml".into(), std::ffi::OsStr::to_os_string);
    name.push(".bak");
    path.with_file_name(name)
}

/// The comment lines at the top of the file as Patina writes it.
const HEADER: [&str; 2] = [
    "# Patina settings. Changes made here take effect while Patina is running.",
    "# Invalid values are ignored and replaced by their defaults.",
];

/// Saves the settings; first backs up a file that would lose content (see above), which
/// includes comments of the user's own: the rewrite keeps only Patina's own.
pub fn save(path: &Path, settings: &Settings, backups: &mut Backups) -> Result<Saved, SaveError> {
    // `settings.toml` first: when its backup is refused nothing of the save is done.
    let own = crate::settings_app::file::write(path, settings, backups)?;
    let saved = save_protected(
        path,
        crate::formats::Kind::Config,
        backups,
        MAX_FILE_BYTES,
        |text| {
            let parsed = parse_onto(text, &Settings::default());
            parsed.dropped > 0
                || has_own_comments(text, &serialize(&parsed.report.settings), &HEADER)
        },
        |file| file.write_all(config_text(settings).as_bytes()),
    )?;
    // One notice: the config file's, else the one of `settings.toml`.
    Ok(match saved {
        Saved::Written => own,
        other => other,
    })
}

/// The text of the config file for `settings`: everything but the plain values, which go to
/// `settings.toml` (see `settings_app::file`).
fn config_text(settings: &Settings) -> String {
    crate::settings_app::file::without_plain(&serialize(settings))
}

/// The protected save of every file Patina rewrites (see above): `loses` says whether a file's
/// text has content that the rewrite `write` would drop. A file of an older format of `kind` is
/// first copied to its migration backup (see `formats::migration_backup`); a file that cannot be
/// read as text within `limit` is never migrated, only backed up as above.
pub(crate) fn save_protected(
    path: &Path,
    kind: crate::formats::Kind,
    backups: &mut Backups,
    limit: u64,
    loses: impl Fn(&str) -> bool,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> Result<Saved, SaveError> {
    let old = match read_capped_to(path, limit) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        other => Some(other?),
    };
    let text = old
        .as_deref()
        .filter(|bytes| bytes.len() as u64 <= limit)
        .and_then(|bytes| std::str::from_utf8(bytes).ok());
    let mut saved = Saved::Written;
    if let (Some(text), Some(bytes)) = (text, old.as_deref()) {
        if let Some(version) = crate::formats::needs_migration(kind, text) {
            saved = Saved::Migrated(crate::formats::migration_backup(path, version, bytes)?);
        }
    }
    let lossy = match (&old, text) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some(_), Some(text)) => loses(text),
    };
    if lossy {
        let backup = backup_path(path);
        let identical = same_content(path, &backup)?;
        if !identical {
            if backups.written.contains(&backup) && fs::symlink_metadata(&backup).is_ok() {
                return Err(SaveError::BackupInUse(backup));
            }
            let mut source =
                open_regular(path, 0)?.ok_or_else(|| io::Error::other(tr("not a regular file")))?;
            write_atomic(&backup, |out| io::copy(&mut source, out).map(drop))?;
        }
        if !backups.written.contains(&backup) {
            backups.written.push(backup.clone());
        }
        saved = Saved::BackedUp(backup);
    }
    write_atomic(path, write)?;
    Ok(saved)
}

/// What reading a list file (snippets, layouts) could not use, counted. Never a name or a text.
#[derive(Debug, PartialEq)]
pub(crate) struct FileReport<F> {
    /// Lines that could not be understood.
    pub syntax_errors: usize,
    /// Entries left out, by what was wrong.
    pub faults: BTreeMap<F, usize>,
    /// Entries left out because the list was full.
    pub over_limit: usize,
    /// Unknown sections and keys (ignored).
    pub unknown: usize,
    /// Entries seen, usable or not.
    pub entries: usize,
    /// The format version of a file from a newer Patina (see `formats.rs`).
    pub newer: Option<i64>,
    /// Whether the top-level version line was read (a second one is unknown).
    pub version_seen: bool,
}

impl<F> Default for FileReport<F> {
    fn default() -> Self {
        Self {
            syntax_errors: 0,
            faults: BTreeMap::new(),
            over_limit: 0,
            unknown: 0,
            entries: 0,
            newer: None,
            version_seen: false,
        }
    }
}

impl<F> FileReport<F> {
    /// The top-level version `value` of a `kind` file: a newer one is noted, one that is no
    /// version (or a second version line) counts as an unknown key.
    pub fn version(&mut self, kind: crate::formats::Kind, value: &Value) {
        if self.version_seen {
            self.unknown += 1;
            return;
        }
        self.version_seen = true;
        match value {
            Value::Int(number) => match crate::formats::check(kind, *number) {
                crate::formats::Check::Ok(_) => {}
                crate::formats::Check::Newer(number) => self.newer = Some(number),
                crate::formats::Check::Invalid => self.unknown += 1,
            },
            _ => self.unknown += 1,
        }
    }
}

/// The translated notice templates of one list file (see [`FileReport::notices`]).
pub(crate) struct ReportTexts {
    /// Lines not understood (`{count}`).
    pub syntax: &'static str,
    /// Unknown sections or settings (`{count}`).
    pub unknown: &'static str,
    /// Entries left out (`{count}`, `{reasons}`).
    pub faults: &'static str,
    /// More entries than the list holds (`{count}`: `max`).
    pub over_limit: &'static str,
    /// How many entries the list holds.
    pub max: usize,
    /// The file (named in the notice about a newer format).
    pub kind: crate::formats::Kind,
}

impl<F: Ord + Copy> FileReport<F> {
    /// Whether rewriting the file would drop anything it holds.
    pub fn lossy(&self) -> bool {
        self.syntax_errors > 0
            || self.unknown > 0
            || self.over_limit > 0
            || !self.faults.is_empty()
            || self.newer.is_some()
    }

    /// How many entries were left out.
    pub fn dropped(&self) -> usize {
        self.faults.values().sum::<usize>() + self.over_limit
    }

    /// The hints for the user (translated through `texts`); empty for a clean file.
    pub fn notices(&self, texts: &ReportTexts, reason: fn(F) -> &'static str) -> Vec<String> {
        let mut notices = Vec::new();
        if let Some(version) = self.newer {
            notices.push(crate::formats::newer_notice(texts.kind, version));
        }
        if self.syntax_errors > 0 {
            notices.push(fill(
                texts.syntax,
                &[("count", &self.syntax_errors.to_string())],
            ));
        }
        if self.unknown > 0 {
            notices.push(fill(texts.unknown, &[("count", &self.unknown.to_string())]));
        }
        let faulty: usize = self.faults.values().sum();
        if faulty > 0 {
            let reasons: Vec<&str> = self.faults.keys().map(|fault| reason(*fault)).collect();
            notices.push(fill(
                texts.faults,
                &[
                    ("count", &faulty.to_string()),
                    ("reasons", &reasons.join(", ")),
                ],
            ));
        }
        if self.over_limit > 0 {
            notices.push(fill(texts.over_limit, &[("count", &texts.max.to_string())]));
        }
        notices
    }

    /// A line for the log about the `file` file: counts only.
    pub fn log_line(&self, file: &str) -> String {
        format!(
            "{file} file: {} entries ignored, {} lines not understood, {} unknown",
            self.dropped(),
            self.syntax_errors,
            self.unknown
        )
    }
}

/// Reads at most `MAX_FILE_BYTES + 1` bytes (one more than allowed, to detect oversized files).
pub(crate) fn read_capped(path: &Path) -> io::Result<Vec<u8>> {
    read_capped_to(path, MAX_FILE_BYTES)
}

/// Reads at most `limit + 1` bytes of a regular file. Anything else is an error, without waiting
/// for it: a FIFO would block the opening (and the UI thread) until a writer comes, a device might
/// never end. The file is opened without blocking and checked through the open handle, so it cannot
/// be swapped in between.
pub(crate) fn read_capped_to(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other(tr("not a regular file")));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Reads a UTF-8 regular file of at most `max` bytes (see `read_capped_to`). A missing file is
/// `Ok(None)`; anything else that is not such a file is an error.
pub fn read_bounded(path: &Path, max: u64) -> io::Result<Option<String>> {
    let bytes = match read_capped_to(path, max) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    if bytes.len() as u64 > max {
        return Err(io::Error::other(tr("the file is too large")));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| io::Error::other(tr("the file is not valid UTF-8")))
}

/// Opens `path` for reading without waiting for a FIFO; `extra` adds open flags (such as
/// `O_NOFOLLOW`). `None` when it is missing, a link that `extra` refuses, or no regular file.
fn open_regular(path: &Path, extra: libc::c_int) -> io::Result<Option<fs::File>> {
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | extra)
        .open(path)
    {
        Err(err)
            if err.kind() == io::ErrorKind::NotFound || err.raw_os_error() == Some(libc::ELOOP) =>
        {
            return Ok(None)
        }
        other => other?,
    };
    Ok(file.metadata()?.is_file().then_some(file))
}

/// True if both files are regular files with the same bytes. The backup `b` is never read
/// through a link (the file `a` may be one, as a config file in a dotfiles folder), and
/// neither open waits for a FIFO: anything but a regular file is not the same.
fn same_content(a: &Path, b: &Path) -> io::Result<bool> {
    let (Some(a), Some(b)) = (open_regular(a, 0)?, open_regular(b, libc::O_NOFOLLOW)?) else {
        return Ok(false);
    };
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut a, mut b) = (io::BufReader::new(a), io::BufReader::new(b));
    let (mut left, mut right) = ([0u8; 8192], [0u8; 8192]);
    loop {
        let read = a.read(&mut left)?;
        if read == 0 {
            return Ok(b.read(&mut right[..1])? == 0);
        }
        b.read_exact(&mut right[..read])
            .map_err(|_| io::Error::other("file changed while comparing"))?;
        if left[..read] != right[..read] {
            return Ok(false);
        }
    }
}

/// Atomic write of the settings: see `write_atomic`. Does not look at what it replaces.
#[cfg(test)]
pub fn save_to(path: &Path, settings: &Settings) -> io::Result<()> {
    write_atomic(path, |file| {
        file.write_all(config_text(settings).as_bytes())
    })?;
    crate::settings_app::file::write(path, settings, &mut Backups::default())
        .map(drop)
        .map_err(|error| io::Error::other(error.log_reason()))
}

thread_local! {
    /// Makes the temp file names of `write_atomic` unique within the thread (with the thread
    /// id in the name: within the process). Per thread, so the name of the next write of this
    /// thread is known (tests put stale files there) whatever other threads write meanwhile.
    static TEMP_COUNTER: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The temp file for the `n`th atomic write of this thread to `path` (see `write_atomic`).
fn temp_path(dir: &Path, path: &Path, n: u32) -> PathBuf {
    let name = path.file_name().map_or_else(
        || "config".into(),
        |name| name.to_string_lossy().into_owned(),
    );
    // SAFETY: `gettid` takes no arguments and cannot fail.
    let tid = unsafe { libc::gettid() };
    dir.join(format!(".{name}.{}.{tid}.{n}.tmp", std::process::id()))
}

/// The temp file the next atomic write of this thread to `path` uses (tests put stale files
/// there).
#[cfg(test)]
pub(crate) fn next_temp_path(path: &Path) -> PathBuf {
    let dir = path.parent().filter(|dir| !dir.as_os_str().is_empty());
    temp_path(
        dir.unwrap_or(Path::new(".")),
        path,
        TEMP_COUNTER.with(std::cell::Cell::get),
    )
}

/// Makes a FIFO at `path` (tests: reading one must not hang).
#[cfg(test)]
pub(crate) fn make_fifo(path: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a valid NUL-terminated path that lives for the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0, "mkfifo");
}

/// Atomic write: temp file (mode 600) in the same directory, flushed to the disk, then rename.
/// A symbolic link at `path` is replaced, never followed. The directory gets mode 700, also
/// when it already existed. The one implementation for every file Patina writes this way.
pub(crate) fn write_atomic(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    write_atomic_as(path, true, write)
}

/// `write_atomic`, with `fsync` false without the flush to the disk before the rename: for a
/// file that is rewritten often and cheap to lose (the session layout).
pub(crate) fn write_atomic_as(
    path: &Path,
    fsync: bool,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    write_atomic_with(path, fsync, true, write)
}

/// [`write_atomic_as`] that never replaces: a file or a link at `path` (also one that appears
/// while this runs) gives `AlreadyExists` and stays as it is.
pub(crate) fn write_atomic_new(
    path: &Path,
    fsync: bool,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    write_atomic_with(path, fsync, false, write)
}

fn write_atomic_with(
    path: &Path,
    fsync: bool,
    replace: bool,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    let dir = path.parent().filter(|dir| !dir.as_os_str().is_empty());
    if let Some(dir) = dir {
        // `mode` only applies to directories this call creates.
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    let dir = dir.unwrap_or(Path::new("."));
    let n = TEMP_COUNTER.with(|counter| counter.replace(counter.get().wrapping_add(1)));
    let temp = temp_path(dir, path, n);
    let result: io::Result<()> = (|| {
        // `create_new` never follows a symbolic link. A leftover with the same name
        // (crash plus PID reuse) is removed once; removing a link does not follow it either.
        let open = || {
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temp)
        };
        let mut file = match open() {
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                fs::remove_file(&temp)?;
                open()?
            }
            other => other?,
        };
        // Independent of the umask.
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        write(&mut file)?;
        if fsync {
            file.sync_all()?;
        }
        if replace {
            fs::rename(&temp, path)
        } else {
            crate::first_start::rename_noreplace(&temp, path)
        }
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// A new file with `bytes`: never an existing file or a link, mode 600, flushed to the disk.
/// Removed again when writing fails.
pub(crate) fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(crate::logging::NO_FOLLOW)
        .open(path)?;
    let written = (|| {
        // Exactly 600 whatever the umask; a file system without modes (FAT) refuses, which is fine.
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
        file.write_all(bytes)?;
        file.sync_all()
    })();
    if written.is_err() {
        let _ = fs::remove_file(path);
    }
    written
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    #[test]
    fn the_preview_section_is_read_clamped_and_written() {
        use super::*;
        let report = parse("[preview]\nmax_size_mib = 99\nfollow = true\nwrap = true\n");
        let p = &report.settings.preview;
        assert_eq!((p.max_size_mib, p.follow, p.wrap), (8, true, true));
        assert_eq!(
            parse("[preview]\nmax_size_mib = 0\n")
                .settings
                .preview
                .max_size_mib,
            1
        );
        assert_eq!(Settings::default().preview.max_size_mib, 8);
        let again = parse(&serialize(&report.settings)).settings;
        assert_eq!(again.preview, report.settings.preview);
        assert!(!parse("[preview]\nbogus = 1\n").notices.is_empty());
    }

    use super::*;
    use std::collections::BTreeSet;

    use crate::test_dir::TempDir;

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn custom() -> Settings {
        let mut settings = Settings::default();
        settings.general.language = LanguageSetting::German;
        settings.general.check_updates = false;
        settings.general.restore_session = false;
        settings.general.single_instance = false;
        settings.general.animations = false;
        settings.general.whats_new = false;
        settings.general.log_level = LogLevelSetting::Debug;
        settings.appearance.scheme = SchemeSetting::System;
        settings.appearance.font_family = Some("Fira \"Code\" \\ Mono".to_owned());
        settings.appearance.font_size = 12.5;
        settings.appearance.ui_scale = 130;
        settings.appearance.background_opacity = 85;
        settings.appearance.accent = "violet".to_owned();
        settings.appearance.blur = true;
        settings.terminal.cursor_shape = CursorShapeSetting::Underline;
        settings.terminal.cursor_blink = true;
        settings.terminal.scrollback_lines = 123;
        settings.terminal.git_info = false;
        settings.terminal.files_follow = false;
        settings.terminal.csv_formula_guard = false;
        settings.terminal.time_hover = false;
        settings.terminal.copy_on_select = true;
        settings.terminal.highlight_user_host = false;
        settings.terminal.images = false;
        settings.terminal.images_ssh = true;
        settings.terminal.kitty_keyboard = false;
        settings.terminal.log_highlight = true;
        settings.terminal.ioc_files = vec!["~/iocs.txt".into(), "/srv/feed.csv".into()];
        settings.appearance.ligatures = true;
        settings.notifications = Notifications {
            enabled: false,
            desktop: true,
            finished_after_secs: 75,
            agents: false,
            agent_quiet_secs: 0,
        };
        settings.recording.folder = "/home/me/Logs \"term\"".to_owned();
        settings
            .keys
            .insert("new-tab".to_owned(), "ctrl+alt+t".to_owned());
        settings
            .keys
            .insert("weird id \"stuff\"".to_owned(), "ctrl+shift+\\".to_owned());
        settings.hosts = Hosts {
            ssh_config: false,
            lists: false,
            history: false,
            teleport: false,
            per_tab: 7,
            layout: GroupLayout::SingleTab,
            keep_ended_connections: false,
            share_connections: false,
            share_keep_seconds: 1800,
            share_except: "db-*, *.prod".to_owned(),
            auto_check: true,
        };
        settings.extras = crate::extras::Extras {
            clean_paste: true,
            word_boundaries: crate::extras::WordBoundaries::Hosts,
            word_separators: "@ \\\"".to_owned(),
            ..crate::extras::Extras::default()
        };
        settings.broadcast = Broadcast {
            groups_default: false,
            live_pattern: "prod-*, *.live.example.com".to_owned(),
            confirm_commands: vec![
                "rm -rf".to_owned(),
                "say \"hi\" # not a comment".to_owned(),
                "a, b ] c".to_owned(),
            ],
            history_file: true,
            compare_outputs: false,
        };
        settings
    }

    #[test]
    fn defaults_match_the_contract() {
        let settings = Settings::default();
        assert_eq!(
            settings.general,
            General {
                language: LanguageSetting::Auto,
                check_updates: true,
                restore_session: true,
                persistent_sessions: false,
                single_instance: true,
                on_start: OnStart::Session,
                animations: true,
                whats_new: true,
                log_level: LogLevelSetting::Info,
                settings_dialog: DialogPlace {
                    width: 0,
                    height: 0,
                    x: 50,
                    y: 50
                }
            }
        );
        assert_eq!(
            settings.appearance,
            Appearance {
                scheme: SchemeSetting::PatinaDark,
                font_family: None,
                font_size: 14.0,
                ligatures: false,
                ui_scale: 100,
                background_opacity: 100,
                accent: String::new(),
                blur: false,
                software_rendering: false
            }
        );
        assert_eq!(settings.terminal.scrollback_lines, 10_000);
        assert_eq!(settings.terminal.cursor_shape, CursorShapeSetting::Block);
        assert!(!settings.terminal.cursor_blink && !settings.terminal.copy_on_select);
        assert!(settings.terminal.highlight_user_host);
        // Images locally, not in ssh panes.
        assert!(settings.terminal.images && !settings.terminal.images_ssh);
        // The kitty keyboard protocol for programs that ask for it.
        assert!(settings.terminal.kitty_keyboard);
        assert!(settings.keys.is_empty());
        let hosts = &settings.hosts;
        assert!(hosts.ssh_config && hosts.lists && hosts.history && hosts.teleport);
        assert_eq!(hosts.per_tab, 12);
        assert_eq!(hosts.layout, GroupLayout::Distributed);
        assert!(hosts.keep_ended_connections);
        assert!(settings.broadcast.groups_default);
        assert_eq!(settings.broadcast.live_pattern, "-live-");
        assert_eq!(
            settings.broadcast.confirm_commands,
            default_confirm_commands()
        );
        let commands = default_confirm_commands();
        for required in [
            "rm -rf",
            "reboot",
            "shutdown",
            "poweroff",
            "systemctl stop",
            "systemctl restart",
            "systemctl disable",
            "dnf remove",
            "yum remove",
            "apt remove",
            "apt-get remove",
            "apt purge",
            "mkfs",
            "dd",
        ] {
            assert!(
                commands.iter().any(|command| command == required),
                "{required}"
            );
        }
        // Every built-in entry survives the reader's checks unchanged.
        assert!(commands
            .iter()
            .all(|command| usable_text(command) && command.trim() == command));
        assert!(commands.len() <= MAX_CONFIRM_COMMANDS);
    }

    #[test]
    fn file_without_the_new_sections_loads_cleanly() {
        // A file as Patina 0.4 wrote it (with the same header as today).
        let old = "# Patina settings. Changes made here take effect while Patina is running.\n\
                   # Invalid values are ignored and replaced by their defaults.\n\nversion = 1\n\n[general]\nlanguage = \"de\"\ncheck_updates = true\n\
                   restore_session = true\n\n[appearance]\nscheme = \"patina-dark\"\nfont_size = 14.0\n\n\
                   [terminal]\ncursor_shape = \"block\"\ncursor_blink = false\nscrollback_lines = 10000\n\
                   copy_on_select = false\n\n[keys]\nnew_tab = \"ctrl+shift+t\"\n";
        let parsed = parse_onto(old, &Settings::default());
        assert!(
            parsed.report.notices.is_empty(),
            "{:?}",
            parsed.report.notices
        );
        assert_eq!(parsed.dropped, 0);
        assert_eq!(parsed.report.settings.hosts, Hosts::default());
        assert_eq!(parsed.report.settings.broadcast, Broadcast::default());
        let temp = TempDir::new();
        let path = temp.0.join("config.toml");
        fs::write(&path, old).unwrap();
        assert_eq!(
            save(&path, &custom(), &mut Backups::default()).unwrap(),
            Saved::Written
        );
        assert!(!backup_path(&path).exists());
        assert_eq!(load_from(&path).settings, custom());
    }

    #[test]
    fn hosts_and_broadcast_sections() {
        let text =
            "[hosts]\nssh_config = false\nteleport = false\nper_tab = 4\nlayout = \"SINGLE_TAB\"\n\
                    keep_ended_connections = false\n\
                    [broadcast]\ngroups_default = false\nlive_pattern = \"  prod-*  \"\n\
                    confirm_commands = [\"rm -rf\", ' reboot ', \"\"]\n";
        let report = parse(text);
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        let s = report.settings;
        assert!(!s.hosts.ssh_config && s.hosts.lists && s.hosts.history && !s.hosts.teleport);
        assert_eq!(s.hosts.per_tab, 4);
        assert_eq!(s.hosts.layout, GroupLayout::SingleTab);
        assert!(!s.hosts.keep_ended_connections);
        assert!(!s.broadcast.groups_default);
        assert_eq!(s.broadcast.live_pattern, "prod-*");
        // Items are trimmed; empty ones are left out.
        assert_eq!(s.broadcast.confirm_commands, ["rm -rf", "reboot"]);

        // A removed key means the default list; an explicit empty array means none.
        assert_eq!(
            parse("[broadcast]\ngroups_default = true\n")
                .settings
                .broadcast
                .confirm_commands,
            default_confirm_commands()
        );
        let report = parse("[broadcast]\nconfirm_commands = []\nlive_pattern = \"\"\n");
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        assert!(report.settings.broadcast.confirm_commands.is_empty());
        assert_eq!(report.settings.broadcast.live_pattern, "");
        let mut settings = Settings::default();
        settings.broadcast.confirm_commands.clear();
        assert_eq!(parse(&serialize(&settings)).settings, settings);
        assert!(serialize(&settings).contains("confirm_commands = []\n"));
        // The broadcast history stays in memory unless asked otherwise.
        assert!(!Settings::default().broadcast.history_file);
        assert!(serialize(&Settings::default()).contains("history_file = false\n"));
        let report = parse("[broadcast]\nhistory_file = true\n");
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        assert!(report.settings.broadcast.history_file);
        let report = parse("[broadcast]\nhistory_file = \"yes\"\n");
        assert_eq!(report.notices.len(), 1);
        assert!(!report.settings.broadcast.history_file);
        // Comparing outputs is on unless switched off.
        assert!(Settings::default().broadcast.compare_outputs);
        assert!(serialize(&Settings::default()).contains("compare_outputs = true\n"));
        let report = parse("[broadcast]\ncompare_outputs = false\n");
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        assert!(!report.settings.broadcast.compare_outputs);
    }

    #[test]
    fn invalid_hosts_and_broadcast_values() {
        let text = "[hosts]\nssh_config = 1\nlists = \"no\"\nhistory = []\nteleport = 0.0\nper_tab = \"many\"\n\
                    layout = \"spiral\"\nkeep_ended_connections = \"yes\"\n[broadcast]\ngroups_default = \"on\"\nlive_pattern = 5\n\
                    confirm_commands = \"rm -rf\"\n";
        let report = parse(text);
        assert_eq!(report.settings, Settings::default());
        assert_eq!(report.notices.len(), 10, "{:?}", report.notices);
        assert!(report.notices[0].contains("hosts.ssh_config"));
        // A bad item makes the whole list invalid: it keeps its previous value.
        let mut current = Settings::default();
        current.broadcast.confirm_commands = vec!["dd".to_owned()];
        let long = "x".repeat(MAX_TEXT_LEN + 1);
        for bad in [
            "[\"ok\", \"tab\\there\"]".to_owned(),
            format!("[\"{long}\"]"),
        ] {
            let parsed = parse_onto(
                &format!("[broadcast]\nconfirm_commands = {bad}\n"),
                &current,
            );
            assert_eq!(
                parsed.report.settings.broadcast.confirm_commands,
                ["dd"],
                "{bad}"
            );
            assert_eq!(parsed.report.notices.len(), 1, "{bad}");
            assert_eq!(parsed.dropped, 0, "{bad}: an invalid value needs no backup");
        }
        let parsed = parse_onto(
            &format!("[broadcast]\nlive_pattern = \"{long}\"\n"),
            &current,
        );
        assert_eq!(parsed.report.settings.broadcast.live_pattern, "-live-");
        assert_eq!(parsed.report.notices.len(), 1);
    }

    #[test]
    fn hosts_per_tab_is_limited() {
        for (value, expected, notices) in [
            ("0", 1, 1),
            ("-3", 1, 1),
            ("1", 1, 0),
            ("64", 64, 0),
            ("65", 64, 1),
            ("99999999999", 64, 1),
        ] {
            let report = parse(&format!("[hosts]\nper_tab = {value}\n"));
            assert_eq!(report.settings.hosts.per_tab, expected, "{value}");
            assert_eq!(
                report.notices.len(),
                notices,
                "{value}: {:?}",
                report.notices
            );
        }
        let mut settings = Settings::default();
        settings.hosts.per_tab = 0;
        assert_eq!(settings.clone().clamped().hosts.per_tab, 1);
        settings.hosts.per_tab = 1000;
        assert_eq!(settings.clamped().hosts.per_tab, MAX_HOSTS_PER_TAB);
    }

    #[test]
    fn arrays_of_strings() {
        let get = |text: &str| {
            let report = parse(&format!("[broadcast]\n{text}\n[hosts]\nper_tab = 3\n"));
            (
                report.settings.broadcast.confirm_commands,
                report.settings.hosts.per_tab,
                report.notices,
            )
        };
        let strings = |items: &[&str]| {
            items
                .iter()
                .map(|item| item.to_string())
                .collect::<Vec<_>>()
        };
        let good = [
            ("confirm_commands = [\"a\",\"b\"]", strings(&["a", "b"])),
            ("confirm_commands = [ \"a\" , 'b\\c' , ] # trailing comma", strings(&["a", "b\\c"])),
            ("confirm_commands = [\n  \"a\",  # first\n\n  # a comment line\n  \"b # not a comment\"\n]", strings(&["a", "b # not a comment"])),
            ("confirm_commands = [\n\"a\",\n\"]\",\n]  # done", strings(&["a", "]"])),
            ("confirm_commands = [\"a\"\n, \"b\"\n,]", strings(&["a", "b"])),
            ("confirm_commands = [ ]", strings(&[])),
            ("confirm_commands = [\n]", strings(&[])),
            ("confirm_commands = [\"\\u00e4\"]", strings(&["\u{e4}"])),
        ];
        for (text, expected) in good {
            let (commands, per_tab, notices) = get(text);
            assert!(notices.is_empty(), "{text:?}: {notices:?}");
            assert_eq!(commands, expected, "{text:?}");
            assert_eq!(per_tab, 3, "{text:?}");
        }
        // Not a valid array: one notice, the default list, and the lines after it still count.
        let bad = [
            "confirm_commands = [\"a\" \"b\"]",
            "confirm_commands = [,]",
            "confirm_commands = [\"a\",,]",
            "confirm_commands = [1, 2]",
            "confirm_commands = [[\"a\"]]",
            "confirm_commands = [\"a\"] trailing",
            "confirm_commands = [\"unterminated]",
            "confirm_commands = [\"a\",\n  \"b\"",
            "confirm_commands = [\n  \"a\",\n  nope,\n]",
            "confirm_commands = [\"\"\"triple\"\"\"]",
        ];
        for text in bad {
            let (commands, per_tab, notices) = get(text);
            assert_eq!(commands, default_confirm_commands(), "{text:?}");
            assert_eq!(
                per_tab, 3,
                "{text:?}: the [hosts] table after it is still read"
            );
            assert!(
                !notices.is_empty() && notices.len() <= 3,
                "{text:?}: {notices:?}"
            );
        }
        // Unterminated at the end of the file.
        let report = parse("[broadcast]\nconfirm_commands = [\n\"a\",\n# no end\n");
        assert_eq!(report.notices.len(), 1, "{:?}", report.notices);
        assert!(
            report.notices[0].contains('2'),
            "the line of the key: {:?}",
            report.notices
        );
        // Notices name the line the array starts on; later lines keep their numbers.
        let report = parse("[broadcast]\nconfirm_commands = [\n\"a\",\n]\nnonsense\n");
        assert_eq!(report.notices.len(), 1);
        assert!(report.notices[0].contains('5'), "{:?}", report.notices);
        // An array where none is expected is an invalid value, not a syntax error.
        let report = parse("[general]\nlanguage = [\"de\"]\n");
        assert_eq!(report.notices.len(), 1);
        assert!(report.notices[0].contains("general.language"));
    }

    #[test]
    fn too_many_confirm_commands_are_cut() {
        let items: Vec<String> = (0..MAX_CONFIRM_COMMANDS + 5)
            .map(|n| format!("\"cmd{n}\""))
            .collect();
        let report = parse(&format!(
            "[broadcast]\nconfirm_commands = [{}]\n",
            items.join(",\n")
        ));
        assert_eq!(
            report.settings.broadcast.confirm_commands.len(),
            MAX_CONFIRM_COMMANDS
        );
        assert_eq!(report.settings.broadcast.confirm_commands[0], "cmd0");
        assert_eq!(report.notices.len(), 1, "{:?}", report.notices);
        assert!(report.notices[0].contains("broadcast.confirm_commands"));
    }

    #[test]
    fn empty_and_comment_only_files_give_defaults() {
        for text in [
            "",
            "\n\n",
            "# nothing here\n   # indented\n",
            "\u{feff}version = 1\n",
        ] {
            let report = parse(text);
            assert_eq!(report.settings, Settings::default(), "{text:?}");
            assert!(report.notices.is_empty(), "{text:?}: {:?}", report.notices);
        }
    }

    #[test]
    fn shell_integration_setting_is_read_and_defaults_to_on() {
        assert!(parse("").settings.shell.integration);
        assert!(
            !parse("[shell]\nintegration = false\n")
                .settings
                .shell
                .integration
        );
        assert!(
            parse("[shell]\nintegration = true\n")
                .settings
                .shell
                .integration
        );
        let report = parse("[shell]\nintegration = \"no\"\n");
        assert!(
            report.settings.shell.integration,
            "an invalid value gives the default"
        );
        assert_eq!(report.notices.len(), 1);
        assert!(report.notices[0].contains("shell.integration"));
        // Round trip, and the section is no unknown one.
        let mut settings = Settings::default();
        assert!(serialize(&settings).contains("[shell]\nintegration = true\n"));
        settings.shell.integration = false;
        let text = serialize(&settings);
        assert!(text.contains("[shell]\nintegration = false\n"));
        let report = parse(&text);
        assert_eq!(report.settings, settings);
        assert!(report.notices.is_empty(), "{:?}", report.notices);
    }

    #[test]
    fn the_old_default_vpn_list_becomes_the_new_one_and_own_lists_stay() {
        // Exactly the default of 0.8.0: read as today's default (with vpn* for NetworkManager).
        let report = parse("[meter]\nvpn_interfaces = [\"cscotun*\", \"tun*\", \"wg*\"]\n");
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        assert_eq!(report.settings.meter.vpn_interfaces, DEFAULT_VPN_INTERFACES);
        // Written back with the new list.
        let written = serialize(&report.settings);
        assert!(written.contains("    \"vpn*\",\n"), "{written}");
        assert_eq!(
            parse(&written).settings.meter.vpn_interfaces,
            DEFAULT_VPN_INTERFACES
        );
        // Own lists stay as they are, also ones that only reorder or extend the old default.
        for own in [
            "[\"wg*\"]",
            "[\"tun*\", \"cscotun*\", \"wg*\"]",
            "[\"cscotun*\", \"tun*\", \"wg*\", \"ppp0\"]",
            "[\"cscotun*\", \"tun*\"]",
        ] {
            let report = parse(&format!("[meter]\nvpn_interfaces = {own}\n"));
            let written = format!(
                "[{}]",
                report
                    .settings
                    .meter
                    .vpn_interfaces
                    .iter()
                    .map(|p| format!("\"{p}\""))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            assert_eq!(written, own);
        }
        // Without the key the default applies.
        assert_eq!(
            parse("[meter]\n").settings.meter.vpn_interfaces,
            DEFAULT_VPN_INTERFACES
        );
    }

    #[test]
    fn vpn_names_are_read_checked_and_written() {
        let long = "a".repeat(MAX_VPN_NAME_CHARS + 1);
        let report = parse(&format!(
            "[meter]\nvpn_names = [\"wg0 = Firma\", \"tun*=Privat\", \"bad\", \"x=\", \"eth/0=Y\", \"a={long}\", \"wg0=Again\", \"b=\u{202E}x\"]\n"
        ));
        let named = |pattern: &str, name: &str| VpnName {
            pattern: pattern.into(),
            name: name.into(),
        };
        assert_eq!(
            report.settings.meter.vpn_names,
            vec![named("wg0", "Firma"), named("tun*", "Privat")]
        );
        assert_eq!(report.notices.len(), 1, "{:?}", report.notices);
        assert!(report.notices[0].contains("(6)"), "{:?}", report.notices);
        // Written and read back the same; a name may hold "=" and quotes.
        let mut settings = report.settings.clone();
        settings.meter.vpn_names.push(named("ppp0", "a=\"b\" c"));
        let written = serialize(&settings);
        assert!(
            written.contains("vpn_names = [\n    \"wg0=Firma\",\n"),
            "{written}"
        );
        let again = parse(&written);
        assert!(again.notices.is_empty(), "{:?}", again.notices);
        assert_eq!(again.settings.meter.vpn_names, settings.meter.vpn_names);
        // Too many are cut; not a list keeps the old value.
        let many: Vec<String> = (0..20).map(|i| format!("\"tun{i}=T{i}\"")).collect();
        let report = parse(&format!("[meter]\nvpn_names = [{}]\n", many.join(", ")));
        assert_eq!(report.settings.meter.vpn_names.len(), MAX_VPN_NAMES);
        assert_eq!(report.notices.len(), 1, "{:?}", report.notices);
        let report = parse("[meter]\nvpn_names = \"wg0=Firma\"\n");
        assert!(report.settings.meter.vpn_names.is_empty());
        assert_eq!(report.notices.len(), 1);
        // The checks themselves.
        assert!(vpn_name_ok("Firma VPN") && vpn_name_ok(" x ") && vpn_name_ok("Büro ✓"));
        assert!(!vpn_name_ok("") && !vpn_name_ok("  ") && !vpn_name_ok(&long));
        assert!(!vpn_name_ok("a\tb") && !vpn_name_ok("a\u{200B}b"));
        assert!(vpn_pattern_ok("wg0") && vpn_pattern_ok("tun?*") && !vpn_pattern_ok("a b"));
        // Settings from the interface: unusable entries are not written.
        let mut odd = Settings::default();
        odd.meter.vpn_names = vec![named("wg0", "\u{202E}x"), named("tun0", "T")];
        assert_eq!(
            parse(&serialize(&odd)).settings.meter.vpn_names,
            vec![named("tun0", "T")]
        );
    }

    #[test]
    fn meter_settings_are_read_checked_and_written() {
        let defaults = MeterSettings::default();
        assert!(!defaults.enabled);
        assert_eq!(defaults.interval_ms, 2000);
        assert_eq!(
            defaults.items,
            ["cpu", "load1", "ram", "net", "vpn", "clock", "clock_other"]
        );
        assert_eq!(defaults.vpn_interfaces, ["cscotun*", "tun*", "vpn*", "wg*"]);
        assert!(defaults.vpn_by_type);
        assert_eq!(defaults.clock, crate::clock::ClockZone::Utc);
        assert_eq!(defaults.mount, "/");
        assert_eq!(parse("").settings.meter, defaults);
        let report = parse(
            "[meter]\nenabled = true\ninterval_ms = 500\nitems = [\"ram\", \"net:wlan0\", \"ram\", \"clock_other\"]\n\
             clock = \"local\"\nvpn_interfaces = [\"wg*\"]\nvpn_by_type = false\nnet_interfaces = [\"en*\"]\ndisk_device = \"nvme0n1\"\n\
             mount = \"/home\"\ntemp_sensor = \"coretemp/Package id 0\"\ngpu_card = \"card1\"\n\
             thresholds = [\"cpu=60,85\", \"battery=25,10\"]\nhidden_plugins = [\"alarms\"]\n",
        );
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        let meter = &report.settings.meter;
        assert_eq!(meter.hidden_plugins, ["alarms"]);
        assert_eq!(parse(&serialize(&report.settings)).settings.meter, *meter);
        assert!(meter.enabled);
        assert_eq!(meter.interval_ms, 500);
        assert_eq!(
            meter.items,
            ["ram", "net:wlan0", "clock_other"],
            "duplicates dropped"
        );
        assert_eq!(meter.clock, crate::clock::ClockZone::Local);
        assert_eq!(meter.vpn_interfaces, ["wg*"]);
        assert!(!meter.vpn_by_type);
        assert_eq!(meter.net_interfaces, ["en*"]);
        assert_eq!(
            (meter.disk_device.as_str(), meter.mount.as_str()),
            ("nvme0n1", "/home")
        );
        assert_eq!(meter.temp_sensor, "coretemp/Package id 0");
        assert_eq!(meter.gpu_card, "card1");
        assert_eq!(
            meter.thresholds,
            vec![
                ("cpu".to_owned(), 60.0, 85.0),
                ("battery".to_owned(), 25.0, 10.0)
            ]
        );
        // Written and read back the same.
        let again = parse(&serialize(&report.settings));
        assert!(again.notices.is_empty(), "{:?}", again.notices);
        assert_eq!(again.settings.meter, *meter);
        // Out of range, unknown and wrong values: one notice each, the rest is kept.
        let report = parse(
            "[meter]\ninterval_ms = 10\nitems = [\"cpu\", \"bogus\"]\nclock = \"mars\"\nmount = \"relative\"\n\
             thresholds = [\"net=1,2\", \"cpu=x\", \"ram=50,60\"]\nvpn_interfaces = 3\nvpn_by_type = \"yes\"\nwhat = 1\n",
        );
        let meter = &report.settings.meter;
        assert_eq!(meter.interval_ms, 500);
        assert_eq!(meter.items, ["cpu"]);
        assert_eq!(meter.clock, crate::clock::ClockZone::Utc);
        assert_eq!(meter.mount, "/");
        assert_eq!(meter.thresholds, vec![("ram".to_owned(), 50.0, 60.0)]);
        assert_eq!(meter.vpn_interfaces, defaults.vpn_interfaces);
        assert!(meter.vpn_by_type, "a wrong type keeps the default");
        // interval, bogus, clock, mount, net=…, cpu=x, vpn_interfaces, vpn_by_type, what.
        assert_eq!(report.notices.len(), 9, "{:?}", report.notices);
        assert!(report
            .notices
            .iter()
            .any(|n| n.contains("meter.vpn_by_type")));
        assert!(report.notices.iter().any(|n| n.contains("meter.what")));
        // Too many patterns are cut.
        let many: Vec<String> = (0..20).map(|i| format!("\"tun{i}\"")).collect();
        let report = parse(&format!(
            "[meter]\nvpn_interfaces = [{}]\n",
            many.join(", ")
        ));
        assert_eq!(
            report.settings.meter.vpn_interfaces.len(),
            MAX_METER_PATTERNS
        );
        assert_eq!(report.notices.len(), 1);
        // Values from the interface are limited.
        let settings = Settings {
            meter: MeterSettings {
                interval_ms: 1_000_000,
                ..MeterSettings::default()
            },
            ..Settings::default()
        }
        .clamped();
        assert_eq!(settings.meter.interval_ms, 60_000);
    }

    #[test]
    fn unknown_choices_of_a_later_version_count_as_dropped() {
        let base = Settings::default();
        // Well-formed ids this version does not know: the next save would lose them.
        for text in [
            "[terminal]\ncursor_shape = \"hollow\"\n",
            "[general]\nlanguage = \"fr\"\n",
            "[general]\non_start = \"last-window\"\n",
            "[hosts]\nlayout = \"spiral\"\n",
            "[editor]\nhistory = \"encrypted\"\n",
            "[dropdown]\nscreen = \"largest\"\n",
        ] {
            let parsed = parse_onto(text, &base);
            assert_eq!(parsed.dropped, 1, "{text}");
            assert_eq!(parsed.report.notices.len(), 1, "{text}");
            assert_eq!(parsed.report.settings, base, "{text}");
        }
        // A wrong type or a malformed text is no id of another version: nothing to keep.
        for text in [
            "[terminal]\ncursor_shape = 3\n",
            "[terminal]\ncursor_shape = \"not an id!\"\n",
            "[terminal]\ncursor_shape = \"\"\n",
            "[general]\nlanguage = \"FR\"\n",
            "[editor]\nhistory = true\n",
            "[dropdown]\nscreen = 999\n",
        ] {
            assert_eq!(parse_onto(text, &base).dropped, 0, "{text}");
        }
        // Known ids lose nothing.
        assert_eq!(
            parse_onto("[terminal]\ncursor_shape = \"beam\"\n", &base).dropped,
            0
        );
        let temp = TempDir::new();
        let path = temp.0.join("patina").join("config.toml");
        fs::create_dir(path.parent().unwrap()).unwrap();
        let text = "[terminal]\ncursor_shape = \"hollow\"\n";
        fs::write(&path, text).unwrap();
        let mut backups = Backups::default();
        let saved = save(&path, &parse(text).settings, &mut backups).unwrap();
        let backup = temp.0.join("patina").join("config.toml.bak");
        assert_eq!(saved, Saved::BackedUp(backup.clone()));
        assert!(fs::read_to_string(&backup).unwrap().contains("hollow"));
        assert!(!fs::read_to_string(&path).unwrap().contains("hollow"));
    }

    #[test]
    fn an_unknown_state_check_is_left_out_and_backed_up_and_the_known_ones_stay() {
        let base = Settings::default();
        let parsed = parse_onto(
            "[checks]\nstate_checks = [\"disks\", \"memory\", \"services\"]\n",
            &base,
        );
        assert_eq!(
            parsed.report.settings.checks.state_checks,
            ["services", "disks"]
        );
        assert_eq!(
            parsed.dropped, 1,
            "a later version's check is kept in the backup"
        );
        assert_eq!(parsed.report.notices.len(), 1);
        let parsed = parse_onto("[checks]\nstate_checks = [\"load\", \"load\"]\n", &base);
        assert_eq!(parsed.report.settings.checks.state_checks, ["load"]);
        assert_eq!(parsed.dropped, 0);
        // Not a list: the value before it, nothing to keep.
        let parsed = parse_onto("[checks]\nstate_checks = \"disks\"\n", &base);
        assert_eq!(
            parsed.report.settings.checks.state_checks,
            base.checks.state_checks
        );
        assert_eq!(parsed.dropped, 0);
    }

    #[test]
    fn unknown_meter_items_and_redact_categories_count_as_dropped() {
        let base = Settings::default();
        // Ids of a later version: the next save would lose them, so it backs up first.
        for text in [
            "[meter]\nitems = [\"cpu\", \"nope\"]\n",
            "[recording]\nredact = [\"secret\", \"nope\"]\n",
            "[meter]\nthresholds = [\"cpu=60,85\", \"nope=50,80\"]\n",
        ] {
            assert_eq!(parse_onto(text, &base).dropped, 1, "{text}");
        }
        // Known ids, and a malformed threshold, lose nothing a later version wrote.
        for text in [
            "[meter]\nitems = [\"cpu\", \"ram\"]\n",
            "[recording]\nredact = [\"secret\"]\n",
            "[meter]\nthresholds = [\"cpu=x\"]\n",
        ] {
            assert_eq!(parse_onto(text, &base).dropped, 0, "{text}");
        }
        for text in [
            "[meter]\nitems = [\"cpu\", \"nope\"]\n",
            "[recording]\nredact = [\"secret\", \"nope\"]\n",
        ] {
            let temp = TempDir::new();
            let path = temp.0.join("patina").join("config.toml");
            fs::create_dir(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            let settings = parse(text).settings;
            let mut backups = Backups::default();
            let saved = save(&path, &settings, &mut backups).unwrap();
            let backup = temp.0.join("patina").join("config.toml.bak");
            assert_eq!(saved, Saved::BackedUp(backup.clone()), "{text}");
            assert!(
                fs::read_to_string(&backup).unwrap().contains("nope"),
                "{text}"
            );
            assert!(
                !fs::read_to_string(&path).unwrap().contains("nope"),
                "{text}"
            );
        }
    }

    #[test]
    fn extras_are_off_by_default_read_checked_and_written() {
        use crate::extras::{Extras, WordBoundaries};
        assert_eq!(parse("").settings.extras, Extras::default());
        let report = parse(
            "[extras]\ncopy_markdown = true\ncopy_without_prompt = true\nclean_paste = true\n\
             putty_mode = true\nctrl_click_hosts = true\n\
             word_boundaries = \"custom\"\nword_separators = \",;\\\"\\\\@\"\ntab_name_from_host = true\n\
             dim_inactive_panes = true\ndim_strength = 50\nblock_timestamps = true\ntab_progress = true\n\
             visual_bell = true\nfocus_follows_mouse = true\npane_zoom = true\nconfirm_close_running = true\n",
        );
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        let extras = &report.settings.extras;
        assert_eq!(
            *extras,
            Extras {
                copy_markdown: true,
                copy_without_prompt: true,
                clean_paste: true,
                putty_mode: true,
                ctrl_click_hosts: true,
                word_boundaries: WordBoundaries::Custom,
                word_separators: ",;\"\\@".into(),
                tab_name_from_host: true,
                dim_inactive_panes: true,
                dim_strength: 50,
                block_timestamps: true,
                tab_progress: true,
                visual_bell: true,
                focus_follows_mouse: true,
                pane_zoom: true,
                confirm_close_running: true,
            }
        );
        // Written and read back the same.
        let text = serialize(&report.settings);
        let again = parse(&text);
        assert!(again.notices.is_empty(), "{:?}", again.notices);
        assert_eq!(again.settings.extras, *extras, "{text}");
        // The retired switch of 0.8 is accepted silently, without a backup, and never written.
        let old = "[extras]\ncopy_group_hosts = true\nclean_paste = true\n";
        let parsed = parse_onto(old, &Settings::default());
        assert!(
            parsed.report.notices.is_empty(),
            "{:?}",
            parsed.report.notices
        );
        assert_eq!(parsed.dropped, 0);
        assert!(parsed.report.settings.extras.clean_paste);
        assert!(!serialize(&parsed.report.settings).contains("copy_group_hosts"));
        let imported = parse_over(old, &Settings::default());
        assert!(imported.notices.is_empty(), "{:?}", imported.notices);
        // Wrong values keep the default, one notice each; unknown keys are reported.
        let long = "x".repeat(crate::extras::MAX_SEPARATORS + 1);
        let report = parse(
            "[extras]\ncopy_markdown = \"yes\"\nword_boundaries = \"words\"\n\
             word_separators = \"a\\u0007\"\nwhat = true\n",
        );
        assert_eq!(report.settings.extras, Extras::default());
        assert_eq!(report.notices.len(), 4, "{:?}", report.notices);
        assert!(report.notices.iter().any(|n| n.contains("extras.what")));
        let report = parse(&format!("[extras]\nword_separators = \"{long}\"\n"));
        assert_eq!(report.settings.extras.word_separators, "");
        assert_eq!(report.notices.len(), 1);
        let report = parse("[extras]\nclean_paste = true\nclean_paste = false\n");
        assert!(report.settings.extras.clean_paste);
        assert_eq!(report.notices.len(), 1, "duplicate reported");
        // The dimming is limited to its range, with a notice; a wrong type keeps the default.
        let report = parse("[extras]\ndim_strength = 5\n");
        assert_eq!(report.settings.extras.dim_strength, crate::extras::DIM_MIN);
        assert_eq!(report.notices.len(), 1);
        let report = parse("[extras]\ndim_strength = 500\n");
        assert_eq!(report.settings.extras.dim_strength, crate::extras::DIM_MAX);
        let report = parse("[extras]\ndim_strength = \"strong\"\n");
        assert_eq!(
            report.settings.extras.dim_strength,
            crate::extras::DIM_DEFAULT
        );
        assert_eq!(report.notices.len(), 1);
        let mut settings = Settings::default();
        settings.extras.dim_strength = 99;
        assert_eq!(
            settings.clamped().extras.dim_strength,
            crate::extras::DIM_MAX
        );
        // A value the file could not hold is never written.
        let mut settings = Settings::default();
        settings.extras.word_separators = "\u{7}".into();
        assert!(serialize(&settings).contains("word_separators = \"\"\n"));
    }

    #[test]
    fn recording_folder_is_read_checked_and_written() {
        assert_eq!(parse("").settings.recording.folder, "");
        let report = parse("[recording]\nfolder = \"  /var/term logs \"\n");
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        assert_eq!(report.settings.recording.folder, "/var/term logs");
        let report = parse("[recording]\nfolder = \"~/logs\"\n");
        assert_eq!(report.settings.recording.folder, "~/logs");
        // Wrong types and control characters fall back to the default (empty) with a hint.
        let report = parse("[recording]\nfolder = 5\n");
        assert_eq!(report.settings.recording.folder, "");
        assert_eq!(report.notices.len(), 1);
        assert!(
            report.notices[0].contains("recording.folder"),
            "{:?}",
            report.notices
        );
        let report = parse("[recording]\nfolder = \"a\\u0007b\"\n");
        assert_eq!(report.settings.recording.folder, "");
        assert_eq!(report.notices.len(), 1);
        let mut settings = Settings::default();
        settings.recording.folder = "/data/\"x\"".to_owned();
        let text = serialize(&settings);
        assert!(
            text.contains("[recording]\nfolder = \"/data/\\\"x\\\"\"\n"),
            "{text}"
        );
        assert_eq!(parse(&text).settings.recording.folder, "/data/\"x\"");
        assert!(serialize(&Settings::default()).contains("[recording]\nfolder = \"\"\n"));
    }

    #[test]
    fn editor_settings_have_defaults_limits_and_round_trip() {
        let defaults = parse("").settings.editor;
        assert_eq!(defaults, EditorSettings::default());
        assert!(!defaults.enabled && defaults.suggestions);
        assert_eq!(
            (defaults.history, defaults.history_max),
            (HistoryMode::File, 1000)
        );
        assert!(serialize(&Settings::default()).contains(
            "[editor]\nenabled = false\nhistory = \"file\"\nhistory_max = 1000\nsuggestions = true\n"
        ));
        let report = parse(
            "[editor]\nenabled = true\nhistory = \"Memory\"\nhistory_max = 5\nsuggestions = false\n",
        );
        let editor = &report.settings.editor;
        assert!(editor.enabled && !editor.suggestions);
        assert_eq!(editor.history, HistoryMode::Memory);
        assert_eq!(editor.history_max, EDITOR_HISTORY_RANGE.0, "clamped");
        let again = parse(&serialize(&report.settings)).settings.editor;
        assert_eq!(&again, editor);
        // Invalid values: the defaults, one notice each.
        let report = parse(
            "[editor]\nenabled = 1\nhistory = \"disk\"\nhistory_max = \"many\"\nsuggestions = \"yes\"\n",
        );
        assert_eq!(report.settings.editor, EditorSettings::default());
        assert_eq!(report.notices.len(), 4, "{:?}", report.notices);
        assert_eq!(parse("[editor]\nhistory = 3\n").notices.len(), 1);
        // The modes are ordered: a stricter one is greater.
        assert!(HistoryMode::File < HistoryMode::Memory && HistoryMode::Memory < HistoryMode::Off);
        for mode in HistoryMode::ALL {
            assert_eq!(HistoryMode::from_id(mode.id()), Some(mode));
        }
        let mut settings = Settings::default();
        settings.editor.history_max = 1_000_000;
        assert_eq!(
            settings.clamped().editor.history_max,
            EDITOR_HISTORY_RANGE.1
        );
    }

    #[test]
    fn dropdown_settings_have_defaults_limits_and_round_trip() {
        let defaults = parse("").settings.dropdown;
        assert_eq!(defaults, Dropdown::default());
        assert_eq!((defaults.height, defaults.width), (40, 100));
        assert!(defaults.always_on_top && !defaults.hide_on_unfocus);
        assert!(serialize(&Settings::default()).contains(
            "[dropdown]\nheight = 40\nwidth = 100\nscreen = \"follow\"\nalways_on_top = true\nhide_on_unfocus = false\n"
        ));
        let report = parse("[dropdown]\nheight = 5\nwidth = 500\nscreen = 2\nalways_on_top = false\nhide_on_unfocus = true\n");
        let dropdown = &report.settings.dropdown;
        assert_eq!((dropdown.height, dropdown.width), (10, 100));
        assert_eq!(dropdown.screen, DropdownScreen::Number(2));
        assert!(!dropdown.always_on_top && dropdown.hide_on_unfocus);
        assert_eq!(report.notices.len(), 2, "{:?}", report.notices);
        for bad in ["\"9\"", "0", "\"left\"", "true"] {
            let report = parse(&format!("[dropdown]\nscreen = {bad}\n"));
            assert_eq!(
                report.settings.dropdown.screen,
                DropdownScreen::Follow,
                "{bad}"
            );
            assert!(report.notices[0].contains("dropdown.screen"));
        }
        assert_eq!(
            parse("[dropdown]\nscreen = \"Primary\"\n")
                .settings
                .dropdown
                .screen,
            DropdownScreen::Primary
        );
        let mut settings = Settings {
            dropdown: Dropdown {
                height: 55,
                width: 70,
                screen: DropdownScreen::Number(3),
                always_on_top: false,
                hide_on_unfocus: true,
            },
            ..Settings::default()
        };
        assert_eq!(
            parse(&serialize(&settings)).settings.dropdown,
            settings.dropdown
        );
        settings.dropdown.height = 0;
        settings.dropdown.screen = DropdownScreen::Number(200);
        let clamped = settings.clamped().dropdown;
        assert_eq!(clamped.height, 10);
        assert_eq!(clamped.screen, DropdownScreen::Number(MAX_DROPDOWN_SCREEN));
    }

    #[test]
    fn persistent_sessions_are_off_by_default_and_round_trip() {
        assert!(!Settings::default().general.persistent_sessions);
        let report = parse("[general]\npersistent_sessions = true\n");
        assert!(report.settings.general.persistent_sessions);
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        let mut settings = Settings::default();
        settings.general.persistent_sessions = true;
        assert!(
            parse(&serialize(&settings))
                .settings
                .general
                .persistent_sessions
        );
        let report = parse("[general]\npersistent_sessions = \"yes\"\n");
        assert!(!report.settings.general.persistent_sessions);
        assert_eq!(report.notices.len(), 1);
    }

    #[test]
    fn plugins_are_on_by_default_and_the_switch_round_trips() {
        assert!(Settings::default().plugins.enabled);
        let report = parse("[plugins]\nenabled = false\n");
        assert!(!report.settings.plugins.enabled);
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        let settings = Settings {
            plugins: PluginSettings { enabled: false },
            ..Settings::default()
        };
        assert_eq!(
            parse(&serialize(&settings)).settings.plugins,
            settings.plugins
        );
        let report = parse("[plugins]\nenabled = 3\n");
        assert!(
            report.settings.plugins.enabled,
            "an invalid value keeps the default"
        );
        assert_eq!(report.notices.len(), 1);
    }

    #[test]
    fn recording_auto_hosts_is_off_by_default_and_round_trips() {
        assert_eq!(parse("").settings.recording.auto_hosts, "");
        assert!(serialize(&Settings::default()).contains("auto_hosts = \"\"\n"));
        let report = parse("[recording]\nauto_hosts = \"  *-live-*, db-? \"\n");
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        assert_eq!(report.settings.recording.auto_hosts, "*-live-*, db-?");
        let text = serialize(&report.settings);
        assert_eq!(parse(&text).settings.recording.auto_hosts, "*-live-*, db-?");
        // Not text, or too long: the default (off), with a notice.
        let report = parse("[recording]\nauto_hosts = 3\n");
        assert_eq!(report.settings.recording.auto_hosts, "");
        assert!(report.notices[0].contains("recording.auto_hosts"));
        let long = format!(
            "[recording]\nauto_hosts = \"{}\"\n",
            "x".repeat(MAX_TEXT_LEN + 1)
        );
        assert_eq!(parse(&long).settings.recording.auto_hosts, "");
    }

    #[test]
    fn shared_ssh_connections_default_round_trip_and_stay_in_bounds() {
        let defaults = parse("").settings.hosts;
        assert!(defaults.share_connections);
        assert_eq!(defaults.share_keep_seconds, DEFAULT_SHARE_KEEP_SECONDS);
        assert_eq!(defaults.share_except, "");
        let report = parse(
            "[hosts]\nshare_connections = false\nshare_keep_seconds = 900\nshare_except = \" db-*, *.prod \"\n",
        );
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        let hosts = &report.settings.hosts;
        assert!(!hosts.share_connections);
        assert_eq!(hosts.share_keep_seconds, 900);
        assert_eq!(hosts.share_except, "db-*, *.prod");
        let text = serialize(&report.settings);
        assert!(text.contains("share_connections = false\nshare_keep_seconds = 900\nshare_except = \"db-*, *.prod\"\n"));
        assert_eq!(parse(&text).settings.hosts, report.settings.hosts);
        // Out of range: limited, with a notice; never "forever".
        for (value, limited) in [
            (0, MIN_SHARE_KEEP_SECONDS),
            (86_400, MAX_SHARE_KEEP_SECONDS),
        ] {
            let report = parse(&format!("[hosts]\nshare_keep_seconds = {value}\n"));
            assert_eq!(report.settings.hosts.share_keep_seconds, limited);
            assert_eq!(report.notices.len(), 1, "{:?}", report.notices);
        }
        // Wrong types and too long patterns: the defaults, with a notice each.
        let report = parse(&format!(
            "[hosts]\nshare_connections = \"yes\"\nshare_keep_seconds = \"5m\"\nshare_except = \"{}\"\n",
            "x".repeat(MAX_TEXT_LEN + 1)
        ));
        assert_eq!(report.settings.hosts, defaults);
        assert_eq!(report.notices.len(), 3, "{:?}", report.notices);
        // A value written by hand beyond the limits is written back within them.
        let mut settings = Settings::default();
        settings.hosts.share_keep_seconds = 99_999;
        assert!(serialize(&settings).contains("share_keep_seconds = 3600\n"));
    }

    #[test]
    fn the_automatic_host_check_is_off_by_default_and_round_trips() {
        assert!(!parse("").settings.hosts.auto_check);
        let report = parse("[hosts]\nauto_check = true\n");
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        assert!(report.settings.hosts.auto_check);
        let text = serialize(&report.settings);
        assert!(text.contains("auto_check = true\n"));
        assert_eq!(parse(&text).settings.hosts, report.settings.hosts);
        let report = parse("[hosts]\nauto_check = \"yes\"\n");
        assert!(!report.settings.hosts.auto_check);
        assert_eq!(report.notices.len(), 1, "{:?}", report.notices);
    }

    #[test]
    fn recording_redaction_defaults_round_trip_and_drop_what_cannot_be_used() {
        let defaults = parse("").settings.recording;
        assert_eq!(defaults.redact, [Category::Secret]);
        assert!(defaults.redact_patterns.is_empty());
        let text = serialize(&Settings::default());
        assert!(text.contains("redact = [\n    \"secret\",\n]\n"), "{text}");
        assert!(text.contains("redact_patterns = []\n"), "{text}");
        // Order of the categories, repeats and unknown ids.
        let report = parse(
            "[recording]\nredact = [\"email\", \"ip\", \"x\", \"ip\"]\nredact_patterns = [\"ticket-[0-9]+\", \"\", \"a\\u0007b\"]\n",
        );
        assert_eq!(
            report.settings.recording.redact,
            [Category::Ip, Category::Email]
        );
        assert_eq!(report.settings.recording.redact_patterns, ["ticket-[0-9]+"]);
        assert_eq!(report.notices.len(), 2, "{:?}", report.notices);
        assert!(report.notices[0].contains("recording.redact"));
        let again = parse(&serialize(&report.settings)).settings.recording;
        assert_eq!(again, report.settings.recording);
        // Nothing ticked is kept as such.
        let none = parse("[recording]\nredact = []\n").settings.recording;
        assert!(none.redact.is_empty());
        assert!(parse(&serialize(&Settings {
            recording: none,
            ..Settings::default()
        }))
        .settings
        .recording
        .redact
        .is_empty());
        // Too many or too long patterns, and a value that is no list.
        let many: Vec<String> = (0..MAX_REDACT_PATTERNS + 1)
            .map(|i| format!("\"p{i}\""))
            .collect();
        let long = "x".repeat(crate::rules::MAX_PATTERN_CHARS + 1);
        let report = parse(&format!(
            "[recording]\nredact_patterns = [{}, \"{long}\"]\nredact = \"ip\"\n",
            many.join(", ")
        ));
        assert_eq!(
            report.settings.recording.redact_patterns.len(),
            MAX_REDACT_PATTERNS
        );
        assert_eq!(report.settings.recording.redact, [Category::Secret]);
        assert_eq!(report.notices.len(), 3, "{:?}", report.notices);
    }

    #[test]
    fn own_redaction_patterns_that_do_not_compile_are_kept_with_a_notice() {
        // A backreference (TOML literal string) and an open group.
        let report = parse("[recording]\nredact_patterns = ['(a)\\1', \"ok\", \"(\"]\n");
        assert_eq!(
            report.settings.recording.redact_patterns,
            ["(a)\\1", "ok", "("]
        );
        assert_eq!(report.notices.len(), 1, "{:?}", report.notices);
        assert!(
            report.notices[0].contains("recording.redact_patterns")
                && report.notices[0].contains("(2)"),
            "{:?}",
            report.notices
        );
        // Usable patterns only: no notice.
        let report = parse("[recording]\nredact_patterns = [\"ticket-[0-9]+\"]\n");
        assert!(report.notices.is_empty(), "{:?}", report.notices);
    }

    #[test]
    fn recording_keep_days_is_off_by_default_limited_and_round_trips() {
        assert_eq!(parse("").settings.recording.keep_days, 0);
        assert!(serialize(&Settings::default()).contains("keep_days = 0\n"));
        let report = parse("[recording]\nkeep_days = 30\n");
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        assert_eq!(report.settings.recording.keep_days, 30);
        // Out of range: limited, with a hint; negative means off.
        let report = parse("[recording]\nkeep_days = 100000\n");
        assert_eq!(report.settings.recording.keep_days, MAX_RECORDING_KEEP_DAYS);
        assert_eq!(report.notices.len(), 1);
        let report = parse("[recording]\nkeep_days = -3\n");
        assert_eq!(report.settings.recording.keep_days, 0);
        assert_eq!(report.notices.len(), 1);
        let report = parse("[recording]\nkeep_days = \"7\"\n");
        assert_eq!(report.settings.recording.keep_days, 0);
        assert!(report.notices[0].contains("recording.keep_days"));
        let mut settings = Settings::default();
        settings.recording.keep_days = 14;
        let text = serialize(&settings);
        assert!(
            text.contains("[recording]\nfolder = \"\"\nkeep_days = 14\n"),
            "{text}"
        );
        assert_eq!(parse(&text).settings.recording.keep_days, 14);
        settings.recording.keep_days = u32::MAX;
        assert_eq!(
            settings.clamped().recording.keep_days,
            MAX_RECORDING_KEEP_DAYS
        );
    }

    #[test]
    fn notification_settings_are_read_limited_and_round_trip() {
        let default = parse("").settings.notifications;
        assert!(default.enabled);
        assert!(!default.desktop, "desktop notifications are off by default");
        assert_eq!(default.finished_after_secs, 10);
        // A file from before the switch existed (it always held `enabled = true`): the notice
        // and the tab mark stay on, the desktop part is off.
        let old = parse("[notifications]\nenabled = true\nfinished_after_secs = 10\n");
        assert!(old.notices.is_empty(), "{:?}", old.notices);
        assert!(old.settings.notifications.enabled);
        assert!(!old.settings.notifications.desktop);
        let on = parse("[notifications]\ndesktop = true\n");
        assert!(on.notices.is_empty(), "{:?}", on.notices);
        assert!(on.settings.notifications.desktop);
        let wrong = parse("[notifications]\ndesktop = \"yes\"\n");
        assert!(!wrong.settings.notifications.desktop);
        assert_eq!(wrong.notices.len(), 1, "{:?}", wrong.notices);
        assert!(wrong.notices[0].contains("notifications.desktop"));
        let report = parse("[notifications]\nenabled = false\nfinished_after_secs = 45\n");
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        assert!(!report.settings.notifications.enabled);
        assert_eq!(report.settings.notifications.finished_after_secs, 45);
        // Out of range values are limited, wrong types give the defaults.
        let report = parse("[notifications]\nfinished_after_secs = 0\n");
        assert_eq!(
            report.settings.notifications.finished_after_secs,
            MIN_FINISHED_AFTER_SECS
        );
        assert_eq!(report.notices.len(), 1);
        let report = parse("[notifications]\nfinished_after_secs = 99999\n");
        assert_eq!(
            report.settings.notifications.finished_after_secs,
            MAX_FINISHED_AFTER_SECS
        );
        let report = parse("[notifications]\nfinished_after_secs = \"soon\"\nenabled = 3\n");
        assert_eq!(report.settings.notifications, Notifications::default());
        assert_eq!(report.notices.len(), 2, "{:?}", report.notices);
        assert!(report.notices[0].contains("notifications.finished_after_secs"));
        let report = parse("[notifications]\nfinished_after_secs = 2.5\n");
        assert_eq!(report.settings.notifications.finished_after_secs, 10);
        // Round trip.
        let mut settings = Settings {
            notifications: Notifications {
                enabled: false,
                desktop: true,
                finished_after_secs: 90,
                agents: true,
                agent_quiet_secs: 120,
            },
            ..Settings::default()
        };
        let text = serialize(&settings);
        assert!(text.contains(
            "[notifications]\nenabled = false\ndesktop = true\nfinished_after_secs = 90\n"
        ));
        let report = parse(&text);
        assert_eq!(report.settings, settings);
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        // Written values stay in range even if the struct was filled with nonsense.
        settings.notifications.finished_after_secs = 0;
        assert!(serialize(&settings).contains("finished_after_secs = 1\n"));
        assert_eq!(settings.clamped().notifications.finished_after_secs, 1);
    }

    #[test]
    fn hostile_values_of_the_keys_new_in_3_1_are_refused_or_clamped_and_settle_in_one_round() {
        let keys = [
            "secrets.lock_after_minutes",
            "secrets.lock_on_screen_lock",
            "secrets.max_unlocked_hours",
            "secrets.lock_notice",
            "secrets.pending_minutes",
            "secrets.quick_unlock",
            "secrets.quick_unlock_minutes",
            "secrets.clipboard_clear_seconds",
            "secrets.rotation_days",
            "secrets.script_access",
            "secrets.backup_dir",
            "secrets.backup_weekly",
            "agent.place",
            "agent.plugins",
            "agent.autonomous",
            "agent.hints",
            "agent.reach",
            "agent.keep_history",
            "appearance.accent",
            "general.whats_new",
        ];
        let values = [
            "0",
            "-1",
            "99999999999999999999",
            "9223372036854775807",
            "-9223372036854775808",
            "nan",
            "inf",
            "1e400",
            "1.5",
            "\"\"",
            "\"   \"",
            "\"../../etc\"",
            "\"relative/dir\"",
            "\"/a/../b\"",
            "\"/tab\\there\"",
            "\"\\u202e/x\"",
            "\"#12345\"",
            "[]",
            "[\"../x\", \"ok\", \"ok\"]",
            "[1, 2]",
            "true",
            "{ a = 1 }",
            "\"\"\"\nmulti\n\"\"\"",
        ];
        for key in keys {
            let (table, name) = key.split_once('.').unwrap();
            for value in values {
                let text = format!("[{table}]\n{name} = {value}\n");
                let first = parse(&text);
                let settings = first.settings.clone();
                assert_eq!(settings.clone().clamped(), settings, "{key} = {value}");
                let again = parse(&serialize(&settings));
                assert_eq!(again.settings, settings, "{key} = {value}");
                assert!(
                    again.notices.is_empty(),
                    "{key} = {value}: {:?}",
                    again.notices
                );
                if table == "secrets" && name == "backup_dir" {
                    let dir = &settings.secrets.backup_dir;
                    assert!(dir.is_empty() || dir.starts_with('/'), "{value}: {dir:?}");
                    assert!(!dir.chars().any(char::is_control), "{value}: {dir:?}");
                }
            }
        }
    }

    #[test]
    fn the_agent_settings_default_to_the_channel_and_round_trip() {
        use crate::modules::ai::rights::{AgentReach, ExecPlace};
        let defaults = Settings::default();
        assert_eq!(defaults.agent.place, ExecPlace::Channel);
        assert!(defaults.agent.plugins.is_empty());
        assert!(!defaults.agent.autonomous && defaults.agent.hints);
        assert_eq!(defaults.agent.reach, AgentReach::One);
        let report = parse("[agent]\nautonomous = true\nhints = false\nreach = \"all\"\n");
        assert!(report.settings.agent.autonomous && !report.settings.agent.hints);
        assert_eq!(report.settings.agent.reach, AgentReach::All);
        let again = parse(&serialize(&report.settings));
        assert_eq!(again.settings.agent, report.settings.agent);
        let report = parse("[agent]\nreach = \"several\"\n");
        assert_eq!(report.settings.agent.reach, AgentReach::One);
        let report = parse("[agent]\nplace = \"pane\"\nplugins = [\"weather\", \"ops-tools\"]\n");
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        assert_eq!(report.settings.agent.place, ExecPlace::Pane);
        assert_eq!(report.settings.agent.plugins, ["weather", "ops-tools"]);
        let again = parse(&serialize(&report.settings));
        assert_eq!(again.settings.agent.place, ExecPlace::Pane);
        assert_eq!(again.settings.agent.plugins, ["weather", "ops-tools"]);
        // A value that is no place, and a plugin name that is no id, are refused with a notice.
        let report = parse("[agent]\nplace = \"elsewhere\"\nplugins = [\"../x\", \"ok\"]\n");
        assert_eq!(report.settings.agent.place, ExecPlace::Channel);
        assert_eq!(report.settings.agent.plugins, ["ok"]);
        assert!(!report.notices.is_empty());
    }

    #[test]
    fn the_history_of_an_ended_session_is_asked_about_by_default() {
        use crate::modules::ai::rights::KeepHistory;
        assert_eq!(Settings::default().agent.keep_history, KeepHistory::Ask);
        for keep in KeepHistory::ALL {
            let text = format!("[agent]\nkeep_history = \"{}\"\n", keep.id());
            let report = parse(&text);
            assert!(report.notices.is_empty(), "{:?}", report.notices);
            assert_eq!(report.settings.agent.keep_history, keep);
            let again = parse(&serialize(&report.settings));
            assert_eq!(again.settings.agent.keep_history, keep);
        }
        // Anything else falls back with a notice.
        let report = parse("[agent]\nkeep_history = \"always\"\n");
        assert_eq!(report.settings.agent.keep_history, KeepHistory::Ask);
        assert!(!report.notices.is_empty());
    }

    #[test]
    fn agent_quiet_secs_is_zero_or_within_its_limits() {
        assert_eq!(
            Settings::default().notifications.agent_quiet_secs,
            DEFAULT_AGENT_QUIET_SECS
        );
        let report = parse("[notifications]\nagent_quiet_secs = 0\n");
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        assert_eq!(report.settings.notifications.agent_quiet_secs, 0);
        let report = parse("[notifications]\nagent_quiet_secs = 300\n");
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        assert_eq!(report.settings.notifications.agent_quiet_secs, 300);
        // Too short or too long: limited, with a notice.
        let report = parse("[notifications]\nagent_quiet_secs = 2\n");
        assert_eq!(
            report.settings.notifications.agent_quiet_secs,
            MIN_AGENT_QUIET_SECS
        );
        assert_eq!(report.notices.len(), 1, "{:?}", report.notices);
        assert!(report.notices[0].contains("notifications.agent_quiet_secs"));
        let report = parse("[notifications]\nagent_quiet_secs = -5\n");
        assert_eq!(
            report.settings.notifications.agent_quiet_secs,
            MIN_AGENT_QUIET_SECS
        );
        let report = parse("[notifications]\nagent_quiet_secs = 99999\n");
        assert_eq!(
            report.settings.notifications.agent_quiet_secs,
            MAX_AGENT_QUIET_SECS
        );
        // A wrong type: the default.
        let report = parse("[notifications]\nagent_quiet_secs = \"soon\"\n");
        assert_eq!(
            report.settings.notifications.agent_quiet_secs,
            DEFAULT_AGENT_QUIET_SECS
        );
        assert_eq!(report.notices.len(), 1);
        // Written and clamped values keep 0 and stay in range.
        let mut settings = Settings::default();
        settings.notifications.agent_quiet_secs = 0;
        assert!(serialize(&settings).contains("agents = true\nagent_quiet_secs = 0\n"));
        assert_eq!(settings.clone().clamped().notifications.agent_quiet_secs, 0);
        settings.notifications.agent_quiet_secs = 3;
        assert!(serialize(&settings).contains("agent_quiet_secs = 10\n"));
        assert_eq!(
            settings.clone().clamped().notifications.agent_quiet_secs,
            10
        );
        settings.notifications.agent_quiet_secs = u32::MAX;
        assert_eq!(settings.clamped().notifications.agent_quiet_secs, 3600);
    }

    #[test]
    fn the_keys_of_2_3_are_known_and_invalid_values_get_one_notice_each() {
        // Valid values: read without a notice (no "unknown key"), and written back.
        let text = "[terminal]\nlink_modifier = \"ctrl_shift\"\nfiles_follow = false\n\
                    [notifications]\nagents = false\nagent_quiet_secs = 120\n";
        let report = parse(text);
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        let s = &report.settings;
        assert_eq!(s.terminal.link_modifier, LinkModifier::CtrlShift);
        assert!(!s.terminal.files_follow && !s.notifications.agents);
        assert_eq!(s.notifications.agent_quiet_secs, 120);
        assert_eq!(parse(&serialize(s)).settings, report.settings);
        // Invalid values: the default and one notice naming the key (what --check-config prints).
        let text = "[terminal]\nlink_modifier = \"alt\"\nfiles_follow = \"yes\"\n\
                    [notifications]\nagents = 1\n";
        let report = parse(text);
        assert_eq!(report.settings, Settings::default());
        assert_eq!(report.notices.len(), 3, "{:?}", report.notices);
        for key in [
            "terminal.link_modifier",
            "terminal.files_follow",
            "notifications.agents",
        ] {
            assert!(
                report.notices.iter().any(|n| n.contains(key)),
                "{key}: {:?}",
                report.notices
            );
        }
    }

    #[test]
    fn log_level_setting_is_read_and_defaults_to_info() {
        assert_eq!(parse("").settings.general.log_level, LogLevelSetting::Info);
        assert_eq!(
            Settings::default().general.log_level,
            LogLevelSetting::default()
        );
        for level in LogLevelSetting::ALL {
            let report = parse(&format!("[general]\nlog_level = \"{}\"\n", level.id()));
            assert_eq!(report.settings.general.log_level, *level);
            assert!(report.notices.is_empty());
        }
        assert_eq!(
            parse("[general]\nlog_level = \"TRACE\"\n")
                .settings
                .general
                .log_level,
            LogLevelSetting::Trace
        );
        for bad in ["\"loud\"", "3", "true"] {
            let report = parse(&format!("[general]\nlog_level = {bad}\n"));
            assert_eq!(
                report.settings.general.log_level,
                LogLevelSetting::Info,
                "{bad}"
            );
            assert_eq!(report.notices.len(), 1, "{bad}");
        }
        assert!(serialize(&Settings::default()).contains("log_level = \"info\"\n"));
    }

    #[test]
    fn animations_setting_is_read_and_defaults_to_on() {
        assert!(parse("").settings.general.animations);
        assert!(
            !parse("[general]\nanimations = false\n")
                .settings
                .general
                .animations
        );
        let report = parse("[general]\nanimations = \"yes\"\n");
        assert!(
            report.settings.general.animations,
            "an invalid value gives the default"
        );
        assert_eq!(report.notices.len(), 1);
        assert!(serialize(&Settings::default()).contains("animations = true\n"));
    }

    #[test]
    fn round_trip() {
        for settings in [Settings::default(), custom()] {
            let text = serialize(&settings);
            let report = parse(&text);
            assert_eq!(report.notices, Vec::<String>::new(), "{text}");
            assert_eq!(report.settings, settings);
            // Writing again gives the same text.
            assert_eq!(serialize(&report.settings), text);
        }
    }

    #[test]
    fn parses_hand_written_file() {
        let text = "version = 1 # schema\n[general]\nlanguage = 'de'\ncheck_updates = false\n\n\
                    [appearance]\nfont_size = 16 # integer is fine\nscheme = \"PATINA-LIGHT\"\n\
                    [terminal]\nscrollback_lines = 500\n[keys]\nnew-tab = \"ctrl+t\"\n\"split-below\" = \"ctrl+o\"\n";
        let report = parse(text);
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        let s = report.settings;
        assert_eq!(s.general.language, LanguageSetting::German);
        assert!(!s.general.check_updates);
        assert_eq!(s.appearance.font_size, 16.0);
        assert_eq!(s.appearance.scheme, SchemeSetting::PatinaLight);
        assert_eq!(s.terminal.scrollback_lines, 500);
        assert_eq!(s.keys.get("new-tab").map(String::as_str), Some("ctrl+t"));
        assert_eq!(
            s.keys.get("split-below").map(String::as_str),
            Some("ctrl+o")
        );
    }

    #[test]
    fn an_empty_shortcut_means_none_and_survives_a_save() {
        let report = parse("[keys]\ncontext_menu = \"\"\n");
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        assert_eq!(
            report.settings.keys.get("context_menu").map(String::as_str),
            Some("")
        );
        let written = serialize(&report.settings);
        assert!(written.contains("context_menu = \"\""), "{written}");
        assert_eq!(parse(&written).settings.keys, report.settings.keys);
        // An empty action name is still refused.
        let report = parse("[keys]\n\"\" = \"ctrl+t\"\n");
        assert!(report.settings.keys.is_empty());
        assert_eq!(report.notices.len(), 1, "{:?}", report.notices);
    }

    #[test]
    fn invalid_values_fall_back_to_defaults_with_one_notice_each() {
        let text = "[general]\nlanguage = \"klingon\"\ncheck_updates = \"yes\"\nrestore_session = 1\n\
                    [appearance]\nscheme = 3\nfont_family = true\nfont_size = \"big\"\n\
                    [terminal]\ncursor_shape = \"star\"\ncursor_blink = 0.5\nscrollback_lines = 1.5\ncopy_on_select = \"\"\n\
                    [keys]\nnew-tab = 5\n";
        let report = parse(text);
        assert_eq!(report.settings, Settings::default());
        assert_eq!(report.notices.len(), 11, "{:?}", report.notices);
        assert!(report.notices[0].contains("general.language"));
    }

    #[test]
    fn out_of_range_numbers_are_limited() {
        let report = parse("[appearance]\nfont_size = 500\n[terminal]\nscrollback_lines = -5\n");
        assert_eq!(report.settings.appearance.font_size, MAX_FONT_SIZE);
        assert_eq!(report.settings.terminal.scrollback_lines, 0);
        assert_eq!(report.notices.len(), 2);
        let report =
            parse("[appearance]\nfont_size = 1\n[terminal]\nscrollback_lines = 99999999999\n");
        assert_eq!(report.settings.appearance.font_size, MIN_FONT_SIZE);
        assert_eq!(
            report.settings.terminal.scrollback_lines,
            MAX_SCROLLBACK_LINES
        );
        // Values at the limits are fine.
        let report =
            parse("[appearance]\nfont_size = 8.0\n[terminal]\nscrollback_lines = 100000\n");
        assert!(report.notices.is_empty());
        // Huge float: parsed as infinity → invalid, not a limit.
        assert_eq!(
            parse("[appearance]\nfont_size = 1e999\n")
                .settings
                .appearance
                .font_size,
            DEFAULT_FONT_SIZE
        );
    }

    #[test]
    fn background_opacity_is_read_limited_and_written() {
        let report = parse("");
        assert_eq!(report.settings.appearance.background_opacity, 100);
        assert!(!report.settings.appearance.blur);
        let report = parse("[appearance]\nbackground_opacity = 80\nblur = true\n");
        assert_eq!(report.settings.appearance.background_opacity, 80);
        assert!(report.settings.appearance.blur);
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        // Out of range is cut to the limits, with a notice.
        let report = parse("[appearance]\nbackground_opacity = 5\n");
        assert_eq!(report.settings.appearance.background_opacity, MIN_OPACITY);
        assert!(!report.notices.is_empty());
        let report = parse("[appearance]\nbackground_opacity = 250\n");
        assert_eq!(report.settings.appearance.background_opacity, MAX_OPACITY);
        // A fraction, NaN or text is no valid value: the default stays.
        for bad in ["0.8", "nan", "\"80 %\"", "-1"] {
            let report = parse(&format!("[appearance]\nbackground_opacity = {bad}\n"));
            let opacity = report.settings.appearance.background_opacity;
            assert!(
                opacity == 100 || (bad == "-1" && opacity == MIN_OPACITY),
                "{bad}: {opacity}"
            );
            assert!(!report.notices.is_empty(), "{bad}");
        }
        let report = parse("[appearance]\nblur = \"yes\"\n");
        assert!(!report.settings.appearance.blur && !report.notices.is_empty());
        // Software rendering: off by default, read and written like blur.
        assert!(!parse("").settings.appearance.software_rendering);
        let report = parse("[appearance]\nsoftware_rendering = true\n");
        assert!(report.settings.appearance.software_rendering && report.notices.is_empty());
        let report = parse("[appearance]\nsoftware_rendering = 1\n");
        assert!(!report.settings.appearance.software_rendering && !report.notices.is_empty());
        assert!(
            serialize(&Settings::default()).contains("blur = false\nsoftware_rendering = false\n")
        );
        let mut on = Settings::default();
        on.appearance.software_rendering = true;
        assert!(
            parse(&serialize(&on))
                .settings
                .appearance
                .software_rendering
        );
        let text = serialize(&Settings::default());
        assert!(text.contains("background_opacity = 100\n") && text.contains("blur = false\n"));
        let mut settings = Settings::default();
        settings.appearance.background_opacity = 3;
        assert_eq!(
            settings.clamped().appearance.background_opacity,
            MIN_OPACITY
        );
    }

    #[test]
    fn ui_scale_is_read_limited_and_written() {
        assert_eq!(parse("").settings.appearance.ui_scale, 100);
        let report = parse("[appearance]\nui_scale = 150\n");
        assert_eq!(report.settings.appearance.ui_scale, 150);
        assert!(report.notices.is_empty());
        let report = parse("[appearance]\nui_scale = 500\n");
        assert_eq!(report.settings.appearance.ui_scale, UI_SCALE_MAX);
        assert_eq!(report.notices.len(), 1);
        assert_eq!(
            parse("[appearance]\nui_scale = 10\n")
                .settings
                .appearance
                .ui_scale,
            UI_SCALE_MIN
        );
        let report = parse("[appearance]\nui_scale = \"big\"\n");
        assert_eq!(
            report.settings.appearance.ui_scale, 100,
            "an invalid value gives the default"
        );
        assert_eq!(report.notices.len(), 1);
        assert_eq!(
            parse("[appearance]\nui_scale = 1.5\n")
                .settings
                .appearance
                .ui_scale,
            100
        );
        assert!(serialize(&Settings::default()).contains("ui_scale = 100\n"));
        let mut settings = Settings::default();
        settings.appearance.ui_scale = 9999;
        assert_eq!(settings.clamped().appearance.ui_scale, UI_SCALE_MAX);
    }

    #[test]
    fn the_rules_never_go_into_the_config_file() {
        let mut settings = Settings::default();
        assert_eq!(settings.rules, crate::rules::RuleSet::default());
        assert!(!settings.rules.automatic.enabled);
        settings.rules.list.push(crate::rules::Spec {
            name: "Secret rule".into(),
            ..crate::rules::Spec::default()
        });
        let text = serialize(&settings);
        assert!(!text.contains("[[rule]]") && !text.contains("Secret rule"));
        assert!(!serialize_portable(&settings).contains("Secret rule"));
        assert_eq!(
            parse(&text).settings.rules,
            crate::rules::RuleSet::default()
        );
    }

    #[test]
    fn the_hidden_menu_entries_round_trip_and_bad_ids_are_left_out() {
        let report = parse(include_str!("../fuzz/corpus/config/menu-seed"));
        assert_eq!(
            report.settings.menu.hidden,
            ["copy", "block.run_again", "future.thing"],
            "unknown but well-formed ids stay, duplicates go"
        );
        assert_eq!(report.notices.len(), 1, "{:?}", report.notices);
        assert!(report.notices[0].contains("Bad Id"), "{:?}", report.notices);
        let text = serialize(&report.settings);
        assert!(text.contains("[menu]\nhidden = [\n"), "{text}");
        assert_eq!(parse(&text).settings, report.settings);
        assert!(parse(&text).notices.is_empty());
        // Written also when empty, read back empty.
        let empty = serialize(&Settings::default());
        assert!(empty.contains("[menu]\nhidden = []\n"), "{empty}");
        assert!(parse(&empty).settings.menu.hidden.is_empty());
        // Not a list: the value of the base, with a notice.
        let report = parse("[menu]\nhidden = \"copy\"\n");
        assert!(report.settings.menu.hidden.is_empty());
        assert_eq!(report.notices.len(), 1);
        // At most 64.
        let many: Vec<String> = (0..65).map(|n| format!("\"id{n}\"")).collect();
        let report = parse(&format!("[menu]\nhidden = [{}]\n", many.join(", ")));
        assert_eq!(report.settings.menu.hidden.len(), MAX_MENU_HIDDEN);
        assert_eq!(report.notices.len(), 1, "{:?}", report.notices);
        let mut long = Settings::default();
        long.menu.hidden = (0..70).map(|n| format!("id{n}")).collect();
        assert_eq!(long.clamped().menu.hidden.len(), MAX_MENU_HIDDEN);
        // Exported with the settings (no device key) and read over another base.
        let mut settings = Settings::default();
        settings.menu.hidden = vec!["pane.split.down".into(), "blocks.copy-command".into()];
        let portable = serialize_portable(&settings);
        assert!(portable.contains("\"pane.split.down\""), "{portable}");
        assert_eq!(
            parse_over(&portable, &Settings::default()).settings.menu,
            settings.menu
        );
    }

    #[test]
    fn menu_ids_are_short_lowercase_words() {
        for good in [
            "copy",
            "blocks.run-again",
            "a",
            "copy-x",
            "x9_.y",
            "a".repeat(48).as_str(),
        ] {
            assert!(menu_id_ok(good), "{good}");
        }
        for bad in [
            "",
            "Copy",
            "9copy",
            "_copy",
            ".copy",
            "co py",
            "copy x",
            "kopie\u{e4}",
            "a".repeat(49).as_str(),
        ] {
            assert!(!menu_id_ok(bad), "{bad}");
        }
    }

    #[test]
    fn clamped_limits_ui_values() {
        let mut settings = Settings::default();
        settings.appearance.font_size = f32::NAN;
        settings.terminal.scrollback_lines = u32::MAX;
        let settings = settings.clamped();
        assert_eq!(settings.appearance.font_size, DEFAULT_FONT_SIZE);
        assert_eq!(settings.terminal.scrollback_lines, MAX_SCROLLBACK_LINES);
        let mut settings = Settings::default();
        settings.appearance.font_size = 3.0;
        assert_eq!(settings.clamped().appearance.font_size, MIN_FONT_SIZE);
    }

    #[test]
    fn unknown_keys_sections_and_duplicates_are_reported() {
        let report = parse("colour = 1\n[general]\nlanguage = \"de\"\nfoo = 1\nlanguage = \"en\"\n[nonsense]\na = 1\nb = 2\n");
        assert_eq!(
            report.settings.general.language,
            LanguageSetting::German,
            "first wins"
        );
        // colour, general.foo, duplicate language, [nonsense] (its keys stay silent)
        assert_eq!(report.notices.len(), 4, "{:?}", report.notices);
    }

    #[test]
    fn unknown_version_uses_known_keys_and_warns() {
        let report = parse(
            "version = 7\n[general]\ncheck_updates = false\nfuture_thing = 1\n[future]\nx = 1\n",
        );
        assert!(!report.settings.general.check_updates);
        assert_eq!(report.notices.len(), 3, "{:?}", report.notices);
        assert!(report.notices[0].contains('7'));
        // Missing version is fine; a broken one is reported.
        assert!(parse("[general]\ncheck_updates = true\n")
            .notices
            .is_empty());
        assert_eq!(parse("version = \"one\"\n").notices.len(), 1);
        assert_eq!(parse("version = 0\n").notices.len(), 1);
    }

    #[test]
    fn an_old_outer_pq_only_key_loads_without_a_notice_and_is_not_written_again() {
        let report = parse("[sharing]\nguest_minutes = 30\nouter_pq_only = false\n");
        assert_eq!(report.notices, Vec::<String>::new());
        assert_eq!(report.settings.sharing.guest_minutes, 30);
        assert!(!serialize(&report.settings).contains("outer_pq_only"));
    }

    #[test]
    fn the_lock_time_of_the_vault_is_read_leniently_and_written_back() {
        assert_eq!(parse("").settings.secrets.lock_after_minutes, 15);
        let report = parse("[secrets]\nlock_after_minutes = 30\n");
        assert_eq!(report.notices, Vec::<String>::new());
        assert_eq!(report.settings.secrets.lock_after_minutes, 30);
        assert!(serialize(&report.settings).contains("[secrets]\nlock_after_minutes = 30\n"));
        // Out of range: limited with a notice; not a number: the default with a notice.
        let report = parse("[secrets]\nlock_after_minutes = 0\n");
        assert_eq!(report.settings.secrets.lock_after_minutes, 1);
        assert_eq!(report.notices.len(), 1);
        let report = parse("[secrets]\nlock_after_minutes = 100000\n");
        assert_eq!(report.settings.secrets.lock_after_minutes, 240);
        let report = parse("[secrets]\nlock_after_minutes = \"soon\"\nunknown = 1\n");
        assert_eq!(report.settings.secrets.lock_after_minutes, 15);
        assert_eq!(report.notices.len(), 2, "{:?}", report.notices);
    }

    #[test]
    fn the_level_for_scripts_is_read_leniently_and_written_back() {
        use crate::modules::secrets::vault::Approval;
        assert_eq!(parse("").settings.secrets.script_access, Approval::Confirm);
        for (text, level) in [
            ("free", Approval::Free),
            (" Confirm ", Approval::Confirm),
            ("confirm_touch", Approval::ConfirmTouch),
            ("CONFIRM-TOUCH", Approval::ConfirmTouch),
            ("blocked", Approval::Blocked),
        ] {
            let report = parse(&format!("[secrets]\nscript_access = \"{text}\"\n"));
            assert_eq!(report.notices, Vec::<String>::new(), "{text}");
            assert_eq!(report.settings.secrets.script_access, level, "{text}");
            let written = serialize(&report.settings);
            assert!(
                written.contains(&format!("script_access = \"{}\"\n", level.id())),
                "{written}"
            );
            assert_eq!(parse(&written).settings.secrets.script_access, level);
        }
        // Unknown or not text: the default (confirm) with a notice, never "free".
        for bad in ["\"always\"", "1", "true", "\"\""] {
            let report = parse(&format!("[secrets]\nscript_access = {bad}\n"));
            assert_eq!(
                report.settings.secrets.script_access,
                Approval::Confirm,
                "{bad}"
            );
            assert_eq!(report.notices.len(), 1, "{bad}: {:?}", report.notices);
        }
    }

    #[test]
    fn keepass_files_are_paths_only_and_read_back() {
        assert!(parse("").settings.secrets.kdbx_files.is_empty());
        let report = parse(
            "[secrets]\nkdbx_files = [\"/home/ops/work.kdbx\", \"/home/ops/home.kdbx\\t/media/key/home.keyx\", \"relative.kdbx\", \"/home/ops/work.kdbx\", \"/a\\t/b\\t/c\"]\n",
        );
        assert_eq!(
            report.settings.secrets.kdbx_files,
            [
                "/home/ops/work.kdbx",
                "/home/ops/home.kdbx\t/media/key/home.keyx"
            ]
        );
        assert_eq!(report.notices.len(), 2, "{:?}", report.notices);
        let written = serialize(&report.settings);
        assert!(
            written.contains(
                "kdbx_files = [\n    \"/home/ops/work.kdbx\",\n    \"/home/ops/home.kdbx\\t/media/key/home.keyx\""
            ) || written.contains("\"/home/ops/home.kdbx\\t/media/key/home.keyx\""),
            "{written}"
        );
        let again = parse(&written);
        assert_eq!(again.settings.secrets, report.settings.secrets);
        assert!(again.notices.is_empty(), "{:?}", again.notices);
        // Not a list: the base's, with a notice; more than 16: cut.
        let report = parse("[secrets]\nkdbx_files = \"/home/ops/work.kdbx\"\n");
        assert!(report.settings.secrets.kdbx_files.is_empty());
        assert_eq!(report.notices.len(), 1);
        let many: Vec<String> = (0..20).map(|n| format!("\"/k/{n}.kdbx\"")).collect();
        let report = parse(&format!("[secrets]\nkdbx_files = [{}]\n", many.join(", ")));
        assert_eq!(
            report.settings.secrets.kdbx_files.len(),
            crate::modules::secrets::sources::MAX_FILES
        );
    }

    #[test]
    fn syntax_errors_skip_only_the_bad_line() {
        let report = parse("[general]\ncheck_updates = false\nlanguage = \"de\" garbage\n= 5\nrestore_session = \"unterminated\n[appearance\n");
        assert!(!report.settings.general.check_updates);
        assert_eq!(report.settings.general.language, LanguageSetting::Auto);
        assert_eq!(report.notices.len(), 4, "{:?}", report.notices);
    }

    #[test]
    fn string_escapes() {
        let text = "[appearance]\nfont_family = \"a b\\\\c\\\"d\\u00e4\\u0041\"\n";
        assert_eq!(
            parse(text).settings.appearance.font_family.as_deref(),
            Some("a b\\c\"d\u{e4}A")
        );
        // Bad escapes, surrogates and raw control characters are syntax errors.
        for bad in [
            "\"\\q\"",
            "\"\\uD800\"",
            "\"\\u12\"",
            "\"a\u{1}b\"",
            "\"abc",
        ] {
            let report = parse(&format!("[appearance]\nfont_family = {bad}\n"));
            assert_eq!(report.notices.len(), 1, "{bad:?}");
            assert_eq!(report.settings.appearance.font_family, None, "{bad:?}");
        }
        // Control characters are always written escaped; a font name with them is not accepted back.
        let mut settings = Settings::default();
        settings.appearance.font_family = Some("x\u{1}\u{7f}\n\r\"y".to_owned());
        let text = serialize(&settings);
        assert!(
            !text.contains('\u{1}')
                && !text.contains('\u{7f}')
                && text.matches('\n').count() == text.lines().count()
        );
        assert_eq!(parse(&text).settings.appearance.font_family, None);
        let mut settings = Settings::default();
        settings.appearance.font_family = Some("quote\" back\\slash".to_owned());
        assert_eq!(parse(&serialize(&settings)).settings, settings);
    }

    #[test]
    fn keys_table_limits() {
        let mut text = String::from("[keys]\n");
        for index in 0..(MAX_KEY_ENTRIES + 10) {
            text.push_str(&format!("a{index} = \"ctrl+x\"\n"));
        }
        // An invalid value (an empty one means "no shortcut" and is valid).
        text.push_str("bad = 5\n");
        let report = parse(&text);
        assert_eq!(report.settings.keys.len(), MAX_KEY_ENTRIES);
        assert!(report.notices.len() >= 2);
    }

    #[test]
    fn garbage_never_panics() {
        let samples: Vec<String> = vec![
            "\u{0}\u{1}\u{2}".into(),
            "[".into(),
            "]]]".into(),
            "[[a]]".into(),
            "=".into(),
            "\"".into(),
            "'".into(),
            "\"\\".into(),
            "\"\\u".into(),
            "a = ".into(),
            "a = #".into(),
            "a = [1,2]".into(),
            "a = {b=1}".into(),
            "a = 1e".into(),
            "a = +-+".into(),
            "a = ....".into(),
            "a = nan".into(),
            "a = inf".into(),
            "a = 99999999999999999999999".into(),
            "\"\" = \"\"".into(),
            "[general]\nlanguage".into(),
            "é = ü\n[ä]\n".into(),
            "\r\n\r\r\n".into(),
            "a".repeat(100_000),
            "[general]\n".to_owned() + &"x = 1\n".repeat(10_000),
        ];
        for sample in &samples {
            let report = parse(sample);
            assert!(report.notices.len() <= MAX_NOTICES);
        }
        // Pseudo-random byte soup from a simple generator (deterministic).
        let alphabet: Vec<char> = "[]=\"'\\#.+-eE0123456789 \t\n\rabcdefxyz_é{}ntu"
            .chars()
            .collect();
        let mut state = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..2000 {
            let mut text = String::new();
            for _ in 0..(state % 120) {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                text.push(alphabet[(state >> 33) as usize % alphabet.len()]);
            }
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let report = parse(&text);
            // Whatever came out must be valid, and writing it back loses nothing.
            assert_eq!(
                report.settings.clone().clamped(),
                report.settings,
                "{text:?}"
            );
            assert_eq!(
                parse(&serialize(&report.settings)).settings,
                report.settings,
                "{text:?}"
            );
            assert_eq!(
                parse_onto(&serialize(&report.settings), &Settings::default()).dropped,
                0,
                "{text:?}"
            );
        }
    }

    #[test]
    fn path_resolution() {
        let p = |x: Option<&str>, h: Option<&str>| path_from(x.map(Into::into), h.map(Into::into));
        assert_eq!(
            p(Some("/x/cfg"), Some("/home/u")),
            Some(PathBuf::from("/x/cfg/patina/config.toml"))
        );
        assert_eq!(
            p(None, Some("/home/u")),
            Some(PathBuf::from("/home/u/.config/patina/config.toml"))
        );
        assert_eq!(
            p(Some(""), Some("/home/u")),
            Some(PathBuf::from("/home/u/.config/patina/config.toml"))
        );
        assert_eq!(
            p(Some("relative"), Some("/home/u")),
            Some(PathBuf::from("/home/u/.config/patina/config.toml"))
        );
        assert_eq!(p(None, None), None);
        assert_eq!(p(None, Some("")), None);
        assert_eq!(
            p(None, Some("relative/home")),
            None,
            "a relative HOME would put the file under the current directory"
        );
        assert_eq!(p(Some("relative"), Some("relative/home")), None);
        // A value that is not UTF-8 is still a path.
        use std::os::unix::ffi::OsStringExt;
        let raw = std::ffi::OsString::from_vec(b"/home/caf\xe9".to_vec());
        assert_eq!(
            path_from(None, Some(raw.clone())),
            Some(PathBuf::from(raw).join(".config/patina/config.toml"))
        );
    }

    #[test]
    fn save_creates_private_directory_and_file() {
        let temp = TempDir::new();
        let path = temp.0.join("nested").join("patina").join("config.toml");
        save_to(&path, &custom()).unwrap();
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        assert_eq!(mode(path.parent().unwrap().parent().unwrap()), 0o700);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# Patina settings"));
        let report = load_from(&path);
        assert!(report.notices.is_empty());
        assert_eq!(report.settings, custom());
        // No temp files are left behind: the config file and settings.toml.
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 2);
    }

    #[test]
    fn save_overwrites_and_tightens_permissions() {
        let temp = TempDir::new();
        let path = temp.0.join("config.toml");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
        save_to(&path, &Settings::default()).unwrap();
        assert_eq!(mode(&path), 0o600);
        assert!(fs::read_to_string(&path).unwrap().contains("version = 1"));
    }

    #[test]
    fn save_replaces_a_symlink_instead_of_following_it() {
        let temp = TempDir::new();
        let target = temp.0.join("target.txt");
        fs::write(&target, "precious").unwrap();
        let path = temp.0.join("config.toml");
        std::os::unix::fs::symlink(&target, &path).unwrap();
        save_to(&path, &Settings::default()).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "precious");
        assert!(!fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(fs::read_to_string(&path).unwrap().contains("[general]"));
    }

    #[test]
    fn save_tightens_an_existing_directory() {
        let temp = TempDir::new();
        let dir = temp.0.join("patina");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        save_to(&dir.join("config.toml"), &Settings::default()).unwrap();
        assert_eq!(mode(&dir), 0o700);
    }

    #[test]
    fn save_survives_stale_temp_files() {
        let temp = TempDir::new();
        let path = temp.0.join("config.toml");
        let victim = temp.0.join("victim.txt");
        fs::write(&victim, "precious").unwrap();
        // Leftovers with the names the next saves will use (as after a crash plus PID reuse),
        // one of them a symbolic link that must not be followed.
        let next = TEMP_COUNTER.with(std::cell::Cell::get);
        for n in next..next + 32 {
            let stale = temp_path(&temp.0, &path, n);
            if n == next {
                std::os::unix::fs::symlink(&victim, &stale).unwrap();
            } else {
                fs::write(&stale, "stale").unwrap();
            }
        }
        save_to(&path, &custom()).unwrap();
        assert_eq!(load_from(&path).settings, custom());
        assert_eq!(fs::read_to_string(&victim).unwrap(), "precious");
        assert_eq!(mode(&path), 0o600);
    }

    #[test]
    fn save_backs_up_a_file_it_cannot_keep() {
        let cases: Vec<(&str, Vec<u8>)> = vec![
            (
                "latin-1 byte",
                b"[appearance]\nfont_family = \"Caf\xe9 Mono\"\n".to_vec(),
            ),
            (
                "too large",
                [
                    b"version = 1\n".as_slice(),
                    vec![b'#'; MAX_FILE_BYTES as usize].as_slice(),
                ]
                .concat(),
            ),
            ("only syntax errors", b"this is not toml\n[[[\n".to_vec()),
            (
                "underscore number",
                b"[terminal]\nscrollback_lines = 1_000\ncursor_blink = true\n".to_vec(),
            ),
            (
                "array",
                b"[general]\ncheck_updates = false\nlanguages = [\"de\", \"en\"]\n".to_vec(),
            ),
            (
                "newer schema",
                b"version = 2\n[general]\ncheck_updates = false\n".to_vec(),
            ),
            ("unknown setting", b"[general]\ncolour = \"red\"\n".to_vec()),
            (
                "own comment",
                b"[general]\n# my note\ncheck_updates = false # off\n".to_vec(),
            ),
            ("only a comment", b"# just a comment\n".to_vec()),
            ("unknown section", b"[profiles]\nname = \"work\"\n".to_vec()),
            (
                "duplicate",
                b"[general]\ncheck_updates = false\ncheck_updates = true\n".to_vec(),
            ),
        ];
        for (case, original) in cases {
            let temp = TempDir::new();
            let path = temp.0.join("patina").join("config.toml");
            fs::create_dir(path.parent().unwrap()).unwrap();
            fs::write(&path, &original).unwrap();
            let mut backups = Backups::default();
            let saved = save(&path, &custom(), &mut backups).unwrap();
            let backup = temp.0.join("patina").join("config.toml.bak");
            assert_eq!(saved, Saved::BackedUp(backup.clone()), "{case}");
            assert!(
                saved
                    .notice(SavedFile::Config)
                    .unwrap()
                    .contains("config.toml.bak"),
                "{case}"
            );
            assert_eq!(fs::read(&backup).unwrap(), original, "{case}");
            assert_eq!(mode(&backup), 0o600, "{case}");
            assert_eq!(load_from(&path).settings, custom(), "{case}");
            // The rewritten file is Patina's own: the next save needs no backup.
            assert_eq!(
                save(&path, &Settings::default(), &mut backups).unwrap(),
                Saved::Written,
                "{case}"
            );
            assert_eq!(fs::read(&backup).unwrap(), original, "{case}");
        }
    }

    #[test]
    fn save_needs_no_backup_for_missing_clean_or_merely_invalid_files() {
        let temp = TempDir::new();
        let path = temp.0.join("config.toml");
        let mut backups = Backups::default();
        assert_eq!(
            save(&path, &custom(), &mut backups).unwrap(),
            Saved::Written,
            "missing"
        );
        // A well-formed but unknown choice (`language = "klingon"`) may be a later version's id:
        // see `unknown_choices_of_a_later_version_count_as_dropped`.
        for text in [
            "",
            "[appearance]\nfont_size = \"big\"\n[general]\nlanguage = 5\n",
            "[terminal]\ncursor_shape = \"Not an id!\"\n",
            "version = 0\n",
        ] {
            fs::write(&path, text).unwrap();
            assert_eq!(
                save(&path, &custom(), &mut backups).unwrap(),
                Saved::Written,
                "{text:?}"
            );
        }
        assert!(!backup_path(&path).exists());
    }

    #[test]
    fn backup_from_this_run_is_never_overwritten() {
        let temp = TempDir::new();
        let path = temp.0.join("config.toml");
        let backup = backup_path(&path);
        assert_eq!(backup, temp.0.join("config.toml.bak"));
        // A backup from an earlier run is replaced.
        fs::write(&backup, "older run").unwrap();
        fs::write(&path, "first = broken\n").unwrap();
        let mut backups = Backups::default();
        assert_eq!(
            save(&path, &custom(), &mut backups).unwrap(),
            Saved::BackedUp(backup.clone())
        );
        assert_eq!(fs::read_to_string(&backup).unwrap(), "first = broken\n");

        // Broken again in the same run: refused, both files stay as they are.
        fs::write(&path, "second = broken\n").unwrap();
        let err = save(&path, &custom(), &mut backups).unwrap_err();
        assert!(
            matches!(&err, SaveError::BackupInUse(p) if *p == backup),
            "{err:?}"
        );
        assert!(err.notice(SavedFile::Config).contains("config.toml.bak"));
        assert!(err.notice(SavedFile::Snippets).contains("config.toml.bak"));
        assert_ne!(
            err.notice(SavedFile::Config),
            err.notice(SavedFile::Snippets)
        );
        assert_eq!(err.log_reason(), "an earlier backup is in the way");
        assert_eq!(fs::read_to_string(&path).unwrap(), "second = broken\n");
        assert_eq!(fs::read_to_string(&backup).unwrap(), "first = broken\n");

        // Once the backup is moved away, the save goes through with a fresh backup.
        fs::rename(&backup, temp.0.join("kept.bak")).unwrap();
        assert_eq!(
            save(&path, &custom(), &mut backups).unwrap(),
            Saved::BackedUp(backup.clone())
        );
        assert_eq!(fs::read_to_string(&backup).unwrap(), "second = broken\n");

        // A backup that already holds exactly the file is fine (e.g. after a failed write).
        fs::write(&path, "second = broken\n").unwrap();
        assert_eq!(
            save(&path, &custom(), &mut backups).unwrap(),
            Saved::BackedUp(backup.clone())
        );
        assert_eq!(load_from(&path).settings, custom());
    }

    #[test]
    fn a_fifo_or_a_link_at_the_backup_is_replaced_without_waiting_or_following() {
        let temp = TempDir::new();
        let path = temp.0.join("config.toml");
        let backup = backup_path(&path);
        let original = "[general]\n# my note\ncheck_updates = false\n";
        fs::write(&path, original).unwrap();
        // A FIFO at the backup: the save neither waits for a writer nor reads it.
        make_fifo(&backup);
        let (done, finished) = std::sync::mpsc::channel();
        let (file, fifo) = (path.clone(), backup.clone());
        std::thread::spawn(move || {
            let _ = done.send(save(&file, &custom(), &mut Backups::default()));
        });
        // A save that waits for the FIFO waits forever: 30 s tells it apart from a runner that
        // stalls under load.
        let saved = finished
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("the save waited for the FIFO");
        assert_eq!(saved.unwrap(), Saved::BackedUp(fifo));
        assert!(fs::symlink_metadata(&backup).unwrap().file_type().is_file());
        assert_eq!(fs::read_to_string(&backup).unwrap(), original);
        // A link at the backup to a file with the same bytes: not taken as the backup, and
        // the file it points to stays as it was.
        fs::write(&path, original).unwrap();
        fs::remove_file(&backup).unwrap();
        let outside = temp.0.join("outside.txt");
        fs::write(&outside, original).unwrap();
        std::os::unix::fs::symlink(&outside, &backup).unwrap();
        assert_eq!(
            save(&path, &custom(), &mut Backups::default()).unwrap(),
            Saved::BackedUp(backup.clone())
        );
        assert!(fs::symlink_metadata(&backup).unwrap().file_type().is_file());
        assert_eq!(fs::read_to_string(&backup).unwrap(), original);
        assert_eq!(fs::read_to_string(&outside).unwrap(), original);
    }

    #[test]
    fn unreadable_file_is_not_replaced() {
        let temp = TempDir::new();
        // A directory where the file should be cannot be read, so it is not replaced.
        let path = temp.0.join("config.toml");
        fs::create_dir(&path).unwrap();
        let err = save(&path, &Settings::default(), &mut Backups::default()).unwrap_err();
        assert!(matches!(err, SaveError::Io(_)));
        assert!(path.is_dir());
        assert!(!backup_path(&path).exists());
    }

    #[test]
    fn save_reports_errors() {
        let temp = TempDir::new();
        // A file where the directory should be.
        let blocker = temp.0.join("blocker");
        fs::write(&blocker, "x").unwrap();
        assert!(save_to(
            &blocker.join("patina").join("config.toml"),
            &Settings::default()
        )
        .is_err());
    }

    #[test]
    fn load_handles_missing_big_and_binary_files() {
        let temp = TempDir::new();
        let path = temp.0.join("config.toml");
        assert_eq!(
            load_from(&path),
            LoadReport::default(),
            "missing file is normal"
        );
        assert_eq!(reload_from(&path, &Settings::default()), Reload::Missing);

        fs::write(&path, vec![b'#'; (MAX_FILE_BYTES + 10) as usize]).unwrap();
        let report = load_from(&path);
        assert_eq!(report.settings, Settings::default());
        assert_eq!(report.notices.len(), 1);

        fs::write(&path, [0xff, 0xfe, 0x00, 0x80]).unwrap();
        assert_eq!(load_from(&path).notices.len(), 1);

        // A directory instead of a file.
        let dir = temp.0.join("dir");
        fs::create_dir(&dir).unwrap();
        assert_eq!(load_from(&dir).notices.len(), 1);

        // A FIFO is unusable at once (opening it the usual way would wait for a writer).
        let fifo = temp.0.join("fifo.toml");
        make_fifo(&fifo);
        assert!(matches!(
            reload_from(&fifo, &Settings::default()),
            Reload::Unusable(_)
        ));
    }

    #[test]
    fn reload_keeps_current_values_for_invalid_ones() {
        let temp = TempDir::new();
        let path = temp.0.join("config.toml");
        let mut current = Settings::default();
        current.appearance.font_size = 20.0;
        current.general.check_updates = false;
        current
            .keys
            .insert("new-tab".to_owned(), "ctrl+t".to_owned());
        // The plain values are read from settings.toml, the shortcuts from the config file.
        fs::write(&path, "[keys]\nnew-tab = 3\n").unwrap();
        fs::write(
            path.with_file_name("settings.toml"),
            "[appearance]\nfont_size = \"x\"\n[general]\ncheck_updates = 5\nrestore_session = false\n",
        )
        .unwrap();
        let Reload::Loaded(report) = reload_from(&path, &current) else {
            panic!("expected a loaded file")
        };
        assert_eq!(report.settings.appearance.font_size, 20.0);
        assert!(!report.settings.general.check_updates);
        assert!(
            !report.settings.general.restore_session,
            "valid values are applied"
        );
        assert_eq!(
            report.settings.keys.get("new-tab").map(String::as_str),
            Some("ctrl+t")
        );
        assert_eq!(report.notices.len(), 3);

        // A missing key means the default (the user removed the line).
        fs::write(
            path.with_file_name("settings.toml"),
            "[general]\nrestore_session = false\n",
        )
        .unwrap();
        let Reload::Loaded(report) = reload_from(&path, &current) else {
            panic!("expected a loaded file")
        };
        assert_eq!(report.settings.appearance.font_size, DEFAULT_FONT_SIZE);

        // Nothing usable at all: keep everything.
        fs::write(&path, "this is not toml\n[[[\n").unwrap();
        assert!(matches!(reload_from(&path, &current), Reload::Unusable(_)));
        // An empty file is a valid file: all defaults.
        fs::write(&path, "").unwrap();
        assert!(matches!(reload_from(&path, &current), Reload::Loaded(_)));
    }

    #[test]
    fn stamp_changes_with_the_file() {
        let temp = TempDir::new();
        let path = temp.0.join("config.toml");
        assert_eq!(stamp_of(&path), None);
        save_to(&path, &Settings::default()).unwrap();
        let first = stamp_of(&path).unwrap();
        save_to(&path, &custom()).unwrap();
        assert_ne!(stamp_of(&path).unwrap(), first, "size differs at least");
    }

    #[test]
    fn the_poll_only_reports_changes() {
        let t = SystemTime::UNIX_EPOCH;
        let at = |secs: u64, len: u64| Some((t + Duration::from_secs(secs), len));
        // One watched file; `two` adds a second one (the snippets) to the same timer.
        let one = |stamp| vec![stamp];
        let two = |first, second| vec![first, second];
        let mut seen = None;
        // The first look always reports, so a change since startup is not missed.
        assert!(changed(&mut seen, one(at(1, 10))));
        // Quiet while the file stays as it is.
        assert!(!changed(&mut seen, one(at(1, 10))));
        assert!(!changed(&mut seen, one(at(1, 10))));
        // Edited, replaced by a file of the same size, deleted, created again.
        assert!(changed(&mut seen, one(at(2, 10))));
        assert!(changed(&mut seen, one(at(2, 11))));
        assert!(changed(&mut seen, one(None)));
        assert!(!changed(&mut seen, one(None)));
        assert!(changed(&mut seen, one(at(3, 5))));
        // A missing file at the first look is reported once as well.
        let mut seen = None;
        assert!(changed(&mut seen, one(None)));
        assert!(!changed(&mut seen, one(None)));
        // Two files share the timer: a change of either one reports, quiet otherwise.
        let mut seen = None;
        assert!(changed(&mut seen, two(at(1, 1), None)));
        assert!(!changed(&mut seen, two(at(1, 1), None)));
        assert!(
            changed(&mut seen, two(at(1, 1), at(5, 3))),
            "the second file appeared"
        );
        assert!(!changed(&mut seen, two(at(1, 1), at(5, 3))));
        assert!(
            changed(&mut seen, two(at(1, 1), at(6, 3))),
            "the second file was edited"
        );
        assert!(
            changed(&mut seen, two(at(2, 1), at(6, 3))),
            "the first file was edited"
        );
    }

    #[test]
    fn every_scheme_id_is_read_written_and_read_again() {
        use crate::schemes::Scheme;
        for scheme in crate::schemes::BUILT_IN {
            let text = format!("version = 1\n[appearance]\nscheme = \"{}\"\n", scheme.id());
            let settings = parse(&text).settings;
            assert_eq!(
                settings.appearance.scheme,
                SchemeSetting::from_scheme(scheme),
                "{}",
                scheme.id()
            );
            assert_eq!(settings.appearance.scheme.scheme(), Some(scheme));
            let written = serialize(&settings);
            assert!(
                written.contains(&format!("scheme = \"{}\"", scheme.id())),
                "{written}"
            );
            assert_eq!(parse(&written).settings, settings);
        }
        // The old values keep working, in any case; the Patina schemes are never `Named`.
        assert_eq!(
            parse("[appearance]\nscheme = \"patina-light\"\n")
                .settings
                .appearance
                .scheme,
            SchemeSetting::PatinaLight
        );
        assert_eq!(
            parse("[appearance]\nscheme = \"System\"\n")
                .settings
                .appearance
                .scheme,
            SchemeSetting::System
        );
        assert_eq!(
            SchemeSetting::from_scheme(Scheme::PatinaDark),
            SchemeSetting::PatinaDark
        );
        assert_eq!(
            parse("[appearance]\nscheme = \"Deep-Blue\"\n")
                .settings
                .appearance
                .scheme,
            SchemeSetting::Named(Scheme::DeepBlue)
        );
        assert_eq!(SchemeSetting::System.scheme(), None);
    }

    #[test]
    fn an_unknown_scheme_keeps_the_current_one_names_it_and_counts_as_dropped() {
        let mut current = Settings::default();
        current.appearance.scheme = SchemeSetting::from_scheme(crate::schemes::Scheme::Paper);
        let parsed = parse_onto("[appearance]\nscheme = \"patina-dakr\"\n", &current);
        assert_eq!(
            parsed.report.settings.appearance.scheme, current.appearance.scheme,
            "a reload keeps the running scheme"
        );
        assert_eq!(
            parsed.report.notices.len(),
            1,
            "{:?}",
            parsed.report.notices
        );
        assert!(
            parsed.report.notices[0].contains("patina-dakr"),
            "{:?}",
            parsed.report.notices
        );
        assert_eq!(
            parsed.dropped, 1,
            "the typo would be lost by a rewrite: that save needs a backup"
        );
        // At start there is nothing running: the default.
        assert_eq!(
            parse("[appearance]\nscheme = \"patina-dakr\"\n")
                .settings
                .appearance
                .scheme,
            SchemeSetting::PatinaDark
        );
        // Odd characters in the name cannot spoil the notice.
        let report = parse("[appearance]\nscheme = \"a\\u001b[31mb\"\n");
        assert!(report.notices[0].contains("a[31mb") && !report.notices[0].contains('\u{1b}'));
        // A value of the wrong type keeps the current setting, as before.
        let report = parse_onto("[appearance]\nscheme = 3\n", &current).report;
        assert_eq!(report.settings.appearance.scheme, current.appearance.scheme);
    }

    /// A custom scheme that is not there (broken file, renamed, not yet created) keeps its id in the settings:
    /// a save writes it back unchanged instead of replacing it by patina-dark for good.
    #[test]
    fn a_missing_custom_scheme_is_kept_by_its_id() {
        let text = "[appearance]\nscheme = \"custom:not-there\"\n[[profile]]\nname = \"P\"\nscheme = \"custom:not-there\"\n";
        let parsed = parse_onto(text, &Settings::default());
        assert_eq!(parsed.dropped, 0, "nothing is lost");
        assert_eq!(
            parsed.report.notices.len(),
            1,
            "{:?}",
            parsed.report.notices
        );
        let settings = &parsed.report.settings;
        assert_eq!(settings.appearance.scheme.id(), "custom:not-there");
        assert_eq!(
            settings.profiles.list[0].scheme.map(SchemeSetting::id),
            Some("custom:not-there")
        );
        // It looks like Patina Dark meanwhile.
        assert_eq!(
            settings.appearance.scheme.scheme().unwrap().tokens(),
            crate::schemes::Scheme::PatinaDark.tokens()
        );
        let written = serialize(settings);
        assert_eq!(
            written.matches("scheme = \"custom:not-there\"").count(),
            2,
            "{written}"
        );
        assert_eq!(parse_onto(&written, &Settings::default()).dropped, 0);
        // Ids that cannot be a custom scheme get no stand-in.
        assert_eq!(
            parse("[appearance]\nscheme = \"custom:bad name\"\n")
                .settings
                .appearance
                .scheme,
            SchemeSetting::PatinaDark
        );
    }

    #[test]
    fn a_custom_scheme_is_read_by_its_id_and_a_removed_one_is_reported() {
        use crate::schemes::{self, CustomDef, Scheme};
        let custom = schemes::intern(CustomDef {
            id: "custom:cfgtest".into(),
            name: "Cfg Test".into(),
            light: true,
            tokens: *Scheme::Paper.tokens(),
            palette: Scheme::Paper.palette().clone(),
            semantic: schemes::Semantic::NONE,
        })
        .unwrap();
        schemes::set_custom(vec![custom]);
        let text = "[appearance]\nscheme = \"custom:cfgtest\"\n[[profile]]\nname = \"P\"\nscheme = \"CUSTOM:CfgTest\"\n";
        let report = parse(text);
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        assert_eq!(
            report.settings.appearance.scheme,
            SchemeSetting::Named(custom)
        );
        assert_eq!(
            report.settings.profiles.list[0].scheme,
            Some(SchemeSetting::Named(custom))
        );
        assert!(serialize(&report.settings).contains("scheme = \"custom:cfgtest\""));
        schemes::set_custom(Vec::new());
        let gone = parse(text);
        // The id stays configured (shown as Patina Dark); the real scheme is picked up again when it is back.
        assert_eq!(gone.settings.appearance.scheme.id(), "custom:cfgtest");
        assert_ne!(
            gone.settings.appearance.scheme,
            SchemeSetting::Named(custom)
        );
        assert_eq!(
            gone.settings.profiles.list[0].scheme.map(SchemeSetting::id),
            Some("custom:cfgtest")
        );
        assert_eq!(gone.notices.len(), 1, "{:?}", gone.notices);
        assert!(serialize(&gone.settings).contains("scheme = \"custom:cfgtest\""));
        let (refreshed, just_gone) = gone.settings.appearance.scheme.refreshed_keeping_id();
        assert_eq!(
            (refreshed, just_gone),
            (gone.settings.appearance.scheme, false),
            "a stand-in stays a stand-in"
        );
        schemes::set_custom(vec![custom]);
        assert_eq!(
            gone.settings.appearance.scheme.refreshed_keeping_id(),
            (SchemeSetting::Named(custom), false)
        );
        let (stand_in, just_gone) = SchemeSetting::Named(custom).refreshed_keeping_id();
        assert!(!just_gone, "still there");
        assert_eq!(stand_in, SchemeSetting::Named(custom));
        schemes::set_custom(Vec::new());
        let (stand_in, just_gone) = SchemeSetting::Named(custom).refreshed_keeping_id();
        assert!(
            just_gone && stand_in.id() == "custom:cfgtest",
            "{stand_in:?}"
        );
    }

    /// Values of a profile that are not kept would be lost by the next save: that save makes a backup first.
    /// A literal tab inside a quoted string is valid TOML; other raw control characters are not.
    #[test]
    fn a_literal_tab_is_allowed_in_strings() {
        assert!(
            matches!(parse_line("a = \"x\ty\""), Some(Line::Pair(_, Value::Str(text))) if text == "x\ty")
        );
        assert!(
            matches!(parse_line("a = 'x\ty'"), Some(Line::Pair(_, Value::Str(text))) if text == "x\ty")
        );
        assert!(parse_line("a = \"x\u{1}y\"").is_none());
        assert!(parse_line("a = \"x\u{7f}y\"").is_none());
        assert!(parse_line("a = \"x\ny\"").is_none());
    }

    /// The keys under a header that is not understood are not applied to the section before it.
    #[test]
    fn keys_after_a_broken_header_are_skipped() {
        let text = "[general]\nlanguage = \"de\"\n[general.extra]\nlanguage = \"en\"\ncheck_updates = false\n[appearance]\nui_scale = 120\n";
        let parsed = parse_onto(text, &Settings::default());
        assert_eq!(
            parsed.report.settings.general.language,
            LanguageSetting::German
        );
        assert!(
            parsed.report.settings.general.check_updates,
            "not taken from the broken section"
        );
        assert_eq!(
            parsed.report.settings.appearance.ui_scale, 120,
            "the next valid header works again"
        );
        assert!(parsed.dropped > 0 && parsed.syntax_errors == 1);
        // The same for a profile that a broken array header would start.
        let parsed = parse_onto(
            &profile_file(
                "[[profile]]\nname = \"A\"\n[[profile.x]]\nname = \"B\"\nshell = \"/bin/zsh\"\n",
            ),
            &Settings::default(),
        );
        let list = &parsed.report.settings.profiles.list;
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].shell, "");
    }

    #[test]
    fn invalid_profile_values_count_as_dropped() {
        let many_env: String = (0..=profiles::MAX_ENV_VARS)
            .map(|i| format!("\"V{i}=x\", "))
            .collect();
        for (case, entry) in [
            ("args", "args = \"not an array\""),
            ("shell", "shell = 5"),
            ("cwd", "cwd = [\"x\"]"),
            ("scheme", "scheme = \"nope\""),
            ("denied env", "env = [\"LD_PRELOAD=/x\"]"),
            ("bad env entry", "env = [\"no equals sign\"]"),
            ("duplicate env", "env = [\"A=1\", \"A=2\"]"),
            ("env type", "env = \"A=1\""),
        ] {
            let parsed = parse_onto(
                &profile_file(&format!("[[profile]]\nname = \"P\"\n{entry}\n")),
                &Settings::default(),
            );
            assert_eq!(parsed.dropped, 1, "{case}");
            assert_eq!(
                parsed.report.settings.profiles.list.len(),
                1,
                "{case}: the profile itself is kept"
            );
        }
        let parsed = parse_onto(
            &profile_file(&format!("[[profile]]\nname = \"P\"\nenv = [{many_env}]\n")),
            &Settings::default(),
        );
        assert_eq!(parsed.dropped, 1, "more variables than the limit");
        // Good profiles cost nothing.
        let parsed = parse_onto(&profile_file("[[profile]]\nname = \"P\"\nshell = \"/bin/sh\"\nargs = [\"-l\"]\nenv = [\"A=1\", \"B=2\"]\nscheme = \"paper\"\n"), &Settings::default());
        assert_eq!(parsed.dropped, 0);
    }

    #[test]
    fn too_many_confirm_commands_count_as_dropped() {
        let items: Vec<String> = (0..=MAX_CONFIRM_COMMANDS)
            .map(|i| format!("\"cmd{i}\""))
            .collect();
        let parsed = parse_onto(
            &format!("[broadcast]\nconfirm_commands = [{}]\n", items.join(", ")),
            &Settings::default(),
        );
        assert_eq!(
            parsed.report.settings.broadcast.confirm_commands.len(),
            MAX_CONFIRM_COMMANDS
        );
        assert_eq!(parsed.dropped, 1);
    }

    #[test]
    fn profiles_take_the_new_scheme_ids() {
        use crate::schemes::Scheme;
        let report = parse(&profile_file("[[profile]]\nname = \"A\"\nscheme = \"high-contrast\"\n[[profile]]\nname = \"B\"\nscheme = \"paper\"\n[[profile]]\nname = \"C\"\nscheme = \"nope\"\n"));
        let list = &report.settings.profiles.list;
        assert_eq!(
            list[0].scheme,
            Some(SchemeSetting::Named(Scheme::HighContrast))
        );
        assert_eq!(list[1].scheme, Some(SchemeSetting::Named(Scheme::Paper)));
        assert_eq!(list[2].scheme, None);
        assert_eq!(
            report.notices.len(),
            1,
            "an unknown scheme is reported: {:?}",
            report.notices
        );
        assert_eq!(
            parse(&serialize(&report.settings)).settings.profiles.list[0].scheme,
            list[0].scheme
        );
    }

    #[test]
    fn on_start_and_the_start_layout_are_read_and_written() {
        // Defaults: the last session, no start layout (nothing written for it).
        let text = serialize(&Settings::default());
        assert!(
            text.contains(
                "restore_session = true\nsingle_instance = true\non_start = \"session\"\n"
            ),
            "{text}"
        );
        assert!(!text.contains("start_layout"));
        let mut settings = Settings::default();
        settings.general.on_start = OnStart::Both;
        settings.layouts.start = "Work \"day\"".into();
        let text = serialize(&settings);
        assert!(
            text.contains("on_start = \"both\"\nstart_layout = \"Work \\\"day\\\"\"\n"),
            "{text}"
        );
        let report = parse(&text);
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        assert_eq!(report.settings, settings);
        // The layout list is not in the config file, only the start layout's name.
        settings.layouts.list.push(crate::layouts::SavedLayout {
            windows: Vec::new(),
            shown: Vec::new(),
            id: crate::layouts::LayoutId::fresh(),
            name: "Work".into(),
            active: 0,
            tabs: Vec::new(),
        });
        assert_eq!(serialize(&settings), text);
        // Invalid values keep the defaults and say so.
        let report = parse("[general]\non_start = \"sometimes\"\nstart_layout = 3\n");
        assert_eq!(report.settings.general.on_start, OnStart::Session);
        assert!(report.settings.layouts.start.is_empty());
        assert_eq!(report.notices.len(), 2, "{:?}", report.notices);
        let report = parse("[general]\non_start = \"LAYOUT\"\nstart_layout = \"  Ops  \"\n");
        assert_eq!(report.settings.general.on_start, OnStart::Layout);
        assert_eq!(report.settings.layouts.start, "Ops");
    }

    #[test]
    fn enum_ids_round_trip() {
        for lang in LanguageSetting::ALL {
            assert_eq!(LanguageSetting::from_id(lang.id()), Some(*lang));
        }
        for scheme in SchemeSetting::built_in() {
            assert_eq!(SchemeSetting::from_id(scheme.id()), Some(scheme));
        }
        for modifier in LinkModifier::ALL {
            assert_eq!(LinkModifier::from_id(modifier.id()), Some(*modifier));
        }
        // Which key states make links clickable.
        let held = |m: LinkModifier| {
            [(false, false), (true, false), (false, true), (true, true)].map(|(c, s)| m.held(c, s))
        };
        assert_eq!(held(LinkModifier::Ctrl), [false, true, false, true]);
        assert_eq!(held(LinkModifier::CtrlShift), [false, false, false, true]);
        assert_eq!(held(LinkModifier::Off), [false; 4]);
        assert_eq!(
            Settings::default().terminal.link_modifier,
            LinkModifier::Ctrl
        );
        for shape in CursorShapeSetting::ALL {
            assert_eq!(CursorShapeSetting::from_id(shape.id()), Some(*shape));
        }
        for layout in GroupLayout::ALL {
            assert_eq!(GroupLayout::from_id(layout.id()), Some(*layout));
        }
        for mode in OnStart::ALL {
            assert_eq!(OnStart::from_id(mode.id()), Some(*mode));
        }
        assert_eq!(
            LanguageSetting::from_id("DE"),
            Some(LanguageSetting::German)
        );
        assert_eq!(LanguageSetting::from_id(""), None);
    }

    // -- Profiles ----------------------------------------------------------

    fn profile_file(entries: &str) -> String {
        format!("version = 1\n[general]\nlanguage = \"en\"\n{entries}")
    }

    #[test]
    fn profiles_are_read_from_array_of_tables_and_round_trip() {
        let text = profile_file(
            r#"default_profile = "Work"

[[profile]]
name = "Work"
shell = "/usr/bin/zsh"
args = ["-l", "a b"]
cwd = "~/work"
scheme = "patina-light"
env = ["EDITOR=vim", "FOO=a=b"]

[[profile]]
name = "Plain"

[terminal]
cursor_blink = true
"#,
        );
        let report = parse(&text);
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        let profiles = &report.settings.profiles;
        assert_eq!(profiles.default, "Work");
        assert_eq!(profiles.list.len(), 2);
        assert_eq!(profiles.list[0].name, "Work");
        assert_eq!(profiles.list[0].shell, "/usr/bin/zsh");
        assert_eq!(profiles.list[0].args, ["-l", "a b"]);
        assert_eq!(profiles.list[0].cwd, "~/work");
        assert_eq!(profiles.list[0].scheme, Some(SchemeSetting::PatinaLight));
        assert_eq!(
            profiles.list[0].env,
            [
                ("EDITOR".to_owned(), "vim".to_owned()),
                ("FOO".to_owned(), "a=b".to_owned())
            ]
        );
        assert_eq!(
            profiles.list[1],
            Profile {
                name: "Plain".into(),
                ..Profile::default()
            }
        );
        // A table after the entries is still read as a table.
        assert!(report.settings.terminal.cursor_blink);
        // And back.
        assert_eq!(
            parse(&serialize(&report.settings)).settings,
            report.settings
        );
        assert!(serialize(&report.settings).contains("[[profile]]\nname = \"Work\""));
        // No profiles: nothing is written for them.
        let plain = serialize(&Settings::default());
        assert!(!plain.contains("profile"), "{plain}");
    }

    #[test]
    fn broken_profile_entries_never_break_the_rest_of_the_file() {
        let text = profile_file(
            r#"[[profile]]
name = "Good"
shell = "/bin/sh"

[[profile]]
this is not toml at all
name = 5
shell = [

[[profile]]
name = "Good"

[[profile]]
name = "good"

[[profile]]
name = ""

[[profile]]
shell = "/bin/zsh"

[[profile]]
name = "Default"

[[profile]]
name = "Typed"
shell = 7
args = "-l"
cwd = ["x"]
scheme = "neon"
env = "A=b"
bogus = 1
name = "Twice"

[[other]]
name = "x"

[[profile]
name = "Late"

[appearance]
ui_scale = 130
"#,
        );
        let report = parse(&text);
        // Entries that could be used: the first one, and the one with wrong types (its name is fine).
        let names: Vec<&str> = report
            .settings
            .profiles
            .list
            .iter()
            .map(|profile| profile.name.as_str())
            .collect();
        assert_eq!(names, ["Good", "Typed"]);
        let typed = &report.settings.profiles.list[1];
        assert_eq!(
            (
                typed.shell.as_str(),
                typed.args.len(),
                typed.cwd.as_str(),
                typed.scheme,
                typed.env.len()
            ),
            ("", 0, "", None, 0)
        );
        // The rest of the file is read.
        assert_eq!(report.settings.appearance.ui_scale, 130);
        assert_eq!(report.settings.general.language, LanguageSetting::English);
        // Every problem is reported, none of them panics; the notices stay bounded.
        let notices = report.notices.join("\n");
        for needle in [
            "no valid name",
            "built-in profile",
            "more than once",
            "Unknown section [[other]]",
            "not understood",
        ] {
            assert!(notices.contains(needle), "{needle}: {notices}");
        }
        assert!(report.notices.len() <= MAX_NOTICES);
        // The notices name profiles, never values.
        assert!(!notices.contains("/bin/zsh"), "{notices}");
    }

    #[test]
    fn profile_environment_entries_are_checked_with_notices_that_hide_values() {
        let text = profile_file(
            r#"[[profile]]
name = "Env"
env = [
    "OK=fine",
    "LD_PRELOAD=/secret/evil.so",
    "ZDOTDIR=/x",
    "no equals sign",
    "1BAD=x",
    "NUL=a\u0000b",
    "OK=again",
    "LONG=aaaa",
]
"#,
        );
        let report = parse(&text);
        let env = &report.settings.profiles.list[0].env;
        assert_eq!(
            env,
            &[
                ("OK".to_owned(), "again".to_owned()),
                ("LONG".to_owned(), "aaaa".to_owned())
            ]
        );
        let notices = report.notices.join("\n");
        assert!(
            notices.contains("LD_PRELOAD") && notices.contains("ZDOTDIR"),
            "{notices}"
        );
        assert!(
            !notices.contains("evil.so") && !notices.contains("secret"),
            "{notices}"
        );
        assert!(notices.contains("not valid"), "{notices}");
        // Too many variables: the first ones are used.
        let many: String = (0..40).map(|n| format!("    \"V{n}=x\",\n")).collect();
        let report = parse(&profile_file(&format!(
            "[[profile]]\nname = \"Many\"\nenv = [\n{many}]\n"
        )));
        assert_eq!(
            report.settings.profiles.list[0].env.len(),
            profiles::MAX_ENV_VARS
        );
        assert!(
            report
                .notices
                .iter()
                .any(|notice| notice.contains("more than 32 variables")),
            "{:?}",
            report.notices
        );
        // A value that is too long.
        let long = "x".repeat(2000);
        let report = parse(&profile_file(&format!(
            "[[profile]]\nname = \"L\"\nenv = [\"A={long}\"]\n"
        )));
        assert!(report.settings.profiles.list[0].env.is_empty());
    }

    #[test]
    fn profile_names_are_cleaned_and_unknown_defaults_fall_back() {
        let report = parse(&profile_file(
            "[[profile]]\nname = \"  A\\u001b[1m  \\u202eB \"\n",
        ));
        assert_eq!(report.settings.profiles.list[0].name, "A[1m B");
        let long = "n".repeat(100);
        let report = parse(&profile_file(&format!("[[profile]]\nname = \"{long}\"\n")));
        assert_eq!(
            report.settings.profiles.list[0].name.chars().count(),
            profiles::MAX_NAME_CHARS
        );

        let report = parse(&profile_file(
            "default_profile = \"Nope\"\n[[profile]]\nname = \"Work\"\n",
        ));
        assert_eq!(report.settings.profiles.default, "");
        assert_eq!(
            report.settings.profiles.default_name(),
            profiles::BUILTIN_NAME
        );
        assert!(
            report
                .notices
                .iter()
                .any(|notice| notice.contains("“Nope” does not exist")),
            "{:?}",
            report.notices
        );
        // A wrong type keeps what was there before; a known one is read.
        let report = parse(&profile_file(
            "default_profile = 5\n[[profile]]\nname = \"Work\"\n",
        ));
        assert_eq!(report.settings.profiles.default, "");
        assert!(
            report
                .notices
                .iter()
                .any(|notice| notice.contains("default_profile")),
            "{:?}",
            report.notices
        );
        // "global" and an empty scheme mean no scheme of its own.
        let report = parse(&profile_file("[[profile]]\nname = \"A\"\nscheme = \"global\"\n[[profile]]\nname = \"B\"\nscheme = \"system\"\n[[profile]]\nname = \"C\"\nscheme = \"\"\n"));
        let schemes: Vec<_> = report
            .settings
            .profiles
            .list
            .iter()
            .map(|profile| profile.scheme)
            .collect();
        assert_eq!(schemes, [None, Some(SchemeSetting::System), None]);
        assert!(report.notices.is_empty(), "{:?}", report.notices);
    }

    #[test]
    fn too_many_profiles_are_cut_off() {
        let entries: String = (0..70)
            .map(|n| format!("[[profile]]\nname = \"P{n}\"\n"))
            .collect();
        let report = parse(&profile_file(&entries));
        assert_eq!(report.settings.profiles.list.len(), profiles::MAX_PROFILES);
        assert!(
            report
                .notices
                .iter()
                .any(|notice| notice.contains("more than 64 profiles")),
            "{:?}",
            report.notices
        );
    }

    #[test]
    fn profiles_with_odd_text_survive_a_round_trip() {
        let mut settings = Settings::default();
        settings.profiles.list.push(Profile {
            name: "Üñí \"q\" \\ ✓".into(),
            shell: "/opt/my shell/zsh".into(),
            args: vec![
                "a b".into(),
                "it's".into(),
                "\"x\"".into(),
                "back\\slash".into(),
                String::new(),
            ],
            cwd: "~/ä dir".into(),
            scheme: Some(SchemeSetting::System),
            env: vec![
                ("A".into(), "x # y [z]".into()),
                ("B".into(), "tab\tin".into()),
                ("C".into(), String::new()),
            ],
            log_highlight: Some(false),
        });
        settings.profiles.default = "Üñí \"q\" \\ ✓".into();
        let text = serialize(&settings);
        let report = parse(&text);
        assert!(report.notices.is_empty(), "{:?}\n{text}", report.notices);
        assert_eq!(report.settings, settings);
    }

    #[test]
    fn saving_a_file_with_profiles_keeps_the_profiles_and_needs_no_backup() {
        let dir = TempDir::missing("profiles");
        let path = dir.join("config.toml");
        let mut settings = Settings::default();
        settings.profiles.list.push(Profile {
            name: "Work".into(),
            shell: "/bin/sh".into(),
            ..Profile::default()
        });
        save_to(&path, &settings).unwrap();
        // A file that is understood completely is replaced without a backup.
        let mut backups = Backups::default();
        let mut changed = settings.clone();
        changed.profiles.list[0].cwd = "/tmp".into();
        let saved = save(&path, &changed, &mut backups).unwrap();
        assert_eq!(saved.notice(SavedFile::Config), None);
        assert!(!backup_path(&path).exists());
        assert_eq!(load_from(&path).settings, changed);
        // A hand-written entry that is not understood is kept in a backup first.
        let mut text = fs::read_to_string(&path).unwrap();
        text.push_str("\n[[profile]]\nname = \"Hand\"\nunknown_key = 1\n");
        fs::write(&path, text).unwrap();
        let saved = save(&path, &changed, &mut backups).unwrap();
        assert!(saved.notice(SavedFile::Config).is_some());
        assert!(backup_path(&path).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    /// [`custom`] with a profile, a default profile and a start layout (every optional key set).
    fn portable_full() -> Settings {
        let mut settings = custom();
        settings.profiles.list.push(Profile {
            name: "Work".into(),
            shell: "/usr/bin/zsh".into(),
            args: vec!["-l".into()],
            cwd: "~/work".into(),
            scheme: Some(SchemeSetting::PatinaLight),
            env: vec![("EDITOR".into(), "vim".into())],
            log_highlight: Some(true),
        });
        settings.profiles.default = "Work".into();
        settings.layouts.start = "Morning".into();
        settings.dropdown.screen = DropdownScreen::Number(2);
        settings.meter.disk_device = "nvme0n1".into();
        settings.meter.gpu_card = "card0".into();
        settings.meter.vpn_by_type = false;
        settings.meter.vpn_names = vec![VpnName {
            pattern: "wg0".into(),
            name: "Firma".into(),
        }];
        settings
    }

    /// Other values for every device key (and another environment for "Work").
    fn other_device() -> Settings {
        let mut settings = Settings::default();
        settings.general.language = LanguageSetting::English;
        settings.general.log_level = LogLevelSetting::Trace;
        settings.appearance.font_size = 20.0;
        settings.appearance.ui_scale = 150;
        settings.appearance.blur = false;
        settings.recording.folder = "/elsewhere".into();
        settings.dropdown.screen = DropdownScreen::Primary;
        settings.meter.vpn_interfaces = vec!["ppp*".into()];
        settings.meter.vpn_names = vec![VpnName {
            pattern: "tun0".into(),
            name: "Privat".into(),
        }];
        settings.meter.net_interfaces = vec!["eth*".into()];
        settings.meter.disk_device = "sda".into();
        settings.meter.mount = "/data".into();
        settings.meter.temp_sensor = "k10temp/Tctl".into();
        settings.meter.gpu_card = "card1".into();
        settings.appearance.font_family = Some("Other Mono".into());
        settings.profiles.list.push(Profile {
            name: "Work".into(),
            env: vec![("TOKEN".into(), "secret".into())],
            ..Profile::default()
        });
        settings
    }

    #[test]
    fn every_device_key_is_written() {
        let names: Vec<String> = entries(&serialize(&portable_full()))
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        for (key, _) in DEVICE_KEYS {
            assert!(names.iter().any(|name| name == key), "{key} not written");
        }
        assert!(is_device_key("meter.mount") && !is_device_key("general.language"));
    }

    #[test]
    fn the_portable_text_keeps_everything_but_the_device_keys() {
        let full = portable_full();
        let all = entries(&serialize(&full));
        let portable = entries(&serialize_portable(&full));
        let expected: Vec<_> = all
            .into_iter()
            .filter(|(name, _)| !is_device_key(name))
            .collect();
        assert_eq!(portable, expected);
        let text = serialize_portable(&full);
        assert!(
            !text.contains("EDITOR") && !text.contains("nvme0n1") && !text.contains("Firma"),
            "{text}"
        );
        assert!(
            text.contains("vpn_by_type = false"),
            "a portable preference: {text}"
        );
        assert!(text.contains("[keys]") && text.contains("Work"), "{text}");
    }

    #[test]
    fn parse_over_keeps_the_device_values_of_the_base() {
        let full = portable_full();
        let base = other_device();
        let report = parse_over(&serialize_portable(&full), &base);
        assert_eq!(report.notices, Vec::<String>::new());
        let read = report.settings;
        assert_eq!(read.general.log_level, LogLevelSetting::Trace);
        assert_eq!(read.appearance.font_size, 20.0);
        assert_eq!(read.meter.mount, "/data");
        assert_eq!(
            read.meter.vpn_names, base.meter.vpn_names,
            "the names of this computer"
        );
        assert!(!read.meter.vpn_by_type, "the file's preference");
        assert_eq!(read.general.language, full.general.language);
        assert_eq!(read.keys, full.keys);
        assert_eq!(read.profiles.default, "Work");
        assert_eq!(read.profiles.list.len(), 1);
        assert!(
            read.profiles.list[0].env.is_empty(),
            "no environment in the file"
        );
        assert_eq!(
            with_device_values(read, &base),
            with_device_values(full.clone(), &base)
        );
        // With the file's own values for the device keys, it is the file again.
        let same = parse_over(&serialize_portable(&full), &full).settings;
        assert_eq!(with_device_values(same, &full), full);
    }

    #[test]
    fn parse_over_keeps_missing_keys_but_not_the_optional_ones() {
        let base = portable_full();
        let read = parse_over("[terminal]\ncursor_blink = false\n", &base).settings;
        assert!(!read.terminal.cursor_blink);
        assert_eq!(read.general.language, base.general.language);
        assert_eq!(read.broadcast, base.broadcast);
        assert_eq!(read.appearance.font_family, None);
        assert_eq!(read.layouts.start, "");
        assert_eq!(read.profiles.default, "");
        assert!(read.profiles.list.is_empty() && read.keys.is_empty());
        // An invalid value keeps the base's.
        let read = parse_over("[general]\nlanguage = \"klingon\"\n", &base);
        assert_eq!(read.settings.general.language, base.general.language);
        assert_eq!(read.notices.len(), 1);
        // Device keys in the text do not count, even when valid.
        let read = parse_over("[appearance]\nfont_size = 30\n", &base).settings;
        assert_eq!(read.appearance.font_size, base.appearance.font_size);
    }

    #[test]
    fn device_keys_are_stripped_from_a_foreign_file() {
        let text = "\u{feff}version = 1\n[general]\nlog_level = \"trace\" # mine\nlanguage = \"de\"\n\
                    [meter]\nvpn_interfaces = [\n    \"tun*\",\n    \"wg*\", # two\n]\nenabled = true\n\
                    [[profile]]\nname = \"Work\"\nenv = [\"TOKEN=secret\"]\nargs = [\n  \"-l\",\n]\n\
                    [terminal]\nlog_level = 1\n[broken\nfont_size = 3\n";
        assert_eq!(
            strip_device_keys(text),
            "version = 1\n[general]\nlanguage = \"de\"\n[meter]\nenabled = true\n\
             [[profile]]\nname = \"Work\"\nargs = [\n  \"-l\",\n]\n[terminal]\nlog_level = 1\n\
             [broken\nfont_size = 3\n"
        );
        assert_eq!(strip_device_keys(""), "");
    }

    #[test]
    fn entries_name_the_settings_like_the_device_keys() {
        let text = "version = 1\n[general]\nlanguage = \"de\"\n[[profile]]\nname = \"W\"\n\
                    args = [\n \"-l\",\n]\nnot understood\n";
        assert_eq!(
            entries(text),
            vec![
                ("version".to_owned(), Value::Int(1)),
                ("general.language".to_owned(), Value::Str("de".into())),
                ("profile.name".to_owned(), Value::Str("W".into())),
                ("profile.args".to_owned(), Value::Array(vec!["-l".into()])),
            ]
        );
    }

    /// The `section.key` names in a config file text (`[keys]` and `[[profile]]` left out: their
    /// keys are action ids and documented elsewhere); `#` before a key counts too.
    fn key_names(text: &str) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        let mut section = String::new();
        for line in text.lines() {
            let line = line.trim_start_matches('#').trim();
            if let Some(name) = line.strip_prefix('[') {
                let name = name.trim_start_matches('[');
                section = name[..name.find(']').unwrap_or(name.len())].to_owned();
                continue;
            }
            let Some((key, _)) = line.split_once(" =") else {
                continue;
            };
            let bare = !key.is_empty()
                && key
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
            if bare && section != "keys" && section != "profile" {
                names.insert(if section.is_empty() {
                    key.to_owned()
                } else {
                    format!("{section}.{key}")
                });
            }
        }
        names
    }

    #[test]
    fn configuration_md_documents_every_key() {
        let mut settings = custom();
        settings.layouts.start = "Ops".to_owned();
        settings.profiles.default = "Work".to_owned();
        let written = key_names(&serialize(&settings));
        assert!(written.contains("general.start_layout"), "{written:?}");
        assert!(written.contains("meter.gpu_card"), "{written:?}");
        let docs = include_str!("../docs/configuration.md");
        // The example file (in the code blocks) and the `section.key` names in the text.
        let mut documented = BTreeSet::new();
        for (index, block) in docs.split("```").enumerate() {
            if index % 2 == 1 {
                documented.extend(key_names(block));
            } else {
                for name in block.split('`').skip(1).step_by(2) {
                    documented.insert(name.to_owned());
                }
            }
        }
        let missing: Vec<&String> = written.difference(&documented).collect();
        assert!(
            missing.is_empty(),
            "docs/configuration.md does not mention {missing:?}"
        );
    }
}
