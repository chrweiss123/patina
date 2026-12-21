// SPDX-License-Identifier: GPL-3.0-or-later
//! The pages of the settings dialog. Each page is a function from the current
//! settings to a column of rows "label + control"; the controls only emit
//! `Message::Set(Change)` or the text of a number field.

use iced::widget::{button, column, container, pick_list, row, text, text_input, toggler};
use iced::{Background, Border, Element, Length};

use crate::theme;
use crate::config::{
    CursorShapeSetting, LanguageSetting, SchemeSetting, Settings, MAX_FONT_SIZE, MAX_SCROLLBACK_LINES, MIN_FONT_SIZE,
};
use crate::i18n::{fill, tr};
use crate::settings_ui::{parse_font_size, parse_scrollback, Change, Edits, Message};

pub(crate) const LABEL_SIZE: f32 = 14.0;
pub(crate) const HINT_SIZE: f32 = 12.0;
/// Width of the text and number fields and of the font list.
pub(crate) const FIELD_WIDTH: f32 = 90.0;
const FONT_LIST_WIDTH: f32 = 260.0;

// ---------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------

/// A row: label (with an optional hint below) on the left, the control on the right.
pub(crate) fn setting<'a>(label: String, hint: Option<String>, control: Element<'a, Message>) -> Element<'a, Message> {
    let mut texts = column![text(label).size(LABEL_SIZE)].spacing(2);
    if let Some(hint) = hint {
        texts = texts.push(text(hint).size(HINT_SIZE).color(theme::tokens().text_tertiary));
    }
    row![container(texts).width(Length::Fill), control].spacing(12).align_y(iced::Alignment::Center).into()
}

pub(crate) fn page<'a>(rows: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    column(rows).spacing(14).width(Length::Fill).into()
}

pub(crate) fn error_hint<'a>(message: String) -> Element<'a, Message> {
    text(message).size(HINT_SIZE).color(theme::tokens().live_text).into()
}

pub(crate) fn switch<'a>(on: bool, change: impl Fn(bool) -> Change + 'a) -> Element<'a, Message> {
    toggler(on).on_toggle(move |value| Message::Set(change(value))).into()
}

/// A row of buttons of which exactly one is selected.
pub(crate) fn segmented<'a, T: Copy + PartialEq + 'a>(
    options: Vec<(T, String)>,
    selected: T,
    change: impl Fn(T) -> Change + 'a,
) -> Element<'a, Message> {
    let buttons = options.into_iter().map(|(value, label)| {
        let is_selected = value == selected;
        button(text(label).size(LABEL_SIZE))
            .padding([4, 12])
            .on_press(Message::Set(change(value)))
            .style(move |_theme, status| choice_style(is_selected, status))
            .into()
    });
    row(buttons).spacing(4).into()
}

pub(crate) fn choice_style(selected: bool, status: button::Status) -> button::Style {
    let t = theme::tokens();
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let background = if selected {
        t.card
    } else if hovered {
        t.fill_subtle
    } else {
        t.card
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color: t.text,
        border: Border {
            color: if selected { t.verdigris } else { t.line },
            width: 1.0,
            radius: 4.0.into(),
        },
        ..button::Style::default()
    }
}

pub(crate) fn step_button<'a>(label: &'static str, message: Option<Message>) -> Element<'a, Message> {
    button(text(label).size(LABEL_SIZE).center())
        .width(28)
        .padding([2, 0])
        .on_press_maybe(message)
        .style(|_theme, status| match status {
            button::Status::Disabled => {
                let mut style = choice_style(false, status);
                style.text_color = theme::tokens().text_weak;
                style
            }
            _ => choice_style(false, status),
        })
        .into()
}

/// An entry of a pick list: the value and the text shown for it.
#[derive(Clone, PartialEq)]
struct Choice<T> {
    value: T,
    label: String,
}

impl<T> std::fmt::Display for Choice<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

// ---------------------------------------------------------------------------
// General
// ---------------------------------------------------------------------------

/// True if the environment switches the update check off no matter what the setting says.
pub fn update_check_overridden(variable: Option<&str>) -> bool {
    variable == Some("1")
}

pub fn general(settings: &Settings) -> Element<'_, Message> {
    // Language names are shown in their own language.
    let languages = vec![
        (LanguageSetting::Auto, tr("Automatic").to_owned()),
        (LanguageSetting::English, "English".to_owned()),
        (LanguageSetting::German, "Deutsch".to_owned()),
    ];
    let updates_hint = update_check_overridden(std::env::var("PATINA_NO_UPDATE").ok().as_deref())
        .then(|| tr("PATINA_NO_UPDATE is set: updates are not checked, whatever is chosen here.").to_owned());
    page(vec![
        setting(
            tr("Language").to_owned(),
            None,
            segmented(languages, settings.general.language, Change::Language),
        ),
        setting(
            tr("Check for updates automatically").to_owned(),
            updates_hint,
            switch(settings.general.check_updates, Change::CheckUpdates),
        ),
        setting(
            tr("Restore session at startup").to_owned(),
            Some(tr("Reopens tabs, splits, folders and pane names.").to_owned()),
            switch(settings.general.restore_session, Change::RestoreSession),
        ),
    ])
}

