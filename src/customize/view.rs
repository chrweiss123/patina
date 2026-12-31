// SPDX-License-Identifier: GPL-3.0-or-later
//! The picture of customise mode (mockup 3): the list of available items on the left, the four
//! bars as drop targets in the middle, the Modules page on the right. Colours, spacing and radii
//! are tokens (`patina-tokens`); every text goes through `present_view::text`.

use std::rc::Rc;

use iced::widget::{column, container, mouse_area, responsive, row, scrollable, Space};
use iced::{border, Alignment, Background, Border, Element, Length, Padding};
use patina_docks::{Bar, ItemRef};
use patina_tokens::Tokens;

use super::dashed::dashed;
use super::drop_bar::drop_bar;
use super::{available, payload_of, Entry, Msg, Sel, State};
use crate::bars_store::Place;
use crate::fonts::{TERMINAL_FONT, UI_FONT, UI_MEDIUM, UI_SEMIBOLD};
use crate::i18n::{fill, tr};
use crate::icons::Glyph;
use crate::modules::page;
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

/// The colours of a chip of the role `tone` (a token name such as `orange` or `red`): fill, text.
fn role_colors(
    t: &Tokens,
    tone: Option<&str>,
) -> Option<(patina_tokens::Rgba, patina_tokens::Rgba)> {
    let name = tone.filter(|n| super::TONES.contains(n))?;
    Some((
        t.color_named(&format!("{name}_bg"))?,
        t.color_named(&format!("{name}_text"))?,
    ))
}

/// A chip in a bar: handle, title; picked or not; tinted by the role of the item (a warning or
/// an alarm).
fn chip<'a>(
    t: &Tokens,
    r: &ItemRef,
    title: String,
    picked: bool,
    tone: Option<&str>,
) -> Element<'a, Msg> {
    let c = t.color;
    let (fill_c, line) = if picked {
        (c.accent_bg, c.accent)
    } else {
        (c.surface_raised, c.border_strong)
    };
    let tinted = role_colors(t, tone).filter(|_| !picked);
    let (fill_c, line) = tinted.map_or((fill_c, line), |(bg, _)| (bg, bg));
    let tt = *t;
    let mut label = text(title)
        .size(t.font.ui_size)
        .font(UI_FONT)
        .wrapping(text::Wrapping::None);
    if let Some((_, fg)) = tinted {
        label = label.color(color(fg));
    }
    let body = container(
        row![grip(t), label]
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

/// Where the dragged item would land: a dashed target, as in the mockup.
fn marker<'a>(t: &Tokens) -> Element<'a, Msg> {
    let c = t.color;
    let tt = *t;
    dashed(
        container(
            text(tr("drop here"))
                .size(t.font.ui_size)
                .font(UI_FONT)
                .color(color(c.accent_text))
                .wrapping(text::Wrapping::None),
        )
        .padding(Padding::from([t.space.s, t.space.m]))
        .style(move |_| box_style(&tt, c.accent_bg, c.accent_bg, tt.radius.m)),
        color(c.accent),
        t.radius.m,
    )
}

/// One bar as a dashed drop zone. `fixed` is the chip that stays in front (the tabs), `inline`
/// a label at its left edge (the pane footer), `hint` a muted text at the right end (the status
/// bar), `right` puts the items at the right end (the head bar).
struct BarLook<'a> {
    fixed: Option<&'a str>,
    inline: Option<&'a str>,
    hint: Option<&'a str>,
    right: bool,
}

