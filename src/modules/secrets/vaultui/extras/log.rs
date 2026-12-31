// SPDX-License-Identifier: GPL-3.0-or-later
//! The card "Access log": every request the secrets socket answered, newest first, filtered by
//! secret, caller and outcome. Names and callers only, never a value; hidden in presentation
//! mode.

use iced::widget::{column, row, space};
use iced::{Alignment, Element, Length};

use super::{hide, press, send, Msg};
use crate::fonts;
use crate::i18n::{fill, tr};
use crate::modules::secrets::access::log::{Decision, Record};
use crate::settings_ui::Message;
use crate::ui::{self, label, Hue, Kind, Name};

/// Most lines shown (the log keeps 200 in memory).
pub const MAX_LINES: usize = 100;

pub const SECRET_FIELD: &str = "secrets-log-secret";
pub const CALLER_FIELD: &str = "secrets-log-caller";

/// Outcomes, grouped: twelve decisions are too many to pick from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Outcome {
    #[default]
    All,
    Allowed,
    Refused,
    Other,
}

impl Outcome {
    const ALL: [Outcome; 4] = [
        Outcome::All,
        Outcome::Allowed,
        Outcome::Refused,
        Outcome::Other,
    ];

    fn name(self) -> &'static str {
        match self {
            Outcome::All => tr("All"),
            Outcome::Allowed => tr("Allowed"),
            Outcome::Refused => tr("Refused"),
            Outcome::Other => tr("Other"),
        }
    }

    fn of(decision: Decision) -> Outcome {
        match decision {
            Decision::Allowed | Decision::NotDelivered => Outcome::Allowed,
            Decision::DeniedUser
            | Decision::DeniedBlocked
            | Decision::DeniedNoKey
            | Decision::DeniedTouch => Outcome::Refused,
            _ => Outcome::Other,
        }
    }

    fn fits(self, decision: Decision) -> bool {
        self == Outcome::All || self == Outcome::of(decision)
    }
}

/// One line of the log as the card keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub time: u64,
    pub decision: Decision,
    pub names: String,
    pub caller: String,
}

pub fn lines_of(records: &[Record]) -> Vec<Line> {
    records
        .iter()
        .map(|record| Line {
            time: record.time,
            decision: record.decision,
            names: crate::cleantext::one_line_max(&record.names, 200),
            caller: format!("{} ({})", record.exe, record.pid),
        })
        .collect()
}

fn decision_text(decision: Decision) -> &'static str {
    match decision {
        Decision::Allowed => tr("Allowed"),
        Decision::NotDelivered => tr("Allowed, not delivered"),
        Decision::DeniedUser => tr("Denied"),
        Decision::DeniedBlocked => tr("Blocked"),
        Decision::DeniedNoKey => tr("Denied: no security key"),
        Decision::DeniedTouch => tr("Denied: no touch"),
        Decision::NotFound => tr("Not found"),
        Decision::Locked => tr("Locked"),
        Decision::Timeout => tr("No answer in time"),
        Decision::Busy => tr("Busy"),
        Decision::Bad => tr("Not understood"),
        Decision::Cancelled => tr("Cancelled"),
    }
}

fn hue(decision: Decision) -> Hue {
    match Outcome::of(decision) {
        Outcome::Allowed => Hue::Success,
        Outcome::Refused => Hue::Danger,
        _ => Hue::Neutral,
    }
}

#[derive(Debug, Default)]
pub struct LogView {
    pub open: bool,
    pub lines: Vec<Line>,
    pub secret: String,
    pub caller: String,
    pub outcome: Outcome,
    pub confirm_clear: bool,
}

impl LogView {
    pub fn update(&mut self, msg: Msg) {
        match msg {
            Msg::LogSecret(text) => self.secret = text,
            Msg::LogCaller(text) => self.caller = text,
            Msg::LogOutcome(outcome) => self.outcome = outcome,
            Msg::LogAskClear => self.confirm_clear = true,
            Msg::LogCancelClear => self.confirm_clear = false,
            _ => {}
        }
    }

    /// The lines that pass the filters (at most [`MAX_LINES`]) and how many there are.
    pub fn filtered(&self) -> (Vec<&Line>, usize) {
        let secret = self.secret.trim().to_lowercase();
        let caller = self.caller.trim().to_lowercase();
        let all: Vec<&Line> = self
            .lines
            .iter()
            .filter(|line| {
                self.outcome.fits(line.decision)
                    && (secret.is_empty() || line.names.to_lowercase().contains(&secret))
                    && (caller.is_empty() || line.caller.to_lowercase().contains(&caller))
            })
            .collect();
        let count = all.len();
        (all.into_iter().take(MAX_LINES).collect(), count)
    }
}

