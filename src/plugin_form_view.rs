// SPDX-License-Identifier: GPL-3.0-or-later
//! Draws a plugin's form (`plugin::form`) in Patina's own style: the label above each control
//! (sidebars are narrow), hints and problems below it, list entries in insets with their eye,
//! invert, move and remove buttons, and the submit and cancel buttons at the end.
//!
//! Every text goes through `present_view`, so presentation mode masks labels and values like
//! anywhere else; a select's options are masked in their `Display`.

use crate::present_view::{text, text_input};

use iced::widget::{button, column, container, pick_list, row, space, Column, Id};
use iced::{Alignment, Element, Length};

use crate::focus::{self, Spec};
use crate::fonts;
use crate::i18n::tr;
use crate::icons::{self, Glyph};
use crate::overlay;
use crate::plugin::form::{Field, Form, FormMsg, FormState, Kind, Path, Value};
use crate::theme::{self, dim, ButtonKind};
use crate::tip;

/// The form with the user's values.
pub fn view<'a>(form: &'a Form, state: &'a FormState) -> Element<'a, FormMsg> {
    let mut body = Column::new().spacing(dim::space_l()).width(Length::Fill);
    if !form.title.is_empty() {
        body = body.push(overlay::section_label(&form.title));
    }
    body = body.push(fields(
        &form.id,
        &form.fields,
        &state.values,
        state.show_required,
        &[],
    ));
    let mut buttons = row![].spacing(dim::space_m()).align_y(Alignment::Center);
    if let Some(label) = &form.cancel {
        let label = if label.is_empty() {
            tr("Cancel")
        } else {
            label
        };
        buttons = buttons.push(action(label, ButtonKind::Secondary, Some(FormMsg::Cancel)));
    }
    if let Some(label) = &form.submit {
        let label = if label.is_empty() { tr("Save") } else { label };
        buttons = buttons.push(action(label, ButtonKind::Primary, Some(FormMsg::Submit)));
    }
    if form.cancel.is_some() || form.submit.is_some() {
        body = body.push(buttons);
    }
    body.into()
}

fn action<'a>(label: &str, kind: ButtonKind, message: Option<FormMsg>) -> Element<'a, FormMsg> {
    focus::control(
        overlay::compact_action(label.to_owned(), kind, message.clone()),
        Spec::press(message),
        dim::radius_button(),
    )
}

/// A small icon button with its help; `None`: disabled.
fn icon_button<'a>(
    glyph: Glyph,
    color: iced::Color,
    help: &str,
    message: Option<FormMsg>,
) -> Element<'a, FormMsg> {
    let size = dim::scaled(26.0);
    let shown = if message.is_some() {
        color
    } else {
        theme::tokens().text_weak
    };
    let item = button(container(icons::icon(glyph, shown, dim::scaled(14.0))).center(Length::Fill))
        .padding(0)
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .on_press_maybe(message.clone())
        .style(theme::button_style_with_radius(
            ButtonKind::Ghost,
            dim::scaled(6.0),
        ));
    tip::tip(
        focus::control(item, Spec::press(message), dim::scaled(6.0)),
        help.to_owned(),
        tip::Position::Top,
    )
}

fn at(path: &[usize], index: usize) -> Path {
    let mut path = path.to_vec();
    path.push(index);
    path
}

fn fields<'a>(
    form: &'a str,
    fields: &'a [Field],
    values: &'a [Value],
    show_required: bool,
    path: &[usize],
) -> Element<'a, FormMsg> {
    let mut list = Column::new().spacing(dim::space_l()).width(Length::Fill);
    // A field with `inline` joins the line of the one before it (API 4).
    let mut line: Vec<Element<'a, FormMsg>> = Vec::new();
    for (index, (field, value)) in fields.iter().zip(values).enumerate() {
        if !field.inline && !line.is_empty() {
            list = list.push(form_line(std::mem::take(&mut line)));
        }
        line.push(field_view(
            form,
            field,
            value,
            show_required,
            at(path, index),
        ));
    }
    if !line.is_empty() {
        list = list.push(form_line(line));
    }
    list.into()
}

