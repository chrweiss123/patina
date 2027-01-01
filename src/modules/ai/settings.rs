// SPDX-License-Identifier: GPL-3.0-or-later
//! The "AI assistant" page of the settings dialog: the master switch (off by default) and the
//! providers (`ai.toml`, see `ai/provider.rs`), each with name, kind, URL, model and the state of
//! its key in the system keyring.
//!
//! Nothing here talks to a provider by itself. Saving a provider always asks first; for a new
//! provider or a new URL the question is the approval of that URL as a network target, and only
//! an approved provider is ever sent a request. Deleting a provider or its key asks first too.
//! "List models" asks the provider (a request through the gate like the chat's, written to the
//! request log). The application does the work (file, keyring, requests) and shows its result
//! through [`PageData`].

use std::collections::BTreeMap;

use crate::present_view::{text, text_input};
use iced::widget::{column, row, space};
use iced::{Element, Length};

use crate::focus::{self, Spec};
use crate::i18n::tr;
use crate::modules::ai::provider::{
    self, check_url, clean_name, valid_model, Config, Kind, Provider,
};
use crate::overlay;
use crate::plugin::secret::{SecretError, SecretText, Token, TokenState};
use crate::settings_pages::{
    button_of, confirm_row, error_hint, field, locked_switch, muted, note_hint, policy_hint,
    section, segmented_of, setting, switch_with,
};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind};

const NAME_FIELD: &str = "ai-provider-name";
const URL_FIELD: &str = "ai-provider-url";
const MODEL_FIELD: &str = "ai-provider-model";
const KEY_FIELD: &str = "ai-provider-key";
const FIELD_WIDTH: f32 = 300.0;
/// Model names offered as buttons under the field (the rest by typing).
const MAX_MODEL_BUTTONS: usize = 30;

/// What the application shows on the page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageData {
    pub config: Config,
    /// Ids a new provider must not get (see `Ai::deleted`).
    pub deleted: std::collections::BTreeSet<String>,
    pub key_states: BTreeMap<String, Result<TokenState, SecretError>>,
    pub models: BTreeMap<String, Result<Vec<String>, String>>,
    /// The result of the last action.
    pub notice: Option<String>,
    pub policy_allows: bool,
    /// Classification levels and redaction (see `settings_ai_levels.rs`).
    pub levels: crate::modules::ai::settings_levels::Data,
}

/// A text field of the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Url,
    Model,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Enable(bool),
    /// Edit the provider with this id.
    Select(String),
    Add,
    Edit(Field, String),
    Key(SecretText),
    Kind(Kind),
    /// Take this model from the provider's list.
    PickModel(String),
    Save,
    Delete,
    RemoveKey,
    ListModels,
    Confirm,
    Cancel,
    /// A message of the classification sections.
    Levels(crate::modules::ai::settings_levels::Msg),
}

/// What the application is asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    SetEnabled(bool),
    /// Keep `provider` (new, or in place of the one with its id), approved for its URL; save
    /// `key` in the keyring if one was typed.
    Save {
        provider: Provider,
        key: Option<Token>,
    },
    Delete(String),
    RemoveKey(String),
    ListModels(String),
    /// Keep and save these classification settings.
    Levels(crate::modules::ai::levels::Settings),
}

/// The provider being edited.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Form {
    pub id: String,
    /// It is not in the settings yet.
    pub new: bool,
    pub name: String,
    pub kind: Option<Kind>,
    pub url: String,
    pub model: String,
    pub key: SecretText,
    pub error: Option<String>,
}

impl Form {
    fn of(provider: &Provider) -> Form {
        Form {
            id: provider.id.clone(),
            new: false,
            name: provider.name.clone(),
            kind: Some(provider.kind),
            url: provider.url.clone(),
            model: provider.model.clone(),
            key: SecretText::default(),
            error: None,
        }
    }

    fn kind(&self) -> Kind {
        self.kind.unwrap_or(Kind::Ollama)
    }
}

/// The question that is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Save (and approve) this provider.
    Save {
        provider: Provider,
        key: Option<Token>,
        approve: bool,
    },
    Delete(String),
    RemoveKey(String),
}

#[derive(Debug, Default)]
pub struct State {
    pub data: PageData,
    pub form: Option<Form>,
    pub ask: Option<Ask>,
    /// What is typed in the classification sections.
    pub levels: crate::modules::ai::settings_levels::Form,
}

