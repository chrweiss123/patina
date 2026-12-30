// SPDX-License-Identifier: GPL-3.0-or-later
//! The Confluence upload in the documentation card: its setup form and what its buttons do. The
//! upload itself is `confluence_upload.rs`, the conversion to the storage format
//! `confluence.rs`; the card's other parts are `docs_card.rs` and `docs_app.rs`.
//!
//! It works like the BookStack upload beside it: off until set up, the address approved by a
//! question that names it, the credential only in the keyring and bound to that address, and a
//! question naming the site, the space and the title before every upload.

use iced::widget::{column, row, Id};
use iced::{Element, Length, Task};

use super::docs::{self};
use super::docs_app;
use super::docs_card::{self, Ask, Msg};
use super::{confluence, confluence_upload as cu, provider};
use crate::focus::{self, Spec};
use crate::i18n::tr;
use crate::plugin::secret::SecretText;
use crate::present_view::text_input;
use crate::theme::{dim, ButtonKind};
use crate::{overlay, App, Message};

/// The messages of the Confluence part of the card.
#[derive(Clone, Debug)]
pub enum Cf {
    /// The setup form, or back from it.
    Setup(bool),
    Url(String),
    Space(String),
    Parent(String),
    Email(String),
    Token(SecretText),
    Save,
    /// Remove the target and its credential.
    Remove,
    Upload,
}

/// The fields of the setup form.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Setup {
    pub url: String,
    pub space: String,
    pub parent: String,
    pub email: String,
    pub token: SecretText,
}

fn on(cf: Cf) -> Msg {
    Msg::Confluence(cf)
}

/// The setup form.
pub fn form(setup: &Setup) -> Element<'_, Msg> {
    let token = text_input(
        crate::modules::ai::t("api-token-or-personal-access-token-empty-keep"),
        setup.token.as_str(),
    )
    .id(Id::new("docs-cf-token"))
    .secure(true)
    .on_input(|text| on(Cf::Token(SecretText::new(text))))
    .size(dim::font_ui())
    .padding(dim::scaled(8.0))
    .width(Length::Fill)
    .style(overlay::input_style(dim::radius_button()));
    let token = focus::control(
        token,
        Spec::text(Id::new("docs-cf-token")),
        dim::radius_button(),
    );
    column![
        overlay::section_label(crate::modules::ai::t("confluence-upload")),
        overlay::hint(crate::modules::ai::t(
            "pages-go-to-a-space-of-confluence-through-its"
        )),
        docs_card::field(
            crate::modules::ai::t("address-e-g-https-example-atlassian-net-wiki"),
            &setup.url,
            "docs-cf-url",
            |url| on(Cf::Url(url))
        ),
        row![
            docs_card::field(
                crate::modules::ai::t("space-key"),
                &setup.space,
                "docs-cf-space",
                |space| on(Cf::Space(space))
            ),
            docs_card::field(
                crate::modules::ai::t("parent-page-id-optional"),
                &setup.parent,
                "docs-cf-parent",
                |parent| on(Cf::Parent(parent))
            ),
        ]
        .spacing(dim::space_s()),
        row![
            docs_card::field(
                crate::modules::ai::t("e-mail-cloud-only"),
                &setup.email,
                "docs-cf-email",
                |email| on(Cf::Email(email))
            ),
            token,
        ]
        .spacing(dim::space_s()),
        row![
            docs_card::small_button(
                crate::modules::ai::t("remove-confluence-upload"),
                ButtonKind::Ghost,
                Some(on(Cf::Remove))
            ),
            iced::widget::space::horizontal(),
            docs_card::small_button(
                tr("Cancel"),
                ButtonKind::Secondary,
                Some(on(Cf::Setup(false)))
            ),
            docs_card::small_button(tr("Save"), ButtonKind::Primary, Some(on(Cf::Save))),
        ]
        .spacing(dim::space_s()),
    ]
    .spacing(dim::space_s())
    .into()
}

