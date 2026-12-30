// SPDX-License-Identifier: GPL-3.0-or-later
//! The pages of the settings dialog. Each page is a function from the current
//! settings to a column of rows "label + control"; the controls only emit
//! `Message::Set(Change)` or the text of a number field.

use crate::present_view::{secret_input, text, text_input};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use iced::widget::{button, column, container, pick_list, row, space, text_editor, Row};
use iced::{Alignment, Background, Border, Color, Element, Length, Subscription};

use crate::colors::Scheme;
use crate::config::{
    CursorShapeSetting, LanguageSetting, LogLevelSetting, SchemeSetting, Settings, MAX_FONT_SIZE,
    MAX_OPACITY, MAX_SCROLLBACK_LINES, MIN_FONT_SIZE, MIN_OPACITY,
};
use crate::focus::{self, Spec};
use crate::fonts;
use crate::i18n::{fill, tr};
use crate::icons::{self, Glyph};
use crate::overlay;
use crate::settings_ui::{
    parse_font_size, parse_scrollback, parse_ui_scale, Category, Change, Edits, Message,
    UI_SCALE_FIELD,
};
use crate::theme::{self, dim, ButtonKind};
use crate::tip;

/// Width of the font size / scrollback value between the stepper buttons.
const VALUE_WIDTH: f32 = 54.0;
/// Scrollback lines per press of the stepper buttons.
const SCROLLBACK_STEP: f32 = 1000.0;
/// Height of the mock window in a scheme card.
const PREVIEW_HEIGHT: f32 = 76.0;
/// Pause in typing after which the free text fields of a page are applied.
pub const SAVE_DELAY: Duration = Duration::from_millis(700);
/// How often a pending text edit is checked while one exists.
const SAVE_TICK: Duration = Duration::from_millis(250);

// ---------------------------------------------------------------------------
// Delayed saving of free text
// ---------------------------------------------------------------------------

/// When the typed text of a page is applied: once typing pauses for [`SAVE_DELAY`]
/// (or earlier, when the page is left or the dialog closes), so a file is not rewritten
/// on every keystroke.
#[derive(Clone, Copy, Debug, Default)]
pub struct SaveTimer {
    /// Time of the last edit that is not applied yet.
    since: Option<Instant>,
}

impl SaveTimer {
    /// A text was edited just now.
    pub fn touch(&mut self) {
        self.since = Some(Instant::now());
    }

    /// Whether an edit waits to be applied.
    pub fn pending(&self) -> bool {
        self.since.is_some()
    }

    /// Ends the wait; `true` if an edit was waiting.
    pub fn take(&mut self) -> bool {
        self.since.take().is_some()
    }

    /// Forgets a waiting edit (the fields were filled anew).
    pub fn clear(&mut self) {
        self.since = None;
    }

    /// Whether typing has paused long enough at `now`.
    pub fn due(&self, now: Instant) -> bool {
        self.since
            .is_some_and(|since| now.duration_since(since) >= SAVE_DELAY)
    }

    /// Time of the waiting edit.
    #[cfg(test)]
    pub fn since(&self) -> Option<Instant> {
        self.since
    }

    /// A timer that sends `tick(now)` now and then, only while an edit waits.
    pub fn subscription<M: Send + 'static>(&self, tick: fn(Instant) -> M) -> Subscription<M> {
        if self.pending() {
            Subscription::run_with(tick, |tick| {
                let tick = *tick;
                crate::ticker::every(SAVE_TICK, move || tick(Instant::now()))
            })
        } else {
            Subscription::none()
        }
    }
}

// ---------------------------------------------------------------------------
// Selection of the list editors (profiles, snippets, layouts)
// ---------------------------------------------------------------------------

/// The selection after the entry at `index` was removed and `left` entries remain: the one that
/// moved up takes its place, else the one before; none when the list is empty.
pub(crate) fn after_remove(index: usize, left: usize) -> Option<usize> {
    left.checked_sub(1).map(|last| index.min(last))
}

/// The selection once the list has `len` entries: one past the end becomes the last entry.
pub(crate) fn clamp_selected(selected: Option<usize>, len: usize) -> Option<usize> {
    match selected {
        Some(index) if index >= len => len.checked_sub(1),
        other => other,
    }
}

// ---------------------------------------------------------------------------
// Build context: which "Advanced" blocks are open
// ---------------------------------------------------------------------------

/// The id of the "Advanced" block of the shown page (scrolled into view when it opens).
pub const ADVANCED_ID: &str = "settings-advanced";
/// The id of the header of the "Advanced" block (kept in view after opening).
pub const ADVANCED_HEADER_ID: &str = "settings-advanced-header";
/// The id of the row or heading a search hit leads to (highlighted, scrolled into view).
pub const SEARCH_TARGET_ID: &str = "settings-search-target";

/// What a chosen search hit leads to on its page: a row or a heading, by its text in the
/// shown language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Row(String),
    Section(String),
}

/// What the dialog passes to the page builders while the panel is built (like
/// `focus::scoped`): the page functions keep their signatures and read it from here.
#[derive(Clone, Debug, Default)]
pub(crate) struct BuildCtx {
    /// The pages whose "Advanced" block is open.
    pub open: BTreeSet<Category>,
    /// The row or heading to highlight (the first one with this text).
    pub target: Option<Target>,
    /// The rows of the shown page whose value differs from the default and can be reset:
    /// their label as shown and their key (see `settings_index::changed_keys`).
    pub changed: Vec<(String, &'static str)>,
    /// The target was built (only the first match is highlighted).
    pub found: bool,
    /// Tests: what the builders saw (labels of rows and headings, locked controls).
    #[cfg(test)]
    pub record: Option<Vec<Recorded>>,
    /// Tests: an "Advanced" block is being built.
    #[cfg(test)]
    pub inside: bool,
}

impl BuildCtx {
    /// The context of a panel whose pages in `open` show their "Advanced" block.
    pub(crate) fn opened(open: BTreeSet<Category>) -> Self {
        Self {
            open,
            ..Self::default()
        }
    }
}

/// One thing a page builder made, as a test sees it.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Recorded {
    pub kind: RecordKind,
    pub label: String,
    /// Built inside an "Advanced" block.
    pub advanced: bool,
}

/// What kind of thing a builder made (only recorded in tests).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecordKind {
    /// A `setting()` row.
    Row,
    /// The heading of a `section()` or a `heading()`.
    Section,
    /// A control the system policy holds.
    Locked,
    /// The row or heading a search hit leads to, highlighted.
    Target,
    /// A row marked as changed, with "Reset".
    Changed,
}

thread_local! {
    static BUILD: RefCell<Option<BuildCtx>> = const { RefCell::new(None) };
}

/// Runs `build` with `ctx` as the build context and gives the context back (tests read what
/// was recorded). Outside of it (page functions called directly) nothing is open.
pub(crate) fn with_build<T>(ctx: BuildCtx, build: impl FnOnce() -> T) -> (T, BuildCtx) {
    let previous = BUILD.with(|cell| cell.replace(Some(ctx)));
    let out = build();
    let ctx = BUILD
        .with(|cell| cell.replace(previous))
        .unwrap_or_default();
    (out, ctx)
}

/// Builds with every "Advanced" block open (tests that call page functions directly).
#[cfg(test)]
pub(crate) fn with_all_open<T>(build: impl FnOnce() -> T) -> T {
    with_build(BuildCtx::opened(Category::ALL.into_iter().collect()), build).0
}

/// Whether the row (`kind` Row) or heading (Section) with `label` is the search target and
/// the first one built: it is then highlighted.
fn target_hit(kind: RecordKind, label: &str) -> bool {
    let hit = BUILD.with(|cell| {
        let mut cell = cell.borrow_mut();
        let Some(ctx) = cell.as_mut() else {
            return false;
        };
        let hit = !ctx.found
            && match (&ctx.target, kind) {
                (Some(Target::Row(text)), RecordKind::Row)
                | (Some(Target::Section(text)), RecordKind::Section) => text == label,
                _ => false,
            };
        ctx.found |= hit;
        hit
    });
    if hit {
        record(RecordKind::Target, label);
    }
    hit
}

/// The key of the row with `label` when its value differs from the default and can be reset.
fn changed_key(label: &str) -> Option<&'static str> {
    BUILD.with(|cell| {
        cell.borrow().as_ref().and_then(|ctx| {
            ctx.changed
                .iter()
                .find(|(shown, _)| shown == label)
                .map(|(_, key)| *key)
        })
    })
}

/// The search target, on a soft verdigris ground.
fn highlighted<'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    container(content)
        .id(SEARCH_TARGET_ID)
        .padding([0.0, dim::space_s()])
        .width(Length::Fill)
        .style(|_| container::Style {
            background: Some(Background::Color(theme::tokens().verdigris_soft)),
            border: Border {
                radius: dim::radius_button().into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

/// Whether the "Advanced" block of `page` is open in the panel being built.
fn advanced_open(page: Category) -> bool {
    BUILD.with(|cell| {
        cell.borrow()
            .as_ref()
            .is_some_and(|ctx| ctx.open.contains(&page))
    })
}

/// Notes what a builder made, while a test records.
#[cfg(test)]
fn record(kind: RecordKind, label: &str) {
    BUILD.with(|cell| {
        if let Some(ctx) = cell.borrow_mut().as_mut() {
            let advanced = ctx.inside;
            if let Some(record) = ctx.record.as_mut() {
                record.push(Recorded {
                    kind,
                    label: label.to_owned(),
                    advanced,
                });
            }
        }
    });
}

#[cfg(not(test))]
fn record(_kind: RecordKind, _label: &str) {}

/// Builds the rows of an "Advanced" block.
#[cfg(not(test))]
fn inside_advanced<T>(build: impl FnOnce() -> T) -> T {
    build()
}

/// Builds the rows of an "Advanced" block and marks what is recorded meanwhile.
#[cfg(test)]
fn inside_advanced<T>(build: impl FnOnce() -> T) -> T {
    let set = |inside: bool| {
        BUILD.with(|cell| {
            if let Some(ctx) = cell.borrow_mut().as_mut() {
                ctx.inside = inside;
            }
        });
    };
    set(true);
    let out = build();
    set(false);
    out
}

/// The collapsible "Advanced" block at the end of a page: rarely needed options, closed at
/// every opening of the dialog. `changed` is how many of them differ from the default (shown
/// on the header, so a changed value is never invisible). `sections` is only called while the
/// block is open, so its controls never register for the keyboard focus while it is closed.
pub(crate) fn advanced<'a>(
    page: Category,
    changed: usize,
    sections: impl FnOnce() -> Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let open = advanced_open(page);
    let t = theme::tokens();
    let glyph = if open {
        Glyph::ChevronUp
    } else {
        Glyph::ChevronDown
    };
    let mut label = row![
        icons::icon(glyph, t.text_secondary, dim::scaled(14.0)),
        text(tr("Advanced"))
            .size(dim::font_ui())
            .font(fonts::UI_MEDIUM),
    ]
    .spacing(dim::space_s())
    .align_y(Alignment::Center);
    if changed > 0 {
        label = label.push(
            text(fill(tr("· {n} changed"), &[("n", &changed.to_string())]))
                .size(dim::font_ui())
                .color(t.text_tertiary),
        );
    }
    let toggle = Message::ToggleAdvanced(page);
    let radius = dim::radius_button();
    let header = button(label)
        .on_press(toggle.clone())
        .width(Length::Fill)
        .padding([dim::space_xs(), dim::space_xs()])
        .style(overlay::row_style(false, radius));
    let header = container(focus::control(header, Spec::press(Some(toggle)), radius))
        .id(ADVANCED_HEADER_ID)
        .width(Length::Fill);
    let mut block = column![overlay::divider(), header]
        .spacing(dim::space_s())
        .width(Length::Fill);
    if open {
        let rows = inside_advanced(sections);
        block = block.push(
            container(column(rows).spacing(dim::space_xxl()).width(Length::Fill)).padding(
                iced::Padding {
                    top: dim::space_m(),
                    ..iced::Padding::ZERO
                },
            ),
        );
    }
    container(block).id(ADVANCED_ID).width(Length::Fill).into()
}

/// The heading of a part of a page that is no `section` (Appearance's parts).
pub(crate) fn heading<'a>(title: &str) -> Element<'a, Message> {
    record(RecordKind::Section, title);
    let label = overlay::section_label(title);
    if target_hit(RecordKind::Section, title) {
        highlighted(label)
    } else {
        label
    }
}

// ---------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------

/// A row: label (with an optional hint below) on the left, the control on the right.
pub(crate) fn setting<'a>(
    label: String,
    hint: Option<String>,
    control: Element<'a, Message>,
) -> Element<'a, Message> {
    let hit = !label.is_empty() && {
        record(RecordKind::Row, &label);
        target_hit(RecordKind::Row, &label)
    };
    let changed = changed_key(&label);
    if changed.is_some() {
        record(RecordKind::Changed, &label);
    }
    let name = row![text(label).size(dim::font_ui())]
        .push(changed.map(|_| changed_dot()))
        .spacing(dim::space_s())
        .align_y(Alignment::Center);
    let mut texts = column![name].spacing(dim::space_xxs());
    if let Some(hint) = hint {
        texts = texts.push(overlay::hint(hint));
    }
    // "Reset" after the control: the keyboard focus reaches it after the control, as it is shown.
    let line = row![container(texts).width(Length::Fill), control]
        .push(changed.map(|key| {
            tip::tip(
                button_of(
                    tr("Reset"),
                    ButtonKind::Secondary,
                    Some(Message::Reset(key)),
                ),
                tr("Back to the default value"),
                tip::Position::Bottom,
            )
        }))
        .spacing(dim::space_xl())
        .align_y(Alignment::Center)
        .padding([dim::scaled(10.0), 0.0]);
    let line: Element<'a, Message> = line.into();
    if hit {
        highlighted(line)
    } else {
        line
    }
}

