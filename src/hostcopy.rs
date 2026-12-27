// SPDX-License-Identifier: GPL-3.0-or-later
//! "Copy host names": which names reach the clipboard and how. The names come from panes
//! (the host Patina opened, the ssh/tsh running in a pane, the host its prompt shows), so
//! every one is checked with `hosts::validate_host` first: nothing from terminal output with
//! control or direction characters gets into the clipboard. The app side (which panes, the
//! toast, the clipboard write) is in `hostcopy_app.rs`, also the click on a pane's
//! `user@host` label, which copies that host. The clipboard is only written on an explicit
//! menu, palette or click action, never through OSC 52.

use crate::hosts;
use crate::i18n::{fill, tr};

/// The names to copy: only valid host names, each once (compared by `hosts::host_key`, so
/// case and IPv6 brackets do not count), in the given order with the first spelling kept.
pub fn unique_hosts<I, S>(names: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut seen = std::collections::HashSet::new();
    let mut kept = Vec::new();
    for name in names {
        let name = name.as_ref();
        if hosts::validate_host(name) && seen.insert(hosts::host_key(name)) {
            kept.push(name.to_owned());
        }
    }
    kept
}

/// The clipboard text: one name per line, no line break after the last one (a single name
/// pasted into a shell runs nothing by itself; the line breaks between several act as Enter
/// where the shell takes no bracketed paste, see `docs/broadcast.md`).
pub fn clipboard_text(names: &[String]) -> String {
    names.join("\n")
}

/// The short hint after copying `count` names.
pub fn copied_hint(count: usize) -> String {
    match count {
        0 => tr("No host names to copy").to_owned(),
        1 => tr("Host name copied").to_owned(),
        n => fill(tr("Host names copied: {n}"), &[("n", &n.to_string())]),
    }
}

/// The short hint after a click on a pane's `user@host` copied `host`.
pub fn copied_one_hint(host: &str) -> String {
    fill(tr("Copied: {host}"), &[("host", host)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_kept_once_in_order_with_the_first_spelling() {
        assert_eq!(
            unique_hosts(["Web01", "db01", "web01", "WEB01.example", "db01"]),
            ["Web01", "db01", "WEB01.example"]
        );
        assert_eq!(
            unique_hosts(["[::1]", "::1", "fe80::1%eth0"]),
            ["[::1]", "fe80::1%eth0"]
        );
        assert!(unique_hosts(Vec::<String>::new()).is_empty());
    }

    #[test]
    fn only_valid_host_names_are_kept() {
        let names = [
            "user@web01",
            "-oProxyCommand=x",
            "web\u{1b}[31m",
            "web\u{202e}01",
            "web 01",
            "",
            "a\nb",
            "web01",
        ];
        assert_eq!(unique_hosts(names), ["web01"]);
    }

    #[test]
    fn the_text_has_one_name_per_line_and_no_line_break_at_the_end() {
        let names = unique_hosts(["a", "b", "c"]);
        assert_eq!(clipboard_text(&names), "a\nb\nc");
        assert_eq!(clipboard_text(&names[..1]), "a");
        assert_eq!(clipboard_text(&[]), "");
    }

    #[test]
    fn the_hint_counts_the_names() {
        assert_eq!(copied_hint(0), "No host names to copy");
        assert_eq!(copied_hint(1), "Host name copied");
        assert_eq!(copied_hint(3), "Host names copied: 3");
        assert_eq!(copied_one_hint("web-01"), "Copied: web-01");
        crate::i18n::set_language(crate::i18n::Lang::De);
        assert_eq!(copied_hint(1), "Hostname kopiert");
        assert_eq!(copied_hint(3), "3 Hostnamen kopiert");
        assert_eq!(copied_one_hint("web-01"), "Kopiert: web-01");
        crate::i18n::set_language(crate::i18n::Lang::En);
    }
}
