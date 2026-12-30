// SPDX-License-Identifier: GPL-3.0-or-later
//! The section "Semantic search" of the "AI assistant" page of the settings dialog (see
//! `semsearch_app.rs`): the switch (off by default), the provider and the model of the
//! embeddings, and "Delete search index…", which asks first. The switch, provider and model
//! are settings (`[search]` in `config.toml`); deleting is the application's work.

use std::collections::HashSet;

use iced::widget::row;
use iced::Element;

use crate::i18n::tr;
use crate::modules::ai::provider::{is_loopback, Kind, Provider};
use crate::modules::ai::settings::PageData;
use crate::settings_pages::{button_of, confirm_row, muted, section, setting, switch};
use crate::settings_ui::{Change, Message as UiMessage};
use crate::theme::{dim, ButtonKind};

/// Model buttons on the settings page.
const MAX_MODEL_BUTTONS: usize = 12;

/// May make embeddings: approved, Ollama, on this computer.
pub fn may_embed(provider: &Provider) -> bool {
    provider.is_approved()
        && provider.kind == Kind::Ollama
        && crate::modules::ai::provider::check_url(&provider.url)
            .is_ok_and(|end| is_loopback(&end.host))
}

/// The section's messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    AskDelete(bool),
    ConfirmDelete,
}

/// The section's state: the delete question is open.
#[derive(Debug, Default)]
pub struct State {
    pub confirm_delete: bool,
}

impl State {
    /// `true`: the application deletes the index.
    pub fn update(&mut self, msg: Msg) -> bool {
        match msg {
            Msg::AskDelete(on) => {
                self.confirm_delete = on;
                false
            }
            Msg::ConfirmDelete => {
                self.confirm_delete = false;
                true
            }
        }
    }
}

/// The "Semantic search" section of the AI assistant's settings page.
pub fn view<'a>(
    state: &'a State,
    data: &'a PageData,
    settings: &'a crate::config::Settings,
) -> Element<'a, UiMessage> {
    let search = &settings.search;
    let mut rows = vec![setting(
        tr("Use the semantic search").to_owned(),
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
            UiMessage::Search(Msg::AskDelete(false)),
            tr("Delete"),
            UiMessage::Search(Msg::ConfirmDelete),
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
                Some(UiMessage::Search(Msg::AskDelete(true))),
            ),
        )
    });
    section(Some(tr("Semantic search")), rows)
}
