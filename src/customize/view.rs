// SPDX-License-Identifier: GPL-3.0-or-later
//! The picture of customise mode (mockup 3): the list of available items on the left, the four
//! bars as drop targets in the middle, the Modules page on the right. Colours, spacing and radii
//! are tokens (`patina-tokens`); every text goes through `present_view::text`.

use std::rc::Rc;

use iced::widget::{column, container, mouse_area, row, scrollable, Space};
use iced::{border, Alignment, Background, Border, Element, Length, Padding};
use patina_docks::{Bar, ItemRef};
use patina_tokens::Tokens;

use super::drop_bar::drop_bar;
use super::{available, payload_of, Entry, Msg, Sel, State};
use crate::bars_store::Side;
use crate::fonts::{UI_FONT, UI_MEDIUM, UI_SEMIBOLD};
use crate::i18n::{fill, tr};
use crate::present_view::text;
use crate::shell::drag::drag_source;
use crate::shell::style::{color, outline_button};

/// What the picture shows.
pub struct Data<'a> {
    pub state: &'a State,
    /// The tokens to draw with.
    pub t: &'a Tokens,
}

/// The name of a bar in the shown language.
pub fn bar_name(bar: Bar) -> &'static str {
    match bar {
        Bar::TopBar => tr("Head bar"),
        Bar::PaneHeader => tr("Pane header"),
        Bar::PaneFooter => tr("Pane footer"),
        Bar::StatusBar => tr("Status bar"),
    }
}

/// A text in the muted colour that wraps (the shell's `muted` does not).
fn label<'a>(t: &Tokens, s: impl text::IntoFragment<'a>) -> Element<'a, Msg> {
    text(s)
        .size(t.font.small)
        .font(UI_FONT)
        .color(color(t.color.text_muted))
        .into()
}

/// Three rows of two dots: the handle of an item.
fn grip<'a>(t: &Tokens) -> Element<'a, Msg> {
    let c = color(t.color.text_muted);
    let dot = move || {
        container(Space::new())
            .width(2.0)
            .height(2.0)
            .style(move |_| container::Style {
                background: Some(Background::Color(c)),
                border: border::rounded(1.0),
                ..container::Style::default()
            })
    };
    let pair = move || row![dot(), dot()].spacing(2.0);
    column![pair(), pair(), pair()].spacing(2.0).into()
}

fn box_style(
    t: &Tokens,
    fill: patina_tokens::Rgba,
    line: patina_tokens::Rgba,
    radius: f32,
) -> container::Style {
    container::Style {
        background: Some(Background::Color(color(fill))),
        border: Border {
            color: color(line),
            width: 1.0,
            radius: radius.into(),
        },
        text_color: Some(color(t.color.text)),
        ..container::Style::default()
    }
}

/// A chip in a bar: handle, title; picked or not.
fn chip<'a>(t: &Tokens, r: &ItemRef, title: String, picked: bool) -> Element<'a, Msg> {
    let c = t.color;
    let (fill_c, line) = if picked {
        (c.accent_bg, c.accent)
    } else {
        (c.surface_raised, c.border_strong)
    };
    let tt = *t;
    let body = container(
        row![
            grip(t),
            text(title)
                .size(t.font.ui_size)
                .font(UI_FONT)
                .wrapping(text::Wrapping::None)
        ]
        .spacing(t.space.s)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([t.space.s, t.space.m]))
    .style(move |_| box_style(&tt, fill_c, line, tt.radius.m));
    let sink: Rc<dyn Fn(_) -> Msg> = Rc::new(Msg::Shell);
    let pick = Msg::Select(Sel::Placed(r.clone()));
    drag_source(mouse_area(body).on_release(pick), payload_of(r), sink).into()
}

/// A chip that stays (the tabs, the pane's name): no handle, nothing to drag.
fn fixed_chip<'a>(t: &Tokens, title: &'a str) -> Element<'a, Msg> {
    let c = t.color;
    let tt = *t;
    container(
        text(title)
            .size(t.font.ui_size)
            .font(UI_MEDIUM)
            .wrapping(text::Wrapping::None),
    )
    .padding(Padding::from([t.space.s, t.space.m]))
    .style(move |_| box_style(&tt, c.selected, c.selected, tt.radius.m))
    .into()
}

