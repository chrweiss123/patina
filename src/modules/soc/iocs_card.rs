// SPDX-License-Identifier: GPL-3.0-or-later
//! The IOC card (SOC tools): the indicators of compromise found in a selection, a pane's
//! scrollback or a command block's output (`iocs.rs`), listed with their kind and count. Chips
//! filter by kind; ticked values (or, with none ticked, every shown one) are copied or saved as a
//! plain list, CSV or JSON, defanged on request. The app's part is `iocs_app.rs`.
//!
//! Enrichment is a plugin's: a plugin with the right `ioc.enrich` (API 6) gets a button; a click
//! sends it the ticked values, and only those (at most `enrich::MAX_VALUES`). Its verdict, text
//! and link then show in the value's row; the link opens only on a click and only if it is an
//! `https` link (`enrich::link_ok`).
//!
//! Every value, text and path is shown through `present_view`, so presentation mode masks them;
//! a copy is masked too (`App::copy_to_clipboard`). At most [`MAX_DRAWN`] rows are drawn.
//!
//! The keys: Escape closes the card (also from the path field); Tab moves through the controls,
//! Enter and Space press the focused one. Nothing here reaches a shell.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use crate::present_view::{text, text_input};
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, column, container, responsive, row, scrollable, Id};
use iced::{Element, Length, Padding, Task};

use crate::focus::{self, Effect, Scope, Spec};
use crate::i18n::tr;
use crate::modules::soc::iocs::{self, Format, Found, Ioc, Kind};
use crate::overlay::{self, CardKind, Place};
use crate::plugin::enrich::{Enrichment, Verdict};
use crate::plugin::CallError;
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::{cleantext, fonts};

/// Most rows drawn.
pub const MAX_DRAWN: usize = 500;
/// Characters of a value drawn before it is cut.
const VALUE_CHARS: usize = 100;
/// Characters of an enrichment's text drawn.
const ENRICH_CHARS: usize = crate::plugin::enrich::MAX_TEXT;

/// The id of the path field.
pub fn path_id() -> Id {
    Id::new("ioc-card-path")
}

#[derive(Clone, Debug)]
pub enum Msg {
    /// Show only this kind (`None`: all).
    Filter(Option<Kind>),
    /// Tick or untick the value at this index of the found list.
    Toggle(usize),
    /// Tick every shown value (`true`) or none.
    TickAll(bool),
    Defang(bool),
    Format(Format),
    /// The export (ticked or shown values, in the format) to the clipboard.
    Copy,
    /// One value to the clipboard (as shown: defanged or not).
    CopyValue(usize),
    Path(String),
    /// Save the export to the typed path.
    Save,
    /// The save finished (the file's name, or why not).
    Saved(Result<String, String>),
    /// Scan number `0` in the background finished (an older scan's result is dropped).
    Scanned(u64, Arc<Found>),
    /// Ask plugin `0` (its name) about the ticked values.
    Enrich(String),
    /// A plugin's answer to an `enrich` call; `sent`: the values it carried.
    Enriched {
        plugin: String,
        load: u64,
        sent: Arc<Vec<String>>,
        result: Arc<Result<Vec<u8>, CallError>>,
    },
    /// Open the link of a value's enrichment (its value).
    OpenLink(String),
    Close,
}

/// A plugin that can enrich, as the card shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Enricher {
    pub name: String,
    pub title: String,
}

/// The open card.
#[derive(Debug)]
pub struct State {
    /// Where the values come from ("Selection", "Scrollback", the block's command).
    pub source: String,
    /// The number of the scan this card waits for.
    pub scan: u64,
    /// The plugins that may enrich (read when the card opens and at every message).
    pub enrichers: Vec<Enricher>,
    /// `None` while the scan runs.
    pub found: Option<Found>,
    pub filter: Option<Kind>,
    /// Indices into `found.iocs`.
    pub ticked: BTreeSet<usize>,
    pub defanged: bool,
    pub format: Format,
    pub path: String,
    pub saving: bool,
    /// What the last copy or save did (or why it failed: `error`).
    pub note: Option<(String, bool)>,
    /// What plugins said, by value: the plugin's title and its enrichment.
    pub enriched: HashMap<String, (String, Enrichment)>,
    /// The plugin asked right now.
    pub asking: Option<String>,
    pub focus: focus::Ring,
}