// ---------------------------------------------------------------------------
// Appearance
// ---------------------------------------------------------------------------

/// The text of the font size field: what the user typed while it is still
/// meaningful, otherwise the current size.
pub fn font_size_text(edit: Option<&str>, current: f32) -> String {
    match edit {
        Some(typed) if parse_font_size(typed).is_none_or(|size| size == current) => typed.to_owned(),
        _ => format_size(current),
    }
}

/// The text of the scrollback field (see `font_size_text`).
pub fn scrollback_text(edit: Option<&str>, current: u32) -> String {
    match edit {
        Some(typed) if parse_scrollback(typed).is_none_or(|lines| lines == current) => typed.to_owned(),
        _ => current.to_string(),
    }
}

fn format_size(size: f32) -> String {
    if size.fract() == 0.0 { format!("{size:.0}") } else { size.to_string() }
}

/// Family name of the bundled font (the "Default" entry of the font list).
const BUNDLED_FAMILY: &str = crate::fonts::TERMINAL_FAMILY;

/// The font list: the bundled default, the installed fonts, and the configured
/// family even if it is not installed (so it stays visible and selectable).
fn font_choices(fonts: &[String], configured: Option<&str>) -> Vec<Choice<Option<String>>> {
    let default = Choice { value: None, label: tr("Default (JetBrains Mono)").to_owned() };
    let mut names: Vec<&str> = fonts.iter().map(String::as_str).filter(|name| *name != BUNDLED_FAMILY).collect();
    if let Some(configured) = configured.filter(|name| *name != BUNDLED_FAMILY && !names.contains(name)) {
        names.push(configured);
    }
    std::iter::once(default)
        .chain(names.into_iter().map(|name| Choice { value: Some(name.to_owned()), label: name.to_owned() }))
        .collect()
}

/// The entry that shows the configured family. The bundled family written out
/// by name (`font_family = "DejaVu Sans Mono"`) is the "Default" entry; the
/// setting itself stays as written, so the file round-trips unchanged.
fn selected_font(choices: &[Choice<Option<String>>], configured: Option<&str>) -> Option<Choice<Option<String>>> {
    let configured = configured.filter(|name| *name != BUNDLED_FAMILY);
    choices.iter().find(|choice| choice.value.as_deref() == configured).cloned()
}

pub fn appearance<'a>(settings: &'a Settings, edits: &'a Edits, fonts: &'a [String]) -> Element<'a, Message> {
    let schemes = vec![
        (SchemeSetting::PatinaDark, tr("Patina Dark").to_owned()),
        (SchemeSetting::PatinaLight, tr("Patina Light").to_owned()),
        (SchemeSetting::System, tr("Follow system").to_owned()),
    ];
    let choices = font_choices(fonts, settings.appearance.font_family.as_deref());
    let selected = selected_font(&choices, settings.appearance.font_family.as_deref());
    let font_list = pick_list(choices, selected, |choice: Choice<Option<String>>| {
        Message::Set(Change::FontFamily(choice.value))
    })
    .width(Length::Fixed(FONT_LIST_WIDTH))
    .text_size(LABEL_SIZE);

    let size = settings.appearance.font_size;
    let shown = font_size_text(edits.font_size.as_deref(), size);
    let invalid = parse_font_size(&shown).is_none();
    let field = text_input("", &shown)
        .on_input(Message::FontSizeInput)
        .size(LABEL_SIZE)
        .padding([3, 6])
        .width(Length::Fixed(FIELD_WIDTH - 20.0));
    let stepper = row![
        step_button("−", (size > MIN_FONT_SIZE).then(|| Message::Set(Change::FontSize(size - 1.0)))),
        field,
        step_button("+", (size < MAX_FONT_SIZE).then(|| Message::Set(Change::FontSize(size + 1.0)))),
    ]
    .spacing(4)
    .align_y(iced::Alignment::Center);

    let mut rows = vec![
        setting(tr("Color scheme").to_owned(), None, segmented(schemes, settings.appearance.scheme, Change::Scheme)),
        setting(tr("Font").to_owned(), None, font_list.into()),
        setting(tr("Font size").to_owned(), Some(tr("The same value as zoom (Ctrl+Plus / Ctrl+Minus).").to_owned()), stepper.into()),
    ];
    if invalid {
        rows.push(error_hint(range_hint(MIN_FONT_SIZE as u32, MAX_FONT_SIZE as u32, false)));
    }
    page(rows)
}

pub(crate) fn range_hint(min: u32, max: u32, whole: bool) -> String {
    let template = if whole { tr("Enter a whole number from {min} to {max}.") } else { tr("Enter a number from {min} to {max}.") };
    fill(template, &[("min", &min.to_string()), ("max", &max.to_string())])
}

// ---------------------------------------------------------------------------
// Terminal
// ---------------------------------------------------------------------------

