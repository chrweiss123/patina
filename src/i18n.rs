// SPDX-License-Identifier: GPL-3.0-or-later
//! Minimal translation layer. The English text is the key; the only other
//! language is German. Texts with variables use `{name}` placeholders that the
//! caller fills in with `str::replace` after `tr()`.
//!
//! German entries live in `i18n/de_<area>.rs` (one file per feature area, so
//! parallel work does not collide). Missing entries fall back to English.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

mod de_agent;
mod de_agent_rights;
mod de_agent_session;
mod de_agent_stop;
mod de_agent_ui;
mod de_ai;
mod de_ai_markdown;
mod de_allsearch;
mod de_alpha2_fixes;
mod de_blocks;
mod de_broadcast;
mod de_broadcast_menu;
mod de_clicklinks;
mod de_clipboard;
mod de_cockpit;
mod de_coding_agents;
mod de_comfort;
mod de_compat;
mod de_config;
mod de_confluence;
mod de_conn;
mod de_connection;
mod de_core;
mod de_crash;
mod de_ctxmenu;
mod de_customize;
mod de_decoder;
mod de_display;
mod de_dnd;
mod de_docs;
mod de_dropdown;
mod de_editor;
mod de_extras;
mod de_files;
mod de_first_start;
mod de_fixes;
mod de_follow;
mod de_formats;
mod de_git;
mod de_groups;
mod de_guard;
mod de_help;
mod de_hostdialog;
mod de_hostinfo;
mod de_hostlists;
mod de_hostnotes;
mod de_hosts;
mod de_images;
mod de_ioc;
mod de_ioc_marks;
mod de_jobs;
mod de_keymap;
mod de_keysui;
mod de_layouts;
mod de_levels;
mod de_library;
mod de_link_devices;
mod de_link_paths;
mod de_link_share;
mod de_links;
mod de_loghl;
mod de_look;
mod de_menu_settings;
mod de_meter;
mod de_misc;
mod de_modules;
mod de_notice;
mod de_outdiff;
mod de_palette;
mod de_panels;
mod de_panes;
mod de_picker;
mod de_plugin7;
mod de_plugin71;
mod de_plugin_display;
mod de_plugin_extend;
mod de_plugin_net;
mod de_plugin_repos;
mod de_plugin_ui;
mod de_plugin_ui_tree;
mod de_plugins;
mod de_policy;
mod de_polish;
mod de_present;
mod de_preview;
mod de_profiles;
mod de_recording;
mod de_relay_share;
mod de_relay_team;
mod de_relay_trust;
mod de_remote_shells;
mod de_rights;
mod de_rule_editor;
mod de_rules;
mod de_runbooks;
mod de_schemes;
mod de_search;
mod de_security_key;
mod de_sessions;
mod de_settings;
mod de_settings_ui;
mod de_sharing;
mod de_snippets;
mod de_table;
mod de_tabs;
mod de_terminal;
mod de_time;
mod de_timeline;
mod de_tips;
mod de_tmux;
mod de_toolcheck;
mod de_transfer;
mod de_triage;
mod de_trust;
mod de_tunnels;
mod de_ui;
mod de_updates;
mod de_vpn;
mod de_watch;
mod de_whatsnew;
mod de_windows;
mod de_workspaces;

