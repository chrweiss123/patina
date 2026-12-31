// SPDX-License-Identifier: GPL-3.0-or-later
//! `patina.docks.register{...}`: the table of a script to `Contributions`. The field names are
//! those of the WIT records with `_` for `-`; enum values are written as in the file
//! (`"pane-header"` or `"pane_header"`).

use mlua::{Table, Value};

use super::convert::*;
use crate::wit::patina::plugin::types::*;

names!(side_of, SIDES, DockSide, { "left" => DockSide::Left, "right" => DockSide::Right });
names!(bar_of, BARS, Bar, {
    "pane-header" => Bar::PaneHeader, "pane-footer" => Bar::PaneFooter,
    "top-bar" => Bar::TopBar, "status-bar" => Bar::StatusBar,
});
names!(group_of, GROUPS, MenuGroup, {
    "selection" => MenuGroup::Selection, "pane" => MenuGroup::Pane,
    "link" => MenuGroup::Link, "other" => MenuGroup::Other,
});
names!(arg_kind_of, ARG_KINDS, ArgKind, {
    "text" => ArgKind::Text, "number" => ArgKind::Number, "host" => ArgKind::Host,
    "choice" => ArgKind::Choice,
});

/// Each entry of the list `key` as an `Obj`, converted by `f`.
fn each<T>(o: &Obj, key: &str, mut f: impl FnMut(&Obj) -> R<T>) -> R<Vec<T>> {
    o.list(key)?
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let at = format!("{}[{}]", o.path(key), i + 1);
            let t = table_at(v, &at)?;
            f(&Obj::new(t, at))
        })
        .collect()
}

fn command_button(o: &Obj) -> R<CommandButton> {
    Ok(CommandButton {
        label: o.str("label")?,
        command: o.str("command")?,
    })
}

fn mark_style(o: &Obj) -> R<MarkStyle> {
    Ok(MarkStyle {
        color: o.color_or("color")?,
        underline: o.enum_or("underline", underline_of, UNDERLINES, Underline::None)?,
        background: o.bool_or("background", false)?,
    })
}

fn content(o: &Obj) -> R<ItemContent> {
    let sub = |k: &str| o.opt_table(k);
    if let Some(t) = o.opt_str("text")? {
        return Ok(ItemContent::Text(t));
    }
    if let Some(t) = o.opt_str("view")? {
        return Ok(ItemContent::View(t));
    }
    if let Some(t) = sub("badge")? {
        let b = Obj::new(&t, o.path("badge"));
        return Ok(ItemContent::Badge(Badge {
            text: b.str("text")?,
            color: b.color_or("color")?,
        }));
    }
    if let Some(t) = sub("button")? {
        return Ok(ItemContent::Button(command_button(&Obj::new(
            &t,
            o.path("button"),
        ))?));
    }
    if let Some(t) = sub("counter")? {
        let c = Obj::new(&t, o.path("counter"));
        return Ok(ItemContent::Counter(Counter {
            label: c.str("label")?,
            value: c.opt_int("value")?.unwrap_or(0),
            color: c.color_or("color")?,
        }));
    }
    if let Some(t) = sub("counters")? {
        let at = o.path("counters");
        return Ok(ItemContent::Counters(
            array(&t, &at)?
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let at = format!("{at}[{}]", i + 1);
                    let c = Obj::new(table_at(v, &at)?, at);
                    Ok(Counter {
                        label: c.str("label")?,
                        value: c.opt_int("value")?.unwrap_or(0),
                        color: c.color_or("color")?,
                    })
                })
                .collect::<R<_>>()?,
        ));
    }
    Err(format!(
        "{}: one of text, view, badge, button, counter, counters",
        o.at
    ))
}

fn setting_kind(o: &Obj) -> R<SettingKind> {
    match o.raw("kind")? {
        Value::String(s) => match s.to_str().map_err(|_| "kind: not UTF-8")?.as_ref() {
            "flag" => Ok(SettingKind::Flag),
            "color" => Ok(SettingKind::Color),
            "text" => Ok(SettingKind::Text(SettingText {
                secret: false,
                multiline: false,
            })),
            other => Err(format!(
                "{}: {other:?} is none of flag color text",
                o.path("kind")
            )),
        },
        Value::Table(t) => {
            let k = Obj::new(&t, o.path("kind"));
            if let Some(r) = k.opt_table("integer")? {
                let r = Obj::new(&r, k.path("integer"));
                return Ok(SettingKind::Integer((
                    r.opt_int("min")?.unwrap_or(i64::MIN),
                    r.opt_int("max")?.unwrap_or(i64::MAX),
                    r.opt_int("step")?.unwrap_or(1),
                )));
            }
            if let Some(r) = k.opt_table("number")? {
                let r = Obj::new(&r, k.path("number"));
                return Ok(SettingKind::Number((
                    r.opt_f64("min")?.unwrap_or(f64::MIN),
                    r.opt_f64("max")?.unwrap_or(f64::MAX),
                    r.opt_f64("step")?.unwrap_or(1.0),
                )));
            }
            if let Some(r) = k.opt_table("text")? {
                let r = Obj::new(&r, k.path("text"));
                return Ok(SettingKind::Text(SettingText {
                    secret: r.bool_or("secret", false)?,
                    multiline: r.bool_or("multiline", false)?,
                }));
            }
            if k.opt_table("choice")?.is_some() {
                return Ok(SettingKind::Choice(choices(&k, "choice")?));
            }
            Err(format!("{}: one of integer, number, text, choice", k.at))
        }
        v => Err(format!(
            "{}: expected a name or a table, got {}",
            o.path("kind"),
            describe(&v)
        )),
    }
}

