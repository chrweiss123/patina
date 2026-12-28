// SPDX-License-Identifier: GPL-3.0-or-later
//! The search of the settings dialog: a fixed list of the options of every page (their
//! labels as the pages show them, where they are, whether they sit in the page's "Advanced"
//! block, and a few extra words), and the search over it.
//!
//! Only texts of the program are listed – never host names, snippet texts, profile names or
//! anything else the user wrote – and the query only lives in the dialog's state. A test
//! (`settings_ui`) keeps this list in step with the rows the pages build: a new row on a page
//! needs its line here (with `.advanced()` when it is inside the page's "Advanced" block).

use crate::i18n::{other_language, tr, tr_in};
use crate::palette_match::best_match;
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

    /// Where it is, as a hit shows it: "Page › Section" or "Page · In each profile".
    pub fn location(&self) -> String {
        let page = self.page.label();
        match (self.within, self.section) {
            (Some(within), _) => format!("{page} · {}", tr(within)),
            (None, Some(section)) => format!("{page} › {}", tr(section)),
            (None, None) => page.to_owned(),
        }
    }
}

use Category::{
    Ai, Appearance, Extras, General, Hosts, Keys, Layouts, Library, Meter, Plugins, Policy,
    Profiles, Remote, Rules, Snippets, Terminal, Transfer, Tunnels, Vpn,
};

const IMAGES: &str = "Show images in the terminal (kitty graphics, Sixel)";
const NOTIFY: &str = "Notify when long commands finish";
const BOUNDARIES: &str = "Word boundaries for double click";

