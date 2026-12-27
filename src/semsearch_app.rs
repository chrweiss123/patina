// SPDX-License-Identifier: GPL-3.0-or-later
//! The semantic search in the application: a sidebar panel ("Semantic search…" in the palette,
//! or the search button of the AI assistant's panel) that answers questions in plain words over
//! the input history, the evidence logs and the case files (see `semsearch.rs` for the pieces,
//! `search_index.rs` for the index, `docs/semantic-search.md`).
//!
//! Off until `[search] enabled` is on. The embeddings come from an Ollama server on this
//! computer among the AI assistant's approved providers, and every request passes the AI gate
//! (`ai::gate::check_and_prepare`, purpose "embed", which refuses any other provider) through
//! `App::ai_request`, so it is in the AI request log like a chat. The index is brought up to
//! date when the panel opens and with its button: only pieces that are not in it yet are sent,
//! [`BATCH`] at a time. A question is embedded the same way and compared with every vector of
//! the index; the results read their text from the sources again.
//!
//! The index (vectors and pointers, no text) belongs to the whole program; the panel's
//! question and results to each window.

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::present_view::{text, text_input};
use alacritty_terminal::term::TermMode;
use iced::widget::{button, column, container, row, scrollable};
use iced::{Element, Length, Task};

use crate::ai::chat_app::{Event, Route};
use crate::ai::client::Answer;
use crate::ai::gate;
use crate::ai::provider::{is_loopback, Kind as ProviderKind, Provider};
use crate::case_card::{self, Mode};
use crate::comfort_app::Viewed;
use crate::i18n::{count_text, fill, tr};
use crate::icons::Glyph;
use crate::search_index::{self, Entry, Index, Kind};
use crate::semsearch::{self, Folders, Hit, Piece, Plan, Target};
use crate::settings_ai::PageData;
use crate::settings_pages::{button_of, confirm_row, muted, section, setting, switch};
use crate::settings_ui::{Change, Message as UiMessage};
use crate::sidebar::{self, Content};
use crate::theme::{self, dim, ButtonKind};
use crate::{case_app, overlay, recorder, App, Message, Win};

/// Id of the question field.
pub const QUERY_FIELD: &str = "semsearch-query";
/// Pieces embedded per request.
pub const BATCH: usize = 32;
/// Results listed.
pub const MAX_RESULTS: usize = 20;
/// Longest question, in characters.
pub const MAX_QUERY_CHARS: usize = 500;
/// Lines of a result's text shown.
const SNIPPET_LINES: usize = 3;
/// Characters of a result's line shown.
const SNIPPET_CHARS: usize = 120;
/// Model buttons on the settings page.
const MAX_MODEL_BUTTONS: usize = 12;

/// A result of work on a thread, taken once (the messages must compare; this one by identity).
pub struct Reply<T>(Arc<Mutex<Option<T>>>);

impl<T> Reply<T> {
    fn new(value: T) -> Self {
        Reply(Arc::new(Mutex::new(Some(value))))
    }

    fn take(&self) -> Option<T> {
        self.0.lock().ok().and_then(|mut value| value.take())
    }
}

impl<T> Clone for Reply<T> {
    fn clone(&self) -> Self {
        Reply(self.0.clone())
    }
}

impl<T> PartialEq for Reply<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<T> Eq for Reply<T> {}

impl<T> std::fmt::Debug for Reply<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.pad("Reply")
    }
}

/// The palette's entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    /// "Semantic search…": the panel.
    Open,
    /// "Delete search index…": the panel with the question.
    DeleteIndex,
}

/// The evidence log for the viewer: its name, text and the line to start at.
type View = Result<(String, String, usize, bool), String>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// The panel (from the AI assistant's panel).
    Show,
    Query(String),
    Search,
    /// Bring the index up to date.
    Update,
    /// Stop bringing it up to date (what is done so far is kept).
    Cancel,
    /// "Delete search index…" (`true`) or its "Cancel".
    AskDelete(bool),
    ConfirmDelete,
    /// Open the result with this index.
    Open(usize),
    OpenSettings,
    // Answers of the work on threads.
    Loaded(Reply<Result<Option<Index>, String>>),
    Scanned {
        gen: u64,
        plan: Reply<Plan>,
    },
    Embedded {
        gen: u64,
        event: Reply<Event>,
    },
    Saved(Reply<Result<usize, String>>),
    Deleted(Reply<Result<(), String>>),
    /// The question's vector (window's search number `gen`).
    QueryEmbedded {
        gen: u64,
        event: Reply<Event>,
    },
    Resolved {
        gen: u64,
        hits: Reply<Vec<Hit>>,
    },
    Viewed(Reply<View>),
}

