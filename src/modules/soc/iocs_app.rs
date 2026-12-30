// SPDX-License-Identifier: GPL-3.0-or-later
//! The IOC card in the application (see `iocs.rs` for the search, `iocs_card.rs` for the card):
//! "Find IOCs" in a pane's context menu and in the palette searches the pane's selection, or
//! its scrollback without one; "Find IOCs in output" searches a command block's output. The
//! text is read once, searched on a background thread and dropped; the card keeps only the
//! values it found, while it is open.
//!
//! Exports go to the clipboard (masked in presentation mode) or to a new file the user typed
//! (never over an existing file or a link, mode 600, see `transfer::files::write_export`).
//!
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use iced::keyboard::{Key, Modifiers};
use iced::Task;

use super::iocs;
use crate::menu::BlockRef;
use crate::modules::soc::iocs_card::{self, Msg};
use crate::session::PaneId;
use crate::{cleantext, focus, updater, App, Message};

/// The number of the last scan (a result of an older one is dropped).
static SCANS: AtomicU64 = AtomicU64::new(0);

/// Characters of a block's command shown as the card's source.
const SOURCE_CHARS: usize = 60;

impl App {
    /// "Find IOCs" for `pane`: its selection, or its scrollback without one.
    pub(crate) fn open_iocs(&mut self, pane: PaneId) -> Task<Message> {
        if !self.modules.is_enabled(super::ID) {
            return Task::none();
        }
        let selection = self
            .pane_by_id(pane)
            .and_then(|pane| pane.session.copy_text(false))
            .filter(|text| !text.trim().is_empty());
        let (text, cut, source) = match selection {
            Some(text) => (
                text,
                false,
                crate::modules::mt("soc", "selection").to_owned(),
            ),
            None => match self.scrollback_of(pane) {
                Some((text, cut)) => (
                    text,
                    cut,
                    crate::modules::mt("soc", "scrollback").to_owned(),
                ),
                None => return Task::none(),
            },
        };
        self.start_iocs(text, cut, source)
    }

    /// "Find IOCs in output" for a command block.
    pub(crate) fn open_block_iocs(&mut self, target: BlockRef) -> Task<Message> {
        if !self.modules.is_enabled(super::ID) {
            return Task::none();
        }
        let Some(pane) = self.pane_by_id(target.pane) else {
            return Task::none();
        };
        let Some((text, cut)) = pane.session.block_output(target.block, iocs::MAX_TEXT + 1) else {
            return Task::none();
        };
        let command = pane.session.block_command(target.block).unwrap_or_default();
        let source = if command.trim().is_empty() {
            crate::modules::mt("soc", "command-output").to_owned()
        } else {
            cleantext::one_line_max(&command, SOURCE_CHARS)
        };
        self.start_iocs(text, cut, source)
    }

    /// Opens the card for `source` and searches `text` in the background (`cut`: the text was
    /// cut already).
    fn start_iocs(&mut self, text: String, cut: bool, source: String) -> Task<Message> {
        self.close_for_card();
        self.w.input_line_focused = false;
        focus::clear(focus::Scope::Iocs);
        let scan = SCANS.fetch_add(1, Ordering::Relaxed) + 1;
        let now = crate::clock::now_secs();
        let path =
            iocs_card::default_path(now, crate::clock::local_offset(now), iocs::Format::Plain);
        let state = iocs_card::State::scanning(source, scan, path);
        self.w.iocs = Some(state);
        Task::perform(
            updater::blocking(move || {
                let mut found = iocs::find(&text);
                found.cut |= cut;
                found
            }),
            move |found| {
                Message::Iocs(Msg::Scanned(
                    scan,
                    Arc::new(found.unwrap_or_else(|_| iocs::Found::default())),
                ))
            },
        )
    }

    fn close_iocs(&mut self) -> Task<Message> {
        self.w.iocs = None;
        focus::clear(focus::Scope::Iocs);
        self.refocus_open_field().unwrap_or_else(Task::none)
    }

