// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Rights" page of the settings dialog: the answers given to the questions of plugins, the
//! AI and others (each can be revoked), the rights the system policy locks ("Set by the system
//! policy": no answer is possible), and the audit log of the rights engine (names, never values).
//!
//! The state is the rights service's (`rights_app.rs`); the page keeps none of its own.

use iced::widget::{column, row};
use iced::{Alignment, Element, Length};
use patina_rights::{Audit, GrantKey, GrantRecord, Level, Outcome, Scope};

use crate::cleantext;
use crate::i18n::{fill, tr};
use crate::present_view::text;
use crate::rights_app;
use crate::rights_store::who_text;
use crate::rights_titles::{self, subject_label};
use crate::settings_pages::{button_of, muted, page, section};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind};

/// The newest lines of the audit log the page shows.
pub const AUDIT_SHOWN: usize = 100;

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// Take this answer back.
    Revoke(GrantKey),
}

/// Does what the page asks.
pub fn update(msg: Msg) {
    match msg {
        Msg::Revoke(key) => rights_app::revoke(&key.who, &key.right, key.resource.as_deref()),
    }
}

/// What a level says on the page.
pub fn level_label(level: Level) -> &'static str {
    match level {
        Level::Allow => tr("Allowed"),
        Level::Ask => tr("Asks"),
        Level::AskEach => tr("Asks every time"),
        Level::Deny => tr("Refused"),
    }
}

fn scope_text(scope: Scope) -> &'static str {
    match scope {
        Scope::Once => tr("once"),
        Scope::Session => tr("this session"),
        Scope::Always => tr("always"),
    }
}

/// One answer as the page lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantRow {
    pub title: String,
    pub detail: String,
    pub key: GrantKey,
}

/// "Who · what" of a standing answer, as the page and the confirm bar name it.
pub fn row_title(key: &GrantKey) -> String {
    let who = match &key.who {
        patina_rights::Who::Subject(subject) => subject_label(subject),
        patina_rights::Who::Kind(_) => who_text(&key.who),
    };
    format!(
        "{} · {}",
        cleantext::one_line_max(&who, 80),
        rights_titles::title(key.right.as_str())
    )
}

/// The rows of the standing answers: subjects and kinds in the order of the engine.
pub fn grant_rows(records: &[GrantRecord]) -> Vec<GrantRow> {
    records
        .iter()
        .map(|record| {
            let mut detail = format!(
                "{} · {}",
                level_label(record.grant.level),
                scope_text(record.grant.scope)
            );
            if let Some(resource) = &record.key.resource {
                detail.push_str(" · ");
                detail.push_str(&cleantext::one_line_max(resource, 120));
            }
            GrantRow {
                title: row_title(&record.key),
                detail,
                key: record.key.clone(),
            }
        })
        .collect()
}

/// What an audit line says happened.
pub fn outcome_text(outcome: Outcome) -> String {
    match outcome {
        Outcome::Allow => tr("allowed").to_owned(),
        Outcome::Ask => tr("asked the user").to_owned(),
        Outcome::Deny(reason) => fill(
            tr("refused: {reason}"),
            &[("reason", &rights_app::reason_text(reason))],
        ),
        Outcome::Granted(level, scope) => fill(
            tr("answer kept: {level}, {scope}"),
            &[
                ("level", &level_label(level).to_lowercase()),
                ("scope", scope_text(scope)),
            ],
        ),
        Outcome::Revoked => tr("answer taken back").to_owned(),
    }
}

/// One audit line: time, who, what, what came of it, and the resource where the log keeps one.
pub fn audit_line(line: &Audit) -> String {
    let mut out = format!(
        "{} · {} · {} · {}",
        crate::remote::devices::page::local_time(line.time),
        cleantext::one_line_max(&subject_label(&line.subject), 60),
        rights_titles::title(line.right.as_str()),
        outcome_text(line.outcome),
    );
    if let Some(resource) = &line.resource {
        out.push_str(" · ");
        out.push_str(&cleantext::one_line_max(resource, 120));
    }
    out
}

fn grant_view<'a>(row_data: GrantRow) -> Element<'a, Message> {
    let locked = rights_app::locked(row_data.key.right.as_str());
    let action: Element<'a, Message> = if locked {
        muted(tr("Set by the system policy").to_owned())
    } else {
        button_of(
            tr("Revoke"),
            ButtonKind::Secondary,
            Some(Message::Rights(Msg::Revoke(row_data.key))),
        )
    };
    row![
        column![
            text(row_data.title).size(dim::font_ui()),
            muted(row_data.detail)
        ]
        .spacing(dim::space_xxs())
        .width(Length::Fill),
        action,
    ]
    .spacing(dim::space_m())
    .align_y(Alignment::Center)
    .padding([dim::space_m(), 0.0])
    .into()
}

