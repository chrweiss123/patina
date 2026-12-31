// SPDX-License-Identifier: GPL-3.0-or-later
//! What a plugin registered at `init` (the WIT `contributions`) as the contributions of the
//! dock points (`patina-docks`). The plugin names its ids without Patina's prefix; every id that
//! is global gets `plugin.<id>.` here. Texts stay message ids of the plugin's own l10n.
//!
//! Lossy where the WIT has more than the dock points: a counter shows its value as text.

use patina_commands::{ArgKind, ArgSpec, ArgValue, Args, Binding, Chord, Command, Source};
use patina_docks::{
    Bar, BarItem, Contributions, HoverCard, ItemContent, Line, MarkPattern, MarkRule, MarkStyle,
    MenuGroup, MenuItem, PaneType, SidebarView, Underline,
};
use patina_ids::{CommandId, DockId, ModuleId, MsgRef, PaneKind, PluginId, Right, ViewId};
use patina_plugin_host::wit::patina::plugin::types as wit;
use patina_settings::{Choice, Item, Kind, Section, Value};
use patina_when::When;

/// The module id of a plugin in the registry.
pub fn module_of(id: &PluginId) -> ModuleId {
    ModuleId(format!("plugin.{}", id.0))
}

/// The global id of something a plugin named locally.
pub fn global(id: &PluginId, local: &str) -> String {
    format!("plugin.{}.{local}", id.0)
}

/// The local id of a global one of this plugin.
pub fn local<'a>(id: &PluginId, global_id: &'a str) -> Option<&'a str> {
    global_id
        .strip_prefix("plugin.")?
        .strip_prefix(id.0.as_str())?
        .strip_prefix('.')
}

fn when(text: &str) -> Result<When, String> {
    When::parse(text).map_err(|e| format!("`{text}`: {}", e.0))
}

fn msg(text: &str) -> MsgRef {
    MsgRef::new(text)
}

/// The colour token of a WIT colour; `default` is no colour of its own.
pub fn color_name(color: wit::Color) -> Option<&'static str> {
    Some(match color {
        wit::Color::Default => return None,
        wit::Color::Dim => "text_muted",
        wit::Color::Accent => "accent",
        wit::Color::Success => "success",
        wit::Color::Warning => "orange",
        wit::Color::Danger => "red",
        wit::Color::Info => "info",
        wit::Color::Yellow => "yellow",
        wit::Color::Orange => "orange",
        wit::Color::Purple => "purple",
    })
}

/// The name of a WIT colour as the plugin API writes it (the colours of a counter).
fn api_color(color: wit::Color) -> &'static str {
    match color {
        wit::Color::Default => "default",
        wit::Color::Dim => "dim",
        wit::Color::Accent => "accent",
        wit::Color::Success => "success",
        wit::Color::Warning => "warning",
        wit::Color::Danger => "danger",
        wit::Color::Info => "info",
        wit::Color::Yellow => "yellow",
        wit::Color::Orange => "orange",
        wit::Color::Purple => "purple",
    }
}

fn token(color: wit::Color) -> String {
    color_name(color).unwrap_or("text").to_owned()
}

fn bar(b: wit::Bar) -> Bar {
    match b {
        wit::Bar::PaneHeader => Bar::PaneHeader,
        wit::Bar::PaneFooter => Bar::PaneFooter,
        wit::Bar::TopBar => Bar::TopBar,
        wit::Bar::StatusBar => Bar::StatusBar,
    }
}

fn underline(u: wit::Underline) -> Underline {
    match u {
        wit::Underline::None => Underline::None,
        wit::Underline::Solid => Underline::Solid,
        wit::Underline::Dotted => Underline::Dotted,
        wit::Underline::Dashed => Underline::Dashed,
        wit::Underline::Wavy => Underline::Wavy,
    }
}

fn menu_group(g: wit::MenuGroup) -> MenuGroup {
    match g {
        wit::MenuGroup::Selection => MenuGroup::Selection,
        wit::MenuGroup::Pane => MenuGroup::Pane,
        wit::MenuGroup::Link | wit::MenuGroup::Other => MenuGroup::Other,
    }
}

fn setting_value(v: &wit::Value) -> Value {
    match v {
        wit::Value::Flag(b) => Value::Bool(*b),
        wit::Value::Integer(n) => Value::Int(*n),
        wit::Value::Number(n) => Value::Float(*n),
        wit::Value::Text(t) => Value::Text(t.clone()),
    }
}