/// Every option of the settings, page by page in the order of the pages.
pub const ENTRIES: &[Entry] = &[
    // General
    whole(General),
    row(General, None, "Language").keywords(&["english", "deutsch", "sprache"]),
    row(General, None, "Check for updates automatically").keywords(&["update", "version"]),
    row(General, None, "Check for updates now")
        .at(Anchor::Row("Check for updates automatically"))
        .keywords(&["update", "version"]),
    row(General, None, "Restore session at startup").keywords(&["session", "sitzung"]),
    row(General, None, "Keep shells running in the background").keywords(&[
        "persistent",
        "session",
        "background",
        "detach",
        "tmux",
        "hintergrund",
        "sitzung",
    ]),
    row(General, None, "Animations").keywords(&["motion", "bewegung"]),
    part(General, "Dropdown window").keywords(&["quake", "toggle"]),
    row(General, Some("Dropdown window"), "Height"),
    row(General, Some("Dropdown window"), "Width"),
    row(General, Some("Dropdown window"), "Screen").keywords(&["monitor", "bildschirm"]),
    row(General, Some("Dropdown window"), "Always on top"),
    row(
        General,
        Some("Dropdown window"),
        "Hide when another app is focused",
    ),
    row(General, None, "One Patina for all windows")
        .advanced()
        .keywords(&["single instance", "instanz"]),
    row(General, None, "Log level")
        .advanced()
        .keywords(&["debug", "log", "trace"]),
    // Appearance
    whole(Appearance),
    part(Appearance, "Color scheme").keywords(&["theme", "dark", "light", "thema", "farben"]),
    part(Appearance, "Font").keywords(&["font size", "family", "schrift"]),
    row(Appearance, Some("Font"), "Ligatures").keywords(&["ligature", "ligaturen", "fira code"]),
    part(Appearance, "Interface size").keywords(&["scale", "zoom", "skalierung"]),
    part(Appearance, "Transparency").keywords(&["opacity", "deckkraft"]),
    row(Appearance, Some("Transparency"), "Background opacity").keywords(&["transparent"]),
    row(Appearance, Some("Transparency"), "Blur behind the terminal")
        .advanced()
        .keywords(&["kde", "wayland"]),
    row(Appearance, None, "Software rendering")
        .advanced()
        .keywords(&["gpu", "graphics", "driver", "wgpu", "grafik", "treiber"]),
    // Terminal
    whole(Terminal),
    part(Terminal, "Cursor"),
    row(Terminal, Some("Cursor"), "Cursor shape").keywords(&["block", "beam", "underline"]),
    row(Terminal, Some("Cursor"), "Cursor blink"),
    part(Terminal, "Scrollback and selection"),
    row(
        Terminal,
        Some("Scrollback and selection"),
        "Scrollback lines",
    )
    .keywords(&["history", "verlauf"]),
    row(Terminal, Some("Scrollback and selection"), "Copy on select")
        .keywords(&["clipboard", "zwischenablage"]),
    row(
        Terminal,
        Some("Scrollback and selection"),
        "Clipboard history",
    )
    .keywords(&["clipboard", "zwischenablage", "verlauf", "history"]),
    part(Terminal, "Images"),
    row(Terminal, Some("Images"), IMAGES).keywords(&["sixel", "kitty", "bilder"]),
    row(Terminal, Some("Images"), "Also in ssh panes").at(Anchor::Row(IMAGES)),
    part(Terminal, "Log highlighting"),
    row(Terminal, Some("Log highlighting"), "Highlight log output")
        .keywords(&["ioc", "ip", "hash", "log", "analyse"]),
    row(
        Terminal,
        Some("Log highlighting"),
        "Timestamps in UTC and local time",
    )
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
    row(Terminal, Some("Notifications"), NOTIFY).keywords(&["notify", "benachrichtigung"]),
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
    .keywords(&["editor", "ctrl+shift+j"]),
    row(
        Terminal,
        Some("Input editor"),
        "Show suggestions while typing",
    )
    .keywords(&["suggestion", "autocomplete", "vorschlag"]),
    row(Terminal, Some("Input editor"), "Input history").keywords(&["history", "verlauf"]),
    row(Terminal, Some("Input editor"), "Commands kept per host"),
    row(
        Terminal,
        Some("Input editor"),
        "Delete the history of a host",
    )
    .keywords(&["history", "verlauf", "clear"]),
    part(Terminal, "Evidence log").keywords(&["recording", "aufzeichnung", "protokoll"]),
    row(Terminal, Some("Evidence log"), "Folder for evidence logs")
        .keywords(&["recording", "aufzeichnung"])
        .advanced(),
    row(Terminal, Some("Evidence log"), "Delete evidence logs after")
        .keywords(&["retention"])
        .advanced(),
    row(
        Terminal,
        Some("Evidence log"),
        "Start automatically for hosts",
    )
    .keywords(&["auto", "live"]),
    row(Terminal, Some("Evidence log"), "Saved evidence logs").keywords(&[
        "search",
        "export",
        "suchen",
        "exportieren",
    ]),
    row(Terminal, Some("Evidence log"), "Redact by default").keywords(&[
        "redact",
        "schwärzen",
        "token",
        "password",
        "passwort",
        "secret",
    ]),
    row(Terminal, Some("Evidence log"), "Own patterns").keywords(&[
        "redact",
        "schwärzen",
        "regex",
        "muster",
    ]),
    part(Terminal, "Presentation mode").keywords(&[
        "presentation",
        "präsentation",
        "screen sharing",
        "bildschirm teilen",
        "mask",
        "maskieren",
        "demo",
    ]),
    row(Terminal, Some("Presentation mode"), "Mask")
        .keywords(&["ip", "host", "user", "token", "password", "email"]),
    part(Terminal, "Shell").advanced(),
    row(Terminal, Some("Shell"), "Shell integration")
        .advanced()
        .keywords(&["osc 133", "prompt", "blocks"]),
    row(Terminal, Some("Shell"), "Highlight user@host in the prompt").advanced(),
    row(Terminal, Some("Shell"), "Git info in the pane header")
        .advanced()
        .keywords(&["git", "branch", "zweig", "commit"]),
    row(Terminal, Some("Shell"), "Guard CSV copies against formulas")
        .advanced()
        .keywords(&["csv", "table", "tabelle", "excel", "injection", "formel"]),
    row(
        Terminal,
        Some("Notifications"),
        "Only for commands that ran at least",
    )
    .advanced()
    .keywords(&["delay", "seconds", "sekunden"]),
    part(Terminal, "Keyboard").advanced(),
    row(Terminal, Some("Keyboard"), "Kitty keyboard protocol")
        .advanced()
        .keywords(&["csi u", "kitty", "tastatur"]),
    // Performance meter
    whole(Meter),
    row(Meter, None, "Show the performance meter").keywords(&["cpu", "ram", "load"]),
    row(Meter, None, "Clock").keywords(&["utc", "uhr"]),
    row(Meter, None, "More time zones").keywords(&["zeitzone", "time zone", "tz", "uhr", "clock"]),
    part(Meter, "Shown values"),
    row(Meter, Some("Shown values"), "Network of one interface"),
    row(Meter, None, "Interval").advanced(),
    part(Meter, "Thresholds").advanced(),
    part(Meter, "Sources").advanced(),
    row(Meter, Some("Sources"), "VPN interfaces")
        .advanced()
        .keywords(&["vpn", "anyconnect"]),
    row(Meter, Some("Sources"), "Detect tunnels by type")
        .advanced()
        .keywords(&["wireguard", "tun"]),
    row(Meter, Some("Sources"), "Network interfaces").advanced(),
    row(Meter, Some("Sources"), "Disk").advanced(),
    row(Meter, Some("Sources"), "Mount point").advanced(),
    row(Meter, Some("Sources"), "Temperature sensor").advanced(),
    row(Meter, Some("Sources"), "Graphics card")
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
    row(Layouts, Some("When Patina starts"), "On start").keywords(&["start layout"]),
    part(Layouts, "Saved layouts"),
    part(Layouts, "Workspaces").keywords(&["workspace", "environment", "variables", "env"]),
    row(Layouts, None, "Name").within("In each workspace"),
    row(Layouts, None, "Layout").within("In each workspace"),
    // Hosts & Broadcast
    whole(Hosts),
    part(Hosts, "Groups"),
    row(Hosts, Some("Groups"), "Hosts per tab"),
    row(Hosts, Some("Groups"), "Layout").keywords(&["grid"]),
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
    ),
    row(
        Hosts,
        Some("Shared ssh connections"),
        "Keep an unused connection open for",
    ),
    row(Hosts, Some("Shared ssh connections"), "Not for these hosts"),
    part(Hosts, "Live hosts").keywords(&["production", "prod"]),
    row(Hosts, Some("Live hosts"), "Live host pattern"),
    row(Hosts, Some("Live hosts"), "Try a host name"),
    row(
        Hosts,
        Some("Live hosts"),
        "Commands that need confirmation on live hosts",
    )
    .keywords(&["confirm", "bestätigen", "rückfrage"]),
    part(Hosts, "History"),
    row(Hosts, Some("History"), "Hosts opened before"),
    part(Hosts, "Host lists"),
    part(Hosts, "Host notes"),
    part(Hosts, "Saved broadcast selections"),
    part(Hosts, "Sources").advanced(),
    row(Hosts, Some("Sources"), "SSH config (~/.ssh/config)").advanced(),
    row(Hosts, Some("Sources"), "Host lists").advanced(),
    row(Hosts, Some("Sources"), "History").advanced(),
    row(Hosts, Some("Sources"), "Teleport (tsh)")
        .advanced()
        .keywords(&["tsh"]),
    row(
        Hosts,
        Some("Groups"),
        "Keep panes open when a connection ends",
    )
    .advanced(),
    part(Hosts, "Broadcast").advanced(),
    row(Hosts, Some("Broadcast"), "Broadcast on for opened groups").advanced(),
    part(Hosts, "Broadcast input line").advanced(),
    row(
        Hosts,
        Some("Broadcast input line"),
        "Compare outputs after input line commands",
    )
    .advanced(),
    row(
        Hosts,
        Some("Broadcast input line"),
        "Keep the broadcast history after a restart",
    )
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
    row(Remote, Some("Sharing"), "Hint for these hosts"),
    row(Remote, Some("Sharing"), "Hint for panes with a VPN"),
    row(Remote, Some("Sharing"), "Guests may watch for"),
    row(Remote, Some("Sharing"), "Guests stop watching after").keywords(&["idle", "leerlauf"]),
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
    row(Extras, Some("Copy and paste"), "Copy as Markdown"),
    row(Extras, Some("Copy and paste"), "Copy without prompts"),
    row(Extras, Some("Copy and paste"), "Clean up pasted text"),
    row(Extras, Some("Copy and paste"), "PuTTY mode").keywords(&["putty", "right click"]),
    part(Extras, "Hosts and groups"),
    row(Extras, Some("Hosts and groups"), "Ctrl+click on host names"),
    row(
        Extras,
        Some("Hosts and groups"),
        "Name tabs after the ssh host",
    ),
    part(Extras, "Display and control"),
    row(Extras, Some("Display and control"), "Dim inactive panes"),
    row(Extras, Some("Display and control"), "Strength").at(Anchor::Row("Dim inactive panes")),
    row(
        Extras,
        Some("Display and control"),
        "Start time at command blocks",
    )
    .keywords(&["timestamp", "zeitstempel"]),
    row(Extras, Some("Display and control"), "Time zone")
        .at(Anchor::Row("Start time at command blocks")),
    row(Extras, Some("Display and control"), "Progress in the tab"),
    row(Extras, Some("Display and control"), "Visual bell").keywords(&["bell", "glocke"]),
    row(
        Extras,
        Some("Display and control"),
        "Focus follows the mouse",
    ),
    row(
        Extras,
        Some("Display and control"),
        "Zoom panes with Ctrl+mouse wheel",
    ),
    row(
        Extras,
        Some("Display and control"),
        "Ask before closing running programs",
    ),
    part(Extras, "Context menu").keywords(&["right click", "rechtsklick", "hide"]),
    row(Extras, Some("Hosts and groups"), BOUNDARIES)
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
    part(Plugins, "Install from file").advanced(),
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
    part(Ai, "Classification levels").keywords(&["einstufung", "vertraulich", "geheim"]),
    row(
        Ai,
        Some("Classification levels"),
        "Use classification levels",
    ),
    part(Ai, "Redaction"),
    row(Ai, Some("Redaction"), "Redact before sending"),
    part(Ai, "Semantic search").keywords(&["embedding", "index", "suche", "semantisch"]),
    row(Ai, Some("Semantic search"), "Use the semantic search"),
    row(Ai, Some("Semantic search"), "Embedding model"),
    row(Ai, Some("Semantic search"), "Search index"),
    // Export & Import
    whole(Transfer).keywords(&["backup", "sicherung"]),
    part(Transfer, "Export"),
    part(Transfer, "Import"),
    // Policy
    whole(Policy).keywords(&["administrator", "admin", "richtlinie"]),
];