/// The parent page id typed: none, or a number above 0 (`Err`: something else).
fn parent_of(typed: &str) -> Result<Option<u64>, ()> {
    if typed.trim().is_empty() {
        return Ok(None);
    }
    typed
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|id| *id > 0)
        .map(Some)
        .ok_or(())
}

impl App {
    fn docs_confluence_path(&self) -> Option<std::path::PathBuf> {
        self.config_file.path.as_deref().map(cu::path_beside)
    }

    /// The target in `confluence.toml`, for the card when it opens.
    pub(super) fn docs_confluence_target(&self) -> Option<cu::Target> {
        self.docs_confluence_path().and_then(|path| cu::load(&path))
    }

    pub(super) fn docs_confluence(&mut self, cf: Cf) -> Task<Message> {
        if let Cf::Remove = cf {
            return self.docs_confluence_remove();
        }
        let Some(state) = self.w.docs.as_deref_mut() else {
            return Task::none();
        };
        let fields = state.confluence_setup.as_mut();
        match cf {
            Cf::Setup(true) => {
                state.setup = None;
                state.confluence_setup = Some(match &state.confluence {
                    Some(target) => Setup {
                        url: target.url.clone(),
                        space: target.space.clone(),
                        parent: target.parent.map(|id| id.to_string()).unwrap_or_default(),
                        ..Setup::default()
                    },
                    None => Setup::default(),
                });
            }
            Cf::Setup(false) => {
                state.confluence_setup = None;
                state.ask = None;
            }
            Cf::Url(url) => {
                if let Some(setup) = fields {
                    setup.url = url.chars().take(provider::MAX_URL).collect();
                }
            }
            Cf::Space(space) => {
                if let Some(setup) = fields {
                    setup.space = space
                        .chars()
                        .filter(|c| !c.is_whitespace())
                        .take(cu::MAX_SPACE)
                        .collect();
                }
            }
            Cf::Parent(parent) => {
                if let Some(setup) = fields {
                    setup.parent = parent
                        .chars()
                        .filter(char::is_ascii_digit)
                        .take(18)
                        .collect();
                }
            }
            Cf::Email(email) => {
                if let Some(setup) = fields {
                    setup.email = email.chars().take(cu::MAX_EMAIL).collect();
                }
            }
            Cf::Token(token) => {
                if let Some(setup) = fields {
                    setup.token = token;
                }
            }
            Cf::Save => {
                let Some(setup) = &state.confluence_setup else {
                    return Task::none();
                };
                let url = setup.url.trim().to_owned();
                let problem = if let Err(error) = provider::check_url(&url) {
                    Some(crate::modules::ai::ta(
                        "not-sent-reason",
                        &[("reason", error.message())],
                    ))
                } else if !cu::valid_space(setup.space.trim()) {
                    Some(
                        crate::modules::ai::t("type-the-key-of-the-space-the-pages-go-to")
                            .to_owned(),
                    )
                } else if parent_of(&setup.parent).is_err() {
                    Some(
                        crate::modules::ai::t("the-parent-page-id-is-a-number-or-empty").to_owned(),
                    )
                } else if (!setup.email.trim().is_empty()
                    || !setup.token.as_str().trim().is_empty())
                    && cu::make_token(&setup.email, setup.token.as_str()).is_none()
                {
                    Some(
                        crate::modules::ai::t("type-the-token-and-for-confluence-cloud-the-e")
                            .to_owned(),
                    )
                } else {
                    None
                };
                if let Some(problem) = problem {
                    state.set_note(problem, true);
                    return Task::none();
                }
                let url = url.trim_end_matches('/').to_owned();
                if let Some(setup) = &mut state.confluence_setup {
                    setup.url = url.clone();
                }
                state.note = None;
                state.ask = Some(Ask::ConfluenceApprove(url));
            }
            Cf::Upload => match cu::check(state.confluence.as_ref()) {
                Ok(ready) => {
                    let fallback = if state.title.trim().is_empty() {
                        crate::modules::ai::t("documentation").to_owned()
                    } else {
                        state.title.trim().to_owned()
                    };
                    state.ask = Some(Ask::ConfluenceUpload {
                        base: ready.base().to_owned(),
                        space: ready.space().to_owned(),
                        title: docs::title_of(&state.text(), &fallback),
                    });
                }
                Err(why) => state.set_note(why.message(), true),
            },
            Cf::Remove => {}
        }
        Task::none()
    }