    pub(crate) fn iocs_message(&mut self, message: Msg) -> Task<Message> {
        // Values are masked before they are defanged (the masking would not see them after).
        let masker = self.present_masker_shared();
        let mask = |value: &str| match &masker {
            Some(masker) => masker.text(value),
            None => value.to_owned(),
        };
        let Some(state) = self.w.iocs.as_mut() else {
            return Task::none();
        };
        match message {
            Msg::Copy => {
                let count = state.chosen().len();
                if count == 0 {
                    return Task::none();
                }
                let text = state.export_masked(mask);
                state.note = Some((
                    crate::modules::mta(
                        "soc",
                        "copied-values",
                        &[("values", &iocs_card::values_text(count))],
                    ),
                    false,
                ));
                self.copy_to_clipboard(text)
            }
            Msg::CopyValue(index) => {
                let Some(ioc) = state.found.as_ref().and_then(|found| found.iocs.get(index)) else {
                    return Task::none();
                };
                let text = state.value(ioc, mask);
                self.copy_to_clipboard(text)
            }
            Msg::Save => self.save_iocs(),
            Msg::Saved(result) => {
                state.saving = false;
                state.note = Some(match result {
                    Ok(name) => (
                        crate::modules::mta("soc", "saved-as-file", &[("file", &name)]),
                        false,
                    ),
                    Err(error) => (error, true),
                });
                Task::none()
            }
            Msg::Close => self.close_iocs(),
            other => {
                state.apply(&other);
                Task::none()
            }
        }
    }

    /// Writes the export to the typed path on a background thread.
    fn save_iocs(&mut self) -> Task<Message> {
        let Some(state) = self.w.iocs.as_mut() else {
            return Task::none();
        };
        if state.saving || state.chosen().is_empty() {
            return Task::none();
        }
        let path =
            match crate::export_file::chosen_path(&state.path, crate::envpath::home().as_deref()) {
                Ok(path) => path,
                Err(error) => {
                    state.note = Some((error, true));
                    return Task::none();
                }
            };
        state.saving = true;
        let bytes = state.export().into_bytes();
        Task::perform(
            updater::blocking(move || crate::export_file::save(&path, &bytes)),
            |result| Message::Iocs(Msg::Saved(result.and_then(|saved| saved))),
        )
    }

    /// Keys while the card is open; none of them reaches a shell.
    pub(crate) fn iocs_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        let Some(state) = self.w.iocs.as_mut() else {
            return Task::none();
        };
        let (message, task) = state.key(key, modifiers);
        let task = task.map(Message::Iocs);
        match message {
            Some(message) => Task::batch([task, self.iocs_message(message)]),
            None => task,
        }
    }
}

#[cfg(test)]
mod tests {
    use iced::keyboard::key::Named;
    use std::sync::Arc;

    use crate::modal::Modal;
    use crate::modules::soc::iocs;
    use crate::modules::soc::iocs_card::Msg;
    use crate::view::ViewEvent;
    use crate::{menu, palette_entries, App, Message};

    /// The focused pane shows `text` with all of it selected.
    fn select(app: &App, text: &str) {
        let session = &app.focused().session;
        crate::blocks::tests::feed_session(session, &format!("{text}\r\n"));
        session.select_all();
    }

    /// Opens the card on the focused pane's selection and finishes its scan with `text`.
    fn open_with(app: &mut App, text: &str) {
        select(app, text);
        let id = app.focused().id;
        let _ = app.update(Message::Menu(menu::Message::FindIocs(id)));
        let scan = app.w.iocs.as_ref().expect("the card opens").scan;
        let _ = app.update(Message::Iocs(Msg::Scanned(
            scan,
            Arc::new(iocs::find(text)),
        )));
    }

    #[test]
    fn menus_and_the_palette_offer_the_search() {
        let mut app = crate::test_env::app();
        let id = app.focused().id;
        let _ = app.update(Message::View(
            id,
            ViewEvent::ContextMenu {
                position: iced::Point::new(10.0, 20.0),
                block: None,
            },
        ));
        let state = app.w.menu.take().expect("the menu opens");
        assert!(menu::choices(&state, &app.keymap)
            .into_iter()
            .flatten()
            .any(|message| message == menu::Message::FindIocs(id)));
        assert!(palette_entries::build(&app.palette_snapshot())
            .iter()
            .any(|entry| entry.id == "cmd:soc.iocs.find"));
    }

