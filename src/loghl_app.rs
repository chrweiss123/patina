// SPDX-License-Identifier: GPL-3.0-or-later
//! Log highlighting in the app (see `loghl/`): which panes have it (the pane's profile, else
//! the global switch), reading the IOC lists when the settings are applied, and the click on
//! a highlighted text, which copies it.
//!
//! The IOC files are read only while some pane may use them (the global switch or a profile
//! has it on), and read again only when the list of files or one file's time or size
//! changed. The clipboard is written only on that click, never through OSC 52; nothing
//! reaches the pane.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use iced::Task;

use crate::loghl::{ioc, Highlighter, IocSet};
use crate::{hostcopy, App, Message, Pane};

/// The IOC files as read: each path with its modification time and size.
type Stamp = Vec<(String, Option<SystemTime>, Option<u64>)>;

/// The switches as applied: the global one and each profile's own.
type Switches = (bool, Vec<Option<bool>>);

#[derive(Default)]
pub struct State {
    pub highlighter: Highlighter,
    /// The IOC files last read (`None`: none read, highlighting off everywhere).
    stamp: Option<Stamp>,
    /// What was last applied (the panes are drawn anew when it changes).
    applied: Option<Switches>,
}

/// The time and size of each file of `paths` (`~/` is the home folder `home`, as when read).
fn stamp(paths: &[String], home: Option<&Path>) -> Stamp {
    paths
        .iter()
        .map(|path| {
            let meta = crate::profiles::expand_home(path.trim(), home)
                .and_then(|path| std::fs::metadata(path).ok());
            (
                path.clone(),
                meta.as_ref().and_then(|meta| meta.modified().ok()),
                meta.map(|meta| meta.len()),
            )
        })
        .collect()
}

impl App {
    /// The highlighter for `pane`, if its profile (or, without its own value, the global
    /// switch) has log highlighting on.
    pub(crate) fn log_highlighter(&self, pane: &Pane) -> Option<&Highlighter> {
        // The switches are settings of the `soc` module: off, the highlighting is gone too.
        if !self.soc_on() {
            return None;
        }
        let own = pane
            .profile
            .as_deref()
            .and_then(|name| self.settings.profiles.get(name))
            .and_then(|profile| profile.log_highlight);
        own.unwrap_or(self.settings.terminal.log_highlight)
            .then_some(&self.loghl.highlighter)
    }

    /// After the settings changed: reads the IOC lists again if needed and redraws the panes
    /// when anything about the highlighting changed.
    pub(crate) fn apply_log_highlight(&mut self) {
        let soc = self.soc_on();
        let switches: Switches = (
            self.settings.terminal.log_highlight && soc,
            self.settings
                .profiles
                .list
                .iter()
                .map(|profile| profile.log_highlight.filter(|_| soc))
                .collect(),
        );
        let used = switches.0 || switches.1.contains(&Some(true));
        let files = &self.settings.terminal.ioc_files;
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let stamp = (used && !files.is_empty()).then(|| stamp(files, home.as_deref()));
        let mut changed = self.loghl.applied.as_ref() != Some(&switches);
        if stamp != self.loghl.stamp {
            let iocs = if stamp.is_some() {
                // shortcut: read in the update (bounded: 16 files of 4 MiB at most); move to
                // a background task if slow file systems make it stall.
                let (iocs, notices) = ioc::load(files, home.as_deref());
                for notice in notices {
                    self.add_notice(notice);
                }
                iocs
            } else {
                IocSet::default()
            };
            self.loghl.highlighter.set_iocs(iocs);
            self.loghl.stamp = stamp;
            changed = true;
        }
        if changed {
            self.loghl.applied = Some(switches);
            self.clear_pane_caches();
        }
    }

