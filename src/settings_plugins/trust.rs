// SPDX-License-Identifier: GPL-3.0-or-later
//! Trusted sources on the Plugins page: "Trust…" on a repository and on the signing key of an
//! installed plugin (one question that says what it does), "Stop trusting" in one click, the
//! list of trusted keys, and the "Trusted source" mark on the tiles. The application keeps the
//! marks (`plugin_app/trusted.rs`); plugins from a trusted source install and update without the
//! review.

use crate::present_view::text;
use iced::widget::{column, row, space};
use iced::{Alignment, Element};

use super::{action_button, msg, Msg as PageMsg, RepoRow, Request, Row, Source, State};
use crate::i18n::{fill, tr};
use crate::overlay;
use crate::plugin::repo::{self, RepoState};
use crate::policy::{self, Locked};
use crate::settings_pages::{confirm_row, muted, policy_hint};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind, PillKind};

/// The trusted sources as the application has them, for the page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrustSnapshot {
    /// The ids of the repositories trusted now (marked and allowed by the policy).
    pub repos: Vec<String>,
    /// The signing keys the user marked (key line, label), allowed or not.
    pub keys: Vec<(String, String)>,
}

impl TrustSnapshot {
    pub fn repo(&self, id: &str) -> bool {
        self.repos.iter().any(|known| known == id)
    }

    /// The key is marked and the policy allows trusting it.
    pub fn key(&self, key: &str) -> bool {
        self.keys.iter().any(|(known, _)| known == key) && policy::current().key_trust_allowed(key)
    }
}

/// What a "Trust…" question is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// A repository (id).
    Repo(String),
    /// A signing key (key line) and who it belongs to.
    Key { key: String, label: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// "Trust…": asks first.
    Ask(Ask),
    Confirm,
    Cancel,
    /// "Stop trusting" a repository (id): at once.
    UntrustRepo(String),
    /// "Stop trusting" a signing key (key line): at once.
    UntrustKey(String),
}

fn trust_msg(inner: Msg) -> Message {
    msg(PageMsg::Trust(inner))
}

/// What the page asks the application for.
pub(super) fn update(state: &mut State, message: Msg) -> Option<Request> {
    match message {
        Msg::Ask(ask) => {
            let allowed = match &ask {
                Ask::Repo(id) => state.data.repos.iter().any(|repo| {
                    repo.id == *id
                        && !matches!(repo.state, RepoState::Blocked(_))
                        && policy::current().repo_trust_allowed(&repo.url)
                }),
                Ask::Key { key, .. } => policy::current().key_trust_allowed(key),
            };
            state.trust_ask = allowed.then_some(ask);
            None
        }
        Msg::Cancel => {
            state.trust_ask = None;
            None
        }
        Msg::Confirm => state.trust_ask.take().map(|ask| match ask {
            Ask::Repo(id) => Request::SetRepoTrusted(id, true),
            Ask::Key { key, label } => Request::SetKeyTrusted {
                key,
                label,
                on: true,
            },
        }),
        Msg::UntrustRepo(id) => Some(Request::SetRepoTrusted(id, false)),
        Msg::UntrustKey(key) => Some(Request::SetKeyTrusted {
            key,
            label: String::new(),
            on: false,
        }),
    }
}

/// The question under a "Trust…" button: what trust does, then [Cancel] [Trust].
fn question<'a>(what: String) -> Element<'a, Message> {
    column![
        muted(what),
        row![
            space::horizontal(),
            confirm_row(
                tr("Trust this source?"),
                trust_msg(Msg::Cancel),
                tr("Trust"),
                trust_msg(Msg::Confirm),
            )
        ]
    ]
    .spacing(dim::space_s())
    .into()
}