impl State {
    pub fn update(&mut self, msg: Msg) -> Option<Request> {
        match msg {
            Msg::Enable(on) => return Some(Request::SetEnabled(on)),
            Msg::Select(id) => {
                self.ask = None;
                self.form = self.data.config.provider(&id).map(Form::of);
            }
            Msg::Add => {
                self.ask = None;
                self.form = Some(Form {
                    id: self.data.config.free_id(&self.data.deleted),
                    new: true,
                    kind: Some(Kind::Ollama),
                    url: Kind::Ollama.default_url().to_owned(),
                    ..Form::default()
                });
            }
            Msg::Edit(field, text) => {
                let form = self.form.as_mut()?;
                form.error = None;
                match field {
                    Field::Name => form.name = text,
                    Field::Url => form.url = text,
                    Field::Model => form.model = text.trim().to_owned(),
                }
            }
            Msg::Key(text) => self.form.as_mut()?.key = text,
            Msg::Kind(kind) => {
                let form = self.form.as_mut()?;
                let default = Kind::ALL
                    .iter()
                    .any(|other| form.url.trim().is_empty() || form.url == other.default_url());
                form.kind = Some(kind);
                if default {
                    form.url = kind.default_url().to_owned();
                }
            }
            Msg::PickModel(model) => self.form.as_mut()?.model = model,
            Msg::Save => self.ask_save(),
            Msg::Delete => {
                let form = self.form.as_ref().filter(|form| !form.new)?;
                self.ask = Some(Ask::Delete(form.id.clone()));
            }
            Msg::RemoveKey => {
                let form = self.form.as_ref().filter(|form| !form.new)?;
                self.ask = Some(Ask::RemoveKey(form.id.clone()));
            }
            Msg::ListModels => {
                let form = self.form.as_ref()?;
                return Some(Request::ListModels(form.id.clone()));
            }
            Msg::Cancel => self.ask = None,
            Msg::Levels(msg) => {
                return self
                    .levels
                    .update(msg, &self.data.levels)
                    .map(Request::Levels);
            }
            Msg::Confirm => {
                return match self.ask.take()? {
                    Ask::Save { provider, key, .. } => {
                        if let Some(form) = &mut self.form {
                            form.new = false;
                            form.key = SecretText::default();
                        }
                        Some(Request::Save { provider, key })
                    }
                    Ask::Delete(id) => {
                        self.form = None;
                        Some(Request::Delete(id))
                    }
                    Ask::RemoveKey(id) => Some(Request::RemoveKey(id)),
                };
            }
        }
        None
    }

    /// Checks the form and asks before it is saved.
    fn ask_save(&mut self) {
        let Some(form) = self.form.as_mut() else {
            return;
        };
        let checked = (|| {
            let name = clean_name(&form.name).ok_or(crate::modules::ai::t("enter-a-name"))?;
            let endpoint = check_url(&form.url).map_err(|error| error.message())?;
            if !form.model.is_empty() && !valid_model(&form.model) {
                return Err(crate::modules::ai::t(
                    "a-model-name-has-no-spaces-or-special",
                ));
            }
            let key = if form.key.as_str().trim().is_empty() {
                None
            } else {
                Some(
                    form.key
                        .token()
                        .ok_or(crate::modules::ai::t("the-key-may-only-have-visible-ascii"))?,
                )
            };
            Ok((name, endpoint.base, key))
        })();
        let (name, url, key) = match checked {
            Ok(checked) => checked,
            Err(error) => {
                form.error = Some(error.to_owned());
                return;
            }
        };
        let old = self.data.config.provider(&form.id);
        let approve = old.is_none_or(|old| old.url != url || !old.is_approved());
        let provider = Provider {
            id: form.id.clone(),
            name,
            kind: form.kind(),
            approved: Some(url.clone()),
            url,
            model: form.model.clone(),
        };
        form.url = provider.url.clone();
        self.ask = Some(Ask::Save {
            provider,
            key,
            approve,
        });
    }
}

fn msg(msg: Msg) -> Message {
    Message::Ai(msg)
}

/// "set", "not set" … for the key of provider `id`.
fn key_text(data: &PageData, id: &str) -> &'static str {
    match data.key_states.get(id) {
        Some(Ok(TokenState::Set)) => crate::modules::ai::t("key-saved"),
        Some(Ok(TokenState::Locked)) => crate::modules::ai::t("keyring-locked"),
        Some(Ok(TokenState::NotSet)) | None => crate::modules::ai::t("no-key"),
        Some(Err(SecretError::Unavailable)) => crate::modules::ai::t("no-keyring"),
        Some(Err(_)) => crate::modules::ai::t("keyring-error"),
    }
}

