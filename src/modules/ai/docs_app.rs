// SPDX-License-Identifier: GPL-3.0-or-later
//! Documentation from command blocks in the application: the card (`docs_card.rs`) opens from
//! the block menu ("Create documentation from blocks…"), the palette and the AI panel, lists
//! the newest finished blocks of the pane, and sends the ticked ones through the gate
//! (`gate::check_and_prepare`, purpose `docs`) like every AI request (`App::ai_request`).
//!
//! The answer is saved only on a click: as a runbook into the runbooks folder (only when Patina
//! reads it without leaving out a step), as any Markdown file, or copied. A file is created new
//! (mode 0600); an existing one is written over only after the card asked. The upload to a
//! BookStack wiki (`upload.rs`) or to Confluence (`docs_confluence.rs`) runs on a thread after
//! its own question. A file ending in `.xhtml` gets the storage format of Confluence
//! (`confluence.rs`) rather than the Markdown.

use std::io::Write;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use iced::keyboard::{Key, Modifiers};
use iced::Task;

use super::chat_app::{Event, Route};
use super::client::{self, AiError, Answer};
use super::docs::{self, Entry};
use super::docs_card::{self, Ask, Msg, Setup, Stage, State};
use super::gate::{self, Purpose};
use super::{context, keys, provider, upload};
use crate::focus::{self, Scope};
use crate::i18n::{fill, tr};
use crate::menu::BlockRef;
use crate::plugin::secret::{SecretError, SecretStore};
use crate::session::PaneId;
use crate::{blocks, runbook, App, Message, Win};

impl App {
    /// The newest finished blocks of `pane` (at most `docs::MAX_BLOCKS`), oldest first,
    /// `chosen` ticked.
    fn docs_entries(&self, pane: PaneId, chosen: Option<blocks::BlockId>) -> Vec<Entry> {
        let Some(pane) = self.pane_by_id(pane) else {
            return Vec::new();
        };
        let finished: Vec<(blocks::BlockId, Option<i32>)> = blocks::lock(pane.session.blocks())
            .iter()
            .filter(|block| block.state() == blocks::State::Finished)
            .map(|block| (block.id, block.exit))
            .collect();
        let start = finished.len().saturating_sub(docs::MAX_BLOCKS);
        finished[start..]
            .iter()
            .map(|&(block, exit)| {
                let (output, cut) = pane
                    .session
                    .block_output(block, docs::MAX_OUTPUT_BYTES)
                    .unwrap_or_default();
                Entry {
                    block,
                    command: pane.session.block_command(block).unwrap_or_default(),
                    exit,
                    output,
                    cut,
                    chosen: chosen == Some(block),
                }
            })
            .collect()
    }

    fn docs_target_path(&self) -> Option<std::path::PathBuf> {
        self.config_file.path.as_deref().map(upload::path_beside)
    }

    /// Opens the card for the focused pane, or for the pane of `target` with its block ticked
    /// (else the pane's selected or newest block). Menus and the cards that take typing close.
    fn docs_open(&mut self, target: Option<BlockRef>) -> Task<Message> {
        let (pane, block) = match target {
            Some(target) => (target.pane, Some(target.block)),
            None => {
                let pane = self.focused();
                (pane.id, pane.palette_block())
            }
        };
        let entries = self.docs_entries(pane, block);
        let target = self.docs_target_path().and_then(|path| upload::load(&path));
        self.close_for_card();
        self.w.input_line_focused = false;
        self.w.sidebar.focused = false;
        focus::clear(Scope::Docs);
        let level = self.ai_level_of_panes(&self.ai_level_rules(), &[pane], std::iter::empty());
        let mut state = State::new(entries, target);
        state.confluence = self.docs_confluence_target();
        state.pane = Some(pane);
        state.level = level;
        self.w.docs = Some(Box::new(state));
        iced::widget::operation::focus(iced::widget::Id::new("docs-title"))
    }

    fn docs_close(&mut self) -> Task<Message> {
        if let Some(state) = self.w.docs.take() {
            if let Some(cancel) = &state.cancel {
                cancel.store(true, Ordering::Relaxed);
            }
        }
        focus::clear(Scope::Docs);
        self.refocus_open_field().unwrap_or_else(Task::none)
    }