/// The texts a query is matched against besides the shown label: the English label, the
/// label in the other language, where it is, the page and the extra words.
fn secondary(entry: &Entry) -> Vec<&'static str> {
    let mut texts = vec![entry.label, tr_in(other_language(), entry.label)];
    texts.extend(entry.section.map(tr));
    texts.extend(entry.within.map(tr));
    texts.push(entry.page.label());
    texts.extend(entry.keywords.iter().copied());
    texts
}

/// The entries that match `query`, best first (ties in the order of the list): indices into
/// [`ENTRIES`], at most [`MAX_HITS`]. Empty for a query shorter than [`MIN_QUERY_CHARS`].
pub fn search(query: &str) -> Vec<usize> {
    let query = query.trim();
    if query.chars().count() < MIN_QUERY_CHARS {
        return Vec::new();
    }
    let mut hits: Vec<(i32, usize)> = ENTRIES
        .iter()
        .enumerate()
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
    fn short_queries_find_nothing_and_long_ones_stay_bounded() {
        assert!(search("").is_empty());
        assert!(search(" s ").is_empty());
        assert!(search("ß").is_empty());
        for query in [
            "ab".repeat(5_000),
            "ä€😀".repeat(3_400),
            "\u{0}\u{7f}\u{202e} x".into(),
            "e e e e e e e e e e e e".into(),
        ] {
            assert!(search(&query).len() <= MAX_HITS);
        }
    }

    #[test]
    fn options_are_found_by_label_keyword_and_the_other_language() {
        // Both languages are searched whichever is shown (other tests switch it meanwhile).
        assert!(labels(&search("scrollback")).contains(&"Scrollback lines"));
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
                labels(&search(query)).contains(&"Jump hosts (optional)"),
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
        assert!(
            labels(&search(word)).contains(&"Scrollback lines"),
            "{word}"
        );
        let log = search("log level");
        let level = log
            .iter()
            .find(|&&index| ENTRIES[index].label == "Log level")
            .expect("Log level");
        assert!(ENTRIES[*level].advanced);
        assert!(labels(&search("log")).contains(&"Log level"));
    }

    #[test]
    fn the_redaction_the_live_host_commands_and_the_allow_list_are_found() {
        for query in ["redact", "schwärzen"] {
            assert!(
                labels(&search(query)).contains(&"Redact by default"),
                "{query}"
            );
        }
        assert!(labels(&search("muster")).contains(&"Own patterns"));
        for query in ["confirmation", "bestätigen"] {
            assert!(
                labels(&search(query)).contains(&"Commands that need confirmation on live hosts"),
                "{query}"
            );
        }
        assert!(labels(&search("allow list")).contains(&"Allow list"));
        assert!(labels(&search("freigabe")).contains(&"Allow list"));
    }

    #[test]
    fn software_rendering_is_found_by_the_graphics_words() {
        for query in ["gpu", "graphics", "driver", "treiber", "software"] {
            assert!(
                labels(&search(query)).contains(&"Software rendering"),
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
        assert!(advanced_count(Category::General) >= 2);
        assert_eq!(advanced_count(Category::Keys), 0);
    }
}