fn setting_kind(plugin: &str, k: &wit::SettingKind) -> Kind {
    match k {
        wit::SettingKind::Flag => Kind::Bool,
        wit::SettingKind::Integer((min, max, step)) => Kind::Int {
            min: *min,
            max: *max,
            step: *step,
        },
        wit::SettingKind::Number((min, max, step)) => Kind::Float {
            min: *min,
            max: *max,
            step: *step,
        },
        wit::SettingKind::Text(t) => Kind::Text {
            secret: t.secret,
            multiline: t.multiline,
        },
        wit::SettingKind::Choice(list) => Kind::Choice(
            list.iter()
                .map(|c| {
                    let choice = Choice::new(&c.value, &format!("{plugin}.{}", c.label));
                    match c.color {
                        Some(color) => choice.coloured(api_color(color)),
                        None => choice,
                    }
                })
                .collect(),
        ),
        wit::SettingKind::Color => Kind::Color,
    }
}

/// The dock contributions of what the plugin registered.
/// The counter items of `c` with the number and colour they start at, by their channel (the
/// global id of the item). A start that is not a number a counter shows is left out.
pub fn counters(
    id: &PluginId,
    c: &wit::Contributions,
) -> Vec<(String, crate::plugin::counter::Reading)> {
    c.bar_items
        .iter()
        .flat_map(|b| match &b.content {
            wit::ItemContent::Counter(counter) => vec![(
                global(id, &b.id),
                crate::plugin::counter::Reading {
                    value: counter.value,
                    color: api_color(counter.color),
                },
            )],
            // One reading for each of the counters of an item: `channel#index`.
            wit::ItemContent::Counters(list) => list
                .iter()
                .enumerate()
                .map(|(i, counter)| {
                    (
                        crate::plugin::counter::slot(&global(id, &b.id), i),
                        crate::plugin::counter::Reading {
                            value: counter.value,
                            color: api_color(counter.color),
                        },
                    )
                })
                .collect(),
            _ => Vec::new(),
        })
        .collect()
}

