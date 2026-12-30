// SPDX-License-Identifier: GPL-3.0-or-later
//! The search of the settings dialog: a fixed list of the options of every page (their
//! labels as the pages show them, where they are, whether they sit in the page's "Advanced"
//! block, and a few extra words), and the search over it.
//!
//! Only texts of the program are listed – never host names, snippet texts, profile names or
//! anything else the user wrote – and the query only lives in the dialog's state. A test
//! (`settings_ui`) keeps this list in step with the rows the pages build: a new row on a page
//! needs its line here (with `.advanced()` when it is inside the page's "Advanced" block).

use std::collections::{BTreeSet, HashMap};

use crate::config::{self, Settings};
use crate::i18n::{other_language, tr, tr_in};
use crate::palette_match::best_match;
use crate::policy::Locked;
use crate::settings_ui::Category;

/// Shortest query (in characters, without the spaces around it) that searches.
pub const MIN_QUERY_CHARS: usize = 2;
/// Most hits shown.
pub const MAX_HITS: usize = 50;

/// What a hit leads to on its page: highlighted and scrolled into view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    /// The row with this label (`settings_pages::setting`).
    Row(&'static str),
    /// The heading with this title (`settings_pages::section` or `heading`).
    Section(&'static str),
    /// The page itself (its top).
    Page,
}

/// One option (or part) of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub page: Category,
    /// Found and shown (the English text, a translation key).
    pub label: &'static str,
    /// The heading it is under, shown as "Page › Section".
    pub section: Option<&'static str>,
    /// Instead of a heading: where it is on a list page ("In each profile").
    pub within: Option<&'static str>,
    pub anchor: Anchor,
    /// Inside the page's "Advanced" block (opened when the hit is chosen).
    pub advanced: bool,
    /// More words that find it (both languages), never shown.
    pub keywords: &'static [&'static str],
    /// The key in config.toml (`section.name`): found by the search, and the row shows when
    /// its value differs from the default, with "Reset".
    pub key: Option<&'static str>,
    /// The system policy setting that can hold it: then it shows no "Reset".
    pub lock: Option<Locked>,
    /// Only shown (and found) once this is set up.
    pub needs: Option<Feature>,
}

/// Something that must be set up before its options show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    /// At least one AI provider.
    AiProvider,
}

/// A row of a page: found by its label, leads to itself.
pub const fn row(page: Category, section: Option<&'static str>, label: &'static str) -> Entry {
    Entry {
        page,
        label,
        section,
        within: None,
        anchor: Anchor::Row(label),
        advanced: false,
        keywords: &[],
        key: None,
        lock: None,
        needs: None,
    }
}

/// A part of a page with a heading: found by its title, leads to the heading.
pub const fn part(page: Category, label: &'static str) -> Entry {
    Entry {
        page,
        label,
        section: None,
        within: None,
        anchor: Anchor::Section(label),
        advanced: false,
        keywords: &[],
        key: None,
        lock: None,
        needs: None,
    }
}

/// A page: found by its name, leads to its top.
pub const fn whole(page: Category) -> Entry {
    Entry {
        page,
        label: page.english_label(),
        section: None,
        within: None,
        anchor: Anchor::Page,
        advanced: false,
        keywords: &[],
        key: None,
        lock: None,
        needs: None,
    }
}

impl Entry {
    /// It is in the page's "Advanced" block.
    pub const fn advanced(mut self) -> Self {
        self.advanced = true;
        self
    }

    /// More words that find it.
    pub const fn keywords(mut self, keywords: &'static [&'static str]) -> Self {
        self.keywords = keywords;
        self
    }

    /// Its key in config.toml.
    pub const fn key(mut self, key: &'static str) -> Self {
        self.key = Some(key);
        self
    }

    /// The system policy can hold it.
    pub const fn locked_by(mut self, lock: Locked) -> Self {
        self.lock = Some(lock);
        self
    }

    /// It only shows once `feature` is set up.
    pub const fn needs(mut self, feature: Feature) -> Self {
        self.needs = Some(feature);
        self
    }

    /// It leads to `anchor` instead (a row shown below its parent leads to the parent).
    pub const fn at(mut self, anchor: Anchor) -> Self {
        self.anchor = anchor;
        self
    }

    /// It is a field of each item of a list page.
    pub const fn within(mut self, within: &'static str) -> Self {
        self.within = Some(within);
        self.section = None;
        self
    }

    /// Where it is, as a hit shows it: "Page › Section" or "Page · In each profile", after
    /// the sidebar's section when it has more than one page.
    pub fn location(&self) -> String {
        let section = self.page.section();
        let page = if section.pages().len() > 1 {
            format!("{} › {}", section.label(), self.page.label())
        } else {
            self.page.label().to_owned()
        };
        match (self.within, self.section) {
            (Some(within), _) => format!("{page} · {}", tr(within)),
            (None, Some(section)) => format!("{page} › {}", tr(section)),
            (None, None) => page,
        }
    }
}

use Category::{
    Ai, Appearance, Extras, General, Hosts, Keys, Layouts, Library, Meter, Plugins, Policy,
    Privacy, Profiles, Remote, Rights, Rules, Secrets, Snippets, System, Terminal, Transfer,
    Tunnels, Vpn,
};