const TABLES: &[&[(&str, &str)]] = &[
    de_agent::ENTRIES,
    de_agent_stop::ENTRIES,
    de_ai::ENTRIES,
    de_ai_markdown::ENTRIES,
    de_agent_rights::ENTRIES,
    de_agent_ui::ENTRIES,
    de_agent_session::ENTRIES,
    de_rights::ENTRIES,
    de_docs::ENTRIES,
    de_confluence::ENTRIES,
    de_levels::ENTRIES,
    de_look::ENTRIES,
    de_search::ENTRIES,
    de_allsearch::ENTRIES,
    de_alpha2_fixes::ENTRIES,
    de_loghl::ENTRIES,
    de_core::ENTRIES,
    de_first_start::ENTRIES,
    de_fixes::ENTRIES,
    de_config::ENTRIES,
    de_formats::ENTRIES,
    de_keymap::ENTRIES,
    de_palette::ENTRIES,
    de_panes::ENTRIES,
    de_settings::ENTRIES,
    de_settings_ui::ENTRIES,
    de_keysui::ENTRIES,
    de_terminal::ENTRIES,
    de_broadcast::ENTRIES,
    de_broadcast_menu::ENTRIES,
    de_hosts::ENTRIES,
    de_hostdialog::ENTRIES,
    de_hostlists::ENTRIES,
    de_picker::ENTRIES,
    de_guard::ENTRIES,
    de_connection::ENTRIES,
    de_blocks::ENTRIES,
    de_crash::ENTRIES,
    de_whatsnew::ENTRIES,
    de_ui::ENTRIES,
    de_runbooks::ENTRIES,
    de_cockpit::ENTRIES,
    de_files::ENTRIES,
    de_recording::ENTRIES,
    crate::modules::case::de_evidence::ENTRIES,
    crate::modules::case::de_case::ENTRIES,
    de_profiles::ENTRIES,
    de_links::ENTRIES,
    de_clicklinks::ENTRIES,
    de_snippets::ENTRIES,
    de_layouts::ENTRIES,
    de_schemes::ENTRIES,
    de_tabs::ENTRIES,
    de_comfort::ENTRIES,
    de_tips::ENTRIES,
    de_updates::ENTRIES,
    de_help::ENTRIES,
    de_windows::ENTRIES,
    de_images::ENTRIES,
    de_dropdown::ENTRIES,
    de_meter::ENTRIES,
    de_notice::ENTRIES,
    de_extras::ENTRIES,
    de_plugins::ENTRIES,
    de_groups::ENTRIES,
    de_transfer::ENTRIES,
    de_plugin7::ENTRIES,
    de_plugin71::ENTRIES,
    de_plugin_net::ENTRIES,
    de_plugin_repos::ENTRIES,
    de_display::ENTRIES,
    de_polish::ENTRIES,
    de_policy::ENTRIES,
    de_rules::ENTRIES,
    de_menu_settings::ENTRIES,
    de_ctxmenu::ENTRIES,
    de_rule_editor::ENTRIES,
    de_plugin_ui::ENTRIES,
    de_plugin_ui_tree::ENTRIES,
    de_tunnels::ENTRIES,
    de_editor::ENTRIES,
    de_compat::ENTRIES,
    de_sessions::ENTRIES,
    de_sharing::ENTRIES,
    de_time::ENTRIES,
    de_tmux::ENTRIES,
    de_toolcheck::ENTRIES,
    de_clipboard::ENTRIES,
    de_table::ENTRIES,
    de_outdiff::ENTRIES,
    de_decoder::ENTRIES,
    de_ioc::ENTRIES,
    de_ioc_marks::ENTRIES,
    de_watch::ENTRIES,
    de_jobs::ENTRIES,
    de_coding_agents::ENTRIES,
    de_present::ENTRIES,
    de_preview::ENTRIES,
    de_workspaces::ENTRIES,
    de_git::ENTRIES,
    de_follow::ENTRIES,
    de_dnd::ENTRIES,
    crate::modules::filler::de_password::ENTRIES,
    de_conn::ENTRIES,
    de_vpn::ENTRIES,
    de_link_devices::ENTRIES,
    de_security_key::ENTRIES,
    de_link_paths::ENTRIES,
    de_relay_share::ENTRIES,
    de_relay_trust::ENTRIES,
    de_relay_team::ENTRIES,
    de_link_share::ENTRIES,
    de_remote_shells::ENTRIES,
    de_library::ENTRIES,
    de_plugin_display::ENTRIES,
    de_plugin_extend::ENTRIES,
    de_hostinfo::ENTRIES,
    de_hostnotes::ENTRIES,
    de_trust::ENTRIES,
    de_panels::ENTRIES,
    de_misc::ENTRIES,
    de_modules::ENTRIES,
    de_customize::ENTRIES,
    crate::modules::secrets::de_secrets_ui::ENTRIES,
    crate::modules::secrets::vaultui::de_page::ENTRIES,
    crate::modules::secrets::vaultui::table::de::ENTRIES,
    crate::modules::secrets::vaultui::dialogs::de::ENTRIES,
    crate::modules::secrets::vaultui::lock::de::ENTRIES,
    crate::modules::secrets::vaultui::extras::de::ENTRIES,
    crate::modules::secrets::de_secrets_vault::ENTRIES,
    crate::modules::secrets::vault2::de::ENTRIES,
    crate::modules::secrets::de_secret_access::ENTRIES,
    crate::modules::secrets::de_secret_providers::ENTRIES,
    crate::modules::secrets::de_secret_sources::ENTRIES,
    crate::modules::checks::de_checks::ENTRIES,
    crate::modules::checks::de_check_profiles::ENTRIES,
    de_timeline::ENTRIES,
    de_triage::ENTRIES,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    De,
}