/// Fields side by side, each with an equal share of the width.
fn form_line(mut fields: Vec<Element<'_, FormMsg>>) -> Element<'_, FormMsg> {
    if fields.len() == 1 {
        return fields.remove(0);
    }
    iced::widget::Row::with_children(fields)
        .spacing(dim::space_m())
        .width(Length::Fill)
        .into()
}

/// One field: label, control, hint and problem.
fn field_view<'a>(
    form: &'a str,
    field: &'a Field,
    value: &'a Value,
    show_required: bool,
    path: Path,
) -> Element<'a, FormMsg> {
    let t = theme::tokens();
    let label = || {
        let mut line =
            row![text(field.label.as_str()).size(dim::font_ui())].spacing(dim::space_xxs());
        if field.required {
            line = line.push(text("*").size(dim::font_ui()).color(t.copper_text));
        }
        line
    };
    let mut block = column![].spacing(dim::space_xs()).width(Length::Fill);
    match (&field.kind, value) {
        (Kind::Label, _) => {
            if !field.label.is_empty() {
                block = block.push(
                    text(field.label.as_str())
                        .size(dim::font_ui())
                        .font(fonts::UI_MEDIUM),
                );
            }
        }
        (Kind::Switch, Value::Switch(_)) => {
            block = block.push(
                row![
                    container(label()).width(Length::Fill),
                    control(form, field, value, path.clone())
                ]
                .align_y(Alignment::Center),
            );
        }
        (Kind::List { .. }, Value::List(_)) => {
            if !field.label.is_empty() || field.required {
                block = block.push(label());
            }
            block = block.push(list_view(form, field, value, show_required, path.clone()));
        }
        _ => {
            if !field.label.is_empty() || field.required {
                block = block.push(label());
            }
            block = block.push(control(form, field, value, path.clone()));
        }
    }
    if !field.hint.is_empty() {
        block = block.push(overlay::hint(field.hint.as_str()));
    }
    if let Some(problem) = crate::plugin::form::problem_of(field, value, show_required) {
        block = block.push(overlay::hint_colored(problem, t.live_text));
    }
    block.into()
}

/// A select's option as the pick list shows it (masked while presenting).
#[derive(Clone, Debug, PartialEq)]
struct Choice<'a> {
    index: usize,
    label: &'a str,
}

impl std::fmt::Display for Choice<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&crate::present_view::shown(self.label))
    }
}

fn field_id(form: &str, path: &[usize]) -> Id {
    Id::from(format!("plugin-form-{form}-{path:?}"))
}