/// The trust mark and button of a repository row: "Trusted" with "Stop trusting", or "Trust…"
/// (only where the policy allows it).
pub(super) fn repo_controls<'a>(
    state: &State,
    repo: &RepoRow,
) -> (Option<Element<'a, Message>>, Option<Element<'a, Message>>) {
    if state.data.trusted.repo(&repo.id) {
        return (
            Some(overlay::pill(tr("Trusted"), PillKind::Verdigris)),
            Some(action_button(
                tr("Stop trusting"),
                Some(PageMsg::Trust(Msg::UntrustRepo(repo.id.clone()))),
                ButtonKind::Secondary,
            )),
        );
    }
    let blocked = matches!(repo.state, RepoState::Blocked(_));
    let asks = state.trust_ask == Some(Ask::Repo(repo.id.clone()));
    if blocked || asks || !policy::current().repo_trust_allowed(&repo.url) {
        return (None, None);
    }
    (
        None,
        Some(action_button(
            tr("Trust…"),
            Some(PageMsg::Trust(Msg::Ask(Ask::Repo(repo.id.clone())))),
            ButtonKind::Secondary,
        )),
    )
}

/// The question of "Trust…" on repository `repo`, if it is open.
pub(super) fn repo_question<'a>(state: &State, repo: &RepoRow) -> Option<Element<'a, Message>> {
    (state.trust_ask == Some(Ask::Repo(repo.id.clone()))).then(|| {
        question(fill(
            tr("Plugins from “{name}” will install and update without asking for their rights: they get every right they ask for. Their rights stay visible on their tiles, every install is in the action log, and the repository's signature and files are still checked."),
            &[("name", &repo.name)],
        ))
    })
}

/// The trusted signing keys, each with "Stop trusting" (nothing if there are none).
pub(super) fn keys_rows<'a>(state: &State) -> Vec<Element<'a, Message>> {
    let keys = &state.data.trusted.keys;
    if keys.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![muted(
        tr("Trusted signing keys: plugins signed with them install and update without asking.")
            .to_owned(),
    )];
    for (key, label) in keys {
        let mut name = row![text(if label.is_empty() {
            repo::short_key(key)
        } else {
            label.clone()
        })
        .size(dim::font_ui())]
        .spacing(dim::space_m())
        .align_y(Alignment::Center);
        if !policy::current().key_trust_allowed(key) {
            name = name.push(overlay::pill(
                tr("Not allowed by the system policy"),
                PillKind::Live,
            ));
        }
        let controls = row![action_button(
            tr("Stop trusting"),
            Some(PageMsg::Trust(Msg::UntrustKey(key.clone()))),
            ButtonKind::Secondary,
        )]
        .spacing(dim::space_m())
        .align_y(Alignment::Center);
        rows.push(crate::settings_pages::card_row(
            name,
            repo::short_key(key),
            controls,
        ));
    }
    rows
}

/// On a plugin's page under its signing key: trusted (with "Stop trusting"), or "Trust this
/// key…" and its question.
pub(super) fn key_rows<'a>(state: &State, plugin: &Row) -> Vec<Element<'a, Message>> {
    let Some(key) = &plugin.key else {
        return Vec::new();
    };
    if state.data.trusted.key(key) {
        return vec![row![
            muted(
                tr("This key is trusted: plugins signed with it install and update without asking.")
                    .to_owned()
            ),
            space::horizontal(),
            action_button(
                tr("Stop trusting"),
                Some(PageMsg::Trust(Msg::UntrustKey(key.clone()))),
                ButtonKind::Secondary,
            ),
        ]
        .spacing(dim::space_m())
        .align_y(Alignment::Center)
        .into()];
    }
    if !policy::current().key_trust_allowed(key) {
        return if !policy::current().locked(Locked::TrustedSources) {
            Vec::new()
        } else {
            vec![muted(fill(
                tr("Trusted sources: {hint}"),
                &[("hint", &policy_hint())],
            ))]
        };
    }
    let ask = Ask::Key {
        key: key.clone(),
        label: plugin.author.clone(),
    };
    if state.trust_ask.as_ref() == Some(&ask) {
        return vec![question(fill(
            tr("Plugins signed with this key (by “{author}”) will install and update without asking for their rights: they get every right they ask for. Their rights stay visible on their tiles, every install is in the action log, and the signature is still checked."),
            &[("author", &plugin.author)],
        ))];
    }
    vec![row![
        space::horizontal(),
        action_button(
            tr("Trust this key…"),
            Some(PageMsg::Trust(Msg::Ask(ask))),
            ButtonKind::Secondary,
        )
    ]
    .into()]
}