fn bar_box<'a>(d: &Data<'a>, bar: Bar, look: BarLook<'a>) -> Element<'a, Msg> {
    let t = d.t;
    let c = t.color;
    let mut chips: Vec<Element<'a, Msg>> = Vec::new();
    let list = d.state.layout.bar(bar);
    let marker_at = d.state.hover.filter(|(b, _)| *b == bar).map(|(_, at)| at);
    for (i, r) in list.iter().enumerate() {
        if Some(i) == marker_at {
            chips.push(marker(t));
        }
        let entry = d.state.entries.iter().find(|e| &e.r == r);
        let title = entry.map_or_else(|| r.item.clone(), |e| e.title.clone());
        let picked = d.state.sel == Some(Sel::Placed(r.clone()));
        let tone = entry.and_then(|e| e.tone.as_deref());
        chips.push(chip(t, r, title, picked, tone));
    }
    if marker_at.is_some_and(|at| at >= list.len()) {
        chips.push(marker(t));
    }
    let marker_index = marker_at.map(|at| at.min(list.len()));
    // A last child that takes no room ends the row; with items it is a hair of space so that
    // the chips wrap onto lines, with none the hint fills it.
    chips.push(if list.is_empty() && marker_at.is_none() && !look.right {
        container(label(t, tr("Nothing here: drag an item in")))
            .width(Length::Fill)
            .align_y(Alignment::Center)
            .into()
    } else {
        Space::new().width(1.0).into()
    });
    let hover = Rc::new(Msg::Hover);
    let mut wrapped = row(chips)
        .spacing(t.space.s)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .wrap()
        .vertical_spacing(t.space.s);
    if look.right {
        wrapped = wrapped.align_x(Alignment::End);
    }
    let inner = drop_bar(wrapped, bar, d.state.drag.is_some(), marker_index, hover);
    let mut line = row![].spacing(t.space.s).align_y(Alignment::Center);
    if let Some(inline) = look.inline {
        line = line.push(label(t, inline));
    }
    if let Some(fixed) = look.fixed {
        line = line.push(fixed_chip(t, fixed));
    }
    line = line.push(inner);
    if let Some(hint) = look.hint {
        line = line.push(label(t, hint));
    }
    // While an item is dragged, the bar it belongs to is lit; the one under the pointer more.
    let belongs = d
        .state
        .drag
        .as_ref()
        .and_then(|(r, _)| d.state.entries.iter().find(|e| &e.r == r))
        .is_some_and(|e| e.bar == bar);
    let edge = if marker_at.is_some() {
        c.accent
    } else if belongs {
        c.accent_text
    } else {
        c.border_strong
    };
    dashed(
        container(line)
            .padding(Padding::from([t.space.m, t.space.m]))
            .width(Length::Fill),
        color(edge),
        t.radius.l,
    )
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
            // A long title is cut at the tag, not drawn over it.
            container(
                text(e.title.as_str())
                    .size(t.font.ui_size)
                    .font(UI_FONT)
                    .wrapping(text::Wrapping::None)
            )
            .width(Length::Fill)
            .clip(true),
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

fn left<'a>(d: &Data<'a>, width: f32) -> Element<'a, Msg> {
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
        Length::Fixed(width),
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

/// A row of buttons of which one is on: the place of a view.
fn segmented<'a>(
    t: &Tokens,
    current: Place,
    options: &[(Place, &'static str)],
    view: &str,
) -> Element<'a, Msg> {
    let mut line = row![].spacing(t.space.xs);
    for &(place, name) in options {
        let on = current == place;
        let msg = Msg::Place(view.to_owned(), place);
        let c = t.color;
        let tt = *t;
        line = line.push(
            iced::widget::button(
                text(name)
                    .size(t.font.small)
                    .font(UI_MEDIUM)
                    .wrapping(text::Wrapping::None),
            )
            .padding(Padding::from([3.0, t.space.m]))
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
            }),
        );
    }
    line.into()
}

/// Where each sidebar view stands: the panels of Patina in a dock, the plugins' views also as a
/// pane or a tab.
fn docks<'a>(d: &Data<'a>) -> Option<Element<'a, Msg>> {
    if d.state.docks.is_empty() {
        return None;
    }
    let t = d.t;
    let c = t.color;
    let tt = *t;
    let mut cards: Vec<Element<'a, Msg>> = Vec::new();
    for r in &d.state.docks {
        let options: &[(Place, &'static str)] = if r.built_in {
            &[(Place::Left, tr("Left")), (Place::Right, tr("Right"))]
        } else {
            &[
                (Place::Left, tr("Left")),
                (Place::Right, tr("Right")),
                (Place::Pane, tr("Pane")),
                (Place::Tab, tr("Tab")),
            ]
        };
        cards.push(
            container(
                row![
                    text(r.title.as_str())
                        .size(t.font.ui_size)
                        .wrapping(text::Wrapping::None),
                    Space::new().width(Length::Fill),
                    segmented(t, r.place, options, &r.view),
                ]
                .spacing(t.space.m)
                .align_y(Alignment::Center),
            )
            .padding(Padding::from([t.space.s, t.space.m]))
            .width(Length::Fixed(330.0))
            .style(move |_| box_style(&tt, c.surface_raised, c.border, tt.radius.m))
            .into(),
        );
    }
    Some(
        column![
            label(t, tr("Docks: where a view stands (drag the edge of a dock in the window to resize it)")),
            row(cards)
                .spacing(t.space.s)
                .wrap()
                .vertical_spacing(t.space.s)
        ]
        .spacing(t.space.xs)
        .into(),
    )
}