/// The control of a field without its label (also the value of a single-value list entry).
fn control<'a>(
    form: &'a str,
    field: &'a Field,
    value: &'a Value,
    path: Path,
) -> Element<'a, FormMsg> {
    let text_field = |placeholder: &str, shown: &str| {
        let id = field_id(form, &path);
        let target = path.clone();
        let input = text_input(placeholder, shown)
            .id(id.clone())
            .on_input(move |typed| FormMsg::Edit(target.clone(), typed))
            .on_submit(FormMsg::Submit)
            .size(dim::font_ui())
            .padding([dim::scaled(8.0), dim::space_l()])
            .width(Length::Fill)
            .style(overlay::input_style(dim::radius_button_large()));
        focus::control(input, Spec::text(id), dim::radius_button_large())
    };
    match (&field.kind, value) {
        (Kind::Text { placeholder, .. }, Value::Text(shown)) => text_field(placeholder, shown),
        (Kind::Date(kind), Value::Text(shown)) => text_field(kind.format(), shown),
        (Kind::Number { .. }, Value::Text(shown)) => {
            let minus = FormMsg::Step(path.clone(), false);
            let plus = FormMsg::Step(path.clone(), true);
            row![
                action("−", ButtonKind::Secondary, Some(minus)),
                text_field("", shown),
                action("+", ButtonKind::Secondary, Some(plus)),
            ]
            .spacing(dim::space_xs())
            .align_y(Alignment::Center)
            .into()
        }
        (Kind::Switch, Value::Switch(on)) => {
            let flipped = FormMsg::Switch(path.clone(), !*on);
            let target = path.clone();
            let switch = overlay::switch_bare(*on, move |on| FormMsg::Switch(target.clone(), on));
            focus::control(switch, Spec::press(Some(flipped)), dim::scaled(10.0))
        }
        (Kind::Select { options }, Value::Select(chosen)) => {
            let choices: Vec<Choice<'a>> = options
                .iter()
                .enumerate()
                .map(|(index, (_, label))| Choice { index, label })
                .collect();
            let current = chosen.and_then(|index| choices.get(index).cloned());
            let previous = chosen
                .and_then(|index| index.checked_sub(1))
                .map(|index| FormMsg::Select(path.clone(), index));
            let next = match chosen {
                Some(index) => index + 1,
                None => 0,
            };
            let next = (next < options.len()).then(|| FormMsg::Select(path.clone(), next));
            let target = path.clone();
            let list = pick_list(choices, current, move |choice: Choice<'a>| {
                FormMsg::Select(target.clone(), choice.index)
            })
            .width(Length::Fill)
            .text_size(dim::font_ui())
            .padding([dim::scaled(8.0), dim::space_l()])
            .style(crate::settings_pages::pick_style)
            .menu_style(crate::settings_pages::pick_menu_style);
            // The drop-down needs the mouse; with the keyboard the arrow keys step through.
            focus::control(
                list,
                Spec::adjust(previous, next),
                dim::radius_button_large(),
            )
        }
        (Kind::Segment { options, colors }, Value::Select(chosen)) => {
            let previous = chosen
                .and_then(|index| index.checked_sub(1))
                .map(|index| FormMsg::Select(path.clone(), index));
            let next = chosen.map_or(0, |index| index + 1);
            let next = (next < options.len()).then(|| FormMsg::Select(path.clone(), next));
            let parts =
                options
                    .iter()
                    .zip(colors)
                    .enumerate()
                    .map(|(index, ((_, label), color))| {
                        let on = *chosen == Some(index);
                        let mut content =
                            row![].spacing(dim::space_xs()).align_y(Alignment::Center);
                        if let Some(color) = dot_color(color) {
                            content = content.push(dot(color));
                        }
                        content = content.push(text(label.as_str()).size(dim::font_small()));
                        let kind = if on {
                            ButtonKind::Soft
                        } else {
                            ButtonKind::Secondary
                        };
                        button(content)
                            .padding([dim::space_xs(), dim::space_m()])
                            .on_press(FormMsg::Select(path.clone(), index))
                            .style(theme::button_style_with_radius(kind, dim::radius_button()))
                            .into()
                    });
            let segment = iced::widget::Row::with_children(parts)
                .spacing(dim::space_xxs())
                .wrap();
            // Like a select: with the keyboard the arrow keys step through.
            focus::control(
                container(segment).width(Length::Fill),
                Spec::adjust(previous, next),
                dim::radius_button(),
            )
        }
        (Kind::Multi { options }, Value::Multi(chosen)) => {
            let chips = options
                .iter()
                .zip(chosen)
                .enumerate()
                .map(|(index, ((_, label), on))| {
                    let kind = if *on {
                        ButtonKind::Soft
                    } else {
                        ButtonKind::Secondary
                    };
                    let mark = if *on { "✓ " } else { "" };
                    let message = FormMsg::Toggle(path.clone(), index);
                    let chip = button(text(format!("{mark}{label}")).size(dim::font_small()))
                        .padding([dim::space_xs(), dim::space_m()])
                        .on_press(message.clone())
                        .style(theme::button_style_with_radius(kind, dim::radius_button()));
                    focus::control(chip, Spec::press(Some(message)), dim::radius_button())
                });
            iced::widget::Row::with_children(chips)
                .spacing(dim::space_xs())
                .wrap()
                .into()
        }
        _ => space::horizontal().into(),
    }
}

/// The theme colour of a segment's dot (`form::COLORS`), as the colour of that name looks in
/// sidebars; `None`: no dot.
fn dot_color(name: &str) -> Option<iced::Color> {
    match crate::plugin::ui::Color::from_name(name, true)? {
        crate::plugin::ui::Color::Default => None,
        color => Some(crate::plugin_display::color_text(color)),
    }
}