const IMAGES: &str = "Show images in the terminal (kitty graphics, Sixel)";
const NOTIFY: &str = "Notify when long commands finish";
const BOUNDARIES: &str = "Word boundaries for double click";

/// Every option of the settings, page by page in the order of the pages.
pub const ENTRIES: &[Entry] = &[
    // General
    whole(General),
    row(General, None, "Language")
        .key("general.language")
        .keywords(&["english", "deutsch", "sprache"]),
    row(General, None, "Check for updates automatically")
        .key("general.check_updates")
        .locked_by(Locked::CheckUpdates)
        .keywords(&["update", "version"]),
    row(General, None, "Check for updates now")
        .at(Anchor::Row("Check for updates automatically"))
        .keywords(&["update", "version"]),
    row(General, None, "Restore session at startup")
        .key("general.restore_session")
        .keywords(&["session", "sitzung"]),
    row(General, None, "Keep shells running in the background")
        .key("general.persistent_sessions")
        .locked_by(Locked::PersistentSessions)
        .keywords(&[
            "persistent",
            "session",
            "background",
            "detach",
            "tmux",
            "hintergrund",
            "sitzung",
        ]),
    row(General, None, "Animations")
        .key("general.animations")
        .keywords(&["motion", "bewegung"]),
    part(General, "Dropdown window").keywords(&["quake", "toggle"]),
    row(General, Some("Dropdown window"), "Height").key("dropdown.height"),
    row(General, Some("Dropdown window"), "Width").key("dropdown.width"),
    row(General, Some("Dropdown window"), "Screen")
        .key("dropdown.screen")
        .keywords(&["monitor", "bildschirm"]),
    row(General, Some("Dropdown window"), "Always on top").key("dropdown.always_on_top"),
    row(
        General,
        Some("Dropdown window"),
        "Hide when another app is focused",
    )
    .key("dropdown.hide_on_unfocus"),
    // Appearance
    whole(Appearance),
    part(Appearance, "Color scheme").keywords(&["theme", "dark", "light", "thema", "farben"]),
    part(Appearance, "Font").keywords(&["font size", "family", "schrift"]),
    row(Appearance, Some("Font"), "Ligatures")
        .key("appearance.ligatures")
        .keywords(&["ligature", "ligaturen", "fira code"]),
    part(Appearance, "Interface size").keywords(&["scale", "zoom", "skalierung"]),
    part(Appearance, "Transparency").keywords(&["opacity", "deckkraft"]),
    row(Appearance, Some("Transparency"), "Background opacity")
        .key("appearance.background_opacity")
        .keywords(&["transparent"]),
    row(Appearance, Some("Transparency"), "Blur behind the terminal")
        .key("appearance.blur")
        .advanced()
        .keywords(&["kde", "wayland"]),
    // Terminal
    whole(Terminal),
    part(Terminal, "Cursor"),
    row(Terminal, Some("Cursor"), "Cursor shape")
        .key("terminal.cursor_shape")
        .keywords(&["block", "beam", "underline"]),
    row(Terminal, Some("Cursor"), "Cursor blink").key("terminal.cursor_blink"),
    part(Terminal, "Scrollback and selection"),
    row(
        Terminal,
        Some("Scrollback and selection"),
        "Scrollback lines",
    )
    .key("terminal.scrollback_lines")
    .keywords(&["history", "verlauf"]),
    row(Terminal, Some("Scrollback and selection"), "Copy on select")
        .key("terminal.copy_on_select")
        .keywords(&["clipboard", "zwischenablage"]),
    row(
        Terminal,
        Some("Scrollback and selection"),
        "Open links with",
    )
    .key("terminal.link_modifier")
    .keywords(&["url", "link", "hyperlink", "ctrl", "browser"]),
    row(
        Terminal,
        Some("Scrollback and selection"),
        "Clipboard history",
    )
    .key("terminal.clipboard_history_minutes")
    .locked_by(Locked::ClipboardHistory)
    .keywords(&["clipboard", "zwischenablage", "verlauf", "history"]),
    part(Terminal, "Images"),
    row(Terminal, Some("Images"), IMAGES)
        .key("terminal.images")
        .keywords(&["sixel", "kitty", "bilder"]),
    row(Terminal, Some("Images"), "Also in ssh panes").at(Anchor::Row(IMAGES)),
    part(Terminal, "Log highlighting"),
    row(Terminal, Some("Log highlighting"), "Highlight log output")
        .key("terminal.log_highlight")
        .keywords(&["ioc", "ip", "hash", "log", "analyse"]),
    row(
        Terminal,
        Some("Log highlighting"),
        "Mark IOCs in the output",
    )
    .key("terminal.mark_iocs")
    .keywords(&["ioc", "indicator", "soc", "defang", "markieren"]),
    row(
        Terminal,
        Some("Log highlighting"),
        "Timestamps in UTC and local time",
    )
    .key("terminal.time_hover")
    .keywords(&[
        "utc",
        "zeitzone",
        "time zone",
        "epoch",
        "unix",
        "syslog",
        "zeitstempel",
    ]),
    part(Terminal, "Notifications"),
    row(Terminal, Some("Notifications"), NOTIFY)
        .key("notifications.enabled")
        .keywords(&["notify", "benachrichtigung"]),
    row(Terminal, Some("Notifications"), "Watch coding agents")
        .key("notifications.agents")
        .keywords(&["agent", "claude", "codex", "aider", "ki", "resume"]),
    row(
        Terminal,
        Some("Notifications"),
        "Also count silence as waiting after",
    )
    .key("notifications.agent_quiet_secs")
    .keywords(&["agent", "quiet", "silence", "stille", "timeout"]),
    row(
        Terminal,
        Some("Notifications"),
        "Also as a desktop notification",
    )
    .at(Anchor::Row(NOTIFY))
    .keywords(&["notify-send"]),
    part(Terminal, "Input editor").keywords(&["command line", "befehlszeile", "multi-line"]),
    row(
        Terminal,
        Some("Input editor"),
        "Use the input editor in new panes",
    )
    .key("editor.enabled")
    .keywords(&["editor", "ctrl+shift+j"]),
    row(
        Terminal,
        Some("Input editor"),
        "Show suggestions while typing",
    )
    .key("editor.suggestions")
    .keywords(&["suggestion", "autocomplete", "vorschlag"]),
    row(Terminal, Some("Input editor"), "Input history")
        .key("editor.history")
        .locked_by(Locked::EditorHistory)
        .keywords(&["history", "verlauf"]),
    row(Terminal, Some("Input editor"), "Commands kept per host").key("editor.history_max"),
    row(
        Terminal,
        Some("Input editor"),
        "Delete the history of a host",
    )
    .keywords(&["history", "verlauf", "clear"]),
    part(Terminal, "Evidence log").keywords(&["recording", "aufzeichnung", "protokoll"]),
    row(Terminal, Some("Evidence log"), "Folder for evidence logs")
        .key("recording.folder")
        .keywords(&["recording", "aufzeichnung"])
        .advanced(),
    row(Terminal, Some("Evidence log"), "Delete evidence logs after")
        .key("recording.keep_days")
        .keywords(&["retention"])
        .advanced(),
    row(
        Terminal,
        Some("Evidence log"),
        "Start automatically for hosts",
    )
    .key("recording.auto_hosts")
    .locked_by(Locked::Recording)
    .keywords(&["auto", "live"]),
    row(Terminal, Some("Evidence log"), "Saved evidence logs").keywords(&[
        "search",
        "export",
        "suchen",
        "exportieren",
    ]),
    row(Terminal, Some("Evidence log"), "Redact by default")
        .key("recording.redact")
        .keywords(&[
            "redact",
            "schwärzen",
            "token",
            "password",
            "passwort",
            "secret",
        ]),
    row(Terminal, Some("Evidence log"), "Own patterns")
        .key("recording.redact_patterns")
        .keywords(&["redact", "schwärzen", "regex", "muster"]),
    part(Terminal, "Shell").advanced(),
    row(Terminal, Some("Shell"), "Shell integration")
        .key("shell.integration")
        .advanced()
        .keywords(&["osc 133", "prompt", "blocks"]),
    row(Terminal, Some("Shell"), "Highlight user@host in the prompt")
        .key("terminal.highlight_user_host")
        .advanced(),
    row(Terminal, Some("Shell"), "Git info in the pane header")
        .key("terminal.git_info")
        .advanced()
        .keywords(&["git", "branch", "zweig", "commit"]),
    row(
        Terminal,
        Some("Shell"),
        "File browser follows the pane's folder",
    )
    .key("terminal.files_follow")
    .advanced()
    .keywords(&["osc 7", "cwd", "folder", "ordner", "sftp", "dateibrowser"]),
    row(Terminal, Some("Shell"), "Guard CSV copies against formulas")
        .key("terminal.csv_formula_guard")
        .advanced()
        .keywords(&["csv", "table", "tabelle", "excel", "injection", "formel"]),
    row(
        Terminal,
        Some("Notifications"),
        "Only for commands that ran at least",
    )
    .key("notifications.finished_after_secs")
    .advanced()
    .keywords(&["delay", "seconds", "sekunden"]),
    part(Terminal, "Keyboard").advanced(),
    row(Terminal, Some("Keyboard"), "Kitty keyboard protocol")
        .key("terminal.kitty_keyboard")
        .advanced()
        .keywords(&["csi u", "kitty", "tastatur"]),
    // Performance meter
    whole(Meter),
    row(Meter, None, "Show the performance meter")
        .key("meter.enabled")
        .keywords(&["cpu", "ram", "load"]),
    row(Meter, None, "Clock")
        .key("meter.clock")
        .keywords(&["utc", "uhr"]),
    row(Meter, None, "More time zones").keywords(&["zeitzone", "time zone", "tz", "uhr", "clock"]),
    part(Meter, "Shown values"),
    row(Meter, Some("Shown values"), "Network of one interface"),
    row(Meter, None, "Interval")
        .key("meter.interval_ms")
        .advanced(),
    part(Meter, "Thresholds").advanced(),
    part(Meter, "Sources").advanced(),
    row(Meter, Some("Sources"), "VPN interfaces")
        .key("meter.vpn_interfaces")
        .advanced()
        .keywords(&["vpn", "anyconnect"]),
    row(Meter, Some("Sources"), "Detect tunnels by type")
        .key("meter.vpn_by_type")
        .advanced()
        .keywords(&["wireguard", "tun"]),
    row(Meter, Some("Sources"), "Network interfaces")
        .key("meter.net_interfaces")
        .advanced(),
    row(Meter, Some("Sources"), "Disk")
        .key("meter.disk_device")
        .advanced(),
    row(Meter, Some("Sources"), "Mount point")
        .key("meter.mount")
        .advanced(),
    row(Meter, Some("Sources"), "Temperature sensor")
        .key("meter.temp_sensor")
        .advanced(),
    row(Meter, Some("Sources"), "Graphics card")
        .key("meter.gpu_card")
        .advanced()
        .keywords(&["gpu", "nvidia"]),
    part(Meter, "VPN names").advanced(),
    // Profiles
    whole(Profiles),
    row(Profiles, None, "Name").within("In each profile"),
    row(Profiles, None, "Shell").within("In each profile"),
    row(Profiles, None, "Start directory")
        .within("In each profile")
        .keywords(&["cwd", "folder", "ordner"]),
    row(Profiles, None, "Color scheme").within("In each profile"),
    row(Profiles, None, "Arguments")
        .within("In each profile")
        .advanced(),
    row(Profiles, None, "Environment variables")
        .within("In each profile")
        .at(Anchor::Row("Arguments"))
        .advanced()
        .keywords(&["env", "umgebung"]),
    // Snippets
    whole(Snippets),
    row(Snippets, None, "Name").within("In each snippet"),
    row(Snippets, None, "Description").within("In each snippet"),
    row(Snippets, None, "Send Enter").within("In each snippet"),
    part(Snippets, "Show in")
        .within("In each snippet")
        .advanced()
        .keywords(&["scope"]),
    row(Snippets, None, "Host names")
        .within("In each snippet")
        .advanced(),
    row(Snippets, None, "Host lists or groups")
        .within("In each snippet")
        .advanced(),
    row(Snippets, None, "Local panes")
        .within("In each snippet")
        .advanced(),
    row(Snippets, None, "Profiles")
        .within("In each snippet")
        .advanced(),
    // Layouts
    whole(Layouts),
    part(Layouts, "When Patina starts"),
    row(Layouts, Some("When Patina starts"), "On start")
        .key("general.on_start")
        .keywords(&["start layout"]),
    part(Layouts, "Saved layouts"),
    part(Layouts, "Workspaces").keywords(&["workspace", "environment", "variables", "env"]),
    row(Layouts, None, "Name").within("In each workspace"),
    row(Layouts, None, "Layout").within("In each workspace"),
    // Hosts & Broadcast
    whole(Hosts),
    part(Hosts, "Groups"),
    row(Hosts, Some("Groups"), "Hosts per tab").key("hosts.per_tab"),
    row(Hosts, Some("Groups"), "Layout")
        .key("hosts.layout")
        .keywords(&["grid"]),
    part(Hosts, "Shared ssh connections").keywords(&[
        "multiplexing",
        "controlmaster",
        "controlpersist",
        "mux",
    ]),
    row(
        Hosts,
        Some("Shared ssh connections"),
        "Share one connection per host",
    )
    .key("hosts.share_connections")
    .locked_by(Locked::ConnectionSharing),
    row(
        Hosts,
        Some("Shared ssh connections"),
        "Keep an unused connection open for",
    )
    .key("hosts.share_keep_seconds")
    .locked_by(Locked::ConnectionSharing),
    row(Hosts, Some("Shared ssh connections"), "Not for these hosts")
        .key("hosts.share_except")
        .locked_by(Locked::ConnectionSharing),
    part(Hosts, "Hosts").keywords(&[
        "inventory",
        "inventar",
        "tags",
        "groups",
        "gruppen",
        "ssh config",
    ]),
    part(Hosts, "Connection checks").keywords(&["health", "monitoring", "updates", "load", "disk"]),
    row(Hosts, Some("Connection checks"), "Check these hosts").key("checks.hosts"),
    row(
        Hosts,
        Some("Connection checks"),
        "Check these host lists and groups",
    )
    .key("checks.lists"),
    row(Hosts, Some("Connection checks"), "Check every").key("checks.interval_minutes"),
    part(Hosts, "Live hosts").keywords(&["production", "prod"]),
    row(Hosts, Some("Live hosts"), "Live host pattern").key("broadcast.live_pattern"),
    row(Hosts, Some("Live hosts"), "Try a host name"),
    row(
        Hosts,
        Some("Live hosts"),
        "Commands that need confirmation on live hosts",
    )
    .key("broadcast.confirm_commands")
    .keywords(&["confirm", "bestätigen", "rückfrage"]),
    part(Hosts, "History"),
    row(Hosts, Some("History"), "Hosts opened before"),
    part(Hosts, "Host lists"),
    part(Hosts, "Host notes"),
    part(Hosts, "Saved broadcast selections"),
    part(Hosts, "Sources").advanced(),
    row(Hosts, Some("Sources"), "SSH config (~/.ssh/config)")
        .key("hosts.ssh_config")
        .advanced(),
    row(Hosts, Some("Sources"), "Host lists")
        .key("hosts.lists")
        .advanced(),
    row(Hosts, Some("Sources"), "History")
        .key("hosts.history")
        .advanced(),
    row(Hosts, Some("Sources"), "Teleport (tsh)")
        .key("hosts.teleport")
        .advanced()
        .keywords(&["tsh"]),
    row(
        Hosts,
        Some("Groups"),
        "Keep panes open when a connection ends",
    )
    .key("hosts.keep_ended_connections")
    .advanced(),
    part(Hosts, "Broadcast").advanced(),
    row(Hosts, Some("Broadcast"), "Broadcast on for opened groups")
        .key("broadcast.groups_default")
        .advanced(),
    part(Hosts, "Broadcast input line").advanced(),
    row(
        Hosts,
        Some("Broadcast input line"),
        "Compare outputs after input line commands",
    )
    .key("broadcast.compare_outputs")
    .advanced(),
    row(
        Hosts,
        Some("Broadcast input line"),
        "Keep the broadcast history after a restart",
    )
    .key("broadcast.history_file")
    .advanced(),
    // Tunnels
    whole(Tunnels),
    part(Tunnels, "SSH tunnels"),
    row(Tunnels, None, "Name").within("In each tunnel"),
    row(Tunnels, None, "Kind of tunnel")
        .within("In each tunnel")
        .keywords(&["socks", "local", "remote"]),
    row(Tunnels, None, "SSH host").within("In each tunnel"),
    row(Tunnels, None, "Listen port").within("In each tunnel"),
    row(Tunnels, None, "Target host").within("In each tunnel"),
    row(Tunnels, None, "Target port").within("In each tunnel"),
    row(Tunnels, None, "User (optional)")
        .within("In each tunnel")
        .advanced(),
    row(Tunnels, None, "SSH port (optional)")
        .within("In each tunnel")
        .advanced(),
    row(Tunnels, None, "Jump hosts (optional)")
        .within("In each tunnel")
        .advanced()
        .keywords(&["proxyjump", "bastion", "sprung"]),
    row(Tunnels, None, "Listen address")
        .within("In each tunnel")
        .advanced()
        .keywords(&["bind", "127.0.0.1"]),
    // VPN
    whole(Vpn).keywords(&["wireguard", "tunnel"]),
    part(Vpn, "Import"),
    part(Vpn, "Profiles"),
    row(Vpn, Some("Import"), "Import a WireGuard file"),
    // Remote access: paired devices
    whole(Remote).keywords(&["fernzugriff", "remote", "pairing", "koppeln", "relay"]),
    part(Remote, "This device"),
    part(Remote, "Pair a device"),
    part(Remote, "Devices"),
    row(Remote, Some("Pair a device"), "Show a pairing code").keywords(&["qr"]),
    row(Remote, Some("Pair a device"), "Enter a pairing code"),
    // Remote access: relays and the direct path
    part(Remote, "Relays"),
    part(Remote, "Reachability"),
    part(Remote, "Paths to paired devices"),
    row(Remote, Some("Relays"), "Add a relay").keywords(&["invite", "einladung", "patina-relay"]),
    row(
        Remote,
        Some("Reachability"),
        "Paired devices may connect to this device",
    )
    .keywords(&["erreichbar", "reachable"]),
    row(Remote, Some("Reachability"), "Also while Patina is closed")
        .keywords(&["daemon", "dienst"]),
    row(Remote, Some("Reachability"), "Direct path (LAN, WireGuard)").keywords(&[
        "lan",
        "wireguard",
        "direktweg",
    ]),
    // Remote access: live sharing
    part(Remote, "Sharing").keywords(&["teilen", "share", "live"]),
    row(Remote, Some("Sharing"), "Hint for these hosts").key("sharing.hint_hosts"),
    row(Remote, Some("Sharing"), "Hint for panes with a VPN").key("sharing.hint_vpn"),
    row(Remote, Some("Sharing"), "Guests may watch for").key("sharing.guest_minutes"),
    row(Remote, Some("Sharing"), "Guests stop watching after")
        .key("sharing.idle_minutes")
        .keywords(&["idle", "leerlauf"]),
    // Team library
    whole(Library).keywords(&["git", "team", "share", "bibliothek", "teilen"]),
    part(Library, "Libraries"),
    part(Library, "Add a library"),
    row(Library, Some("Add a library"), "Name"),
    row(Library, Some("Add a library"), "Git URL").keywords(&["repository", "ssh", "https"]),
    row(Library, Some("Add a library"), "Branch"),
    // Extras
    whole(Extras),
    part(Extras, "Copy and paste"),
    row(Extras, Some("Copy and paste"), "Copy as Markdown").key("extras.copy_markdown"),
    row(Extras, Some("Copy and paste"), "Copy without prompts").key("extras.copy_without_prompt"),
    row(Extras, Some("Copy and paste"), "Clean up pasted text").key("extras.clean_paste"),
    row(Extras, Some("Copy and paste"), "PuTTY mode")
        .key("extras.putty_mode")
        .keywords(&["putty", "right click"]),
    part(Extras, "Hosts and groups"),
    row(Extras, Some("Hosts and groups"), "Ctrl+click on host names")
        .key("extras.ctrl_click_hosts"),
    row(
        Extras,
        Some("Hosts and groups"),
        "Name tabs after the ssh host",
    )
    .key("extras.tab_name_from_host"),
    part(Extras, "Display and control"),
    row(Extras, Some("Display and control"), "Dim inactive panes").key("extras.dim_inactive_panes"),
    row(Extras, Some("Display and control"), "Strength").at(Anchor::Row("Dim inactive panes")),
    row(
        Extras,
        Some("Display and control"),
        "Start time at command blocks",
    )
    .key("extras.block_timestamps")
    .keywords(&["timestamp", "zeitstempel"]),
    row(Extras, Some("Display and control"), "Time zone")
        .at(Anchor::Row("Start time at command blocks")),
    row(Extras, Some("Display and control"), "Progress in the tab").key("extras.tab_progress"),
    row(Extras, Some("Display and control"), "Visual bell")
        .key("extras.visual_bell")
        .keywords(&["bell", "glocke"]),
    row(
        Extras,
        Some("Display and control"),
        "Focus follows the mouse",
    )
    .key("extras.focus_follows_mouse"),
    row(
        Extras,
        Some("Display and control"),
        "Zoom panes with Ctrl+mouse wheel",
    )
    .key("extras.pane_zoom"),
    row(
        Extras,
        Some("Display and control"),
        "Ask before closing running programs",
    )
    .key("extras.confirm_close_running"),
    part(Extras, "Context menu").keywords(&["right click", "rechtsklick", "hide"]),
    row(Extras, Some("Hosts and groups"), BOUNDARIES)
        .key("extras.word_boundaries")
        .advanced()
        .keywords(&["double click", "doppelklick", "select"]),
    row(
        Extras,
        Some("Hosts and groups"),
        "Characters that end a word",
    )
    .at(Anchor::Row(BOUNDARIES))
    .advanced(),
    // Keyboard shortcuts
    whole(Keys).keywords(&["keys", "chord", "tasten", "kürzel"]),
    // Rules
    whole(Rules),
    part(Rules, "Automatic runs"),
    row(Rules, Some("Automatic runs"), "Run without asking"),
    row(Rules, Some("Automatic runs"), "Allow list").keywords(&["allow", "freigabe", "whitelist"]),
    part(Rules, "Rule log").advanced(),
    // Plugins
    whole(Plugins),
    row(Plugins, None, "Plugin documentation").keywords(&["docs", "help", "hilfe"]),
    part(Plugins, "Repositories").keywords(&["fetch", "repository"]),
    row(
        Plugins,
        Some("Repositories"),
        "Check for plugin updates once a day",
    ),
    part(Plugins, "Install from file"),
    // AI assistant
    whole(Ai).keywords(&["ki", "llm", "ollama", "openai", "chat"]),
    part(Ai, "Assistant"),
    row(Ai, Some("Assistant"), "Use the AI assistant"),
    part(Ai, "Providers"),
    row(Ai, None, "Name").within("In each provider"),
    row(Ai, None, "Kind of API").within("In each provider"),
    row(Ai, None, "URL").within("In each provider"),
    row(Ai, None, "Model").within("In each provider"),
    row(Ai, None, "API key (optional)").within("In each provider"),
    part(Ai, "Semantic search")
        .keywords(&["embedding", "index", "suche", "semantisch"])
        .needs(Feature::AiProvider),
    row(Ai, Some("Semantic search"), "Use the semantic search")
        .key("search.enabled")
        .needs(Feature::AiProvider),
    row(Ai, Some("Semantic search"), "Embedding model")
        .key("search.model")
        .needs(Feature::AiProvider),
    row(Ai, Some("Semantic search"), "Search index").needs(Feature::AiProvider),
    // Export & Import
    whole(Transfer).keywords(&["backup", "sicherung"]),
    part(Transfer, "Export"),
    part(Transfer, "Import"),
    // Privacy
    whole(Privacy).keywords(&["datenschutz", "privacy"]),
    part(Privacy, "Presentation mode").keywords(&[
        "presentation",
        "präsentation",
        "screen sharing",
        "bildschirm teilen",
        "mask",
        "maskieren",
        "demo",
    ]),
    row(Privacy, Some("Presentation mode"), "Mask")
        .key("presentation.mask")
        .keywords(&["ip", "host", "user", "token", "password", "email"]),
    part(Privacy, "Classification levels")
        .keywords(&["einstufung", "vertraulich", "geheim"])
        .needs(Feature::AiProvider),
    row(
        Privacy,
        Some("Classification levels"),
        "Use classification levels",
    )
    .needs(Feature::AiProvider),
    part(Privacy, "Redaction").needs(Feature::AiProvider),
    row(Privacy, Some("Redaction"), "Redact before sending").needs(Feature::AiProvider),
    // Secrets
    whole(Secrets).keywords(&[
        "vault",
        "tresor",
        "password",
        "passwort",
        "token",
        "yubikey",
        "fido2",
        "geheimnis",
    ]),
    part(Secrets, "Create a vault"),
    row(Secrets, Some("Create a vault"), "Vault password"),
    row(Secrets, Some("Create a vault"), "Repeat the password"),
    row(Secrets, Some("Create a vault"), "Security key").keywords(&["yubikey", "fido2"]),
    // Policy
    whole(Policy).keywords(&["administrator", "admin", "richtlinie"]),
    // Rights
    whole(Rights).keywords(&[
        "permission",
        "permissions",
        "audit",
        "revoke",
        "berechtigung",
        "erlaubnis",
    ]),
    // System
    whole(System),
    row(System, None, "One Patina for all windows")
        .key("general.single_instance")
        .keywords(&["single instance", "instanz"]),
    row(System, None, "Log level")
        .key("general.log_level")
        .keywords(&["debug", "log", "trace"]),
    row(System, None, "Software rendering")
        .key("appearance.software_rendering")
        .keywords(&["gpu", "graphics", "driver", "wgpu", "grafik", "treiber"]),
    part(System, "Tool check").keywords(&["programs", "missing", "programme", "fehlt", "mosh"]),
];