/// The mark after the label of a changed option: a small verdigris dot.
fn changed_dot<'a>() -> Element<'a, Message> {
    let size = dim::scaled(6.0);
    container(space::horizontal())
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .style(move |_| container::Style {
            background: Some(Background::Color(theme::tokens().verdigris_text)),
            border: Border {
                radius: (size / 2.0).into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

/// The label of an option that is no [`setting`] row (a list or text field below its label):
/// the search finds it like a row and highlights it when a hit leads to it.
pub(crate) fn row_label<'a>(label: &str) -> Element<'a, Message> {
    record(RecordKind::Row, label);
    let shown: Element<'a, Message> = text(label.to_owned()).size(dim::font_ui()).into();
    if target_hit(RecordKind::Row, label) {
        highlighted(shown)
    } else {
        shown
    }
}

/// A group of rows below a small upper-case heading, with a hairline between the rows.
pub(crate) fn section<'a>(
    title: Option<&str>,
    rows: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut body = column![].width(Length::Fill);
    for (i, element) in rows.into_iter().enumerate() {
        if i > 0 {
            body = body.push(overlay::divider());
        }
        body = body.push(element);
    }
    match title {
        Some(title) => column![heading(title), body]
            .spacing(dim::space_s())
            .width(Length::Fill)
            .into(),
        None => body.into(),
    }
}

/// A page: its sections one below the other.
pub(crate) fn page<'a>(sections: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    column(sections)
        .spacing(dim::space_xxl())
        .width(Length::Fill)
        .into()
}

pub(crate) fn error_hint<'a>(message: String) -> Element<'a, Message> {
    overlay::hint_colored(message, theme::tokens().live_text)
}

/// A note in copper: not an error, but worth a second look (secrets, a scope that does not fit).
pub(crate) fn note_hint<'a>(note: String) -> Element<'a, Message> {
    overlay::hint_colored(note, theme::tokens().copper_text)
}

pub(crate) fn switch<'a>(on: bool, change: impl Fn(bool) -> Change + 'a) -> Element<'a, Message> {
    switch_with(on, move |value| Message::Set(change(value)))
}

/// A switch that sends a message of its page.
pub(crate) fn switch_with<'a>(
    on: bool,
    message: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    // Enter and Space flip the switch like a click does.
    let flipped = message(!on);
    let toggler = overlay::switch_bare(on, message);
    focus::control(toggler, Spec::press(Some(flipped)), dim::scaled(10.0))
}

/// A switch the system policy holds: greyed out, shows `on`, skipped by the keyboard focus.
pub(crate) fn locked_switch<'a>(on: bool) -> Element<'a, Message> {
    record(RecordKind::Locked, "switch");
    row![
        lock_mark(),
        focus::control(
            overlay::switch_locked(on),
            Spec::press(None),
            dim::scaled(10.0),
        )
    ]
    .spacing(dim::space_s())
    .align_y(Alignment::Center)
    .into()
}

/// A value the system policy holds, shown as text after the lock.
pub(crate) fn locked_value<'a>(value: String) -> Element<'a, Message> {
    record(RecordKind::Locked, "value");
    row![lock_mark(), muted(value)]
        .spacing(dim::space_s())
        .align_y(Alignment::Center)
        .into()
}

/// The lock before a control the system policy holds.
fn lock_mark<'a>() -> Element<'a, Message> {
    tip::tip(
        icons::icon(
            Glyph::Lock,
            theme::tokens().text_tertiary,
            dim::scaled(14.0),
        ),
        tr("Set by the system policy."),
        tip::Position::Bottom,
    )
}

/// A tick box with its label; pressing it (or Space/Enter on it) flips it.
pub(crate) fn tick<'a>(
    label: &str,
    on: bool,
    message: impl Fn(bool) -> Message,
) -> Element<'a, Message> {
    let flipped = message(!on);
    let content = row![
        overlay::checkbox_mark(on),
        text(label.to_owned()).size(dim::font_ui())
    ]
    .spacing(dim::space_m())
    .align_y(Alignment::Center);
    let radius = dim::radius_button();
    let item = button(content)
        .on_press(flipped.clone())
        .padding([dim::space_xs(), dim::space_xs()])
        .style(overlay::row_style(false, radius));
    focus::control(item, Spec::press(Some(flipped)), radius)
}

/// A tick that cannot change: checked, greyed out, skipped by the keyboard focus.
pub(crate) fn locked_tick<'a>(label: &str) -> Element<'a, Message> {
    record(RecordKind::Locked, label);
    let content = row![
        overlay::checkbox_mark(true),
        text(label.to_owned())
            .size(dim::font_ui())
            .color(theme::tokens().text_tertiary),
        lock_mark(),
    ]
    .spacing(dim::space_m())
    .align_y(Alignment::Center);
    let radius = dim::radius_button();
    let item = button(content)
        .padding([dim::space_xs(), dim::space_xs()])
        .style(overlay::row_style(false, radius));
    focus::control(item, Spec::press(None), radius)
}

/// The hint of a row the system policy holds.
pub(crate) fn policy_hint() -> String {
    tr("Set by the system policy.").to_owned()
}

/// Which of the options is the selected one (exactly one at most).
pub(crate) fn segment_states<T: PartialEq>(options: &[(T, String)], selected: &T) -> Vec<bool> {
    options.iter().map(|(value, _)| value == selected).collect()
}

/// A track of buttons of which exactly one is selected (2–4 choices).
pub(crate) fn segmented<'a, T: Copy + PartialEq + 'a>(
    options: Vec<(T, String)>,
    selected: T,
    change: impl Fn(T) -> Change + 'a,
) -> Element<'a, Message> {
    segmented_of(options, selected, move |value| Message::Set(change(value)))
}

/// [`segmented`] for any message: `on` gives the message that chooses a value (dialogs and
/// editors outside the settings changes).
pub(crate) fn segmented_of<'a, T: Copy + PartialEq + 'a, M: Clone + 'static>(
    options: Vec<(T, String)>,
    selected: T,
    on: impl Fn(T) -> M + 'a,
) -> Element<'a, M> {
    let states = segment_states(&options, &selected);
    let group = focus::new_group();
    let buttons = options
        .into_iter()
        .zip(states)
        .map(|((value, label), is_selected)| {
            let font = if is_selected {
                fonts::UI_MEDIUM
            } else {
                fonts::UI_FONT
            };
            let message = on(value);
            let segment = button(text(label).size(dim::font_ui()).font(font))
                .padding([dim::scaled(5.0), dim::space_l()])
                .on_press(message.clone())
                .style(move |_, status| segment_style(is_selected, status));
            // The arrow keys move between the segments and choose; Tab stops at the chosen one.
            focus::control(
                segment,
                Spec::radio(group, is_selected, message),
                dim::radius_button(),
            )
        });
    // The focus ring of a segment takes the room the gaps and the track padding had.
    let ring = dim::focus_ring_room();
    container(row(buttons))
        .padding((dim::scaled(3.0) - ring).max(0.0))
        .style(|_| {
            let t = theme::tokens();
            container::Style {
                background: Some(Background::Color(t.fill_subtle)),
                border: Border {
                    color: t.line,
                    width: dim::border_width(),
                    radius: dim::radius_button_large().into(),
                },
                ..container::Style::default()
            }
        })
        .into()
}

fn segment_style(selected: bool, status: button::Status) -> button::Style {
    let t = theme::tokens();
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let (background, text_color) = if selected {
        (Some(t.verdigris_soft_strong), t.verdigris_text)
    } else if hovered {
        (Some(t.fill_button), t.text)
    } else {
        (None, t.text_secondary)
    };
    button::Style {
        background: background.map(Background::Color),
        text_color,
        border: Border {
            radius: dim::radius_button().into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

/// The values the "−" and "+" buttons of a stepper lead to: `None` where the
/// value already sits at the limit; a step never leaves `min..=max`.
pub(crate) fn step_targets(
    value: f32,
    step: f32,
    min: f32,
    max: f32,
) -> (Option<f32>, Option<f32>) {
    let down = (value > min).then(|| (value - step).clamp(min, max));
    let up = (value < max).then(|| (value + step).clamp(min, max));
    (down, up)
}

fn step_button<'a>(
    label: &'static str,
    help: &'static str,
    message: Option<Message>,
) -> Element<'a, Message> {
    let step = button(container(text(label).size(dim::scaled(16.0))).center(Length::Fill))
        .width(Length::Fixed(dim::scaled(40.0)))
        .height(Length::Fixed(
            dim::field_height() - 2.0 * dim::border_width(),
        ))
        .padding(0)
        .on_press_maybe(message)
        .style(|_, status| {
            let t = theme::tokens();
            let (background, text_color) = match status {
                button::Status::Disabled => (None, t.text_weak),
                button::Status::Hovered | button::Status::Pressed => (Some(t.fill_subtle), t.text),
                button::Status::Active => (None, t.text_icon),
            };
            button::Style {
                background: background.map(Background::Color),
                text_color,
                border: Border {
                    radius: dim::radius_button_large().into(),
                    ..Border::default()
                },
                ..button::Style::default()
            }
        });
    tip::tip(step, help, tip::Position::Top)
}

/// A number field with "−" and "+" buttons; `input` is the (typable) value,
/// `unit` the small text after it, `invalid` marks the frame in the warning colour.
pub(crate) fn stepper<'a>(
    input: Element<'a, Message>,
    unit: Option<&'static str>,
    minus: Option<Message>,
    plus: Option<Message>,
    invalid: bool,
) -> Element<'a, Message> {
    let mut middle = row![input].align_y(Alignment::Center);
    if let Some(unit) = unit {
        middle = middle.push(
            text(unit)
                .size(dim::font_ui())
                .color(theme::tokens().text_tertiary),
        );
    }
    let keys = Spec::adjust(minus.clone(), plus.clone());
    let frame = row![
        step_button("−", tr("Decrease"), minus),
        middle.spacing(dim::space_xs()),
        step_button("+", tr("Increase"), plus)
    ]
    .align_y(Alignment::Center);
    let frame = container(frame)
        .height(Length::Fixed(dim::field_height()))
        .align_y(iced::alignment::Vertical::Center)
        .style(move |_| {
            let t = theme::tokens();
            container::Style {
                background: Some(Background::Color(t.fill_subtle)),
                border: Border {
                    color: if invalid { t.live_text } else { t.line },
                    width: dim::border_width(),
                    radius: dim::radius_button_large().into(),
                },
                ..container::Style::default()
            }
        });
    // Left and Down make less, Right and Up more.
    focus::control(frame, keys, dim::radius_button_large())
}

/// The typable value of a stepper: centred, without a frame of its own. `id` names the field
/// for the keyboard focus.
pub(crate) fn value_input<'a>(
    id: &'static str,
    shown: &str,
    on_input: impl Fn(String) -> Message + 'a,
    width: f32,
) -> Element<'a, Message> {
    value_input_with_submit(id, shown, on_input, Message::FieldSubmitted, width)
}

