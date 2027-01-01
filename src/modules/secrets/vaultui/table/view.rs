// SPDX-License-Identifier: GPL-3.0-or-later
//! The entries table as drawn: source chips (a filter each, a gear for the source's settings),
//! the forms to unlock or add a source, the search with the column menu and "New entry", the
//! table with its sortable heads and the detail area of the chosen row.
//!
//! Every text goes through the label (`present_view::text`), so presentation mode masks names,
//! users and places; a value is never revealed then, and dots stand for it.

use std::time::Instant;

use iced::widget::{column, container, mouse_area, row, space};
use iced::{Alignment, Element, Length};

use super::{
    short_place, Chip, Column, Filter, Key, Msg, Origin, TableRow, MAX_DRAWN, MIN_PLACE_CELLS,
    SEARCH_FIELD,
};
use crate::focus::{self, Spec};
use crate::i18n::{count_text, fill, tr};
use crate::modules::secrets::settings::{approval_label, Msg as PageMsg, State};
use crate::modules::secrets::sources::page::{self as src, Status, Want};
use crate::modules::secrets::sources::SourceKind;
use crate::modules::secrets::vaultui::page::{
    access_of, add_form, divider, input, menu_line, muted, notice, press, press_icon, result_line,
    secret_extras, send, tool, unlock_form,
};
use crate::settings_pages as pages;
use crate::settings_ui::Message;
use crate::ui::{self, Hue, Kind, Name, Severity};

/// What stands for a hidden value.
const DOTS: &str = "••••••••••••";
const CODE_DOTS: &str = "••• •••";

fn table(msg: Msg) -> PageMsg {
    PageMsg::Table(msg)
}

fn sources(msg: src::Msg) -> PageMsg {
    PageMsg::Sources(msg)
}

/// The hue of a source's badge: the vault blue, the others by their place in the list.
fn source_hue(state: &State, id: Option<&str>) -> Hue {
    const HUES: [Hue; 4] = [Hue::Success, Hue::Purple, Hue::Warning, Hue::Accent];
    match id {
        None => Hue::Info,
        Some(id) => {
            let at = state
                .table
                .chips
                .iter()
                .position(|chip| chip.id == id)
                .unwrap_or(0);
            HUES[at % HUES.len()]
        }
    }
}

/// The dot of a chip: green open, yellow locked, red failed or missing, grey while looking.
fn chip_hue(chip: &Chip) -> Hue {
    match (&chip.status, chip.error) {
        (_, true) | (Status::Missing, _) => Hue::Danger,
        (Status::Unlocked, _) => Hue::Success,
        (Status::Locked | Status::LoggedOut, _) => Hue::Warning,
        (Status::Looking, _) => Hue::Neutral,
    }
}

/// A chip: a pill with a dot, a name and a count (or the state), pressed to filter; `gear`
/// adds the settings button.
fn chip<'a>(
    hue: Hue,
    title: String,
    tail: String,
    active: bool,
    on_press: PageMsg,
    gear: Option<PageMsg>,
) -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let pressed = send(on_press);
    let body = mouse_area(
        row![
            ui::dot(hue),
            ui::label(title, look.font.body, c.text).wrapping(iced::widget::text::Wrapping::None),
            ui::label(tail, look.font.body, c.muted).wrapping(iced::widget::text::Wrapping::None),
        ]
        .spacing(look.space.s)
        .align_y(Alignment::Center),
    )
    .on_press(pressed.clone())
    .interaction(iced::mouse::Interaction::Pointer);
    let mut line = row![body].spacing(look.space.xs).align_y(Alignment::Center);
    if let Some(gear) = gear {
        let gear = send(gear);
        // A small button, so the chip keeps the height of the others.
        line = line.push(focus::control(
            crate::tip::tip(
                iced::widget::button(ui::icon(Name::Gear, look.font.body, c.muted))
                    .padding(look.space.xxs)
                    .style(ui::button::style(Kind::Ghost))
                    .on_press(gear.clone()),
                tr("Settings of this source"),
                crate::tip::Position::Bottom,
            ),
            Spec::press(Some(gear)),
            look.radius.pill,
        ));
    }
    let (fill_color, border) = if active {
        (c.accent.soft, c.accent.base)
    } else {
        (c.card, c.border)
    };
    focus::control(
        container(line)
            .padding([look.space.xs, look.space.l])
            .style(ui::boxed(fill_color, border, 1.0, look.radius.pill)),
        Spec::press(Some(pressed)),
        look.radius.pill,
    )
}