/// The texts a query is matched against besides the shown label: the English label, the
/// label in the other language, where it is, the page and the extra words.
fn secondary(entry: &Entry) -> Vec<&'static str> {
    let mut texts = vec![entry.label, tr_in(other_language(), entry.label)];
    texts.extend(entry.section.map(tr));
    texts.extend(entry.within.map(tr));
    texts.push(entry.page.label());
    texts.push(entry.page.section().label());
    texts.extend(entry.keywords.iter().copied());
    texts.extend(entry.key);
    texts
}

/// The entries that match `query`, best first (ties in the order of the list): indices into
/// [`ENTRIES`], at most [`MAX_HITS`]. Empty for a query shorter than [`MIN_QUERY_CHARS`].
/// Entries of a feature that is not set up (`ready` says) are left out.
pub fn search(query: &str, ready: impl Fn(Feature) -> bool) -> Vec<usize> {
    let query = query.trim();
    if query.chars().count() < MIN_QUERY_CHARS {
        return Vec::new();
    }
    let mut hits: Vec<(i32, usize)> = ENTRIES
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.needs.is_none_or(&ready))
        .filter_map(|(index, entry)| {
            best_match(query, tr(entry.label), &secondary(entry)).map(|found| (found.score, index))
        })
        .collect();
    // Stable: equal scores keep the order of the list.
    hits.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    hits.into_iter()
        .take(MAX_HITS)
        .map(|(_, index)| index)
        .collect()
}

