// SPDX-License-Identifier: GPL-3.0-or-later
//! The static table of the plain settings of the core: one line per key of the 2.x config file
//! that is a bool, a number, a choice, a text or a list. The schema (`schema.rs`) and the
//! settings window are generated from it. Defaults are not listed: they are the defaults of
//! `config::Settings`, read through the bridge, so they cannot drift (a test checks the kinds).
//!
//! The English texts are the keys of the translation tables (`tr()`); the German lives in
//! `i18n/de_*.rs` for now.

use crate::settings_ui::Category;

/// How a row is edited and checked.
#[derive(Clone, Copy, Debug)]
pub(super) enum K {
    Bool,
    Int(i64, i64, i64),
    Float(f64, f64, f64),
    /// Free text (one line).
    Text,
    Path,
    /// `(stored value, English title)`.
    Choice(&'static [(&'static str, &'static str)]),
    /// A list of free texts.
    Texts,
    /// A list of paths.
    Paths,
    /// A list out of a fixed set.
    Set(&'static [(&'static str, &'static str)]),
}

/// One setting.
#[derive(Clone, Copy, Debug)]
pub(super) struct Row {
    pub key: &'static str,
    /// The schema section (its owner is in `SECTIONS`).
    pub section: &'static str,
    /// The page of the window that shows it.
    pub page: Category,
    pub title: &'static str,
    pub help: Option<&'static str>,
    pub kind: K,
    /// The policy right that can pin it (see `rights.rs`).
    pub lock: Option<&'static str>,
    pub restart: bool,
    pub when: Option<&'static str>,
    /// The heading above it on its page.
    pub group: Option<&'static str>,
    /// Inside the "Advanced" block of its page.
    pub advanced: bool,
    /// Another word that finds it, both languages (never shown).
    pub words: &'static str,
}

const fn row(key: &'static str, section: &'static str, page: Category, title: &'static str) -> Row {
    Row {
        key,
        section,
        page,
        title,
        help: None,
        kind: K::Bool,
        lock: None,
        restart: false,
        when: None,
        group: None,
        advanced: false,
        words: "",
    }
}

impl Row {
    const fn help(mut self, text: &'static str) -> Self {
        self.help = Some(text);
        self
    }
    const fn kind(mut self, kind: K) -> Self {
        self.kind = kind;
        self
    }
    const fn lock(mut self, right: &'static str) -> Self {
        self.lock = Some(right);
        self
    }
    const fn restart(mut self) -> Self {
        self.restart = true;
        self
    }
    const fn when(mut self, expr: &'static str) -> Self {
        self.when = Some(expr);
        self
    }
    const fn group(mut self, title: &'static str) -> Self {
        self.group = Some(title);
        self
    }
    const fn adv(mut self) -> Self {
        self.advanced = true;
        self
    }
    const fn words(mut self, words: &'static str) -> Self {
        self.words = words;
        self
    }
}

/// A section of the schema: id, owner module, English title, order.
pub(super) struct SectionDef {
    pub id: &'static str,
    pub owner: &'static str,
    pub title: &'static str,
    pub order: u32,
}

/// The owners are the module ids of the built-in features (`core` stays always on).
pub(super) const SECTIONS: &[SectionDef] = &[
    SectionDef {
        id: "general",
        owner: "core",
        title: "General",
        order: 10,
    },
    SectionDef {
        id: "appearance",
        owner: "core",
        title: "Appearance",
        order: 20,
    },
    SectionDef {
        id: "terminal",
        owner: "core",
        title: "Terminal",
        order: 30,
    },
    SectionDef {
        id: "editor",
        owner: "core",
        title: "Input editor",
        order: 31,
    },
    SectionDef {
        id: "notifications",
        owner: "core",
        title: "Notifications",
        order: 32,
    },
    SectionDef {
        id: "agents",
        owner: "agents",
        title: "Coding agents",
        order: 33,
    },
    SectionDef {
        id: "clipboard",
        owner: "clipboard",
        title: "Clipboard history",
        order: 34,
    },
    SectionDef {
        id: "files",
        owner: "files",
        title: "File browser",
        order: 35,
    },
    SectionDef {
        id: "preview",
        owner: "preview",
        title: "File preview",
        order: 36,
    },
    SectionDef {
        id: "blocks",
        owner: "blocks",
        title: "Command blocks",
        order: 36,
    },
    SectionDef {
        id: "soc",
        owner: "soc",
        title: "SOC tools",
        order: 37,
    },
    SectionDef {
        id: "case",
        owner: "case",
        title: "Evidence log",
        order: 38,
    },
    // Not the case module's: presentation mode, the timeline and the AI mask with these too.
    SectionDef {
        id: "redaction",
        owner: "core",
        title: "Redaction",
        order: 39,
    },
    SectionDef {
        id: "meter",
        owner: "core",
        title: "Performance meter",
        order: 40,
    },
    SectionDef {
        id: "hosts",
        owner: "core",
        title: "Hosts",
        order: 50,
    },
    SectionDef {
        id: "checks",
        owner: "checks",
        title: "Connection checks",
        order: 51,
    },
    SectionDef {
        id: "broadcast",
        owner: "broadcast",
        title: "Broadcast",
        order: 52,
    },
    SectionDef {
        id: "relay",
        owner: "relay",
        title: "Remote access",
        order: 60,
    },
    SectionDef {
        id: "presentation",
        owner: "presentation",
        title: "Presentation mode",
        order: 70,
    },
    SectionDef {
        id: "secrets",
        owner: "secrets",
        title: "Secrets",
        order: 71,
    },
    SectionDef {
        id: "extras",
        owner: "core",
        title: "Extras",
        order: 80,
    },
    SectionDef {
        id: "ai",
        owner: "ai",
        title: "AI assistant",
        order: 90,
    },
    SectionDef {
        id: "plugins",
        owner: "core",
        title: "Plugins",
        order: 91,
    },
    SectionDef {
        id: "system",
        owner: "core",
        title: "System",
        order: 100,
    },
];

const LANGUAGES: &[(&str, &str)] = &[("auto", "Automatic"), ("en", "English"), ("de", "Deutsch")];
const LEVELS: &[(&str, &str)] = &[
    ("error", "Error"),
    ("warn", "Warn"),
    ("info", "Info"),
    ("debug", "Debug"),
    ("trace", "Trace"),
];
const ON_START: &[(&str, &str)] = &[
    ("session", "Last session"),
    ("layout", "Start layout"),
    ("both", "Both"),
];
const CURSORS: &[(&str, &str)] = &[
    ("block", "Block"),
    ("beam", "Beam"),
    ("underline", "Underline"),
];
const LINKS: &[(&str, &str)] = &[
    ("ctrl", "Ctrl+click"),
    ("ctrl_shift", "Ctrl+Shift+click"),
    ("off", "Off"),
];
const HISTORY: &[(&str, &str)] = &[
    ("file", "Kept on disk"),
    ("memory", "This session only"),
    ("off", "Off"),
];
const SCREENS: &[(&str, &str)] = &[
    ("follow", "Follow"),
    ("primary", "Primary"),
    ("1", "1"),
    ("2", "2"),
    ("3", "3"),
    ("4", "4"),
    ("5", "5"),
    ("6", "6"),
    ("7", "7"),
    ("8", "8"),
];
const GROUP_LAYOUT: &[(&str, &str)] = &[
    ("distributed", "Grid, spread over tabs"),
    ("single_tab", "All in one tab"),
];
const STATE_MODES: &[(&str, &str)] = &[
    ("off", "Off"),
    ("hosts", "For host patterns"),
    ("all", "For all systems"),
];
const STATE_CHECKS: &[(&str, &str)] = &[
    ("services", "Failed services"),
    ("disks", "Full file systems"),
    ("load", "System load"),
    ("uptime", "Uptime"),
    ("reboot", "Reboot needed"),
];
const CLOCKS: &[(&str, &str)] = &[("utc", "UTC"), ("local", "Local time")];
const UNLOCKED_HOURS: &[(&str, &str)] =
    &[("4", "4 h"), ("8", "8 h"), ("12", "12 h"), ("24", "24 h")];
const QUICK_UNLOCK: &[(&str, &str)] = &[("off", "Off"), ("keyring", "Keyring"), ("tpm", "TPM 2.0")];
const ACCESS: &[(&str, &str)] = &[
    ("free", "Free"),
    ("confirm", "Ask"),
    ("confirm-touch", "Ask + touch"),
    ("blocked", "Never"),
];
const WORDS: &[(&str, &str)] = &[
    ("default", "Standard"),
    ("hosts", "Hosts"),
    ("custom", "Custom"),
];
const AGENT_PLACE: &[(&str, &str)] = &[
    ("channel", "Beside the pane (invisible)"),
    ("pane", "In the pane (visible)"),
];
const AGENT_REACH: &[(&str, &str)] = &[("one", "This pane"), ("all", "All panes")];
const KEEP_HISTORY: &[(&str, &str)] = &[
    ("off", "Never"),
    ("ask", "Ask"),
    ("case", "Always, into the case file"),
];
const CATEGORIES: &[(&str, &str)] = &[
    ("ip", "IP addresses"),
    ("host", "Host names"),
    ("user", "User names"),
    ("secret", "Tokens and passwords"),
    ("email", "E-mail addresses"),
    ("custom", "Own patterns"),
];

/// The optional columns of the entries table (`secrets::session::settings::TABLE_COLUMNS`).
const TABLE_COLUMNS: &[(&str, &str)] = &[
    ("user", "User"),
    ("place", "URL / used by"),
    ("source", "Stored in"),
    ("changed", "Changed"),
    ("level", "Level"),
];

use Category as C;

/// All plain settings, in the order of their pages.
pub(super) const ROWS: &[Row] = &[
    // General
    row("general.language", "general", C::General, "Language").words("english deutsch sprache")
        .kind(K::Choice(LANGUAGES))
        .group("Language and start"),
    row("general.check_updates", "general", C::General, "Check for updates automatically").words("update version")
        .lock("settings.pin.check-updates")
        .group("Language and start"),
    row("general.restore_session", "general", C::General, "Restore session at startup").words("session sitzung")
        .help("Reopens tabs, splits, folders and pane names.")
        .group("Language and start"),
    row("general.persistent_sessions", "general", C::General, "Keep shells running in the background").words("persistent session background detach tmux hintergrund sitzung")
        .lock("settings.pin.persistent-sessions")
        .help("When you close Patina, it asks whether your shells and ssh connections keep running. The next start brings them back with their tabs and output. Applies to shells opened from now on.")
        .group("Language and start"),
    row("general.animations", "general", C::General, "Animations").words("motion bewegung")
        .group("Language and start"),
    row("general.whats_new", "general", C::General, "Show \"What's new\" after updates")
        .words("changelog release notes neuigkeiten")
        .group("Language and start"),
    row("dropdown.height", "general", C::General, "Height")
        .kind(K::Int(10, 100, 10))
        .group("Dropdown window"),
    row("dropdown.width", "general", C::General, "Width")
        .kind(K::Int(20, 100, 10))
        .group("Dropdown window"),
    row("dropdown.screen", "general", C::General, "Screen").words("monitor bildschirm")
        .kind(K::Choice(SCREENS))
        .group("Dropdown window")
        .help("Follow: the screen of the last Patina window."),
    row("dropdown.always_on_top", "general", C::General, "Always on top").group("Dropdown window"),
    row("dropdown.hide_on_unfocus", "general", C::General, "Hide when another app is focused")
        .group("Dropdown window"),
    // Start (page Layouts)
    row("general.on_start", "general", C::Layouts, "On start").words("start layout")
        .kind(K::Choice(ON_START))
        .group("When Patina starts")
        .help("Start layout: only the start layout. Both: the start layout, then the other tabs of the last session. Starting Patina again while it runs opens one new window with a fresh tab."),
    // Appearance
    row("appearance.scheme", "appearance", C::Appearance, "Color scheme")
        .kind(K::Text),
    row("appearance.accent", "appearance", C::Appearance, "Accent color")
        .words("colour accent akzent farbe highlight")
        .kind(K::Text),
    row("appearance.font_size", "appearance", C::Appearance, "Font size")
        .kind(K::Float(8.0, 32.0, 1.0))
        .group("Font")
        .help("The same value as zoom (Ctrl+Plus / Ctrl+Minus)."),
    row("appearance.ligatures", "appearance", C::Appearance, "Ligatures").words("ligature ligaturen fira code")
        .group("Font")
        .help("Draws combinations such as => and == as one symbol when the font has them (JetBrains Mono does). The cursor and selections still work per character."),
    row("appearance.ui_scale", "appearance", C::Appearance, "Interface size")
        .kind(K::Int(70, 200, 5))
        .help("Scales bars, buttons and dialogs. The terminal text keeps its own size.")
        .group("Interface"),
    row("appearance.background_opacity", "appearance", C::Appearance, "Background opacity").words("transparent")
        .kind(K::Int(30, 100, 5))
        .group("Transparency")
        .help("Below 100 % the desktop shows through the terminal area; tabs, bars and menus stay opaque. Light schemes stay more readable with a higher opacity."),
    row("appearance.blur", "appearance", C::Appearance, "Blur behind the terminal").words("kde wayland")
        .group("Transparency")
        .adv(),
    // Terminal
    row("terminal.cursor_shape", "terminal", C::Terminal, "Cursor shape").words("block beam underline")
        .kind(K::Choice(CURSORS))
        .group("Cursor"),
    row("terminal.cursor_blink", "terminal", C::Terminal, "Cursor blink").group("Cursor"),
    row("terminal.scrollback_lines", "terminal", C::Terminal, "Scrollback lines").words("history verlauf")
        .kind(K::Int(0, 100_000, 1000))
        .group("Scrollback and selection"),
    row("terminal.copy_on_select", "terminal", C::Terminal, "Copy on select").words("clipboard zwischenablage")
        .group("Scrollback and selection")
        .help("Also copy to the clipboard when text is selected (the primary selection is always set)."),
    row("terminal.link_modifier", "terminal", C::Terminal, "Open links with").words("url link hyperlink ctrl browser")
        .kind(K::Choice(LINKS))
        .group("Scrollback and selection")
        .help("Web, mail, file and program links in the terminal. Off: a click only selects; the context menu still offers \u{201c}Open link\u{201d}."),
    row("terminal.images", "terminal", C::Terminal, "Show images in the terminal (kitty graphics, Sixel)").words("sixel kitty bilder")
        .group("Images")
        .help("Only direct transfer; files and shared memory are refused. Limits: 4096×4096-pixel images (16 MP), 128 MiB per pane."),
    row("terminal.images_ssh", "terminal", C::Terminal, "Also in ssh panes")
        .group("Images")
        .when("setting.terminal.images")
        .help("Panes of a host and panes with ssh or tsh in the foreground. Output from other machines is trusted less, so this is off unless you turn it on."),
    row("shell.integration", "terminal", C::Terminal, "Shell integration").words("osc 133 prompt blocks")
        .group("Shell")
        .adv()
        .restart()
        .help("Marks prompts and commands in new bash, zsh and fish panes (separators, red mark for failed commands, header with time, duration and exit code; jump with Ctrl+Shift+Up/Down, to failed commands with Shift+Alt+Up/Down). Only plain local shells are set up; applies to new panes."),
    row("terminal.highlight_user_host", "terminal", C::Terminal, "Highlight user@host in the prompt")
        .group("Shell")
        .adv()
        .help("Colours user@host in the prompt in bold (verdigris; copper for root, red on live hosts) and shows it in the pane's header row. A colour hint only: output can never trigger anything, and the confirmation before dangerous commands applies only to panes opened as live hosts. Without the shell integration (ssh, other shells) it also estimates where commands start and end; such blocks are marked as estimated."),
    row("terminal.git_info", "terminal", C::Terminal, "Git info in the pane header").words("git branch zweig commit")
        .group("Shell")
        .adv()
        .help("Shows branch, changed files, ahead/behind and the last commit of the folder a local pane is in. Patina only runs read-only git commands on this computer (never fetch, pull or push) and never looks at panes of hosts."),
    row("terminal.kitty_keyboard", "terminal", C::Terminal, "Kitty keyboard protocol").words("csi u kitty tastatur")
        .group("Keyboard")
        .adv()
        .help("Programs that ask for it (such as Neovim, Helix or fish 4) get every key with its modifiers unambiguously. Off: all programs get the classic xterm keys. Patina's shortcuts are not affected."),
    row("terminal.log_highlight", "terminal", C::Terminal, "Highlight log output").words("ioc ip hash log analyse")
        .group("Log highlighting")
        .help("Colours IP addresses, hashes, URLs, timestamps and error words in the terminal, and entries of your IOC lists in a strong style. A click on a coloured text copies it. A profile can switch it on or off for its own panes (log_highlight)."),
    row("terminal.mark_iocs", "soc", C::Terminal, "Mark IOCs in the output").words("ioc indicator soc defang markieren")
        .group("Log highlighting")
        .help("A dotted line under the IP addresses, domains, URLs, e-mail addresses and hashes that \"Find IOCs\" takes, in the visible output of every pane. It never changes the colours of the text, so it goes together with log highlighting. A right click on a marked value copies it, also defanged."),
    row("terminal.time_hover", "terminal", C::Terminal, "Timestamps in UTC and local time").words("utc zeitzone time zone epoch unix syslog zeitstempel")
        .group("Log highlighting")
        .help("The pointer over a timestamp in the output (ISO 8601, syslog, web server logs, Unix time in seconds or milliseconds) shows it in UTC and in local time. A time without a zone is taken as local time and marked so."),
    row("terminal.ioc_files", "terminal", C::Terminal, "IOC lists")
        .kind(K::Paths)
        .group("Log highlighting")
        .adv(),
    // Notifications
    row("notifications.enabled", "notifications", C::Terminal, "Notify when long commands finish").words("notify benachrichtigung")
        .group("Notifications")
        .help("Shows a short notice with the exit code and marks the tab when a command ends where you cannot see it (another tab or window, a maximised pane, the hidden dropdown); a click on the notice shows the pane. Commands are recognised by the shell integration, or by a prompt with user@host coming back."),
    row("notifications.finished_after_secs", "notifications", C::Terminal, "Only for commands that ran at least").words("delay seconds sekunden")
        .kind(K::Int(1, 3600, 5))
        .when("setting.notifications.enabled")
        .group("Notifications")
        .adv(),
    row("notifications.desktop", "notifications", C::Terminal, "Desktop notifications")
        .group("Notifications")
        .help("Off by default. Sent with notify-send, also while the window is in the background: program name, exit code and duration, nothing else. Only for local panes with the shell integration."),
    row("notifications.agents", "agents", C::Terminal, "Watch coding agents").words("agent claude codex aider ki resume")
        .group("Notifications")
        .help("Marks the tab and shows a notice when a coding agent (claude, codex, aider, …) in a pane waits for your input, and after a restart offers to resume it. Your desktop notifications setting applies."),
    row("notifications.agent_quiet_secs", "agents", C::Terminal, "Also count silence as waiting after").words("agent quiet silence stille timeout")
        .kind(K::Int(0, 3600, 10))
        .when("setting.notifications.agents")
        .group("Notifications")
        .help("A question or approval prompt at the bottom of the agent's screen is the main sign that it waits. Silence alone counts only after this time; Off: never."),
    // Input editor
    row("editor.enabled", "editor", C::Terminal, "Use the input editor in new panes").words("editor ctrl+shift+j")
        .group("Input editor")
        .help("A text field under the terminal for the command line: mouse, selection, several lines (Shift+Enter), suggestions. Active only while the shell waits at a recognised prompt, never in full-screen programs or at password prompts."),
    row("editor.suggestions", "editor", C::Terminal, "Show suggestions while typing").words("suggestion autocomplete vorschlag")
        .group("Input editor")
        .help("The newest matching command of this host, or a snippet, appears grey after the cursor; Tab or → takes it. Ctrl+R lists all suggestions."),
    row("editor.history", "editor", C::Terminal, "Input history").words("history verlauf")
        .kind(K::Choice(HISTORY))
        .lock("settings.pin.editor-history")
        .group("Input editor"),
    row("editor.history_max", "editor", C::Terminal, "Commands kept per host")
        .kind(K::Int(10, 10_000, 100))
        .when("setting.editor.history != \"off\"")
        .group("Input editor"),
    // Clipboard, files, blocks, SOC
    row("terminal.clipboard_history_minutes", "clipboard", C::Terminal, "Clipboard history").words("clipboard zwischenablage verlauf history")
        .kind(K::Int(0, 120, 5))
        .lock("settings.pin.clipboard-history")
        .group("Scrollback and selection")
        .help("Patina's own copies, kept only in memory for this long. Copies with a password or key are never kept."),
    row("preview.max_size_mib", "preview", C::Terminal, "Most a preview reads of a file").words("preview vorschau size groesse mib")
        .kind(K::Int(1, 8, 1))
        .group("File preview")
        .help("The first part of a file the preview pane shows, in MiB (a log: the last part). Never more than 8 MiB, 100000 lines."),
    row("preview.follow", "preview", C::Terminal, "A preview of a log follows its end").words("preview vorschau log tail follow")
        .group("File preview"),
    row("preview.wrap", "preview", C::Terminal, "Preview wraps long lines").words("preview vorschau umbruch wrap")
        .group("File preview"),
    row("terminal.files_follow", "files", C::Terminal, "File browser follows the pane's folder").words("osc 7 cwd folder ordner sftp dateibrowser")
        .group("Shell")
        .adv()
        .help("While the file browser is open, it shows the folder of the focused pane when that changes: the folder its shell reports (OSC 7) or, for a local shell, the one the system knows. A host's folder is only shown while the file browser is connected to that pane's host; it never connects by itself."),
    row("terminal.csv_formula_guard", "terminal", C::Terminal, "Guard CSV copies against formulas").words("csv table tabelle excel injection formel")
        .group("Shell")
        .adv()
        .help("The table view's Copy as CSV puts a ' before cells that start with =, +, -, @, a tab or a carriage return, so a spreadsheet shows them as text instead of running them as formulas. Plain numbers stay as they are."),
    // Evidence log
    row("recording.folder", "case", C::Terminal, "Folder for evidence logs").words("recording aufzeichnung")
        .kind(K::Path)
        .group("Evidence log")
        .adv()
        .help("Where evidence logs are saved (readable only by you). Empty: the default shown in grey. The logs can contain sensitive data."),
    row("recording.keep_days", "case", C::Terminal, "Delete evidence logs after").words("retention")
        .kind(K::Int(0, 3650, 1))
        .group("Evidence log")
        .adv()
        .help("Logs in the folder that were last written longer ago are deleted, at start and once a day. Only files Patina named, never running logs. Off: kept forever."),
    row("recording.auto_hosts", "case", C::Terminal, "Start automatically for hosts").words("auto live")
        .kind(K::Text)
        .lock("settings.pin.recording")
        .group("Evidence log"),
    row("recording.redact", "case", C::Terminal, "Redact by default").words("redact schwärzen token password passwort secret")
        .kind(K::Set(CATEGORIES))
        .group("Evidence log")
        .help("Ticked in the export and used by “Copy block as evidence”."),
    row("recording.redact_patterns", "redaction", C::Terminal, "Own patterns").words("redact schwärzen regex muster")
        .kind(K::Texts)
        .group("Redaction")
        .help("One regular expression per line (no look-around, no backreferences)."),
    // Performance meter (the page draws the sources itself; the keys live here)
    row("meter.enabled", "meter", C::Meter, "Show the performance meter").words("cpu ram load")
        .help("Values of this computer in the header bar, between search and broadcast. A click shows the last minutes and the busiest processes."),
    row("meter.clock", "meter", C::Meter, "Clock").kind(K::Choice(CLOCKS)).words("utc uhr"),
    row("meter.interval_ms", "meter", C::Meter, "Interval")
        .kind(K::Int(500, 60_000, 500))
        .adv()
        .help("How often the values are read (0.5 to 60 s)."),
    row("meter.items", "meter", C::Meter, "Shown values").kind(K::Texts),
    row("meter.thresholds", "meter", C::Meter, "Thresholds").kind(K::Texts).adv(),
    row("meter.vpn_interfaces", "meter", C::Meter, "VPN interfaces").words("vpn anyconnect")
        .kind(K::Texts)
        .group("Sources")
        .adv(),
    row("meter.vpn_by_type", "meter", C::Meter, "Detect tunnels by type").words("wireguard tun")
        .group("Sources")
        .adv(),
    row("meter.vpn_names", "meter", C::Meter, "VPN names")
        .kind(K::Texts)
        .group("Sources")
        .adv(),
    row("meter.net_interfaces", "meter", C::Meter, "Network interfaces")
        .kind(K::Texts)
        .group("Sources")
        .adv(),
    row("meter.disk_device", "meter", C::Meter, "Disk").kind(K::Text).group("Sources").adv(),
    row("meter.mount", "meter", C::Meter, "Mount point").kind(K::Text).group("Sources").adv(),
    row("meter.temp_sensor", "meter", C::Meter, "Temperature sensor")
        .kind(K::Text)
        .group("Sources")
        .adv(),
    row("meter.gpu_card", "meter", C::Meter, "Graphics card").kind(K::Text).group("Sources").adv().words("gpu nvidia"),
    row("meter.hidden_plugins", "meter", C::Meter, "Plugin entries").kind(K::Texts).adv(),
    // Hosts
    row("hosts.per_tab", "hosts", C::Hosts, "Hosts per tab")
        .kind(K::Int(1, 64, 1))
        .group("Groups")
        .help("Larger groups are spread over several tabs."),
    row("hosts.layout", "hosts", C::Hosts, "Layout").words("grid")
        .kind(K::Choice(GROUP_LAYOUT))
        .group("Groups"),
    row("hosts.keep_ended_connections", "hosts", C::Hosts, "Keep panes open when a connection ends")
        .group("Groups")
        .adv()
        .help("The output stays visible, with Reconnect (R) and Close (Enter). Off: the pane closes like a shell."),
    row("hosts.share_connections", "hosts", C::Hosts, "Share one connection per host")
        .lock("settings.pin.connection-sharing")
        .group("Shared ssh connections"),
    row("hosts.share_keep_seconds", "hosts", C::Hosts, "Keep an unused connection open for")
        .kind(K::Int(10, 3600, 10))
        .lock("settings.pin.connection-sharing")
        .when("setting.hosts.share_connections")
        .group("Shared ssh connections"),
    row("hosts.share_except", "hosts", C::Hosts, "Not for these hosts")
        .kind(K::Text)
        .lock("settings.pin.connection-sharing")
        .when("setting.hosts.share_connections")
        .group("Shared ssh connections"),
    row("hosts.ssh_config", "hosts", C::Hosts, "SSH config (~/.ssh/config)").group("Sources").adv(),
    row("hosts.lists", "hosts", C::Hosts, "Host lists").group("Sources"),
    row("hosts.history", "hosts", C::Hosts, "History").group("Sources"),
    row("hosts.teleport", "hosts", C::Hosts, "Teleport (tsh)").words("tsh")
        .group("Sources")
        .adv()
        .help("Used only when tsh is installed and you are logged in."),
    row("hosts.auto_check", "hosts", C::HostChecks, "Check hosts in the cockpit by itself")
        .help("The host cockpit checks the first hosts it shows by itself when it reads them; off: only when you ask."),
    // Connection checks (their own page beside the hosts)
    row("checks.hosts", "checks", C::HostChecks, "Check these hosts")
        .kind(K::Text)
        .group("Connection checks"),
    row("checks.lists", "checks", C::HostChecks, "Check these host lists and groups")
        .kind(K::Text)
        .group("Connection checks"),
    row("checks.interval_minutes", "checks", C::HostChecks, "Check every")
        .kind(K::Int(1, 60, 1))
        .group("Connection checks"),
    row("checks.off", "checks", C::HostChecks, "Connection checks")
        .kind(K::Texts)
        .group("Connection checks"),
    // System state when connecting (see `modules/checks/state.rs`)
    row("checks.state_mode", "checks", C::HostChecks, "Read the system state of Linux hosts").words("health zustand")
        .kind(K::Choice(STATE_MODES))
        .lock("settings.pin.connection-state")
        .group("System state when connecting")
        .help("One read-only command over the open ssh connection when a pane connects; the result shows on the host card. Without a shared connection the host card offers a button instead."),
    row("checks.state_hosts", "checks", C::HostChecks, "For these hosts")
        .kind(K::Text)
        .group("System state when connecting")
        .help("Host name patterns or tag:name, group:name, separated by commas, e.g. web-*."),
    row("checks.state_checks", "checks", C::HostChecks, "What to look at")
        .kind(K::Set(STATE_CHECKS))
        .group("System state when connecting"),
    row("checks.state_fs", "checks", C::HostChecks, "Flag file systems above")
        .kind(K::Int(50, 99, 1))
        .when("setting.checks.state_checks")
        .group("System state when connecting")
        .help("Percent used."),
    // Broadcast
    row("broadcast.live_pattern", "hosts", C::Hosts, "Live host pattern")
        .kind(K::Text)
        .group("Live hosts")
        .help("Comma-separated, e.g. -live-, *-prod-*"),
    row("broadcast.confirm_commands", "hosts", C::Hosts, "Commands that need confirmation on live hosts").words("confirm bestätigen rückfrage")
        .kind(K::Texts)
        .group("Live hosts")
        .help("One per line. Options may come in any order; sudo and the like are ignored."),
    row("broadcast.groups_default", "broadcast", C::Hosts, "Broadcast on for opened groups")
        .group("Broadcast")
        .adv(),
    row("broadcast.compare_outputs", "broadcast", C::Hosts, "Compare outputs after input line commands")
        .group("Broadcast input line")
        .adv()
        .help("Collects each pane's output until it is quiet for 1.5 s (at most 30 s), only in memory, and groups equal outputs. Never runs anything."),
    row("broadcast.history_file", "broadcast", C::Hosts, "Keep the broadcast history after a restart")
        .group("Broadcast input line")
        .adv()
        .help("Only the commands of the input line with time and hosts, never their output. Stored in a file only you can read."),
    // Remote access
    row("sharing.hint_hosts", "relay", C::Remote, "Hint for these hosts")
        .kind(K::Text)
        .group("Sharing"),
    row("sharing.hint_vpn", "relay", C::Remote, "Hint for panes with a VPN").group("Sharing"),
    row("sharing.guest_minutes", "relay", C::Remote, "Guests may watch for")
        .kind(K::Int(5, 480, 5))
        .group("Sharing"),
    row("sharing.idle_minutes", "relay", C::Remote, "Guests stop watching after").words("idle leerlauf")
        .kind(K::Int(1, 240, 1))
        .group("Sharing"),
    // Privacy and secrets
    row("presentation.mask", "presentation", C::Privacy, "Mask").words("ip host user token password email")
        .kind(K::Set(CATEGORIES))
        .group("Presentation mode"),
    row("secrets.lock_after_minutes", "secrets", C::SecretsLock, "Lock the vault after")
        .kind(K::Int(1, 240, 5))
        .group("Locking and notices"),
    row("secrets.lock_on_screen_lock", "secrets", C::SecretsLock, "Lock when the screen locks")
        .group("Locking and notices"),
    row("secrets.max_unlocked_hours", "secrets", C::SecretsLock, "Unlock again after at most")
        .kind(K::Choice(UNLOCKED_HOURS))
        .group("Locking and notices"),
    row("secrets.lock_notice", "secrets", C::SecretsLock, "Notice after an automatic lock")
        .group("Locking and notices"),
    row("secrets.pending_minutes", "secrets", C::SecretsLock, "Pending accesses expire after")
        .kind(K::Int(1, 30, 1))
        .group("Locking and notices"),
    row("secrets.quick_unlock", "secrets", C::SecretsLock, "Quick unlock")
        .kind(K::Choice(QUICK_UNLOCK))
        .group("Locking and notices"),
    row("secrets.quick_unlock_minutes", "secrets", C::SecretsLock, "Quick unlock stays possible for")
        .kind(K::Int(5, 1440, 5))
        .group("Locking and notices"),
    row("secrets.clipboard_clear_seconds", "secrets", C::SecretsEntries, "Clear a copied secret after")
        .kind(K::Int(0, 300, 5))
        .group("Protection"),
    row("secrets.rotation_days", "secrets", C::SecretsLock, "Remind to change secrets older than")
        .kind(K::Int(0, 3650, 30))
        .group("Protection"),
    row("secrets.backup_dir", "secrets", C::Secrets, "Backup folder")
        .kind(K::Text)
        .group("Protection")
        .help("A full path. Backups are the vault in its own encrypted format."),
    row("secrets.backup_weekly", "secrets", C::Secrets, "Weekly backup")
        .group("Protection")
        .help("Writes an encrypted backup into the backup folder every week while the vault is unlocked."),
    row("secrets.script_access", "secrets", C::SecretsScripts, "Access for scripts")
        .kind(K::Choice(ACCESS)),
    row("secrets.table_columns", "secrets", C::SecretsEntries, "Columns in the entries table")
        .kind(K::Set(TABLE_COLUMNS))
        .help("Which columns the table shows besides the name. The column menu of the table changes the same setting."),
    row("secrets.kdbx_files", "secrets", C::SecretsEntries, "KeePass files").kind(K::Texts),
    // Extras
    row("extras.copy_markdown", "extras", C::Extras, "Copy as Markdown")
        .group("Copy and paste")
        .help("Adds “Copy as Markdown” to the menus and the palette: the selection or a command block as a Markdown code block."),
    row("extras.copy_without_prompt", "extras", C::Extras, "Copy without prompts")
        .group("Copy and paste")
        .help("Copying across command blocks leaves out the prompts and the spaces at line ends; adds “Copy command and output” to the block menu. Needs the shell integration."),
    row("extras.clean_paste", "extras", C::Extras, "Clean up pasted text")
        .group("Copy and paste")
        .help("Typographic quotes, dashes, special spaces and invisible characters become plain ones before pasting; a short hint says how many."),
    row("extras.putty_mode", "extras", C::Extras, "PuTTY mode").words("putty right click")
        .group("Copy and paste")
        .help("Selecting copies to the clipboard at once, a right click pastes, Shift+right click opens the menu. Includes copy on select."),
    row("extras.ctrl_click_hosts", "extras", C::Extras, "Ctrl+click on host names")
        .group("Hosts and groups")
        .help("Ctrl+click on a host name or IP address in the output opens the quick connect with it filled in; it never connects by itself. Links come first."),
    row("extras.tab_name_from_host", "extras", C::Extras, "Name tabs after the ssh host")
        .group("Hosts and groups")
        .help("A tab without a name of its own shows the host its pane is connected to (checked every few seconds)."),
    row("extras.dim_inactive_panes", "extras", C::Extras, "Dim inactive panes")
        .group("Display and control")
        .help("In a tab with several panes, the text of the panes without the focus is dimmed."),
    row("extras.dim_strength", "extras", C::Extras, "Strength")
        .kind(K::Int(10, 70, 10))
        .when("setting.extras.dim_inactive_panes")
        .group("Display and control"),
    row("extras.block_timestamps", "blocks", C::Extras, "Start time at command blocks").words("timestamp zeitstempel")
        .group("Display and control")
        .help("Shows when each command started at the right end of its prompt line, in the time zone below (the same as the performance meter's clock). Needs the shell integration."),
    row("extras.tab_progress", "extras", C::Extras, "Progress in the tab")
        .group("Display and control")
        .help("Programs that report their progress (OSC 9;4) show it as a thin bar in their tab."),
    row("extras.visual_bell", "extras", C::Extras, "Visual bell").words("bell glocke")
        .group("Display and control")
        .help("The bell makes the pane light up briefly (at most once a second) and marks its tab while it is in the background. No sound."),
    row("extras.focus_follows_mouse", "extras", C::Extras, "Focus follows the mouse")
        .group("Display and control")
        .help("The pane under the pointer gets the keyboard focus after a short pause."),
    row("extras.pane_zoom", "extras", C::Extras, "Zoom panes with Ctrl+mouse wheel")
        .group("Display and control")
        .help("Changes the text size of the pane under the pointer only; “Reset pane zoom” in the palette goes back."),
    row("extras.confirm_close_running", "extras", C::Extras, "Ask before closing running programs")
        .group("Display and control")
        .help("Closing a pane, tab or window asks first when a program other than the shell still runs there."),
    row("extras.word_boundaries", "extras", C::Extras, "Word boundaries for double click").words("double click doppelklick select")
        .kind(K::Choice(WORDS))
        .group("Hosts and groups")
        .adv(),
    row("extras.word_separators", "extras", C::Extras, "Characters that end a word")
        .kind(K::Text)
        .when("setting.extras.word_boundaries == \"custom\"")
        .group("Hosts and groups")
        .adv()
        .help("Space and tab always end a word."),
    row("menu.hidden", "extras", C::Extras, "Context menu")
        .kind(K::Texts)
        .group("Context menu"),
    // AI
    row("search.enabled", "ai", C::Ai, "Use the semantic search")
        .when("ai.provider")
        .group("Semantic search")
        .help("Search the input history, evidence logs and case files with questions in plain words. Embeddings only come from an Ollama server on this computer; the index holds vectors and pointers, no text."),
    row("search.provider", "ai", C::Ai, "Embeddings from")
        .kind(K::Text)
        .when("ai.provider")
        .group("Semantic search"),
    row("search.model", "ai", C::Ai, "Embedding model")
        .kind(K::Text)
        .when("ai.provider")
        .group("Semantic search")
        .help("Embedding models the provider listed (List models above). Another model builds the index again."),
    row("agent.place", "ai", C::AiRights, "Where the agent runs read commands")
        .kind(K::Choice(AGENT_PLACE))
        .when("ai.provider")
        .group("AI agent")
        .words("agent execution place channel pane ausführungsort")
        .help("Beside the pane: commands that only read run as a separate process on this computer or over the pane's shared ssh connection, and the pane is not touched. In the pane: every command is typed there, where you see it. Commands that change something are always typed into the pane, after your approval."),
    row("agent.autonomous", "ai", C::AiRights, "Offer autonomous mode")
        .when("ai.provider")
        .group("AI agent")
        .words("agent autonomous autonom ki rights rechte")
        .help("Autonomous mode runs every command without asking. Every window still asks with a warning first, it is never saved and live hosts keep asking. Off by default."),
    row("agent.reach", "ai", C::AiRights, "Panes the AI may read at the start")
        .kind(K::Choice(AGENT_REACH))
        .when("ai.provider")
        .group("AI agent")
        .words("agent reach panes reichweite")
        .help("Which panes a new run reads. You can change it before each run in the panel; \"Chosen panes\" is picked there. At most 8 panes."),
    row("agent.hints", "ai", C::AiRights, "Event hints")
        .when("ai.provider")
        .group("AI agent")
        .words("agent hints events hinweise ereignis")
        .help("Short hints that a command finished, failed or printed something in a pane the AI reads. A hint holds no output, no command and no host name."),
    row("agent.keep_history", "ai", C::AiRights, "Keep the conversation of an ended session")
        .kind(K::Choice(KEEP_HISTORY))
        .when("ai.provider")
        .group("AI agent")
        .words("agent session history verlauf fallakte case file")
        .help("A session ends when the last pane it reaches closes or Patina quits. Never: the conversation is dropped. Ask: you decide whether it goes into the open case file. Always: it goes there at once (as a redacted transcript, only while a case file is open). Only the log stays in every case."),
    row("agent.plugins", "ai", C::AiRights, "Plugins whose data the agent may read")
        .kind(K::Texts)
        .when("ai.provider")
        .group("AI agent")
        .help("A plugin on this list may publish data under a name that starts with ai. for the agent; nothing else of a plugin reaches it."),
    // Plugins
    row("plugins.enabled", "plugins", C::Plugins, "Plugins")
        .lock("settings.pin.plugins")
        .help("Plugins run in a sandbox and can only do what you allow."),
    // System
    row("general.single_instance", "system", C::System, "One Patina for all windows").words("single instance instanz")
        .restart()
        .help("Starting Patina again opens a window in the running one (patina --toggle always reaches the Patina with the dropdown window).")
        .group("Program"),
    row("general.log_level", "system", C::System, "Log level").kind(K::Choice(LEVELS)).words("debug log trace")
        .group("Program"),
    row("appearance.software_rendering", "system", C::System, "Software rendering").words("gpu graphics driver wgpu grafik treiber")
        .restart()
        .help("Draws without the graphics card: slower, but works without a suitable graphics driver.")
        .group("Program"),
];