impl State {
    /// The card while the values of `source` are being looked for.
    pub fn scanning(source: String, scan: u64, path: String) -> Self {
        Self {
            source,
            scan,
            enrichers: Vec::new(),
            found: None,
            filter: None,
            ticked: BTreeSet::new(),
            defanged: false,
            format: Format::Plain,
            path,
            saving: false,
            note: None,
            enriched: HashMap::new(),
            asking: None,
            focus: focus::Ring::starting_at(0),
        }
    }

    /// The indices of the shown values (the filter's kind, or all).
    pub fn shown(&self) -> Vec<usize> {
        let Some(found) = &self.found else {
            return Vec::new();
        };
        (0..found.iocs.len())
            .filter(|index| {
                self.filter
                    .is_none_or(|kind| found.iocs[*index].kind == kind)
            })
            .collect()
    }

    /// What an export or a lookup covers: the ticked values, or every shown one without any.
    pub fn chosen(&self) -> Vec<&Ioc> {
        let Some(found) = &self.found else {
            return Vec::new();
        };
        if self.ticked.is_empty() {
            self.shown().into_iter().map(|i| &found.iocs[i]).collect()
        } else {
            self.ticked
                .iter()
                .filter_map(|i| found.iocs.get(*i))
                .collect()
        }
    }

    /// The ticked values only (what a lookup sends).
    pub fn ticked_iocs(&self) -> Vec<&Ioc> {
        let Some(found) = &self.found else {
            return Vec::new();
        };
        self.ticked
            .iter()
            .filter_map(|i| found.iocs.get(*i))
            .collect()
    }

    /// The export of [`State::chosen`] in the format.
    pub fn export(&self) -> String {
        iocs::export(&self.chosen(), self.format, self.defanged)
    }

    /// A value as the card copies it (`mask`: the masking of presentation mode, applied
    /// before the value is defanged, which the masking would no longer recognise).
    pub fn value(&self, ioc: &Ioc, mask: impl Fn(&str) -> String) -> String {
        if self.defanged {
            iocs::defang(ioc.kind, &mask(&ioc.value))
        } else {
            ioc.value.clone()
        }
    }

    /// The export of [`State::chosen`] with every value masked first (see [`State::value`]).
    pub fn export_masked(&self, mask: impl Fn(&str) -> String) -> String {
        let masked: Vec<Ioc> = self
            .chosen()
            .into_iter()
            .map(|ioc| Ioc {
                value: mask(&ioc.value),
                ..ioc.clone()
            })
            .collect();
        iocs::export(
            &masked.iter().collect::<Vec<_>>(),
            self.format,
            self.defanged,
        )
    }

    /// Handles the card's own messages (the rest needs the app).
    pub fn apply(&mut self, message: &Msg) {
        match message {
            Msg::Filter(kind) => self.filter = *kind,
            Msg::Toggle(index) => {
                if !self.ticked.remove(index) {
                    self.ticked.insert(*index);
                }
            }
            Msg::TickAll(on) => {
                self.ticked = if *on {
                    self.shown().into_iter().collect()
                } else {
                    BTreeSet::new()
                };
            }
            Msg::Defang(on) => self.defanged = *on,
            Msg::Format(format) => {
                self.format = *format;
                self.path = with_extension(&self.path, *format);
            }
            Msg::Path(path) => self.path = path.clone(),
            Msg::Scanned(scan, found) if *scan == self.scan => {
                self.found = Some((**found).clone());
            }
            _ => {}
        }
    }

    /// Feeds a key: Escape closes the card; Tab moves between the controls, Enter and Space
    /// press the focused one.
    pub fn key(&mut self, key: &Key, modifiers: Modifiers) -> (Option<Msg>, Task<Msg>) {
        if matches!(key, Key::Named(Named::Escape)) {
            return (Some(Msg::Close), Task::none());
        }
        let slots = focus::slots(Scope::Iocs);
        match self.focus.key(key, modifiers, &slots) {
            Effect::Moved => {
                let task = self
                    .focus
                    .current()
                    .map_or_else(Task::none, |index| focus::move_task(&slots, index));
                (None, task)
            }
            Effect::Press(index) | Effect::Choose(index) => {
                (focus::press::<Msg>(Scope::Iocs, index), Task::none())
            }
            Effect::Adjust(..) | Effect::Ignored => (None, Task::none()),
        }
    }
}