    pub(crate) fn docs_message(&mut self, message: Msg) -> Task<Message> {
        if !self.ai_enabled() {
            return Task::none();
        }
        if let Msg::Open(target) = message {
            return self.docs_open(target);
        }
        let Some(state) = self.w.docs.as_deref_mut() else {
            return Task::none();
        };
        match message {
            Msg::Open(_) => {}
            Msg::Kind(kind) => {
                state.kind = kind;
                state.recheck();
            }
            Msg::Title(title) => {
                state.title = title.chars().take(docs::MAX_TITLE_CHARS).collect();
            }
            Msg::Toggle(index) => {
                if let Some(entry) = state.entries.get_mut(index) {
                    entry.chosen = !entry.chosen;
                }
            }
            Msg::All(on) => state.entries.iter_mut().for_each(|entry| entry.chosen = on),
            Msg::ShowSent(on) => state.show_sent = on,
            Msg::Generate => return self.docs_generate(),
            Msg::Cancel => {
                if let Some(cancel) = state.cancel.take() {
                    cancel.store(true, Ordering::Relaxed);
                }
                state.gen += 1;
                state.stage = Stage::Choose;
                state.set_note(crate::modules::ai::t("cancelled"), false);
            }
            Msg::Ai { gen, event } => self.docs_event(gen, event),
            Msg::Back => {
                state.stage = Stage::Choose;
                state.ask = None;
                state.setup = None;
                state.confluence_setup = None;
                state.note = None;
            }
            Msg::Edit(action) => {
                let edits = action.is_edit();
                state.editor.perform(action);
                if edits {
                    state.recheck();
                }
            }
            Msg::Name(name) => state.name = name.chars().take(docs::MAX_NAME_CHARS + 9).collect(),
            Msg::Path(path) => state.path = path.chars().take(docs::MAX_PATH).collect(),
            Msg::SaveRunbook => self.docs_save_runbook(),
            Msg::SaveFile => {
                let home = crate::envpath::home();
                match docs::markdown_path(&state.path, home.as_deref()) {
                    Ok(path) => docs_write(state, &path),
                    Err(error) => state.set_note(error.message(), true),
                }
            }
            Msg::Copy => {
                let text = state.text();
                state.set_note(crate::modules::ai::t("copied"), false);
                return self.copy_to_clipboard(text);
            }
            Msg::Upload => match upload::check(state.target.as_ref()) {
                Ok(ready) => {
                    let fallback = if state.title.trim().is_empty() {
                        crate::modules::ai::t("documentation").to_owned()
                    } else {
                        state.title.trim().to_owned()
                    };
                    state.ask = Some(Ask::Upload {
                        base: ready.base().to_owned(),
                        title: docs::title_of(&state.text(), &fallback),
                    });
                }
                Err(why) => state.set_note(why.message(), true),
            },
            Msg::Confirm => return self.docs_confirm(),
            Msg::Dismiss => state.ask = None,
            Msg::Setup(true) => {
                state.confluence_setup = None;
                state.setup = Some(match &state.target {
                    Some(target) => Setup {
                        url: target.url.clone(),
                        book: target.book_id.to_string(),
                        ..Setup::default()
                    },
                    None => Setup::default(),
                });
            }
            Msg::Setup(false) => {
                state.setup = None;
                state.ask = None;
            }
            Msg::SetupUrl(url) => {
                if let Some(setup) = &mut state.setup {
                    setup.url = url.chars().take(provider::MAX_URL).collect();
                }
            }
            Msg::SetupBook(book) => {
                if let Some(setup) = &mut state.setup {
                    setup.book = book.chars().filter(char::is_ascii_digit).take(18).collect();
                }
            }
            Msg::SetupTokenId(id) => {
                if let Some(setup) = &mut state.setup {
                    setup.token_id = id.chars().take(200).collect();
                }
            }
            Msg::SetupSecret(secret) => {
                if let Some(setup) = &mut state.setup {
                    setup.secret = secret;
                }
            }
            Msg::SetupSave => self.docs_setup_save(),
            Msg::SetupRemove => return self.docs_setup_remove(),
            Msg::Uploaded(result) => {
                state.uploading = false;
                match result {
                    Ok(page) => state.set_note(
                        crate::modules::ai::ta("uploaded-to-the-wiki-page", &[("page", &page)]),
                        false,
                    ),
                    Err(error) => state.set_note(error, true),
                }
            }
            Msg::TokenSaved(result) => {
                if let Err(error) = result {
                    state.set_note(error, true);
                }
            }
            Msg::Confluence(cf) => return self.docs_confluence(cf),
            Msg::Close => return self.docs_close(),
        }
        Task::none()
    }

