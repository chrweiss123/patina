// SPDX-License-Identifier: GPL-3.0-or-later
//! The timeline in the application (see `timeline.rs` for the data, `timeline_card.rs` for the
//! card): it collects the command blocks of every pane of every window (on the GUI thread,
//! one pane at a time) and reads the evidence logs that run for them (in the background,
//! bounded by the log reader), jumps to a block in its pane, adds the chosen rows to the open
//! case file (through the case file's own append, so the chain and its checks stay as they
//! are) and writes the export into a new file the user names (never over another file, mode
//! 0600, links not followed).

use std::path::PathBuf;
use std::sync::Arc;

use iced::keyboard::{Key, Modifiers};
use iced::Task;

use crate::focus::{self, Scope};
use crate::i18n::{self, tr};
use crate::modules::case::evidence::redact;
use crate::modules::case::evidence::store;
use crate::modules::case::evidence_app;
use crate::modules::case::file::{self as case, Draft};
use crate::modules::soc::timeline::{
    self, BlockFacts, Event as Row, Meta, PaneBlocks, PaneLog, Source,
};
use crate::modules::soc::timeline_card::{self, Msg};
use crate::{blocks, clock, recorder, updater};
use crate::{App, Message};

/// The card and the answers of the work in the background.
#[derive(Clone, Debug)]
pub(crate) enum Event {
    Ui(Msg),
    /// The events of reading number `.0`, with the logs they came from.
    Loaded(u64, Arc<Vec<Row>>, Arc<Vec<PaneLog>>),
    Exported(Result<PathBuf, String>),
    Aborted(String),
}

/// What the blocks of one pane are, read under its locks: each block with its own prompt's
/// host and user where the prompt is still in the grid.
fn pane_blocks(pane: &crate::Pane, label: String) -> Vec<PaneBlocks> {
    let base = evidence_app::pane_context(pane);
    let mut by_context: Vec<PaneBlocks> = Vec::new();
    let term = pane.session.term.lock();
    let mut list = blocks::lock(pane.session.blocks());
    let ids: Vec<u64> = list
        .iter()
        .rev()
        .filter(|block| block.started_wall.is_some())
        .take(timeline::MAX_EVENTS)
        .map(|block| block.id)
        .collect();
    for id in ids.into_iter().rev() {
        let prompt = list.prompt_text(&term, id);
        let Some(block) = list.get(id) else {
            continue;
        };
        let Some(started) = block
            .started_wall
            .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        else {
            continue;
        };
        let facts = BlockFacts {
            block: id,
            started: started.as_millis() as u64,
            millis: block.duration().map(|ran| ran.as_millis() as u64),
            exit: block.exit,
            command: block
                .typed
                .as_ref()
                .map(|typed| typed.text.clone())
                .unwrap_or_default(),
        };
        let mut context = evidence_app::block_context(pane, prompt.as_deref());
        context.pane.clone_from(&base.pane);
        match by_context
            .last_mut()
            .filter(|known| known.context == context)
        {
            Some(known) => known.blocks.push(facts),
            None => by_context.push(PaneBlocks {
                pane: pane.id,
                label: label.clone(),
                context,
                blocks: vec![facts],
            }),
        }
    }
    by_context
}

/// A running log to read: its pane, the pane's label, its path.
type LogToRead = (Option<u64>, String, PathBuf);

/// The running logs read (bounded by the log reader); one that cannot be read is left out.
fn read_logs(logs: Vec<LogToRead>) -> Vec<PaneLog> {
    logs.into_iter()
        .filter_map(|(pane, label, path)| {
            let log = store::read_log(&path).ok()?;
            Some(PaneLog {
                pane,
                label,
                log: Arc::new(log),
            })
        })
        .collect()
}

impl App {
    /// Runs `work` on a thread; its event comes back to this window.
    fn timeline_work(&self, work: impl FnOnce() -> Event + Send + 'static) -> Task<Message> {
        let key = self.w.key;
        Task::perform(updater::blocking(work), move |result| {
            let event = result.unwrap_or_else(Event::Aborted);
            Message::For(key, Box::new(Message::Timeline(event)))
        })
    }

    /// Opens the card (palette): the blocks are collected now, the running logs read in the
    /// background.
    pub(crate) fn open_timeline(&mut self) -> Task<Message> {
        if !self.modules.is_enabled(super::ID) {
            return Task::none();
        }
        self.close_for_card();
        self.w.input_line_focused = false;
        focus::clear(Scope::Timeline);
        let folder =
            recorder::resolve_folder(&self.settings.recording.folder, &self.recording_env).0;
        let path = folder
            .map(|folder| {
                let name = recorder::stamped_name(
                    "timeline",
                    None,
                    timeline::Format::Markdown.extension(),
                    clock::now_secs(),
                );
                recorder::display_path(&folder.join(name), self.recording_env.home.as_deref())
            })
            .unwrap_or_default();
        self.w.timeline = Some(timeline_card::State::new(
            path,
            &self.settings.recording.redact,
        ));
        self.timeline_collect()
    }