/// The default file name of an export: `iocs-<date>.<ext>` in the home folder.
pub fn default_path(now: u64, offset: i32, format: Format) -> String {
    let (year, month, day, hour, minute, _) = crate::clock::civil_at(now, offset);
    format!(
        "~/iocs-{year:04}{month:02}{day:02}-{hour:02}{minute:02}.{}",
        format.extension()
    )
}

/// The path with its ending changed to `format`'s, if it has one of the export endings.
pub fn with_extension(path: &str, format: Format) -> String {
    for other in Format::ALL {
        if let Some(stem) = path.strip_suffix(&format!(".{}", other.extension())) {
            return format!("{stem}.{}", format.extension());
        }
    }
    path.to_owned()
}

fn control<'a>(label: String, kind: ButtonKind, message: Option<Msg>) -> Element<'a, Msg> {
    focus::control(
        overlay::compact_action(label, kind, message.clone()),
        Spec::press(message),
        dim::radius_button(),
    )
}

fn verdict_kind(verdict: Verdict) -> PillKind {
    match verdict {
        Verdict::Malicious => PillKind::Live,
        Verdict::Suspicious => PillKind::Copper,
        Verdict::Harmless => PillKind::Verdigris,
        Verdict::Unknown => PillKind::Neutral,
    }
}

/// One value's row: tick, kind, value, count, copy; under it what a plugin said.
fn value_row<'a>(state: &'a State, index: usize, ioc: &'a Ioc) -> Element<'a, Msg> {
    let t = theme::tokens();
    let ticked = state.ticked.contains(&index);
    let tick = focus::control(
        button(overlay::checkbox_mark(ticked))
            .padding(0)
            .style(theme::button_style(ButtonKind::Ghost))
            .on_press(Msg::Toggle(index)),
        Spec::press(Some(Msg::Toggle(index))),
        dim::radius_button(),
    );
    // Masked before it is defanged: `hxxp://evil[.]example` would escape the masking.
    let shown = state.value(ioc, |value| crate::present_view::shown(value).into_owned());
    let value = text(cleantext::one_line_max(&shown, VALUE_CHARS))
        .size(dim::font_small())
        .font(fonts::TERMINAL_FONT)
        .color(t.text)
        .wrapping(text::Wrapping::None);
    let line = row![
        tick,
        overlay::tag(tr(ioc.kind.label()), PillKind::Neutral),
        container(value).width(Length::Fill).clip(true),
        text(format!("×{}", ioc.count))
            .size(dim::font_small())
            .color(t.text_weak),
        control(
            crate::modules::mt("soc", "copy").to_owned(),
            ButtonKind::Ghost,
            Some(Msg::CopyValue(index))
        ),
    ]
    .spacing(dim::space_m())
    .align_y(iced::Alignment::Center);
    let Some((plugin, enrichment)) = state.enriched.get(&ioc.value) else {
        return line.into();
    };
    let mut said = row![
        overlay::pill(
            tr(enrichment.verdict.label()),
            verdict_kind(enrichment.verdict)
        ),
        text(plugin.clone())
            .size(dim::font_caption())
            .color(t.text_tertiary),
    ]
    .spacing(dim::space_s())
    .align_y(iced::Alignment::Center);
    if let Some(note) = &enrichment.text {
        said = said.push(
            text(cleantext::one_line_max(note, ENRICH_CHARS))
                .size(dim::font_small())
                .color(t.text_secondary)
                .wrapping(text::Wrapping::None),
        );
    }
    if let Some(link) = &enrichment.link {
        // The host it leads to, so the user sees where before the click.
        let host = crate::urlhost::host_of(link).unwrap_or_default();
        said = said.push(control(
            crate::modules::mta("soc", "open-host", &[("host", &host)]),
            ButtonKind::Ghost,
            Some(Msg::OpenLink(ioc.value.clone())),
        ));
    }
    column![
        line,
        container(said).padding(Padding {
            left: dim::scaled(30.0),
            ..Padding::ZERO
        })
    ]
    .spacing(dim::space_xs())
    .into()
}