pub fn sections(state: &State) -> Vec<(f32, Element<'_, Message>)> {
    let data = &state.data;
    let locked = !data.policy_allows;
    let switch: Element<'_, Message> = if locked {
        locked_switch(false)
    } else {
        switch_with(data.config.enabled, |on| msg(Msg::Enable(on)))
    };
    let hint = if locked {
        policy_hint()
    } else {
        crate::modules::ai::t("off-nothing-is-ever-sent-to-a-provider-on").to_owned()
    };
    let mut intro = vec![setting(
        tr("Use the AI assistant").to_owned(),
        Some(hint),
        switch,
    )];
    if let Some(notice) = &data.notice {
        intro.push(note_hint(notice.clone()));
    }
    let mut sections = vec![(2.0, section(Some(tr("Assistant")), intro))];
    sections.push((
        2.0 + data.config.providers.len() as f32,
        list_section(state),
    ));
    if let Some(form) = &state.form {
        sections.push((6.0, editor_section(state, form)));
    }
    sections
}

/// The classification levels and the redaction before sending (on the Privacy page).
pub fn levels_sections(state: &State) -> Vec<Element<'_, Message>> {
    crate::modules::ai::settings_levels::sections(
        &state.data.levels,
        &state.data.config.providers,
        &state.levels,
    )
}

fn list_section(state: &State) -> Element<'_, Message> {
    let data = &state.data;
    let mut rows: Vec<Element<'_, Message>> = Vec::new();
    if data.config.providers.is_empty() {
        rows.push(muted(
            crate::modules::ai::t("no-providers-yet-add-ollama-on-this-computer").to_owned(),
        ));
    }
    let group = focus::new_group();
    for provider in &data.config.providers {
        let allowed =
            crate::modules::ai::provider::check_url(&provider.url).is_ok_and(|endpoint| {
                let port = crate::modules::ai::levels::port_of(&endpoint.base, endpoint.secure);
                crate::rights_app::ai_provider_allowed(&endpoint.host, port)
            });
        // The approval state is a chip: only an approved provider is ever sent a request.
        let (state_text, hue) = if !allowed {
            (
                tr("not allowed by the system policy"),
                crate::ui::Hue::Danger,
            )
        } else if provider.is_approved() {
            (tr("approved"), crate::ui::Hue::Success)
        } else {
            (
                crate::modules::ai::t("not-approved"),
                crate::ui::Hue::Warning,
            )
        };
        // The key itself is never shown, only where it is kept and whether it is there.
        let hint = format!(
            "{} · {} · {}",
            provider.kind.label(),
            crate::cleantext::one_line_max(&crate::present_view::shown(&provider.url), 40),
            key_text(data, &provider.id)
        );
        let selected = state
            .form
            .as_ref()
            .is_some_and(|form| form.id == provider.id);
        rows.push(provider_row(
            group,
            msg(Msg::Select(provider.id.clone())),
            provider.label(),
            crate::ui::badge(state_text, hue),
            hint,
            selected,
        ));
    }
    let full = data.config.providers.len() >= provider::MAX_PROVIDERS;
    rows.push(button_of(
        crate::modules::ai::t("add-provider"),
        ButtonKind::Secondary,
        (!full).then(|| msg(Msg::Add)),
    ));
    section(
        Some(tr("Providers")),
        vec![column(rows).spacing(dim::space_xs()).into()],
    )
}

/// A provider of the list: its name and model with the approval chip, below it the kind, the
/// address and where the key is. A keyboard stop of `group`; pressing it opens the form.
fn provider_row<'a>(
    group: u32,
    message: Message,
    name: String,
    chip: Element<'a, Message>,
    hint: String,
    selected: bool,
) -> Element<'a, Message> {
    let top = row![
        text(name).size(dim::font_ui()).width(Length::Shrink),
        space::horizontal(),
        chip
    ]
    .spacing(dim::space_m())
    .align_y(iced::Alignment::Center);
    let content = column![top, muted(hint)].spacing(dim::space_xxs());
    let radius = dim::radius_button();
    let item = iced::widget::button(content)
        .on_press(message.clone())
        .width(Length::Fill)
        .padding([dim::space_xs(), dim::space_m()])
        .style(overlay::row_style(selected, radius));
    focus::control(item, Spec::list_row(group, Some(message)), radius)
}

fn text_field<'a>(
    form: &'a Form,
    which: Field,
    id: &'static str,
    placeholder: &str,
) -> Element<'a, Message> {
    let value = match which {
        Field::Name => &form.name,
        Field::Url => &form.url,
        Field::Model => &form.model,
    };
    field(
        id,
        placeholder,
        value,
        move |text| msg(Msg::Edit(which, text)),
        Length::Fixed(dim::scaled(FIELD_WIDTH)),
    )
}