    /// Yes to a question of the Confluence part (the upload, or the approval of the address).
    pub(super) fn docs_confluence_confirm(&mut self) -> Task<Message> {
        let key = self.w.key;
        let store = self.ai.store();
        let path = self.docs_confluence_path();
        let Some(state) = self.w.docs.as_deref_mut() else {
            return Task::none();
        };
        match state.ask.take() {
            Some(Ask::ConfluenceUpload { title, .. }) => {
                let ready = match cu::check(state.confluence.as_ref()) {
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
                    let result = match cu::token(store.as_ref(), ready.base()) {
                        Ok(Some(token)) => {
                            cu::send(&ready, &token, &title, &confluence::storage(&markdown))
                        }
                        Ok(None) => Err(crate::modules::ai::t(
                            "no-token-is-saved-for-confluence-enter-it-in",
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
            Some(Ask::ConfluenceApprove(url)) => {
                let Some(setup) = state.confluence_setup.clone() else {
                    return Task::none();
                };
                // The fields may have changed while the question was open.
                let space = setup.space.trim().to_owned();
                let (true, Ok(parent)) = (cu::valid_space(&space), parent_of(&setup.parent)) else {
                    state.set_note(
                        crate::modules::ai::t("type-the-key-of-the-space-the-pages-go-to"),
                        true,
                    );
                    return Task::none();
                };
                let Some(path) = path else {
                    state.set_note(
                        crate::modules::ai::t("there-is-no-config-folder-to-keep-the-wiki"),
                        true,
                    );
                    return Task::none();
                };
                let target = cu::Target {
                    url: url.clone(),
                    approved: Some(url),
                    space,
                    parent,
                };
                if let Err(error) = cu::save(&path, &target) {
                    state.set_note(
                        crate::modules::ai::ta(
                            "the-wiki-settings-could-not-be-saved-error",
                            &[("error", &error.to_string())],
                        ),
                        true,
                    );
                    return Task::none();
                }
                state.confluence_setup = None;
                let moved = state
                    .confluence
                    .as_ref()
                    .is_some_and(|old| old.url != target.url);
                let url = target.url.clone();
                state.confluence = Some(target);
                state.set_note(
                    crate::modules::ai::t("confluence-is-set-up-for-uploads"),
                    false,
                );
                let token = cu::make_token(&setup.email, setup.token.as_str());
                if token.is_none() && !moved {
                    return Task::none();
                }
                // A token belongs to the address it was saved for: another address drops it.
                self.docs_token_job(move |store| match &token {
                    Some(token) => cu::set_token(store, &url, token),
                    None => cu::delete_token(store),
                })
            }
            other => {
                state.ask = other;
                Task::none()
            }
        }
    }

    /// Removes the Confluence target and its credential.
    fn docs_confluence_remove(&mut self) -> Task<Message> {
        let path = self.docs_confluence_path();
        let Some(state) = self.w.docs.as_deref_mut() else {
            return Task::none();
        };
        if let Err(error) = docs_app::remove_target(path.as_deref()) {
            state.set_note(docs_app::write_error(&error), true);
            return Task::none();
        }
        state.confluence = None;
        state.confluence_setup = None;
        state.ask = None;
        state.set_note(crate::modules::ai::t("confluence-upload-removed"), false);
        self.docs_token_job(|store| super::keys::forgotten(cu::delete_token(store)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parent_is_empty_or_a_number() {
        assert_eq!(parent_of(" "), Ok(None));
        assert_eq!(parent_of("123"), Ok(Some(123)));
        assert!(parent_of("0").is_err() && parent_of("x").is_err());
    }
}