/// The chips that filter by kind, with their counts.
fn chips<'a>(state: &'a State, found: &'a Found) -> Element<'a, Msg> {
    let mut chips: Vec<Element<'a, Msg>> = Vec::new();
    let kind_of = |on: bool| {
        if on {
            PillKind::Verdigris
        } else {
            PillKind::Neutral
        }
    };
    chips.push(overlay::pill_button(
        crate::modules::mta(
            "soc",
            "all-count",
            &[("count", &found.iocs.len().to_string())],
        ),
        kind_of(state.filter.is_none()),
        Msg::Filter(None),
    ));
    for kind in Kind::ALL {
        let count = found.of(kind);
        if count > 0 {
            chips.push(overlay::pill_button(
                format!("{} ({count})", tr(kind.label())),
                kind_of(state.filter == Some(kind)),
                Msg::Filter(Some(kind)),
            ));
        }
    }
    iced::widget::Row::with_children(chips)
        .spacing(dim::space_s())
        .wrap()
        .vertical_spacing(dim::space_s())
        .into()
}

/// The lookup buttons of the plugins that can enrich.
fn lookups<'a>(state: &'a State) -> Option<Element<'a, Msg>> {
    let enrichers = &state.enrichers;
    if enrichers.is_empty() {
        return None;
    }
    let ticked = state.ticked.len();
    let ready = state.asking.is_none() && (1..=crate::plugin::enrich::MAX_VALUES).contains(&ticked);
    let mut buttons: Vec<Element<'a, Msg>> = enrichers
        .iter()
        .map(|enricher| {
            control(
                crate::modules::mta("soc", "look-up-with-plugin", &[("plugin", &enricher.title)]),
                ButtonKind::Secondary,
                ready.then(|| Msg::Enrich(enricher.name.clone())),
            )
        })
        .collect();
    let hint = if state.asking.is_some() {
        crate::modules::mt("soc", "asking-the-plugin").to_owned()
    } else if ticked > crate::plugin::enrich::MAX_VALUES {
        crate::modules::mt("soc", "tick-at-most-50-values-for-a-lookup").to_owned()
    } else {
        crate::modules::mt("soc", "only-the-ticked-values-go-to-the-plugin").to_owned()
    };
    buttons.push(overlay::hint(hint));
    Some(
        iced::widget::Row::with_children(buttons)
            .spacing(dim::space_s())
            .wrap()
            .vertical_spacing(dim::space_s())
            .into(),
    )
}

/// The export controls: format, copy, path and save.
fn export_row<'a>(state: &'a State) -> Element<'a, Msg> {
    let mut parts: Vec<Element<'a, Msg>> = Format::ALL
        .into_iter()
        .map(|format| {
            let kind = if state.format == format {
                ButtonKind::Soft
            } else {
                ButtonKind::Ghost
            };
            control(
                tr(format.label()).to_owned(),
                kind,
                Some(Msg::Format(format)),
            )
        })
        .collect();
    parts.push(control(
        crate::modules::mt("soc", "copy").to_owned(),
        ButtonKind::Secondary,
        Some(Msg::Copy),
    ));
    let field = text_input(crate::modules::mt("soc", "file-iocs-csv"), &state.path)
        .id(path_id())
        .on_input(Msg::Path)
        .on_submit(Msg::Save)
        .size(dim::font_small())
        .padding(dim::scaled(6.0))
        .width(Length::Fill)
        .style(overlay::input_style(dim::radius_button()));
    let field = focus::control(field, Spec::text(path_id()), dim::radius_button());
    let save = control(
        crate::modules::mt("soc", "save").to_owned(),
        ButtonKind::Secondary,
        (!state.saving && !state.path.trim().is_empty()).then_some(Msg::Save),
    );
    column![
        iced::widget::Row::with_children(parts)
            .spacing(dim::space_s())
            .align_y(iced::Alignment::Center),
        row![field, save]
            .spacing(dim::space_s())
            .align_y(iced::Alignment::Center),
    ]
    .spacing(dim::space_s())
    .into()
}

