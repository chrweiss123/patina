// SPDX-License-Identifier: GPL-3.0-or-later
//! The small parts the dialogs are built of: a field, a tick, the level cards, the strength
//! and progress bars and the grid of the recovery code. Every control that can take the
//! keyboard focus registers itself (`focus::control`), in the order it is built.

use std::time::Duration;

use iced::widget::{button, column, container, row, space};
use iced::{Alignment, Border, Element, Length, Padding};

use super::{Field, Level, Msg, Tick};
use crate::focus::{self, Spec};
use crate::i18n::{fill, tr};
use crate::modules::secrets::settings::{Msg as PageMsg, Shown, Typed};
use crate::modules::secrets::vault2::KdfParams;
use crate::settings_ui::Message;
use crate::ui::{self, Hue};

/// A message of the dialogs as the settings dialog's message.
pub fn send(msg: Msg) -> Message {
    Message::Secrets(PageMsg::Dialog(msg))
}

/// A button that takes the keyboard focus; `None` disables it.
pub fn act<'a>(label: &str, kind: ui::Kind, msg: Option<Msg>) -> Element<'a, Message> {
    let message = msg.map(send);
    let look = ui::tokens();
    focus::control(
        ui::button_of(label.to_owned(), kind).on_press_maybe(message.clone()),
        Spec::press(message),
        look.radius.l,
    )
}

/// A text field: dots while `secret` (passwords), else masked by presentation mode like every
/// input. Enter sends `submit`.
pub fn input<'a>(
    id: &'static str,
    placeholder: &str,
    value: &Typed,
    secret: bool,
    field: Field,
    submit: Option<Msg>,
) -> Element<'a, Message> {
    let look = ui::tokens();
    let widget = if secret {
        crate::present_view::secret_input(placeholder, value.as_str(), true)
    } else {
        crate::present_view::text_input(placeholder, value.as_str())
    };
    let mut widget = widget
        .id(id)
        .on_input(move |text| send(Msg::Input(field, Typed::new(text))))
        .size(look.font.body)
        .padding([look.space.m, look.space.l])
        .width(Length::Fill)
        .style(ui::input_style(look.radius.l));
    if let Some(submit) = submit {
        widget = widget.on_submit(send(submit));
    }
    focus::control(widget, Spec::text(id.into()), look.radius.l)
}

/// A label above a control, with an optional line of help below.
pub fn labeled<'a>(
    name: &str,
    control: Element<'a, Message>,
    help: Option<&str>,
) -> Element<'a, Message> {
    let look = ui::tokens();
    let mut col = column![ui::label(name.to_owned(), look.font.body, look.c.muted)]
        .spacing(look.space.xs)
        .width(Length::Fill);
    col = col.push(control);
    if let Some(help) = help {
        col = col.push(ui::label(help.to_owned(), look.font.small, look.c.muted));
    }
    col.into()
}

