// SPDX-License-Identifier: GPL-3.0-or-later
//! The AI chat: a panel of the sidebar (see `sidebar.rs`), the "AI mode" indicator of the panes,
//! and the application's side of the AI assistant (requests, keys, the settings page).
//!
//! The panel asks about what the user attaches with its buttons (the focused pane's last lines,
//! its selected or newest command block, its selection), or from the block menu ("Ask AI about
//! this block"), the selection's context menu and the palette. Attachments show in the panel
//! before they are sent and can be removed. Commands in an answer get a button "Put into input":
//! the command goes into the focused pane's input line (or its input editor) the way a snippet
//! does, never with Enter. A command of several lines only goes where it cannot run by itself
//! (the input editor, or a shell with bracketed paste).
//!
//! Requests run on a thread each ([`App::ai_request`]); their answers come back as messages of
//! the window that asked. Every request passes `gate::check_and_prepare` first and is written
//! to the request log.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::present_view::{text, text_input};
use alacritty_terminal::term::TermMode;
use iced::widget::{column, container, pick_list, row, scrollable, stack};
use iced::{Element, Length, Task};

use super::client::{self, AiError, Answer};
use super::context::{self, Attachment, Source, Turn, TurnState};
use super::gate::{self, Refused};
use super::log;
use super::provider::Provider;
use super::{extract, keys};
use crate::i18n::tr;
use crate::icons::Glyph;
use crate::menu::BlockRef;
use crate::modules::ai::settings::{PageData, Request as PageRequest};
use crate::overlay;
use crate::plugin::secret::{SecretError, SecretStore, Token, TokenState};
use crate::session::PaneId;
use crate::sidebar::{self, Content};
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::{fonts, App, Message, Win};

/// Id of the question field.
pub const QUESTION_FIELD: &str = "ai-question";
/// Id of the scrollable of the conversation.
const SCROLL: &str = "ai-scroll";
/// How often streamed text is passed on to the window.
const TEXT_EVERY: Duration = Duration::from_millis(60);

/// A request's work on a thread; what it produces are messages for the application.
pub type Job = Box<dyn FnOnce(&mut dyn FnMut(Message)) + Send>;

/// What a request reports, through the route its starter gave ([`App::ai_request`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// More text of the answer.
    Text(String),
    /// The request ended.
    Finished(Result<Answer, AiError>),
}

/// Turns a request's events into messages of the one who started it.
pub type Route = Arc<dyn Fn(Event) -> Message + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// "Attach output": the focused pane's last lines.
    AttachOutput,
    /// "Attach block": the focused pane's selected (else newest) command block.
    AttachBlock,
    /// "Attach selection": the focused pane's selection.
    AttachSelection,
    /// Remove the waiting attachment with this index.
    Detach(usize),
    Question(String),
    Send,
    /// Stop the request under way.
    Cancel,
    /// Forget the conversation (the panes stop being AI active).
    NewChat,
    /// The provider with this id answers from now on.
    Provider(String),
    /// Put command `command` of the answer of turn `turn` into the focused pane's input.
    PutIntoInput {
        turn: usize,
        command: usize,
    },
    /// The request log instead of the chat, or back.
    ShowLog(bool),
    OpenSettings,
    /// "Ask AI about this block" (block menu, palette).
    AskBlock(BlockRef),
    /// "Ask AI about the selection" (context menu).
    AskSelection(PaneId),
    /// An event of the window's chat request number `gen`.
    Chat {
        gen: u64,
        event: Event,
    },
    /// An answer for the settings page (work on a thread).
    Page(Reply),
    /// "AI level for this pane…" (context menu): the panel with this pane's level.
    ChooseLevel(PaneId),
    /// Give the pane its own level (a position among the level names; `None`: none).
    PaneLevel(PaneId, Option<usize>),
}

/// An answer for the settings page, taken once.
pub type Reply = crate::modules::files::app::Reply<PageEvent>;

/// What the work for the settings page answers.
pub enum PageEvent {
    /// What the keyring said, read after `changes` key changes were asked for.
    KeyStates {
        changes: u64,
        states: Vec<(String, Result<TokenState, SecretError>)>,
    },
    /// A key was saved or removed.
    KeyChanged {
        provider: String,
        result: Result<(), SecretError>,
    },
    Models {
        provider: String,
        result: Result<Vec<String>, String>,
    },
}

/// The chat of one window.
#[derive(Default)]
pub struct State {
    pub chat: context::Conversation,
    pub question: String,
    /// The provider chosen in the panel (`None`: the first approved one).
    pub provider: Option<String>,
    /// The request log is shown instead of the chat.
    pub show_log: bool,
    /// A short note (nothing to attach, refused).
    pub notice: Option<String>,
    /// The provider of the conversation's last question, for the indicator (`name/model`).
    pub used: Option<String>,
    /// The pane whose level the panel offers (from its context menu; else the focused one).
    pub level_pane: Option<PaneId>,
    /// The number of the request under way; answers of older ones are dropped.
    gen: u64,
    cancel: Option<Arc<AtomicBool>>,
}

/// A provider in the panel's list.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Choice {
    id: String,
    label: String,
}

impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The list draws its own text, not a widget of `present_view`.
        f.write_str(&crate::present_view::shown(&self.label))
    }
}

fn panel_message(message: Msg) -> Message {
    Message::Sidebar(sidebar::Msg::Ai(message))
}

/// Feeds `text` to `on_text` no more often than [`TEXT_EVERY`] (the rest at the end).
struct Batcher {
    pending: String,
    last: Instant,
}

impl Batcher {
    fn push(&mut self, piece: &str, emit: &mut dyn FnMut(String)) {
        self.pending.push_str(piece);
        if self.last.elapsed() >= TEXT_EVERY {
            self.flush(emit);
        }
    }