fn chips_line<'a>(state: &'a State, removing: &[String]) -> Element<'a, Message> {
    let t = &state.table;
    let total = t.rows.len();
    let mut chips: Vec<Element<'a, Message>> = vec![
        chip(
            Hue::Success,
            tr("All").to_owned(),
            total.to_string(),
            t.filter == Filter::All,
            table(Msg::Filter(Filter::All)),
            None,
        ),
        chip(
            Hue::Info,
            tr("Vault").to_owned(),
            t.vault_count.to_string(),
            t.filter == Filter::Vault,
            table(Msg::Filter(Filter::Vault)),
            None,
        ),
    ];
    for item in &t.chips {
        let tail = if removing.contains(&item.id) {
            tr("removed when applied").to_owned()
        } else if item.busy {
            tr("working …").to_owned()
        } else {
            match item.status {
                Status::Unlocked => item.count.to_string(),
                Status::Locked => tr("locked").to_owned(),
                Status::LoggedOut => tr("not logged in").to_owned(),
                Status::Missing => tr("not available").to_owned(),
                Status::Looking => "…".to_owned(),
            }
        };
        chips.push(chip(
            chip_hue(item),
            item.title.clone(),
            tail,
            t.filter == Filter::Source(item.id.clone()),
            table(Msg::Filter(Filter::Source(item.id.clone()))),
            Some(table(Msg::Gear(Some(item.id.clone())))),
        ));
    }
    let look = ui::tokens();
    let add = send(sources(src::Msg::OpenAdd));
    chips.push(focus::control(
        ui::button_icon(Name::Plus, tr("New source").to_owned(), Kind::Ghost).on_press(add.clone()),
        Spec::press(Some(add)),
        look.radius.pill,
    ));
    row(chips)
        .spacing(look.space.s)
        .align_y(Alignment::Center)
        .wrap()
        .into()
}