/// A tick box with its label; pressing it (or Space or Enter on it) flips it.
pub fn tick<'a>(label: &str, on: bool, which: Tick) -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let size = look.font.body * 1.25;
    let mark: Element<'a, Message> = if on {
        ui::icon(ui::Name::Check, size * 0.7, c.accent.on).into()
    } else {
        space::horizontal().into()
    };
    let boxed = container(mark)
        .width(size)
        .height(size)
        .center_x(size)
        .center_y(size)
        .style(move |_| {
            let look = ui::tokens();
            container::Style {
                background: on.then(|| look.c.accent.base.into()),
                border: Border {
                    color: if on { look.c.accent.base } else { look.c.muted },
                    width: 1.5,
                    radius: look.radius.s.into(),
                },
                ..container::Style::default()
            }
        });
    let flipped = send(Msg::Tick(which, !on));
    let item = button(
        row![
            boxed,
            ui::label(label.to_owned(), look.font.body, c.text).width(Length::Fill)
        ]
        .spacing(look.space.m)
        .align_y(Alignment::Center),
    )
    .on_press(flipped.clone())
    .padding(Padding::from([look.space.xs, look.space.xs]))
    .style(|_, status| {
        let look = ui::tokens();
        button::Style {
            background: matches!(status, button::Status::Hovered).then(|| look.c.raised.into()),
            text_color: look.c.text,
            border: Border {
                radius: look.radius.m.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    });
    focus::control(item, Spec::press(Some(flipped)), look.radius.m)
}

/// "1 GiB", "256 MiB".
pub fn memory_text(mem_kib: u32) -> String {
    if mem_kib >= 1024 * 1024 && mem_kib % (1024 * 1024) == 0 {
        format!("{} GiB", mem_kib / (1024 * 1024))
    } else if mem_kib >= 1024 {
        format!("{} MiB", mem_kib / 1024)
    } else {
        format!("{mem_kib} KiB")
    }
}

/// "≈ 0.8 s" (the decimal comma in German).
pub fn seconds_text(time: Duration) -> String {
    let tenths = (time.as_secs_f64() * 10.0).round() / 10.0;
    let text = format!("{tenths:.1}");
    let text = if crate::i18n::language() == crate::i18n::Lang::De {
        text.replace('.', ",")
    } else {
        text
    };
    format!("≈ {text} s")
}

/// What the card of a level says of the measured time.
fn time_line(shown: &Shown, params: Option<KdfParams>) -> String {
    let Some(params) = params else {
        return tr("your own values").to_owned();
    };
    match super::measured(shown, params) {
        None => tr("measuring …").to_owned(),
        Some(Some(time)) => seconds_text(time),
        Some(None) => tr("not enough memory here").to_owned(),
    }
}

/// The four cards "Standard, High, Maximum, Custom" (mockup 05).
pub fn level_cards<'a>(
    selected: Level,
    shown: &'a Shown,
    others: &[Level],
) -> Element<'a, Message> {
    let look = ui::tokens();
    let group = focus::new_group();
    let cards = Level::ALL.into_iter().map(|level| {
        let params = level.params();
        let on = level == selected;
        let unusable = params.is_some_and(|p| matches!(super::measured(shown, p), Some(None)));
        let c = &look.c;
        let mut body = column![
            ui::label(level.title(), look.font.heading, c.text).font(crate::fonts::UI_SEMIBOLD)
        ]
        .spacing(look.space.xxs);
        match params {
            Some(p) => {
                body = body.push(
                    ui::label(
                        format!("{} · {}×", memory_text(p.mem_kib), p.passes),
                        look.font.small,
                        c.muted,
                    )
                    .font(crate::fonts::TERMINAL_FONT),
                );
            }
            None => {
                body = body.push(ui::label(tr("free choice"), look.font.small, c.muted));
                body = body.push(ui::label(tr("for experts"), look.font.small, c.muted));
            }
        }
        let mut last = time_line(shown, params);
        if level == Level::High && params.is_some() {
            last = format!("{last} · {}", tr("recommended"));
        }
        if params.is_some() {
            body = body.push(ui::label(last, look.font.small, c.accent.text));
        }
        let message = (!unusable && others.contains(&level)).then(|| send(Msg::Level(level)));
        let card = button(body)
            .width(Length::Fill)
            .padding(Padding::from(look.space.m))
            .on_press_maybe(message.clone())
            .style(move |_, status| {
                let look = ui::tokens();
                let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
                button::Style {
                    background: Some(if on {
                        look.c.accent.soft.into()
                    } else if hot {
                        look.c.raised.into()
                    } else {
                        look.c.card.into()
                    }),
                    text_color: if unusable {
                        look.c.disabled
                    } else {
                        look.c.text
                    },
                    border: Border {
                        color: if on {
                            look.c.accent.base
                        } else {
                            look.c.border_strong
                        },
                        width: if on { 1.5 } else { 1.0 },
                        radius: look.radius.l.into(),
                    },
                    ..button::Style::default()
                }
            });
        focus::control(
            card,
            match message {
                Some(message) => Spec::radio(group, on, message),
                None => Spec::press(None),
            },
            look.radius.l,
        )
    });
    row(cards).spacing(look.space.m).into()
}

