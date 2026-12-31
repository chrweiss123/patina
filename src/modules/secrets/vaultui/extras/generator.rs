// SPDX-License-Identifier: GPL-3.0-or-later
//! The password generator: a popover the editor embeds next to the value field. Length and
//! classes, "no look-alikes", or a passphrase; the entropy in bits is shown live. "Copy" goes
//! through the application's copy (cleared from the clipboard again), "Fill" puts the value
//! into the editor. The value lives in a [`Typed`] and goes when the popover closes.

use iced::widget::{column, container, row, space};
use iced::{Alignment, Element, Length};

use super::{press, send, Msg};
use crate::fonts;
use crate::i18n::tr;
use crate::modules::secrets::settings::{Shown, Typed};
use crate::modules::secrets::tools::generator::{
    self as tools, GenError, PassphraseSpec, PasswordSpec, MAX_LENGTH, MAX_WORDS, MIN_LENGTH,
    MIN_WORDS,
};
use crate::settings_ui::Message;
use crate::ui::{self, label, Hue, Kind, Name};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Password,
    Passphrase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Lower,
    Upper,
    Digits,
    Symbols,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Separator {
    Dash,
    Dot,
    Space,
    None,
}

impl Separator {
    const ALL: [Separator; 4] = [
        Separator::Dash,
        Separator::Dot,
        Separator::Space,
        Separator::None,
    ];

    fn text(self) -> &'static str {
        match self {
            Separator::Dash => "-",
            Separator::Dot => ".",
            Separator::Space => " ",
            Separator::None => "",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Separator::Dash => "-",
            Separator::Dot => ".",
            Separator::Space => tr("space"),
            Separator::None => tr("none"),
        }
    }
}

#[derive(Debug)]
pub struct Generator {
    mode: Mode,
    password: PasswordSpec,
    phrase: PassphraseSpec,
    separator: Separator,
    value: Option<Typed>,
    error: Option<GenError>,
}

impl Generator {
    pub fn new() -> Generator {
        let mut generator = Generator {
            mode: Mode::Password,
            password: PasswordSpec::default(),
            phrase: PassphraseSpec::default(),
            separator: Separator::Dash,
            value: None,
            error: None,
        };
        generator.generate();
        generator
    }

    pub fn value(&self) -> Option<&Typed> {
        self.value.as_ref()
    }

    pub fn into_value(self) -> Option<Typed> {
        self.value
    }

    fn generate(&mut self) {
        let made = match self.mode {
            Mode::Password => tools::password(&self.password),
            Mode::Passphrase => tools::passphrase(&self.phrase),
        };
        match made {
            Ok(value) => {
                self.value = Some(Typed::new(value.as_str().unwrap_or_default().to_owned()));
                self.error = None;
            }
            Err(err) => {
                self.value = None;
                self.error = Some(err);
            }
        }
    }

    pub fn entropy_bits(&self) -> f64 {
        match self.mode {
            Mode::Password => self.password.entropy_bits(),
            Mode::Passphrase => self.phrase.entropy_bits(),
        }
    }

    /// Whether `msg` was a generator setting (then a new value is made).
    pub fn update(&mut self, msg: &Msg) -> bool {
        match msg {
            Msg::GenMode(mode) => self.mode = *mode,
            Msg::GenLength(n) => self.password.length = (*n).clamp(MIN_LENGTH, MAX_LENGTH),
            Msg::GenClass(class, on) => match class {
                Class::Lower => self.password.lower = *on,
                Class::Upper => self.password.upper = *on,
                Class::Digits => self.password.digits = *on,
                Class::Symbols => self.password.symbols = *on,
            },
            Msg::GenNoLookalike(on) => self.password.no_ambiguous = *on,
            Msg::GenWords(n) => self.phrase.words = (*n).clamp(MIN_WORDS, MAX_WORDS),
            Msg::GenSeparator(sep) => {
                self.separator = *sep;
                self.phrase.separator = sep.text().to_owned();
            }
            Msg::GenCapital(on) => self.phrase.capitalize = *on,
            Msg::GenNumber(on) => self.phrase.number = *on,
            Msg::GenNew => {}
            _ => return false,
        }
        self.generate();
        true
    }
}

/// The button next to the value field: opens the generator.
pub fn generator_button<'a>() -> Element<'a, Message> {
    crate::focus::control(
        ui::icon_button(
            Name::Refresh,
            tr("Generate a password"),
            Kind::Secondary,
            Some(send(Msg::GenOpen)),
        ),
        crate::focus::Spec::press(Some(send(Msg::GenOpen))),
        ui::tokens().radius.l,
    )
}

/// A strong random value for "Rotate" (the default password of the generator).
pub fn quick_password() -> Typed {
    tools::password(&PasswordSpec::default())
        .map(|value| Typed::new(value.as_str().unwrap_or_default().to_owned()))
        .unwrap_or_default()
}

fn check<'a>(text: &str, on: bool, msg: impl Fn(bool) -> Msg + 'a) -> Element<'a, Message> {
    let flipped = send(msg(!on));
    let look = ui::tokens();
    crate::focus::control(
        ui::toggle_labeled(text.to_owned(), on, false, move |v| send(msg(v))),
        crate::focus::Spec::press(Some(flipped)),
        look.radius.pill,
    )
}

fn stepper<'a>(
    value: usize,
    min: usize,
    max: usize,
    msg: fn(usize) -> Msg,
) -> Element<'a, Message> {
    let minus = (value > min).then(|| send(msg(value - 1)));
    let plus = (value < max).then(|| send(msg(value + 1)));
    crate::settings_pages::stepper(
        crate::settings_pages::stepper_value(value.to_string(), 44.0),
        None,
        minus,
        plus,
        false,
    )
}