/// A read-only stepper value: `shown` centred in a slot `width` wide.
pub(crate) fn stepper_value<'a>(shown: String, width: f32) -> Element<'a, Message> {
    container(text(shown).size(dim::font_ui()).color(theme::tokens().text))
        .center_x(Length::Fixed(dim::scaled(width)))
        .into()
}

/// Like [`value_input`], with the message Enter sends.
fn value_input_with_submit<'a>(
    id: &'static str,
    shown: &str,
    on_input: impl Fn(String) -> Message + 'a,
    on_submit: Message,
    width: f32,
) -> Element<'a, Message> {
    let input = text_input("", shown)
        .id(id)
        .on_input(on_input)
        .on_submit(on_submit)
        .size(dim::font_ui())
        .padding([dim::space_s(), 0.0])
        .align_x(Alignment::Center)
        .width(Length::Fixed(dim::scaled(width)))
        .style(overlay::bare_input_style);
    focus::control(input, Spec::text(id.into()), dim::radius_small())
}

/// A boxed text field of the given width; `id` names it for the keyboard focus.
pub(crate) fn field<'a>(
    id: &'static str,
    placeholder: &str,
    value: &str,
    on_input: impl Fn(String) -> Message + 'a,
    width: Length,
) -> Element<'a, Message> {
    field_of(id, text_input(placeholder, value), on_input, width)
}

/// [`field`] for a secret the masking cannot recognise: dots while presentation mode is on.
pub(crate) fn secret_field<'a>(
    id: &'static str,
    placeholder: &str,
    value: &str,
    on_input: impl Fn(String) -> Message + 'a,
    width: Length,
) -> Element<'a, Message> {
    let input = secret_input(placeholder, value, crate::present_view::active());
    field_of(id, input, on_input, width)
}

fn field_of<'a>(
    id: &'static str,
    input: iced::widget::TextInput<'a, Message>,
    on_input: impl Fn(String) -> Message + 'a,
    width: Length,
) -> Element<'a, Message> {
    let input = input
        .id(id)
        .on_input(on_input)
        .on_submit(Message::FieldSubmitted)
        .size(dim::font_ui())
        .padding([dim::scaled(10.0), dim::space_l()])
        .width(width)
        .style(overlay::input_style(dim::radius_button_large()));
    focus::control(input, Spec::text(id.into()), dim::radius_button_large())
}

/// A multi-line editor `height` high (the keyboard stop `id`; Tab moves on, it never inserts
/// a tab).
pub(crate) fn text_area<'a>(
    id: &'static str,
    content: &'a text_editor::Content,
    placeholder: Option<&'a str>,
    height: f32,
    on_action: impl Fn(text_editor::Action) -> Message + 'a,
) -> Element<'a, Message> {
    let mut editor = text_editor(content)
        .id(id)
        .on_action(on_action)
        .size(dim::font_ui())
        .padding(dim::space_m() + dim::space_xxs())
        .height(Length::Fixed(dim::scaled(height)))
        .style(overlay::editor_style(dim::radius_button_large()));
    if let Some(placeholder) = placeholder {
        editor = editor.placeholder(placeholder);
    }
    let editor = editor.highlight_with::<crate::present_view::Hide>(
        crate::present_view::generation(),
        crate::present_view::hide_format,
    );
    focus::control(editor, Spec::text(id.into()), dim::radius_button_large())
}

/// A dialog-sized button for settings rows.
pub(crate) fn button_of<'a>(
    label: &str,
    kind: ButtonKind,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    focus::control(
        overlay::compact_action(label.to_owned(), kind, on_press.clone()),
        Spec::press(on_press),
        dim::radius_button(),
    )
}

/// "Question?  [Cancel] [confirm]": a delete, clear or remove that waits for its confirmation.
pub(crate) fn confirm_row<'a>(
    question: &str,
    cancel: Message,
    confirm_label: &str,
    confirm: Message,
) -> Element<'a, Message> {
    row![
        text(question.to_owned()).size(dim::font_ui()),
        button_of(tr("Cancel"), ButtonKind::Secondary, Some(cancel)),
        button_of(confirm_label, ButtonKind::Danger, Some(confirm)),
    ]
    .spacing(dim::space_m())
    .align_y(Alignment::Center)
    .into()
}

/// A hint line in the weak colour.
pub(crate) fn muted<'a>(content: String) -> Element<'a, Message> {
    overlay::hint(content)
}

/// Line height of a text input as a multiple of its font size (iced's default).
const INPUT_LINE_HEIGHT: f32 = 1.3;

/// Vertical padding of a path field, so that it is exactly as high as the button next to it
/// (`dim::control_height()`).
pub(crate) fn path_field_padding_y() -> f32 {
    ((dim::control_height() - dim::font_ui() * INPUT_LINE_HEIGHT) / 2.0).max(0.0)
}

/// The button next to a path field: as high as the field and with its corner radius.
pub(crate) fn field_button<'a>(
    label: &str,
    kind: ButtonKind,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    focus::control(
        overlay::action(label.to_owned(), kind, on_press.clone()),
        Spec::press(on_press),
        dim::radius_button_large(),
    )
}

/// A path field (a keyboard stop `id`; Enter sends `on_submit`, if any) with `button`
/// (`field_button`) next to it.
pub(crate) fn path_row<'a>(
    id: &'static str,
    placeholder: &str,
    value: &str,
    on_input: impl Fn(String) -> Message + 'a,
    on_submit: Option<Message>,
    button: Element<'a, Message>,
) -> Element<'a, Message> {
    field_row(
        id,
        text_input(placeholder, value),
        on_input,
        on_submit,
        button,
    )
}

/// [`path_row`] for a secret the masking cannot recognise: dots while `hidden`.
pub(crate) fn secret_row<'a>(
    id: &'static str,
    placeholder: &str,
    value: &str,
    hidden: bool,
    on_input: impl Fn(String) -> Message + 'a,
    on_submit: Option<Message>,
    button: Element<'a, Message>,
) -> Element<'a, Message> {
    let input = secret_input(placeholder, value, hidden);
    field_row(id, input, on_input, on_submit, button)
}

fn field_row<'a>(
    id: &'static str,
    input: iced::widget::TextInput<'a, Message>,
    on_input: impl Fn(String) -> Message + 'a,
    on_submit: Option<Message>,
    button: Element<'a, Message>,
) -> Element<'a, Message> {
    let mut input = input
        .id(id)
        .on_input(on_input)
        .size(dim::font_ui())
        .padding([path_field_padding_y(), dim::space_l()])
        .width(Length::Fill)
        .style(overlay::input_style(dim::radius_button_large()));
    if let Some(submit) = on_submit {
        input = input.on_submit(submit);
    }
    let input = focus::control(input, Spec::text(id.into()), dim::radius_button_large());
    row![input, button]
        .spacing(dim::space_m())
        .align_y(Alignment::Center)
        .into()
}

/// A row of a list on a settings page (profiles, snippets, layouts): the name with an optional
/// `badge` after it, a hint at the right in the weak colour. A keyboard stop of `group`;
/// pressing it sends `message`.
pub(crate) fn list_row<'a>(
    group: u32,
    message: Message,
    name: String,
    badge: Option<&str>,
    hint: String,
    selected: bool,
) -> Element<'a, Message> {
    let t = theme::tokens();
    let mut name = row![text(name)
        .size(dim::font_ui())
        .wrapping(text::Wrapping::None)]
    .spacing(dim::space_m())
    .align_y(Alignment::Center);
    if let Some(badge) = badge {
        name = name.push(
            text(badge.to_owned())
                .size(dim::font_caption())
                .color(t.verdigris_text),
        );
    }
    let content = row![
        container(name).width(Length::FillPortion(1)),
        container(
            text(hint)
                .size(dim::font_caption())
                .color(t.text_weak)
                .wrapping(text::Wrapping::None)
        )
        .width(Length::FillPortion(1)),
    ]
    .spacing(dim::space_l())
    .align_y(iced::Alignment::Center);
    let radius = dim::radius_button();
    let item = button(container(content).center_y(Length::Fill))
        .on_press(message.clone())
        .width(Length::Fill)
        .height(Length::Fixed(dim::menu_row_height()))
        .padding([0.0, dim::scaled(10.0)])
        .style(overlay::row_style(selected, radius));
    focus::control(item, Spec::list_row(group, Some(message)), radius)
}

/// A hit of the settings search: the option with an optional `badge` after it, and below it
/// in the weak colour where it is. Two lines, so that a long option (German above all) never
/// runs into the place. A keyboard stop of `group`; pressing it sends `message`.
pub(crate) fn search_row<'a>(
    group: u32,
    message: Message,
    name: String,
    badge: Option<&str>,
    place: String,
) -> Element<'a, Message> {
    let t = theme::tokens();
    let mut name = row![text(name)
        .size(dim::font_ui())
        .wrapping(text::Wrapping::None)]
    .spacing(dim::space_m())
    .align_y(Alignment::Center);
    if let Some(badge) = badge {
        name = name.push(
            text(badge.to_owned())
                .size(dim::font_caption())
                .color(t.verdigris_text),
        );
    }
    let content = column![
        name,
        text(place)
            .size(dim::font_caption())
            .color(t.text_weak)
            .wrapping(text::Wrapping::None)
    ]
    .spacing(dim::space_xxs())
    .width(Length::Fill);
    let radius = dim::radius_button();
    let item = button(content)
        .on_press(message.clone())
        .width(Length::Fill)
        .padding([dim::space_xs(), dim::scaled(10.0)])
        .style(overlay::row_style(false, radius));
    focus::control(item, Spec::list_row(group, Some(message)), radius)
}

/// A row on an inset card (host lists, broadcast selections): the name with its details below
/// in the weak colour, the controls at the right.
pub(crate) fn card_row<'a>(
    name: impl Into<Element<'a, Message>>,
    details: String,
    controls: Row<'a, Message>,
) -> Element<'a, Message> {
    overlay::inset(
        row![
            container(column![name.into(), muted(details)].spacing(dim::space_xxs()))
                .width(Length::Fill),
            controls
        ]
        .spacing(dim::space_l())
        .align_y(Alignment::Center),
    )
    .padding([dim::scaled(10.0), dim::space_l()])
    .width(Length::Fill)
    .into()
}

/// The keyboard stop of a [`list_row`] that is not built (a long list, see `listwindow`).
pub(crate) fn list_row_stop(group: u32, message: Message) {
    let _ = focus::register_with_id(Spec::list_row(group, Some(message)));
}

/// An entry of a pick list: the value and the text shown for it.
#[derive(Clone, PartialEq)]
struct Choice<T> {
    value: T,
    label: String,
}

impl<T> std::fmt::Display for Choice<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The list draws its own text, not a widget of `present_view`.
        f.write_str(&crate::present_view::shown(&self.label))
    }
}

// ---------------------------------------------------------------------------
// General
// ---------------------------------------------------------------------------

/// What the environment says about some settings, read once when the dialog opens (nothing
/// changes these variables while Patina runs).
pub struct Environment {
    /// `PATINA_NO_UPDATE` switches the update check off.
    no_update: bool,
    /// `PATINA_NO_ANIMATIONS` switches the animations off.
    no_animations: bool,
    /// The log level `PATINA_LOG` forces, if any.
    log_override: Option<LogLevelSetting>,
    wayland: bool,
    /// See [`blur_offered`].
    blur_offered: bool,
    config_path: Option<PathBuf>,
    home: Option<PathBuf>,
}

impl Environment {
    pub fn read() -> Self {
        Self {
            no_update: update_check_overridden(std::env::var("PATINA_NO_UPDATE").ok().as_deref()),
            no_animations: crate::anim::env_disabled(
                std::env::var("PATINA_NO_ANIMATIONS").ok().as_deref(),
            ),
            log_override: crate::logging::env_overrides(),
            wayland: crate::startup::on_wayland(),
            blur_offered: blur_offered(),
            config_path: crate::config::config_path(),
            home: std::env::var_os("HOME").map(PathBuf::from),
        }
    }

    /// The config file as the footer of the dialog shows it.
    pub fn config_location(&self) -> String {
        crate::settings_ui::config_location(self.config_path.as_deref(), self.home.as_deref())
    }
}