/// The strength bar of a typed password with its words.
pub fn strength_bar<'a>(password: &str) -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let Some((share, words)) = super::strength(password) else {
        return space::vertical().height(0).into();
    };
    let hue = if share < 0.35 {
        Hue::Danger
    } else if share < 0.6 {
        Hue::Warning
    } else {
        Hue::Success
    };
    let tone = hue.tone(&look);
    row![
        bar(share, tone.solid),
        ui::label(words, look.font.small, c.muted),
    ]
    .spacing(look.space.m)
    .align_y(Alignment::Center)
    .into()
}

/// A bar filled to `share` (0 to 1).
pub fn bar<'a>(share: f32, fill: iced::Color) -> Element<'a, Message> {
    let look = ui::tokens();
    let parts = (share.clamp(0.0, 1.0) * 1000.0) as u16;
    container(
        row![
            container(space::horizontal())
                .width(Length::FillPortion(parts.max(1)))
                .height(6)
                .style(ui::boxed(fill, fill, 0.0, look.radius.pill)),
            space::horizontal().width(Length::FillPortion(1000 - parts.min(999)))
        ]
        .width(Length::Fill),
    )
    .width(Length::FillPortion(3))
    .style(ui::boxed(look.c.inset, look.c.inset, 0.0, look.radius.pill))
    .into()
}

/// The progress of a long job: what it does and how far it is.
pub fn progress<'a>(shown: &Shown, what: &str) -> Element<'a, Message> {
    let look = ui::tokens();
    let (share, detail) = match shown.job.progress {
        Some(p) if p.total > 0 => {
            use crate::modules::secrets::vault2::Phase;
            let step = match p.phase {
                Phase::Encrypt => tr("Sealing the entries"),
                Phase::Verify => tr("Checking the new file"),
            };
            (
                p.done as f32 / p.total as f32,
                format!("{step}: {} / {}", p.done, p.total),
            )
        }
        _ => (0.02, tr("Working …").to_owned()),
    };
    column![
        ui::label(what.to_owned(), look.font.body, look.c.text),
        row![
            bar(share, look.c.accent.base),
            space::horizontal().width(Length::FillPortion(1))
        ],
        ui::label(detail, look.font.small, look.c.muted),
    ]
    .spacing(look.space.s)
    .into()
}

/// The groups of a recovery code in two rows of seven; dots while presentation mode is on, so
/// a picture or a recording never holds the code.
pub fn code_grid<'a>(code: &str) -> Element<'a, Message> {
    let look = ui::tokens();
    let hidden = crate::present_view::active();
    let groups: Vec<&str> = code.split('-').collect();
    let cell = |group: &str| -> Element<'a, Message> {
        let shown = if hidden { "••••" } else { group };
        container(
            crate::present_view::text(shown.to_owned())
                .size(look.font.heading)
                .font(crate::fonts::TERMINAL_FONT)
                .color(look.c.text),
        )
        .padding([look.space.s, look.space.m])
        .style(ui::boxed(
            look.c.inset,
            look.c.border_strong,
            1.0,
            look.radius.m,
        ))
        .into()
    };
    let mut rows = column![].spacing(look.space.s);
    for line in groups.chunks(7) {
        rows = rows.push(row(line.iter().map(|g| cell(g))).spacing(look.space.s));
    }
    rows.into()
}

/// A line of the summary: a check mark, the point in bold and its detail.
pub fn point<'a>(title: String, detail: String) -> Element<'a, Message> {
    let look = ui::tokens();
    row![
        ui::icon(ui::Name::Check, 16.0, look.c.success.text),
        column![
            ui::label(title, look.font.body, look.c.text).font(crate::fonts::UI_SEMIBOLD),
            ui::label(detail, look.font.small, look.c.muted),
        ]
        .spacing(look.space.xxs)
        .width(Length::Fill),
    ]
    .spacing(look.space.m)
    .into()
}

/// "{count} of {total}" style helper for the spare-key hint.
pub fn keys_text(count: usize) -> String {
    fill(
        tr("{count} security key(s) registered"),
        &[("count", &count.to_string())],
    )
}
