// SPDX-License-Identifier: GPL-3.0-or-later
//! The decoder card (SOC tools): the selected text, the decoders as buttons, the chain of steps
//! so far and the current result (text, or a hex dump for binary data). "Auto" takes the step
//! `decoder::suggest` names; every step's result can be decoded further, "Back" takes the last
//! step back, "Copy result" copies the result (binary as plain hex, which the Hex decoder reads
//! back). The model is `decoder.rs`; the app's part `decoder_app.rs`.
//!
//! Everything shown goes through `present_view`, so presentation mode masks a decoded host name
//! or token like the terminal does; the copy is masked as well (`App::copy_to_clipboard`).
//! Only a part of a large result is drawn ([`MAX_SHOWN_BYTES`] of text, [`MAX_DUMP_BYTES`] as
//! a hex dump); the copy covers all of it. Hidden characters (controls, bidi marks) are drawn
//! as `�` so a decoded text cannot reorder or hide what the card shows.
//!
//! The keys: Escape closes the card, Tab moves through the buttons, Enter and Space press the
//! focused one. Nothing here reaches a shell.

use crate::present_view::text;
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, responsive, row, scrollable};
use iced::{Element, Length, Padding, Task};

use crate::focus::{self, Effect, Scope, Spec};
use crate::i18n::tr;
use crate::modules::soc::decoder::{self, Chain, Decoder, Error, JwtInfo};
use crate::overlay::{self, CardKind, Place};
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::{clock, fonts};

/// Most bytes of a text result drawn.
pub const MAX_SHOWN_BYTES: usize = 32 * 1024;
/// Most bytes of a binary result drawn as a hex dump.
pub const MAX_DUMP_BYTES: usize = 4 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Decode the current result with this decoder.
    Decode(Decoder),
    /// The step the guess names.
    Auto,
    /// Take the last step back.
    Back,
    /// The current result to the clipboard.
    Copy,
    Close,
}

/// The open card.
#[derive(Debug)]
pub struct State {
    pub chain: Chain,
    /// Why the last step failed (cleared by the next one).
    pub error: Option<Error>,
    /// What the last copy did.
    pub note: Option<String>,
    pub focus: focus::Ring,
}

/// A result as the card draws it.
#[derive(Debug, PartialEq, Eq)]
pub struct Shown {
    pub text: String,
    /// It is binary: `text` is a hex dump.
    pub binary: bool,
    /// Only a part is drawn.
    pub cut: bool,
    /// Hidden characters were replaced.
    pub hidden: bool,
}

/// `bytes` as the card draws them: text with hidden characters replaced, or a hex dump; at most
/// [`MAX_SHOWN_BYTES`] of text or [`MAX_DUMP_BYTES`] dumped.
pub fn shown(bytes: &[u8]) -> Shown {
    if !decoder::is_text(bytes) {
        let (text, cut) = decoder::hex_dump(bytes, MAX_DUMP_BYTES);
        return Shown {
            text,
            binary: true,
            cut,
            hidden: false,
        };
    }
    let all = String::from_utf8_lossy(bytes);
    let part = crate::cleantext::cut_bytes(&all, MAX_SHOWN_BYTES);
    let mut hidden = false;
    let text = part
        .chars()
        .map(|c| {
            if c != '\n' && c != '\t' && crate::cleantext::is_hidden(c) {
                hidden = true;
                '\u{fffd}'
            } else {
                c
            }
        })
        .collect();
    Shown {
        text,
        binary: false,
        cut: part.len() < all.len(),
        hidden,
    }
}

/// What "Copy result" copies: the text as it is, binary data as plain lower-case hex.
pub fn copied(bytes: &[u8]) -> String {
    if decoder::is_text(bytes) {
        String::from_utf8_lossy(bytes).into_owned()
    } else {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }
}

impl State {
    /// The card for the selected `text`.
    pub fn new(text: &str) -> Self {
        Self {
            chain: Chain::new(text),
            error: None,
            note: None,
            focus: focus::Ring::starting_at(0),
        }
    }