/// True if the environment switches the update check off no matter what the setting says.
pub fn update_check_overridden(variable: Option<&str>) -> bool {
    variable == Some("1")
}

/// The hint below the animations switch: the environment overrides the setting.
fn animations_hint(overridden: bool) -> Option<String> {
    Some(if overridden {
        tr("PATINA_NO_ANIMATIONS is set: no animations, whatever is chosen here.").to_owned()
    } else {
        tr("Subtle fades for dialogs and tabs. Off automatically when the system turns animations off.").to_owned()
    })
}

/// The entries of the log level control, in the order of the levels.
fn log_levels() -> Vec<(LogLevelSetting, String)> {
    vec![
        (LogLevelSetting::Error, tr("Error").to_owned()),
        (LogLevelSetting::Warn, tr("Warn").to_owned()),
        (LogLevelSetting::Info, tr("Info").to_owned()),
        (LogLevelSetting::Debug, tr("Debug").to_owned()),
        (LogLevelSetting::Trace, tr("Trace").to_owned()),
    ]
}

/// The hint below the log level: where the file is, that the change applies at once, and
/// what `PATINA_LOG` does. `overriding` is the level the environment forces, if any.
fn log_level_hint(overriding: Option<LogLevelSetting>) -> String {
    match overriding {
        Some(level) => fill(
            tr("PATINA_LOG is set ({level}): the log uses that level, whatever is chosen here."),
            &[("level", level.id())],
        ),
        None => tr("What patina.log in Patina's state folder records. Applies at once, no restart needed. Never contains terminal contents or typed text.")
            .to_owned(),
    }
}

/// The row "Check for updates now": the installed version, the result of the last check (or
/// why the button cannot be used) and the button. Usable also with the automatic check off.
fn update_check_row<'a>(
    check: &crate::update_check::ManualCheck,
    env_off: bool,
) -> Element<'a, Message> {
    use crate::update_check::{blocked_hint, ManualCheck};
    let checking = *check == ManualCheck::Checking;
    let label = if checking {
        tr("Checking…")
    } else {
        tr("Check for updates now")
    };
    let on_press = (crate::updater::enabled() && !checking).then_some(Message::CheckUpdatesNow);
    setting(
        fill(
            tr("Installed version: {version}"),
            &[("version", env!("CARGO_PKG_VERSION"))],
        ),
        check
            .status()
            .or_else(|| blocked_hint(cfg!(debug_assertions), env_off)),
        button_of(label, ButtonKind::Secondary, on_press),
    )
}

pub fn general<'a>(
    settings: &'a Settings,
    check: &crate::update_check::ManualCheck,
    env: &Environment,
) -> Element<'a, Message> {
    // Language names are shown in their own language.
    let languages = vec![
        (LanguageSetting::Auto, tr("Automatic").to_owned()),
        (LanguageSetting::English, "English".to_owned()),
        (LanguageSetting::German, "Deutsch".to_owned()),
    ];
    let policy = crate::policy::current();
    let updates_locked = policy.locked(crate::policy::Locked::CheckUpdates);
    let updates_hint = if updates_locked {
        Some(tr("Set by the system policy: Patina does not check for updates.").to_owned())
    } else if env.no_update {
        Some(
            tr("PATINA_NO_UPDATE is set: updates are not checked, whatever is chosen here.")
                .to_owned(),
        )
    } else {
        policy.updater_notice_only().then(|| {
            tr("Set by the system policy: Patina shows new versions, your administrator installs them.")
                .to_owned()
        })
    };
    page(vec![
        section(
            None,
            vec![
                setting(
                    tr("Language").to_owned(),
                    None,
                    segmented(languages, settings.general.language, Change::Language),
                ),
                setting(
                    tr("Check for updates automatically").to_owned(),
                    updates_hint,
                    // Built here, in the order of the page: the keyboard focus counts controls as they are built.
                    if updates_locked {
                        locked_switch(false)
                    } else {
                        switch(settings.general.check_updates, Change::CheckUpdates)
                    },
                ),
                update_check_row(check, env.no_update),
                setting(
                    tr("Restore session at startup").to_owned(),
                    Some(tr("Reopens tabs, splits, folders and pane names.").to_owned()),
                    switch(settings.general.restore_session, Change::RestoreSession),
                ),
                persistent_sessions_row(settings),
                setting(
                    tr("Animations").to_owned(),
                    animations_hint(env.no_animations),
                    switch(settings.general.animations, Change::Animations),
                ),
            ],
        ),
        section(
            Some(tr("Dropdown window")),
            dropdown_rows(&settings.dropdown, env.wayland),
        ),
    ])
}

/// The System page: program-wide options that are rarely needed.
pub fn system<'a>(
    settings: &'a Settings,
    env: &Environment,
    tool_check: Element<'a, Message>,
) -> Element<'a, Message> {
    let mut rows = vec![
        setting(
            tr("One Patina for all windows").to_owned(),
            Some(tr("Starting Patina again opens a window in the running one (patina --toggle always reaches the Patina with the dropdown window). Applies from the next start.").to_owned()),
            switch(settings.general.single_instance, Change::SingleInstance),
        ),
        setting(
            tr("Log level").to_owned(),
            Some(log_level_hint(env.log_override)),
            segmented(log_levels(), settings.general.log_level, Change::LogLevel),
        ),
    ];
    rows.extend(software_rendering_rows(settings));
    page(vec![section(None, rows), tool_check])
}

/// "Clipboard history": how long Patina keeps its copies (see `cliphistory.rs`); off and locked
/// when the policy forbids it.
fn clipboard_history_row(settings: &Settings) -> Element<'_, Message> {
    let label = tr("Clipboard history").to_owned();
    if crate::policy::current().locked(crate::policy::Locked::ClipboardHistory) {
        return setting(label, Some(policy_hint()), locked_switch(false));
    }
    let minutes = |count: u32| fill(tr("{count} min"), &[("count", &count.to_string())]);
    let options = vec![
        (0, tr("Off").to_owned()),
        (5, minutes(5)),
        (15, minutes(15)),
        (60, minutes(60)),
    ];
    setting(
        label,
        Some(
            tr("Patina's own copies, kept only in memory for this long. Copies with a password or key are never kept.")
                .to_owned(),
        ),
        segmented(
            options,
            settings.terminal.clipboard_history_minutes,
            Change::ClipboardHistory,
        ),
    )
}

/// "Keep shells running in the background" (persistent sessions); off and locked when the
/// policy forbids it.
fn persistent_sessions_row(settings: &Settings) -> Element<'_, Message> {
    let label = tr("Keep shells running in the background").to_owned();
    if crate::policy::current().locked(crate::policy::Locked::PersistentSessions) {
        return setting(label, Some(policy_hint()), locked_switch(false));
    }
    setting(
        label,
        Some(
            tr("When you close Patina, it asks whether your shells and ssh connections keep running. The next start brings them back with their tabs and output. Applies to shells opened from now on.")
                .to_owned(),
        ),
        switch(
            settings.general.persistent_sessions,
            Change::PersistentSessions,
        ),
    )
}

/// The steps of the dropdown window's height and width, in percent.
const DROPDOWN_STEP: f32 = 10.0;

/// The rows of the dropdown window (`patina --toggle`); on Wayland the desktop decides where it
/// opens and whether it stays on top, which the hints say.
fn dropdown_rows(dropdown: &crate::config::Dropdown, wayland: bool) -> Vec<Element<'_, Message>> {
    use crate::config::{DropdownScreen, DROPDOWN_HEIGHT_RANGE, DROPDOWN_WIDTH_RANGE};
    let percent = |value: u32, range: (u32, u32), change: fn(u32) -> Change| {
        let (down, up) = step_targets(value as f32, DROPDOWN_STEP, range.0 as f32, range.1 as f32);
        stepper(
            stepper_value(value.to_string(), VALUE_WIDTH - 20.0),
            Some("%"),
            down.map(|value| Message::Set(change(value as u32))),
            up.map(|value| Message::Set(change(value as u32))),
            false,
        )
    };
    let mut screens = vec![
        (DropdownScreen::Follow, tr("Follow").to_owned()),
        (DropdownScreen::Primary, tr("Primary").to_owned()),
    ];
    let shown_numbers = match dropdown.screen {
        DropdownScreen::Number(number) => number.max(3),
        _ => 3,
    };
    screens.extend(
        (1..=shown_numbers).map(|number| (DropdownScreen::Number(number), number.to_string())),
    );
    let placed_by_desktop = wayland.then(|| tr("On Wayland the desktop decides this.").to_owned());
    vec![
        overlay::hint(tr("patina --toggle shows and hides it; in GNOME add a custom keyboard shortcut for that command (Settings → Keyboard). On GNOME (Wayland) it opens as a normal window of this size where the desktop puts it; Super+Up or Alt+Space (Always on Top) help.")),
        setting(
            tr("Height").to_owned(),
            None,
            percent(dropdown.height, DROPDOWN_HEIGHT_RANGE, Change::DropdownHeight),
        ),
        setting(
            tr("Width").to_owned(),
            None,
            percent(dropdown.width, DROPDOWN_WIDTH_RANGE, Change::DropdownWidth),
        ),
        setting(
            tr("Screen").to_owned(),
            Some(placed_by_desktop.clone().unwrap_or_else(|| {
                tr("Follow: the screen of the last Patina window.").to_owned()
            })),
            segmented(screens, dropdown.screen, Change::DropdownScreen),
        ),
        setting(
            tr("Always on top").to_owned(),
            placed_by_desktop,
            switch(dropdown.always_on_top, Change::DropdownOnTop),
        ),
        setting(
            tr("Hide when another app is focused").to_owned(),
            None,
            switch(dropdown.hide_on_unfocus, Change::DropdownHideOnUnfocus),
        ),
    ]
}

// ---------------------------------------------------------------------------
// Appearance
// ---------------------------------------------------------------------------

/// The text of the font size field: what the user typed while it is still
/// meaningful, otherwise the current size.
pub fn font_size_text(edit: Option<&str>, current: f32) -> String {
    match edit {
        Some(typed) if parse_font_size(typed).is_none_or(|size| size == current) => {
            typed.to_owned()
        }
        _ => format_size(current),
    }
}

/// The text of the scrollback field (see `font_size_text`).
pub fn scrollback_text(edit: Option<&str>, current: u32) -> String {
    match edit {
        Some(typed) if parse_scrollback(typed).is_none_or(|lines| lines == current) => {
            typed.to_owned()
        }
        _ => current.to_string(),
    }
}

fn format_size(size: f32) -> String {
    if size.fract() == 0.0 {
        format!("{size:.0}")
    } else {
        size.to_string()
    }
}

/// Family name of the bundled font (the "Default" entry of the font list).
const BUNDLED_FAMILY: &str = crate::fonts::TERMINAL_FAMILY;

/// The font list: the bundled default, the installed fonts, and the configured
/// family even if it is not installed (so it stays visible and selectable).
fn font_choices(fonts: &[String], configured: Option<&str>) -> Vec<Choice<Option<String>>> {
    let default = Choice {
        value: None,
        label: tr("Default (JetBrains Mono)").to_owned(),
    };
    let mut names: Vec<&str> = fonts
        .iter()
        .map(String::as_str)
        .filter(|name| *name != BUNDLED_FAMILY)
        .collect();
    if let Some(configured) =
        configured.filter(|name| *name != BUNDLED_FAMILY && !names.contains(name))
    {
        names.push(configured);
    }
    std::iter::once(default)
        .chain(names.into_iter().map(|name| Choice {
            value: Some(name.to_owned()),
            label: name.to_owned(),
        }))
        .collect()
}

/// The installed monospace fonts (read when the dialog opens) and the font list made of them.
pub struct FontList {
    names: Vec<String>,
    /// `font_choices(names, None)`, built once; see [`FontList::choices`].
    choices: Vec<Choice<Option<String>>>,
}

impl FontList {
    pub fn new(names: Vec<String>) -> Self {
        let choices = font_choices(&names, None);
        Self { names, choices }
    }

    /// `font_choices(names, configured)`: the list built once, unless the configured family
    /// is not installed (it is added) or the language changed since.
    fn choices(&self, configured: Option<&str>) -> Cow<'_, [Choice<Option<String>>]> {
        let missing = configured
            .is_some_and(|name| name != BUNDLED_FAMILY && !self.names.iter().any(|n| n == name));
        let relabelled = self
            .choices
            .first()
            .is_none_or(|default| default.label != tr("Default (JetBrains Mono)"));
        if missing || relabelled {
            Cow::Owned(font_choices(&self.names, configured))
        } else {
            Cow::Borrowed(&self.choices)
        }
    }
}