/// The plugin came from a trusted source (its repository or its key is trusted).
pub(super) fn from_trusted(state: &State, plugin: &Row) -> bool {
    let by_repo = matches!(&plugin.source, Source::Repo { id, .. } if state.data.trusted.repo(id));
    by_repo
        || plugin
            .key
            .as_deref()
            .is_some_and(|key| state.data.trusted.key(key))
}

/// The "Trusted source" pill of a tile.
pub(super) fn tile_pill<'a>(state: &State, plugin: &Row) -> Option<Element<'a, Message>> {
    from_trusted(state, plugin).then(|| overlay::pill(tr("Trusted source"), PillKind::Verdigris))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::fixtures::KEY_A;
    use crate::plugin::repo::RepoOrigin;
    use crate::settings_plugins::Snapshot;

    fn state() -> State {
        let mut state = State::default();
        state.set_data(Snapshot {
            available: true,
            repos: vec![RepoRow {
                id: "team".into(),
                name: "Team".into(),
                url: "https://plugins.example.com/team/".into(),
                key: KEY_A.into(),
                origin: RepoOrigin::User,
                enabled: true,
                state: RepoState::NotFetched,
            }],
            ..Snapshot::default()
        });
        state
    }

    #[test]
    fn trusting_asks_once_and_stopping_is_one_click() {
        let mut state = state();
        let ask = Ask::Repo("team".into());
        assert_eq!(update(&mut state, Msg::Ask(ask.clone())), None);
        assert_eq!(state.trust_ask, Some(ask));
        assert_eq!(update(&mut state, Msg::Cancel), None);
        assert_eq!(update(&mut state, Msg::Confirm), None, "nothing asked");
        let _ = update(&mut state, Msg::Ask(Ask::Repo("team".into())));
        assert_eq!(
            update(&mut state, Msg::Confirm),
            Some(Request::SetRepoTrusted("team".into(), true))
        );
        assert_eq!(state.trust_ask, None);
        assert_eq!(
            update(&mut state, Msg::UntrustRepo("team".into())),
            Some(Request::SetRepoTrusted("team".into(), false))
        );
        // An unknown repository is never asked about.
        let _ = update(&mut state, Msg::Ask(Ask::Repo("other".into())));
        assert_eq!(state.trust_ask, None);
        let key = Ask::Key {
            key: KEY_A.into(),
            label: "Example GmbH".into(),
        };
        let _ = update(&mut state, Msg::Ask(key));
        assert_eq!(
            update(&mut state, Msg::Confirm),
            Some(Request::SetKeyTrusted {
                key: KEY_A.into(),
                label: "Example GmbH".into(),
                on: true
            })
        );
        assert_eq!(
            update(&mut state, Msg::UntrustKey(KEY_A.into())),
            Some(Request::SetKeyTrusted {
                key: KEY_A.into(),
                label: String::new(),
                on: false
            })
        );
    }

    #[test]
    fn the_policy_keeps_the_question_closed() {
        use crate::policy::{Policy, TrustPolicy};
        policy::set_policy_for_test(Policy {
            trust: TrustPolicy {
                sources: false,
                ..TrustPolicy::unrestricted()
            },
            ..Policy::unrestricted()
        });
        let mut state = state();
        let _ = update(&mut state, Msg::Ask(Ask::Repo("team".into())));
        assert_eq!(state.trust_ask, None);
        let repo = state.data.repos[0].clone();
        let (pill, button) = repo_controls(&state, &repo);
        assert!(pill.is_none() && button.is_none());
    }
}