/// Where the dragged item would land.
fn marker<'a>(t: &Tokens) -> Element<'a, Msg> {
    let c = t.color;
    let tt = *t;
    container(
        text(tr("drop here"))
            .size(t.font.ui_size)
            .font(UI_FONT)
            .color(color(c.accent_text))
            .wrapping(text::Wrapping::None),
    )
    .padding(Padding::from([t.space.s, t.space.m]))
    .style(move |_| box_style(&tt, c.accent_bg, c.accent, tt.radius.m))
    .into()
}

/// One bar as a drop target, with its fixed chip in front (the tabs).
fn bar_box<'a>(d: &Data<'a>, bar: Bar, fixed: Option<&'a str>) -> Element<'a, Msg> {
    let t = d.t;
    let c = t.color;
    let tt = *t;
    let mut chips: Vec<Element<'a, Msg>> = Vec::new();
    let list = d.state.layout.bar(bar);
    let marker_at = d.state.hover.filter(|(b, _)| *b == bar).map(|(_, at)| at);
    for (i, r) in list.iter().enumerate() {
        if Some(i) == marker_at {
            chips.push(marker(t));
        }
        let title = d
            .state
            .entries
            .iter()
            .find(|e| &e.r == r)
            .map_or_else(|| r.item.clone(), |e| e.title.clone());
        let picked = d.state.sel == Some(Sel::Placed(r.clone()));
        chips.push(chip(t, r, title, picked));
    }
    if marker_at.is_some_and(|at| at >= list.len()) {
        chips.push(marker(t));
    }
    let marker_index = marker_at.map(|at| at.min(list.len()));
    // The filler takes the free room; it says so when the bar is empty.
    let filler: Element<'a, Msg> = container(label(t, tr("Nothing here: drag an item in")))
        .width(Length::Fill)
        .align_y(Alignment::Center)
        .into();
    // A last child that takes no room ends the row; with items it is a hair of space so that
    // the chips wrap onto lines, with none the hint fills it.
    chips.push(if list.is_empty() && marker_at.is_none() {
        filler
    } else {
        Space::new().width(1.0).into()
    });
    let hover = Rc::new(Msg::Hover);
    let inner = drop_bar(
        row(chips)
            .spacing(t.space.s)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .wrap()
            .vertical_spacing(t.space.s),
        bar,
        d.state.drag.is_some(),
        marker_index,
        hover,
    );
    let mut line = row![].spacing(t.space.s).align_y(Alignment::Center);
    if let Some(fixed) = fixed {
        line = line.push(fixed_chip(t, fixed));
    }
    line = line.push(inner);
    let on = d.state.hover.is_some_and(|(b, _)| b == bar);
    let edge = if on { c.accent } else { c.border_strong };
    container(line)
        .padding(Padding::from([t.space.m, t.space.m]))
        .width(Length::Fill)
        .style(move |_| box_style(&tt, c.surface, edge, tt.radius.l))
        .into()
}

/// A row of the list: handle, title, the bar it belongs to.
fn list_row<'a>(d: &Data<'a>, e: &'a Entry) -> Element<'a, Msg> {
    let t = d.t;
    let c = t.color;
    let tt = *t;
    let picked = d.state.sel == Some(Sel::Listed(e.r.clone()));
    let (fill_c, line) = if picked {
        (c.accent_bg, c.accent)
    } else {
        (c.surface_raised, c.border)
    };
    let tag = container(
        text(bar_name(e.bar))
            .size(t.font.small)
            .font(UI_FONT)
            .color(color(c.text_muted))
            .wrapping(text::Wrapping::None),
    )
    .padding(Padding::from([1.0, t.space.s]))
    .style(move |_| box_style(&tt, c.selected, c.selected, tt.radius.s));
    let body = container(
        row![
            grip(t),
            text(e.title.as_str())
                .size(t.font.ui_size)
                .font(UI_FONT)
                .wrapping(text::Wrapping::None)
                .width(Length::Fill),
            tag
        ]
        .spacing(t.space.s)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([t.space.s + 2.0, t.space.m]))
    .width(Length::Fill)
    .style(move |_| box_style(&tt, fill_c, line, tt.radius.m));
    let sink: Rc<dyn Fn(_) -> Msg> = Rc::new(Msg::Shell);
    drag_source(
        mouse_area(body).on_release(Msg::Select(Sel::Listed(e.r.clone()))),
        payload_of(&e.r),
        sink,
    )
    .into()
}

fn panel<'a>(t: &Tokens, content: impl Into<Element<'a, Msg>>, width: Length) -> Element<'a, Msg> {
    let c = t.color;
    let tt = *t;
    container(content)
        .padding(t.space.l)
        .width(width)
        .height(Length::Fill)
        .style(move |_| box_style(&tt, c.bg, c.border, tt.radius.xl))
        .into()
}