/// The entry that shows the configured family. The bundled family written out
/// by name (`font_family = "DejaVu Sans Mono"`) is the "Default" entry; the
/// setting itself stays as written, so the file round-trips unchanged.
fn selected_font(
    choices: &[Choice<Option<String>>],
    configured: Option<&str>,
) -> Option<Choice<Option<String>>> {
    let configured = configured.filter(|name| *name != BUNDLED_FAMILY);
    choices
        .iter()
        .find(|choice| choice.value.as_deref() == configured)
        .cloned()
}

/// The messages that choose the font before and after the selected one (`None` at the ends).
fn font_neighbors(
    choices: &[Choice<Option<String>>],
    selected: Option<&Choice<Option<String>>>,
) -> (Option<Message>, Option<Message>) {
    let Some(index) =
        selected.and_then(|selected| choices.iter().position(|choice| choice == selected))
    else {
        return (
            None,
            choices
                .first()
                .map(|choice| Message::Set(Change::FontFamily(choice.value.clone()))),
        );
    };
    let choose =
        |choice: &Choice<Option<String>>| Message::Set(Change::FontFamily(choice.value.clone()));
    (
        index.checked_sub(1).map(|i| choose(&choices[i])),
        choices.get(index + 1).map(choose),
    )
}

/// Colours of the mock terminal in a scheme card, all from the tokens of that scheme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PreviewColors {
    pub surface: Color,
    pub text: Color,
    pub prompt: Color,
    pub dollar: Color,
    pub directory: Color,
}

pub(crate) fn preview_colors(scheme: Scheme) -> PreviewColors {
    let t = theme::tokens_for(scheme);
    PreviewColors {
        // The design shows the dark card on the window colour, the light one on the pane colour.
        surface: if scheme.light() { t.pane } else { t.window },
        text: t.text,
        prompt: t.verdigris_text,
        dollar: t.copper_text,
        directory: t.info_text,
    }
}

/// The schemes a card shows: `None` for "Follow system" (half dark, half light).
pub(crate) fn card_schemes(setting: SchemeSetting) -> (Scheme, Option<Scheme>) {
    match setting.scheme() {
        Some(scheme) => (scheme, None),
        None => (Scheme::PatinaDark, Some(Scheme::PatinaLight)),
    }
}

fn mono<'a>(label: &'static str, color: Color) -> Element<'a, Message> {
    text(label)
        .size(dim::font_caption())
        .font(fonts::TERMINAL_FONT)
        .color(color)
        .into()
}

/// The small terminal window of a card: `~ $ ls` and a listing.
fn mock_terminal<'a>(colors: PreviewColors) -> Element<'a, Message> {
    let lines = column![
        row![
            mono("~", colors.prompt),
            mono(" ", colors.text),
            mono("$", colors.dollar),
            mono(" ls", colors.text)
        ],
        row![
            mono("src", colors.directory),
            mono("  Cargo.toml", colors.text)
        ],
    ]
    .spacing(dim::space_xxs());
    container(lines)
        .padding(dim::scaled(10.0))
        .width(Length::Fill)
        .height(Length::Fixed(dim::scaled(PREVIEW_HEIGHT)))
        .style(move |_| container::Style {
            background: Some(Background::Color(colors.surface)),
            border: Border {
                color: theme::tokens().line,
                width: dim::border_width(),
                radius: dim::radius_button().into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// "Follow system": the dark and the light surface side by side.
fn split_preview<'a>(left: PreviewColors, right: PreviewColors) -> Element<'a, Message> {
    let r = dim::radius_button();
    let half = |color: Color, radius: iced::border::Radius| {
        container(space::horizontal())
            .width(Length::FillPortion(1))
            .height(Length::Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(color)),
                border: Border {
                    color: theme::tokens().line,
                    width: dim::border_width(),
                    radius,
                },
                ..container::Style::default()
            })
    };
    row![
        half(
            left.surface,
            iced::border::Radius {
                top_left: r,
                bottom_left: r,
                top_right: 0.0,
                bottom_right: 0.0
            }
        ),
        half(
            right.surface,
            iced::border::Radius {
                top_left: 0.0,
                bottom_left: 0.0,
                top_right: r,
                bottom_right: r
            }
        ),
    ]
    .width(Length::Fill)
    .height(Length::Fixed(dim::scaled(PREVIEW_HEIGHT)))
    .into()
}

/// One scheme card: preview, name and (when selected) a check; a click selects.
fn scheme_card<'a>(
    group: u32,
    setting: SchemeSetting,
    label: String,
    selected: bool,
) -> Element<'a, Message> {
    let t = theme::tokens();
    let (first, second) = card_schemes(setting);
    let preview = match second {
        None => mock_terminal(preview_colors(first)),
        Some(second) => split_preview(preview_colors(first), preview_colors(second)),
    };
    let mut name = row![text(label)
        .size(dim::font_ui())
        .font(if selected {
            fonts::UI_MEDIUM
        } else {
            fonts::UI_FONT
        })
        .color(if selected { t.text } else { t.text_secondary })]
    .align_y(Alignment::Center);
    if selected {
        name = name.push(space::horizontal()).push(icons::icon(
            Glyph::Check,
            t.verdigris_text,
            dim::scaled(14.0),
        ));
    }
    let message = Message::Set(Change::Scheme(setting));
    let card = button(
        column![
            preview,
            container(name).padding([dim::space_m(), dim::space_xxs()])
        ]
        .spacing(0),
    )
    .width(Length::Fill)
    .padding(dim::scaled(10.0))
    .on_press(message.clone())
    .style(move |_, status| {
        let t = theme::tokens();
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: if selected {
                Some(Background::Color(t.verdigris_glow))
            } else {
                hovered.then_some(Background::Color(t.fill_subtle))
            },
            text_color: t.text,
            border: Border {
                color: if selected {
                    t.verdigris
                } else if hovered {
                    t.line_strong
                } else {
                    t.line
                },
                width: if selected {
                    dim::scaled_hairline(2.0)
                } else {
                    dim::border_width()
                },
                radius: dim::radius_card().into(),
            },
            ..button::Style::default()
        }
    });
    // The arrow keys move between the cards and choose; Tab stops at the chosen one.
    focus::control(
        card,
        Spec::radio(group, selected, message),
        dim::radius_card(),
    )
}

/// Cards per row of the scheme grid.
pub(crate) const SCHEME_COLUMNS: usize = 3;

/// The settings the cards stand for, in display order: Patina Dark, Patina Light, "follow the system",
/// the other built-in schemes, then the custom ones.
pub(crate) fn scheme_choices() -> Vec<(SchemeSetting, String)> {
    let mut choices = vec![
        (
            SchemeSetting::PatinaDark,
            Scheme::PatinaDark.name().to_owned(),
        ),
        (
            SchemeSetting::PatinaLight,
            Scheme::PatinaLight.name().to_owned(),
        ),
        (SchemeSetting::System, tr("Follow system").to_owned()),
    ];
    for scheme in crate::schemes::all().into_iter().skip(2) {
        choices.push((SchemeSetting::from_scheme(scheme), scheme.name().to_owned()));
    }
    choices
}

/// The choices of a profile's scheme: its own cards' schemes and "Global" (the window's scheme).
fn profile_scheme_choices() -> Vec<Choice<Option<SchemeSetting>>> {
    let mut choices = vec![Choice {
        value: None,
        label: tr("Global").to_owned(),
    }];
    choices.extend(scheme_choices().into_iter().map(|(setting, label)| Choice {
        value: Some(setting),
        label,
    }));
    choices
}

/// The pick list of a profile's colour scheme. The drop-down needs the mouse; with the keyboard
/// the Left/Right arrow keys step through the list (like the font list).
pub(crate) fn profile_scheme_pick<'a>(
    selected: Option<SchemeSetting>,
    change: impl Fn(Option<SchemeSetting>) -> Change + 'a + Clone,
) -> Element<'a, Message> {
    let choices = profile_scheme_choices();
    let position = choices
        .iter()
        .position(|choice| choice.value == selected)
        .unwrap_or(0);
    let pick = |index: usize| Message::Set(change(choices[index].value));
    let previous = position.checked_sub(1).map(pick);
    let next = (position + 1 < choices.len()).then(|| pick(position + 1));
    let current = choices.get(position).cloned();
    let on_change = change.clone();
    let list = pick_list(
        choices,
        current,
        move |choice: Choice<Option<SchemeSetting>>| Message::Set(on_change(choice.value)),
    )
    .width(Length::Fixed(dim::scaled(220.0)))
    .text_size(dim::font_ui())
    .padding([dim::scaled(8.0), dim::space_l()])
    .style(pick_style)
    .menu_style(pick_menu_style);
    focus::control(
        list,
        Spec::adjust(previous, next),
        dim::radius_button_large(),
    )
}

/// A pick list of `options` (value, text) for any page message; the arrow keys choose the
/// previous or next option like the stepper does.
pub(crate) fn choice_pick<'a, T: Copy + PartialEq + 'static>(
    options: Vec<(T, String)>,
    selected: T,
    on: impl Fn(T) -> Message + 'a,
    width: f32,
) -> Element<'a, Message> {
    let choices: Vec<Choice<T>> = options
        .into_iter()
        .map(|(value, label)| Choice { value, label })
        .collect();
    let position = choices
        .iter()
        .position(|choice| choice.value == selected)
        .unwrap_or(0);
    let previous = position
        .checked_sub(1)
        .and_then(|index| choices.get(index))
        .map(|choice| on(choice.value));
    let next = choices.get(position + 1).map(|choice| on(choice.value));
    let current = choices.get(position).cloned();
    let list = pick_list(choices, current, move |choice: Choice<T>| on(choice.value))
        .width(Length::Fixed(dim::scaled(width)))
        .text_size(dim::font_ui())
        .padding([dim::scaled(8.0), dim::space_l()])
        .style(pick_style)
        .menu_style(pick_menu_style);
    focus::control(
        list,
        Spec::adjust(previous, next),
        dim::radius_button_large(),
    )
}

/// The cards, three to a row; the arrow keys walk through them in reading order.
fn scheme_grid<'a>(group: u32, current: SchemeSetting) -> Element<'a, Message> {
    let choices = scheme_choices();
    let mut rows = column![].spacing(dim::space_l());
    for chunk in choices.chunks(SCHEME_COLUMNS) {
        let mut line = row![].spacing(dim::space_l());
        for (setting, label) in chunk {
            line = line.push(scheme_card(
                group,
                *setting,
                label.clone(),
                *setting == current,
            ));
        }
        // The last row keeps the width of a card, so the cards line up.
        for _ in chunk.len()..SCHEME_COLUMNS {
            line = line.push(space::horizontal().width(Length::Fill));
        }
        rows = rows.push(line);
    }
    rows.into()
}

