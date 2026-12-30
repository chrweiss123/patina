// SPDX-License-Identifier: GPL-3.0-or-later
//! The clipboard history in the app (the history itself is `history.rs`).
//!
//! * Every copy to the clipboard (`App::copy_to_clipboard`, and a selection with copy on
//!   select) is offered to it; one-time codes (`App::copy_code_to_clipboard`) never are.
//! * Ctrl+Shift+Alt+V ("Clipboard history…") lists the entries newest first in the command
//!   palette, searchable as always; choosing one copies it again (through
//!   `copy_to_clipboard`, so it moves to the top and presentation mode masks it). The last row
//!   clears the history. Choosing only copies: pasting stays the user's own step.
//! * While presentation mode is on nothing is kept (its copies are masked anyway, and a
//!   masked copy is worth nothing later); the list shows masked like every view.
//! * Entries expire after the minutes of the setting (housekeeping timer); "Off" and the
//!   system policy (`[clipboard] history = false`) keep nothing.
//! * Plugins never see the history: its rows are built only for this list, never for the full
//!   palette, and no plugin interface reads it.

use std::time::{Duration, Instant};

use iced::Task;
use zeroize::Zeroizing;

use crate::i18n::{count_text, tr};
use crate::palette_entries::{self, Command, Kind, PaletteEntry};
use crate::{App, Message};

impl App {
    /// How long copies are kept, in minutes (0: not at all). Nothing is kept while the module is
    /// off; what was kept is dropped when the housekeeping runs (and at once by `module::off`).
    fn clip_minutes(&self) -> u32 {
        if self.modules.is_enabled(super::ID)
            && crate::rights_app::would_allow("clipboard.history", None)
        {
            self.settings.terminal.clipboard_history_minutes
        } else {
            0
        }
    }

    /// Keeps a copy (`text` as it went to the clipboard) unless the history is off or
    /// presentation mode is on.
    pub(crate) fn clip_keep(&self, text: &str) {
        if self.present.on || self.clip_minutes() == 0 {
            return;
        }
        self.clips
            .borrow_mut()
            .push(text, Instant::now(), crate::clock::now_secs());
    }

    /// Forgets the expired entries, and all of them while the history is off.
    pub(crate) fn clip_expire(&self) {
        let minutes = self.clip_minutes();
        let mut clips = self.clips.borrow_mut();
        if minutes == 0 {
            clips.clear();
        } else {
            clips.expire(
                Instant::now(),
                crate::clock::now_secs(),
                Duration::from_secs(u64::from(minutes) * 60),
            );
        }
    }

    /// Opens the palette with only the history's entries (a notice when there are none).
    pub(crate) fn open_clip_history(&mut self) -> Task<Message> {
        self.clip_expire();
        if self.clip_minutes() == 0 {
            let notice = if crate::rights_app::would_allow("clipboard.history", None) {
                tr("The clipboard history is off (Settings → Terminal).")
            } else {
                tr("The system policy turns the clipboard history off.")
            };
            self.show_toast(notice.to_owned());
            return Task::none();
        }
        if self.clips.borrow().is_empty() {
            self.show_toast(tr("The clipboard history is empty.").to_owned());
            return Task::none();
        }
        // Newest first.
        self.open_palette_list(self.clip_entries(), Kind::Clipboard)
    }

    /// The rows of the list: each entry (its first line, the number of lines), then "Clear".
    fn clip_entries(&self) -> Vec<PaletteEntry> {
        let mut out: Vec<PaletteEntry> = self
            .clips
            .borrow()
            .entries()
            .map(|entry| {
                let lines = entry.text.trim_end().lines().count();
                // Masked before it is cut: a cut address or name is no longer recognised.
                let masked = self
                    .present_masker()
                    .map(|masker| Zeroizing::new(masker.text(&entry.text)));
                let text = masked
                    .as_deref()
                    .map_or(entry.text.as_str(), String::as_str);
                PaletteEntry {
                    id: format!("clip:{}", entry.id),
                    kind: Kind::Clipboard,
                    title: palette_entries::plain(text.trim()),
                    alt_title: None,
                    hint: (lines > 1).then(|| count_text(lines, "1 line", "{count} lines")),
                    shortcut: None,
                    command: Command::PickClip(entry.id),
                    dimmed: false,
                }
            })
            .collect();
        out.push(palette_entries::bilingual_entry(
            "clip:clear".to_owned(),
            Kind::Clipboard,
            "Clear clipboard history",
            None,
            None,
            Command::ClearClips,
        ));
        out
    }