fn heading<'a>(t: &Tokens, s: impl text::IntoFragment<'a>) -> Element<'a, Msg> {
    text(s).size(t.font.ui_size + 4.0).font(UI_SEMIBOLD).into()
}

fn left<'a>(d: &Data<'a>) -> Element<'a, Msg> {
    let t = d.t;
    let search = crate::present_view::text_input(tr("Search …"), &d.state.search)
        .on_input(Msg::Search)
        .size(t.font.ui_size)
        .padding(Padding::from([t.space.s + 1.0, t.space.m]))
        .style(crate::overlay::input_style(t.radius.m));
    let mut list = column![].spacing(t.space.s);
    let mut group: Option<&str> = None;
    let shown = available(&d.state.entries, &d.state.layout, &d.state.search);
    for e in &shown {
        if group != Some(e.group.as_str()) {
            group = Some(e.group.as_str());
            list = list.push(
                container(label(t, e.group.to_uppercase())).padding(Padding {
                    top: t.space.m,
                    ..Padding::ZERO
                }),
            );
        }
        list = list.push(list_row(d, e));
    }
    if shown.is_empty() {
        list = list.push(label(t, tr("No item left to add.")));
    }
    panel(
        t,
        column![
            heading(t, tr("Available items")),
            search,
            scrollable(list).height(Length::Fill)
        ]
        .spacing(t.space.m),
        Length::Fixed(300.0),
    )
}

/// The buttons that do what Enter, the arrows and Delete do.
fn picker<'a>(d: &Data<'a>) -> Element<'a, Msg> {
    let t = d.t;
    let mut line = row![].spacing(t.space.s).align_y(Alignment::Center);
    let title_of = |r: &ItemRef| {
        d.state
            .entries
            .iter()
            .find(|e| &e.r == r)
            .map_or_else(|| r.item.clone(), |e| e.title.clone())
    };
    match &d.state.sel {
        Some(Sel::Listed(r)) => {
            let bar = d.state.entries.iter().find(|e| &e.r == r).map(|e| e.bar);
            line = line.push(label(t, title_of(r)));
            if let Some(bar) = bar {
                line = line.push(outline_button(
                    t,
                    fill(tr("Add to {bar}"), &[("bar", bar_name(bar))]),
                    Msg::Add,
                ));
            }
        }
        Some(Sel::Placed(r)) => {
            line = line
                .push(label(t, title_of(r)))
                .push(outline_button(t, tr("Move left"), Msg::Move(-1)))
                .push(outline_button(t, tr("Move right"), Msg::Move(1)))
                .push(outline_button(t, tr("Take out"), Msg::Remove));
        }
        None => {
            line = line.push(label(
                t,
                tr("Pick an item (click or Tab and the arrow keys), then Enter puts it in, Left and Right move it, Delete takes it out."),
            ));
        }
    }
    if let Some(note) = &d.state.note {
        line = line.push(
            text(note.as_str())
                .size(t.font.small)
                .color(color(t.color.red_text)),
        );
    }
    line.into()
}

fn sidebars<'a>(d: &Data<'a>) -> Option<Element<'a, Msg>> {
    if d.state.docks.is_empty() {
        return None;
    }
    let t = d.t;
    let mut col = column![label(t, tr("Sidebars: which edge of the window"))].spacing(t.space.s);
    for r in &d.state.docks {
        let pick = |side: Side, name: &'static str| {
            let on = r.side == side;
            let msg = Msg::Side(r.view.clone(), side);
            let c = t.color;
            let tt = *t;
            let b = iced::widget::button(
                text(name)
                    .size(t.font.small)
                    .font(UI_MEDIUM)
                    .wrapping(text::Wrapping::None),
            )
            .padding(Padding::from([4.0, t.space.m]))
            .on_press(msg)
            .style(move |_, _| iced::widget::button::Style {
                background: Some(Background::Color(color(if on {
                    c.accent_bg
                } else {
                    c.bg
                }))),
                text_color: color(if on { c.accent_text } else { c.text }),
                border: Border {
                    color: color(if on { c.accent } else { c.border_strong }),
                    width: 1.0,
                    radius: tt.radius.m.into(),
                },
                ..iced::widget::button::Style::default()
            });
            Element::from(b)
        };
        col = col.push(
            row![
                text(r.title.as_str())
                    .size(t.font.ui_size)
                    .width(Length::Fill)
                    .wrapping(text::Wrapping::None),
                pick(Side::Left, tr("Left")),
                pick(Side::Right, tr("Right")),
            ]
            .spacing(t.space.s)
            .align_y(Alignment::Center),
        );
    }
    Some(col.into())
}