// The language. Tests get one per thread (English until a test sets another), so parallel
// tests cannot disturb each other.
#[cfg(not(test))]
static CURRENT: AtomicU8 = AtomicU8::new(0);
#[cfg(test)]
thread_local! {
    static CURRENT: AtomicU8 = const { AtomicU8::new(0) };
}

/// Runs `f` with the language cell.
fn with_current<R>(f: impl FnOnce(&AtomicU8) -> R) -> R {
    #[cfg(not(test))]
    return f(&CURRENT);
    #[cfg(test)]
    CURRENT.with(f)
}

/// Sets the language used by `tr()` (takes effect on the next redraw).
pub fn set_language(lang: Lang) {
    with_current(|current| current.store(lang as u8, Ordering::Relaxed));
}

pub fn language() -> Lang {
    if with_current(|current| current.load(Ordering::Relaxed)) == Lang::De as u8 {
        Lang::De
    } else {
        Lang::En
    }
}

/// Language from the locale variables: the first non-empty one of
/// `LC_ALL`, `LC_MESSAGES`, `LANG` decides; English is the fallback.
pub fn detect_system_language() -> Lang {
    let value = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty());
    match value {
        Some(value) => lang_from_locale(&value),
        None => Lang::En,
    }
}

/// `de`, `de_DE.UTF-8`, `de_AT@euro` → German; everything else → English.
pub fn lang_from_locale(locale: &str) -> Lang {
    let code = locale.split(['_', '.', '@']).next().unwrap_or("");
    if code.eq_ignore_ascii_case("de") {
        Lang::De
    } else {
        Lang::En
    }
}