/// The settings of a source (its gear): state, "Unlock with the vault", lock or unlock, read
/// only, refresh, remove.
fn gear_panel<'a>(state: &'a State, id: &str, removing: &[String]) -> Option<Element<'a, Message>> {
    let look = ui::tokens();
    let c = &look.c;
    let source = state.sources.shown.sources.iter().find(|s| s.id == id)?;
    let idle = !source.busy;
    let staged = removing.contains(&source.id);
    let mut head = row![ui::label(source.title.clone(), look.font.body, c.text)
        .font(crate::fonts::UI_MEDIUM)
        .width(Length::Fill)]
    .spacing(look.space.m)
    .align_y(Alignment::Center);
    if let Some(detail) = &source.detail {
        head = head.push(
            ui::label(detail.clone(), look.font.small, c.muted).font(crate::fonts::TERMINAL_FONT),
        );
    }
    head = head.push(tool(Name::Close, tr("Close"), Some(table(Msg::Gear(None)))));
    let mut body = column![head, muted(src::status_text(source))].spacing(look.space.m);
    if source.status == Status::LoggedOut {
        body = body.push(muted(tr(
            "Log in once with “bw login” in a terminal; then Patina can unlock it.",
        )));
    }
    if let Some(error) = &source.error {
        body = body.push(notice(Severity::Error, error.clone()));
    }
    if source.kind == SourceKind::Kdbx {
        let unlocked = source.status == Status::Unlocked;
        let linked = source.linked;
        let switch: Element<'a, Message> = if (unlocked || linked) && idle && !staged {
            let id = source.id.clone();
            let flip = send(sources(src::Msg::Link(id.clone(), !linked)));
            focus::control(
                ui::toggle_labeled(tr("Unlock with the vault"), linked, false, move |on| {
                    send(sources(src::Msg::Link(id.clone(), on)))
                }),
                Spec::press(Some(flip)),
                look.radius.pill,
            )
        } else {
            row![
                ui::toggle_locked::<Message>(linked),
                ui::label(tr("Unlock with the vault"), look.font.body, c.muted),
            ]
            .spacing(look.space.m)
            .align_y(Alignment::Center)
            .into()
        };
        body = body.push(switch).push(muted(if linked || unlocked {
            tr("The file's key (never its password) is kept encrypted in the vault. While the vault is unlocked, the file is open; when the vault locks, it closes and its key is wiped from memory.")
        } else {
            tr("Unlock the file once; then its key can be kept in the vault, and the file opens and closes with the vault.")
        }));
    }
    let mut buttons: Vec<Element<'a, Message>> = Vec::new();
    if staged {
        buttons.push(ui::badge(tr("Removed when applied"), Hue::Danger));
    } else {
        match (source.kind, &source.status) {
            (SourceKind::Kdbx | SourceKind::Bitwarden, Status::Locked) => buttons.push(press_icon(
                Name::Unlock,
                tr("Unlock"),
                Kind::Primary,
                idle.then(|| sources(src::Msg::OpenUnlock(source.id.clone()))),
            )),
            (SourceKind::Kdbx | SourceKind::Bitwarden, Status::Unlocked) => {
                buttons.push(press_icon(
                    Name::Lock,
                    tr("Lock"),
                    Kind::Secondary,
                    idle.then(|| sources(src::Msg::Lock(source.id.clone()))),
                ))
            }
            _ => {}
        }
        buttons.push(press_icon(
            Name::Refresh,
            tr("Refresh"),
            Kind::Secondary,
            Some(sources(src::Msg::Refresh)),
        ));
        if source.kind == SourceKind::Kdbx {
            buttons.push(ui::badge(tr("Read only"), Hue::Neutral));
        }
    }
    let mut line = row(buttons)
        .spacing(look.space.m)
        .align_y(Alignment::Center);
    if source.kind == SourceKind::Kdbx && !staged {
        line = line.push(space::horizontal()).push(press_icon(
            Name::Trash,
            tr("Remove"),
            Kind::Danger,
            Some(sources(src::Msg::Remove(
                source.id.clone(),
                source.title.clone(),
            ))),
        ));
    }
    body = body.push(line);
    for (reference, label) in &source.locked {
        body = body.push(
            row![
                column![
                    ui::label(label.clone(), look.font.body, c.text),
                    ui::label(tr("Locked"), look.font.small, c.muted),
                ]
                .spacing(look.space.xxs)
                .width(Length::Fill),
                press(
                    tr("Unlock"),
                    Kind::Secondary,
                    idle.then(|| sources(src::Msg::UnlockPart(
                        source.id.clone(),
                        reference.clone()
                    ))),
                ),
            ]
            .align_y(Alignment::Center),
        );
    }
    if source.kind == SourceKind::Kdbx {
        body = body.push(muted(tr(
            "Patina reads KeePass files, it never writes them.",
        )));
    }
    Some(
        container(body)
            .padding(look.space.l)
            .width(Length::Fill)
            .style(ui::boxed(c.raised, c.border, 1.0, look.radius.l))
            .into(),
    )
}

fn toolbar<'a>(state: &'a State) -> Element<'a, Message> {
    let look = ui::tokens();
    let t = &state.table;
    let columns = send(table(Msg::Columns(!t.columns_open)));
    row![
        input(
            SEARCH_FIELD,
            tr("Name, user, URL, group …"),
            &t.search,
            false,
            |text| table(Msg::Search(text)),
            None,
        ),
        focus::control(
            ui::button_icon(
                if t.columns_open {
                    Name::ChevronUp
                } else {
                    Name::ChevronDown
                },
                tr("Columns").to_owned(),
                Kind::Secondary
            )
            .on_press(columns.clone()),
            Spec::press(Some(columns)),
            look.radius.l,
        ),
        press_icon(
            Name::Plus,
            tr("New entry"),
            Kind::Primary,
            Some(PageMsg::New)
        ),
    ]
    .spacing(look.space.m)
    .align_y(Alignment::Center)
    .into()
}