    /// A click on a highlighted text copied `text` (already checked, see
    /// `Highlighter::text_at`): to the clipboard, with a short hint.
    pub(crate) fn copy_log_match(&mut self, text: String) -> Task<Message> {
        let text = self.present_copy(text);
        self.show_toast(hostcopy::copied_one_hint(&text));
        self.copy_to_clipboard(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_env::app;
    use crate::view::ViewEvent;

    fn toast(app: &App) -> Option<&str> {
        app.w.toast.as_ref().map(|toast| toast.text.as_str())
    }

    #[test]
    fn the_profile_decides_else_the_global_switch() {
        let mut app = app();
        let id = app.focused().id;
        assert!(!app.settings.terminal.log_highlight, "off by default");
        assert!(app.log_highlighter(app.focused()).is_none());
        app.settings.terminal.log_highlight = true;
        assert!(app.log_highlighter(app.focused()).is_some());
        app.settings.profiles.list.push(crate::profiles::Profile {
            name: "Logs".to_owned(),
            log_highlight: Some(false),
            ..Default::default()
        });
        app.any_pane_mut(id).unwrap().profile = Some("Logs".to_owned());
        assert!(app.log_highlighter(app.focused()).is_none());
        app.settings.terminal.log_highlight = false;
        app.settings.profiles.list[0].log_highlight = Some(true);
        assert!(app.log_highlighter(app.focused()).is_some());
    }

    #[test]
    fn ioc_files_are_read_only_when_used_and_changed() {
        let dir = crate::test_dir::TempDir::new();
        let list = dir.0.join("iocs.txt");
        std::fs::write(&list, "evil.com\n10.6.6.6\n").unwrap();
        let mut app = app();
        app.settings.terminal.ioc_files = vec![list.display().to_string()];
        app.apply_log_highlight();
        assert!(app.loghl.highlighter.iocs().is_empty(), "off: nothing read");
        app.settings.terminal.log_highlight = true;
        app.apply_log_highlight();
        assert_eq!(app.loghl.highlighter.iocs().len(), 2);
        // A missing file is a notice, the others still count.
        app.settings
            .terminal
            .ioc_files
            .push(dir.0.join("gone.txt").display().to_string());
        app.notices.clear();
        app.apply_log_highlight();
        assert_eq!(app.loghl.highlighter.iocs().len(), 2);
        assert_eq!(app.notices.len(), 1, "{:?}", app.notices);
        // Unchanged files are not read again (no second notice).
        app.notices.clear();
        app.apply_log_highlight();
        assert!(app.notices.is_empty());
        app.settings.terminal.log_highlight = false;
        app.apply_log_highlight();
        assert!(app.loghl.highlighter.iocs().is_empty());
    }

    #[test]
    fn a_change_to_a_list_below_the_home_folder_is_seen() {
        let dir = crate::test_dir::TempDir::new();
        let list = dir.0.join("iocs.txt");
        std::fs::write(&list, "evil.com\n").unwrap();
        let paths = vec!["~/iocs.txt".to_owned()];
        let before = stamp(&paths, Some(&dir.0));
        assert!(before[0].2.is_some(), "the file is found: {before:?}");
        std::fs::write(&list, "evil.com\nbad.example\n").unwrap();
        assert_ne!(stamp(&paths, Some(&dir.0)), before);
    }

    #[test]
    fn a_click_on_a_match_copies_it_and_nothing_reaches_the_pane() {
        let mut app = app();
        let id = app.focused().id;
        let _ = app.update(Message::View(
            id,
            ViewEvent::CopyMatch("10.0.0.1".to_owned()),
        ));
        assert_eq!(toast(&app), Some("Copied: 10.0.0.1"));
        assert!(!app.w.selecting, "the click's selection ended");
        crate::i18n::set_language(crate::i18n::Lang::De);
        let _ = app.update(Message::View(
            id,
            ViewEvent::CopyMatch("evil.com".to_owned()),
        ));
        assert_eq!(toast(&app), Some("Kopiert: evil.com"));
        crate::i18n::set_language(crate::i18n::Lang::En);
    }
}