pub fn terminal<'a>(settings: &'a Settings, edits: &'a Edits) -> Element<'a, Message> {
    let shapes = vec![
        (CursorShapeSetting::Block, tr("Block").to_owned()),
        (CursorShapeSetting::Beam, tr("Beam").to_owned()),
        (CursorShapeSetting::Underline, tr("Underline").to_owned()),
    ];
    let shown = scrollback_text(edits.scrollback.as_deref(), settings.terminal.scrollback_lines);
    let invalid = parse_scrollback(&shown).is_none();
    let field = text_input("", &shown)
        .on_input(Message::ScrollbackInput)
        .size(LABEL_SIZE)
        .padding([3, 6])
        .width(Length::Fixed(FIELD_WIDTH));
    let mut rows = vec![
        setting(tr("Cursor shape").to_owned(), None, segmented(shapes, settings.terminal.cursor_shape, Change::CursorShape)),
        setting(tr("Cursor blink").to_owned(), None, switch(settings.terminal.cursor_blink, Change::CursorBlink)),
        setting(tr("Scrollback lines").to_owned(), None, field.into()),
    ];
    if invalid {
        rows.push(error_hint(range_hint(0, MAX_SCROLLBACK_LINES, true)));
    }
    rows.push(setting(
        tr("Copy on select").to_owned(),
        Some(tr("Also copy to the clipboard when text is selected (the primary selection is always set).").to_owned()),
        switch(settings.terminal.copy_on_select, Change::CopyOnSelect),
    ));
    page(rows)
}

// ---------------------------------------------------------------------------
// Keyboard shortcuts
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_override_is_detected() {
        assert!(update_check_overridden(Some("1")));
        assert!(!update_check_overridden(Some("0")));
        assert!(!update_check_overridden(None));
    }

    #[test]
    fn number_fields_show_typed_text_only_while_it_is_meaningful() {
        // Nothing typed: the current value.
        assert_eq!(font_size_text(None, 14.0), "14");
        assert_eq!(font_size_text(None, 12.5), "12.5");
        // Invalid text stays (with the hint); valid text that matches the value stays too.
        assert_eq!(font_size_text(Some("abc"), 14.0), "abc");
        assert_eq!(font_size_text(Some("14.0"), 14.0), "14.0");
        // Valid text that is no longer the value (zoomed meanwhile): the value wins.
        assert_eq!(font_size_text(Some("20"), 14.0), "14");
        assert_eq!(scrollback_text(None, 10_000), "10000");
        assert_eq!(scrollback_text(Some("-"), 10_000), "-");
        assert_eq!(scrollback_text(Some("0100"), 100), "0100");
        assert_eq!(scrollback_text(Some("5"), 100), "100");
    }

    #[test]
    fn font_list_starts_with_the_default_and_keeps_the_configured_font() {
        let fonts = ["DejaVu Sans Mono".to_owned(), "Hack".to_owned(), "JetBrains Mono".to_owned()];
        let labels = |choices: Vec<Choice<Option<String>>>| choices.into_iter().map(|c| c.label).collect::<Vec<_>>();
        assert_eq!(labels(font_choices(&fonts, None)), ["Default (JetBrains Mono)", "DejaVu Sans Mono", "Hack"]);
        assert_eq!(labels(font_choices(&fonts, Some("Gone Mono"))), ["Default (JetBrains Mono)", "DejaVu Sans Mono", "Hack", "Gone Mono"]);
        assert_eq!(font_choices(&fonts, None)[0].value, None);
        assert_eq!(font_choices(&fonts, None)[1].value.as_deref(), Some("DejaVu Sans Mono"));
        assert_eq!(font_choices(&fonts, None)[2].value.as_deref(), Some("Hack"));
    }

    #[test]
    fn bundled_family_by_name_selects_the_default_entry() {
        let fonts = ["DejaVu Sans Mono".to_owned(), "Hack".to_owned(), "JetBrains Mono".to_owned()];
        let selected = |configured: Option<&str>| {
            selected_font(&font_choices(&fonts, configured), configured).map(|choice| choice.value)
        };
        assert_eq!(selected(Some("JetBrains Mono")), Some(None));
        assert_eq!(selected(None), Some(None));
        // DejaVu Sans Mono is a regular choice now, not the default.
        assert_eq!(selected(Some("DejaVu Sans Mono")), Some(Some("DejaVu Sans Mono".to_owned())));
        assert_eq!(selected(Some("Hack")), Some(Some("Hack".to_owned())));
        assert_eq!(selected(Some("Gone Mono")), Some(Some("Gone Mono".to_owned())));
        // Also when the bundled family is not among the installed fonts.
        assert_eq!(selected_font(&font_choices(&[], Some(BUNDLED_FAMILY)), Some(BUNDLED_FAMILY)).map(|c| c.value), Some(None));
    }

    #[test]
    fn range_hints_name_the_limits() {
        assert_eq!(range_hint(8, 32, false), "Enter a number from 8 to 32.");
        assert_eq!(range_hint(0, 100_000, true), "Enter a whole number from 0 to 100000.");
    }
}