    /// The blocks of every pane of every window, and the running logs to read (pane, label,
    /// path).
    fn timeline_gather(&self) -> (Vec<PaneBlocks>, Vec<LogToRead>) {
        let mut panes = Vec::new();
        let mut logs = Vec::new();
        for target in self.all_search_targets() {
            let Some(pane) = self.any_pane(target.pane) else {
                continue;
            };
            panes.extend(pane_blocks(pane, target.label.clone()));
            if let Some(info) = &pane.recording {
                logs.push((Some(target.pane), target.label, info.path.clone()));
            }
        }
        (panes, logs)
    }

    /// Collects the blocks of all panes and starts reading their running logs.
    fn timeline_collect(&mut self) -> Task<Message> {
        let (panes, logs) = self.timeline_gather();
        let Some(card) = self.w.timeline.as_mut() else {
            return Task::none();
        };
        card.generation += 1;
        card.loading = true;
        let generation = card.generation;
        self.timeline_work(move || {
            let logs = read_logs(logs);
            let events = timeline::merge(&panes, &logs);
            Event::Loaded(generation, Arc::new(events), Arc::new(logs))
        })
    }

    /// The case file changed (or another one was opened): the "in case" marks follow.
    pub(crate) fn timeline_sync_case(&mut self) {
        for key in self.window_keys() {
            let Some(events) = self
                .win(key)
                .and_then(|win| win.timeline.as_ref())
                .map(|card| Arc::clone(&card.events))
            else {
                continue;
            };
            let in_case = match &self.case {
                Some(open) => timeline::in_case_all(&open.case, &events),
                None => vec![false; events.len()],
            };
            if let Some(card) = self.win_mut(key).and_then(|win| win.timeline.as_mut()) {
                card.in_case = in_case;
            }
        }
    }

