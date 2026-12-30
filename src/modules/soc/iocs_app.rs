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
//! A lookup sends the ticked values, and only those, to one plugin with the right `ioc.enrich`
//! (API 6), only on the user's click; its answer is checked by `enrich::parse_answer` and shown
//! in the card. Nothing else leaves the machine.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use iced::keyboard::{Key, Modifiers};
use iced::Task;

use super::iocs;
use crate::menu::BlockRef;
use crate::modules::soc::iocs_card::{self, Enricher, Msg};
use crate::plugin::actlog::Outcome;
use crate::plugin::api::Call;
use crate::plugin::{enrich, Right};
use crate::plugin_app::Kind;
use crate::session::PaneId;
use crate::{cleantext, focus, updater, App, Message};

/// The number of the last scan (a result of an older one is dropped).
static SCANS: AtomicU64 = AtomicU64::new(0);

/// Characters of a block's command shown as the card's source.
const SOURCE_CHARS: usize = 60;

/// The lowest plugin API that knows `enrich` calls.
const ENRICH_API: u32 = 6;

// Every value the search keeps can be sent.
const _: () = assert!(iocs::MAX_VALUE <= enrich::MAX_VALUE);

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
        let mut state = iocs_card::State::scanning(source, scan, path);
        state.enrichers = self.ioc_enrichers();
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

    /// The running plugins that may be asked about IOCs: API 6 or later, with the right granted.
    pub(crate) fn ioc_enrichers(&self) -> Vec<Enricher> {
        self.plugins
            .list
            .iter()
            .filter(|plugin| {
                plugin.state == crate::plugin_app::State::Running
                    && plugin.installed.manifest.api >= ENRICH_API
                    && plugin.may(Right::IocEnrich)
            })
            .map(|plugin| Enricher {
                name: plugin.name().to_owned(),
                title: plugin.title().to_owned(),
            })
            .collect()
    }

    fn close_iocs(&mut self) -> Task<Message> {
        self.w.iocs = None;
        focus::clear(focus::Scope::Iocs);
        self.refocus_open_field().unwrap_or_else(Task::none)
    }

    pub(crate) fn iocs_message(&mut self, message: Msg) -> Task<Message> {
        // A plugin's answer frees the plugin even when the card was closed meanwhile.
        if let Msg::Enriched {
            plugin,
            load,
            sent,
            result,
        } = message
        {
            return self.iocs_enriched(&plugin, load, &sent, &result);
        }
        let enrichers = self.ioc_enrichers();
        // Values are masked before they are defanged (the masking would not see them after).
        let masker = self.present_masker_shared();
        let mask = |value: &str| match &masker {
            Some(masker) => masker.text(value),
            None => value.to_owned(),
        };
        let Some(state) = self.w.iocs.as_mut() else {
            return Task::none();
        };
        state.enrichers = enrichers;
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
            Msg::Enrich(plugin) => self.enrich_iocs(&plugin),
            Msg::OpenLink(value) => {
                let link = state
                    .enriched
                    .get(&value)
                    .and_then(|(_, enrichment)| enrichment.link.clone())
                    .filter(|link| enrich::link_ok(link));
                // As a link in the output: an internationalised host name (look-alike
                // characters) asks first, and the question shows its punycode form.
                if let Some(link) = link {
                    self.open_hyperlink(&link, &link, &link, false, false);
                }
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
        let path = match crate::plugin::file::chosen_path(
            &state.path,
            crate::envpath::home().as_deref(),
        ) {
            Ok(path) => path,
            Err(error) => {
                state.note = Some((error, true));
                return Task::none();
            }
        };
        state.saving = true;
        let bytes = state.export().into_bytes();
        Task::perform(
            updater::blocking(move || crate::plugin::file::save(&path, &bytes)),
            |result| Message::Iocs(Msg::Saved(result.and_then(|saved| saved))),
        )
    }

    /// The ticked values as an `enrich` call, and the values it carries.
    fn enrich_call(state: &iocs_card::State) -> Option<(Call, Vec<String>)> {
        let ticked = state.ticked_iocs();
        // The search keeps no longer values; a longer one would not be sent either.
        if ticked.is_empty()
            || ticked.len() > enrich::MAX_VALUES
            || ticked.iter().any(|ioc| ioc.value.len() > enrich::MAX_VALUE)
        {
            return None;
        }
        let iocs = ticked
            .iter()
            .map(|ioc| (ioc.kind.id(), ioc.value.clone()))
            .collect::<Vec<_>>();
        let sent = ticked.iter().map(|ioc| ioc.value.clone()).collect();
        Some((Call::Enrich { iocs }, sent))
    }

    /// A click on "Look up with …": the ticked values go to plugin `name`, if it runs, has API 6
    /// or later and the right `ioc.enrich`, and is not busy.
    fn enrich_iocs(&mut self, name: &str) -> Task<Message> {
        let Some(state) = self.w.iocs.as_ref() else {
            return Task::none();
        };
        if state.asking.is_some() {
            return Task::none();
        }
        let Some((call, sent)) = Self::enrich_call(state) else {
            return Task::none();
        };
        // A value of the vault or of a password manager never goes to a plugin (a text that
        // only looks like an indicator, such as a password that reads as a domain).
        if sent
            .iter()
            .any(|value| !crate::modules::secrets::vault::mask::finds(value).is_empty())
        {
            if let Some(state) = self.w.iocs.as_mut() {
                state.note = Some((
                    crate::modules::mt("soc", "a-ticked-value-is-a-secret-it-is-not-sent")
                        .to_owned(),
                    true,
                ));
            }
            return Task::none();
        }
        let Some(plugin) = self.plugins.find_running(name) else {
            return Task::none();
        };
        if plugin.installed.manifest.api < ENRICH_API || !plugin.may(Right::IocEnrich) {
            self.plugins
                .record(name, Right::IocEnrich, None, Outcome::Refused);
            return Task::none();
        }
        if plugin.busy {
            return Task::none();
        }
        let Some(exchange) = self.plugin_exchange(name, &call) else {
            return Task::none();
        };
        self.plugins
            .record(name, Right::IocEnrich, None, Outcome::Ok);
        if let Some(plugin) = self.plugins.find_mut(name) {
            plugin.busy = true;
        }
        if let Some(state) = self.w.iocs.as_mut() {
            state.asking = Some(name.to_owned());
            state.note = None;
        }
        let plugin = name.to_owned();
        let load = self.plugins.generation;
        let sent = Arc::new(sent);
        Task::perform(exchange, move |result| {
            Message::Iocs(Msg::Enriched {
                plugin: plugin.clone(),
                load,
                sent: sent.clone(),
                result: Arc::new(result),
            })
        })
    }

    /// Plugin `name`'s answer to an `enrich` call that carried `sent`.
    fn iocs_enriched(
        &mut self,
        name: &str,
        load: u64,
        sent: &[String],
        result: &Result<Vec<u8>, crate::plugin::CallError>,
    ) -> Task<Message> {
        if let Some(state) = self.w.iocs.as_mut() {
            if state.asking.as_deref() == Some(name) {
                state.asking = None;
            }
        }
        let current = load == self.plugins.generation;
        let Some(plugin) = self.plugins.find_mut(name) else {
            return Task::none();
        };
        plugin.busy = false;
        // A reload meanwhile, or a right taken away: the answer is dropped.
        if !current || plugin.installed.manifest.api < ENRICH_API || !plugin.may(Right::IocEnrich) {
            return Task::none();
        }
        let title = plugin.title().to_owned();
        let failed = |app: &mut App, error: String, failure: bool| {
            if let Some(state) = app.w.iocs.as_mut() {
                state.note = Some((error.clone(), true));
            }
            app.plugin_failed(name, Kind::Enrich, None, &error, failure)
        };
        let bytes = match result {
            Ok(bytes) => bytes,
            Err(error) => return failed(self, error.message(), error.is_plugin_failure()),
        };
        let list = match enrich::parse_answer(bytes, sent) {
            Ok(list) => list,
            // An error the plugin reports itself is no failure of the plugin.
            Err(error) => {
                let failure = !matches!(error, crate::plugin::api::OutputError::Reported(_));
                return failed(self, error.message(), failure);
            }
        };
        plugin.failures.record(false);
        let Some(state) = self.w.iocs.as_mut() else {
            return Task::none();
        };
        let known = |value: &str| {
            state
                .found
                .as_ref()
                .is_some_and(|found| found.iocs.iter().any(|ioc| ioc.value == value))
        };
        let answered: Vec<_> = list.into_iter().filter(|item| known(&item.value)).collect();
        state.note = Some((
            crate::modules::mta(
                "soc",
                "plugin-answered-for-values",
                &[
                    ("plugin", &title),
                    ("values", &iocs_card::values_text(answered.len())),
                ],
            ),
            false,
        ));
        for item in answered {
            state
                .enriched
                .insert(item.value.clone(), (title.clone(), item));
        }
        Task::none()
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
    use std::sync::Arc;
    use std::time::Duration;

    use iced::keyboard::key::Named;

    use crate::modal::Modal;
    use crate::modules::soc::iocs;
    use crate::modules::soc::iocs_card::Msg;
    use crate::plugin::actlog::Outcome;
    use crate::plugin::{fixtures, CallError, Caller, Right};
    use crate::plugin_app::Plugins;
    use crate::view::ViewEvent;
    use crate::{menu, palette_entries, App, Message};

    const SIX: &str = "api = 6\nname = \"intel\"\ntitle = \"Intel\"\nversion = \"1\"\nauthor = \"a\"\ndescription = \"d\"\nrights = [\"ioc.enrich\"]\n";

    /// Answers nothing (the calls of these tests are never run).
    struct Silent;

    impl Caller for Silent {
        fn call(&self, _: &str, _: Vec<u8>, _: Duration) -> Result<Vec<u8>, CallError> {
            Err(CallError::Stopped)
        }
    }

    fn app_with(manifest: Option<&str>) -> App {
        let mut app = crate::test_env::app();
        let list = manifest.map(fixtures::installed_from).into_iter().collect();
        app.plugins = Plugins::with(list, Arc::new(Silent));
        app
    }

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

    fn busy(app: &App) -> bool {
        app.plugins.find("intel").is_some_and(|plugin| plugin.busy)
    }

    fn answer(app: &mut App, sent: &[&str], json: &str) {
        let _ = app.update(Message::Iocs(Msg::Enriched {
            plugin: "intel".into(),
            load: app.plugins.generation,
            sent: Arc::new(sent.iter().map(|value| (*value).to_owned()).collect()),
            result: Arc::new(Ok(json.as_bytes().to_vec())),
        }));
    }

    #[test]
    fn menus_and_the_palette_offer_the_search() {
        let mut app = app_with(None);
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
        let mut app = app_with(None);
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
        let mut app = app_with(None);
        crate::blocks::tests::feed_session(&app.focused().session, "ping 198.51.100.4\r\n");
        let id = app.focused().id;
        let _ = app.update(Message::Menu(menu::Message::FindIocs(id)));
        let state = app.w.iocs.as_ref().expect("the card opens");
        assert_eq!(state.source, "Scrollback");
        assert!(state.found.is_none(), "the scan runs in the background");
    }

    #[test]
    fn only_plugins_of_api_six_with_the_right_are_offered_and_asked() {
        // A plugin without the right, and one of API 5 (whose grants somehow hold the right):
        // never offered, a click is refused and sends nothing.
        for app in [
            app_with(Some(&fixtures::manifest("intel", &["hosts"], &[]))),
            {
                let mut app = app_with(Some(SIX));
                app.plugins
                    .find_mut("intel")
                    .unwrap()
                    .installed
                    .manifest
                    .api = 5;
                app
            },
        ] {
            let mut app = app;
            assert!(app.ioc_enrichers().is_empty());
            open_with(&mut app, "192.0.2.1");
            let _ = app.update(Message::Iocs(Msg::Toggle(0)));
            let _ = app.update(Message::Iocs(Msg::Enrich("intel".into())));
            assert!(!busy(&app));
            assert_eq!(app.w.iocs.as_ref().unwrap().asking, None);
            assert!(!fixtures::outcomes(&app, Right::IocEnrich).contains(&Outcome::Ok));
        }
        let mut app = app_with(Some(SIX));
        assert_eq!(app.ioc_enrichers().len(), 1);
        open_with(&mut app, "192.0.2.1 evil.example.com 198.51.100.9");
        assert_eq!(app.w.iocs.as_ref().unwrap().enrichers.len(), 1);
        // Nothing ticked: nothing is sent.
        let _ = app.update(Message::Iocs(Msg::Enrich("intel".into())));
        assert!(!busy(&app));
        // The ticked values, and only those, go out.
        let _ = app.update(Message::Iocs(Msg::Toggle(0)));
        let _ = app.update(Message::Iocs(Msg::Toggle(2)));
        let (call, sent) = super::App::enrich_call(app.w.iocs.as_ref().unwrap()).unwrap();
        assert_eq!(sent, ["192.0.2.1", "198.51.100.9"]);
        let request = String::from_utf8(app.plugin_job("intel", &call).unwrap().request).unwrap();
        assert!(request.contains(r#""iocs":[{"type":"ipv4","value":"192.0.2.1"},{"type":"ipv4","value":"198.51.100.9"}]"#), "{request}");
        assert!(!request.contains("evil.example.com"), "{request}");
        let _ = app.update(Message::Iocs(Msg::Enrich("intel".into())));
        assert!(busy(&app));
        assert_eq!(
            app.w.iocs.as_ref().unwrap().asking.as_deref(),
            Some("intel")
        );
        assert_eq!(fixtures::outcomes(&app, Right::IocEnrich), [Outcome::Ok]);
        // While it is asked a second click sends nothing.
        let _ = app.update(Message::Iocs(Msg::Enrich("intel".into())));
        assert_eq!(fixtures::outcomes(&app, Right::IocEnrich).len(), 1);
        answer(
            &mut app,
            &["192.0.2.1", "198.51.100.9"],
            r#"{"enrich":[{"value":"192.0.2.1","verdict":"malicious","text":"Seen 3 times","link":"https://intel.example.com/ip/192.0.2.1"}]}"#,
        );
        assert!(!busy(&app));
        let state = app.w.iocs.as_ref().unwrap();
        assert_eq!(state.asking, None);
        let (plugin, said) = &state.enriched["192.0.2.1"];
        assert_eq!(plugin, "Intel");
        assert_eq!(said.text.as_deref(), Some("Seen 3 times"));
        // The link opens only on a click.
        app.link_opener = fake_opener;
        let _ = app.update(Message::Iocs(Msg::OpenLink("192.0.2.1".into())));
        let _ = app.update(Message::Iocs(Msg::OpenLink("198.51.100.9".into())));
        assert_eq!(
            OPENED.with(|opened| opened.borrow().clone()),
            ["https://intel.example.com/ip/192.0.2.1"]
        );
    }

    #[test]
    fn untrusted_answers_are_refused_and_late_ones_dropped() {
        let mut app = app_with(Some(SIX));
        open_with(&mut app, "192.0.2.1 evil.example.com");
        let _ = app.update(Message::Iocs(Msg::Toggle(0)));
        // A value that was not sent: refused as the plugin's failure, nothing shown.
        let _ = app.update(Message::Iocs(Msg::Enrich("intel".into())));
        answer(
            &mut app,
            &["192.0.2.1"],
            r#"{"enrich":[{"value":"evil.example.com","verdict":"malicious"}]}"#,
        );
        assert!(!busy(&app));
        let state = app.w.iocs.as_ref().unwrap();
        assert!(state.enriched.is_empty());
        assert!(state.note.as_ref().is_some_and(|(_, error)| *error));
        assert_eq!(
            fixtures::outcomes(&app, Right::IocEnrich).last(),
            Some(&Outcome::Failed)
        );
        // A link that is no https link: refused.
        let _ = app.update(Message::Iocs(Msg::Enrich("intel".into())));
        answer(
            &mut app,
            &["192.0.2.1"],
            r#"{"enrich":[{"value":"192.0.2.1","link":"javascript:alert(1)"}]}"#,
        );
        assert!(app.w.iocs.as_ref().unwrap().enriched.is_empty());
        // An answer from before a reload frees the plugin and is dropped.
        let _ = app.update(Message::Iocs(Msg::Enrich("intel".into())));
        assert!(busy(&app));
        let _ = app.update(Message::Iocs(Msg::Enriched {
            plugin: "intel".into(),
            load: app.plugins.generation + 1,
            sent: Arc::new(vec!["192.0.2.1".into()]),
            result: Arc::new(Ok(br#"{"enrich":[{"value":"192.0.2.1"}]}"#.to_vec())),
        }));
        assert!(!busy(&app));
        assert!(app.w.iocs.as_ref().unwrap().enriched.is_empty());
        // A right taken away meanwhile: dropped too.
        let _ = app.update(Message::Iocs(Msg::Enrich("intel".into())));
        app.plugins
            .find_mut("intel")
            .unwrap()
            .installed
            .grants
            .rights
            .remove(&Right::IocEnrich);
        answer(
            &mut app,
            &["192.0.2.1"],
            r#"{"enrich":[{"value":"192.0.2.1"}]}"#,
        );
        assert!(!busy(&app));
        assert!(app.w.iocs.as_ref().unwrap().enriched.is_empty());
        // And no new call goes out.
        let _ = app.update(Message::Iocs(Msg::Enrich("intel".into())));
        assert!(!busy(&app));
        assert_eq!(
            fixtures::outcomes(&app, Right::IocEnrich).last(),
            Some(&Outcome::Refused)
        );
        // An answer after the card closed still frees the plugin.
        let mut app = app_with(Some(SIX));
        open_with(&mut app, "192.0.2.1");
        let _ = app.update(Message::Iocs(Msg::Toggle(0)));
        let _ = app.update(Message::Iocs(Msg::Enrich("intel".into())));
        let _ = app.update(Message::Iocs(Msg::Close));
        answer(&mut app, &["192.0.2.1"], r#"{"enrich":[]}"#);
        assert!(!busy(&app));
        assert!(app.w.iocs.is_none());
    }

    #[test]
    fn a_look_alike_host_in_an_answer_asks_before_the_link_opens() {
        let mut app = app_with(Some(SIX));
        app.link_opener = fake_opener;
        OPENED.with(|opened| opened.borrow_mut().clear());
        open_with(&mut app, "192.0.2.1 198.51.100.9 203.0.113.5");
        for index in 0..3 {
            let _ = app.update(Message::Iocs(Msg::Toggle(index)));
        }
        let _ = app.update(Message::Iocs(Msg::Enrich("intel".into())));
        answer(
            &mut app,
            &["192.0.2.1", "198.51.100.9", "203.0.113.5"],
            r#"{"enrich":[
                {"value":"192.0.2.1","link":"https://\u0430pple.example.com/x"},
                {"value":"198.51.100.9","link":"https://a%D0%B0pple.example.com/x"},
                {"value":"203.0.113.5","link":"https://xn--pple-43d.example.com/x"}]}"#,
        );
        for value in ["192.0.2.1", "198.51.100.9", "203.0.113.5"] {
            app.w.link_confirm = None;
            let _ = app.update(Message::Iocs(Msg::OpenLink(value.into())));
            let state = app.w.iocs.as_ref().unwrap();
            assert!(
                app.w.link_confirm.is_some(),
                "{value}: it asks first ({:?}, {:?})",
                state.note,
                state.enriched.keys().collect::<Vec<_>>()
            );
        }
        assert!(
            OPENED.with(|opened| opened.borrow().is_empty()),
            "nothing opened without the answer"
        );
    }

    #[test]
    fn presentation_mode_masks_values_before_they_are_defanged() {
        let mut app = app_with(None);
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
    fn a_secret_that_reads_as_an_indicator_is_neither_sent_to_a_plugin_nor_copied_in_the_clear() {
        let mut app = app_with(Some(SIX));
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
        // Nothing is sent while the secret is ticked; the card says why.
        let _ = app.update(Message::Iocs(Msg::Enrich("intel".into())));
        assert!(!busy(&app));
        assert_eq!(app.w.iocs.as_ref().unwrap().asking, None);
        assert!(!fixtures::outcomes(&app, Right::IocEnrich).contains(&Outcome::Ok));
        let note = app.w.iocs.as_ref().unwrap().note.clone().expect("a note");
        assert!(note.0.contains("secret") && note.1, "{note:?}");
        // The plugin call itself carries no value of the vault either (the last line of defence).
        let (call, _) = super::App::enrich_call(app.w.iocs.as_ref().unwrap()).unwrap();
        let request = String::from_utf8(app.plugin_job("intel", &call).unwrap().request).unwrap();
        assert!(!request.contains("corp-intranet"), "{request}");
        // Without the secret ticked the lookup goes out.
        let secret = values
            .iter()
            .position(|value| value.contains("corp-intranet"))
            .unwrap();
        let _ = app.update(Message::Iocs(Msg::Toggle(secret)));
        let _ = app.update(Message::Iocs(Msg::Enrich("intel".into())));
        assert!(busy(&app));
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

    thread_local! {
        static OPENED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    fn fake_opener(url: &str) -> Result<(), String> {
        OPENED.with(|opened| opened.borrow_mut().push(url.to_owned()));
        Ok(())
    }
}