/// The settings page's section: its messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsMsg {
    AskDelete(bool),
    ConfirmDelete,
}

/// The settings page's section: the delete question is open.
#[derive(Debug, Default)]
pub struct SettingsState {
    pub confirm_delete: bool,
}

impl SettingsState {
    /// `true`: the application deletes the index.
    pub fn update(&mut self, msg: SettingsMsg) -> bool {
        match msg {
            SettingsMsg::AskDelete(on) => {
                self.confirm_delete = on;
                false
            }
            SettingsMsg::ConfirmDelete => {
                self.confirm_delete = false;
                true
            }
        }
    }
}

/// An update of the index under way.
#[derive(Debug)]
struct Run {
    gen: u64,
    provider: Provider,
    pending: VecDeque<Piece>,
    /// The pieces of the request under way.
    sent: Vec<Piece>,
    total: usize,
    done: usize,
    cancel: Option<Arc<AtomicBool>>,
}

/// The program's part: the index and its update.
#[derive(Debug, Default)]
pub struct Shared {
    /// The index's folder (`None`: no state folder; tests set one).
    pub folder: Option<PathBuf>,
    /// The index as read (`None`: not read yet).
    pub index: Option<Arc<Index>>,
    loading: bool,
    /// Bring the index up to date once it is read.
    update_after_load: bool,
    run: Option<Run>,
    gen: u64,
    /// What the last update or deletion said.
    pub status: Option<String>,
}

impl Shared {
    /// At start: the index lives in the state folder.
    pub fn open(state: Option<&std::path::Path>) -> Shared {
        Shared {
            folder: state.map(search_index::folder),
            ..Shared::default()
        }
    }
}

/// The panel of one window.
#[derive(Debug, Default)]
pub struct Panel {
    pub query: String,
    pub results: Vec<Hit>,
    pub searching: bool,
    /// What the last search said (nothing found, refused).
    pub notice: Option<String>,
    pub confirm_delete: bool,
    gen: u64,
}

fn panel_message(message: Msg) -> Message {
    Message::Sidebar(sidebar::Msg::Search(message))
}

/// May make embeddings: approved, Ollama, on this computer.
pub fn may_embed(provider: &Provider) -> bool {
    provider.is_approved()
        && provider.kind == ProviderKind::Ollama
        && crate::ai::provider::check_url(&provider.url).is_ok_and(|end| is_loopback(&end.host))
}

/// How a result names its source.
fn source_text(hit: &Hit) -> String {
    match hit.kind {
        Kind::History if hit.source.is_empty() => {
            format!("{} · {}", tr("Input history"), tr("this computer"))
        }
        Kind::History => format!("{} · {}", tr("Input history"), hit.source),
        Kind::Evidence => format!("{} · {}", tr("Evidence log"), hit.source),
        Kind::Case => format!("{} · {}", tr("Case file"), hit.source),
    }
}

/// The first lines of a result's text, masked before they are cut.
fn snippet_text(text: &str) -> String {
    let shown = crate::present_view::shown(text);
    shown
        .lines()
        .filter(|line| !line.trim().is_empty())
        .take(SNIPPET_LINES)
        .map(|line| crate::cleantext::one_line_max(line, SNIPPET_CHARS))
        .collect::<Vec<_>>()
        .join("\n")
}

impl App {
    /// The provider that makes the embeddings: the chosen one while it may, else the first.
    fn search_provider(&self) -> Option<Provider> {
        let config = &self.ai.config;
        let chosen = &self.settings.search.provider;
        config
            .provider(chosen)
            .filter(|provider| may_embed(provider))
            .or_else(|| config.providers.iter().find(|provider| may_embed(provider)))
            .map(|provider| Provider {
                model: self.settings.search.model.clone(),
                ..provider.clone()
            })
    }

    /// Where the sources are.
    fn search_folders(&self) -> Folders {
        let evidence =
            recorder::resolve_folder(&self.settings.recording.folder, &self.recording_env).0;
        Folders {
            cases: evidence.as_deref().map(crate::case::store::folder),
            evidence,
        }
    }

    /// The input history as the scan gets it.
    fn search_history(&self) -> semsearch::History {
        self.editor_history
            .hosts()
            .into_iter()
            .map(|(host, _)| {
                let entries = self.editor_history.entries(&host).cloned().collect();
                (host, entries)
            })
            .collect()
    }