pub fn contributions(
    id: &PluginId,
    c: &wit::Contributions,
    manifest: &crate::plugin::manifest::Manifest,
) -> Result<Contributions, String> {
    use crate::plugin::manifest::SettingKind as Declared;
    let owner = module_of(id);
    let mut out = Contributions::default();
    for v in &c.views {
        out.views.push(SidebarView {
            id: ViewId(global(id, &v.id)),
            title: msg(&v.title),
            icon: v.icon.clone(),
            default_dock: match v.default_dock {
                wit::DockSide::Left => DockId::LEFT,
                wit::DockSide::Right => DockId::RIGHT,
            },
            min_width: f32::from(v.min_width),
        });
    }
    for t in &c.pane_types {
        out.pane_types.push(PaneType {
            kind: PaneKind(global(id, &t.kind)),
            title: msg(&t.title),
            embeds_terminal: t.embeds_terminal,
            opens_with: t.opens_with.as_deref().map(|c| CommandId(global(id, c))),
        });
    }
    for b in &c.bar_items {
        let content = match &b.content {
            wit::ItemContent::Text(t) => ItemContent::Text(msg(t)),
            wit::ItemContent::Badge(badge) => ItemContent::Badge {
                text: msg(&badge.text),
                color: token(badge.color),
            },
            wit::ItemContent::Button(btn) => ItemContent::Button {
                label: msg(&btn.label),
                command: CommandId(global(id, &btn.command)),
            },
            wit::ItemContent::Counter(counter) => ItemContent::Counter {
                label: msg(&counter.label),
                channel: global(id, &b.id),
            },
            wit::ItemContent::Counters(list) => ItemContent::Counters {
                labels: list.iter().map(|c| msg(&c.label)).collect(),
                channel: global(id, &b.id),
            },
            wit::ItemContent::View(v) => ItemContent::View(ViewId(global(id, v))),
        };
        let item = BarItem {
            id: b.id.clone(),
            bar: bar(b.bar),
            title: msg(&b.title),
            applies: when(&b.applies)?,
            default_on: b.default_on,
            order: b.order,
            content,
        };
        match item.bar {
            Bar::PaneHeader => out.header_items.push(item),
            Bar::PaneFooter => out.footer_items.push(item),
            Bar::TopBar => out.top_items.push(item),
            Bar::StatusBar => out.status_items.push(item),
        }
    }
    for m in &c.marks {
        out.marks.push(MarkRule {
            id: m.id.clone(),
            pattern: MarkPattern::new(&m.pattern).map_err(|e| format!("mark {}: {e}", m.id))?,
            style: MarkStyle {
                color: color_name(m.style.color).map(str::to_owned),
                fill: m
                    .style
                    .background
                    .then(|| color_name(m.style.color).map(str::to_owned))
                    .flatten(),
                underline: underline(m.style.underline),
            },
            hover: m.hover.clone(),
            applies: when(&m.applies)?,
        });
    }
    for h in &c.hovers {
        out.hovers.push(HoverCard {
            id: h.id.clone(),
            title: msg(&h.title),
            body: h
                .body
                .iter()
                .map(|t| Line {
                    text: msg(t),
                    color: None,
                })
                .collect(),
            buttons: h
                .buttons
                .iter()
                .map(|b| {
                    // A declared card is static: arguments belong to the card a plugin builds at
                    // run time (`hover`).
                    if b.args.is_empty() {
                        Ok((msg(&b.label), CommandId(global(id, &b.command))))
                    } else {
                        Err(format!(
                            "hover card {}: a declared card's button has no arguments; build the card in `hover`",
                            h.id
                        ))
                    }
                })
                .collect::<Result<_, String>>()?,
        });
    }
    for m in &c.menu {
        out.menu.push(MenuItem {
            id: m.id.clone(),
            title: msg(&m.title),
            command: CommandId(global(id, &m.command)),
            applies: when(&m.applies)?,
            group: menu_group(m.group),
        });
    }
    for cmd in &c.commands {
        let args = cmd
            .args
            .iter()
            .map(|a| ArgSpec {
                name: a.name.clone(),
                title: msg(&a.name),
                kind: match a.kind {
                    wit::ArgKind::Text => ArgKind::Text { max_len: 1024 },
                    wit::ArgKind::Number => ArgKind::Number {
                        min: -1e15,
                        max: 1e15,
                        integer: false,
                    },
                    wit::ArgKind::Host => ArgKind::Host,
                    wit::ArgKind::Choice => ArgKind::Choice(a.choices.clone()),
                },
                required: true,
            })
            .collect();
        out.commands.push(Command {
            id: CommandId(global(id, &cmd.id)),
            owner: owner.clone(),
            title: msg(&cmd.title),
            category: "plugin",
            args,
            when: when(&cmd.applies)?,
            right: cmd.right.as_deref().map(|r| Right(r.to_owned())),
            repeats: false,
        });
    }
    for b in &c.bindings {
        let chord = Chord::parse(&b.chord).map_err(|e| format!("chord {}: {e}", b.chord))?;
        let args: Vec<(String, ArgValue)> = b
            .args
            .iter()
            .map(|(k, v)| (k.clone(), ArgValue::Text(v.clone())))
            .collect();
        out.bindings.push(
            Binding::new(chord, CommandId(global(id, &b.command)), Source::Default)
                .with_when(when(&b.applies)?)
                .with_args(Args::try_from(args).map_err(|e| format!("binding: {e}"))?),
        );
    }
    for (order, s) in c.settings.iter().enumerate() {
        // The texts of the settings page of all plugins live in one catalogue: their ids are
        // qualified with the plugin so that two plugins never share one.
        let mut section = Section::new(
            &global(id, &s.id),
            owner.as_str(),
            &format!("{}.{}", id.0, s.title),
            u32::try_from(order).unwrap_or(u32::MAX),
        );
        for i in &s.settings {
            // A button and a tree are registered as text; the manifest knows what they are.
            let declared = manifest
                .settings
                .iter()
                .flat_map(|s| &s.items)
                .find(|d| d.key == i.key)
                .map(|d| &d.kind);
            let kind = match declared {
                Some(Declared::Button { label, .. }) => Kind::Button(
                    label
                        .as_ref()
                        .map(|l| MsgRef::new(&format!("{}.{l}", id.0))),
                ),
                Some(Declared::Tree) => Kind::Tree,
                _ => setting_kind(&id.0, &i.kind),
            };
            let mut item = Item::new(
                &global(id, &i.key),
                &format!("{}.{}", id.0, i.title),
                kind,
                setting_value(&i.default),
            );
            if let Some(h) = &i.help {
                item = item.help(&format!("{}.{h}", id.0));
            }
            item.when = when(&i.applies)?;
            item.restart = i.restart;
            section = section.item(item);
        }
        out.settings.push(section);
    }
    Ok(out)
}