fn columns_menu<'a>(state: &'a State) -> Element<'a, Message> {
    let look = ui::tokens();
    let mut line = row![muted(tr("Columns shown:"))]
        .spacing(look.space.l)
        .align_y(Alignment::Center);
    for column in Column::ALL.into_iter().filter(|c| *c != Column::Name) {
        let flip = send(table(Msg::ToggleColumn(column)));
        line = line.push(focus::control(
            ui::toggle_labeled(
                column.label(),
                state.table.shows(column),
                false,
                move |_| send(table(Msg::ToggleColumn(column))),
            ),
            Spec::press(Some(flip)),
            look.radius.pill,
        ));
    }
    line.wrap().into()
}

// ----- the table ---------------------------------------------------------------------------------

fn width_of(column: Column) -> Length {
    let body = ui::tokens().font.body;
    match column {
        Column::Name => Length::FillPortion(3),
        Column::User => Length::FillPortion(2),
        Column::Place => Length::FillPortion(3),
        Column::Source => Length::Fixed(body * 8.0),
        Column::Changed => Length::Fixed(body * 6.5),
        Column::Level => Length::Fixed(body * 7.0),
    }
}

/// Room for the three buttons of a chosen row (user, password, one-time code).
fn tools_width() -> f32 {
    ui::tokens().font.body * 9.0
}

fn head<'a>(state: &'a State) -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let (sorted, ascending) = state.table.sort;
    let mut line = row![].spacing(look.space.m).align_y(Alignment::Center);
    for column in Column::ALL
        .into_iter()
        .filter(|column| state.table.shows(*column))
    {
        let mut cell = row![ui::label(column.label(), look.font.small, c.muted)]
            .spacing(look.space.xs)
            .align_y(Alignment::Center);
        if column == sorted {
            cell = cell.push(ui::icon(
                if ascending {
                    Name::ChevronUp
                } else {
                    Name::ChevronDown
                },
                look.font.small,
                c.muted,
            ));
        }
        let message = send(table(Msg::Sort(column)));
        line = line.push(
            container(focus::control(
                mouse_area(cell)
                    .on_press(message.clone())
                    .interaction(iced::mouse::Interaction::Pointer),
                Spec::press(Some(message)),
                look.radius.s,
            ))
            .width(width_of(column)),
        );
    }
    line.push(space::horizontal().width(tools_width()))
        .padding([0.0, look.space.m])
        .into()
}

/// The square with the first letter of a name.
fn avatar<'a>(name: &str, big: bool) -> Element<'a, Message> {
    const HUES: [Hue; 6] = [
        Hue::Info,
        Hue::Success,
        Hue::Warning,
        Hue::Purple,
        Hue::Danger,
        Hue::Accent,
    ];
    let look = ui::tokens();
    let letter: String = name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "·".to_owned());
    let sum = name
        .bytes()
        .fold(0usize, |sum, b| sum.wrapping_add(b as usize));
    let tone = HUES[sum % HUES.len()].tone(&look);
    let side = if big {
        look.font.body * 2.6
    } else {
        look.font.body * 1.9
    };
    container(ui::label(letter, look.font.body, tone.text).font(crate::fonts::UI_MEDIUM))
        .width(side)
        .height(side)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(ui::boxed(tone.soft, tone.soft, 0.0, look.radius.m))
        .into()
}

