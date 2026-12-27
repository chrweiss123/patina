// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Policy" page of the settings dialog: what the system policy (`/etc/patina/policy.toml`,
//! see `policy.rs`) holds, the problems in its file, or why a file there is not used. Read
//! only, without state: the policy is read once at start and never changes while Patina runs.

use crate::present_view::text;
use iced::widget::column;
use iced::{Element, Length};

use crate::i18n::{fill, tr};
use crate::policy::{self, Policy, Problem, Status, SYSTEM_PATH};
use crate::settings_pages::{error_hint, muted, page, section};
use crate::settings_ui::Message;
use crate::theme::dim;

/// What the page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Content {
    /// The first line: whether a policy is in effect.
    pub status: String,
    /// The status is an error (a file that is ignored or cannot be used).
    pub error: bool,
    /// What applies (label, value); empty when nothing is restricted.
    pub rows: Vec<(String, String)>,
    /// The problems in the file, one line each.
    pub problems: Vec<String>,
}

/// The page's content for a policy and where it stands.
pub fn content(status: &Status, policy: &Policy) -> Content {
    let path = [("path", SYSTEM_PATH)];
    match status {
        Status::Absent => Content {
            status: fill(
                tr("No system policy is in effect. Administrators can set one in {path}. Guide: /usr/share/doc/patina/docs/policy.md or https://github.com/chrweiss123/patina/blob/main/docs/policy.md"),
                &path,
            ),
            error: false,
            rows: Vec::new(),
            problems: Vec::new(),
        },
        Status::Active { problems } => Content {
            status: fill(
                tr("Your administrator set these rules in {path}. They win over your settings and apply from the next start of Patina."),
                &path,
            ),
            error: false,
            rows: policy.summary(),
            problems: problems.iter().map(Problem::text).collect(),
        },
        Status::Ignored(why) => Content {
            status: fill(
                tr("The system policy {path} is ignored: {reason}. Ask your administrator."),
                &[("path", SYSTEM_PATH), ("reason", why.reason())],
            ),
            error: true,
            rows: Vec::new(),
            problems: Vec::new(),
        },
        Status::Strictest(why) => Content {
            status: fill(
                tr("The system policy {path} cannot be used ({reason}). Patina uses its strictest settings until it is fixed."),
                &[("path", SYSTEM_PATH), ("reason", &why.reason())],
            ),
            error: true,
            rows: policy.summary(),
            problems: Vec::new(),
        },
    }
}

/// A label with its value below it (values can be long lists).
fn value_row<'a>(label: String, value: String) -> Element<'a, Message> {
    column![text(label).size(dim::font_ui()), muted(value)]
        .spacing(dim::space_xxs())
        .padding([dim::scaled(10.0), 0.0])
        .width(Length::Fill)
        .into()
}

pub fn view<'a>() -> Element<'a, Message> {
    let content = content(policy::status(), policy::current());
    let status = if content.error {
        error_hint(content.status)
    } else {
        muted(content.status)
    };
    let mut sections = vec![section(None, vec![status])];
    if !content.rows.is_empty() {
        let rows = content
            .rows
            .into_iter()
            .map(|(label, value)| value_row(label, value))
            .collect();
        sections.push(section(Some(tr("What applies")), rows));
    }
    if !content.problems.is_empty() {
        let rows = content.problems.into_iter().map(muted).collect();
        sections.push(section(Some(tr("Problems in the file")), rows));
    }
    page(sections)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{PluginAccess, Untrusted, Unusable};

    #[test]
    fn the_page_says_where_the_policy_stands() {
        let open = Policy::unrestricted();
        let absent = content(&Status::Absent, &open);
        assert!(!absent.error && absent.rows.is_empty());
        assert!(absent.status.starts_with("No system policy is in effect."));

        let strict = Policy {
            plugins: PluginAccess::Off,
            ..Policy::unrestricted()
        };
        let active = content(
            &Status::Active {
                problems: vec![Problem::Unknown {
                    line: 3,
                    key: "colour".into(),
                }],
            },
            &strict,
        );
        assert!(!active.error);
        assert_eq!(active.rows, strict.summary());
        assert_eq!(
            active.rows[0],
            ("Plugins".to_owned(), "Not allowed".to_owned())
        );
        assert_eq!(
            active.problems,
            ["Line 3: unknown setting “colour” (ignored)."]
        );

        let ignored = content(&Status::Ignored(Untrusted::Link), &open);
        assert!(ignored.error && ignored.rows.is_empty());
        assert!(
            ignored.status.contains("symbolic link"),
            "{}",
            ignored.status
        );

        let broken = content(&Status::Strictest(Unusable::Line(2)), &Policy::strictest());
        assert!(broken.error);
        assert!(broken.status.contains("line 2 is not understood"));
        assert_eq!(broken.rows, Policy::strictest().summary());
    }

    #[test]
    fn the_page_builds_for_every_state() {
        for loaded in [
            policy::Loaded {
                policy: Policy::strictest(),
                status: Status::Strictest(Unusable::TooLarge),
            },
            policy::Loaded {
                policy: Policy::unrestricted(),
                status: Status::Ignored(Untrusted::Writable),
            },
            policy::Loaded {
                policy: Policy::unrestricted(),
                status: Status::Active {
                    problems: vec![Problem::More { count: 3 }],
                },
            },
        ] {
            policy::set_for_test(loaded);
            let _ = view();
        }
    }
}