/// The values of config.toml for `settings`, by key.
fn values(settings: &Settings) -> HashMap<String, config::Value> {
    config::entries(&config::serialize(settings))
        .into_iter()
        .collect()
}

/// The keys of [`ENTRIES`] whose value in `settings` differs from the default.
pub fn changed_keys(settings: &Settings) -> BTreeSet<&'static str> {
    let (now, default) = (values(settings), values(&Settings::default()));
    ENTRIES
        .iter()
        .filter_map(|entry| entry.key)
        .filter(|key| now.get(*key) != default.get(*key))
        .collect()
}

/// Whether the entry with `key` can be reset now: listed, and not held by the system policy.
pub fn resettable(key: &str) -> bool {
    ENTRIES
        .iter()
        .find(|entry| entry.key == Some(key))
        .is_some_and(|entry| {
            entry
                .lock
                .is_none_or(|lock| !crate::policy::current().locked(lock))
        })
}

/// `settings` with the option `key` back at its default; `None` when it cannot be reset
/// ([`resettable`]) or has no value of its own in the file.
pub fn reset(settings: &Settings, key: &str) -> Option<Settings> {
    if !resettable(key) {
        return None;
    }
    let (section, name) = key.split_once('.')?;
    let default = values(&Settings::default()).remove(key)?;
    let text = format!("[{section}]\n{name} = {}\n", config::value_text(&default));
    Some(config::apply_keys(&text, settings))
}