    #[test]
    fn the_card_lists_copies_and_closes() {
        let mut app = crate::test_env::app();
        open_with(
            &mut app,
            "hxxps://evil[.]example[.]com/x from 192.0.2.7 and 192.0.2.7",
        );
        let state = app.w.iocs.as_ref().unwrap();
        assert_eq!(state.source, "Selection");
        let found = state.found.as_ref().expect("scanned");
        let values: Vec<_> = found.iocs.iter().map(|ioc| ioc.value.as_str()).collect();
        assert_eq!(
            values,
            [
                "https://evil.example.com/x",
                "evil.example.com",
                "192.0.2.7"
            ]
        );
        assert_eq!(found.iocs[2].count, 2);
        // A scan of an older card changes nothing.
        let _ = app.update(Message::Iocs(Msg::Scanned(
            0,
            Arc::new(iocs::Found::default()),
        )));
        assert!(!app
            .w
            .iocs
            .as_ref()
            .unwrap()
            .found
            .as_ref()
            .unwrap()
            .iocs
            .is_empty());
        // Copies go to the clipboard, defanged on request.
        let _ = app.update(Message::Iocs(Msg::Defang(true)));
        let _ = app.update(Message::Iocs(Msg::CopyValue(2)));
        let _ = app.update(Message::Iocs(Msg::Filter(Some(iocs::Kind::Domain))));
        let _ = app.update(Message::Iocs(Msg::Copy));
        assert_eq!(
            app.present.copies.borrow().clone(),
            ["192[.]0[.]2[.]7", "evil[.]example[.]com\n"]
        );
        // A path that names no file is refused before anything is written.
        let _ = app.update(Message::Iocs(Msg::Path("relative.txt".into())));
        let _ = app.update(Message::Iocs(Msg::Save));
        let state = app.w.iocs.as_ref().unwrap();
        assert!(!state.saving);
        assert!(state.note.as_ref().is_some_and(|(_, error)| *error));
        let _ = app.update(Message::Iocs(Msg::Saved(Ok("iocs.txt".into()))));
        assert_eq!(
            app.w.iocs.as_ref().unwrap().note,
            Some(("Saved as iocs.txt.".into(), false))
        );
        let _ = app.modal_key(
            Modal::Iocs,
            &iced::keyboard::Key::Named(Named::Escape),
            iced::keyboard::Modifiers::empty(),
            None,
            false,
        );
        assert!(!app.is_open(Modal::Iocs));
    }

    #[test]
    fn without_a_selection_the_scrollback_is_searched() {
        let mut app = crate::test_env::app();
        crate::blocks::tests::feed_session(&app.focused().session, "ping 198.51.100.4\r\n");
        let id = app.focused().id;
        let _ = app.update(Message::Menu(menu::Message::FindIocs(id)));
        let state = app.w.iocs.as_ref().expect("the card opens");
        assert_eq!(state.source, "Scrollback");
        assert!(state.found.is_none(), "the scan runs in the background");
    }

    #[test]
    fn presentation_mode_masks_values_before_they_are_defanged() {
        let mut app = crate::test_env::app();
        app.settings.presentation.mask =
            crate::modules::case::evidence::redact::Category::ALL.to_vec();
        open_with(
            &mut app,
            "db-prod-7.example.net 10.20.30.40 bob@example.org",
        );
        let _ = app.present_toggle();
        assert!(app.present_masker().is_some());
        let _ = app.update(Message::Iocs(Msg::Defang(true)));
        let _ = app.update(Message::Iocs(Msg::Copy));
        let _ = app.update(Message::Iocs(Msg::CopyValue(1)));
        let copies = app.present.copies.borrow().clone();
        assert_eq!(copies.len(), 2);
        for copy in &copies {
            let plain = iocs::refang(copy);
            for secret in ["db-prod-7", "10.20.30.40", "bob@example.org"] {
                assert!(!plain.contains(secret), "{secret} in {copy:?}");
            }
        }
    }

    #[test]
    fn a_secret_that_reads_as_an_indicator_is_not_copied_in_the_clear() {
        let mut app = crate::test_env::app();
        // A password of the vault (or one a password manager gave) that looks like a domain, in
        // mixed case: the card shows domains in lower case.
        crate::modules::secrets::vault::mask::tests::publish_values(&["Gx7pw.Corp-Intranet.com"]);
        open_with(&mut app, "Gx7pw.Corp-Intranet.com 192.0.2.1");
        for index in 0..2 {
            let _ = app.update(Message::Iocs(Msg::Toggle(index)));
        }
        let values: Vec<String> = app
            .w
            .iocs
            .as_ref()
            .unwrap()
            .ticked_iocs()
            .iter()
            .map(|ioc| ioc.value.clone())
            .collect();
        assert!(
            values.contains(&"gx7pw.corp-intranet.com".to_owned()),
            "{values:?}"
        );
        let secret = values
            .iter()
            .position(|value| value.contains("corp-intranet"))
            .unwrap();
        // In presentation mode the card's copies and exports hide it, also defanged (no
        // category ticked: only the value itself is known).
        app.settings.presentation.mask = Vec::new();
        let _ = app.present_toggle();
        let _ = app.update(Message::Iocs(Msg::Defang(true)));
        let _ = app.update(Message::Iocs(Msg::Copy));
        let _ = app.update(Message::Iocs(Msg::CopyValue(secret)));
        let copies = app.present.copies.borrow().clone();
        assert_eq!(copies.len(), 2);
        for copy in &copies {
            assert!(!iocs::refang(copy).contains("corp-intranet"), "{copy:?}");
        }
        crate::modules::secrets::vault::mask::publish(None);
    }
}