pub fn appearance<'a>(
    settings: &'a Settings,
    edits: &'a Edits,
    fonts: &'a FontList,
    env: &Environment,
) -> Element<'a, Message> {
    let current = settings.appearance.scheme;
    let blur = env.blur_offered;
    let group = focus::new_group();
    let cards = scheme_grid(group, current);

    let choices = fonts.choices(settings.appearance.font_family.as_deref());
    let selected = selected_font(&choices, settings.appearance.font_family.as_deref());
    // The drop-down list needs the mouse; with the keyboard the arrow keys step through the fonts.
    let (previous, next) = font_neighbors(&choices, selected.as_ref());
    let font_list = pick_list(choices, selected, |choice: Choice<Option<String>>| {
        Message::Set(Change::FontFamily(choice.value))
    })
    .width(Length::Fill)
    .text_size(dim::font_ui())
    .font(crate::fonts::TERMINAL_FONT)
    .padding([dim::scaled(10.0), dim::space_l()])
    .style(pick_style)
    .menu_style(pick_menu_style);
    let font_list = focus::control(
        font_list,
        Spec::adjust(previous, next),
        dim::radius_button_large(),
    );

    let size = settings.appearance.font_size;
    let shown = font_size_text(edits.font_size.as_deref(), size);
    let invalid = parse_font_size(&shown).is_none();
    let (down, up) = step_targets(size, 1.0, MIN_FONT_SIZE, MAX_FONT_SIZE);
    let size_stepper = stepper(
        value_input(
            "font-size",
            &shown,
            Message::FontSizeInput,
            VALUE_WIDTH - 20.0,
        ),
        Some("pt"),
        down.map(|value| Message::Set(Change::FontSize(value))),
        up.map(|value| Message::Set(Change::FontSize(value))),
        invalid,
    );

    let mut font_rows: Vec<Element<'a, Message>> = vec![
        row![font_list, size_stepper]
            .spacing(dim::space_l())
            .align_y(Alignment::Center)
            .into(),
        overlay::hint(tr("The same value as zoom (Ctrl+Plus / Ctrl+Minus).")),
    ];
    if invalid {
        font_rows.push(error_hint(range_hint(
            MIN_FONT_SIZE as u32,
            MAX_FONT_SIZE as u32,
            false,
        )));
    }
    font_rows.push(setting(
        tr("Ligatures").to_owned(),
        Some(tr("Draws combinations such as => and == as one symbol when the font has them (JetBrains Mono does). The cursor and selections still work per character.").to_owned()),
        switch(settings.appearance.ligatures, Change::Ligatures),
    ));
    page(vec![
        column![heading(tr("Color scheme")), cards]
            .spacing(dim::space_m())
            .into(),
        column![
            heading(tr("Font")),
            column(font_rows).spacing(dim::space_s())
        ]
        .spacing(dim::space_m())
        .into(),
        column(scale_rows(
            settings.appearance.ui_scale,
            edits.ui_scale.as_deref(),
        ))
        .spacing(dim::space_s())
        .into(),
        column(transparency_rows(settings))
            .spacing(dim::space_s())
            .into(),
        advanced(Category::Appearance, appearance_changed(settings), || {
            vec![section(
                Some(tr("Transparency")),
                vec![blur_row(settings, blur)],
            )]
        }),
    ])
}

/// How many options of the Appearance page's "Advanced" block differ from the default.
pub(crate) fn appearance_changed(settings: &Settings) -> usize {
    usize::from(settings.appearance.blur)
}

/// Software rendering: the switch, what draws now, and a hint while a change waits for a
/// restart (see `render_mode`).
fn software_rendering_rows(settings: &Settings) -> Vec<Element<'_, Message>> {
    let on = settings.appearance.software_rendering;
    let mut rows = vec![setting(
        tr("Software rendering").to_owned(),
        Some(tr("Draws without the graphics card: slower, but works without a suitable graphics driver. Takes effect after a restart of Patina.").to_owned()),
        switch(on, Change::SoftwareRendering),
    )];
    let observed = crate::render_mode::observed();
    if let Some(backend) = observed {
        rows.push(overlay::hint(match backend {
            crate::render_mode::Backend::Gpu => tr("In use now: graphics card."),
            crate::render_mode::Backend::Software => tr("In use now: software."),
        }));
    }
    if software_needs_restart(on, observed) {
        rows.push(overlay::hint(tr(
            "Software rendering changes after a restart of Patina.",
        )));
    }
    rows
}

/// The setting asks for another renderer than the one that draws: on, but the graphics card
/// draws; or off, but software draws because the setting asked for it at the start.
fn software_needs_restart(on: bool, observed: Option<crate::render_mode::Backend>) -> bool {
    let forced_by_setting = crate::render_mode::choice()
        .is_some_and(|choice| choice.forced == Some(crate::render_mode::Reason::Setting));
    match observed {
        Some(crate::render_mode::Backend::Gpu) => on,
        Some(crate::render_mode::Backend::Software) => !on && forced_by_setting,
        None => false,
    }
}

/// Blur behind the terminal: only KDE Plasma on Wayland offers it.
fn blur_row(settings: &Settings, blur_offered: bool) -> Element<'_, Message> {
    setting(
        tr("Blur behind the terminal").to_owned(),
        Some(
            if blur_offered {
                tr("Available on this desktop.")
            } else {
                tr("Not offered by this desktop (for example GNOME or X11); only KDE Plasma on Wayland offers it.")
            }
            .to_owned(),
        ),
        switch(settings.appearance.blur, Change::Blur),
    )
}

/// Steps of the opacity stepper, in percent.
const OPACITY_STEP: u32 = 5;

/// The "Transparency" section: the opacity of the terminal area and a note while a change
/// waits for a restart (see `theme::surface`). Blur is in the page's "Advanced" block.
fn transparency_rows(settings: &Settings) -> Vec<Element<'_, Message>> {
    let percent = settings.appearance.background_opacity;
    let (down, up) = step_targets(
        percent as f32,
        OPACITY_STEP as f32,
        MIN_OPACITY as f32,
        MAX_OPACITY as f32,
    );
    let opacity = stepper(
        stepper_value(percent.to_string(), VALUE_WIDTH - 20.0),
        Some("%"),
        down.map(|value| Message::Set(Change::Opacity(value as u32))),
        up.map(|value| Message::Set(Change::Opacity(value as u32))),
        false,
    );
    let mut rows = vec![
        heading(tr("Transparency")),
        setting(
            tr("Background opacity").to_owned(),
            Some(tr("Below 100 % the desktop shows through the terminal area; tabs, bars and menus stay opaque. Light schemes stay more readable with a higher opacity.").to_owned()),
            opacity,
        ),
    ];
    if needs_restart(settings) {
        rows.push(overlay::hint(tr(
            "See-through windows and blur take effect after a restart of Patina.",
        )));
    }
    rows
}

/// The settings ask for see-through windows that were not created so: only a new start gives
/// the windows their alpha channel and blur. (Back to opaque shows at once.)
fn needs_restart(settings: &Settings) -> bool {
    let transparent = settings.appearance.background_opacity < MAX_OPACITY;
    transparent
        && (!theme::surface::window_transparent()
            || settings.appearance.blur != theme::surface::window_blur())
}

/// The desktop can blur behind windows: iced (winit) only asks KDE's KWin for it, on Wayland.
fn blur_offered() -> bool {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let kde = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktops| {
        desktops
            .split(':')
            .any(|name| name.eq_ignore_ascii_case("kde"))
    });
    wayland && kde
}

/// The "Interface size" section: the stepper with its typable value, the hint, and a
/// warning while the typed text is no valid size.
fn scale_rows<'a>(percent: u32, typed: Option<&str>) -> Vec<Element<'a, Message>> {
    let invalid = typed.is_some_and(|text| parse_ui_scale(text).is_none());
    let mut rows = vec![
        heading(tr("Interface size")),
        row![ui_scale_stepper(percent, typed, invalid)]
            .align_y(Alignment::Center)
            .into(),
        overlay::hint(tr(
            "Scales bars, buttons and dialogs. The terminal text keeps its own size.",
        )),
    ];
    if invalid {
        rows.push(error_hint(range_hint(
            dim::UI_SCALE_MIN,
            dim::UI_SCALE_MAX,
            true,
        )));
    }
    rows
}

/// The "−  100 %  +" control of the interface size (steps of `UI_SCALE_STEP`); the value can
/// also be typed (from `UI_SCALE_MIN` to `UI_SCALE_MAX`) and applies on Enter or when the field
/// is left.
fn ui_scale_stepper<'a>(percent: u32, typed: Option<&str>, invalid: bool) -> Element<'a, Message> {
    let (down, up) = step_targets(
        percent as f32,
        dim::UI_SCALE_STEP as f32,
        dim::UI_SCALE_MIN as f32,
        dim::UI_SCALE_MAX as f32,
    );
    let shown = typed.map_or_else(|| percent.to_string(), str::to_owned);
    stepper(
        value_input_with_submit(
            UI_SCALE_FIELD,
            &shown,
            Message::UiScaleInput,
            Message::UiScaleSubmit,
            VALUE_WIDTH - 20.0,
        ),
        Some("%"),
        down.map(|value| Message::Set(Change::UiScale(value as u32))),
        up.map(|value| Message::Set(Change::UiScale(value as u32))),
        invalid,
    )
}

pub(crate) fn pick_style(_: &iced::Theme, status: pick_list::Status) -> pick_list::Style {
    let t = theme::tokens();
    let (hovered, opened) = match status {
        pick_list::Status::Active => (false, false),
        pick_list::Status::Hovered => (true, false),
        pick_list::Status::Opened { .. } => (false, true),
    };
    pick_list::Style {
        text_color: t.text,
        placeholder_color: t.text_weak,
        handle_color: t.text_tertiary,
        background: Background::Color(t.fill_subtle),
        border: Border {
            color: if opened {
                t.verdigris_border_soft
            } else if hovered {
                t.line_strong
            } else {
                t.line
            },
            width: dim::border_width(),
            radius: dim::radius_button_large().into(),
        },
    }
}

pub(crate) fn pick_menu_style(_: &iced::Theme) -> iced::overlay::menu::Style {
    let t = theme::tokens();
    iced::overlay::menu::Style {
        background: Background::Color(t.card),
        border: Border {
            color: t.line,
            width: dim::border_width(),
            radius: dim::radius_button_large().into(),
        },
        text_color: t.text_secondary,
        selected_text_color: t.text,
        selected_background: Background::Color(t.verdigris_soft_strong),
        shadow: theme::shadow_menu(),
    }
}

pub(crate) fn range_hint(min: u32, max: u32, whole: bool) -> String {
    let template = if whole {
        tr("Enter a whole number from {min} to {max}.")
    } else {
        tr("Enter a number from {min} to {max}.")
    };
    fill(
        template,
        &[("min", &min.to_string()), ("max", &max.to_string())],
    )
}

// ---------------------------------------------------------------------------
// Terminal
// ---------------------------------------------------------------------------

/// Images in the terminal: on or off, and for ssh panes (only offered while images are on).
fn image_rows(settings: &Settings) -> Vec<Element<'_, Message>> {
    let mut rows = vec![setting(
        tr("Show images in the terminal (kitty graphics, Sixel)").to_owned(),
        Some(tr("Only direct transfer; files and shared memory are refused. Limits: 4096×4096-pixel images (16 MP), 128 MiB per pane.").to_owned()),
        switch(settings.terminal.images, Change::Images),
    )];
    if settings.terminal.images {
        rows.push(setting(
            tr("Also in ssh panes").to_owned(),
            Some(tr("Panes of a host and panes with ssh or tsh in the foreground. Output from other machines is trusted less, so this is off unless you turn it on.").to_owned()),
            switch(settings.terminal.images_ssh, Change::ImagesSsh),
        ));
    }
    rows
}

/// "Open links with": the keys held for a click on a link, or off.
fn link_modifier_row(settings: &Settings) -> Element<'_, Message> {
    use crate::config::LinkModifier;
    let options = vec![
        (LinkModifier::Ctrl, tr("Ctrl+click").to_owned()),
        (LinkModifier::CtrlShift, tr("Ctrl+Shift+click").to_owned()),
        (LinkModifier::Off, tr("Off").to_owned()),
    ];
    setting(
        tr("Open links with").to_owned(),
        Some(tr("Web, mail, file and program links in the terminal. Off: a click only selects; the context menu still offers \u{201c}Open link\u{201d}.").to_owned()),
        segmented(options, settings.terminal.link_modifier, Change::LinkModifier),
    )
}

