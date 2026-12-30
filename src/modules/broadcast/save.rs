// SPDX-License-Identifier: GPL-3.0-or-later
//! The card "Save broadcast selection" ("Save selection…" in the broadcast menu): a name, the
//! hosts and the patterns of the running broadcast, which the user can change before saving.
//! A selection is saved as host names and patterns, not as panes (see `broadcast_saved.rs`).
//!
//! Keys: Enter in a field saves, Tab and Shift+Tab move between the fields, Escape cancels.

use crate::present_view::text_input;
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, responsive, row, space};
use iced::{Element, Length, Size, Task};

use crate::i18n::fill;
use crate::icons::Glyph;
use crate::modules::broadcast::saved::{self as broadcast_saved, Selection};
use crate::overlay::{self, CardKind, Place};
use crate::theme::{self, dim, ButtonKind, PillKind};

/// The ids of the three fields, in Tab order.
const FIELDS: [&str; 3] = [
    "broadcast-save-name",
    "broadcast-save-hosts",
    "broadcast-save-patterns",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Name(String),
    Hosts(String),
    Patterns(String),
    /// "Save" / "Replace selection", or Enter in a field.
    Save,
    /// "Cancel" or a click beside the card.
    Cancel,
}

/// What the app has to do after a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Save(Selection),
    Cancel,
}

/// The open card.
#[derive(Clone, Debug)]
pub struct SaveCard {
    pub name: String,
    /// Host names, comma separated.
    pub hosts: String,
    /// Patterns, comma separated.
    pub patterns: String,
    /// Members that have no host name and no pattern takes in: they are not saved.
    pub left_out: usize,
    /// The names already saved (a name among them is replaced).
    pub known: Vec<String>,
    pub error: Option<String>,
    /// The field Tab moves on from.
    field: usize,
}

impl SaveCard {
    pub fn new(hosts: &[String], patterns: &[String], left_out: usize, known: Vec<String>) -> Self {
        Self {
            name: String::new(),
            hosts: hosts.join(", "),
            patterns: patterns.join(", "),
            left_out,
            known,
            error: None,
            field: 0,
        }
    }

    /// The task that puts the text cursor into the name field.
    pub fn focus_first() -> Task<Msg> {
        iced::widget::operation::focus(iced::widget::Id::new(FIELDS[0]))
    }

    /// A selection of this name exists already (it is replaced).
    pub fn replaces(&self) -> bool {
        self.known
            .iter()
            .any(|known| broadcast_saved::same_name(known, &self.name))
    }

    pub fn update(&mut self, msg: Msg) -> Outcome {
        match msg {
            Msg::Name(name) => {
                self.name = name;
                self.field = 0;
            }
            Msg::Hosts(hosts) => {
                self.hosts = hosts;
                self.field = 1;
            }
            Msg::Patterns(patterns) => {
                self.patterns = patterns;
                self.field = 2;
            }
            Msg::Save => {
                return match broadcast_saved::from_texts(&self.name, &self.hosts, &self.patterns) {
                    Ok(selection) => Outcome::Save(selection),
                    Err(err) => {
                        self.error = Some(err);
                        Outcome::Nothing
                    }
                }
            }
            Msg::Cancel => return Outcome::Cancel,
        }
        self.error = None;
        Outcome::Nothing
    }

    /// Keys the fields did not take: Escape cancels, Tab and Shift+Tab move the text cursor.
    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> (Outcome, Task<Msg>) {
        match key {
            Key::Named(Named::Escape) => (Outcome::Cancel, Task::none()),
            Key::Named(Named::Tab) if !modifiers.control() && !modifiers.alt() => {
                let count = FIELDS.len();
                self.field = if modifiers.shift() {
                    (self.field + count - 1) % count
                } else {
                    (self.field + 1) % count
                };
                (
                    Outcome::Nothing,
                    iced::widget::operation::focus(iced::widget::Id::new(FIELDS[self.field])),
                )
            }
            _ => (Outcome::Nothing, Task::none()),
        }
    }