pub fn card(view: &LogView) -> Element<'_, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let toggle = press(
        if view.open {
            tr("Hide access log")
        } else {
            tr("Show access log")
        },
        Kind::Secondary,
        Some(send(Msg::LogToggle)),
    );
    let mut body = column![label(
        tr("Every request of a script for a secret: when, which secret, who asked and what came of it. Never a value."),
        look.font.body,
        c.muted,
    )]
    .spacing(look.space.l);
    if view.open {
        body = body.push(filters(view));
        let (shown, count) = view.filtered();
        if shown.is_empty() {
            body = body.push(label(
                if view.lines.is_empty() {
                    tr("No script has asked yet.")
                } else {
                    tr("No line fits the filters.")
                },
                look.font.body,
                c.muted,
            ));
        }
        let mut list = column![].spacing(look.space.s);
        for line in shown {
            let offset = crate::clock::local_offset(line.time);
            list = list.push(
                row![
                    label(
                        crate::clock::fmt_date_time(line.time, None, offset),
                        look.font.small,
                        c.muted,
                    )
                    .width(Length::FillPortion(3)),
                    ui::badge(decision_text(line.decision), hue(line.decision)),
                    label(hide(&line.names), look.font.small, c.text)
                        .font(fonts::TERMINAL_FONT)
                        .width(Length::FillPortion(4)),
                    label(hide(&line.caller), look.font.small, c.muted)
                        .width(Length::FillPortion(4)),
                ]
                .spacing(look.space.m)
                .align_y(Alignment::Center),
            );
        }
        body = body.push(list);
        if count > MAX_LINES {
            body = body.push(label(
                fill(
                    tr("{count} more: narrow the filters."),
                    &[("count", &(count - MAX_LINES).to_string())],
                ),
                look.font.small,
                c.muted,
            ));
        }
        body = body.push(footer(view));
    }
    ui::Card::new(body)
        .title(tr("Access log"))
        .action(toggle)
        .into()
}

fn filters(view: &LogView) -> Element<'_, Message> {
    let look = ui::tokens();
    let field = |id: &'static str, placeholder: &str, value: &str, wrap: fn(String) -> Msg| {
        crate::settings_pages::field(
            id,
            placeholder,
            value,
            move |text| send(wrap(text)),
            Length::FillPortion(1),
        )
    };
    let outcome = crate::settings_pages::segmented_of(
        Outcome::ALL
            .iter()
            .map(|outcome| (*outcome, outcome.name().to_owned()))
            .collect(),
        view.outcome,
        |outcome| send(Msg::LogOutcome(outcome)),
    );
    column![
        row![
            field(SECRET_FIELD, tr("Secret"), &view.secret, Msg::LogSecret),
            field(CALLER_FIELD, tr("Program"), &view.caller, Msg::LogCaller),
        ]
        .spacing(look.space.m),
        outcome,
    ]
    .spacing(look.space.m)
    .into()
}

fn footer(view: &LogView) -> Element<'_, Message> {
    let look = ui::tokens();
    let mut line = row![
        crate::focus::control(
            ui::icon_button(
                Name::Refresh,
                tr("Read the log again"),
                Kind::Secondary,
                Some(send(Msg::LogRefresh)),
            ),
            crate::focus::Spec::press(Some(send(Msg::LogRefresh))),
            look.radius.l,
        ),
        space::horizontal(),
    ]
    .spacing(look.space.s)
    .align_y(Alignment::Center);
    if view.confirm_clear {
        line = line
            .push(label(
                tr("Clear the access log?"),
                look.font.body,
                look.c.text,
            ))
            .push(press(
                tr("Cancel"),
                Kind::Secondary,
                Some(send(Msg::LogCancelClear)),
            ))
            .push(press(
                tr("Clear log"),
                Kind::Danger,
                Some(send(Msg::LogClear)),
            ));
    } else if !view.lines.is_empty() {
        line = line.push(press(
            tr("Clear log"),
            Kind::Secondary,
            Some(send(Msg::LogAskClear)),
        ));
    }
    line.into()
}