    /// Handles the card's own messages (not Copy and Close, which need the app).
    pub fn apply(&mut self, message: &Msg) {
        self.note = None;
        match message {
            Msg::Decode(decoder) => self.error = self.chain.push(*decoder).err(),
            Msg::Auto => {
                self.error = match self.chain.suggestion() {
                    Some(decoder) => self.chain.push(decoder).err(),
                    None => Some(Error::NothingEncoded),
                }
            }
            Msg::Back => {
                self.error = None;
                self.chain.pop();
            }
            Msg::Copy | Msg::Close => {}
        }
    }

    /// The text for "Copy result", and the note saying so.
    pub fn copy(&mut self) -> String {
        let bytes = self.chain.current();
        self.note = Some(if decoder::is_text(bytes) {
            crate::modules::mt("soc", "result-copied").to_owned()
        } else {
            crate::modules::mt("soc", "result-copied-as-hex").to_owned()
        });
        copied(bytes)
    }

    /// Feeds a key: Escape closes the card; Tab moves between the buttons, Enter and Space press
    /// the focused one.
    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> (Option<Msg>, Task<Msg>) {
        if matches!(key, Key::Named(Named::Escape)) {
            return (Some(Msg::Close), Task::none());
        }
        let slots = focus::slots(Scope::Decoder);
        match self.focus.key(key, modifiers, &slots) {
            Effect::Moved => {
                let task = self
                    .focus
                    .current()
                    .map_or_else(Task::none, |index| focus::move_task(&slots, index));
                (None, task)
            }
            Effect::Press(index) | Effect::Choose(index) => {
                (focus::press::<Msg>(Scope::Decoder, index), Task::none())
            }
            Effect::Adjust(..) | Effect::Ignored => (None, Task::none()),
        }
    }
}

/// "Selection → Base64 → Gzip".
fn path(chain: &Chain) -> String {
    let mut parts = vec![crate::modules::mt("soc", "selection")];
    parts.extend(chain.steps.iter().map(|step| tr(step.decoder.label())));
    parts.join(" → ")
}

/// "12 bytes · text" or "1,024 bytes · binary".
fn size_label(bytes: &[u8]) -> String {
    let size = crate::modules::mtn("soc", "count-bytes", bytes.len());
    let kind = if decoder::is_text(bytes) {
        crate::modules::mt("soc", "text")
    } else {
        crate::modules::mt("soc", "binary")
    };
    format!("{size} · {kind}")
}

/// The lines about a JWT: its `alg`, that the signature is not verified, its times.
fn jwt_lines(info: &JwtInfo) -> Vec<String> {
    let mut lines = vec![crate::modules::mta(
        "soc",
        "algorithm-alg-alg",
        &[("alg", info.alg.as_deref().unwrap_or("–"))],
    )];
    lines.push(if info.signature_bytes == 0 {
        crate::modules::mt("soc", "no-signature-nothing-was-verified").to_owned()
    } else {
        crate::modules::mta(
            "soc",
            "signature-count-bytes-not-verified-anyone",
            &[("count", &info.signature_bytes.to_string())],
        )
    });
    for (claim, at) in &info.times {
        lines.push(format!(
            "{claim}: {} UTC",
            clock::fmt_date_time(*at, None, 0)
        ));
    }
    lines
}

fn button<'a>(label: String, kind: ButtonKind, message: Option<Msg>) -> Element<'a, Msg> {
    focus::control(
        overlay::compact_action(label, kind, message.clone()),
        Spec::press(message),
        dim::radius_button(),
    )
}