pub fn terminal<'a>(
    settings: &'a Settings,
    edits: &'a Edits,
    hosts: &'a crate::settings_hosts::State,
    editor: &'a crate::settings_editor::State,
    keymap: &'a crate::keymap::Keymap,
) -> Element<'a, Message> {
    let shapes = vec![
        (CursorShapeSetting::Block, tr("Block").to_owned()),
        (CursorShapeSetting::Beam, tr("Beam").to_owned()),
        (CursorShapeSetting::Underline, tr("Underline").to_owned()),
    ];
    let lines = settings.terminal.scrollback_lines;
    let shown = scrollback_text(edits.scrollback.as_deref(), lines);
    let invalid = parse_scrollback(&shown).is_none();
    let (down, up) = step_targets(
        lines as f32,
        SCROLLBACK_STEP,
        0.0,
        MAX_SCROLLBACK_LINES as f32,
    );
    let to_message = |value: f32| Message::Set(Change::ScrollbackLines(value.round() as u32));
    let scrollback = stepper(
        value_input("scrollback", &shown, Message::ScrollbackInput, 72.0),
        None,
        down.map(to_message),
        up.map(to_message),
        invalid,
    );
    let mut history = vec![setting(tr("Scrollback lines").to_owned(), None, scrollback)];
    if invalid {
        history.push(error_hint(range_hint(0, MAX_SCROLLBACK_LINES, true)));
    }
    history.push(setting(
        tr("Copy on select").to_owned(),
        Some(tr("Also copy to the clipboard when text is selected (the primary selection is always set).").to_owned()),
        switch(settings.terminal.copy_on_select, Change::CopyOnSelect),
    ));
    history.push(link_modifier_row(settings));
    history.push(clipboard_history_row(settings));
    page(vec![
        section(
            Some(tr("Cursor")),
            vec![
                setting(
                    tr("Cursor shape").to_owned(),
                    None,
                    segmented(shapes, settings.terminal.cursor_shape, Change::CursorShape),
                ),
                setting(
                    tr("Cursor blink").to_owned(),
                    None,
                    switch(settings.terminal.cursor_blink, Change::CursorBlink),
                ),
            ],
        ),
        section(Some(tr("Scrollback and selection")), history),
        section(Some(tr("Images")), image_rows(settings)),
        section(
            Some(tr("Log highlighting")),
            vec![setting(
                tr("Highlight log output").to_owned(),
                Some(
                    tr("Colours IP addresses, hashes, URLs, timestamps and error words in the terminal, and entries of your IOC lists (terminal.ioc_files in config.toml) in a strong style. A click on a coloured text copies it. A profile can switch it on or off for its own panes (log_highlight).")
                        .to_owned(),
                ),
                switch(settings.terminal.log_highlight, Change::LogHighlight),
            ),
            setting(
                tr("Mark IOCs in the output").to_owned(),
                Some(
                    tr("A dotted line under the IP addresses, domains, URLs, e-mail addresses and hashes that \"Find IOCs\" takes, in the visible output of every pane. It never changes the colours of the text, so it goes together with log highlighting. A right click on a marked value copies it, also defanged.")
                        .to_owned(),
                ),
                switch(settings.terminal.mark_iocs, Change::MarkIocs),
            ),
            setting(
                tr("Timestamps in UTC and local time").to_owned(),
                Some(
                    tr("The pointer over a timestamp in the output (ISO 8601, syslog, web server logs, Unix time in seconds or milliseconds) shows it in UTC and in local time. A time without a zone is taken as local time and marked so.")
                        .to_owned(),
                ),
                switch(settings.terminal.time_hover, Change::TimeHover),
            )],
        ),
        section(Some(tr("Notifications")), notification_rows(settings)),
        crate::settings_editor::section(editor, settings, keymap),
        section(
            Some(tr("Evidence log")),
            crate::settings_hosts::recording_rows(hosts, settings),
        ),
        advanced(Category::Terminal, terminal_changed(settings), || {
            vec![
                section(
                    Some(tr("Shell")),
                    vec![
                        setting(
                            tr("Shell integration").to_owned(),
                            Some(
                                tr("Marks prompts and commands in new bash, zsh and fish panes (separators, red mark for failed commands, header with time, duration and exit code; jump with Ctrl+Shift+Up/Down, to failed commands with Shift+Alt+Up/Down). Only plain local shells are set up; applies to new panes.")
                                    .to_owned(),
                            ),
                            switch(settings.shell.integration, Change::ShellIntegration),
                        ),
                        setting(
                            tr("Highlight user@host in the prompt").to_owned(),
                            Some(
                                tr("Colours user@host in the prompt in bold (verdigris; copper for root, red on live hosts) and shows it in the pane's header row. A colour hint only: output can never trigger anything, and the confirmation before dangerous commands applies only to panes opened as live hosts. Without the shell integration (ssh, other shells) it also estimates where commands start and end; such blocks are marked as estimated.")
                                    .to_owned(),
                            ),
                            switch(
                                settings.terminal.highlight_user_host,
                                Change::HighlightUserHost,
                            ),
                        ),
                        setting(
                            tr("Git info in the pane header").to_owned(),
                            Some(
                                tr("Shows branch, changed files, ahead/behind and the last commit of the folder a local pane is in. Patina only runs read-only git commands on this computer (never fetch, pull or push) and never looks at panes of hosts.")
                                    .to_owned(),
                            ),
                            switch(settings.terminal.git_info, Change::GitInfo),
                        ),
                        setting(
                            tr("File browser follows the pane's folder").to_owned(),
                            Some(
                                tr("While the file browser is open, it shows the folder of the focused pane when that changes: the folder its shell reports (OSC 7) or, for a local shell, the one the system knows. A host's folder is only shown while the file browser is connected to that pane's host; it never connects by itself.")
                                    .to_owned(),
                            ),
                            switch(settings.terminal.files_follow, Change::FilesFollow),
                        ),
                        setting(
                            tr("Guard CSV copies against formulas").to_owned(),
                            Some(
                                tr("The table view's Copy as CSV puts a ' before cells that start with =, +, -, @, a tab or a carriage return, so a spreadsheet shows them as text instead of running them as formulas. Plain numbers stay as they are.")
                                    .to_owned(),
                            ),
                            switch(settings.terminal.csv_formula_guard, Change::CsvFormulaGuard),
                        ),
                    ],
                ),
                section(Some(tr("Notifications")), vec![notify_delay_row(settings)]),
                section(
                    Some(tr("Evidence log")),
                    crate::settings_hosts::recording_advanced_rows(hosts, settings),
                ),
                section(
                    Some(tr("Keyboard")),
                    vec![setting(
                        tr("Kitty keyboard protocol").to_owned(),
                        Some(tr("Programs that ask for it (such as Neovim, Helix or fish 4) get every key with its modifiers unambiguously. Off: all programs get the classic xterm keys. Patina's shortcuts are not affected.").to_owned()),
                        switch(settings.terminal.kitty_keyboard, Change::KittyKeyboard),
                    )],
                ),
            ]
        }),
    ])
}

/// How many options of the Terminal page's "Advanced" block differ from the default.
pub(crate) fn terminal_changed(settings: &Settings) -> usize {
    usize::from(!settings.shell.integration)
        + usize::from(!settings.terminal.highlight_user_host)
        + usize::from(!settings.terminal.git_info)
        + usize::from(!settings.terminal.files_follow)
        + usize::from(!settings.terminal.csv_formula_guard)
        + usize::from(
            settings.notifications.finished_after_secs
                != crate::config::DEFAULT_FINISHED_AFTER_SECS,
        )
        + crate::settings_hosts::recording_changed(settings)
        + usize::from(!settings.terminal.kitty_keyboard)
}

/// The seconds a command may run before it notifies: a ladder of round values.
const NOTIFY_STEPS: [u32; 18] = [
    1, 2, 3, 5, 10, 15, 20, 30, 45, 60, 90, 120, 180, 300, 600, 900, 1800, 3600,
];

/// The values the "−" and "+" buttons of the notification delay lead to: the next
/// lower and higher rung of the ladder (`None` at the ends).
pub(crate) fn notify_steps(secs: u32) -> (Option<u32>, Option<u32>) {
    let down = NOTIFY_STEPS
        .iter()
        .rev()
        .find(|step| **step < secs)
        .copied();
    let up = NOTIFY_STEPS.iter().find(|step| **step > secs).copied();
    (down, up)
}

/// How long a command must run before it notifies (in the Terminal page's "Advanced" block).
fn notify_delay_row<'a>(settings: &Settings) -> Element<'a, Message> {
    let secs = settings.notifications.finished_after_secs;
    let (down, up) = notify_steps(secs);
    let delay = stepper(
        stepper_value(secs.to_string(), VALUE_WIDTH - 20.0),
        Some("s"),
        down.map(|value| Message::Set(Change::NotifyAfterSecs(value))),
        up.map(|value| Message::Set(Change::NotifyAfterSecs(value))),
        false,
    );
    setting(
        tr("Only for commands that ran at least").to_owned(),
        None,
        delay,
    )
}

/// The seconds of silence after which a coding agent counts as waiting: 0 (never) and round
/// values within the limits.
const AGENT_QUIET_STEPS: [u32; 15] = [
    0, 10, 15, 20, 30, 45, 60, 90, 120, 180, 300, 600, 900, 1800, 3600,
];

/// The values the "−" and "+" buttons of the coding agents' silence delay lead to.
pub(crate) fn agent_quiet_steps(secs: u32) -> (Option<u32>, Option<u32>) {
    let down = AGENT_QUIET_STEPS
        .iter()
        .rev()
        .find(|step| **step < secs)
        .copied();
    let up = AGENT_QUIET_STEPS.iter().find(|step| **step > secs).copied();
    (down, up)
}

/// After how long silence alone makes a coding agent count as waiting (0: "Off").
fn agent_quiet_row<'a>(settings: &Settings) -> Element<'a, Message> {
    let secs = settings.notifications.agent_quiet_secs;
    let (down, up) = agent_quiet_steps(secs);
    let shown = if secs == 0 {
        tr("Off").to_owned()
    } else {
        secs.to_string()
    };
    let delay = stepper(
        stepper_value(shown, VALUE_WIDTH - 20.0),
        (secs > 0).then_some("s"),
        down.map(|value| Message::Set(Change::NotifyAgentQuietSecs(value))),
        up.map(|value| Message::Set(Change::NotifyAgentQuietSecs(value))),
        false,
    );
    setting(
        tr("Also count silence as waiting after").to_owned(),
        Some(
            tr("A question or approval prompt at the bottom of the agent's screen is the main sign that it waits. Silence alone counts only after this time; Off: never.")
                .to_owned(),
        ),
        delay,
    )
}