/// "today", "3 d ago" and so on.
pub fn changed_text(at: Option<i64>, now: i64) -> String {
    let Some(at) = at else {
        return "—".to_owned();
    };
    let days = (now - at).max(0) / 86_400;
    let n = |count: i64| count.to_string();
    match days {
        0 => tr("today").to_owned(),
        1 => tr("yesterday").to_owned(),
        2..=13 => fill(tr("{n} d ago"), &[("n", &n(days))]),
        14..=59 => fill(tr("{n} w ago"), &[("n", &n(days / 7))]),
        60..=729 => fill(tr("{n} mo ago"), &[("n", &n(days / 30))]),
        _ => fill(tr("{n} y ago"), &[("n", &n(days / 365))]),
    }
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

fn cut(text: &str) -> String {
    crate::cleantext::one_line_max(text, 80)
}

/// How many columns of text the URL / used-by cell holds: the width of the settings panel less
/// the navigation, the paddings, the list's share of a wide page, the other columns and the tools,
/// then the share of this column (Name, User and URL share what is left, 3 : 2 : 3). An estimate
/// (a letter of the UI font is about 0.56 of its size wide); the cell clips what it got wrong.
fn place_cells(state: &State) -> usize {
    let look = ui::tokens();
    let body = look.font.body;
    let known = pages::panel_width();
    let panel = if known > 0.0 {
        known
    } else {
        crate::theme::dim::settings_width()
    };
    let page = panel
        - crate::theme::dim::settings_sidebar_width()
        - 2.0 * look.space.xxl
        - 2.0 * look.space.l;
    let list = if pages::two_columns() {
        (page - look.space.l) * 0.7
    } else {
        page
    };
    let shows = |column| state.table.shows(column);
    let mut fixed = tools_width() + 2.0 * look.space.m;
    let mut gaps = 1.0;
    let mut portions = 6.0;
    for column in Column::ALL.into_iter().filter(|column| shows(*column)) {
        gaps += 1.0;
        match width_of(column) {
            Length::Fixed(width) => fixed += width,
            _ if column == Column::User => portions += 2.0,
            _ => {}
        }
    }
    let width = (list - fixed - gaps * look.space.m) * 3.0 / portions;
    ((width / (body * 0.56)) as usize).clamp(MIN_PLACE_CELLS, 120)
}

/// The URL / used-by cell: shortened to `cells` columns after the masking (so a part of
/// a masked name cannot be left over), with the whole text as the tooltip when it was shortened.
fn place_cell<'a>(place: &str, cells: usize) -> Element<'a, Message> {
    let look = ui::tokens();
    if place.is_empty() {
        return ui::label("—".to_owned(), look.font.body, look.c.muted)
            .wrapping(iced::widget::text::Wrapping::None)
            .into();
    }
    let masked = crate::present_view::shown(place);
    let full = crate::cleantext::one_line(&masked);
    let short = short_place(&full, cells);
    let cell = ui::label(short.clone(), look.font.body, look.c.muted)
        .wrapping(iced::widget::text::Wrapping::None);
    if short == full {
        return cell.into();
    }
    // The whole address, but never a `user:password@` in it (the cell hides it too).
    let help = crate::cleantext::ellipsize_after(&short_place(&full, 1000), 1000);
    crate::tip::tip(cell, help, crate::tip::Position::Bottom)
}

#[cfg(test)]
pub(super) fn place_cell_for_test<'a>(place: &str, cells: usize) -> Element<'a, Message> {
    place_cell(place, cells)
}

fn table_row<'a>(state: &'a State, item: &'a TableRow, now: i64) -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let selected = state.table.selected.as_ref() == Some(&item.key);
    let t = &state.table;
    let mut line = row![].spacing(look.space.m).align_y(Alignment::Center);
    for column in Column::ALL.into_iter().filter(|column| t.shows(*column)) {
        let cell: Element<'a, Message> = match column {
            Column::Name => row![
                avatar(&item.name, false),
                ui::label(cut(&item.name), look.font.body, c.text)
                    .font(crate::fonts::UI_MEDIUM)
                    .wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(look.space.m)
            .align_y(Alignment::Center)
            .into(),
            Column::User => ui::label(
                if item.user.is_empty() {
                    "—".to_owned()
                } else {
                    cut(&item.user)
                },
                look.font.body,
                c.text,
            )
            .wrapping(iced::widget::text::Wrapping::None)
            .into(),
            Column::Place => place_cell(&item.place, place_cells(state)),
            // The vault's name in the language shown now (the row was made earlier).
            Column::Source => ui::badge(
                match item.origin {
                    Origin::Vault => tr("Vault").to_owned(),
                    Origin::Source(_) => cut(&item.source),
                },
                source_hue(state, item.source_id()),
            ),
            Column::Changed => ui::label(changed_text(item.changed, now), look.font.body, c.muted)
                .wrapping(iced::widget::text::Wrapping::None)
                .into(),
            Column::Level => ui::access_chip(access_of(item.level)),
        };
        line = line.push(container(cell).width(width_of(column)).clip(true));
    }
    let tools: Element<'a, Message> = if selected {
        row_tools(item)
    } else {
        space::horizontal().into()
    };
    line = line.push(
        container(tools)
            .width(tools_width())
            .align_x(Alignment::End),
    );
    let select = send(table(Msg::Select(item.key.clone())));
    let (fill_color, border) = if selected {
        (c.accent.soft, c.accent.base)
    } else {
        (c.card, c.card)
    };
    focus::control(
        mouse_area(
            container(line)
                .padding([look.space.s, look.space.m])
                .width(Length::Fill)
                .style(ui::boxed(fill_color, border, 1.0, look.radius.m)),
        )
        .on_press(select.clone())
        .interaction(iced::mouse::Interaction::Pointer),
        Spec::press(Some(select)),
        look.radius.m,
    )
}