fn panel<'a>(state: &'a State, width: f32, list_height: f32, anim: f32) -> Element<'a, Msg> {
    let content = focus::scoped(Scope::Iocs, state.focus.shown(), || {
        let t = theme::tokens();
        let head = row![
            overlay::title_sized(
                crate::modules::mt("soc", "indicators-of-compromise"),
                dim::font_title()
            ),
            overlay::pill(crate::modules::mt("soc", "local-only"), PillKind::Verdigris),
            iced::widget::space::horizontal(),
            text(state.source.clone())
                .size(dim::font_small())
                .color(t.text_weak)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
        let mut body = column![head].spacing(dim::space_m());
        let Some(found) = &state.found else {
            body = body.push(overlay::hint(crate::modules::mt("soc", "looking-for-iocs")));
            return column![body, footer(state)].spacing(dim::scaled(18.0));
        };
        if found.iocs.is_empty() {
            body = body.push(overlay::hint(crate::modules::mt(
                "soc",
                "no-ip-addresses-domains-urls-e-mail",
            )));
            return column![body, footer(state)].spacing(dim::scaled(18.0));
        }
        body = body.push(chips(state, found));
        let shown = state.shown();
        let all_ticked = !shown.is_empty() && shown.iter().all(|i| state.ticked.contains(i));
        let tools = row![
            overlay::switch(
                state.defanged,
                crate::modules::mt("soc", "defanged"),
                Msg::Defang
            ),
            iced::widget::space::horizontal(),
            text(crate::modules::mta(
                "soc",
                "ticked-ticked",
                &[("ticked", &state.ticked.len().to_string())]
            ))
            .size(dim::font_small())
            .color(t.text_weak),
            control(
                if all_ticked {
                    crate::modules::mt("soc", "untick-all").to_owned()
                } else {
                    crate::modules::mt("soc", "tick-all-shown").to_owned()
                },
                ButtonKind::Ghost,
                Some(Msg::TickAll(!all_ticked)),
            ),
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
        body = body.push(tools);
        let rows = shown
            .iter()
            .take(MAX_DRAWN)
            .map(|index| value_row(state, *index, &found.iocs[*index]));
        let list = scrollable(
            container(column(rows).spacing(dim::space_s())).padding(Padding {
                right: dim::space_l(),
                ..Padding::ZERO
            }),
        )
        .direction(iced::widget::scrollable::Direction::Vertical(
            theme::scrollbar(),
        ))
        .style(theme::scrollbar_style)
        .width(Length::Fill);
        body = body.push(
            overlay::inset(list)
                .padding(dim::space_s())
                .width(Length::Fill)
                .max_height(list_height),
        );
        if shown.len() > MAX_DRAWN {
            body = body.push(overlay::hint(crate::modules::mta(
                "soc",
                "the-first-drawn-of-count-values-are-shown",
                &[
                    ("drawn", &MAX_DRAWN.to_string()),
                    ("count", &shown.len().to_string()),
                ],
            )));
        }
        if found.cut {
            body = body.push(overlay::hint_colored(
                crate::modules::mt("soc", "the-text-was-too-long-or-held-too-many"),
                t.copper_text,
            ));
        }
        if let Some(lookups) = lookups(state) {
            body = body.push(lookups);
        }
        body = body.push(export_row(state));
        column![body, footer(state)].spacing(dim::scaled(18.0))
    });
    overlay::card(content, CardKind::Panel, anim)
        .padding(dim::scaled(22.0))
        .width(Length::Fixed(width))
        .into()
}

fn footer<'a>(state: &'a State) -> Element<'a, Msg> {
    let t = theme::tokens();
    let mut buttons = row![overlay::key_hint("Esc", crate::modules::mt("soc", "close"))]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
    if let Some((note, error)) = &state.note {
        buttons = buttons.push(text(note.clone()).size(dim::font_small()).color(if *error {
            t.live_text
        } else {
            t.text_secondary
        }));
    }
    buttons
        .push(iced::widget::space::horizontal())
        .push(control(
            crate::modules::mt("soc", "close-2").to_owned(),
            ButtonKind::Primary,
            Some(Msg::Close),
        ))
        .into()
}

/// "3 values" for a count.
pub fn values_text(count: usize) -> String {
    crate::modules::mtn("soc", "count-values", count)
}