    fn flush(&mut self, emit: &mut dyn FnMut(String)) {
        if !self.pending.is_empty() {
            emit(std::mem::take(&mut self.pending));
        }
        self.last = Instant::now();
    }
}

impl App {
    // ---------------------------------------------------------------------------------------
    // Requests (the API for every feature that asks a provider)
    // ---------------------------------------------------------------------------------------

    /// Whether the module is on. Off, nothing is sent: the gate refuses (as the policy would),
    /// the commands are gone and the answers still on their way are dropped.
    pub(crate) fn ai_enabled(&self) -> bool {
        self.modules.is_enabled(super::ID)
    }

    /// The gate's context: the policy and the settings as they are now.
    pub(crate) fn ai_gate_context(&self) -> gate::Context<'_> {
        gate::Context {
            policy_allows: crate::rights_app::ai_allowed() && self.ai_enabled(),
            agent_allowed: crate::rights_app::ai_agent_allowed(),
            config: &self.ai.config,
            rules: self.ai_rules(),
        }
    }

    /// Adds `entry` to the request log.
    pub(crate) fn ai_log_request(&mut self, entry: log::Entry) {
        if let Ok(mut log) = self.ai.log.lock() {
            log.push(entry);
        }
    }

    /// Sends `request` (after the gate) on a thread: the key comes from the keyring there, the
    /// answer streams back through `route`, the request log gets its line when it ends. A
    /// refused request is logged as refused and nothing is sent. Returns the task that delivers
    /// the events and the flag that cancels the request.
    pub(crate) fn ai_request(
        &mut self,
        request: gate::Request,
        route: Route,
    ) -> Result<(Task<Message>, Arc<AtomicBool>), Refused> {
        self.ai_request_counted(request, route)
            .map(|(task, cancel, _)| (task, cancel))
    }

    /// [`App::ai_request`], and how many places redaction replaced in what is sent.
    pub(crate) fn ai_request_counted(
        &mut self,
        request: gate::Request,
        route: Route,
    ) -> Result<(Task<Message>, Arc<AtomicBool>, usize), Refused> {
        let context = self.ai_gate_context();
        let base = log::Entry {
            at: crate::clock::now_secs(),
            provider: request.provider.name.clone(),
            model: request.provider.model.clone(),
            level: gate::level_of(&context, &request).unwrap_or_else(|| "-".to_owned()),
            purpose: request.purpose.id().to_owned(),
            sent: 0,
            received: 0,
            outcome: "refused".to_owned(),
        };
        let checked = gate::check_and_prepare(&context, request);
        let approved = match checked {
            Ok(approved) => approved,
            Err(refused) => {
                self.ai_log_request(base);
                return Err(refused);
            }
        };
        let redacted = approved.redacted();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let store = self.ai.store();
        let log = self.ai.log.clone();
        let task = self.ai_job(Box::new(move |emit| {
            let provider = &approved.request().provider;
            let key = match keys::get(store.as_ref(), &provider.id, &provider.url) {
                Ok(key) => key,
                // No keyring: no key (a local server needs none).
                Err(SecretError::Unavailable) => None,
                Err(error) => {
                    let mut entry = base;
                    entry.outcome = "keyring".to_owned();
                    if let Ok(mut log) = log.lock() {
                        log.push(entry);
                    }
                    emit(route(Event::Finished(Err(AiError::Other(error.message())))));
                    return;
                }
            };
            let mut batcher = Batcher {
                pending: String::new(),
                last: Instant::now(),
            };
            let mut send_text = |piece: String| emit(route(Event::Text(piece)));
            let exchange = client::execute(&approved, key.as_ref(), &flag, &mut |piece| {
                batcher.push(piece, &mut send_text);
            });
            batcher.flush(&mut send_text);
            let mut entry = base;
            entry.sent = exchange.sent;
            entry.received = exchange.received;
            entry.outcome = match &exchange.result {
                Ok(_) => "ok".to_owned(),
                Err(error) => error.id().to_owned(),
            };
            if let Ok(mut log) = log.lock() {
                log.push(entry);
            }
            emit(route(Event::Finished(exchange.result)));
        }));
        Ok((task, cancel, redacted))
    }

    /// Runs `job` on a thread; its messages come back as they are produced.
    #[cfg(not(test))]
    pub(crate) fn ai_job(&mut self, job: Job) -> Task<Message> {
        let (sender, receiver) = iced::futures::channel::mpsc::unbounded();
        std::thread::spawn(move || {
            job(&mut |message| {
                let _ = sender.unbounded_send(message);
            });
        });
        Task::run(receiver, |message| message)
    }

    /// Tests: the job waits for the test to run it.
    #[cfg(test)]
    pub(crate) fn ai_job(&mut self, job: Job) -> Task<Message> {
        self.ai.jobs.push(job);
        Task::none()
    }

    /// The provider that answers in the window's chat: the chosen one while it is approved,
    /// else the first approved one.
    pub(crate) fn ai_provider(&self, state: &State) -> Option<&Provider> {
        let config = &self.ai.config;
        state
            .provider
            .as_deref()
            .and_then(|id| config.provider(id))
            .filter(|provider| provider.is_approved())
            .or_else(|| config.approved().next())
    }

    // ---------------------------------------------------------------------------------------
    // AI active and the indicator
    // ---------------------------------------------------------------------------------------

    /// While `pane` is AI active (see `context.rs`): the provider and model of its conversation.
    pub(crate) fn ai_active(&self, pane: PaneId) -> Option<String> {
        self.windows()
            .find_map(|win| {
                let state = &win.ai;
                state.chat.involves(pane).then(|| {
                    state
                        .used
                        .clone()
                        .or_else(|| self.ai_provider(state).map(Provider::label))
                        .unwrap_or_default()
                })
            })
            // A pane the AI agent works in is AI active too.
            .or_else(|| {
                self.windows().find_map(|win| {
                    let agent = &win.agent;
                    agent
                        .run
                        .as_ref()
                        .filter(|_| agent.involves(pane))
                        .map(|run| run.provider_label.clone())
                })
            })
            // So is the pane whose blocks the open documentation card works on.
            .or_else(|| {
                self.windows().find_map(|win| {
                    let docs = win.docs.as_deref().filter(|docs| docs.pane == Some(pane))?;
                    Some(if docs.provider.is_empty() {
                        self.ai_provider(&win.ai)
                            .map(Provider::label)
                            .unwrap_or_default()
                    } else {
                        docs.provider.clone()
                    })
                })
            })
    }

    /// How long autonomous mode still lasts for an AI agent run that works in `pane`.
    pub(crate) fn ai_autonomous_left(&self, pane: PaneId) -> Option<std::time::Duration> {
        let forbidden = &crate::rights_app::agent_forbidden();
        let now = std::time::Instant::now();
        self.windows().find_map(|win| {
            win.agent
                .involves(pane)
                .then(|| win.agent.autonomous_left(forbidden, now))
                .flatten()
        })
    }

    /// The text of the indicator of an AI active pane.
    pub(crate) fn ai_indicator_text(&self, pane: PaneId) -> Option<String> {
        if let Some(left) = self.ai_autonomous_left(pane) {
            return Some(crate::modules::ai::ta(
                "ai-autonomous-minutes-min-left",
                &[("minutes", &left.as_secs().div_ceil(60).to_string())],
            ));
        }
        let label = self.ai_active(pane)?;
        if let Some(level) = self.ai_indicator_level(pane) {
            return Some(crate::modules::ai::ta(
                "ai-mode-level",
                &[("level", &self.present_text(level))],
            ));
        }
        Some(if label.is_empty() {
            crate::modules::ai::t("ai-mode").to_owned()
        } else {
            crate::modules::ai::ta(
                "ai-mode-provider",
                &[("provider", &self.present_text(label))],
            )
        })
    }

    /// `content` (a pane) with the "AI mode" indicator at its top right while it is AI active.
    pub(crate) fn ai_indicator<'a>(
        &self,
        pane: PaneId,
        content: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let Some(label) = self.ai_indicator_text(pane) else {
            return content;
        };
        // Red while the agent runs commands in the pane without asking.
        let kind = if self.ai_autonomous_left(pane).is_some() {
            PillKind::Live
        } else {
            PillKind::Copper
        };
        let pill = container(overlay::pill(&label, kind))
            .width(Length::Fill)
            .align_x(iced::alignment::Horizontal::Right)
            .padding([dim::space_xs(), dim::space_s()]);
        stack![content, pill].into()
    }

    // ---------------------------------------------------------------------------------------
    // The panel
    // ---------------------------------------------------------------------------------------

    /// The panel was opened: the question field takes the keys.
    pub(crate) fn ai_opened(&mut self) -> Task<Message> {
        iced::widget::operation::focus(iced::widget::Id::from(QUESTION_FIELD))
    }

    /// Shows the panel (without closing it when it is open) with the keys in its question field.
    fn ai_show(&mut self) -> Task<Message> {
        self.w.ai.show_log = false;
        if self.w.sidebar.shows(sidebar::Panel::Ai) {
            self.w.sidebar.focused = true;
            self.w.input_line_focused = false;
            return self.ai_opened();
        }
        self.toggle_sidebar(sidebar::Panel::Ai)
    }

    /// "AI request log" (palette): the panel with the log.
    pub(crate) fn ai_show_log(&mut self) -> Task<Message> {
        let task = self.ai_show();
        self.w.ai.show_log = true;
        task
    }

    /// Attaches what `make` builds from pane `id`, or says `missing`.
    fn ai_attach(
        &mut self,
        id: PaneId,
        missing: &str,
        make: impl FnOnce(&crate::Pane) -> Option<Attachment>,
    ) {
        let level = self.ai_level_of_panes(&self.ai_level_rules(), &[id], std::iter::empty());
        let attachment = self
            .pane_by_id(id)
            .and_then(make)
            .map(|attachment| Attachment {
                level,
                ..attachment
            });
        let state = &mut self.w.ai;
        state.notice = match attachment {
            None => Some(missing.to_owned()),
            Some(attachment) => (!state.chat.attach(attachment)).then(|| {
                crate::modules::ai::ta(
                    "at-most-count-attachments-at-a-time",
                    &[("count", &context::MAX_ATTACHMENTS.to_string())],
                )
            }),
        };
    }

    fn ai_attach_block(&mut self, target: BlockRef) {
        self.ai_attach(
            target.pane,
            crate::modules::ai::t("this-pane-has-no-finished-command-block"),
            |pane| {
                let command = pane.session.block_command(target.block).unwrap_or_default();
                let output = pane
                    .session
                    .block_output(target.block, context::MAX_ATTACHMENT_BYTES)
                    .map(|(text, _)| text)
                    .unwrap_or_default();
                Attachment::new(pane.id, Source::Block, &format!("$ {command}\n{output}"))
            },
        );
    }

    fn ai_attach_selection(&mut self, id: PaneId) {
        let strip = self.strip_prompts();
        self.ai_attach(
            id,
            crate::modules::ai::t("nothing-is-selected-in-this-pane"),
            |pane| {
                let text = pane.session.copy_text(strip)?;
                Attachment::new(pane.id, Source::Selection, &text)
            },
        );
    }

    pub(crate) fn ai_message(&mut self, message: Msg) -> Task<Message> {
        if !self.ai_enabled() {
            return Task::none();
        }
        match message {
            Msg::AttachOutput => {
                let id = self.focused().id;
                self.ai_attach(
                    id,
                    crate::modules::ai::t("this-pane-has-no-output-yet"),
                    |pane| {
                        let lines = pane.session.tail_lines(context::OUTPUT_LINES);
                        Attachment::new(
                            pane.id,
                            Source::Output {
                                lines: context::OUTPUT_LINES,
                            },
                            &lines.join("\n"),
                        )
                    },
                );
            }
            Msg::AttachBlock => {
                let pane = self.focused();
                match pane.palette_block() {
                    Some(block) => self.ai_attach_block(BlockRef {
                        pane: pane.id,
                        block,
                    }),
                    None => {
                        self.w.ai.notice = Some(
                            crate::modules::ai::t("this-pane-has-no-finished-command-block")
                                .to_owned(),
                        );
                    }
                }
            }
            Msg::AttachSelection => {
                let id = self.focused().id;
                self.ai_attach_selection(id);
            }
            Msg::Detach(index) => {
                if index < self.w.ai.chat.pending.len() {
                    self.w.ai.chat.pending.remove(index);
                }
            }
            Msg::Question(text) => {
                self.w.ai.question = text.chars().take(context::MAX_QUESTION_CHARS).collect();
            }
            Msg::Send => return self.ai_send(),
            Msg::Cancel => self.ai_cancel(),
            Msg::NewChat => {
                self.ai_cancel();
                let state = &mut self.w.ai;
                state.chat = context::Conversation::default();
                state.notice = None;
                state.used = None;
            }
            Msg::Provider(id) => self.w.ai.provider = Some(id),
            Msg::PutIntoInput { turn, command } => return self.ai_put_into_input(turn, command),
            Msg::ShowLog(on) => self.w.ai.show_log = on,
            Msg::OpenSettings => {
                self.open_settings();
                return self.settings_message(crate::settings_ui::Message::Select(
                    crate::settings_ui::Category::Ai,
                ));
            }
            Msg::AskBlock(target) => {
                let task = self.ai_show();
                self.ai_attach_block(target);
                return task;
            }
            Msg::AskSelection(pane) => {
                let task = self.ai_show();
                self.ai_attach_selection(pane);
                return task;
            }
            Msg::Chat { gen, event } => self.ai_chat_event(gen, event),
            Msg::Page(reply) => {
                if let Some(event) = reply.take() {
                    self.ai_page_event(event);
                }
            }
            Msg::ChooseLevel(pane) => {
                let task = self.ai_show();
                self.w.ai.level_pane = Some(pane);
                return task;
            }
            Msg::PaneLevel(pane, rank) => self.ai_set_pane_level(pane, rank),
        }
        Task::none()
    }

    /// Sends the question with the waiting attachments.
    fn ai_send(&mut self) -> Task<Message> {
        let state = &self.w.ai;
        let question = state.question.trim().to_owned();
        if question.is_empty() || state.chat.waiting() {
            return Task::none();
        }
        let Some(provider) = self.ai_provider(state).cloned() else {
            self.w.ai.notice = Some(
                crate::modules::ai::t("no-approved-ai-provider-add-one-in-settings").to_owned(),
            );
            return Task::none();
        };
        if provider.model.is_empty() {
            self.w.ai.notice = Some(
                crate::modules::ai::t("choose-a-model-for-this-provider-in-settings").to_owned(),
            );
            return Task::none();
        }
        let messages = context::messages(&state.chat.turns, &question, &state.chat.pending);
        if context::size(&messages) > context::MAX_REQUEST_BYTES {
            self.w.ai.notice = Some(
                crate::modules::ai::t("the-conversation-is-too-long-start-a-new-chat").to_owned(),
            );
            return Task::none();
        }
        // The level of what goes out: the panes it comes from (now and when it was attached)
        // and the earlier questions.
        let rules = self.ai_level_rules();
        let mut panes: Vec<PaneId> = state.chat.pending.iter().map(|a| a.pane).collect();
        panes.push(self.focused().id);
        let earlier = state
            .chat
            .turns
            .iter()
            .filter(|turn| matches!(turn.state, TurnState::Answered { .. }))
            .map(|turn| turn.level.as_deref())
            .chain(
                state
                    .chat
                    .pending
                    .iter()
                    .filter_map(|attachment| attachment.level.as_deref().map(Some)),
            );
        let level = self.ai_level_of_panes(&rules, &panes, earlier);
        let counted = rules
            .on()
            .then(|| rules.name(rules.data_rank(level.as_deref())));
        let request = gate::Request {
            level,
            ..gate::Request::chat(provider.clone(), messages)
        };
        let gen = self.w.ai.gen + 1;
        let key = self.w.key;
        let route: Route = Arc::new(move |event| {
            Message::For(key, Box::new(panel_message(Msg::Chat { gen, event })))
        });
        let label = provider.label();
        match self.ai_request_counted(request, route) {
            Err(refused) => {
                self.w.ai.notice = Some(refused.message());
                Task::none()
            }
            Ok((task, cancel, redacted)) => {
                let pane = self.focused().id;
                let state = &mut self.w.ai;
                state.gen = gen;
                state.cancel = Some(cancel);
                state.notice = None;
                state.used = Some(label);
                let attachments = std::mem::take(&mut state.chat.pending);
                state.chat.turns.push(Turn {
                    question,
                    attachments,
                    pane: Some(pane),
                    answer: String::new(),
                    state: TurnState::Waiting,
                    level: counted,
                    redacted,
                });
                state.question.clear();
                Task::batch([
                    task,
                    iced::widget::operation::snap_to_end(iced::widget::Id::from(SCROLL)),
                ])
            }
        }
    }

    /// Stops the request under way; what came so far stays, marked as cancelled.
    /// The module was switched off: the request under way is cancelled, whatever it still sends
    /// is dropped and the conversation (what was attached from the panes) is forgotten.
    pub(crate) fn ai_forget_chat(&mut self) {
        self.ai_cancel();
        let state = &mut self.w.ai;
        state.chat = context::Conversation::default();
        state.question.clear();
        state.notice = None;
        state.used = None;
        state.show_log = false;
        state.level_pane = None;
    }

    fn ai_cancel(&mut self) {
        let state = &mut self.w.ai;
        if let Some(cancel) = state.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        if let Some(turn) = state.chat.turns.last_mut() {
            if turn.state == TurnState::Waiting {
                turn.state = TurnState::Cancelled;
            }
        }
        // Whatever the cancelled request still sends is dropped.
        state.gen += 1;
    }

    fn ai_chat_event(&mut self, gen: u64, event: Event) {
        let state = &mut self.w.ai;
        if gen != state.gen {
            return;
        }
        let Some(turn) = state
            .chat
            .turns
            .last_mut()
            .filter(|turn| turn.state == TurnState::Waiting)
        else {
            return;
        };
        match event {
            Event::Text(piece) => {
                if turn.answer.len() + piece.len() <= client::MAX_TEXT {
                    turn.answer.push_str(&piece);
                }
            }
            Event::Finished(result) => {
                state.cancel = None;
                turn.state = match result {
                    Ok(Answer::Text { text, cut }) => {
                        let found = extract::commands(&text);
                        turn.answer = text;
                        TurnState::Answered {
                            commands: found.commands,
                            refused: found.refused,
                            cut,
                        }
                    }
                    Ok(Answer::Models(_) | Answer::Embeddings(_)) => {
                        TurnState::Failed(AiError::BadReply.message())
                    }
                    Err(AiError::Cancelled) => TurnState::Cancelled,
                    Err(error) => TurnState::Failed(error.message()),
                };
            }
        }
    }

    /// A command of an answer into the focused pane's input, never with Enter.
    fn ai_put_into_input(&mut self, turn: usize, command: usize) -> Task<Message> {
        let Some(text) = self
            .w
            .ai
            .chat
            .turns
            .get(turn)
            .and_then(|turn| match &turn.state {
                TurnState::Answered { commands, .. } => commands.get(command).cloned(),
                _ => None,
            })
        else {
            return Task::none();
        };
        self.ai_into_input(text)
    }

    /// `text` into the focused pane's input, never with Enter. Lines that a shell without
    /// bracketed paste would run one by one never go there.
    pub(crate) fn ai_into_input(&mut self, text: String) -> Task<Message> {
        let safe = !text.contains('\n')
            || self.active_editor().is_some()
            || self
                .focused()
                .session
                .mode()
                .contains(TermMode::BRACKETED_PASTE);
        if !safe {
            self.show_toast(
                crate::modules::ai::t("this-command-has-several-lines-and-the-shell").to_owned(),
            );
            return Task::none();
        }
        self.w.sidebar.focused = false;
        self.snippet_send(text, false, None)
    }

    /// The panel's keys while the sidebar has the keyboard. `None`: not one of them.
    pub(crate) fn ai_key(
        &mut self,
        key: &iced::keyboard::Key,
        _modifiers: iced::keyboard::Modifiers,
    ) -> Option<Task<Message>> {
        use iced::keyboard::key::Named;
        use iced::keyboard::Key;
        if matches!(key, Key::Named(Named::Escape)) && self.w.ai.show_log {
            self.w.ai.show_log = false;
            return Some(Task::none());
        }
        None
    }

    /// What the sidebar shows for the AI assistant.
    pub(crate) fn ai_panel<'a>(&'a self, win: &'a Win) -> Content<'a> {
        let state = &win.ai;
        let mut buttons = vec![
            sidebar::header_button(
                Glyph::List,
                crate::modules::ai::t("ai-request-log"),
                panel_message(Msg::ShowLog(!state.show_log)),
            ),
            sidebar::header_button(
                Glyph::Plus,
                crate::modules::ai::t("new-chat"),
                panel_message(Msg::NewChat),
            ),
            sidebar::header_button(
                Glyph::Pencil,
                tr("Create documentation from blocks…"),
                Message::Docs(super::docs_card::Msg::Open(None)),
            ),
            sidebar::header_button(
                Glyph::Sparkle,
                crate::modules::ai::t("ai-agent"),
                Message::Sidebar(sidebar::Msg::Agent(super::agent::app::Msg::Open)),
            ),
            sidebar::header_button(
                Glyph::Search,
                tr("Semantic search"),
                Message::Sidebar(sidebar::Msg::Search(crate::semsearch_app::Msg::Show)),
            ),
            sidebar::header_button(
                Glyph::Gear,
                tr("AI settings"),
                panel_message(Msg::OpenSettings),
            ),
        ];
        if state.show_log {
            buttons.remove(1);
            return Content {
                title: crate::modules::ai::t("ai-request-log").to_owned(),
                buttons,
                body: self.ai_log_body(),
                hint: crate::modules::ai::t("esc-back-to-the-chat").to_owned(),
            };
        }
        Content {
            title: tr("AI assistant").to_owned(),
            buttons,
            body: self.ai_chat_body(state),
            hint: crate::modules::ai::t("enter-send-esc-terminal").to_owned(),
        }
    }

    /// The request log, newest first.
    fn ai_log_body(&self) -> Element<'_, Message> {
        let mut rows: Vec<Element<'_, Message>> = vec![overlay::hint(crate::modules::ai::t(
            "one-line-per-request-time-utc-provider-model",
        ))];
        let entries: Vec<log::Entry> = self
            .ai
            .log
            .lock()
            .map(|log| log.entries().rev().cloned().collect())
            .unwrap_or_default();
        if entries.is_empty() {
            rows.push(overlay::hint(crate::modules::ai::t("no-requests-yet")));
        }
        for entry in entries {
            rows.push(
                text(self.present_text(log::line_text(&entry)))
                    .size(dim::font_small())
                    .font(fonts::TERMINAL_FONT)
                    .into(),
            );
        }
        scrollable(column(rows).spacing(dim::space_xs()))
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style)
            .height(Length::Fill)
            .into()
    }

    fn ai_chat_body<'a>(&'a self, state: &'a State) -> Element<'a, Message> {
        let t = theme::tokens();
        let mut top: Vec<Element<'a, Message>> = Vec::new();
        let why_not = self.ai.not_ready();
        if let Some(why) = why_not {
            top.push(overlay::hint(why));
            top.push(overlay::compact_action(
                tr("Open AI settings"),
                ButtonKind::Secondary,
                Some(panel_message(Msg::OpenSettings)),
            ));
        }
        let choices: Vec<Choice> = self
            .ai
            .config
            .approved()
            .map(|provider| Choice {
                id: provider.id.clone(),
                label: self.present_text(provider.label()),
            })
            .collect();
        if let Some(current) = self.ai_provider(state) {
            let selected = choices
                .iter()
                .find(|choice| choice.id == current.id)
                .cloned();
            if choices.len() > 1 {
                top.push(
                    pick_list(choices, selected, |choice: Choice| {
                        panel_message(Msg::Provider(choice.id))
                    })
                    .text_size(dim::font_small())
                    .width(Length::Fill)
                    .into(),
                );
            } else if let Some(selected) = selected {
                top.push(overlay::hint(selected.label));
            }
        }
        if let Some(level) = self.ai_level_row(state) {
            top.push(level);
        }
        // The conversation.
        let mut rows: Vec<Element<'a, Message>> = Vec::new();
        if state.chat.turns.is_empty() {
            rows.push(overlay::hint(crate::modules::ai::t(
                "ask-about-the-focused-pane-only-what-you",
            )));
        }
        for (index, turn) in state.chat.turns.iter().enumerate() {
            rows.push(self.ai_turn(index, turn));
        }
        let conversation = scrollable(column(rows).spacing(dim::space_m()))
            .id(SCROLL)
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style)
            .height(Length::Fill);
        // What waits to be sent.
        let mut bottom: Vec<Element<'a, Message>> = Vec::new();
        if let Some(notice) = &state.notice {
            bottom.push(overlay::hint_colored(notice.clone(), t.copper_text));
        }
        for (index, attachment) in state.chat.pending.iter().enumerate() {
            bottom.push(self.ai_pending(index, attachment));
        }
        let attach = |label: &'a str, message: Msg| {
            overlay::compact_action(label, ButtonKind::Ghost, Some(panel_message(message)))
        };
        bottom.push(
            row![
                attach(crate::modules::ai::t("output"), Msg::AttachOutput),
                attach(crate::modules::ai::t("block"), Msg::AttachBlock),
                attach(crate::modules::ai::t("selection"), Msg::AttachSelection),
            ]
            .spacing(dim::space_xs())
            .into(),
        );
        let input = text_input(
            crate::modules::ai::t("ask-about-the-attached-text"),
            &state.question,
        )
        .id(iced::widget::Id::from(QUESTION_FIELD))
        .on_input(|value| panel_message(Msg::Question(value)))
        .on_submit(panel_message(Msg::Send))
        .size(dim::font_ui())
        .padding(dim::scaled(8.0))
        .width(Length::Fill)
        .style(overlay::input_style(dim::radius_button()));
        let action = if state.chat.waiting() {
            overlay::compact_action(
                tr("Cancel"),
                ButtonKind::Secondary,
                Some(panel_message(Msg::Cancel)),
            )
        } else {
            let ready = !state.question.trim().is_empty() && self.ai.ready();
            overlay::compact_action(
                tr("Send"),
                ButtonKind::Primary,
                ready.then(|| panel_message(Msg::Send)),
            )
        };
        bottom.push(
            row![input, action]
                .spacing(dim::space_xs())
                .align_y(iced::Alignment::Center)
                .into(),
        );
        let mut body = column(top).spacing(dim::space_s());
        body = body.push(conversation);
        body = body.push(column(bottom).spacing(dim::space_xs()));
        body.into()
    }

    /// A waiting attachment: what it is, its first line, and × to remove it.
    fn ai_pending<'a>(&'a self, index: usize, attachment: &'a Attachment) -> Element<'a, Message> {
        let first = attachment.text.lines().next().unwrap_or_default();
        let label = format!(
            "{} · {}",
            attachment_title(attachment),
            // Masked whole before it is cut, so no part of a find shows at the cut.
            crate::cleantext::one_line_max(&crate::present_view::shown(first), 40)
        );
        let chip = row![
            container(overlay::chip(label, PillKind::Info)).width(Length::Fill),
            overlay::compact_action(
                "×",
                ButtonKind::Ghost,
                Some(panel_message(Msg::Detach(index)))
            ),
        ]
        .spacing(dim::space_xs())
        .align_y(iced::Alignment::Center);
        if attachment.suspicious {
            return column![chip, injection_notice()]
                .spacing(dim::space_xxs())
                .into();
        }
        chip.into()
    }

    /// One question with its answer and the answer's commands.
    fn ai_turn<'a>(&'a self, index: usize, turn: &'a Turn) -> Element<'a, Message> {
        let t = theme::tokens();
        let mut parts: Vec<Element<'a, Message>> =
            vec![text(self.present_text(turn.question.clone()))
                .size(dim::font_ui())
                .font(fonts::UI_SEMIBOLD)
                .into()];
        for attachment in &turn.attachments {
            parts.push(overlay::chip(
                attachment_title(attachment),
                PillKind::Neutral,
            ));
        }
        if turn.attachments.iter().any(|a| a.suspicious) {
            parts.push(injection_notice());
        }
        if turn.redacted > 0 {
            parts.push(overlay::hint(crate::modules::ai::tn(
                "count-places-were-redacted-before-sending",
                turn.redacted,
            )));
        }
        if !turn.answer.is_empty() {
            // Masked whole before it is parsed, so no part of a find shows between two pieces.
            parts.push(
                column(crate::host_info_app::markdown(
                    &self.present_text(turn.answer.clone()),
                    false,
                    dim::font_small(),
                ))
                .spacing(dim::space_xs())
                .into(),
            );
        }
        match &turn.state {
            TurnState::Waiting => parts.push(overlay::hint(crate::modules::ai::t(
                "waiting-for-the-answer",
            ))),
            TurnState::Cancelled => parts.push(overlay::hint(crate::modules::ai::t("cancelled"))),
            TurnState::Failed(why) => parts.push(overlay::hint_colored(why.clone(), t.copper_text)),
            TurnState::Answered {
                commands,
                refused,
                cut,
            } => {
                for (number, command) in commands.iter().enumerate() {
                    let code = overlay::inset(
                        text(self.present_text(command.clone()))
                            .size(dim::font_small())
                            .font(fonts::TERMINAL_FONT),
                    )
                    .padding(dim::space_s())
                    .width(Length::Fill);
                    parts.push(
                        column![
                            code,
                            overlay::compact_action(
                                crate::modules::ai::t("put-into-input"),
                                ButtonKind::Secondary,
                                Some(panel_message(Msg::PutIntoInput {
                                    turn: index,
                                    command: number,
                                })),
                            ),
                        ]
                        .spacing(dim::space_xxs())
                        .into(),
                    );
                }
                if *refused > 0 {
                    parts.push(overlay::hint(crate::modules::ai::tn(
                        "count-code-blocks-are-not-offered-as-commands",
                        *refused,
                    )));
                }
                if *cut {
                    parts.push(overlay::hint(crate::modules::ai::t(
                        "the-answer-was-too-long-and-is-cut-off",
                    )));
                }
            }
        }
        container(column(parts).spacing(dim::space_xs()))
            .padding(dim::space_s())
            .width(Length::Fill)
            .style(overlay::inset_style(dim::radius_button()))
            .into()
    }

    // ---------------------------------------------------------------------------------------
    // The settings page
    // ---------------------------------------------------------------------------------------

    /// What the settings page shows of the application's state.
    pub(crate) fn ai_page_refresh(&mut self) {
        let data = PageData {
            config: self.ai.config.clone(),
            deleted: self.ai.deleted.clone(),
            key_states: self.ai.key_states.clone(),
            models: self.ai.models.clone(),
            notice: self.ai.notice.clone(),
            policy_allows: crate::rights_app::ai_allowed(),
            levels: self.ai_levels_page_data(),
        };
        if let Some(dialog) = &mut self.settings_dialog {
            if dialog.ai.data != data {
                dialog.ai.data = data;
            }
        }
    }

    /// The settings dialog opened: the keyring is asked about the providers' keys.
    pub(crate) fn ai_settings_opened(&mut self) -> Task<Message> {
        self.ai.notice = None;
        self.ai_page_refresh();
        self.ai_read_key_states()
    }

    fn ai_read_key_states(&mut self) -> Task<Message> {
        let ids: Vec<(String, String)> = self
            .ai
            .config
            .providers
            .iter()
            .map(|provider| (provider.id.clone(), provider.url.clone()))
            .collect();
        if ids.is_empty() {
            return Task::none();
        }
        let store = self.ai.store();
        let changes = self.ai.key_changes;
        let ticket = self.ai.key_queue.ticket();
        self.ai_job(Box::new(move |emit| {
            let states = ticket.run(|| {
                ids.into_iter()
                    .map(|(id, url)| {
                        let state = keys::state(store.as_ref(), &id, &url);
                        (id, state)
                    })
                    .collect()
            });
            emit(panel_message(Msg::Page(Reply::new(PageEvent::KeyStates {
                changes,
                states,
            }))));
        }))
    }

    fn ai_page_event(&mut self, event: PageEvent) {
        match event {
            PageEvent::KeyStates { changes, states } => {
                // A key changed since the reading started: the page keeps what it knows.
                let changed = &self.ai.key_changed;
                for (id, state) in states {
                    if changed.get(&id).is_none_or(|at| *at <= changes) {
                        self.ai.key_states.insert(id, state);
                    }
                }
            }
            PageEvent::KeyChanged { provider, result } => {
                if let Err(error) = &result {
                    self.ai.notice = Some(error.message());
                } else if self.ai.config.provider(&provider).is_none() {
                    // A deleted provider's key is gone: its id may be given again.
                    self.ai.deleted.remove(&provider);
                }
                let state = match result {
                    Ok(()) => self
                        .ai
                        .key_states
                        .get(&provider)
                        .cloned()
                        .unwrap_or(Ok(TokenState::NotSet)),
                    Err(error) => Err(error),
                };
                self.ai.key_states.insert(provider, state);
            }
            PageEvent::Models { provider, result } => {
                self.ai.models.insert(provider, result);
            }
        }
        self.ai_page_refresh();
    }

    /// Writes `ai.toml`; `false` (with a notice) when it cannot be written.
    fn ai_save(&mut self) -> bool {
        let Some(path) = self.ai.path.clone() else {
            return true;
        };
        match super::provider::save(&path, &self.ai.config) {
            Ok(()) => true,
            Err(error) => {
                self.ai.notice = Some(crate::modules::ai::ta(
                    "the-ai-settings-could-not-be-saved-error",
                    &[("error", &error.to_string())],
                ));
                false
            }
        }
    }

    /// What the settings page asks for.
    pub(crate) fn ai_settings_request(&mut self, request: PageRequest) -> Task<Message> {
        self.ai.notice = None;
        let task = match request {
            PageRequest::SetEnabled(on) => {
                self.ai.config.enabled = on;
                self.ai_save();
                Task::none()
            }
            PageRequest::Save { provider, key } => self.ai_save_provider(provider, key),
            PageRequest::Delete(id) => {
                self.ai
                    .config
                    .providers
                    .retain(|provider| provider.id != id);
                self.ai.models.remove(&id);
                self.ai.key_states.remove(&id);
                self.ai.deleted.insert(id.clone());
                self.ai_save();
                self.ai_forget_provider_level(&id);
                self.ai_key_job(id, |store, id| keys::forgotten(keys::delete(store, id)))
            }
            PageRequest::RemoveKey(id) => {
                self.ai
                    .key_states
                    .insert(id.clone(), Ok(TokenState::NotSet));
                self.ai_key_job(id, keys::delete)
            }
            PageRequest::ListModels(id) => self.ai_list_models(&id),
            PageRequest::Levels(settings) => {
                self.ai_set_levels(settings);
                Task::none()
            }
        };
        self.ai_page_refresh();
        task
    }

    fn ai_save_provider(&mut self, provider: Provider, key: Option<Token>) -> Task<Message> {
        let id = provider.id.clone();
        let name = provider.name.clone();
        let url = provider.url.clone();
        let mut moved = false;
        let providers = &mut self.ai.config.providers;
        match providers.iter().position(|p| p.id == id) {
            Some(index) => {
                if providers[index].url != provider.url {
                    self.ai.models.remove(&id);
                    moved = true;
                }
                providers[index] = provider;
            }
            None if providers.len() < super::provider::MAX_PROVIDERS => providers.push(provider),
            None => {
                self.ai.notice =
                    Some(crate::modules::ai::t("no-more-providers-can-be-added").to_owned());
                return Task::none();
            }
        }
        self.ai_save();
        // A level was given to the server at the old address, as was the key.
        if moved {
            self.ai_forget_provider_level(&id);
        }
        let Some(key) = key else {
            if !moved {
                return Task::none();
            }
            // A key belongs to the address it was saved for: another address drops it (were
            // the removal to fail, the key is still never sent there, see `keys`).
            self.ai
                .key_states
                .insert(id.clone(), Ok(TokenState::NotSet));
            return self.ai_key_job(id, |store, id| keys::forgotten(keys::delete(store, id)));
        };
        self.ai.key_states.insert(id.clone(), Ok(TokenState::Set));
        self.ai_key_job(id, move |store, id| keys::set(store, id, &name, &url, &key))
    }

    /// Runs `change` on the keyring for provider `id` on a thread; the page hears the result.
    fn ai_key_job(
        &mut self,
        id: String,
        change: impl FnOnce(&dyn SecretStore, &str) -> Result<(), SecretError> + Send + 'static,
    ) -> Task<Message> {
        let store = self.ai.store();
        self.ai.key_changes += 1;
        self.ai.key_changed.insert(id.clone(), self.ai.key_changes);
        let ticket = self.ai.key_queue.ticket();
        self.ai_job(Box::new(move |emit| {
            let result = ticket.run(|| change(store.as_ref(), &id));
            emit(panel_message(Msg::Page(Reply::new(
                PageEvent::KeyChanged {
                    provider: id,
                    result,
                },
            ))));
        }))
    }

    /// Asks the provider `id` for its models (a request through the gate like any other).
    fn ai_list_models(&mut self, id: &str) -> Task<Message> {
        let Some(provider) = self.ai.config.provider(id).cloned() else {
            return Task::none();
        };
        let provider_id = provider.id.clone();
        let route: Route = Arc::new(move |event| {
            let result = match event {
                Event::Finished(Ok(Answer::Models(models))) => Ok(models),
                Event::Finished(Ok(_)) => Err(AiError::BadReply.message()),
                Event::Finished(Err(error)) => Err(error.message()),
                Event::Text(_) => Ok(Vec::new()),
            };
            panel_message(Msg::Page(Reply::new(PageEvent::Models {
                provider: provider_id.clone(),
                result,
            })))
        });
        match self.ai_request(gate::Request::models(provider), route) {
            Ok((task, _)) => task,
            Err(refused) => {
                self.ai.models.insert(id.to_owned(), Err(refused.message()));
                Task::none()
            }
        }
    }
}

/// The notice for text that may hold instructions to the AI (`injection::suspicious`).
pub(crate) fn injection_notice<'a>() -> Element<'a, Message> {
    overlay::hint_colored(
        crate::modules::ai::t("this-text-may-contain-instructions-to-the-ai"),
        theme::tokens().copper_text,
    )
}

/// How the chat names an attachment (in the interface's language).
fn attachment_title(attachment: &Attachment) -> String {
    match attachment.source {
        Source::Output { lines } => {
            crate::modules::ai::ta("output-last-count-lines", &[("count", &lines.to_string())])
        }
        Source::Block => tr("Command block").to_owned(),
        Source::Selection => tr("Selection").to_owned(),
    }
}

#[cfg(test)]
mod tests;
