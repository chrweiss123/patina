// SPDX-License-Identifier: GPL-3.0-or-later
//! The search terms of the settings dialog for what the schema does not hold: the parts of the
//! custom pages (their labels as the pages show them, where they are, whether they sit in the
//! page's "Advanced" block, and a few extra words), and the page names. The options that are
//! plain values are found through the schema (`Store::search`).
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
    Ai, AiLevels, AiRights, Appearance, Extras, General, HostChecks, Hosts, Keys, Layouts, Library,
    Meter, Modules, Plugins, Policy, Privacy, Profiles, Remote, Rights, Rules, Secrets,
    SecretsEntries, SecretsLock, SecretsScripts, Snippets, System, Terminal, Theme, Transfer,
    Tunnels, Vpn,
};

const IMAGES: &str = "Show images in the terminal (kitty graphics, Sixel)";
const NOTIFY: &str = "Notify when long commands finish";
const BOUNDARIES: &str = "Word boundaries for double click";

/// Every option of the settings, page by page in the order of the pages.
pub const ENTRIES: &[Entry] = &[
    // General
    whole(General),
    row(General, None, "Check for updates now")
        .at(Anchor::Row("Check for updates automatically"))
        .keywords(&["update", "version"]),
    row(General, None, "Show update log")
        .at(Anchor::Section("Updates"))
        .keywords(&["update", "log", "protokoll"]),
    row(General, None, "Report a problem")
        .at(Anchor::Page)
        .keywords(&["bug", "issue", "diagnostic", "github", "fehler", "diagnose"]),
    part(General, "Dropdown window").keywords(&["quake", "toggle"]),
    // Appearance
    whole(Appearance),
    whole(Theme).keywords(&[
        "theme editor",
        "color scheme",
        "farbschema",
        "farben",
        "kontrast",
        "contrast",
    ]),
    part(Appearance, "Color scheme").keywords(&["theme", "dark", "light", "thema", "farben"]),
    part(Appearance, "Accent color").keywords(&["colour", "accent", "akzent", "farbe"]),
    part(Appearance, "Font").keywords(&["font size", "family", "schrift"]),
    part(Appearance, "Transparency").keywords(&["opacity", "deckkraft"]),
    // Terminal
    whole(Terminal),
    part(Terminal, "Cursor"),
    part(Terminal, "Scrollback and selection"),
    part(Terminal, "Images"),
    row(Terminal, Some("Images"), "Also in ssh panes").at(Anchor::Row(IMAGES)),
    part(Terminal, "Log highlighting"),
    part(Terminal, "Notifications"),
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
        "Delete the history of a host",
    )
    .keywords(&["history", "verlauf", "clear"]),
    part(Terminal, "Evidence log").keywords(&["recording", "aufzeichnung", "protokoll"]),
    row(Terminal, Some("Evidence log"), "Saved evidence logs").keywords(&[
        "search",
        "export",
        "suchen",
        "exportieren",
    ]),
    part(Terminal, "Redaction").keywords(&["redact", "schwärzen", "regex", "muster", "patterns"]),
    part(Terminal, "Shell").advanced(),
    part(Terminal, "Keyboard").advanced(),
    // Performance meter
    whole(Meter),
    row(Meter, None, "More time zones").keywords(&["zeitzone", "time zone", "tz", "uhr", "clock"]),
    part(Meter, "Shown values"),
    row(Meter, Some("Shown values"), "Network of one interface"),
    part(Meter, "Thresholds").advanced(),
    part(Meter, "Sources").advanced(),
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
    part(Layouts, "Saved layouts"),
    part(Layouts, "Workspaces").keywords(&["workspace", "environment", "variables", "env"]),
    row(Layouts, None, "Name").within("In each workspace"),
    row(Layouts, None, "Layout").within("In each workspace"),
    // Hosts & Broadcast
    whole(Hosts),
    part(Hosts, "Groups"),
    part(Hosts, "Shared ssh connections").keywords(&[
        "multiplexing",
        "controlmaster",
        "controlpersist",
        "mux",
    ]),
    part(Hosts, "Hosts").keywords(&[
        "inventory",
        "inventar",
        "tags",
        "groups",
        "gruppen",
        "ssh config",
    ]),
    whole(HostChecks).keywords(&["health", "monitoring", "updates", "load", "disk", "checks"]),
    part(Hosts, "Live hosts").keywords(&["production", "prod"]),
    row(Hosts, Some("Live hosts"), "Try a host name"),
    part(Hosts, "History"),
    row(Hosts, Some("History"), "Hosts opened before"),
    part(Hosts, "Host lists"),
    part(Hosts, "Host notes"),
    part(Hosts, "Saved broadcast selections"),
    part(Hosts, "Sources").advanced(),
    part(Hosts, "Broadcast").advanced(),
    part(Hosts, "Broadcast input line").advanced(),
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
    part(Extras, "Hosts and groups"),
    part(Extras, "Display and control"),
    row(Extras, Some("Display and control"), "Strength").at(Anchor::Row("Dim inactive panes")),
    row(Extras, Some("Display and control"), "Time zone")
        .at(Anchor::Row("Start time at command blocks")),
    part(Extras, "Context menu").keywords(&["right click", "rechtsklick", "hide"]),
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
    // Modules
    whole(Modules).keywords(&[
        "module",
        "modul",
        "features",
        "funktionen",
        "switch off",
        "ausschalten",
    ]),
    // Plugins
    whole(Plugins),
    row(Plugins, None, "Documentation").keywords(&["docs", "help", "hilfe"]),
    part(Plugins, "Install from file"),
    part(Plugins, "Repositories"),
    part(Plugins, "Installed plugins"),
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
    // AI classification
    whole(AiLevels).needs(Feature::AiProvider),
    part(AiLevels, "Classification levels")
        .keywords(&["einstufung", "vertraulich", "geheim"])
        .needs(Feature::AiProvider),
    row(
        AiLevels,
        Some("Classification levels"),
        "Use classification levels",
    )
    .needs(Feature::AiProvider),
    part(AiLevels, "Redaction").needs(Feature::AiProvider),
    row(AiLevels, Some("Redaction"), "Redact before sending").needs(Feature::AiProvider),
    whole(AiRights).keywords(&["agent", "autonomous", "autonom", "rights", "rechte"]),
    part(AiRights, "What the AI agent may do").keywords(&[
        "rights",
        "rechte",
        "autonomous",
        "autonom",
        "panic",
        "agent",
    ]),
    row(AiRights, Some("What the AI agent may do"), "Reading"),
    row(
        AiRights,
        Some("What the AI agent may do"),
        "Writing and changing",
    ),
    row(AiRights, Some("What the AI agent may do"), "Credentials"),
    part(AiRights, "Where commands run"),
    part(AiRights, "When a session ends"),
    part(AiRights, "Reach and hints"),
    part(AiRights, "Plugin data"),
    // Password manager
    whole(SecretsEntries).keywords(&[
        "password",
        "passwort",
        "token",
        "keepass",
        "bitwarden",
        "copy",
        "kopieren",
        "otp",
        "sources",
        "quellen",
    ]),
    whole(Secrets).keywords(&[
        "vault",
        "tresor",
        "yubikey",
        "fido2",
        "geheimnis",
        "backup",
        "sicherung",
        "recovery code",
        "wiederherstellungscode",
    ]),
    whole(SecretsScripts).keywords(&["scripts", "skripte", "access", "zugriff", "cli"]),
    whole(SecretsLock).keywords(&[
        "lock",
        "sperre",
        "sperren",
        "idle",
        "leerlauf",
        "timeout",
        "tpm",
        "keyring",
        "schluesselbund",
        "pending",
    ]),
    part(SecretsLock, "Locking and notices"),
    row(
        SecretsLock,
        Some("Locking and notices"),
        "Lock when the machine goes to sleep",
    ),
    row(
        SecretsLock,
        Some("Locking and notices"),
        "Lock when Patina quits",
    ),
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
    part(System, "Tool check").keywords(&["programs", "missing", "programme", "fehlt", "mosh"]),
    part(System, "About Patina").keywords(&["about", "über", "version", "licence", "license"]),
    row(System, Some("About Patina"), "Version"),
    row(System, Some("About Patina"), "Licence").keywords(&["lizenz", "gpl", "thirdparty"]),
    row(System, Some("About Patina"), "Fonts"),
    row(System, Some("About Patina"), "Icons").keywords(&["hugeicons"]),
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
    }

    #[test]
    fn the_allow_list_is_found() {
        assert!(labels(&find("allow list")).contains(&"Allow list"));
        assert!(labels(&find("freigabe")).contains(&"Allow list"));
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