    /// Sends the ticked blocks through the gate.
    fn docs_generate(&mut self) -> Task<Message> {
        if let Some(why) = self.ai.not_ready() {
            if let Some(state) = self.w.docs.as_deref_mut() {
                state.set_note(why, true);
            }
            return Task::none();
        }
        let provider = self.ai_provider(&self.w.ai).cloned();
        // The level of the blocks' pane, now and when the card opened; without a pane none,
        // which counts as the highest.
        let pane = self.w.docs.as_ref().and_then(|state| state.pane);
        let opened = self.w.docs.as_ref().and_then(|state| state.level.clone());
        let level = pane.and_then(|pane| {
            self.ai_level_of_panes(&self.ai_level_rules(), &[pane], opened.as_deref().map(Some))
        });
        let Some(state) = self.w.docs.as_deref_mut() else {
            return Task::none();
        };
        if state.chosen() == 0 || state.stage != Stage::Choose {
            return Task::none();
        }
        let Some(provider) = provider else {
            state.set_note(
                crate::modules::ai::t("no-approved-ai-provider-add-one-in-settings"),
                true,
            );
            return Task::none();
        };
        if provider.model.is_empty() {
            state.set_note(
                crate::modules::ai::t("choose-a-model-for-this-provider-in-settings"),
                true,
            );
            return Task::none();
        }
        let messages = docs::messages(state.kind, &state.title, &state.entries);
        if context::size(&messages) > context::MAX_REQUEST_BYTES {
            state.set_note(
                crate::modules::ai::t("too-much-is-ticked-untick-some-blocks"),
                true,
            );
            return Task::none();
        }
        let gen = state.gen + 1;
        let key = self.w.key;
        let route: Route = Arc::new(move |event| {
            Message::For(key, Box::new(Message::Docs(Msg::Ai { gen, event })))
        });
        let label = self.present_text(provider.label());
        let request = gate::Request {
            provider,
            purpose: Purpose::Docs,
            messages,
            level,
        };
        match self.ai_request(request, route) {
            Err(refused) => {
                if let Some(state) = self.w.docs.as_deref_mut() {
                    state.set_note(refused.message(), true);
                }
                Task::none()
            }
            Ok((task, cancel)) => {
                if let Some(state) = self.w.docs.as_deref_mut() {
                    state.gen = gen;
                    state.cancel = Some(cancel);
                    state.provider = label;
                    state.note = None;
                    state.stage = Stage::Waiting(String::new());
                }
                task
            }
        }
    }

    fn docs_event(&mut self, gen: u64, event: Event) {
        let Some(state) = self.w.docs.as_deref_mut() else {
            return;
        };
        if gen != state.gen {
            return;
        }
        let Stage::Waiting(so_far) = &mut state.stage else {
            return;
        };
        match event {
            Event::Text(piece) => {
                if so_far.len() + piece.len() <= client::MAX_TEXT {
                    so_far.push_str(&piece);
                }
            }
            Event::Finished(result) => {
                state.cancel = None;
                match result {
                    Ok(Answer::Text { text, cut }) => {
                        state.set_result(&docs::unwrap_fence(&text));
                        state.note = None;
                        if cut {
                            state.set_note(
                                crate::modules::ai::t("the-answer-was-too-long-and-is-cut-off"),
                                true,
                            );
                        }
                    }
                    Ok(Answer::Models(_) | Answer::Embeddings(_)) => {
                        state.stage = Stage::Choose;
                        state.set_note(AiError::BadReply.message(), true);
                    }
                    Err(AiError::Cancelled) => state.stage = Stage::Choose,
                    Err(error) => {
                        state.stage = Stage::Choose;
                        state.set_note(error.message(), true);
                    }
                }
            }
        }
    }

    /// "Save as runbook": a new file in the runbooks folder, only while Patina reads it whole.
    fn docs_save_runbook(&mut self) {
        let folder = self.config_file.path.as_deref().map(runbook::folder_beside);
        let Some(state) = self.w.docs.as_deref_mut() else {
            return;
        };
        state.recheck();
        if !state.problems.is_empty() {
            state.set_note(
                crate::modules::ai::t("patina-would-leave-out-parts-of-this-runbook"),
                true,
            );
            return;
        }
        let Some(folder) = folder else {
            state.set_note(
                crate::modules::ai::t("there-is-no-config-folder-to-keep-runbooks-in"),
                true,
            );
            return;
        };
        match docs::runbook_path(&folder, &state.name) {
            Ok(path) => {
                use std::os::unix::fs::DirBuilderExt;
                let _ = std::fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(&folder);
                docs_write(state, &path);
            }
            Err(error) => state.set_note(error.message(), true),
        }
    }