fn panel<'a>(state: &'a State, width: f32, result_height: f32, anim: f32) -> Element<'a, Msg> {
    let content = focus::scoped(Scope::Decoder, state.focus.shown(), || {
        let t = theme::tokens();
        let chain = &state.chain;
        let current = chain.current();
        let head = row![
            overlay::title_sized(crate::modules::mt("soc", "decode"), dim::font_title()),
            overlay::pill(crate::modules::mt("soc", "local-only"), PillKind::Verdigris),
            iced::widget::space::horizontal(),
            text(size_label(current))
                .size(dim::font_small())
                .color(t.text_weak),
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
        let steps = text(path(chain))
            .size(dim::font_small())
            .color(t.text_secondary);
        let room = !chain.cut && chain.steps.len() < decoder::MAX_STEPS;
        let suggestion = chain.suggestion();
        let auto_label = match suggestion {
            Some(decoder) => {
                crate::modules::mta("soc", "auto-decoder", &[("decoder", tr(decoder.label()))])
            }
            None => crate::modules::mt("soc", "auto-nothing-fits").to_owned(),
        };
        let mut buttons: Vec<Element<'a, Msg>> = vec![button(
            auto_label,
            ButtonKind::Primary,
            suggestion.map(|_| Msg::Auto),
        )];
        buttons.extend(Decoder::ALL.into_iter().map(|decoder| {
            button(
                tr(decoder.label()).to_owned(),
                ButtonKind::Secondary,
                room.then_some(Msg::Decode(decoder)),
            )
        }));
        let decoders = iced::widget::Row::with_children(buttons)
            .spacing(dim::space_s())
            .wrap()
            .vertical_spacing(dim::space_s());
        let shown = shown(current);
        let result = text(shown.text)
            .size(dim::font_small())
            .font(fonts::TERMINAL_FONT)
            .color(t.text)
            .wrapping(if shown.binary {
                text::Wrapping::None
            } else {
                text::Wrapping::WordOrGlyph
            });
        let result = scrollable(container(result).padding(Padding {
            right: dim::space_l(),
            bottom: dim::space_s(),
            ..Padding::ZERO
        }))
        .direction(iced::widget::scrollable::Direction::Both {
            vertical: theme::scrollbar(),
            horizontal: theme::scrollbar(),
        })
        .style(theme::scrollbar_style)
        .width(Length::Fill);
        let result = overlay::inset(result)
            .padding(dim::space_s())
            .width(Length::Fill)
            .max_height(result_height);
        let mut body = column![head, steps, decoders].spacing(dim::space_m());
        if let Some(info) = chain.steps.last().and_then(|step| step.output.jwt.as_ref()) {
            let mut lines = column![].spacing(dim::space_xs());
            for (index, line) in jwt_lines(info).into_iter().enumerate() {
                let color = if index == 1 {
                    t.copper_text
                } else {
                    t.text_secondary
                };
                lines = lines.push(text(line).size(dim::font_small()).color(color));
            }
            body = body.push(lines);
        }
        body = body.push(result);
        if let Some(error) = state.error {
            body = body.push(overlay::hint_colored(tr(error.text()), t.live_text));
        }
        if chain.cut {
            body = body.push(overlay::hint_colored(
                tr(Error::InputTooLarge.text()),
                t.copper_text,
            ));
        }
        if shown.cut {
            body = body.push(overlay::hint(if shown.binary {
                crate::modules::mt("soc", "only-the-first-4-kib-are-shown-as-a-hex")
            } else {
                crate::modules::mt("soc", "only-the-first-32-kib-are-shown-copy-result")
            }));
        }
        if shown.hidden {
            body = body.push(overlay::hint(crate::modules::mt(
                "soc",
                "hidden-characters-controls-direction-marks",
            )));
        }
        let mut buttons = row![overlay::key_hint("Esc", crate::modules::mt("soc", "close"))]
            .spacing(dim::space_m())
            .align_y(iced::Alignment::Center);
        if let Some(note) = &state.note {
            buttons = buttons.push(
                text(note.clone())
                    .size(dim::font_small())
                    .color(t.text_secondary),
            );
        }
        buttons = buttons
            .push(iced::widget::space::horizontal())
            .push(button(
                crate::modules::mt("soc", "back").to_owned(),
                ButtonKind::Secondary,
                (!chain.steps.is_empty()).then_some(Msg::Back),
            ))
            .push(button(
                crate::modules::mt("soc", "copy-result").to_owned(),
                ButtonKind::Secondary,
                Some(Msg::Copy),
            ))
            .push(button(
                crate::modules::mt("soc", "close-2").to_owned(),
                ButtonKind::Primary,
                Some(Msg::Close),
            ));
        column![body, buttons].spacing(dim::scaled(18.0))
    });
    overlay::card(content, CardKind::Panel, anim)
        .padding(dim::scaled(22.0))
        .width(Length::Fixed(width))
        .into()
}