    /// Why the search cannot be used now, if it cannot.
    fn search_unusable(&self) -> Option<String> {
        if !self.settings.search.enabled {
            return Some(
                tr("The semantic search is off. Switch it on in Settings → AI assistant.")
                    .to_owned(),
            );
        }
        if self.search_provider().is_none() {
            return Some(
                tr("No approved Ollama server on this computer: add one in Settings → AI assistant.")
                    .to_owned(),
            );
        }
        None
    }

    fn search_route(&self, wrap: impl Fn(Reply<Event>) -> Msg + Send + Sync + 'static) -> Route {
        let key = self.w.key;
        Arc::new(move |event| Message::For(key, Box::new(panel_message(wrap(Reply::new(event))))))
    }

    /// Runs `work` on a thread; its answer comes back to this window.
    fn search_work<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> T + Send + 'static,
        wrap: impl FnOnce(Reply<T>) -> Msg + Send + 'static,
    ) -> Task<Message> {
        let key = self.w.key;
        self.ai_job(Box::new(move |emit| {
            let message = wrap(Reply::new(work()));
            emit(Message::For(key, Box::new(panel_message(message))));
        }))
    }

    // ---------------------------------------------------------------------------------------
    // Entry points
    // ---------------------------------------------------------------------------------------

    /// The panel opened: the keys go to the question, the index is read and brought up to date.
    pub(crate) fn search_opened(&mut self) -> Task<Message> {
        let focus = iced::widget::operation::focus(iced::widget::Id::from(QUERY_FIELD));
        if !self.settings.search.enabled {
            return focus;
        }
        Task::batch([focus, self.search_update()])
    }

    /// Shows the panel (without closing it when it is open).
    fn search_show(&mut self) -> Task<Message> {
        if self.w.sidebar.shows(sidebar::Panel::Search) {
            self.w.sidebar.focused = true;
            self.w.input_line_focused = false;
            return iced::widget::operation::focus(iced::widget::Id::from(QUERY_FIELD));
        }
        self.toggle_sidebar(sidebar::Panel::Search)
    }

    /// A palette entry.
    pub(crate) fn search_command(&mut self, cmd: Cmd) -> Task<Message> {
        let task = self.search_show();
        if cmd == Cmd::DeleteIndex {
            self.w.search.confirm_delete = true;
        }
        task
    }

    pub(crate) fn search_message(&mut self, message: Msg) -> Task<Message> {
        match message {
            Msg::Show => return self.search_show(),
            Msg::Query(query) => {
                self.w.search.query = query.chars().take(MAX_QUERY_CHARS).collect();
            }
            Msg::Search => return self.search_start(),
            Msg::Update => return self.search_update(),
            Msg::Cancel => return self.search_stop(None),
            Msg::AskDelete(on) => self.w.search.confirm_delete = on,
            Msg::ConfirmDelete => {
                self.w.search.confirm_delete = false;
                return self.search_delete_index();
            }
            Msg::Open(index) => return self.search_open(index),
            Msg::OpenSettings => {
                self.open_settings();
                return self.settings_message(crate::settings_ui::Message::Select(
                    crate::settings_ui::Category::Ai,
                ));
            }
            Msg::Loaded(reply) => {
                if let Some(result) = reply.take() {
                    return self.search_loaded(result);
                }
            }
            Msg::Scanned { gen, plan } => {
                if let Some(plan) = plan.take() {
                    return self.search_scanned(gen, plan);
                }
            }
            Msg::Embedded { gen, event } => {
                if let Some(event) = event.take() {
                    return self.search_embedded(gen, event);
                }
            }
            Msg::Saved(reply) => {
                if let Some(result) = reply.take() {
                    self.semsearch.status = Some(match result {
                        Ok(count) => count_text(
                            count,
                            "The index is up to date: 1 piece.",
                            "The index is up to date: {count} pieces.",
                        ),
                        Err(reason) => fill(
                            tr("The search index could not be saved: {reason}"),
                            &[("reason", &reason)],
                        ),
                    });
                }
            }
            Msg::Deleted(reply) => {
                if let Some(result) = reply.take() {
                    self.semsearch.status = Some(match result {
                        Ok(()) => tr("The search index is deleted.").to_owned(),
                        Err(reason) => fill(
                            tr("The search index could not be deleted: {reason}"),
                            &[("reason", &reason)],
                        ),
                    });
                }
            }
            Msg::QueryEmbedded { gen, event } => {
                if let Some(event) = event.take() {
                    return self.search_query_embedded(gen, event);
                }
            }
            Msg::Resolved { gen, hits } => {
                let panel = &mut self.w.search;
                if gen == panel.gen {
                    if let Some(hits) = hits.take() {
                        panel.searching = false;
                        panel.notice = hits.is_empty().then(|| tr("Nothing found.").to_owned());
                        panel.results = hits;
                    }
                }
            }
            Msg::Viewed(reply) => {
                if let Some(result) = reply.take() {
                    self.search_viewed(result);
                }
            }
        }
        Task::none()
    }

    // ---------------------------------------------------------------------------------------
    // The index
    // ---------------------------------------------------------------------------------------

    /// Reads the index (once) on a thread.
    fn search_load(&mut self) -> Task<Message> {
        if self.semsearch.index.is_some() || self.semsearch.loading {
            return Task::none();
        }
        let Some(folder) = self.semsearch.folder.clone() else {
            self.semsearch.index = Some(Arc::new(Index::new(&self.settings.search.model)));
            return Task::none();
        };
        self.semsearch.loading = true;
        self.search_work(
            move || search_index::load(&folder).map_err(|err| err.to_string()),
            Msg::Loaded,
        )
    }

    fn search_loaded(&mut self, result: Result<Option<Index>, String>) -> Task<Message> {
        self.semsearch.loading = false;
        let index = match result {
            Ok(index) => index,
            Err(reason) => {
                // A broken index is built again; the old one is replaced when it is saved.
                log::warn!("the search index could not be read: {reason}");
                None
            }
        };
        self.semsearch.index = Some(Arc::new(
            index.unwrap_or_else(|| Index::new(&self.settings.search.model)),
        ));
        if std::mem::take(&mut self.semsearch.update_after_load) {
            return self.search_update();
        }
        Task::none()
    }

    /// Brings the index up to date: the sources are compared with it on a thread.
    fn search_update(&mut self) -> Task<Message> {
        if self.semsearch.run.is_some() {
            return Task::none();
        }
        if let Some(why) = self.search_unusable() {
            self.semsearch.status = Some(why);
            return Task::none();
        }
        let model = self.settings.search.model.clone();
        let Some(index) = self.semsearch.index.as_mut() else {
            self.semsearch.update_after_load = true;
            return self.search_load();
        };
        // Vectors of another model do not compare with the new one's.
        if index.model != model {
            *index = Arc::new(Index::new(&model));
        }
        let known = index.sources.clone();
        let indexed = index.keys();
        let history = self.search_history();
        let folders = self.search_folders();
        self.semsearch.gen += 1;
        let gen = self.semsearch.gen;
        self.semsearch.status = Some(tr("Looking for new pieces…").to_owned());
        self.search_work(
            move || semsearch::scan(&known, &indexed, &history, &folders),
            move |plan| Msg::Scanned { gen, plan },
        )
    }

    fn search_scanned(&mut self, gen: u64, plan: Plan) -> Task<Message> {
        if gen != self.semsearch.gen || self.semsearch.run.is_some() {
            return Task::none();
        }
        let Some(provider) = self.search_provider() else {
            return Task::none();
        };
        let Some(index) = self.semsearch.index.as_mut() else {
            return Task::none();
        };
        let index = Arc::make_mut(index);
        let before = index.len();
        index.retain(|entry| plan.keep.contains(entry));
        index.sources = plan.sources;
        let room = index.max_entries().saturating_sub(index.len());
        let mut pending = plan.new;
        pending.truncate(room);
        if pending.is_empty() {
            if index.len() != before || plan.left > 0 {
                return self.search_save();
            }
            self.semsearch.status = Some(count_text(
                index.len(),
                "The index is up to date: 1 piece.",
                "The index is up to date: {count} pieces.",
            ));
            return Task::none();
        }
        let total = pending.len();
        self.semsearch.run = Some(Run {
            gen,
            provider,
            pending: pending.into(),
            sent: Vec::new(),
            total,
            done: 0,
            cancel: None,
        });
        self.search_next_batch()
    }

    /// Sends the next pieces, or saves the index when none are left.
    fn search_next_batch(&mut self) -> Task<Message> {
        if !self.settings.search.enabled {
            return self.search_stop(None);
        }
        let Some(run) = self.semsearch.run.as_mut() else {
            return Task::none();
        };
        if run.pending.is_empty() {
            self.semsearch.run = None;
            return self.search_save();
        }
        let count = run.pending.len().min(BATCH);
        run.sent = run.pending.drain(..count).collect();
        let texts = run.sent.iter().map(|piece| piece.text.clone()).collect();
        let request = gate::Request::embed(run.provider.clone(), texts);
        let gen = run.gen;
        let route = self.search_route(move |event| Msg::Embedded { gen, event });
        match self.ai_request(request, route) {
            Ok((task, cancel)) => {
                if let Some(run) = self.semsearch.run.as_mut() {
                    run.cancel = Some(cancel);
                }
                task
            }
            Err(refused) => self.search_stop(Some(refused.message())),
        }
    }

    fn search_embedded(&mut self, gen: u64, event: Event) -> Task<Message> {
        let Some(run) = self.semsearch.run.as_mut().filter(|run| run.gen == gen) else {
            return Task::none();
        };
        let vectors = match event {
            Event::Text(_) => return Task::none(),
            Event::Finished(Ok(Answer::Embeddings(vectors))) if vectors.len() == run.sent.len() => {
                vectors
            }
            Event::Finished(Ok(_)) => {
                return self.search_stop(Some(
                    tr("The AI provider's answer could not be read.").to_owned(),
                ))
            }
            Event::Finished(Err(error)) => return self.search_stop(Some(error.message())),
        };
        let sent = std::mem::take(&mut run.sent);
        run.done += sent.len();
        let (done, total) = (run.done, run.total);
        if let Some(index) = self.semsearch.index.as_mut() {
            let index = Arc::make_mut(index);
            for (piece, vector) in sent.into_iter().zip(vectors) {
                index.push(piece.entry, &vector);
            }
        }
        self.semsearch.status = Some(fill(
            tr("Indexing… {done} of {total}"),
            &[("done", &done.to_string()), ("total", &total.to_string())],
        ));
        self.search_next_batch()
    }

    /// Ends the update under way (`why`: it failed); what is indexed so far is saved.
    fn search_stop(&mut self, why: Option<String>) -> Task<Message> {
        let Some(mut run) = self.semsearch.run.take() else {
            return Task::none();
        };
        if let Some(cancel) = run.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        // A file whose pieces are not all indexed is read again next time.
        let missing: HashSet<(Kind, String)> = run
            .pending
            .iter()
            .chain(&run.sent)
            .map(|piece| (piece.entry.kind, piece.entry.source.clone()))
            .collect();
        if let Some(index) = self.semsearch.index.as_mut() {
            Arc::make_mut(index)
                .sources
                .retain(|source| !missing.contains(&(source.kind, source.name.clone())));
        }
        let task = self.search_save();
        if let Some(why) = why {
            self.semsearch.status = Some(why);
        }
        task
    }

    /// Writes the index on a thread.
    fn search_save(&mut self) -> Task<Message> {
        let Some(index) = self.semsearch.index.clone() else {
            return Task::none();
        };
        let count = index.len();
        let Some(folder) = self.semsearch.folder.clone() else {
            self.semsearch.status = Some(count_text(
                count,
                "The index is up to date: 1 piece.",
                "The index is up to date: {count} pieces.",
            ));
            return Task::none();
        };
        self.search_work(
            move || {
                search_index::save(&folder, &index)
                    .map(|()| count)
                    .map_err(|err| err.to_string())
            },
            Msg::Saved,
        )
    }

    /// Deletes the index (files and memory); an update under way stops first.
    pub(crate) fn search_delete_index(&mut self) -> Task<Message> {
        if let Some(mut run) = self.semsearch.run.take() {
            if let Some(cancel) = run.cancel.take() {
                cancel.store(true, Ordering::Relaxed);
            }
        }
        self.semsearch.gen += 1;
        self.semsearch.index = Some(Arc::new(Index::new(&self.settings.search.model)));
        for win in self.windows_mut() {
            win.search.results.clear();
        }
        let Some(folder) = self.semsearch.folder.clone() else {
            self.semsearch.status = Some(tr("The search index is deleted.").to_owned());
            return Task::none();
        };
        log::info!("search index deleted");
        self.search_work(
            move || search_index::delete(&folder).map_err(|err| err.to_string()),
            Msg::Deleted,
        )
    }

    // ---------------------------------------------------------------------------------------
    // Searching
    // ---------------------------------------------------------------------------------------

    fn search_start(&mut self) -> Task<Message> {
        let query = self.w.search.query.trim().to_owned();
        if query.is_empty() {
            return Task::none();
        }
        if let Some(why) = self.search_unusable() {
            self.w.search.notice = Some(why);
            return Task::none();
        }
        let Some(provider) = self.search_provider() else {
            return Task::none();
        };
        if self
            .semsearch
            .index
            .as_ref()
            .is_none_or(|index| index.is_empty())
        {
            self.w.search.notice =
                Some(tr("The index is empty: bring it up to date first.").to_owned());
            return self.search_update();
        }
        let gen = self.w.search.gen + 1;
        let route = self.search_route(move |event| Msg::QueryEmbedded { gen, event });
        match self.ai_request(gate::Request::embed(provider, vec![query]), route) {
            Ok((task, _)) => {
                let panel = &mut self.w.search;
                panel.gen = gen;
                panel.searching = true;
                panel.notice = None;
                task
            }
            Err(refused) => {
                self.w.search.notice = Some(refused.message());
                Task::none()
            }
        }
    }

    fn search_query_embedded(&mut self, gen: u64, event: Event) -> Task<Message> {
        if gen != self.w.search.gen {
            return Task::none();
        }
        let vector = match event {
            Event::Text(_) => return Task::none(),
            Event::Finished(Ok(Answer::Embeddings(mut vectors))) if vectors.len() == 1 => {
                vectors.remove(0)
            }
            Event::Finished(Ok(_)) => {
                self.w.search.searching = false;
                self.w.search.notice =
                    Some(tr("The AI provider's answer could not be read.").to_owned());
                return Task::none();
            }
            Event::Finished(Err(error)) => {
                self.w.search.searching = false;
                self.w.search.notice = Some(error.message());
                return Task::none();
            }
        };
        let found: Vec<(Entry, f32)> = self
            .semsearch
            .index
            .as_ref()
            .map(|index| {
                index
                    .search(&vector, MAX_RESULTS)
                    .into_iter()
                    .map(|(at, score)| (index.entries[at].clone(), score))
                    .collect()
            })
            .unwrap_or_default();
        if found.is_empty() {
            self.w.search.searching = false;
            self.w.search.notice = Some(
                tr("The question's vector does not fit the index; bring the index up to date.")
                    .to_owned(),
            );
            return Task::none();
        }
        let history = self.search_history();
        let folders = self.search_folders();
        self.search_work(
            move || semsearch::resolve(&found, &history, &folders),
            move |hits| Msg::Resolved { gen, hits },
        )
    }

    /// Opens result `index`: a command into the input, a log in a viewer, a case on its card.
    fn search_open(&mut self, index: usize) -> Task<Message> {
        let Some(hit) = self.w.search.results.get(index) else {
            return Task::none();
        };
        match hit.target.clone() {
            Target::History(command) => {
                // Lines a shell without bracketed paste would run one by one never go there.
                let safe = !command.contains('\n')
                    || self.active_editor().is_some()
                    || self
                        .focused()
                        .session
                        .mode()
                        .contains(TermMode::BRACKETED_PASTE);
                if !safe {
                    self.show_toast(
                        tr("This command has several lines and the shell would run them at once; turn on the input editor first.")
                            .to_owned(),
                    );
                    return Task::none();
                }
                self.w.sidebar.focused = false;
                self.snippet_send(command, false, None)
            }
            Target::Evidence { path, record } => self.search_work(
                move || {
                    let name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    semsearch::evidence_view(&path, record)
                        .map(|(text, line, cut)| (name, text, line, cut))
                        .map_err(|err| crate::reason_text(&recorder::reason_of(&err)))
                },
                Msg::Viewed,
            ),
            Target::Case { path, seq } => {
                let open = self.case.as_ref().is_some_and(|case| case.path == path);
                let mode = if open { Mode::Case } else { Mode::List };
                let task = self.open_case_card(Some(mode));
                if let Some(card) = self.w.case_card.as_mut() {
                    card.focus_entry = Some(seq);
                }
                let then = if open {
                    self.case_scroll_to_entry()
                } else {
                    self.case_event(case_app::Event::Ui(case_card::Msg::Open(path)))
                };
                Task::batch([task, then])
            }
        }
    }

    fn search_viewed(&mut self, result: View) {
        match result {
            Ok((name, text, line, cut)) => {
                if cut {
                    self.add_notice(
                        tr("The log is larger than 64 MB; only the first 64 MB are used.")
                            .to_owned(),
                    );
                }
                let near = self.focused().id;
                let title = fill(tr("Log: {name}"), &[("name", &name)]);
                if self.open_text_in_pane(near, &title, &text, Viewed::Log, Some(line)) {
                    log::info!("evidence log of a search result opened in a new pane");
                }
            }
            Err(reason) => self.add_notice(fill(
                tr("Could not read the log: {reason}."),
                &[("reason", &reason)],
            )),
        }
    }

    // ---------------------------------------------------------------------------------------
    // The panel
    // ---------------------------------------------------------------------------------------

    /// The panel's keys while the sidebar has the keyboard (none of its own).
    pub(crate) fn semsearch_key(
        &mut self,
        key: &iced::keyboard::Key,
        _modifiers: iced::keyboard::Modifiers,
    ) -> Option<Task<Message>> {
        use iced::keyboard::key::Named;
        use iced::keyboard::Key;
        if matches!(key, Key::Named(Named::Escape)) && self.w.search.confirm_delete {
            self.w.search.confirm_delete = false;
            return Some(Task::none());
        }
        None
    }

    /// What the sidebar shows for the semantic search.
    pub(crate) fn search_panel<'a>(&'a self, win: &'a Win) -> Content<'a> {
        let running = self.semsearch.run.is_some();
        let mut buttons = Vec::new();
        if !running && self.settings.search.enabled {
            buttons.push(sidebar::header_button(
                Glyph::Clock,
                tr("Update search index"),
                panel_message(Msg::Update),
            ));
        }
        buttons.push(sidebar::header_button(
            Glyph::Gear,
            tr("AI settings"),
            panel_message(Msg::OpenSettings),
        ));
        Content {
            title: tr("Semantic search").to_owned(),
            buttons,
            body: self.search_body(&win.search),
            hint: tr("Enter search · Esc terminal").to_owned(),
        }
    }

    fn search_body<'a>(&'a self, panel: &'a Panel) -> Element<'a, Message> {
        let t = theme::tokens();
        let mut top: Vec<Element<'a, Message>> = Vec::new();
        if let Some(why) = self.search_unusable() {
            top.push(overlay::hint(why));
            top.push(overlay::compact_action(
                tr("Open AI settings"),
                ButtonKind::Secondary,
                Some(panel_message(Msg::OpenSettings)),
            ));
        }
        let input = text_input(tr("Ask in plain words…"), &panel.query)
            .id(iced::widget::Id::from(QUERY_FIELD))
            .on_input(|value| panel_message(Msg::Query(value)))
            .on_submit(panel_message(Msg::Search))
            .size(dim::font_ui())
            .padding(dim::scaled(8.0))
            .width(Length::Fill)
            .style(overlay::input_style(dim::radius_button()));
        top.push(input.into());
        if let Some(run) = &self.semsearch.run {
            top.push(
                row![
                    container(overlay::hint(fill(
                        tr("Indexing… {done} of {total}"),
                        &[
                            ("done", &run.done.to_string()),
                            ("total", &run.total.to_string())
                        ],
                    )))
                    .width(Length::Fill),
                    overlay::compact_action(
                        tr("Cancel"),
                        ButtonKind::Secondary,
                        Some(panel_message(Msg::Cancel)),
                    ),
                ]
                .spacing(dim::space_xs())
                .align_y(iced::Alignment::Center)
                .into(),
            );
        } else if let Some(status) = &self.semsearch.status {
            top.push(overlay::hint(status.clone()));
        }
        if panel.searching {
            top.push(overlay::hint(tr("Searching…")));
        }
        if let Some(notice) = &panel.notice {
            top.push(overlay::hint_colored(notice.clone(), t.copper_text));
        }
        let mut rows: Vec<Element<'a, Message>> = Vec::new();
        for (index, hit) in panel.results.iter().enumerate() {
            rows.push(result_row(index, hit));
        }
        let results = scrollable(column(rows).spacing(dim::space_xs()))
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style)
            .height(Length::Fill);
        let bottom: Element<'a, Message> = if panel.confirm_delete {
            column![
                overlay::hint(tr(
                    "Delete the search index? The sources stay; the index is built again when it is brought up to date."
                )),
                row![
                    overlay::compact_action(
                        tr("Cancel"),
                        ButtonKind::Secondary,
                        Some(panel_message(Msg::AskDelete(false))),
                    ),
                    overlay::compact_action(
                        tr("Delete"),
                        ButtonKind::Danger,
                        Some(panel_message(Msg::ConfirmDelete)),
                    ),
                ]
                .spacing(dim::space_xs()),
            ]
            .spacing(dim::space_xs())
            .into()
        } else {
            overlay::compact_action(
                tr("Delete search index…"),
                ButtonKind::Ghost,
                Some(panel_message(Msg::AskDelete(true))),
            )
        };
        column![column(top).spacing(dim::space_s()), results, bottom]
            .spacing(dim::space_s())
            .into()
    }
}

