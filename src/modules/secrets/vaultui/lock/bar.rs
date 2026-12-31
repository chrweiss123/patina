// SPDX-License-Identifier: GPL-3.0-or-later
//! The bar under the tab bar after an automatic lock (mockup 06) and the accesses that wait.
//!
//! The bar is no stop of the keyboard focus: it is built outside every focus scope with plain
//! buttons, so the keys keep going to the terminal. It has the reason and the local time of
//! the lock, "Unlock", a list of waiting accesses that opens on a click, and a close button.
//! A manual lock leaves no notice (`Secrets::notice`); waiting accesses show the bar anyway.

use iced::widget::{column, container, row, space};
use iced::{Alignment, Element, Length};

use crate::i18n::{count_text, fill, tr};
use crate::modules::secrets::access::broker::{PendingInfo, Phase};
use crate::ui::{self, Hue};
use crate::{modules::secrets::app::Msg, Message};

/// What the bar's buttons do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarMsg {
    /// Opens or closes the list of waiting accesses.
    Toggle,
    /// The close button: the notice goes (waiting accesses keep the bar).
    Dismiss,
    /// "Unlock": a quick unlock if one is offered, else the Secrets page.
    Unlock,
    /// The status bar's lock: the Secrets page.
    OpenPage,
    Release(u64),
    Deny(u64),
}

#[derive(Debug, Default)]
pub struct BarState {
    pub expanded: bool,
}

/// What the bar shows (data only, no value).
pub struct BarData {
    /// "08:41" and the short cause ("screen lock"), after an automatic lock.
    pub notice: Option<(String, &'static str)>,
    pub unlocked: bool,
    pub pending: Vec<PendingInfo>,
    pub expiry_minutes: u32,
}

fn message(bar: BarMsg) -> Message {
    Message::Secrets(Msg::Bar(bar))
}

/// "3 min ago", "now".
pub fn ago(secs: u64) -> String {
    match secs / 60 {
        0 => tr("just now").to_owned(),
        minutes => fill(tr("{count} min ago"), &[("count", &minutes.to_string())]),
    }
}

/// "4:12".
pub fn countdown(secs: u64) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

fn small_button<'a>(
    label: &'static str,
    kind: ui::Kind,
    msg: Option<Message>,
) -> Element<'a, Message> {
    ui::button_of(tr(label), kind).on_press_maybe(msg).into()
}

fn pending_row<'a>(item: PendingInfo, unlocked: bool) -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let names = item.names.join(", ");
    let release = small_button(
        "Release",
        ui::Kind::Secondary,
        (unlocked && item.can_release).then(|| message(BarMsg::Release(item.id))),
    );
    let phase = match item.phase {
        Phase::Unlock => tr("waits for the unlock"),
        Phase::Ask => tr("asks for your answer"),
        Phase::Touch => tr("waits for the key"),
    };
    container(
        row![
            ui::badge(tr("Script"), Hue::Info),
            ui::label(item.who, look.font.body, c.text),
            ui::label(names, look.font.mono, c.text),
            space::horizontal(),
            ui::label(
                format!(
                    "{} · {} · {}",
                    ago(item.age_secs),
                    phase,
                    fill(
                        tr("expires in {time}"),
                        &[("time", &countdown(item.expires_in_secs))]
                    )
                ),
                look.font.small,
                c.muted
            ),
            release,
            small_button(
                "Deny",
                ui::Kind::Danger,
                Some(message(BarMsg::Deny(item.id)))
            ),
        ]
        .spacing(look.space.m)
        .align_y(Alignment::Center),
    )
    .padding([look.space.s, look.space.m])
    .width(Length::Fill)
    .style(ui::boxed(c.card, c.border, 1.0, look.radius.l))
    .into()
}

/// The bar, or `None` when there is nothing to say.
pub fn view<'a>(data: BarData, state: &BarState) -> Option<Element<'a, Message>> {
    if data.notice.is_none() && data.pending.is_empty() {
        return None;
    }
    let look = ui::tokens();
    let c = &look.c;
    let text = match (&data.notice, data.unlocked) {
        (Some((time, cause)), _) => fill(
            tr("Vault locked at {time} · {cause}"),
            &[("time", time), ("cause", cause)],
        ),
        (None, false) => tr("The vault is locked.").to_owned(),
        (None, true) => tr("Accesses wait for your answer.").to_owned(),
    };
    let mut head = row![
        ui::icon(
            if data.unlocked {
                ui::Name::Unlock
            } else {
                ui::Name::Lock
            },
            18.0,
            c.warning.text
        ),
        ui::label(text, look.font.body, c.text),
    ]
    .spacing(look.space.m)
    .align_y(Alignment::Center);
    if !data.pending.is_empty() {
        let count = count_text(
            data.pending.len(),
            "1 access waits",
            "{count} accesses wait",
        );
        let arrow = if state.expanded {
            ui::Name::ChevronUp
        } else {
            ui::Name::ChevronDown
        };
        head = head.push(
            iced::widget::button(
                row![
                    ui::label(count, look.font.small, c.warning.text),
                    ui::icon(arrow, 12.0, c.warning.text)
                ]
                .spacing(look.space.xs)
                .align_y(Alignment::Center),
            )
            .padding([look.space.xxs, look.space.m])
            .style(|_, _| {
                let look = ui::tokens();
                iced::widget::button::Style {
                    background: Some(look.c.warning.soft.into()),
                    text_color: look.c.warning.text,
                    border: iced::Border {
                        color: look.c.warning.solid,
                        width: 1.0,
                        radius: look.radius.s.into(),
                    },
                    ..iced::widget::button::Style::default()
                }
            })
            .on_press(message(BarMsg::Toggle)),
        );
    }
    let mut line = row![head, space::horizontal()]
        .spacing(look.space.m)
        .align_y(Alignment::Center);
    if !data.unlocked {
        line = line.push(small_button(
            "Unlock",
            ui::Kind::Primary,
            Some(message(BarMsg::Unlock)),
        ));
    }
    if data.notice.is_some() {
        line = line.push(ui::icon_button(
            ui::Name::Close,
            tr("Close"),
            ui::Kind::Ghost,
            Some(message(BarMsg::Dismiss)),
        ));
    }
    let mut body = column![line].spacing(look.space.s);
    if state.expanded && !data.pending.is_empty() {
        for item in data.pending {
            body = body.push(pending_row(item, data.unlocked));
        }
        body = body.push(ui::label(
            fill(
                tr("Release works only after the unlock and asks once for each access. An access that is not answered expires after {minutes} min."),
                &[("minutes", &data.expiry_minutes.to_string())],
            ),
            look.font.small,
            c.muted,
        ));
    }
    let gap = crate::theme::dim::pane_gap();
    Some(
        container(
            container(body)
                .padding([look.space.s, look.space.l])
                .width(Length::Fill)
                .style(ui::boxed(c.card, c.warning.solid, 1.0, look.radius.xl)),
        )
        .padding(iced::Padding {
            top: 0.0,
            right: gap,
            bottom: gap,
            left: gap,
        })
        .into(),
    )
}