/// The copy buttons of the chosen row: user, password, one-time code.
fn row_tools<'a>(item: &TableRow) -> Element<'a, Message> {
    let look = ui::tokens();
    let key = &item.key;
    let mut tools = row![
        tool(
            Name::Copy,
            tr("Copy the user"),
            (!item.user.is_empty()).then(|| table(Msg::CopyUser(key.clone()))),
        ),
        tool(
            Name::Key,
            tr("Copy the password"),
            Some(table(Msg::CopyPassword(key.clone()))),
        ),
    ]
    .spacing(look.space.xxs)
    .align_y(Alignment::Center);
    if item.has_otp {
        tools = tools.push(tool(
            Name::Clock,
            tr("Copy the one-time code"),
            Some(table(Msg::CopyOtp(key.clone()))),
        ));
    }
    tools.into()
}

fn table_body<'a>(state: &'a State) -> Element<'a, Message> {
    let look = ui::tokens();
    let t = &state.table;
    let now = now_unix();
    let mut body = column![head(state), divider()].spacing(look.space.xxs);
    if t.rows.is_empty() {
        body = body.push(muted(tr(
            "No entries yet. “New entry” adds a secret to the vault; “New source” adds a KeePass file.",
        )));
    } else if t.visible.is_empty() {
        body = body.push(muted(tr("No entry matches.")));
    }
    for item in t.drawn() {
        body = body.push(table_row(state, item, now));
    }
    if t.visible.len() > MAX_DRAWN {
        body = body.push(muted(fill(
            tr("{count} more: narrow the search."),
            &[("count", &(t.visible.len() - MAX_DRAWN).to_string())],
        )));
    }
    body.width(Length::Fill).into()
}

fn footer<'a>(state: &'a State) -> Element<'a, Message> {
    let t = &state.table;
    let mut parts = vec![count_text(t.visible.len(), "1 entry", "{count} entries")];
    let locked: Vec<&str> = t
        .chips
        .iter()
        .filter(|chip| matches!(chip.status, Status::Locked | Status::LoggedOut))
        .map(|chip| chip.title.as_str())
        .collect();
    if !locked.is_empty() {
        parts.push(fill(
            tr("{names} locked (not in the list)"),
            &[("names", &locked.join(", "))],
        ));
    }
    parts.push(match state.shown.clip_secs {
        Some(secs) => fill(
            tr("Copied values leave the clipboard after {seconds} s"),
            &[("seconds", &secs.to_string())],
        ),
        None => tr("Copied values stay on the clipboard (no time set)").to_owned(),
    });
    muted(parts.join(" · "))
}

// ----- the detail area ---------------------------------------------------------------------------