/// One result: where from and when, and the first lines of its text.
fn result_row(index: usize, hit: &Hit) -> Element<'_, Message> {
    let t = theme::tokens();
    let head = row![
        text(source_text(hit))
            .size(dim::font_small())
            .font(crate::fonts::UI_SEMIBOLD)
            .wrapping(text::Wrapping::None)
            .width(Length::Fill),
        text(case_card::utc_text(hit.at))
            .size(dim::font_small())
            .color(t.text_tertiary),
    ]
    .spacing(dim::space_s());
    let body = column![
        head,
        text(snippet_text(&hit.text))
            .size(dim::font_small())
            .font(crate::fonts::TERMINAL_FONT)
            .color(t.text_weak),
    ]
    .spacing(dim::space_xxs());
    button(body)
        .on_press(panel_message(Msg::Open(index)))
        .width(Length::Fill)
        .padding([dim::space_xs(), dim::space_m()])
        .style(overlay::row_style(false, dim::radius_button()))
        .into()
}

/// The "Semantic search" section of the AI assistant's settings page.
pub fn settings_view<'a>(
    state: &'a SettingsState,
    data: &'a PageData,
    settings: &'a crate::config::Settings,
) -> Element<'a, UiMessage> {
    let search = &settings.search;
    let mut rows = vec![setting(
        tr("Semantic search").to_owned(),
        Some(
            tr("Search the input history, evidence logs and case files with questions in plain words. Embeddings only come from an Ollama server on this computer; the index holds vectors and pointers, no text.")
                .to_owned(),
        ),
        switch(search.enabled, Change::SearchEnabled),
    )];
    let eligible: Vec<&Provider> = data
        .config
        .providers
        .iter()
        .filter(|provider| may_embed(provider))
        .collect();
    if eligible.is_empty() {
        rows.push(muted(
            tr("No approved Ollama server on this computer: add one in Settings → AI assistant.")
                .to_owned(),
        ));
    }
    let chosen = eligible
        .iter()
        .find(|provider| provider.id == search.provider)
        .or(eligible.first())
        .map(|provider| provider.id.clone());
    if eligible.len() > 1 {
        let buttons = eligible.iter().map(|provider| {
            let kind = if chosen.as_deref() == Some(provider.id.as_str()) {
                ButtonKind::Primary
            } else {
                ButtonKind::Secondary
            };
            button_of(
                &provider.name,
                kind,
                Some(UiMessage::Set(Change::SearchProvider(provider.id.clone()))),
            )
        });
        rows.push(setting(
            tr("Embeddings from").to_owned(),
            None,
            row(buttons).spacing(dim::space_xs()).into(),
        ));
    }
    // The current model, the default, and the embedding models the provider listed.
    let mut models = vec![search.model.clone()];
    models.push(crate::config::DEFAULT_SEARCH_MODEL.to_owned());
    if let Some(Ok(listed)) = chosen.as_ref().and_then(|id| data.models.get(id)) {
        models.extend(listed.iter().filter(|name| name.contains("embed")).cloned());
    }
    let mut seen = HashSet::new();
    models.retain(|model| seen.insert(model.clone()));
    models.truncate(MAX_MODEL_BUTTONS);
    let buttons = models.into_iter().map(|model| {
        let kind = if model == search.model {
            ButtonKind::Primary
        } else {
            ButtonKind::Secondary
        };
        button_of(
            &model.clone(),
            kind,
            Some(UiMessage::Set(Change::SearchModel(model))),
        )
    });
    rows.push(setting(
        tr("Embedding model").to_owned(),
        Some(
            tr("Embedding models the provider listed (List models above). Another model builds the index again.")
                .to_owned(),
        ),
        iced::widget::Row::with_children(buttons)
            .spacing(dim::space_xs())
            .wrap()
            .into(),
    ));
    rows.push(if state.confirm_delete {
        confirm_row(
            tr("Delete the search index?"),
            UiMessage::Search(SettingsMsg::AskDelete(false)),
            tr("Delete"),
            UiMessage::Search(SettingsMsg::ConfirmDelete),
        )
    } else {
        setting(
            tr("Search index").to_owned(),
            Some(
                tr("Kept in the state folder (mode 600). The sources are not changed.").to_owned(),
            ),
            button_of(
                tr("Delete search index…"),
                ButtonKind::Secondary,
                Some(UiMessage::Search(SettingsMsg::AskDelete(true))),
            ),
        )
    });
    section(Some(tr("Semantic search")), rows)
}

#[cfg(test)]
mod tests;