fn dot<'a>(color: iced::Color) -> Element<'a, FormMsg> {
    let size = dim::scaled(8.0);
    container(space::horizontal())
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .style(move |_| container::Style {
            background: Some(iced::Background::Color(color)),
            border: iced::Border {
                radius: (size / 2.0).into(),
                ..iced::Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

/// A list: its entries, each in an inset with its buttons, and the add button.
fn list_view<'a>(
    form: &'a str,
    field: &'a Field,
    value: &'a Value,
    show_required: bool,
    path: Path,
) -> Element<'a, FormMsg> {
    let (
        Kind::List {
            item,
            single,
            toggle,
            invert,
            max_items,
            add_label,
        },
        Value::List(entries),
    ) = (&field.kind, value)
    else {
        return space::horizontal().into();
    };
    let t = theme::tokens();
    let mut list = Column::new().spacing(dim::space_s()).width(Length::Fill);
    let last = entries.len().saturating_sub(1);
    for (number, entry) in entries.iter().enumerate() {
        let mut buttons = row![].spacing(dim::space_xxs()).align_y(Alignment::Center);
        if *toggle {
            let (help, color) = if entry.enabled {
                (tr("Switch this entry off"), t.text_icon)
            } else {
                (tr("Switch this entry on"), t.text_weak)
            };
            let message = FormMsg::Enabled(path.clone(), number, !entry.enabled);
            buttons = buttons.push(icon_button(Glyph::Eye, color, help, Some(message)));
        }
        if *invert {
            let color = if entry.invert {
                t.copper_text
            } else {
                t.text_weak
            };
            let message = FormMsg::Invert(path.clone(), number, !entry.invert);
            buttons = buttons.push(icon_button(Glyph::Swap, color, tr("Invert"), Some(message)));
        }
        let up = (number > 0).then(|| FormMsg::Move(path.clone(), number, true));
        let down = (number < last).then(|| FormMsg::Move(path.clone(), number, false));
        let remove = FormMsg::Remove(path.clone(), number);
        buttons = buttons
            .push(icon_button(Glyph::ArrowUp, t.text_icon, tr("Move up"), up))
            .push(icon_button(
                Glyph::ArrowDown,
                t.text_icon,
                tr("Move down"),
                down,
            ))
            .push(icon_button(
                Glyph::Close,
                t.text_icon,
                tr("Remove"),
                Some(remove),
            ));
        let entry_path = at(&path, number);
        let content: Element<'a, FormMsg> = match (*single, item.first(), entry.values.first()) {
            (true, Some(field), Some(value)) => {
                let mut cell = column![control(form, field, value, at(&entry_path, 0))]
                    .spacing(dim::space_xs());
                if let Some(problem) = crate::plugin::form::problem_of(field, value, show_required)
                {
                    cell = cell.push(overlay::hint_colored(problem, t.live_text));
                }
                row![container(cell).width(Length::Fill), buttons]
                    .spacing(dim::space_s())
                    .align_y(Alignment::Center)
                    .into()
            }
            _ => column![
                row![space::horizontal(), buttons],
                fields(form, item, &entry.values, show_required, &entry_path)
            ]
            .spacing(dim::space_xs())
            .into(),
        };
        // A switched-off entry is drawn faded, so the list shows at a glance what is active.
        let faded = !entry.enabled;
        list = list.push(
            overlay::inset(content)
                .padding(dim::space_s())
                .width(Length::Fill)
                .style(move |theme| {
                    let mut style = overlay::inset_style(dim::radius_button_large())(theme);
                    if faded {
                        style = overlay::faded(style, 0.6);
                    }
                    style
                }),
        );
    }
    let label = if add_label.is_empty() {
        tr("Add")
    } else {
        add_label
    };
    let add = (entries.len() < *max_items).then(|| FormMsg::Add(path.clone()));
    list = list.push(action(label, ButtonKind::Secondary, add));
    list.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::form;
    use iced::advanced::layout::Limits;
    use iced::advanced::renderer::Headless;
    use iced::advanced::widget::Tree;
    use iced::{Font, Pixels, Size};
    use serde_json::json;

    /// Lays `form` out in a sidebar-wide column; the texts it showed and the height.
    fn lay_out(form: &Form, state: &FormState) -> (Vec<String>, f32) {
        let renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
            Font::DEFAULT,
            Pixels(14.0),
            Some("tiny-skia"),
        ))
        .expect("a renderer without a GPU");
        crate::present_view::start_recording();
        let mut element = view(form, state);
        let mut tree = Tree::new(&element);
        let limits = Limits::new(Size::ZERO, Size::new(360.0, f32::INFINITY));
        let node = element
            .as_widget_mut()
            .layout(&mut tree, &renderer, &limits);
        (crate::present_view::take_shown(), node.size().height)
    }

    #[test]
    fn a_form_of_500_fields_lays_out() {
        let kinds = [
            json!({"type": "text", "label": "Name", "hint": "A hint", "required": true}),
            json!({"type": "number", "label": "Count", "min": 0, "max": 9}),
            json!({"type": "switch", "label": "On"}),
            json!({"type": "select", "label": "Level", "options": ["a", "b"], "value": "b"}),
            json!({"type": "datetime", "label": "Since", "value": "bad"}),
        ];
        let fields: Vec<_> = (0..form::MAX_FIELDS)
            .map(|i| {
                let mut field = kinds[i % kinds.len()].clone();
                field["id"] = json!(format!("f{i}"));
                field
            })
            .collect();
        let form = form::parse(
            &json!({"type": "form", "id": "big", "cancel": true, "fields": fields}),
            3,
        )
        .unwrap();
        let mut state = FormState::new(&form);
        state.update(&form, FormMsg::Submit);
        let (shown, height) = lay_out(&form, &state);
        assert!(height > 500.0 * 20.0, "{height}");
        assert!(shown.iter().filter(|text| *text == "Name").count() == 100);
        assert!(shown
            .iter()
            .any(|text| text == "This field must not be empty."));
        assert!(shown
            .iter()
            .any(|text| text == "Use the format YYYY-MM-DDTHH:MM."));
        assert!(
            shown.iter().any(|text| text == "Save") && shown.iter().any(|text| text == "Cancel")
        );
    }

    #[test]
    fn segment_dots_have_the_colours_of_their_names_elsewhere() {
        use crate::plugin::ui::Color;
        use crate::plugin_display::color_text;
        for (name, color) in [
            ("dim", Color::Dim),
            ("accent", Color::Accent),
            ("success", Color::Success),
            ("warning", Color::Warning),
            ("danger", Color::Danger),
            ("info", Color::Info),
            ("yellow", Color::Yellow),
            ("orange", Color::Orange),
            ("purple", Color::Purple),
        ] {
            assert_eq!(dot_color(name), Some(color_text(color)), "{name}");
        }
        assert_eq!(dot_color("default"), None);
        assert_eq!(dot_color(""), None);
        assert_eq!(form::COLORS.len(), 10);
    }

    #[test]
    fn api_4_fields_lay_out_side_by_side() {
        let tree = json!({"type": "form", "id": "v4", "submit": false, "fields": [
            {"id": "q", "type": "text", "label": "Search"},
            {"id": "state", "type": "segment", "label": "State", "inline": true, "options": [
                {"value": "open", "label": "Open", "color": "orange"}, "done"
            ]},
            {"id": "kinds", "type": "multiselect", "label": "Kinds", "options": ["fire", "water"],
             "value": ["water"]}
        ]});
        let form = form::parse(&tree, 4).unwrap();
        let state = FormState::new(&form);
        let (shown, beside) = lay_out(&form, &state);
        for label in ["Search", "State", "Open", "done", "fire", "✓ water"] {
            assert!(shown.iter().any(|text| text == label), "{label}: {shown:?}");
        }
        // Without `inline` the segment gets a line of its own.
        let mut below = tree.clone();
        below["fields"][1]["inline"] = json!(false);
        let form = form::parse(&below, 4).unwrap();
        let (_, stacked) = lay_out(&form, &FormState::new(&form));
        assert!(stacked > beside, "{stacked} <= {beside}");
    }

    #[test]
    fn a_filter_list_lays_out_and_presentation_mode_masks_it() {
        use crate::modules::case::evidence::redact::Category;
        use crate::present::Masker;
        let form = form::parse(&json!({
            "type": "form", "id": "filters", "title": "Filters",
            "fields": [
                {"id": "rules", "type": "list", "label": "Rules", "toggle": true, "invert": true,
                 "fields": [
                    {"id": "host", "type": "text", "label": "Host 10.20.30.40"},
                    {"id": "deep", "type": "list", "item": {"type": "number"}, "value": [1, 2]}
                 ],
                 "value": [
                    {"value": {"host": "bob@example.org"}},
                    {"enabled": false, "value": {"host": "10.1.2.3"}}
                 ]},
                {"id": "tags", "type": "list", "item": {"type": "select", "options": ["db-1.example.net"]}, "value": ["db-1.example.net"]}
            ]
        }), 3)
        .unwrap();
        let state = FormState::new(&form);
        let (plain, _) = lay_out(&form, &state);
        assert!(plain.iter().any(|text| text == "bob@example.org"));
        assert!(plain.iter().any(|text| text == "Host 10.20.30.40"));
        let masker = Masker::new(&Category::ALL, &[], vec![], vec![]);
        crate::present_view::set(Some(std::rc::Rc::new(masker)));
        let (masked, _) = lay_out(&form, &state);
        let option = Choice {
            index: 0,
            label: "db-1.example.net",
        }
        .to_string();
        crate::present_view::set(None);
        for secret in ["example.org", "10.20.30.40", "10.1.2.3"] {
            assert!(
                masked.iter().all(|text| !text.contains(secret)),
                "{secret}: {masked:?}"
            );
        }
        assert!(!option.contains("example.net"), "{option}");
    }
}