/// One field of the detail: its name above, the text in a box with its buttons.
fn detail_field<'a>(
    name: &str,
    text: String,
    mono: bool,
    buttons: Vec<Element<'a, Message>>,
    below: Option<String>,
) -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let mut label = ui::label(text, look.font.body, c.text);
    if mono {
        label = label.font(crate::fonts::TERMINAL_FONT);
    }
    let mut line = row![container(label).width(Length::Fill).clip(true)]
        .spacing(look.space.s)
        .align_y(Alignment::Center);
    for button in buttons {
        line = line.push(button);
    }
    let mut col = column![
        ui::label(name.to_owned(), look.font.small, c.muted),
        container(line)
            .padding([look.space.s, look.space.m])
            .width(Length::Fill)
            .style(ui::boxed(c.inset, c.border, 1.0, look.radius.l)),
    ]
    .spacing(look.space.xs);
    if let Some(below) = below {
        col = col.push(ui::label(below, look.font.small, c.muted));
    }
    col.into()
}

fn copy_button<'a>(msg: Option<PageMsg>) -> Element<'a, Message> {
    press(tr("Copy"), Kind::Secondary, msg)
}

fn eye<'a>(shown: bool, msg: Option<PageMsg>) -> Element<'a, Message> {
    tool(
        if shown { Name::EyeOff } else { Name::Eye },
        if shown {
            tr("Hide the value")
        } else {
            tr("Show the value")
        },
        msg,
    )
}

fn detail<'a>(state: &'a State) -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let t = &state.table;
    let presenting = crate::present_view::active();
    let Some(item) = t.selected_row() else {
        return container(muted(tr("Choose an entry to see its details.")))
            .padding(look.space.l)
            .width(Length::Fill)
            .into();
    };
    let now = Instant::now();
    let key = &item.key;
    let vault_row = match key {
        Key::Vault(name) => state.shown.rows.iter().find(|row| row.name == *name),
        Key::Entry(..) => None,
    };
    let place = match item.origin {
        Origin::Vault => tr("Vault").to_owned(),
        Origin::Source(_) if item.group.is_empty() => item.source.clone(),
        Origin::Source(_) => format!("{} › {}", item.source, item.group),
    };
    let mut names = column![
        ui::label(item.name.clone(), look.font.heading, c.text).font(crate::fonts::UI_MEDIUM),
        ui::label(place, look.font.small, c.muted),
    ]
    .spacing(look.space.xxs)
    .width(Length::Fill);
    if let Some(days) = vault_row.and_then(|row| row.overdue_days) {
        names = names.push(ui::badge(
            fill(tr("Rotate: {days} d over"), &[("days", &days.to_string())]),
            Hue::Warning,
        ));
    }
    let mut head = row![avatar(&item.name, true), names]
        .spacing(look.space.m)
        .align_y(Alignment::Center);
    if let Key::Vault(name) = key {
        head = head.push(tool(
            Name::More,
            tr("More"),
            Some(PageMsg::Menu(name.clone())),
        ));
    }
    let mut body = column![head].spacing(look.space.l);
    if let Some(row) = vault_row {
        body = body.push(secret_extras(state, row));
        if state.menu.as_deref() == Some(row.name.as_str()) {
            body = body.push(menu_line(row));
        }
    }
    // User.
    body = body.push(detail_field(
        tr("User"),
        if item.user.is_empty() {
            "—".to_owned()
        } else {
            item.user.clone()
        },
        true,
        vec![copy_button(
            (!item.user.is_empty()).then(|| table(Msg::CopyUser(key.clone()))),
        )],
        None,
    ));
    // Password.
    let (shown, left) = match key {
        Key::Vault(name) => match state.revealed.as_ref().filter(|r| r.name == *name) {
            Some(revealed) => (
                Some(revealed.value.as_str()),
                state.reveal_left(now).unwrap_or(0),
            ),
            None => (None, 0),
        },
        Key::Entry(..) => match t.shown_value(key, Want::Password, now) {
            Some((value, left)) => (Some(value), left),
            None => (None, 0),
        },
    };
    let shown = shown.filter(|_| !presenting);
    body = body.push(detail_field(
        tr("Password"),
        shown.map_or_else(|| DOTS.to_owned(), str::to_owned),
        true,
        vec![
            eye(
                shown.is_some(),
                (!presenting).then(|| table(Msg::Reveal(key.clone(), Want::Password))),
            ),
            copy_button(Some(table(Msg::CopyPassword(key.clone())))),
        ],
        shown.map(|_| {
            fill(
                tr("hides in {seconds} s"),
                &[("seconds", &left.to_string())],
            )
        }),
    ));
    // One-time code.
    if item.has_otp {
        let code = t.shown_value(key, Want::Otp, now).filter(|_| !presenting);
        let text = code.map_or_else(
            || CODE_DOTS.to_owned(),
            |(code, _)| {
                if code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()) {
                    format!("{} {}", &code[..3], &code[3..])
                } else {
                    code.to_owned()
                }
            },
        );
        body = body.push(detail_field(
            tr("One-time code (OTP)"),
            text,
            true,
            vec![
                eye(
                    code.is_some(),
                    (!presenting).then(|| table(Msg::Reveal(key.clone(), Want::Otp))),
                ),
                copy_button(Some(table(Msg::CopyOtp(key.clone())))),
            ],
            code.map(|(_, left)| {
                fill(
                    tr("The code runs out in {seconds} s"),
                    &[("seconds", &left.to_string())],
                )
            }),
        ));
    }
    // URL or where it is used.
    body = body.push(detail_field(
        match item.origin {
            Origin::Vault => tr("Used by"),
            Origin::Source(_) => tr("URL"),
        },
        if item.place.is_empty() {
            "—".to_owned()
        } else {
            item.place.clone()
        },
        true,
        vec![copy_button(
            (!item.place.is_empty()).then(|| table(Msg::CopyPlace(key.clone()))),
        )],
        None,
    ));
    let mut facts = vec![fill(
        tr("Level: {level} · changed {when}"),
        &[
            ("level", approval_label(item.level)),
            ("when", &changed_text(item.changed, now_unix())),
        ],
    )];
    match &item.script {
        Some(script) => facts.push(fill(tr("Scripts: {name}"), &[("name", script)])),
        None => facts.push(tr("No unique name for scripts").to_owned()),
    }
    if matches!(item.origin, Origin::Source(SourceKind::Kdbx)) {
        facts.push(tr("Read only: Patina never changes the file.").to_owned());
    }
    let mut foot = column![].spacing(look.space.xxs);
    for fact in facts {
        foot = foot.push(muted(fact));
    }
    body = body.push(foot);
    container(body)
        .padding(look.space.l)
        .width(Length::Fill)
        .into()
}