    pub(crate) fn timeline_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        let Some(card) = self.w.timeline.as_mut() else {
            return Task::none();
        };
        let (message, task) = card.key(key, modifiers);
        let task = task.map(|msg| Message::Timeline(Event::Ui(msg)));
        match message {
            Some(msg) => Task::batch([task, self.timeline_ui(msg)]),
            None => task,
        }
    }

    pub(crate) fn timeline_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Ui(msg) => return self.timeline_ui(msg),
            Event::Loaded(generation, events, logs) => {
                match self.w.timeline.as_mut() {
                    Some(card) if card.generation == generation => card.set_events(events, logs),
                    _ => return Task::none(),
                }
                self.timeline_sync_case();
            }
            Event::Exported(result) => {
                let notice = match result {
                    Ok(path) => (
                        crate::modules::mta(
                            "soc",
                            "saved-as-path",
                            &[(
                                "path",
                                &recorder::display_path(&path, self.recording_env.home.as_deref()),
                            )],
                        ),
                        false,
                    ),
                    Err(reason) => (reason, true),
                };
                if let Some(card) = self.w.timeline.as_mut() {
                    card.notice = Some(notice);
                }
            }
            Event::Aborted(reason) => {
                if let Some(card) = self.w.timeline.as_mut() {
                    card.loading = false;
                    card.notice = Some((reason, true));
                }
            }
        }
        Task::none()
    }

    fn timeline_notice(&mut self, text: String, problem: bool) {
        if let Some(card) = self.w.timeline.as_mut() {
            card.notice = Some((text, problem));
        }
    }

    fn timeline_ui(&mut self, msg: Msg) -> Task<Message> {
        let Some(card) = self.w.timeline.as_mut() else {
            return Task::none();
        };
        if card.update(&msg) {
            return Task::none();
        }
        match msg {
            Msg::Close => {
                self.w.timeline = None;
                Task::none()
            }
            Msg::Refresh => {
                card.notice = None;
                self.timeline_collect()
            }
            Msg::Jump(index) => self.timeline_jump(index),
            Msg::AddToCase => self.timeline_add_to_case(),
            Msg::Export => self.timeline_export(),
            _ => Task::none(),
        }
    }

    /// Goes to the block of row `index`: its window, tab and pane, scrolled to its prompt and
    /// selected. A row of a log only has no block to go to.
    fn timeline_jump(&mut self, index: usize) -> Task<Message> {
        let Some(card) = self.w.timeline.as_ref() else {
            return Task::none();
        };
        let Some(event) = card.events.get(index) else {
            return Task::none();
        };
        let Source::Block { pane, block } = event.source else {
            self.timeline_notice(
                crate::modules::mt("soc", "this-row-is-only-in-the-evidence-log-the").to_owned(),
                false,
            );
            return Task::none();
        };
        let Some(revealed) = self.reveal_pane(pane) else {
            self.timeline_notice(
                crate::modules::mt("soc", "the-pane-of-this-row-is-closed").to_owned(),
                true,
            );
            return Task::none();
        };
        // The card closes: the block is to be seen.
        let found = {
            let pane = self.focused_mut();
            let found = pane.session.scroll_to_block(block);
            if found {
                pane.blocks.selected = Some(block);
            }
            pane.cache.clear();
            found
        };
        let task = self.finish_reveal(revealed);
        self.w.timeline = None;
        if !found {
            self.show_toast(
                crate::modules::mt("soc", "the-block-has-left-the-scrollback").to_owned(),
            );
        }
        task
    }

    /// Adds the ticked rows (or the one at the cursor) to the open case file: the ones it does
    /// not have yet, oldest first, a command with its output (from the pane, or from the log).
    fn timeline_add_to_case(&mut self) -> Task<Message> {
        if self.case.is_none() {
            self.timeline_notice(
                crate::modules::mt("soc", "open-or-create-a-case-first-palette-open").to_owned(),
                true,
            );
            return Task::none();
        }
        let Some(card) = self.w.timeline.as_ref() else {
            return Task::none();
        };
        let chosen: Vec<usize> = card
            .chosen()
            .into_iter()
            .filter(|index| card.in_case.get(*index).copied() != Some(true))
            .collect();
        let events = Arc::clone(&card.events);
        let logs = Arc::clone(&card.logs);
        if chosen.is_empty() {
            self.timeline_notice(
                crate::modules::mt("soc", "the-case-has-these-rows-already").to_owned(),
                false,
            );
            return Task::none();
        }
        let drafts = self.timeline_drafts(&events, &logs, &chosen);
        let count = drafts.len();
        self.timeline_notice(
            crate::modules::mtn("soc", "count-rows-go-into-the-case-file", count),
            false,
        );
        if let Some(card) = self.w.timeline.as_mut() {
            card.ticked.clear();
        }
        self.case_append(drafts)
    }

    /// The case entries of rows `chosen`: a command with its output from the pane (while its
    /// block is there) or from the log, cut to what an entry keeps.
    fn timeline_drafts(&self, events: &[Row], logs: &[PaneLog], chosen: &[usize]) -> Vec<Draft> {
        let max = case::MAX_TEXT - 16;
        chosen
            .iter()
            .filter_map(|index| events.get(*index))
            .map(|event| {
                let (mut output, cut) = match event.source {
                    Source::Block { pane, block } => self
                        .any_pane(pane)
                        .and_then(|pane| pane.session.block_output(block, max))
                        .unwrap_or_default(),
                    Source::Log {
                        log,
                        part: Some(part),
                        ..
                    } if event.kind == timeline::Kind::Logged => logs
                        .get(log)
                        .map(|log| timeline::log_output(&log.log, part, max))
                        .unwrap_or_default(),
                    Source::Log { .. } => (String::new(), false),
                };
                if cut {
                    output += "\n[…]";
                }
                timeline::draft(event, output)
            })
            .collect()
    }

    /// Writes the rows the filter shows into the file the path names, redacted as ticked.
    fn timeline_export(&mut self) -> Task<Message> {
        let home = self.recording_env.home.clone();
        let patterns = self.settings.recording.redact_patterns.clone();
        let Some(card) = self.w.timeline.as_ref() else {
            return Task::none();
        };
        let format = card.format;
        let path = match timeline::export_path(&card.path, home.as_deref(), format) {
            Ok(path) => path,
            Err(error) => {
                self.timeline_notice(tr(error.message()).to_owned(), true);
                return Task::none();
            }
        };
        let rows: Vec<Row> = card
            .shown
            .iter()
            .filter_map(|index| card.events.get(*index).cloned())
            .collect();
        let in_case: Vec<bool> = card
            .shown
            .iter()
            .map(|index| card.in_case.get(*index).copied() == Some(true))
            .collect();
        let options = redact::Options {
            categories: card.redact.iter().copied().collect(),
            custom: redact::compile_custom(&patterns).0,
            ..redact::Options::default()
        };
        let lang = i18n::language();
        self.timeline_work(move || {
            let meta = Meta {
                version: env!("CARGO_PKG_VERSION"),
                language: lang,
                now: clock::now_millis(),
            };
            let shown: Vec<&Row> = rows.iter().collect();
            let rendered = timeline::render(
                &shown,
                &in_case,
                format,
                options,
                &meta,
                &clock::local_offset,
            );
            Event::Exported(
                crate::config::write_new(&path, rendered.text.as_bytes())
                    .map(|()| path.clone())
                    .map_err(|err| {
                        if err.kind() == std::io::ErrorKind::AlreadyExists {
                            crate::modules::mt("soc", "a-file-of-this-name-exists-already-choose")
                                .to_owned()
                        } else {
                            crate::modules::mta(
                                "soc",
                                "the-file-could-not-be-written-error",
                                &[("error", &err.to_string())],
                            )
                        }
                    }),
            )
        })
    }
}

#[cfg(test)]
mod tests;