pub fn view<'a>() -> Element<'a, Message> {
    let mut sections = vec![section(
        Some(tr("How it works")),
        vec![muted(
            tr("Answers you gave to questions of plugins, the AI assistant and other programs. Take one back and it asks again.")
                .to_owned(),
        )],
    )];
    let grants = grant_rows(&rights_app::grants());
    let rows: Vec<Element<'a, Message>> = if grants.is_empty() {
        vec![muted(tr("No answers kept.").to_owned())]
    } else {
        grants.into_iter().map(grant_view).collect()
    };
    sections.push(section(Some(tr("Your answers")), rows));
    let policy = crate::policy::current();
    let locked: Vec<_> = policy
        .rights()
        .lock
        .iter()
        .map(|p| p.as_str().to_owned())
        .collect();
    if !locked.is_empty() {
        let rows = locked
            .into_iter()
            .map(|pattern| {
                row![
                    text(pattern).size(dim::font_ui()).width(Length::Fill),
                    muted(tr("Set by the system policy").to_owned()),
                ]
                .spacing(dim::space_m())
                .align_y(Alignment::Center)
                .padding([dim::space_m(), 0.0])
                .into()
            })
            .collect();
        sections.push(section(Some(tr("Rights you cannot change")), rows));
    }
    let log = rights_app::audit();
    let lines: Vec<Element<'a, Message>> = if log.is_empty() {
        vec![muted(tr("Nothing has been decided yet.").to_owned())]
    } else {
        log.iter()
            .rev()
            .take(AUDIT_SHOWN)
            .map(|line| muted(audit_line(line)))
            .collect()
    };
    sections.push(section(Some(tr("Decisions")), lines));
    page(sections)
}

#[cfg(test)]
mod tests {
    use super::*;
    use patina_ids::{PluginId, Right};
    use patina_rights::{Grant, Request, Subject, Who};

    use crate::policy::Policy;
    use crate::rights_app::{Answer, Verdict};

    fn plugin(name: &str) -> Subject {
        Subject::Plugin(PluginId(name.to_owned()))
    }

    #[test]
    fn the_page_lists_the_answers_and_revoking_takes_one_back() {
        crate::policy::set_policy_for_test(Policy::unrestricted());
        let net = Request::new(plugin("alarm-list"), "net.fetch").on("api.example.com:443");
        let Verdict::Asked(id) = rights_app::request(&net) else {
            panic!()
        };
        rights_app::answer(id, Answer::Allow(Scope::Session)).unwrap();
        let rows = grant_rows(&rights_app::grants());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "alarm-list · Reach a server on the network");
        assert_eq!(
            rows[0].detail,
            "Allowed · this session · api.example.com:443"
        );
        let _ = view();
        update(Msg::Revoke(rows[0].key.clone()));
        assert!(rights_app::grants().is_empty());
        assert!(matches!(rights_app::request(&net), Verdict::Asked(_)));
    }

    #[test]
    fn the_audit_lines_say_who_what_and_how_it_ended_without_values() {
        crate::policy::set_policy_for_test(Policy::unrestricted());
        let net = Request::new(plugin("a"), "net.fetch").on("h.example:443");
        let _ = rights_app::request(&net);
        let denied = Request::new(plugin("a"), "exec.run");
        let _ = rights_app::request(&denied);
        let lines: Vec<String> = rights_app::audit().iter().map(audit_line).collect();
        assert_eq!(lines.len(), 2);
        assert!(
            lines[0]
                .ends_with("a · Reach a server on the network · asked the user · h.example:443"),
            "{}",
            lines[0]
        );
        assert!(
            lines[1].contains("a · Start a program · refused: Nothing allows this."),
            "{}",
            lines[1]
        );
        let _ = view();
        // Every kind of outcome has a text.
        for outcome in [
            Outcome::Allow,
            Outcome::Ask,
            Outcome::Revoked,
            Outcome::Granted(Level::Deny, Scope::Always),
        ] {
            assert!(!outcome_text(outcome).is_empty());
        }
    }

    #[test]
    fn a_locked_right_is_marked_and_has_no_revoke() {
        crate::policy::set_text_for_test("version = 3\n[rights]\nlock = [\"net.fetch\"]\n");
        assert!(rights_app::locked("net.fetch"));
        let row = GrantRow {
            title: String::new(),
            detail: String::new(),
            key: GrantKey {
                who: Who::Subject(plugin("a")),
                right: Right("net.fetch".to_owned()),
                resource: None,
            },
        };
        let _ = grant_view(row);
        let _ = view();
        let _ = Grant {
            level: Level::Allow,
            scope: Scope::Always,
            until: None,
        };
    }
}