    /// Yes to the open question.
    fn docs_confirm(&mut self) -> Task<Message> {
        if matches!(
            self.w.docs.as_ref().and_then(|state| state.ask.as_ref()),
            Some(Ask::ConfluenceUpload { .. } | Ask::ConfluenceApprove(_))
        ) {
            return self.docs_confluence_confirm();
        }
        let key = self.w.key;
        let store = self.ai.store();
        let target_path = self.docs_target_path();
        let Some(state) = self.w.docs.as_deref_mut() else {
            return Task::none();
        };
        match state.ask.take() {
            None | Some(Ask::ConfluenceUpload { .. } | Ask::ConfluenceApprove(_)) => Task::none(),
            Some(Ask::Overwrite(path)) => {
                match overwrite(&path, &file_bytes(state, &path)) {
                    Ok(()) => state.set_note(saved_text(&path), false),
                    Err(error) => state.set_note(write_error(&error), true),
                }
                Task::none()
            }
            Some(Ask::Upload { title, .. }) => {
                let ready = match upload::check(state.target.as_ref()) {
                    Ok(ready) => ready,
                    Err(why) => {
                        state.set_note(why.message(), true);
                        return Task::none();
                    }
                };
                state.uploading = true;
                state.note = None;
                let markdown = state.text();
                self.ai_job(Box::new(move |emit| {
                    let result = match upload::token(store.as_ref(), ready.base()) {
                        Ok(Some(token)) => upload::send(&ready, &token, &title, &markdown),
                        Ok(None) => Err(crate::modules::ai::t(
                            "no-token-is-saved-for-the-wiki-enter-it-in",
                        )
                        .to_owned()),
                        Err(error) => Err(error.message()),
                    };
                    emit(Message::For(
                        key,
                        Box::new(Message::Docs(Msg::Uploaded(result))),
                    ));
                }))
            }
            Some(Ask::Approve(url)) => {
                let Some(setup) = state.setup.clone() else {
                    return Task::none();
                };
                // The book field may have changed while the question was open.
                let Some(book_id) = setup.book.parse::<u64>().ok().filter(|id| *id > 0) else {
                    state.set_note(
                        crate::modules::ai::t("type-the-id-of-the-book-the-pages-go-to"),
                        true,
                    );
                    return Task::none();
                };
                state.setup = None;
                let target = upload::Target {
                    url: url.clone(),
                    approved: Some(url),
                    book_id,
                };
                let Some(path) = target_path else {
                    state.set_note(
                        crate::modules::ai::t("there-is-no-config-folder-to-keep-the-wiki"),
                        true,
                    );
                    return Task::none();
                };
                if let Err(error) = upload::save(&path, &target) {
                    state.set_note(
                        crate::modules::ai::ta(
                            "the-wiki-settings-could-not-be-saved-error",
                            &[("error", &error.to_string())],
                        ),
                        true,
                    );
                    return Task::none();
                }
                let moved = state
                    .target
                    .as_ref()
                    .is_some_and(|old| old.url != target.url);
                let url = target.url.clone();
                state.target = Some(target);
                state.set_note(
                    crate::modules::ai::t("the-wiki-is-set-up-for-uploads"),
                    false,
                );
                let token = upload::make_token(&setup.token_id, setup.secret.as_str());
                if token.is_none() && !moved {
                    return Task::none();
                }
                // A token belongs to the address it was saved for: another address drops it
                // (were that to fail, it is still never sent there).
                self.docs_token_job(move |store| match &token {
                    Some(token) => upload::set_token(store, &url, token),
                    None => upload::delete_token(store),
                })
            }
        }
    }

    /// "Save" in the wiki setup: checked, then the question that approves the address.
    fn docs_setup_save(&mut self) {
        let Some(state) = self.w.docs.as_deref_mut() else {
            return;
        };
        let Some(setup) = &state.setup else {
            return;
        };
        let url = setup.url.trim().to_owned();
        if let Err(error) = provider::check_url(&url) {
            state.set_note(
                crate::modules::ai::ta("not-sent-reason", &[("reason", error.message())]),
                true,
            );
            return;
        }
        if setup.book.parse::<u64>().map_or(true, |id| id == 0) {
            state.set_note(
                crate::modules::ai::t("type-the-id-of-the-book-the-pages-go-to"),
                true,
            );
            return;
        }
        let typed = !setup.token_id.trim().is_empty() || !setup.secret.as_str().trim().is_empty();
        if typed && upload::make_token(&setup.token_id, setup.secret.as_str()).is_none() {
            state.set_note(
                crate::modules::ai::t("type-both-the-token-id-and-the-token-secret"),
                true,
            );
            return;
        }
        let url = url.trim_end_matches('/').to_owned();
        if let Some(setup) = &mut state.setup {
            setup.url = url.clone();
        }
        state.note = None;
        state.ask = Some(Ask::Approve(url));
    }