/// The modal card over the whole window.
pub fn view<'a>(state: &'a State, anim: f32) -> Element<'a, Msg> {
    responsive(move |window| {
        let width = dim::scaled(900.0).min((window.width - 2.0 * dim::scaled(24.0)).max(0.0));
        let list_height = (window.height - dim::scaled(2.0 * 40.0 + 380.0)).max(dim::scaled(120.0));
        overlay::modal(
            panel(state, width, list_height, anim),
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

    fn card(text: &str) -> State {
        let mut state = State::scanning("Selection".into(), 1, "~/iocs.txt".into());
        state.apply(&Msg::Scanned(0, Arc::new(iocs::find("192.0.2.9"))));
        assert!(state.found.is_none(), "an older scan is dropped");
        state.apply(&Msg::Scanned(1, Arc::new(iocs::find(text))));
        state
    }

    #[test]
    fn filter_ticks_and_exports_cover_the_chosen_values() {
        let mut state = card("192.0.2.1 evil.example.com 192.0.2.1 198.51.100.2");
        assert_eq!(state.shown(), [0, 1, 2]);
        state.apply(&Msg::Filter(Some(Kind::Ipv4)));
        assert_eq!(state.shown(), [0, 2]);
        // Nothing ticked: the shown ones.
        assert_eq!(state.export(), "192.0.2.1\n198.51.100.2\n");
        state.apply(&Msg::Toggle(2));
        assert_eq!(state.export(), "198.51.100.2\n");
        state.apply(&Msg::Toggle(2));
        assert!(state.ticked.is_empty());
        state.apply(&Msg::TickAll(true));
        assert_eq!(state.ticked.iter().copied().collect::<Vec<_>>(), [0, 2]);
        state.apply(&Msg::Defang(true));
        state.apply(&Msg::Format(Format::Csv));
        assert_eq!(
            state.export(),
            "type,value,count\nipv4,192[.]0[.]2[.]1,2\nipv4,198[.]51[.]100[.]2,1\n"
        );
        assert_eq!(state.ticked_iocs().len(), 2);
        state.apply(&Msg::TickAll(false));
        assert!(state.ticked_iocs().is_empty());
    }

    #[test]
    fn export_paths_follow_the_format() {
        assert_eq!(
            default_path(1_767_052_800, 0, Format::Csv),
            "~/iocs-20251230-0000.csv"
        );
        assert_eq!(
            with_extension("~/a/iocs.txt", Format::Json),
            "~/a/iocs.json"
        );
        assert_eq!(
            with_extension("~/a/iocs.json", Format::Plain),
            "~/a/iocs.txt"
        );
        assert_eq!(with_extension("~/a/notes", Format::Csv), "~/a/notes");
        let mut state = card("192.0.2.1");
        state.apply(&Msg::Format(Format::Json));
        assert_eq!(state.path, "~/iocs.json");
    }

    #[test]
    fn escape_closes() {
        let mut state = card("x");
        let (message, _) = state.key(&Key::Named(Named::Escape), Modifiers::empty());
        assert!(matches!(message, Some(Msg::Close)));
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
        let mut full =
            card("hxxp://evil[.]example[.]com/x 192.0.2.1 d41d8cd98f00b204e9800998ecf8427e");
        full.apply(&Msg::Toggle(0));
        full.enriched.insert(
            "192.0.2.1".into(),
            (
                "Intel".into(),
                Enrichment {
                    value: "192.0.2.1".into(),
                    verdict: Verdict::Malicious,
                    text: Some("Seen in 12 reports".into()),
                    link: Some("https://intel.example.com/x".into()),
                },
            ),
        );
        full.note = Some(("Saved".into(), false));
        let empty = card("nothing here");
        let scanning = State::scanning("Scrollback".into(), 1, String::new());
        let mut bare = card("192.0.2.1");
        bare.enrichers.clear();
        full.enrichers = vec![Enricher {
            name: "intel".into(),
            title: "Intel".into(),
        }];
        for lang in [Lang::En, Lang::De] {
            set_language(lang);
            assert!(!values_text(2).is_empty());
            for scheme in crate::schemes::BUILT_IN {
                crate::colors::set_scheme(scheme);
                for state in [&full, &empty, &scanning, &bare] {
                    let _: Element<'_, Msg> = view(state, 1.0);
                    let _: Element<'_, Msg> = panel(state, 800.0, 300.0, 0.5);
                }
            }
        }
        crate::colors::set_scheme(crate::colors::Scheme::PatinaDark);
    }
}