fn entropy_text(bits: f64) -> (String, Hue) {
    let hue = if bits >= 100.0 {
        Hue::Success
    } else if bits >= 64.0 {
        Hue::Info
    } else {
        Hue::Warning
    };
    (
        crate::i18n::fill(tr("about {bits} bits"), &[("bits", &format!("{bits:.0}"))]),
        hue,
    )
}

/// The popover (`None`: closed). Embedded below the value field of the editor.
pub fn generator_popover<'a>(
    state: &'a super::State,
    _shown: &'a Shown,
) -> Option<Element<'a, Message>> {
    let generator = state.generator.as_ref()?;
    let look = ui::tokens();
    let c = &look.c;
    let modes = ui::Segmented::new(
        vec![
            (Mode::Password, tr("Password").to_owned()),
            (Mode::Passphrase, tr("Passphrase").to_owned()),
        ],
        generator.mode,
        |mode| send(Msg::GenMode(mode)),
    )
    .focus_group(crate::focus::new_group())
    .compact();
    let mut options = column![].spacing(look.space.m);
    match generator.mode {
        Mode::Password => {
            let spec = &generator.password;
            options = options
                .push(
                    row![
                        label(tr("Length"), look.font.body, c.text),
                        space::horizontal(),
                        stepper(spec.length, MIN_LENGTH, MAX_LENGTH, Msg::GenLength),
                    ]
                    .align_y(Alignment::Center),
                )
                .push(
                    row![
                        check(tr("a–z"), spec.lower, |on| Msg::GenClass(
                            Class::Lower,
                            on
                        )),
                        check(tr("A–Z"), spec.upper, |on| Msg::GenClass(
                            Class::Upper,
                            on
                        )),
                        check(tr("0–9"), spec.digits, |on| Msg::GenClass(
                            Class::Digits,
                            on
                        )),
                        check(tr("Symbols"), spec.symbols, |on| Msg::GenClass(
                            Class::Symbols,
                            on
                        )),
                    ]
                    .spacing(look.space.l)
                    .wrap(),
                )
                .push(check(
                    tr("No look-alike characters (0 O 1 l I)"),
                    spec.no_ambiguous,
                    Msg::GenNoLookalike,
                ));
        }
        Mode::Passphrase => {
            let spec = &generator.phrase;
            options = options
                .push(
                    row![
                        label(tr("Words"), look.font.body, c.text),
                        space::horizontal(),
                        stepper(spec.words, MIN_WORDS, MAX_WORDS, Msg::GenWords),
                    ]
                    .align_y(Alignment::Center),
                )
                .push(
                    row![
                        label(tr("Separator"), look.font.body, c.text),
                        space::horizontal(),
                        crate::settings_pages::segmented_of(
                            Separator::ALL
                                .iter()
                                .map(|sep| (*sep, sep.name().to_owned()))
                                .collect(),
                            generator.separator,
                            |sep| send(Msg::GenSeparator(sep)),
                        ),
                    ]
                    .align_y(Alignment::Center),
                )
                .push(
                    row![
                        check(tr("Capital letters"), spec.capitalize, Msg::GenCapital),
                        check(tr("A digit at the end"), spec.number, Msg::GenNumber),
                    ]
                    .spacing(look.space.l)
                    .wrap(),
                );
        }
    }
    let shown_value: Element<'a, Message> = match (&generator.value, &generator.error) {
        // Presentation mode hides it like any secret.
        (Some(_), _) if crate::present_view::active() => {
            label("••••••••••••••••", look.font.mono, c.text)
                .font(fonts::TERMINAL_FONT)
                .into()
        }
        (Some(value), _) => crate::present_view::text(value.as_str().to_owned())
            .size(look.font.mono)
            .font(fonts::TERMINAL_FONT)
            .color(c.text)
            .into(),
        (None, Some(err)) => label(err.to_string(), look.font.body, c.danger.text).into(),
        (None, None) => space::horizontal().into(),
    };
    let (bits, hue) = entropy_text(generator.entropy_bits());
    let value_box = container(
        row![
            container(shown_value).width(Length::Fill),
            ui::badge(bits, hue),
        ]
        .spacing(look.space.m)
        .align_y(Alignment::Center),
    )
    .padding(look.space.m)
    .width(Length::Fill)
    .style(ui::boxed(c.inset, c.border_strong, 1.0, look.radius.l));
    let ready = generator.value.is_some();
    let buttons = row![
        crate::focus::control(
            ui::icon_button(
                Name::Refresh,
                tr("Generate another"),
                Kind::Secondary,
                Some(send(Msg::GenNew)),
            ),
            crate::focus::Spec::press(Some(send(Msg::GenNew))),
            look.radius.l,
        ),
        space::horizontal(),
        press(tr("Close"), Kind::Secondary, Some(send(Msg::GenClose))),
        press(
            tr("Copy"),
            Kind::Secondary,
            ready.then(|| send(Msg::GenCopy))
        ),
        press(
            tr("Use this value"),
            Kind::Primary,
            ready.then(|| send(Msg::GenFill)),
        ),
    ]
    .spacing(look.space.s)
    .align_y(Alignment::Center);
    let body = column![modes, options, value_box, buttons].spacing(look.space.l);
    Some(
        ui::Card::new(body)
            .title(tr("Password generator"))
            .subtitle(tr(
                "The value is made here from the system's random numbers and is not kept.",
            ))
            .into(),
    )
}