/// An invented terminal in the pane, as in the mockup: the pane sits between its header and
/// its footer.
fn terminal<'a>(d: &Data<'a>) -> Element<'a, Msg> {
    let t = d.t;
    let c = t.color;
    let tt = *t;
    let mono = |s: &'static str| {
        text(s)
            .font(TERMINAL_FONT)
            .size(t.font.mono_size)
            .color(color(c.text_muted))
            .wrapping(text::Wrapping::None)
    };
    let prompt = "[analyst@web-fra-12 ~]$ ";
    let cursor = container(Space::new())
        .width(t.font.mono_size * 0.6)
        .height(t.font.mono_size * 1.2)
        .style(move |_| container::Style {
            background: Some(Background::Color(color(tt.color.text_muted))),
            ..container::Style::default()
        });
    container(
        column![
            mono("[analyst@web-fra-12 ~]$ uptime"),
            mono(" 18:44:02 up 41 days,  3:12,  2 users,  load average: 0.42, 0.51, 0.47"),
            row![mono(prompt), cursor].align_y(Alignment::Center),
        ]
        .spacing(2.0),
    )
    .padding(Padding::from([t.space.m, t.space.l]))
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| box_style(&tt, c.pane, c.pane, 0.0))
    .into()
}

fn middle<'a>(d: &Data<'a>) -> Element<'a, Msg> {
    let t = d.t;
    let c = t.color;
    let tt = *t;
    let frame = container(
        column![
            label(t, tr("Pane header (for all ssh panes)")),
            bar_box(
                d,
                Bar::PaneHeader,
                BarLook {
                    fixed: Some(tr("Name")),
                    inline: None,
                    hint: None,
                    right: false,
                },
            ),
            terminal(d),
            bar_box(
                d,
                Bar::PaneFooter,
                BarLook {
                    fixed: None,
                    inline: Some(bar_name(Bar::PaneFooter)),
                    hint: None,
                    right: false,
                },
            ),
        ]
        .spacing(t.space.s),
    )
    .padding(t.space.m)
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| box_style(&tt, c.surface, c.border, tt.radius.l));
    let mut col = column![
        label(t, bar_name(Bar::TopBar)),
        bar_box(
            d,
            Bar::TopBar,
            BarLook {
                fixed: Some(tr("Tabs")),
                inline: None,
                hint: None,
                right: true,
            },
        ),
        frame,
        label(t, bar_name(Bar::StatusBar)),
        bar_box(
            d,
            Bar::StatusBar,
            BarLook {
                fixed: None,
                inline: None,
                hint: Some(tr("left · centre · right")),
                right: false,
            },
        ),
    ]
    .spacing(t.space.s)
    .width(Length::Fill)
    .height(Length::Fill);
    if let Some(s) = docks(d) {
        col = col.push(s);
    }
    col.push(picker(d)).into()
}

/// A module of the Modules panel: its name, one line, the switch; the long text behind the arrow.
fn module_row<'a>(d: &Data<'a>, row_: &'a page::Row) -> Element<'a, Msg> {
    let t = d.t;
    let c = t.color;
    let id = row_.id.clone();
    let open = d.state.expanded.contains(&row_.id);
    let switch = crate::settings_pages::switch_with(row_.on, move |on| {
        crate::settings_ui::Message::Modules(page::Msg::Switch(id.clone(), on))
    })
    .map(|m| match m {
        crate::settings_ui::Message::Modules(m) => Msg::Modules(m),
        _ => Msg::Hover(None),
    });
    let arrow = mouse_area(crate::icons::icon(
        if open {
            Glyph::ChevronUp
        } else {
            Glyph::ChevronDown
        },
        color(c.text_muted),
        t.font.ui_size,
    ))
    .on_press(Msg::Expand(row_.id.clone()));
    let head = row![
        column![
            text(page::shown(&row_.title))
                .size(t.font.ui_size)
                .font(UI_FONT),
            label(t, page::shown(&row_.short)),
        ]
        .width(Length::Fill),
        arrow,
        switch
    ]
    .spacing(t.space.m)
    .align_y(Alignment::Center);
    let mut block = column![head].spacing(t.space.xs);
    if open {
        block = block.push(label(t, page::shown(&row_.summary)));
        let adds = page::shown(&row_.adds);
        if !adds.is_empty() && adds != "module-adds" {
            block = block.push(label(t, fill(tr("Adds: {list}"), &[("list", &adds)])));
        }
        if !row_.needs.is_empty() {
            let names: Vec<String> = row_.needs.iter().map(|(n, _)| page::shown(n)).collect();
            block = block.push(label(
                t,
                fill(tr("Needs: {list}."), &[("list", &names.join(", "))]),
            ));
        }
    }
    if d.state.modules.asking.as_deref() == Some(row_.id.as_str()) {
        let names: Vec<String> = row_.dependants.iter().map(page::shown).collect();
        let question = fill(
            tr("Switching off “{name}” also switches off: {list}."),
            &[
                ("name", &page::shown(&row_.title)),
                ("list", &names.join(", ")),
            ],
        );
        block = block.push(
            crate::settings_pages::confirm_row(
                &question,
                crate::settings_ui::Message::Modules(page::Msg::Cancel),
                tr("Switch off"),
                crate::settings_ui::Message::Modules(page::Msg::Confirm),
            )
            .map(|m| match m {
                crate::settings_ui::Message::Modules(m) => Msg::Modules(m),
                _ => Msg::Hover(None),
            }),
        );
    }
    let line = c.border;
    column![
        container(block).padding(Padding::from([t.space.s - 1.0, 0.0])),
        container(Space::new())
            .width(Length::Fill)
            .height(1.0)
            .style(move |_| container::Style {
                background: Some(Background::Color(color(line))),
                ..container::Style::default()
            })
    ]
    .into()
}