/// The modal card over the whole window.
pub fn view(state: &State, anim: f32) -> Element<'_, Msg> {
    responsive(move |window| {
        let width = dim::scaled(900.0).min((window.width - 2.0 * dim::scaled(24.0)).max(0.0));
        let result_height =
            (window.height - dim::scaled(2.0 * 40.0 + 300.0)).max(dim::scaled(120.0));
        overlay::modal(
            panel(state, width, result_height, anim),
            Place::Center,
            Some(Msg::Close),
            anim,
        )
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{set_language, Lang};

    #[test]
    fn text_binary_and_hidden_characters_are_drawn_safely() {
        let plain = shown(b"hello\nworld");
        assert_eq!(
            (plain.text.as_str(), plain.binary, plain.cut),
            ("hello\nworld", false, false)
        );
        let binary = shown(&[0, 1, 2, 0xff]);
        assert!(binary.binary && binary.text.starts_with("00000000  00 01 02 ff"));
        // A right-to-left override is shown, not obeyed.
        let tricky = shown("evil\u{202e}gpj.exe".as_bytes());
        assert!(tricky.hidden);
        assert_eq!(tricky.text, "evil\u{fffd}gpj.exe");
        let big = shown(&vec![b'a'; MAX_SHOWN_BYTES + 10]);
        assert!(big.cut);
        assert_eq!(big.text.len(), MAX_SHOWN_BYTES);
        let big = shown(&vec![0u8; MAX_DUMP_BYTES + 1]);
        assert!(big.cut && big.binary);
        assert_eq!(copied(&[0xff, 0x00]), "ff00");
        assert_eq!(copied(b"text"), "text");
    }

    #[test]
    fn messages_step_auto_back_and_copy() {
        set_language(Lang::En);
        let mut state = State::new("aGVsbG8gd29ybGQ=");
        state.apply(&Msg::Auto);
        assert_eq!(state.chain.current(), b"hello world");
        assert_eq!(state.error, None);
        state.apply(&Msg::Auto);
        assert_eq!(state.error, Some(Error::NothingEncoded));
        state.apply(&Msg::Decode(Decoder::Hex));
        assert_eq!(state.error, Some(Error::BadCharacters));
        assert_eq!(state.copy(), "hello world");
        assert_eq!(state.note.as_deref(), Some("Result copied."));
        state.apply(&Msg::Back);
        assert_eq!(state.chain.current(), b"aGVsbG8gd29ybGQ=");
        assert_eq!(state.note, None);
        assert_eq!(path(&state.chain), "Selection");
        state.apply(&Msg::Decode(Decoder::Base64));
        assert_eq!(path(&state.chain), "Selection → Base64");
    }

    #[test]
    fn escape_closes() {
        let mut state = State::new("x");
        let (message, _) = state.key(&Key::Named(Named::Escape), Modifiers::empty());
        assert_eq!(message, Some(Msg::Close));
    }

    #[test]
    fn the_view_builds_in_both_languages_and_every_scheme() {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                set_language(Lang::En);
            }
        }
        let _reset = Reset;
        let _ = crate::view::measure_cell(14.0);
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJvcHMiLCJleHAiOjE3NjcwNTY0MDB9.c2ln";
        let mut decoded = State::new(jwt);
        decoded.apply(&Msg::Auto);
        assert!(decoded.chain.steps[0].output.jwt.is_some());
        let mut binary = State::new("AAECAw==");
        binary.apply(&Msg::Decode(Decoder::Base64));
        let mut failed = State::new("plain");
        failed.apply(&Msg::Decode(Decoder::Gzip));
        let _ = failed.copy();
        for lang in [Lang::En, Lang::De] {
            set_language(lang);
            assert!(!jwt_lines(decoded.chain.steps[0].output.jwt.as_ref().unwrap()).is_empty());
            for scheme in crate::schemes::BUILT_IN {
                crate::colors::set_scheme(scheme);
                for card in [&decoded, &binary, &failed] {
                    let _: Element<'_, Msg> = view(card, 1.0);
                    let _: Element<'_, Msg> = panel(card, 800.0, 300.0, 0.5);
                }
            }
        }
        crate::colors::set_scheme(crate::colors::Scheme::PatinaDark);
    }
}