fn editor_section<'a>(state: &'a State, form: &'a Form) -> Element<'a, Message> {
    let data = &state.data;
    let saved = data.config.provider(&form.id);
    let mut rows: Vec<Element<'a, Message>> = vec![setting(
        tr("Name").to_owned(),
        None,
        text_field(
            form,
            Field::Name,
            NAME_FIELD,
            crate::modules::ai::t("e-g-ollama-here"),
        ),
    )];
    let kinds: Vec<(Kind, String)> = Kind::ALL
        .into_iter()
        .map(|kind| (kind, kind.label().to_owned()))
        .collect();
    rows.push(setting(
        tr("Kind of API").to_owned(),
        None,
        segmented_of(kinds, form.kind(), |kind| msg(Msg::Kind(kind))),
    ));
    rows.push(setting(
        tr("URL").to_owned(),
        Some(crate::modules::ai::t("https-only-plain-http-only-to-this-computer").to_owned()),
        text_field(form, Field::Url, URL_FIELD, "https://"),
    ));
    rows.push(setting(
        tr("Model").to_owned(),
        Some(crate::modules::ai::t("type-it-or-list-the-provider-s-models-the").to_owned()),
        text_field(form, Field::Model, MODEL_FIELD, "llama3.1:8b"),
    ));
    let can_list = saved.is_some_and(|saved| saved.is_approved() && saved.url == form.url.trim());
    let mut model_row: Vec<Element<'a, Message>> = vec![button_of(
        crate::modules::ai::t("list-models"),
        ButtonKind::Secondary,
        can_list.then(|| msg(Msg::ListModels)),
    )];
    match data.models.get(&form.id) {
        Some(Ok(models)) if models.is_empty() => {
            model_row.push(muted(
                crate::modules::ai::t("the-provider-lists-no-models").to_owned(),
            ));
        }
        Some(Ok(models)) => {
            let buttons: Vec<Element<'a, Message>> = models
                .iter()
                .take(MAX_MODEL_BUTTONS)
                .map(|model| {
                    overlay::compact_action(
                        model.as_str(),
                        ButtonKind::Ghost,
                        Some(msg(Msg::PickModel(model.clone()))),
                    )
                })
                .collect();
            model_row.push(row(buttons).spacing(dim::space_xs()).wrap().into());
        }
        Some(Err(error)) => model_row.push(error_hint(error.clone())),
        None => {}
    }
    rows.push(column(model_row).spacing(dim::space_xs()).into());
    let key_input = text_input(crate::modules::ai::t("paste-the-key"), form.key.as_str())
        .id(KEY_FIELD)
        .secure(true)
        .on_input(|text| msg(Msg::Key(SecretText::new(text))))
        .on_submit(Message::FieldSubmitted)
        .size(dim::font_ui())
        .padding([dim::space_m(), dim::space_l()])
        .width(Length::Fixed(dim::scaled(FIELD_WIDTH)))
        .style(overlay::input_style(dim::radius_button_large()));
    rows.push(setting(
        tr("API key (optional)").to_owned(),
        Some(crate::modules::ai::ta(
            "kept-in-the-system-keyring-never-in-a-file",
            &[("state", key_text(data, &form.id))],
        )),
        focus::control(
            key_input,
            Spec::text(KEY_FIELD.into()),
            dim::radius_button_large(),
        ),
    ));
    if let Some(error) = &form.error {
        rows.push(error_hint(error.clone()));
    }
    if let Some(saved) = saved.filter(|saved| !saved.is_approved()) {
        rows.push(note_hint(crate::modules::ai::ta(
            "not-approved-for-url-nothing-is-sent-to-it",
            &[("url", &saved.url)],
        )));
    }
    let buttons: Element<'a, Message> = match &state.ask {
        Some(Ask::Save {
            provider, approve, ..
        }) => {
            let (question, confirm) = if *approve {
                (
                    crate::modules::ai::ta(
                        "approve-url-as-a-target-of-ai-requests-your",
                        &[("url", &provider.url)],
                    ),
                    crate::modules::ai::t("approve-and-save"),
                )
            } else {
                (
                    crate::modules::ai::ta("save-the-changes-to-name", &[("name", &provider.name)]),
                    tr("Save"),
                )
            };
            column![
                text(question).size(dim::font_ui()),
                confirm_row("", msg(Msg::Cancel), confirm, msg(Msg::Confirm)),
            ]
            .spacing(dim::space_xs())
            .into()
        }
        Some(Ask::Delete(_)) => confirm_row(
            crate::modules::ai::t("delete-this-provider-and-its-key"),
            msg(Msg::Cancel),
            tr("Delete"),
            msg(Msg::Confirm),
        ),
        Some(Ask::RemoveKey(_)) => confirm_row(
            crate::modules::ai::t("remove-the-key-from-the-keyring"),
            msg(Msg::Cancel),
            crate::modules::ai::t("remove-key"),
            msg(Msg::Confirm),
        ),
        None => {
            let has_key = matches!(data.key_states.get(&form.id), Some(Ok(TokenState::Set)));
            row![
                button_of(tr("Save"), ButtonKind::Primary, Some(msg(Msg::Save))),
                button_of(
                    crate::modules::ai::t("remove-key"),
                    ButtonKind::Secondary,
                    (has_key && !form.new).then(|| msg(Msg::RemoveKey)),
                ),
                space::horizontal(),
                button_of(
                    tr("Delete"),
                    ButtonKind::Danger,
                    (!form.new).then(|| msg(Msg::Delete)),
                ),
            ]
            .spacing(dim::space_m())
            .align_y(iced::Alignment::Center)
            .into()
        }
    };
    rows.push(buttons);
    section(Some(tr("Provider")), rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> PageData {
        PageData {
            policy_allows: true,
            ..PageData::default()
        }
    }

    fn typed(state: &mut State, name: &str, url: &str) {
        state.update(Msg::Edit(Field::Name, name.into()));
        state.update(Msg::Edit(Field::Url, url.into()));
    }

    #[test]
    fn adding_asks_for_approval_and_keeps_the_key_out_of_the_provider() {
        let mut state = State {
            data: data(),
            ..State::default()
        };
        assert_eq!(
            state.update(Msg::Enable(true)),
            Some(Request::SetEnabled(true))
        );
        state.update(Msg::Add);
        assert_eq!(state.form.as_ref().unwrap().url, "http://localhost:11434");
        state.update(Msg::Kind(Kind::OpenAi));
        assert_eq!(
            state.form.as_ref().unwrap().url,
            "https://api.openai.com/v1"
        );
        typed(&mut state, "Cloud", "http://example.org");
        assert_eq!(state.update(Msg::Save), None);
        assert!(
            state.form.as_ref().unwrap().error.is_some(),
            "plain http elsewhere"
        );
        assert!(state.ask.is_none());
        typed(&mut state, "Cloud", "https://api.example.org/v1/");
        state.update(Msg::Key(SecretText::new(" sk-abc ".into())));
        assert_eq!(state.update(Msg::Save), None, "nothing before the answer");
        assert!(matches!(state.ask, Some(Ask::Save { approve: true, .. })));
        let Some(Request::Save { provider, key }) = state.update(Msg::Confirm) else {
            panic!("saved after the approval");
        };
        assert_eq!(provider.url, "https://api.example.org/v1");
        assert!(provider.is_approved());
        assert_eq!(key, Token::new("sk-abc"));
        assert!(!format!("{provider:?}").contains("sk-abc"));
        assert!(state.form.as_ref().unwrap().key.as_str().is_empty());
    }

    #[test]
    fn a_new_url_needs_a_new_approval_and_deleting_asks() {
        let saved = Provider {
            id: "p1".into(),
            name: "Here".into(),
            kind: Kind::Ollama,
            url: "http://localhost:11434".into(),
            model: "m".into(),
            approved: Some("http://localhost:11434".into()),
        };
        let mut state = State {
            data: PageData {
                config: Config {
                    enabled: true,
                    providers: vec![saved],
                },
                ..data()
            },
            ..State::default()
        };
        state.update(Msg::Select("p1".into()));
        state.update(Msg::Edit(Field::Model, "other".into()));
        state.update(Msg::Save);
        assert!(matches!(state.ask, Some(Ask::Save { approve: false, .. })));
        state.update(Msg::Cancel);
        state.update(Msg::Edit(Field::Url, "http://127.0.0.1:11434".into()));
        state.update(Msg::Save);
        assert!(matches!(state.ask, Some(Ask::Save { approve: true, .. })));
        state.update(Msg::Cancel);
        assert_eq!(state.update(Msg::Delete), None);
        assert_eq!(
            state.update(Msg::Confirm),
            Some(Request::Delete("p1".into()))
        );
        assert!(state.form.is_none());
    }
}