fn middle<'a>(d: &Data<'a>) -> Element<'a, Msg> {
    let t = d.t;
    let c = t.color;
    let tt = *t;
    let pane = container(label(t, tr("Terminal")))
        .padding(t.space.m)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| box_style(&tt, c.pane, c.pane, 0.0));
    let frame = container(
        column![
            label(t, bar_name(Bar::PaneHeader)),
            bar_box(d, Bar::PaneHeader, Some(tr("Name"))),
            pane,
            label(t, bar_name(Bar::PaneFooter)),
            bar_box(d, Bar::PaneFooter, None),
        ]
        .spacing(t.space.s),
    )
    .padding(t.space.m)
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| box_style(&tt, c.bg, c.border, tt.radius.xl));
    let mut col = column![
        picker(d),
        label(t, bar_name(Bar::TopBar)),
        bar_box(d, Bar::TopBar, Some(tr("Tabs"))),
        frame,
        label(t, bar_name(Bar::StatusBar)),
        bar_box(d, Bar::StatusBar, None),
    ]
    .spacing(t.space.s)
    .width(Length::Fill)
    .height(Length::Fill);
    if let Some(s) = sidebars(d) {
        col = col.push(s);
    }
    col.into()
}

fn right<'a>(d: &Data<'a>) -> Element<'a, Msg> {
    let t = d.t;
    let page = d.state.modules.view().map(|m| match m {
        crate::settings_ui::Message::Modules(m) => Msg::Modules(m),
        _ => Msg::Hover(None),
    });
    panel(
        t,
        column![
            heading(t, tr("Modules")),
            scrollable(container(page).padding(Padding {
                right: t.space.l,
                ..Padding::ZERO
            }))
            .height(Length::Fill)
        ]
        .spacing(t.space.m),
        Length::Fixed(420.0),
    )
}

fn header<'a>(d: &Data<'a>) -> Element<'a, Msg> {
    let t = d.t;
    let c = t.color;
    let tt = *t;
    let done = iced::widget::button(
        text(tr("Done"))
            .size(t.font.small)
            .font(UI_MEDIUM)
            .wrapping(text::Wrapping::None),
    )
    .padding(Padding::from([4.5, t.space.l]))
    .on_press(Msg::Done)
    .style(move |_, _| iced::widget::button::Style {
        background: Some(Background::Color(color(c.accent))),
        text_color: color(c.on_accent),
        border: border::rounded(tt.radius.m),
        ..iced::widget::button::Style::default()
    });
    let bar = container(
        row![
            text(tr("Customise"))
                .size(t.font.ui_size + 2.0)
                .font(UI_SEMIBOLD),
            label(
                t,
                tr("Drag items from the list into a bar, within a bar to reorder, out of a bar to remove."),
            ),
            Space::new().width(Length::Fill),
            outline_button(t, tr("Reset"), Msg::Reset),
            done
        ]
        .spacing(t.space.l)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([t.space.m, t.space.xl]))
    .width(Length::Fill)
    .style(move |_| box_style(&tt, c.surface_raised, c.border, 0.0));
    mouse_area(bar).on_press(Msg::DragWindow).into()
}

/// The whole mode as one element; `Msg::Done` and the rest come back to `State::update`.
pub fn view<'a>(d: Data<'a>) -> Element<'a, Msg> {
    let t = d.t;
    let base = column![
        header(&d),
        row![left(&d), middle(&d), right(&d)]
            .spacing(t.space.l)
            .padding(t.space.l)
            .height(Length::Fill)
    ];
    // The dragged item follows the pointer.
    let ghost = d.state.drag.as_ref().map(|(r, pos)| {
        let title = d
            .state
            .entries
            .iter()
            .find(|e| &e.r == r)
            .map_or_else(|| r.item.clone(), |e| e.title.clone());
        container(chip(t, r, title, true)).padding(Padding {
            top: (pos.y + 6.0).max(0.0),
            left: (pos.x + 6.0).max(0.0),
            ..Padding::ZERO
        })
    });
    let bg = color(t.color.bg);
    let mut layers = iced::widget::stack![container(base)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            ..container::Style::default()
        })];
    if let Some(ghost) = ghost {
        layers = layers.push(ghost);
    }
    layers.into()
}
