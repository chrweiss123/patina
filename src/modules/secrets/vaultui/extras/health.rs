// SPDX-License-Identifier: GPL-3.0-or-later
//! The card "Health check": what looks neglected, by name and number. A click on a finding
//! opens that entry. Never a value.

use iced::widget::{button, column, row};
use iced::{Alignment, Border, Element, Padding};

use super::{hide, press, send, ExtrasShown, Msg};
use crate::fonts;
use crate::i18n::{fill, tr};
use crate::modules::secrets::tools::health::{Finding, Report, DEFAULT_UNUSED_DAYS};
use crate::settings_ui::Message;
use crate::ui::{self, badge, label, Hue, Kind};

/// Most findings listed per kind (the rest is counted).
const SHOWN: usize = 8;

#[derive(Debug)]
pub struct Checked {
    pub report: Report,
    /// Unix seconds.
    pub at: u64,
}

/// The findings of one kind, as the card lists them: what to name and say per line.
struct Group {
    title: &'static str,
    hue: Hue,
    lines: Vec<Line>,
}

struct Line {
    /// The entries to open (one, or the entries sharing a value).
    names: Vec<String>,
    /// What is said about them ("412 days old").
    note: String,
}

fn days(count: u32) -> String {
    crate::i18n::count_text(count as usize, "1 day", "{count} days")
}

fn groups(report: &Report) -> Vec<Group> {
    let mut duplicates = Vec::new();
    let mut old = Vec::new();
    let mut unused = Vec::new();
    let mut nowhere = Vec::new();
    for finding in &report.findings {
        match finding {
            Finding::Duplicate { names } => duplicates.push(Line {
                names: names.clone(),
                note: tr("share one value").to_owned(),
            }),
            Finding::Old { name, age_days } => old.push(Line {
                names: vec![name.clone()],
                note: fill(tr("changed {days} ago"), &[("days", &days(*age_days))]),
            }),
            Finding::Unused { name, days: n } => unused.push(Line {
                names: vec![name.clone()],
                note: fill(tr("not read for {days}"), &[("days", &days(*n))]),
            }),
            Finding::NoPlaceOfUse { name } => nowhere.push(Line {
                names: vec![name.clone()],
                note: tr("scripts and the filler cannot find it").to_owned(),
            }),
        }
    }
    vec![
        Group {
            title: tr("Duplicates"),
            hue: Hue::Danger,
            lines: duplicates,
        },
        Group {
            title: tr("Old"),
            hue: Hue::Warning,
            lines: old,
        },
        Group {
            title: tr("Unused"),
            hue: Hue::Info,
            lines: unused,
        },
        Group {
            title: tr("Without “Used at”"),
            hue: Hue::Neutral,
            lines: nowhere,
        },
    ]
}

/// A name that opens its entry.
fn name_link<'a>(name: &str) -> Element<'a, Message> {
    let look = ui::tokens();
    let message = send(Msg::OpenFinding(name.to_owned()));
    let item =
        button(label(hide(name), look.font.body, look.c.accent.text).font(fonts::TERMINAL_FONT))
            .padding(Padding::from([look.space.xxs, look.space.xs]))
            .style(move |_, status| {
                let look = ui::tokens();
                let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
                button::Style {
                    background: hot.then(|| look.c.accent.soft.into()),
                    text_color: look.c.accent.text,
                    border: Border {
                        radius: look.radius.s.into(),
                        ..Border::default()
                    },
                    shadow: iced::Shadow::default(),
                    snap: false,
                }
            })
            .on_press(message.clone());
    crate::focus::control(
        item,
        crate::focus::Spec::press(Some(message)),
        look.radius.s,
    )
}

fn group_view<'a>(group: Group) -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let total = group.lines.len();
    let mut col = column![row![
        label(group.title, look.font.body, c.text).font(fonts::UI_SEMIBOLD),
        badge(total.to_string(), group.hue),
    ]
    .spacing(look.space.s)
    .align_y(Alignment::Center)]
    .spacing(look.space.xs);
    for line in group.lines.into_iter().take(SHOWN) {
        let mut names = row![].spacing(look.space.xs).align_y(Alignment::Center);
        for name in &line.names {
            names = names.push(name_link(name));
        }
        col = col.push(
            row![names, label(line.note, look.font.small, c.muted),]
                .spacing(look.space.m)
                .align_y(Alignment::Center),
        );
    }
    if total > SHOWN {
        col = col.push(label(
            fill(
                tr("{count} more"),
                &[("count", &(total - SHOWN).to_string())],
            ),
            look.font.small,
            c.muted,
        ));
    }
    col.into()
}

/// The summary line about the global limit for old secrets.
pub fn summary<'a>(shown: &ExtrasShown) -> Element<'a, Message> {
    let look = ui::tokens();
    let text = if shown.rotation_days == 0 {
        tr("Old-secret reminders are off. Set a maximum age under Settings → Password manager → Locking & notices, or per secret in its editor.")
            .to_owned()
    } else {
        fill(
            tr("Reminder after {days}. A secret can have its own limit in its editor."),
            &[("days", &days(shown.rotation_days))],
        )
    };
    label(text, look.font.small, look.c.muted).into()
}

pub fn card<'a>(checked: Option<&'a Checked>, shown: &ExtrasShown) -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let button = press(
        if checked.is_some() {
            tr("Check again")
        } else {
            tr("Check now")
        },
        Kind::Secondary,
        Some(send(Msg::CheckHealth)),
    );
    let mut body = column![summary(shown)].spacing(look.space.l);
    match checked {
        None => {
            body = body.push(label(
                tr("Looks for secrets that share a value, are old or unused, or have no “Used at”. It never shows a value."),
                look.font.body,
                c.muted,
            ));
        }
        Some(checked) => {
            let groups = groups(&checked.report);
            if groups.iter().all(|group| group.lines.is_empty()) && checked.report.unused_checked {
                body = body.push(ui::Notice::new(
                    ui::Severity::Success,
                    tr("Nothing to fix."),
                ));
            }
            let when = crate::clock::fmt_hm(checked.at, crate::clock::local_offset(checked.at));
            body = body.push(label(
                fill(tr("Checked at {time}"), &[("time", &when)]),
                look.font.small,
                c.muted,
            ));
            for group in groups.into_iter().filter(|group| !group.lines.is_empty()) {
                body = body.push(group_view(group));
            }
            if !checked.report.unused_checked {
                body = body.push(ui::Notice::new(
                    ui::Severity::Info,
                    fill(
                        tr("Unused secrets are not judged yet: the access log does not reach back {days} days."),
                        &[("days", &DEFAULT_UNUSED_DAYS.to_string())],
                    ),
                ));
            }
        }
    }
    ui::Card::new(body)
        .title(tr("Health check"))
        .action(button)
        .into()
}