/// "Entries & sources": the whole block.
pub fn view<'a>(state: &'a State, removing: &[String]) -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let t = &state.table;
    let mut top = column![chips_line(state, removing)].spacing(look.space.m);
    if let Some(panel) = t
        .gear
        .as_deref()
        .and_then(|id| gear_panel(state, id, removing))
    {
        top = top.push(panel);
    }
    if let Some(line) = result_line(&state.sources.result) {
        top = top.push(line);
    }
    if let Some(source) = state
        .sources
        .unlocking
        .as_deref()
        .and_then(|id| state.sources.shown.sources.iter().find(|s| s.id == id))
    {
        top = top.push(unlock_form(state, source));
    }
    if state.sources.adding {
        top = top.push(
            container(add_form(state))
                .padding(look.space.l)
                .width(Length::Fill)
                .style(ui::boxed(c.raised, c.border, 1.0, look.radius.l)),
        );
    }
    top = top.push(toolbar(state));
    if t.columns_open {
        top = top.push(columns_menu(state));
    }
    let list = table_body(state);
    let side = container(detail(state))
        .width(Length::Fill)
        .style(ui::boxed(c.card, c.border, 1.0, look.radius.l));
    if pages::two_columns() {
        top = top.push(
            row![
                container(list).width(Length::FillPortion(7)),
                container(side).width(Length::FillPortion(3)),
            ]
            .spacing(look.space.l)
            .align_y(Alignment::Start),
        );
    } else {
        top = top.push(side).push(list);
    }
    top = top.push(footer(state));
    if crate::present_view::active() {
        top = top.push(muted(tr("Presentation mode is on: values stay hidden.")));
    }
    ui::Card::new(top)
        .title(tr("Entries & sources"))
        .subtitle(tr(
            "Every password of the vault and of the connected password managers in one list.",
        ))
        .into()
}