/// Translates an English UI text; unknown texts and English mode return it unchanged.
pub fn tr(text: &'static str) -> &'static str {
    tr_in(language(), text)
}

/// The other language than the current one.
pub fn other_language() -> Lang {
    if language() == Lang::En {
        Lang::De
    } else {
        Lang::En
    }
}

/// Like `tr()`, for a given language (the palette also searches the other one).
pub fn tr_in(lang: Lang, text: &'static str) -> &'static str {
    if lang == Lang::En {
        return text;
    }
    german().get(text).copied().unwrap_or(text)
}

/// All German entries, indexed once on first use (`tr()` runs on every redraw).
fn german() -> &'static HashMap<&'static str, &'static str> {
    static INDEX: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    INDEX.get_or_init(|| {
        TABLES
            .iter()
            .flat_map(|table| table.iter().copied())
            .collect()
    })
}

/// Replaces `{name}` placeholders in a (translated) template, in one pass: a value that holds
/// `{other}` (a unit name or a message from a remote host) is not expanded again.
pub fn fill(template: &str, args: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let tail = &rest[open + 1..];
        let arg = args.iter().find(|(name, _)| {
            tail.strip_prefix(name)
                .is_some_and(|after| after.starts_with('}'))
        });
        match arg {
            Some((name, value)) => {
                out.push_str(value);
                rest = &tail[name.len() + 1..];
            }
            None => {
                out.push('{');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A count as text: `one` for exactly one, otherwise `many` with `{count}` filled in, both
/// translated ("1 host", "3 hosts").
pub fn count_text(count: usize, one: &'static str, many: &'static str) -> String {
    if count == 1 {
        tr(one).to_owned()
    } else {
        fill(tr(many), &[("count", &count.to_string())])
    }
}

/// A number as text in the user's language: German uses a decimal comma ("14,5").
pub fn decimal(text: String) -> String {
    if language() == Lang::De {
        text.replace('.', ",")
    } else {
        text
    }
}

/// German names of the modifier and key words in a chord label.
const GERMAN_KEYS: &[(&str, &str)] = &[
    ("Ctrl", "Strg"),
    ("Shift", "Umschalt"),
    ("PageUp", "Bild↑"),
    ("PageDown", "Bild↓"),
    ("Enter", "Eingabe"),
    ("Backspace", "Rücktaste"),
    ("Delete", "Entf"),
    ("Insert", "Einfg"),
    ("Home", "Pos1"),
    ("End", "Ende"),
    ("Escape", "Esc"),
    ("Space", "Leertaste"),
    ("Comma", "Komma"),
    ("Period", "Punkt"),
    ("Semicolon", "Semikolon"),
    ("Slash", "Schrägstrich"),
];

/// Translates the key names of an English chord label such as
/// "Ctrl+Shift+PageUp" ("Strg+Umschalt+Bild↑" in German). Unknown parts
/// (letters, "Alt", "Minus", …) stay unchanged.
pub fn tr_chord(label: &str) -> String {
    if language() == Lang::En {
        return label.to_owned();
    }
    label
        .split('+')
        .map(|part| {
            GERMAN_KEYS
                .iter()
                .find(|(english, _)| *english == part)
                .map_or(part, |(_, german)| german)
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn decimals_follow_the_language() {
        set_language(Lang::De);
        assert_eq!(decimal(format!("{:.1}", 2.0)), "2,0");
        assert_eq!(decimal("14.5".into()), "14,5");
        set_language(Lang::En);
        assert_eq!(decimal("14.5".into()), "14.5");
    }

    fn placeholders(text: &str) -> Vec<&str> {
        let mut found: Vec<&str> = text
            .match_indices('{')
            .filter_map(|(start, _)| {
                text[start..]
                    .find('}')
                    .map(|end| &text[start..start + end + 1])
            })
            .collect();
        found.sort_unstable();
        found
    }

    #[test]
    fn locale_detection() {
        assert_eq!(lang_from_locale("de_DE.UTF-8"), Lang::De);
        assert_eq!(lang_from_locale("de"), Lang::De);
        assert_eq!(lang_from_locale("de_AT@euro"), Lang::De);
        assert_eq!(lang_from_locale("en_US.UTF-8"), Lang::En);
        assert_eq!(lang_from_locale("C"), Lang::En);
        assert_eq!(lang_from_locale(""), Lang::En);
    }

    /// The language is a process-wide global: reset it after each change.
    struct ResetLanguage;
    impl Drop for ResetLanguage {
        fn drop(&mut self) {
            set_language(Lang::En);
        }
    }

    #[test]
    fn tr_follows_the_selected_language() {
        let _reset = ResetLanguage;
        set_language(Lang::En);
        assert_eq!(tr("Copy"), "Copy");
        set_language(Lang::De);
        assert_eq!(tr("Copy"), "Kopieren");
        assert_eq!(tr("Close pane"), "Pane schließen");
        // Unknown texts fall back to English.
        assert_eq!(tr("No such text"), "No such text");
        set_language(Lang::En);
        assert_eq!(tr("Copy"), "Copy");
    }

    #[test]
    fn texts_can_be_looked_up_in_either_language() {
        let _reset = ResetLanguage;
        assert_eq!(tr_in(Lang::De, "Copy"), "Kopieren");
        assert_eq!(tr_in(Lang::En, "Copy"), "Copy");
        assert_eq!(tr_in(Lang::De, "No such text"), "No such text");
        assert_eq!(other_language(), Lang::De);
        set_language(Lang::De);
        assert_eq!(other_language(), Lang::En);
        assert_eq!(tr_in(Lang::En, "Copy"), "Copy");
    }

    #[test]
    fn chord_labels_are_translated() {
        let _reset = ResetLanguage;
        assert_eq!(tr_chord("Ctrl+Shift+PageUp"), "Ctrl+Shift+PageUp");
        set_language(Lang::De);
        assert_eq!(tr_chord("Ctrl+Shift+C"), "Strg+Umschalt+C");
        assert_eq!(tr_chord("Ctrl+Shift+PageUp"), "Strg+Umschalt+Bild↑");
        assert_eq!(tr_chord("Ctrl+PageDown"), "Strg+Bild↓");
        assert_eq!(tr_chord("Ctrl+Comma"), "Strg+Komma");
        assert_eq!(tr_chord("Alt+Minus"), "Alt+Minus");
        assert_eq!(tr_chord("F11"), "F11");
    }

    #[test]
    fn fill_replaces_placeholders() {
        assert_eq!(
            fill("a {x} b {y} {x}", &[("x", "1"), ("y", "2")]),
            "a 1 b 2 1"
        );
    }

    #[test]
    fn a_filled_value_is_never_expanded_again() {
        // A unit name or an error text of a remote host may hold a placeholder of the template.
        assert_eq!(
            fill("{url}: {error}", &[("url", "x{error}y"), ("error", "bad")]),
            "x{error}y: bad"
        );
        assert_eq!(fill("{a}{b}", &[("a", "{b}"), ("b", "{a}")]), "{b}{a}");
        // Unknown and unclosed braces stay; multi-byte text is intact.
        assert_eq!(fill("{ {z} {x", &[("x", "ü")]), "{ {z} {x");
        assert_eq!(fill("ö{x}ä{", &[("x", "ü")]), "öüä{");
    }

    #[test]
    fn counts_pick_one_or_many() {
        let _reset = ResetLanguage;
        assert_eq!(count_text(1, "1 host", "{count} hosts"), "1 host");
        assert_eq!(count_text(0, "1 host", "{count} hosts"), "0 hosts");
        assert_eq!(count_text(3, "1 host", "{count} hosts"), "3 hosts");
        set_language(Lang::De);
        assert_eq!(count_text(3, "1 host", "{count} hosts"), "3 Hosts");
    }

    #[test]
    fn german_texts_put_a_space_before_an_ellipsis() {
        // "Hostliste öffnen …" like the rest of the catalogs; `{{…}}` is a placeholder.
        for (english, german) in TABLES.iter().flat_map(|table| table.iter()) {
            let german: &str = german;
            for (at, _) in german.match_indices('…') {
                let before = german[..at].chars().next_back();
                assert!(
                    matches!(before, None | Some(' ' | '{')),
                    "{english} → {german}"
                );
            }
        }
    }

    pub(crate) fn has_german(text: &str) -> bool {
        TABLES
            .iter()
            .flat_map(|table| table.iter())
            .any(|(english, _)| *english == text)
    }

    /// Joins a call that rustfmt broke after its `(` back onto one line, so a source scan for
    /// `tr("` and similar finds every literal.
    pub(crate) fn join_call_lines(source: &str) -> String {
        let mut joined = String::with_capacity(source.len());
        let mut rest = source;
        while let Some(at) = rest.find("(\n") {
            joined.push_str(&rest[..=at]);
            rest = rest[at + 1..].trim_start();
        }
        joined.push_str(rest);
        joined
    }

    /// Asserts that every text `source` passes to `tr()` as a literal has a German entry, and
    /// so has every English title passed as a literal to the palette's `bilingual_entry` (its
    /// third argument), which hands it to `tr_in` for both languages, and both forms passed as
    /// literals to `count_text`.
    pub(crate) fn assert_translated(source: &str) {
        let literals = tr_literals(source);
        let source = join_call_lines(source);
        let counts = [1, 2].map(|index| literal_arguments(&source, "count_text(", index));
        for key in literals
            .iter()
            .map(String::as_str)
            .chain(literal_arguments(&source, "bilingual_entry(", 2))
            .chain(counts.into_iter().flatten())
        {
            assert!(has_german(key), "missing German text: {key}");
        }
    }

    /// The decoded string literals passed straight to `tr(` (not `str(` or similar).
    fn tr_literals(source: &str) -> Vec<String> {
        string_literals(source)
            .into_iter()
            .filter(|(at, _)| {
                source[..*at]
                    .trim_end()
                    .strip_suffix("tr(")
                    .is_some_and(|before| {
                        !before.ends_with(|c: char| c.is_alphanumeric() || c == '_')
                    })
            })
            .map(|(_, text)| text)
            .collect()
    }

    /// The string literals of Rust `source` (plain and raw), decoded, each with its byte
    /// offset; comments, char literals and lifetimes are skipped.
    pub(crate) fn string_literals(source: &str) -> Vec<(usize, String)> {
        let bytes = source.as_bytes();
        let mut found = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            let rest = &bytes[at..];
            let after_ident =
                at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_');
            let hashes = rest.iter().skip(1).take_while(|&&b| b == b'#').count();
            if rest.starts_with(b"//") {
                at += rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len());
            } else if rest.starts_with(b"/*") {
                let mut depth = 0;
                while at < bytes.len() {
                    if bytes[at..].starts_with(b"/*") {
                        depth += 1;
                        at += 2;
                    } else if bytes[at..].starts_with(b"*/") {
                        depth -= 1;
                        at += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        at += 1;
                    }
                }
            } else if rest[0] == b'r' && !after_ident && rest.get(1 + hashes) == Some(&b'"') {
                let body = at + 2 + hashes;
                let end = format!("\"{}", "#".repeat(hashes));
                let len = source[body..].find(&end).expect("raw string end");
                found.push((at, source[body..body + len].to_owned()));
                at = body + len + end.len();
            } else if rest[0] == b'"' {
                let mut text = String::new();
                let mut i = at + 1;
                loop {
                    let c = source[i..].chars().next().expect("closing quote");
                    i += c.len_utf8();
                    match c {
                        '"' => break,
                        '\\' => {
                            let escape = source[i..].chars().next().expect("escape");
                            i += escape.len_utf8();
                            match escape {
                                'n' => text.push('\n'),
                                't' => text.push('\t'),
                                'r' => text.push('\r'),
                                '0' => text.push('\0'),
                                // A line continuation: the next line's indent is no text.
                                '\n' => i = source.len() - source[i..].trim_start().len(),
                                'u' => {
                                    let end = i + source[i..].find('}').expect("escape end");
                                    let code = u32::from_str_radix(&source[i + 1..end], 16);
                                    text.extend(code.ok().and_then(char::from_u32));
                                    i = end + 1;
                                }
                                'x' => {
                                    let code = u8::from_str_radix(&source[i..i + 2], 16);
                                    text.extend(code.ok().map(char::from));
                                    i += 2;
                                }
                                other => text.push(other),
                            }
                        }
                        c => text.push(c),
                    }
                }
                found.push((at, text));
                at = i;
            } else if rest[0] == b'\'' {
                // A char literal ('x', '\'', '\u{1F600}', 'ä') or a lifetime ('a).
                let c = source[at + 1..].chars().next().unwrap_or(' ');
                at += if c == '\\' {
                    3 + source[at + 3..].find('\'').expect("char literal end") + 1
                } else if source[at + 1 + c.len_utf8()..].starts_with('\'') {
                    c.len_utf8() + 2
                } else {
                    1
                };
            } else {
                at += source[at..].chars().next().map_or(1, char::len_utf8);
            }
        }
        found
    }

    /// Every Rust file under `src/` except the catalogs and this file (whose tests use texts
    /// that have no entry on purpose), read at test time so a new file needs no list entry.
    pub(crate) fn tree() -> Vec<(std::path::PathBuf, String)> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut dirs = vec![root.clone()];
        let mut files = Vec::new();
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).expect("source folder") {
                let path = entry.expect("source entry").path();
                if path.is_dir() {
                    if path != root.join("i18n") {
                        dirs.push(path);
                    }
                } else if path.extension().is_some_and(|ext| ext == "rs")
                    && path != root.join("i18n.rs")
                {
                    let source = std::fs::read_to_string(&path).expect("source file");
                    files.push((path, source));
                }
            }
        }
        assert!(files.len() > 100, "the source tree was not found");
        files
    }

    #[test]
    fn the_literal_scan_decodes_and_skips_what_is_no_text() {
        let source =
            "// \"comment\"\n/* \"block /* nested */ \" */ let a = '\"'; let b: &'a str = \
                      tr(\"x \\\"q\\\" \\\n      y\"); f(r#\"raw \"x\"\"#, '\\'', \"ä\\u{e4}\");";
        let texts: Vec<String> = string_literals(source)
            .into_iter()
            .map(|(_, t)| t)
            .collect();
        assert_eq!(texts, ["x \"q\" y", "raw \"x\"", "ää"]);
        assert_eq!(tr_literals(source), ["x \"q\" y"]);
        assert!(tr_literals("as_str(\"x\")").is_empty());
    }

    /// The German texts address the reader with "du", never with "Sie" (an imperative or "Ihnen").
    #[test]
    fn german_texts_say_du_not_sie() {
        let formal = [
            "Geben Sie",
            "Drücken Sie",
            "Wählen Sie",
            "Klicken Sie",
            "Öffnen Sie",
            "Starten Sie",
            "Prüfen Sie",
            "Stellen Sie",
            "Legen Sie",
            "Fügen Sie",
            "Verwenden Sie",
            "Beachten Sie",
            "Lesen Sie",
            "Tragen Sie",
            "Ihnen",
            "Ihrer IOC",
            "Ihre Antwort",
            "Ihr Kürzel",
            "Ihrer Freigabe",
            "Ihrer Administration",
            "bis Sie ",
            "wählen Sie ",
            "wo Sie ",
            "die Sie ",
            "den Sie ",
            "Darf Sie ",
            ": Sie entscheiden",
        ];
        let mut texts: Vec<(String, String)> = Vec::new();
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/i18n");
        for entry in std::fs::read_dir(folder)
            .expect("the i18n folder")
            .flatten()
        {
            let text = std::fs::read_to_string(entry.path()).expect("a table");
            texts.push((entry.path().display().to_string(), text));
        }
        for builtin in crate::modules::BUILTINS {
            texts.push((format!("{} (de.ftl)", builtin.id), builtin.de.to_owned()));
        }
        for (name, text) in texts {
            for phrase in formal {
                assert!(!text.contains(phrase), "{name}: \"{phrase}\" (say du)");
            }
        }
    }

    #[test]
    fn every_german_entry_is_used() {
        let mut used = std::collections::HashSet::new();
        for (path, source) in tree() {
            if path.ends_with("tests.rs")
                || path.components().any(|part| part.as_os_str() == "tests")
            {
                continue;
            }
            let production = source
                .find("\n#[cfg(test)]\nmod tests {")
                .map_or(&source[..], |end| &source[..end]);
            used.extend(
                string_literals(production)
                    .into_iter()
                    .map(|(_, text)| text),
            );
        }
        let unused: Vec<&str> = TABLES
            .iter()
            .flat_map(|table| table.iter())
            .map(|(english, _)| *english)
            .filter(|english| !used.contains(*english))
            .collect();
        assert!(
            unused.is_empty(),
            "German entries that no code uses: {unused:#?}"
        );
    }

    /// The string literals passed as argument `index` (counted from 0) of the calls of `call`
    /// (the function name with its `(`) in `source`; arguments that are no literal are skipped.
    /// Commas inside nested brackets and string literals do not count.
    fn literal_arguments<'a>(source: &'a str, call: &str, index: usize) -> Vec<&'a str> {
        let mut found = Vec::new();
        for (at, _) in source.match_indices(call) {
            let args = &source[at + call.len()..];
            let (mut depth, mut commas, mut quoted) = (0usize, 0, false);
            for (i, byte) in args.bytes().enumerate() {
                match byte {
                    b'"' if quoted => quoted = false,
                    _ if quoted => {}
                    b'"' if depth == 0 && commas == index => {
                        let rest = &args[i + 1..];
                        found.push(&rest[..rest.find('"').expect("closing quote")]);
                        break;
                    }
                    b'"' => quoted = true,
                    b'(' | b'[' | b'{' => depth += 1,
                    b')' | b']' | b'}' if depth == 0 => break,
                    b')' | b']' | b'}' => depth -= 1,
                    b',' if depth == 0 => {
                        commas += 1;
                        if commas > index {
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
        found
    }

    #[test]
    fn the_source_scan_reads_calls_broken_after_the_parenthesis() {
        assert_translated("let a = tr(\"Close tab\");\nlet b = tr(\n    \"Close tab\",\n);");
    }

    #[test]
    fn the_source_scan_reads_the_english_titles_of_palette_entries() {
        let source = "out.push(bilingual_entry(\n    format!(\"layout:{}\", a.b),\n    \
                      Kind::Layout,\n    \"Open layout: {name}\",\n    Some((\"name\", &x)),\n));\n\
                      out.push(bilingual_entry(id, Kind::Info, english, None));\n\
                      fn bilingual_entry(\n    id: String,\n    kind: Kind,\n    english: &str,\n)";
        assert_eq!(
            literal_arguments(&join_call_lines(source), "bilingual_entry(", 2),
            ["Open layout: {name}"]
        );
        assert_translated(source);
        // The titles of the palette are among those checked.
        let palette = join_call_lines(include_str!("palette_entries.rs"));
        let titles = literal_arguments(&palette, "bilingual_entry(", 2);
        for title in ["Open layout: {name}", "Open host list: {name}"] {
            assert!(titles.contains(&title), "{title}: {titles:?}");
        }
    }

    #[test]
    #[should_panic(expected = "missing German text: No such title")]
    fn the_source_scan_reports_a_missing_palette_title() {
        assert_translated(
            "bilingual_entry(\n    \"x\".to_owned(),\n    Kind::Info,\n    \"No such title\",\n)",
        );
    }

    #[test]
    #[should_panic(expected = "missing German text: No such text")]
    fn the_source_scan_reports_a_missing_text() {
        assert_translated("let a = tr(\"Close tab\");\nlet b = tr(\n    \"No such text\",\n);");
    }

    #[test]
    fn core_ui_texts_have_german_translations() {
        // Texts passed to `tr()` as literals anywhere in the tree.
        for (_, source) in tree() {
            assert_translated(&source);
        }
        // The buttons of the restore offer reach `tr()` through `bar_button`.
        let recovery = join_call_lines(include_str!("recovery_app.rs"));
        let buttons = literal_arguments(&recovery, "bar_button(", 0);
        assert!(buttons.contains(&"Restore") && buttons.contains(&"Dismiss"));
        for key in buttons {
            assert!(has_german(key), "missing German text: {key}");
        }
        // Texts that reach `tr()` through variables.
        for entry in crate::menu::items(true, &crate::keymap::Keymap::default()) {
            if let crate::menu::Item::Entry(entry) = entry {
                assert!(
                    has_german(entry.label),
                    "missing German text: {}",
                    entry.label
                );
            }
        }
        // The tab menu's rows, colours and buttons.
        for key in [
            "Rename tab",
            "Pin tab",
            "Unpin tab",
            "Protect tab",
            "Unprotect tab",
            "Duplicate tab",
            "Close other tabs",
            "Close tabs to the right",
            "Close tab",
            "Keep tab",
            "Close window",
            "Close tabs",
            "Cancel",
        ] {
            assert!(has_german(key), "missing German text: {key}");
        }
        for color in crate::session_state::TabColor::ALL {
            assert!(
                has_german(color.english_label()),
                "missing German text: {color:?}"
            );
        }
        for key in [
            "Save tab as layout…",
            "Save window as layout…",
            "Layouts",
            "Saved layout",
        ] {
            assert!(has_german(key), "missing German text: {key}");
        }
        for key in ["Update now", "Later", "Close"] {
            assert!(has_german(key), "missing German text: {key}");
        }
        for key in [
            "Exclude from broadcast",
            "Include in broadcast",
            "Run",
            "Paste",
            "Create rule from this block",
        ] {
            assert!(has_german(key), "missing German text: {key}");
        }
    }

    #[test]
    fn every_command_title_has_a_german_translation() {
        for row in crate::commands_table::ROWS {
            assert!(
                has_german(row.english),
                "missing German text for {}: {}",
                row.id,
                row.english
            );
        }
    }

    #[test]
    fn catalogs_are_consistent() {
        let mut seen = std::collections::HashSet::new();
        for (english, german) in TABLES.iter().flat_map(|table| table.iter()) {
            assert!(seen.insert(*english), "duplicate key: {english}");
            assert_eq!(
                placeholders(english),
                placeholders(german),
                "placeholders differ: {english}"
            );
            assert!(!german.is_empty(), "empty translation: {english}");
        }
    }
}