/// A plugin: its name, its kind and the dock points it uses as chips.
fn plugin_card<'a>(d: &Data<'a>, p: &'a super::PluginCard) -> Element<'a, Msg> {
    let t = d.t;
    let c = t.color;
    let tt = *t;
    let tags = p.points.iter().map(|point| {
        container(
            text(tr(point))
                .size(t.font.small)
                .font(UI_FONT)
                .wrapping(text::Wrapping::None),
        )
        .padding(Padding::from([2.0, t.space.m]))
        .style(move |_| box_style(&tt, c.bg, c.bg, tt.radius.s))
        .into()
    });
    container(
        column![
            row![
                text(p.name.as_str()).size(t.font.ui_size).font(UI_MEDIUM),
                Space::new().width(Length::Fill),
                label(
                    t,
                    fill(
                        tr("API {api} · {kind}"),
                        &[("api", &p.api.to_string()), ("kind", &p.kind)]
                    )
                ),
            ]
            .align_y(Alignment::Center),
            row(tags)
                .spacing(t.space.xs)
                .wrap()
                .vertical_spacing(t.space.xs),
        ]
        .spacing(t.space.s),
    )
    .padding(t.space.m)
    .width(Length::Fill)
    .style(move |_| box_style(&tt, c.surface_raised, c.surface_raised, tt.radius.m))
    .into()
}

fn right<'a>(d: &Data<'a>, width: f32) -> Element<'a, Msg> {
    let t = d.t;
    let mut list = column![label(
        t,
        tr("A module that is off disappears from menus, palette and bars."),
    )]
    .spacing(t.space.s);
    for r in d.state.modules.rows.iter().filter(|r| !r.plugin) {
        list = list.push(module_row(d, r));
    }
    if !d.state.plugins.is_empty() {
        list = list.push(container(label(t, tr("Plugins"))).padding(Padding {
            top: t.space.m,
            ..Padding::ZERO
        }));
        for p in &d.state.plugins {
            list = list.push(plugin_card(d, p));
        }
    }
    panel(
        t,
        column![
            heading(t, tr("Modules")),
            scrollable(container(list).padding(Padding {
                right: t.space.l,
                ..Padding::ZERO
            }))
            .height(Length::Fill)
        ]
        .spacing(t.space.m),
        Length::Fixed(width),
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

/// The widths of the list at the left and of the modules at the right in a window `width` wide: the
/// usual 320 and 370 px, less in a small window so that the bars in the middle keep room.
pub fn side_widths(width: f32) -> (f32, f32) {
    (
        (width * 0.25).clamp(200.0, 320.0),
        (width * 0.27).clamp(240.0, 370.0),
    )
}

/// The whole mode as one element; `Msg::Done` and the rest come back to `State::update`.
pub fn view<'a>(d: Data<'a>) -> Element<'a, Msg> {
    let t = d.t;
    let (state, tokens) = (d.state, d.t);
    // The lists give way in a small window: the bars in the middle keep room for their items.
    let columns = responsive(move |size| {
        let d = Data { state, t: tokens };
        let (left_width, right_width) = side_widths(size.width);
        row![left(&d, left_width), middle(&d), right(&d, right_width)]
            .spacing(tokens.space.l)
            .padding(tokens.space.l)
            .height(Length::Fill)
            .into()
    })
    .height(Length::Fill);
    let base = column![header(&d), columns];
    // The dragged item follows the pointer.
    let ghost = d.state.drag.as_ref().map(|(r, pos)| {
        let title = d
            .state
            .entries
            .iter()
            .find(|e| &e.r == r)
            .map_or_else(|| r.item.clone(), |e| e.title.clone());
        container(chip(t, r, title, true, None)).padding(Padding {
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