/// How many entries of `page` are in its "Advanced" block.
#[cfg(test)]
pub fn advanced_count(page: Category) -> usize {
    ENTRIES
        .iter()
        .filter(|entry| entry.page == page && entry.advanced)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::tests::has_german;

    /// The search with every feature set up.
    fn find(query: &str) -> Vec<usize> {
        search(query, |_| true)
    }

    fn labels(hits: &[usize]) -> Vec<&'static str> {
        hits.iter().map(|&index| ENTRIES[index].label).collect()
    }

    #[test]
    fn every_text_of_the_list_is_translated() {
        for entry in ENTRIES {
            assert!(has_german(entry.label), "{}", entry.label);
            for text in entry.section.iter().chain(&entry.within) {
                assert!(has_german(text), "{text}");
            }
        }
    }

    #[test]
    fn every_key_is_a_key_of_the_config_file_and_resets_to_its_default() {
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
        let default = Settings::default();
        let known = values(&default);
        assert!(changed_keys(&default).is_empty());
        let mut seen = BTreeSet::new();
        for entry in ENTRIES {
            let Some(key) = entry.key else { continue };
            assert!(known.contains_key(key), "{key} is no key of config.toml");
            assert!(seen.insert(key), "{key} belongs to one row only");
            assert!(
                matches!(entry.anchor, Anchor::Row(label) if label == entry.label),
                "{key}: only a row of its own shows the mark"
            );
            assert_eq!(reset(&default, key).as_ref(), Some(&default), "{key}");
        }
        // A changed value is found and reset, the others stay.
        let mut changed = default.clone();
        changed.general.animations = false;
        changed.extras.visual_bell = true;
        changed.hosts.per_tab = 30;
        assert_eq!(
            changed_keys(&changed).into_iter().collect::<Vec<_>>(),
            ["extras.visual_bell", "general.animations", "hosts.per_tab"]
        );
        let back = reset(&changed, "hosts.per_tab").unwrap();
        assert_eq!(back.hosts.per_tab, default.hosts.per_tab);
        assert!(!back.general.animations && back.extras.visual_bell);
        assert_eq!(reset(&changed, "no.such_key"), None);
        // The search finds an option by its key.
        assert!(labels(&find("scrollback_lines")).contains(&"Scrollback lines"));
    }

    #[test]
    fn short_queries_find_nothing_and_long_ones_stay_bounded() {
        assert!(find("").is_empty());
        assert!(find(" s ").is_empty());
        assert!(find("ß").is_empty());
        for query in [
            "ab".repeat(5_000),
            "ä€😀".repeat(3_400),
            "\u{0}\u{7f}\u{202e} x".into(),
            "e e e e e e e e e e e e".into(),
        ] {
            assert!(find(&query).len() <= MAX_HITS);
        }
    }

    #[test]
    fn options_are_found_by_label_keyword_and_the_other_language() {
        // Both languages are searched whichever is shown (other tests switch it meanwhile).
        assert!(labels(&find("scrollback")).contains(&"Scrollback lines"));
        let entry = ENTRIES
            .iter()
            .find(|entry| entry.label == "Scrollback lines")
            .unwrap();
        assert_eq!(
            (entry.page, entry.section),
            (Category::Terminal, Some("Scrollback and selection"))
        );
        for query in ["sprung", "bastion"] {
            assert!(
                labels(&find(query)).contains(&"Jump hosts (optional)"),
                "{query}"
            );
        }
        let jump = ENTRIES
            .iter()
            .find(|entry| entry.label == "Jump hosts (optional)")
            .unwrap();
        assert_eq!(
            (jump.page, jump.within, jump.section, jump.advanced),
            (Category::Tunnels, Some("In each tunnel"), None, true)
        );
        assert!(jump.location().contains(" · "));
        // A word of the German label finds it with the interface in English.
        let german = tr_in(crate::i18n::Lang::De, "Scrollback lines");
        let word = german
            .split_whitespace()
            .max_by_key(|word| word.chars().count())
            .unwrap();
        assert!(labels(&find(word)).contains(&"Scrollback lines"), "{word}");
        let log = find("log level");
        let level = log
            .iter()
            .find(|&&index| ENTRIES[index].label == "Log level")
            .expect("Log level");
        assert_eq!(ENTRIES[*level].page, Category::System);
        assert!(labels(&find("log")).contains(&"Log level"));
    }

    #[test]
    fn the_redaction_the_live_host_commands_and_the_allow_list_are_found() {
        for query in ["redact", "schwärzen"] {
            assert!(
                labels(&find(query)).contains(&"Redact by default"),
                "{query}"
            );
        }
        assert!(labels(&find("muster")).contains(&"Own patterns"));
        for query in ["confirmation", "bestätigen"] {
            assert!(
                labels(&find(query)).contains(&"Commands that need confirmation on live hosts"),
                "{query}"
            );
        }
        assert!(labels(&find("allow list")).contains(&"Allow list"));
        assert!(labels(&find("freigabe")).contains(&"Allow list"));
    }

    #[test]
    fn software_rendering_is_found_by_the_graphics_words() {
        for query in ["gpu", "graphics", "driver", "treiber", "software"] {
            assert!(
                labels(&find(query)).contains(&"Software rendering"),
                "{query}"
            );
        }
    }

    #[test]
    fn the_list_has_each_place_once_and_a_line_per_page() {
        for (index, entry) in ENTRIES.iter().enumerate() {
            assert!(
                !ENTRIES[..index].iter().any(|other| other.page == entry.page
                    && other.label == entry.label
                    && other.within == entry.within
                    && other.anchor == entry.anchor),
                "{entry:?} twice"
            );
        }
        for page in Category::ALL {
            assert!(
                ENTRIES
                    .iter()
                    .any(|entry| entry.page == page && entry.anchor == Anchor::Page),
                "{page:?}"
            );
        }
        assert!(advanced_count(Category::Terminal) >= 2);
        assert_eq!(advanced_count(Category::Keys), 0);
    }
}