/// Options: `{value=, label=, color=}` or just a string (value and label).
pub(super) fn choices(o: &Obj, key: &str) -> R<Vec<Choice>> {
    o.list(key)?
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let at = format!("{}[{}]", o.path(key), i + 1);
            match v {
                Value::Table(t) => {
                    let c = Obj::new(t, at);
                    let value = c.str("value")?;
                    Ok(Choice {
                        label: c.opt_str("label")?.unwrap_or_else(|| value.clone()),
                        value,
                        color: c.color("color")?,
                    })
                }
                v => {
                    let s = text_of(v).ok_or_else(|| format!("{at}: expected text or a table"))?;
                    Ok(Choice {
                        value: s.clone(),
                        label: s,
                        color: None,
                    })
                }
            }
        })
        .collect()
}

pub(super) fn contributions(t: &Table) -> R<Contributions> {
    let o = Obj::new(t, "register");
    Ok(Contributions {
        views: each(&o, "views", |v| {
            Ok(SidebarView {
                id: v.str("id")?,
                title: v.str("title")?,
                icon: v.opt_str("icon")?,
                default_dock: v.enum_or("dock", side_of, SIDES, DockSide::Left)?,
                min_width: v.num_or("min_width", 280u16)?,
            })
        })?,
        pane_types: each(&o, "pane_types", |v| {
            Ok(PaneType {
                kind: v.str("kind")?,
                title: v.str("title")?,
                embeds_terminal: v.bool_or("embeds_terminal", false)?,
                opens_with: v.opt_str("opens_with")?,
            })
        })?,
        bar_items: each(&o, "bar_items", |v| {
            let c = v
                .opt_table("content")?
                .ok_or_else(|| format!("{}: missing", v.path("content")))?;
            Ok(BarItem {
                id: v.str("id")?,
                bar: v
                    .opt_enum("bar", bar_of, BARS)?
                    .ok_or_else(|| format!("{}: missing", v.path("bar")))?,
                title: v.str("title")?,
                applies: v.str_or("applies", "")?,
                default_on: v.bool_or("default_on", true)?,
                order: v.num_or("order", 0i32)?,
                content: content(&Obj::new(&c, v.path("content")))?,
            })
        })?,
        marks: each(&o, "marks", |v| {
            let style = match v.opt_table("style")? {
                Some(s) => mark_style(&Obj::new(&s, v.path("style")))?,
                None => mark_style(v)?,
            };
            Ok(MarkRule {
                id: v.str("id")?,
                pattern: v.str("pattern")?,
                style,
                hover: v.opt_str("hover")?,
                applies: v.str_or("applies", "")?,
            })
        })?,
        hovers: each(&o, "hovers", |v| {
            Ok(HoverCard {
                id: v.str("id")?,
                title: v.str("title")?,
                body: v
                    .list("body")?
                    .iter()
                    .map(|l| text_of(l).ok_or_else(|| format!("{}: expected text", v.path("body"))))
                    .collect::<R<_>>()?,
                buttons: each(v, "buttons", card_button)?,
            })
        })?,
        menu: each(&o, "menu", |v| {
            Ok(MenuItem {
                id: v.str("id")?,
                title: v.str("title")?,
                command: v.str("command")?,
                applies: v.str_or("applies", "")?,
                group: v.enum_or("group", group_of, GROUPS, MenuGroup::Other)?,
            })
        })?,
        commands: each(&o, "commands", |v| {
            Ok(Command {
                id: v.str("id")?,
                title: v.str("title")?,
                category: v.str_or("category", "")?,
                args: each(v, "args", |a| {
                    Ok(ArgSpec {
                        name: a.str("name")?,
                        kind: a.enum_or("kind", arg_kind_of, ARG_KINDS, ArgKind::Text)?,
                        choices: a
                            .list("choices")?
                            .iter()
                            .map(|c| {
                                text_of(c)
                                    .ok_or_else(|| format!("{}: expected text", a.path("choices")))
                            })
                            .collect::<R<_>>()?,
                    })
                })?,
                applies: v.str_or("applies", "")?,
                right: v.opt_str("right")?,
            })
        })?,
        bindings: each(&o, "bindings", |v| {
            Ok(Binding {
                chord: v.str("chord")?,
                command: v.str("command")?,
                args: match v.opt_table("args")? {
                    Some(a) => string_map(&a, &v.path("args"))?,
                    None => vec![],
                },
                applies: v.str_or("applies", "")?,
            })
        })?,
        settings: each(&o, "settings", |s| {
            Ok(SettingsSection {
                id: s.str("id")?,
                title: s.str("title")?,
                settings: each(s, "settings", |v| {
                    let default = match v.raw("default")? {
                        Value::Nil => return Err(format!("{}: missing", v.path("default"))),
                        d => value_to_wit(&d, &v.path("default"))?,
                    };
                    Ok(Setting {
                        key: v.str("key")?,
                        title: v.str("title")?,
                        help: v.opt_str("help")?,
                        kind: setting_kind(v)?,
                        default,
                        applies: v.str_or("applies", "")?,
                        restart: v.bool_or("restart", false)?,
                    })
                })?,
            })
        })?,
    })
}

pub(super) fn card_button(o: &Obj) -> R<CardButton> {
    Ok(CardButton {
        label: o.str("label")?,
        command: o.str("command")?,
        args: match o.opt_table("args")? {
            Some(a) => string_map(&a, &o.path("args"))?,
            None => vec![],
        },
    })
}