    /// A row of the list was chosen.
    pub(crate) fn run_clip_command(&mut self, command: Command) -> Task<Message> {
        match command {
            Command::PickClip(id) => {
                // The list may have been open since before the entry expired.
                self.clip_expire();
                let text = self.clips.borrow().get(id).map(str::to_owned);
                match text {
                    Some(text) => self.copy_to_clipboard(text),
                    None => Task::none(),
                }
            }
            Command::ClearClips => {
                self.clips.borrow_mut().clear();
                self.show_toast(tr("Clipboard history cleared.").to_owned());
                Task::none()
            }
            _ => Task::none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::modules::case::evidence::redact::Category;
    use crate::palette_entries::{Command, Kind};
    use crate::policy::{self, Policy};
    use crate::App;

    fn texts(app: &App) -> Vec<String> {
        app.clips
            .borrow()
            .entries()
            .map(|entry| entry.text.to_string())
            .collect()
    }

    fn rows(app: &App) -> Vec<(Kind, String)> {
        let state = app.w.palette.as_ref().expect("the list is open");
        (0..)
            .map_while(|index| state.entry_at(index))
            .map(|entry| (entry.kind, entry.title.clone()))
            .collect()
    }

    fn toast(app: &App) -> Option<String> {
        app.w.toast.as_ref().map(|toast| toast.text.clone())
    }

    #[test]
    fn copies_are_listed_newest_first_and_chosen_again() {
        let mut app = crate::test_env::app();
        let _ = app.copy_to_clipboard("ls -la /var/log".to_owned());
        let _ = app.copy_to_clipboard("uptime\nload average: 0.1\n".to_owned());
        let _ = app.copy_to_clipboard("export API_KEY=abc123".to_owned());
        let _ = app.copy_code_to_clipboard("123-456-789".to_owned());
        assert_eq!(
            texts(&app),
            ["uptime\nload average: 0.1\n", "ls -la /var/log"]
        );
        // The shortcut opens the list: only the history, then "Clear".
        assert_eq!(app.keymap.label_of("clipboard.history"), "Ctrl+Shift+Alt+V");
        let _ = app.run_user_command("clipboard.history");
        assert_eq!(
            rows(&app),
            [
                (Kind::Clipboard, "uptime load average: 0.1".to_owned()),
                (Kind::Clipboard, "ls -la /var/log".to_owned()),
                (Kind::Clipboard, "Clear clipboard history".to_owned()),
            ]
        );
        let state = app.w.palette.as_ref().unwrap();
        assert_eq!(state.entry_at(0).unwrap().hint.as_deref(), Some("2 lines"));
        // Choosing the older one copies it again and moves it up.
        app.present.copies.borrow_mut().clear();
        let _ = app.palette_run(1);
        assert!(app.w.palette.is_none());
        assert_eq!(*app.present.copies.borrow(), ["ls -la /var/log"]);
        assert_eq!(texts(&app)[0], "ls -la /var/log");
        // The full palette never lists the copies.
        assert!(crate::palette_entries::build(&app.palette_snapshot())
            .iter()
            .all(|entry| entry.kind != Kind::Clipboard));
        // "Clear" empties it.
        let _ = app.run_palette_command(Command::ClearClips);
        assert!(app.clips.borrow().is_empty());
        let _ = app.run_user_command("clipboard.history");
        assert!(app.w.palette.is_none());
        assert_eq!(
            toast(&app).as_deref(),
            Some("The clipboard history is empty.")
        );
    }

    #[test]
    fn presentation_mode_keeps_nothing_and_masks_a_chosen_entry() {
        let mut app = crate::test_env::app();
        let _ = app.copy_to_clipboard("ping 10.20.30.40".to_owned());
        app.settings.presentation.mask = Category::ALL.to_vec();
        let _ = app.present_toggle();
        assert!(app.present.on);
        let _ = app.copy_to_clipboard("hostname".to_owned());
        assert_eq!(texts(&app), ["ping 10.20.30.40"]);
        let id = app.clips.borrow().entries().next().unwrap().id;
        app.present.copies.borrow_mut().clear();
        let _ = app.run_palette_command(Command::PickClip(id));
        let copies = app.present.copies.borrow();
        assert_eq!(copies.len(), 1);
        assert!(!copies[0].contains("10.20.30.40"), "{copies:?}");
    }

    #[test]
    fn a_long_entry_is_masked_before_its_title_is_cut() {
        let mut app = crate::test_env::app();
        // The address starts before the 80th character and ends after it.
        let _ = app.copy_to_clipboard(format!("{} 10.20.30.40", "x".repeat(70)));
        app.settings.presentation.mask = Category::ALL.to_vec();
        let _ = app.present_toggle();
        let _ = app.run_user_command("clipboard.history");
        let title = rows(&app)[0].1.clone();
        app.present_view_begin();
        let shown = crate::present_view::shown(title.as_str()).into_owned();
        crate::present_view::set(None);
        assert!(!shown.contains("10.20"), "{shown}");
    }

    #[test]
    fn switching_presentation_mode_on_closes_an_open_list() {
        // Its titles were cut unmasked; the view's masking no longer recognises a cut address.
        let mut app = crate::test_env::app();
        let _ = app.copy_to_clipboard(format!("{} 10.20.30.40", "x".repeat(70)));
        let _ = app.run_user_command("clipboard.history");
        assert!(app.w.palette.is_some());
        app.settings.presentation.mask = Category::ALL.to_vec();
        let _ = app.present_toggle();
        assert!(app.w.palette.is_none());
    }

    #[test]
    fn an_entry_that_expired_while_the_list_was_open_is_not_copied_again() {
        let mut app = crate::test_env::app();
        let wall = crate::clock::now_secs() - 16 * 60;
        app.clips
            .borrow_mut()
            .push("uname -a", std::time::Instant::now(), wall);
        let id = app.clips.borrow().entries().next().unwrap().id;
        let _ = app.run_palette_command(Command::PickClip(id));
        assert!(app.present.copies.borrow().is_empty());
        assert!(app.clips.borrow().is_empty());
    }

    #[test]
    fn the_setting_and_the_policy_turn_it_off() {
        let mut app = crate::test_env::app();
        let _ = app.copy_to_clipboard("df -h".to_owned());
        app.settings.terminal.clipboard_history_minutes = 0;
        let _ = app.copy_to_clipboard("free -m".to_owned());
        assert_eq!(texts(&app), ["df -h"]);
        app.clip_expire();
        assert!(app.clips.borrow().is_empty());
        let _ = app.run_user_command("clipboard.history");
        assert_eq!(
            toast(&app).as_deref(),
            Some("The clipboard history is off (Settings → Terminal).")
        );

        app.settings.terminal.clipboard_history_minutes = 15;
        let _ = app.copy_to_clipboard("df -h".to_owned());
        policy::set_policy_for_test(Policy::denying(&["clipboard.history"]));
        let _ = app.copy_to_clipboard("free -m".to_owned());
        assert_eq!(texts(&app), ["df -h"]);
        // The policy refuses the command before it runs; the housekeeping drops what was kept.
        let _ = app.run_user_command("clipboard.history");
        app.clip_expire();
        assert!(app.clips.borrow().is_empty());
        assert!(app.w.palette.is_none());
        assert_eq!(
            toast(&app).as_deref(),
            Some("The system policy does not allow “Clipboard history…”.")
        );
        policy::set_policy_for_test(Policy::unrestricted());
    }
}