fn notification_rows<'a>(settings: &'a Settings) -> Vec<Element<'a, Message>> {
    let mut rows = vec![setting(
        tr("Notify when long commands finish").to_owned(),
        Some(
            tr("Shows a short notice with the exit code and marks the tab when a command ends where you cannot see it (another tab or window, a maximised pane, the hidden dropdown); a click on the notice shows the pane. Commands are recognised by the shell integration, or by a prompt with user@host coming back.")
                .to_owned(),
        ),
        switch(settings.notifications.enabled, Change::NotifyEnabled),
    )];
    // The desktop part only acts while the notices are on.
    if settings.notifications.enabled {
        rows.push(setting(
            tr("Also as a desktop notification").to_owned(),
            Some(
                tr("Off by default. Sent with notify-send, also while the window is in the background: program name, exit code and duration, nothing else. Only for local panes with the shell integration.")
                    .to_owned(),
            ),
            switch(settings.notifications.desktop, Change::NotifyDesktop),
        ));
    }
    rows.push(setting(
        tr("Watch coding agents").to_owned(),
        Some(
            tr("Marks the tab and shows a notice when a coding agent (claude, codex, aider, …) in a pane waits for your input, and after a restart offers to resume it. Your desktop notifications setting applies.")
                .to_owned(),
        ),
        switch(settings.notifications.agents, Change::NotifyAgents),
    ));
    // Always shown, so the settings search can lead to it.
    rows.push(agent_quiet_row(settings));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::GroupLayout;

    #[test]
    fn a_pick_list_shows_its_entries_masked_in_presentation_mode() {
        let masker = crate::present::Masker::new(
            &crate::evidence::redact::Category::ALL,
            &[],
            Vec::new(),
            Vec::new(),
        );
        crate::present_view::set(Some(std::rc::Rc::new(masker)));
        let choice = Choice {
            value: 0,
            label: "Snippet · ssh admin@10.1.2.3".to_owned(),
        };
        let shown = choice.to_string();
        crate::present_view::set(None);
        assert!(!shown.contains("10.1.2.3"), "{shown}");
        assert_eq!(choice.to_string(), choice.label);
    }

    #[test]
    fn the_path_field_is_as_high_as_the_button_next_to_it() {
        let field = dim::font_ui() * INPUT_LINE_HEIGHT + 2.0 * path_field_padding_y();
        assert!((field - dim::control_height()).abs() < 0.01, "{field}");
    }

    #[test]
    fn the_save_timer_is_due_after_the_pause_and_only_while_an_edit_waits() {
        let mut timer = SaveTimer::default();
        assert!(!timer.pending());
        assert!(!timer.due(Instant::now() + SAVE_DELAY * 2), "idle");
        assert_eq!(timer.subscription::<()>(|_| ()).units(), 0);
        timer.touch();
        let since = timer.since().expect("waiting");
        assert!(timer.pending());
        assert!(!timer.due(since + SAVE_DELAY / 2), "too early");
        assert!(timer.due(since + SAVE_DELAY));
        assert_eq!(timer.subscription::<()>(|_| ()).units(), 1);
        assert!(timer.take());
        assert!(!timer.take(), "taken once");
        assert!(!timer.due(since + SAVE_DELAY));
        timer.touch();
        timer.clear();
        assert!(!timer.pending());
    }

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
        let fonts = [
            "DejaVu Sans Mono".to_owned(),
            "Hack".to_owned(),
            "JetBrains Mono".to_owned(),
        ];
        let labels = |choices: Vec<Choice<Option<String>>>| {
            choices.into_iter().map(|c| c.label).collect::<Vec<_>>()
        };
        assert_eq!(
            labels(font_choices(&fonts, None)),
            ["Default (JetBrains Mono)", "DejaVu Sans Mono", "Hack"]
        );
        assert_eq!(
            labels(font_choices(&fonts, Some("Gone Mono"))),
            [
                "Default (JetBrains Mono)",
                "DejaVu Sans Mono",
                "Hack",
                "Gone Mono"
            ]
        );
        assert_eq!(font_choices(&fonts, None)[0].value, None);
        assert_eq!(
            font_choices(&fonts, None)[1].value.as_deref(),
            Some("DejaVu Sans Mono")
        );
        assert_eq!(font_choices(&fonts, None)[2].value.as_deref(), Some("Hack"));
    }

    #[test]
    fn bundled_family_by_name_selects_the_default_entry() {
        let fonts = [
            "DejaVu Sans Mono".to_owned(),
            "Hack".to_owned(),
            "JetBrains Mono".to_owned(),
        ];
        let selected = |configured: Option<&str>| {
            selected_font(&font_choices(&fonts, configured), configured).map(|choice| choice.value)
        };
        assert_eq!(selected(Some("JetBrains Mono")), Some(None));
        assert_eq!(selected(None), Some(None));
        // DejaVu Sans Mono is a regular choice now, not the default.
        assert_eq!(
            selected(Some("DejaVu Sans Mono")),
            Some(Some("DejaVu Sans Mono".to_owned()))
        );
        assert_eq!(selected(Some("Hack")), Some(Some("Hack".to_owned())));
        assert_eq!(
            selected(Some("Gone Mono")),
            Some(Some("Gone Mono".to_owned()))
        );
        // Also when the bundled family is not among the installed fonts.
        assert_eq!(
            selected_font(
                &font_choices(&[], Some(BUNDLED_FAMILY)),
                Some(BUNDLED_FAMILY)
            )
            .map(|c| c.value),
            Some(None)
        );
    }

    #[test]
    fn the_desktop_switch_is_shown_only_while_notices_are_on() {
        let mut settings = Settings::default();
        // The delay is in the page's "Advanced" block; the coding agents' switch and their
        // silence delay are always there.
        assert_eq!(notification_rows(&settings).len(), 4);
        settings.notifications.enabled = false;
        assert_eq!(notification_rows(&settings).len(), 3);
        settings.notifications.agents = false;
        assert_eq!(notification_rows(&settings).len(), 3);
        let applied = Change::NotifyDesktop(true).applied_to(&Settings::default());
        assert!(applied.notifications.desktop);
        assert!(!Settings::default().notifications.desktop);
    }

    #[test]
    fn notification_delay_steps_through_round_values() {
        assert_eq!(notify_steps(10), (Some(5), Some(15)));
        assert_eq!(notify_steps(1), (None, Some(2)));
        assert_eq!(notify_steps(3600), (Some(1800), None));
        // Values from the config file that are no rung: the neighbours.
        assert_eq!(notify_steps(7), (Some(5), Some(10)));
        assert_eq!(notify_steps(4000), (Some(3600), None));
        assert_eq!(notify_steps(0), (None, Some(1)));
        // Every rung is inside the allowed range.
        assert!(NOTIFY_STEPS.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(NOTIFY_STEPS[0], crate::config::MIN_FINISHED_AFTER_SECS);
        assert_eq!(
            NOTIFY_STEPS[NOTIFY_STEPS.len() - 1],
            crate::config::MAX_FINISHED_AFTER_SECS
        );
    }

    #[test]
    fn agent_silence_steps_through_off_and_round_values() {
        use crate::config::{DEFAULT_AGENT_QUIET_SECS, MAX_AGENT_QUIET_SECS, MIN_AGENT_QUIET_SECS};
        assert_eq!(agent_quiet_steps(0), (None, Some(MIN_AGENT_QUIET_SECS)));
        assert_eq!(agent_quiet_steps(MIN_AGENT_QUIET_SECS), (Some(0), Some(15)));
        assert_eq!(
            agent_quiet_steps(DEFAULT_AGENT_QUIET_SECS),
            (Some(45), Some(90))
        );
        assert_eq!(agent_quiet_steps(MAX_AGENT_QUIET_SECS), (Some(1800), None));
        assert_eq!(agent_quiet_steps(70), (Some(60), Some(90)));
        assert!(AGENT_QUIET_STEPS.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(AGENT_QUIET_STEPS.contains(&DEFAULT_AGENT_QUIET_SECS));
        assert!(AGENT_QUIET_STEPS
            .iter()
            .all(|step| crate::config::clamp_agent_quiet_secs(*step) == *step));
    }

    #[test]
    fn stepper_targets_stay_within_the_limits() {
        // In the middle both directions are open.
        assert_eq!(
            step_targets(13.0, 1.0, MIN_FONT_SIZE, MAX_FONT_SIZE),
            (Some(12.0), Some(14.0))
        );
        // At a limit the button is disabled.
        assert_eq!(
            step_targets(MIN_FONT_SIZE, 1.0, MIN_FONT_SIZE, MAX_FONT_SIZE),
            (None, Some(MIN_FONT_SIZE + 1.0))
        );
        assert_eq!(
            step_targets(MAX_FONT_SIZE, 1.0, MIN_FONT_SIZE, MAX_FONT_SIZE),
            (Some(MAX_FONT_SIZE - 1.0), None)
        );
        // A big step is cut at the limit instead of leaving the range.
        assert_eq!(
            step_targets(250.0, 1000.0, 0.0, 100_000.0),
            (Some(0.0), Some(1250.0))
        );
        assert_eq!(
            step_targets(99_500.0, 1000.0, 0.0, 100_000.0),
            (Some(98_500.0), Some(100_000.0))
        );
        // A fractional size (set by zoom) steps to the next value in range.
        assert_eq!(
            step_targets(8.5, 1.0, MIN_FONT_SIZE, MAX_FONT_SIZE),
            (Some(MIN_FONT_SIZE), Some(9.5))
        );
        // A value outside the range (cannot happen after clamping) still never leads outside.
        assert_eq!(
            step_targets(40.0, 1.0, MIN_FONT_SIZE, MAX_FONT_SIZE),
            (Some(32.0), None)
        );
    }

    #[test]
    fn segmented_control_marks_exactly_the_selected_option() {
        let options = vec![
            (CursorShapeSetting::Block, "Block".to_owned()),
            (CursorShapeSetting::Beam, "Beam".to_owned()),
            (CursorShapeSetting::Underline, "Underline".to_owned()),
        ];
        assert_eq!(
            segment_states(&options, &CursorShapeSetting::Block),
            [true, false, false]
        );
        assert_eq!(
            segment_states(&options, &CursorShapeSetting::Underline),
            [false, false, true]
        );
        let two = vec![
            (GroupLayout::Distributed, String::new()),
            (GroupLayout::SingleTab, String::new()),
        ];
        assert_eq!(segment_states(&two, &GroupLayout::SingleTab), [false, true]);
        // A value that is not among the options marks nothing.
        assert_eq!(segment_states(&two[..1], &GroupLayout::SingleTab), [false]);
    }

    #[test]
    fn every_scheme_has_a_card_in_display_order() {
        let choices = scheme_choices();
        let ids: Vec<&str> = choices.iter().map(|(setting, _)| setting.id()).collect();
        assert_eq!(
            ids,
            [
                "patina-dark",
                "patina-light",
                "system",
                "blue-white",
                "deep-blue",
                "graphite",
                "paper",
                "high-contrast"
            ],
            "Patina Dark, Patina Light, system, then the new schemes"
        );
        assert_eq!(choices[0].1, "Patina Dark");
        assert_eq!(choices[3].1, "Blue White");
        // Every card has a preview of its own colours; "system" splits dark and light.
        for (setting, _) in &choices {
            let (first, second) = card_schemes(*setting);
            assert_eq!(second.is_some(), *setting == SchemeSetting::System);
            let colors = preview_colors(first);
            assert_eq!(colors.text, first.tokens().text);
            assert_eq!(
                colors.surface,
                if first.light() {
                    first.tokens().pane
                } else {
                    first.tokens().window
                }
            );
        }
        // Three to a row.
        assert_eq!(SCHEME_COLUMNS, 3);
        assert_eq!(
            choices
                .chunks(SCHEME_COLUMNS)
                .map(<[_]>::len)
                .collect::<Vec<_>>(),
            [3, 3, 2]
        );
    }

    #[test]
    fn the_profile_scheme_list_starts_with_global_and_reaches_every_scheme() {
        let choices = profile_scheme_choices();
        assert_eq!(choices[0].value, None);
        assert_eq!(choices.len(), scheme_choices().len() + 1);
        let values: Vec<_> = choices.iter().filter_map(|choice| choice.value).collect();
        assert_eq!(
            values,
            scheme_choices()
                .into_iter()
                .map(|(setting, _)| setting)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn scheme_cards_use_the_tokens_of_their_scheme() {
        let dark = preview_colors(Scheme::PatinaDark);
        let light = preview_colors(Scheme::PatinaLight);
        assert_eq!(dark.surface, theme::DARK.window);
        assert_eq!(dark.text, theme::DARK.text);
        assert_eq!(dark.prompt, theme::DARK.verdigris_text);
        assert_eq!(light.surface, theme::LIGHT.pane);
        assert_eq!(light.text, theme::LIGHT.text);
        assert_eq!(light.dollar, theme::LIGHT.copper_text);
        // The preview does not depend on the active scheme, and stays readable.
        assert_ne!(dark.surface, light.surface);
        for colors in [dark, light] {
            assert!(contrast(colors.text, colors.surface) >= 4.5);
            assert!(contrast(colors.prompt, colors.surface) >= 4.5);
            assert!(contrast(colors.dollar, colors.surface) >= 4.5);
            assert!(contrast(colors.directory, colors.surface) >= 4.5);
        }
        assert_eq!(
            card_schemes(SchemeSetting::PatinaDark),
            (Scheme::PatinaDark, None)
        );
        assert_eq!(
            card_schemes(SchemeSetting::PatinaLight),
            (Scheme::PatinaLight, None)
        );
        // "Follow system" shows both halves.
        assert_eq!(
            card_schemes(SchemeSetting::System),
            (Scheme::PatinaDark, Some(Scheme::PatinaLight))
        );
    }

    fn contrast(a: Color, b: Color) -> f32 {
        let lin = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        let lum = |c: Color| 0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b);
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn transparency_changes_between_opaque_and_see_through_wait_for_a_restart() {
        let mut settings = Settings::default();
        // Opaque window, opaque setting; blur alone changes nothing without transparency.
        theme::surface::start(100, false);
        assert!(!needs_restart(&settings));
        settings.appearance.blur = true;
        assert!(!needs_restart(&settings));
        // See-through asked for in an opaque window: only a restart can do it.
        settings.appearance.background_opacity = 80;
        assert!(needs_restart(&settings));
        // A see-through window takes other values at once, blur only after a restart.
        theme::surface::start(90, true);
        assert!(!needs_restart(&settings));
        settings.appearance.blur = false;
        assert!(needs_restart(&settings));
        // Back to opaque shows at once.
        settings.appearance.background_opacity = 100;
        assert!(!needs_restart(&settings));
        theme::surface::start(100, false);
    }

    #[test]
    fn range_hints_name_the_limits() {
        assert_eq!(range_hint(8, 32, false), "Enter a number from 8 to 32.");
        assert_eq!(
            range_hint(0, 100_000, true),
            "Enter a whole number from 0 to 100000."
        );
    }
}
