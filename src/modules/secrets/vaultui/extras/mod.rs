// SPDX-License-Identifier: GPL-3.0-or-later
//! The extras of the Secrets page: health check, password generator, rotation reminders and the
//! access log. Never a value in a view, a message or `Debug`: findings and log lines hold names
//! and numbers; a generated password lives in a [`Typed`] (wiped when it is dropped).
//!
//! * `health`: the card "Health check" (counts, findings that open the entry);
//! * `generator`: the popover the editor embeds, [`generator_button`], [`quick_password`];
//! * `rotation`: [`rotation_field`] for the editor, the global summary line;
//! * `log`: the card "Access log" (filters, bounded rows, clear with confirmation).

use iced::Element;

use crate::modules::secrets::settings::{Shown, Typed};
use crate::modules::secrets::tools::health::Report;
use crate::settings_ui::Message;

#[cfg(not(fuzzing))]
pub mod app;
pub mod de;
mod generator;
mod health;
mod log;
mod rotation;

pub use generator::{generator_button, generator_popover, quick_password};
pub use rotation::rotation_field;

/// What the application tells the extras (data only).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtrasShown {
    /// `[secrets] rotation_days`: the global limit for old secrets (0: off).
    pub rotation_days: u32,
}

#[derive(Debug, Default)]
pub struct State {
    health: Option<health::Checked>,
    generator: Option<generator::Generator>,
    log: log::LogView,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    CheckHealth,
    /// A finding was clicked: its entry opens in the editor.
    OpenFinding(String),
    GenOpen,
    GenClose,
    GenMode(generator::Mode),
    GenLength(usize),
    GenClass(generator::Class, bool),
    GenNoLookalike(bool),
    GenWords(usize),
    GenSeparator(generator::Separator),
    GenCapital(bool),
    GenNumber(bool),
    GenNew,
    GenCopy,
    GenFill,
    LogToggle,
    LogRefresh,
    LogSecret(String),
    LogCaller(String),
    LogOutcome(log::Outcome),
    LogAskClear,
    LogCancelClear,
    LogClear,
}

/// What the extras want done. `Open` and `Fill` are handled by the page itself (it opens the
/// editor and sets its value); the rest by the application (`app.rs`).
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Open(String),
    Fill(Typed),
    Copy(Typed),
    CheckHealth,
    LoadLog,
    ClearLog,
}

impl State {
    pub fn update(&mut self, msg: Msg, _shown: &Shown) -> Option<Request> {
        match msg {
            Msg::CheckHealth => return Some(Request::CheckHealth),
            Msg::OpenFinding(name) => return Some(Request::Open(name)),
            Msg::GenOpen => self.generator = Some(generator::Generator::new()),
            Msg::GenClose => self.generator = None,
            Msg::GenFill => {
                // Nothing to fill (a setting made no value): the popover stays.
                self.generator.as_ref()?.value()?;
                let value = self.generator.take()?.into_value()?;
                return Some(Request::Fill(value));
            }
            Msg::GenCopy => return self.generator.as_ref()?.value().cloned().map(Request::Copy),
            Msg::LogToggle => {
                self.log.open = !self.log.open;
                self.log.confirm_clear = false;
                if self.log.open {
                    return Some(Request::LoadLog);
                }
                self.log.lines.clear();
            }
            Msg::LogRefresh => return Some(Request::LoadLog),
            Msg::LogClear => {
                if std::mem::take(&mut self.log.confirm_clear) {
                    return Some(Request::ClearLog);
                }
            }
            other => {
                if let Some(generator) = &mut self.generator {
                    if generator.update(&other) {
                        return None;
                    }
                }
                self.log.update(other);
            }
        }
        None
    }

    /// The vault locked: findings, the generated value, the log and what was typed go.
    pub fn locked(&mut self) {
        *self = State::default();
    }

    /// The result of "Check now" (`at`: Unix seconds).
    pub fn set_report(&mut self, report: Report, at: u64) {
        self.health = Some(health::Checked { report, at });
    }

    /// The access log as the application read it (newest first).
    pub fn set_log(&mut self, records: &[crate::modules::secrets::access::log::Record]) {
        self.log.lines = log::lines_of(records);
    }

    /// The popover is open.
    pub fn generator_open(&self) -> bool {
        self.generator.is_some()
    }

    /// The cards the page shows below the table: the health check and the access log.
    pub fn cards<'a>(&'a self, shown: &'a Shown) -> Vec<Element<'a, Message>> {
        vec![
            health::card(self.health.as_ref(), &shown.extras),
            log::card(&self.log),
        ]
    }
}

// ----- helpers shared by the views -------------------------------------------------------

fn send(msg: Msg) -> Message {
    Message::Secrets(crate::modules::secrets::settings::Msg::Extras(msg))
}

/// A name or path as shown: "••••" while presentation mode is on.
fn hide(text: &str) -> String {
    if crate::present_view::active() {
        "••••".to_owned()
    } else {
        text.to_owned()
    }
}

/// A button in the keyboard focus.
fn press<'a>(label: &str, kind: crate::ui::Kind, message: Option<Message>) -> Element<'a, Message> {
    crate::focus::control(
        crate::ui::button_of(label.to_owned(), kind).on_press_maybe(message.clone()),
        crate::focus::Spec::press(message),
        crate::ui::tokens().radius.l,
    )
}

#[cfg(test)]
mod tests;