    fn field<'a>(
        &self,
        index: usize,
        label: &str,
        placeholder: &str,
        value: &'a str,
        on_input: fn(String) -> Msg,
    ) -> Element<'a, Msg> {
        let input = text_input(placeholder, value)
            .id(iced::widget::Id::new(FIELDS[index]))
            .on_input(on_input)
            .on_submit(Msg::Save)
            .size(dim::font_ui())
            .padding(dim::space_m())
            .width(Length::Fill)
            .style(overlay::input_style(dim::radius_button()));
        overlay::labeled(label.to_owned(), input)
    }

    fn panel(&self, width: f32, anim: f32) -> Element<'_, Msg> {
        let t = theme::tokens();
        let header = row![
            overlay::icon_tile(Glyph::Broadcast, PillKind::Copper),
            overlay::title_sized(
                crate::modules::mt("broadcast", "save-broadcast-selection"),
                dim::scaled(17.0)
            ),
        ]
        .spacing(dim::space_l())
        .align_y(iced::Alignment::Center);
        let mut body = column![
            header,
            overlay::hint(crate::modules::mt(
                "broadcast",
                "saved-as-host-names-and-patterns-not-as"
            )),
            self.field(
                0,
                crate::modules::mt("broadcast", "name"),
                crate::modules::mt("broadcast", "e-g-dns-live"),
                &self.name,
                Msg::Name
            ),
            self.field(
                1,
                crate::modules::mt("broadcast", "hosts"),
                crate::modules::mt("broadcast", "separated-by-commas-or-spaces"),
                &self.hosts,
                Msg::Hosts
            ),
            self.field(
                2,
                crate::modules::mt("broadcast", "patterns"),
                "*-live-*, dns-*",
                &self.patterns,
                Msg::Patterns
            ),
        ]
        .spacing(dim::space_l());
        if self.left_out > 0 {
            body = body.push(overlay::hint_colored(
                fill(
                    if self.left_out == 1 {
                        crate::modules::mt("broadcast", "t-1-pane-without-a-host-name-is-left-out")
                    } else {
                        crate::modules::mtt(
                            "broadcast",
                            "count-panes-without-a-host-name-are-left-out",
                        )
                    },
                    &[("count", &self.left_out.to_string())],
                ),
                t.copper_text,
            ));
        }
        if let Some(error) = &self.error {
            body = body.push(overlay::hint_colored(error.clone(), t.live_text));
        }
        let primary = if self.replaces() {
            crate::modules::mt("broadcast", "replace-selection")
        } else {
            crate::modules::mt("broadcast", "save")
        };
        let buttons = row![
            space::horizontal(),
            overlay::action(
                crate::modules::mt("broadcast", "cancel"),
                ButtonKind::Secondary,
                Some(Msg::Cancel)
            ),
            overlay::action(primary, ButtonKind::Copper, Some(Msg::Save)),
        ]
        .spacing(dim::space_m());
        let content = container(body.push(buttons)).padding(dim::scaled(22.0));
        overlay::card(content, CardKind::Panel, anim)
            .width(Length::Fixed(width))
            .into()
    }

    /// The modal card over the whole window.
    pub fn view(&self, anim: f32) -> Element<'_, Msg> {
        responsive(move |window: Size| {
            let width = dim::scaled(520.0)
                .min(window.width - 2.0 * dim::scaled(24.0))
                .max(0.0);
            overlay::modal(
                self.panel(width, anim),
                Place::Center,
                Some(Msg::Cancel),
                anim,
            )
        })
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card() -> SaveCard {
        SaveCard::new(
            &["dns-live-01".into(), "dns-live-02".into()],
            &["dns-*".into()],
            1,
            vec!["DNS live".into()],
        )
    }

    #[test]
    fn the_card_saves_what_was_typed_or_says_what_is_missing() {
        let mut card = card();
        assert_eq!(card.hosts, "dns-live-01, dns-live-02");
        assert_eq!(card.patterns, "dns-*");
        assert_eq!(card.update(Msg::Save), Outcome::Nothing);
        assert_eq!(card.error.as_deref(), Some("A selection needs a name."));
        card.update(Msg::Name("dns LIVE".into()));
        assert!(card.error.is_none() && card.replaces());
        card.update(Msg::Name("New".into()));
        assert!(!card.replaces());
        card.update(Msg::Hosts(String::new()));
        card.update(Msg::Patterns(" ".into()));
        assert_eq!(card.update(Msg::Save), Outcome::Nothing);
        assert_eq!(card.error.as_deref(), Some("Add a host or a pattern."));
        card.update(Msg::Patterns("*-live-*".into()));
        assert_eq!(
            card.update(Msg::Save),
            Outcome::Save(Selection {
                name: "New".into(),
                hosts: Vec::new(),
                patterns: vec!["*-live-*".into()],
            })
        );
        assert_eq!(card.update(Msg::Cancel), Outcome::Cancel);
    }

    #[test]
    fn tab_moves_between_the_fields_and_escape_cancels() {
        let mut card = card();
        let tab = Key::Named(Named::Tab);
        let _ = card.key(&tab, Modifiers::empty());
        assert_eq!(card.field, 1);
        let _ = card.key(&tab, Modifiers::empty());
        let _ = card.key(&tab, Modifiers::empty());
        assert_eq!(card.field, 0, "wraps");
        let _ = card.key(&tab, Modifiers::SHIFT);
        assert_eq!(card.field, 2);
        assert_eq!(
            card.key(&Key::Named(Named::Escape), Modifiers::empty()).0,
            Outcome::Cancel
        );
        assert_eq!(
            card.key(&Key::Character("a".into()), Modifiers::empty()).0,
            Outcome::Nothing
        );
    }

    #[test]
    fn the_card_builds_in_both_languages() {
        let _ = crate::view::measure_cell(14.0);
        for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_language(language);
            let mut card = card();
            let _ = card.view(1.0);
            card.error = Some("x".into());
            card.left_out = 0;
            let _ = card.view(0.5);
        }
        crate::i18n::set_language(crate::i18n::Lang::En);
    }
}