    /// Removes the wiki target and its token.
    fn docs_setup_remove(&mut self) -> Task<Message> {
        let path = self.docs_target_path();
        let Some(state) = self.w.docs.as_deref_mut() else {
            return Task::none();
        };
        if let Err(error) = remove_target(path.as_deref()) {
            state.set_note(write_error(&error), true);
            return Task::none();
        }
        state.target = None;
        state.setup = None;
        state.ask = None;
        state.set_note(crate::modules::ai::t("wiki-upload-removed"), false);
        self.docs_token_job(|store| keys::forgotten(upload::delete_token(store)))
    }

    /// Runs `change` on the keyring on a thread, after the keyring work queued before it
    /// (`keys::Queue`); the card hears whether it worked.
    pub(super) fn docs_token_job(
        &mut self,
        change: impl FnOnce(&dyn SecretStore) -> Result<(), SecretError> + Send + 'static,
    ) -> Task<Message> {
        let key = self.w.key;
        let store = self.ai.store();
        let ticket = self.ai.key_queue.ticket();
        self.ai_job(Box::new(move |emit| {
            let result = ticket
                .run(|| change(store.as_ref()))
                .map_err(|error| error.message());
            emit(Message::For(
                key,
                Box::new(Message::Docs(Msg::TokenSaved(result))),
            ));
        }))
    }

    /// Keys while the card is open; none of them reaches a shell. `captured`: a field or the
    /// editor took the key already (then only Escape counts).
    pub(crate) fn docs_key(
        &mut self,
        key: &Key,
        modifiers: Modifiers,
        captured: bool,
    ) -> Task<Message> {
        let Some(state) = self.w.docs.as_deref_mut() else {
            return Task::none();
        };
        if captured && !matches!(key, Key::Named(iced::keyboard::key::Named::Escape)) {
            return Task::none();
        }
        let (message, task) = state.key(key, modifiers);
        let task = task.map(Message::Docs);
        match message {
            Some(message) => Task::batch([task, self.docs_message(message)]),
            None => task,
        }
    }

    /// The card's layer over the window, if it is open there.
    pub(crate) fn docs_layer<'a>(
        &'a self,
        win: &'a Win,
        anim: f32,
    ) -> Option<iced::Element<'a, Message>> {
        let state = win.docs.as_deref()?;
        Some(docs_card::view(state, self.ai.not_ready(), anim).map(Message::Docs))
    }
}

/// The answer of `state` as the file `path` holds it: the storage format of Confluence for an
/// `.xhtml` file, else the Markdown.
fn file_bytes(state: &State, path: &Path) -> Vec<u8> {
    let text = state.text();
    if docs::is_storage_path(path) {
        super::confluence::storage(&text).into_bytes()
    } else {
        text.into_bytes()
    }
}

/// Writes the answer of `state` to the new file `path`; an existing one leads to the question.
fn docs_write(state: &mut State, path: &Path) {
    match crate::config::write_new(path, &file_bytes(state, path)) {
        Ok(()) => state.set_note(saved_text(path), false),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            state.note = None;
            state.ask = Some(Ask::Overwrite(path.to_owned()));
        }
        Err(error) => state.set_note(write_error(&error), true),
    }
}

fn saved_text(path: &Path) -> String {
    fill(
        tr("Saved as {path}."),
        &[("path", &path.display().to_string())],
    )
}

/// Removes the target file `path` (a missing one is fine).
pub(super) fn remove_target(path: Option<&Path>) -> std::io::Result<()> {
    match path.map(std::fs::remove_file) {
        Some(Err(error)) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

pub(super) fn write_error(error: &std::io::Error) -> String {
    fill(
        tr("The file could not be written: {error}"),
        &[("error", &error.to_string())],
    )
}

/// Writes over the regular file `path` (never through a link, never a device or pipe) and
/// leaves it with mode 0600. The folder keeps its mode: it may be any folder of the user's.
fn overwrite(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err(std::io::Error::other(tr("not a regular file")));
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(crate::logging::NO_FOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    // What was opened decides: a pipe or device swapped in since the look is refused here,
    // before anything is cut or written.
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other(tr("not a regular file")));
    }
    file.set_len(0)?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(test)]
mod tests;
