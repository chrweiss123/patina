// SPDX-License-Identifier: GPL-3.0-or-later
//! What `init` registers must be what plugin.toml declares. The user decided about the rights
//! on the strength of the manifest (and the settings pages and dock points are shown from it
//! before the plugin ever runs), so a plugin that registers more, less or something else than it
//! declared is refused as a whole.
//!
//! The ids are those of the plugin, without Patina's `plugin.<id>.` prefix. Rights are not
//! checked here: `Gated::register` asks the rights gate for each kind, and the manifest's rights
//! are checked against its `[docks]` when it is read.

use std::collections::BTreeSet;

use patina_plugin_host::wit::patina::plugin::types::{
    Bar, Choice, Color, Contributions, Setting, SettingKind as WitKind, SettingText,
    SettingsSection, Value,
};

use super::manifest::{right_known, Manifest, SettingKind, SettingValue, SettingsSection as Sec};

/// The settings pages of the manifest as `init` has to register them.
pub fn declared_settings(m: &Manifest) -> Vec<SettingsSection> {
    m.settings.iter().map(section).collect()
}

/// The colour a choice names (a design token; the manifest only allows the names of
/// `CHOICE_COLORS`).
fn wit_color(name: &str) -> Option<Color> {
    Some(match name {
        "accent" => Color::Accent,
        "success" => Color::Success,
        "warning" => Color::Warning,
        "danger" => Color::Danger,
        "info" => Color::Info,
        "purple" => Color::Purple,
        _ => return None,
    })
}

fn section(s: &Sec) -> SettingsSection {
    SettingsSection {
        id: s.id.clone(),
        title: s.title.clone(),
        settings: s
            .items
            .iter()
            .map(|i| Setting {
                key: i.key.clone(),
                title: i.title.clone(),
                help: i.help.clone(),
                kind: match &i.kind {
                    SettingKind::Flag => WitKind::Flag,
                    SettingKind::Integer { min, max, step } => {
                        WitKind::Integer((*min, *max, *step))
                    }
                    SettingKind::Number { min, max, step } => WitKind::Number((*min, *max, *step)),
                    SettingKind::Text { secret, multiline } => WitKind::Text(SettingText {
                        secret: *secret,
                        multiline: *multiline,
                    }),
                    SettingKind::Choice(list) => WitKind::Choice(
                        list.iter()
                            .map(|(value, label, color)| Choice {
                                value: value.clone(),
                                label: label.clone(),
                                color: color.as_deref().and_then(wit_color),
                            })
                            .collect(),
                    ),
                    SettingKind::Color => WitKind::Color,
                    // Registered as plain text: the manifest alone knows the schema, and the
                    // value is checked against it whoever sets it (`values::check`).
                    SettingKind::NetTarget(_) | SettingKind::Button { .. } | SettingKind::Tree => {
                        WitKind::Text(SettingText {
                            secret: false,
                            multiline: false,
                        })
                    }
                },
                default: match &i.default {
                    SettingValue::Flag(b) => Value::Flag(*b),
                    SettingValue::Integer(n) => Value::Integer(*n),
                    SettingValue::Number(n) => Value::Number(*n),
                    SettingValue::Text(t) => Value::Text(t.clone()),
                },
                applies: i.applies.clone(),
                restart: i.restart,
            })
            .collect(),
    }
}

/// Compares the registered ids of one dock point with the declared ones.
fn same(point: &str, registered: &[&str], declared: &[String], problems: &mut Vec<String>) {
    let mut seen = BTreeSet::new();
    for id in registered {
        if !seen.insert(*id) {
            problems.push(format!("init registers the {point} \"{id}\" twice"));
        }
    }
    for id in seen.iter().filter(|id| !declared.iter().any(|d| d == **id)) {
        problems.push(format!(
            "init registers the {point} \"{id}\", which plugin.toml [docks] does not declare"
        ));
    }
    for id in declared.iter().filter(|d| !seen.contains(d.as_str())) {
        problems.push(format!(
            "plugin.toml [docks] declares the {point} \"{id}\", which init did not register"
        ));
    }
}

/// Checks `c` (what `init` passed to `docks.register`) against the manifest. All differences are
/// returned, one line each.
pub fn check_registration(m: &Manifest, c: &Contributions) -> Result<(), Vec<String>> {
    let mut p: Vec<String> = Vec::new();
    let d = &m.docks;
    same(
        "sidebar view",
        &c.views.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
        &d.sidebar,
        &mut p,
    );
    same(
        "pane type",
        &c.pane_types
            .iter()
            .map(|v| v.kind.as_str())
            .collect::<Vec<_>>(),
        &d.pane,
        &mut p,
    );
    let bar = |b: Bar| -> Vec<&str> {
        c.bar_items
            .iter()
            .filter(|i| i.bar == b)
            .map(|i| i.id.as_str())
            .collect()
    };
    same(
        "pane header item",
        &bar(Bar::PaneHeader),
        &d.pane_header,
        &mut p,
    );
    same(
        "pane footer item",
        &bar(Bar::PaneFooter),
        &d.pane_footer,
        &mut p,
    );
    same("top bar item", &bar(Bar::TopBar), &d.topbar, &mut p);
    same(
        "status bar item",
        &bar(Bar::StatusBar),
        &d.statusbar,
        &mut p,
    );
    same(
        "mark",
        &c.marks.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
        &d.mark,
        &mut p,
    );
    same(
        "hover card",
        &c.hovers.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
        &d.hover,
        &mut p,
    );
    same(
        "menu item",
        &c.menu.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
        &d.menu,
        &mut p,
    );
    same(
        "command",
        &c.commands.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
        &d.command,
        &mut p,
    );

    // What the contributions name must exist among them.
    let command = |id: &str| d.command.iter().any(|k| k == id);
    for b in &c.bindings {
        if !command(&b.command) {
            p.push(format!(
                "the shortcut \"{}\" runs \"{}\", which is not a command of this plugin",
                b.chord, b.command
            ));
        }
    }
    for t in &c.pane_types {
        if let Some(open) = &t.opens_with {
            if !command(open) {
                p.push(format!("the pane type \"{}\" is opened by \"{open}\", which is not a command of this plugin", t.kind));
            }
        }
    }
    for k in &c.marks {
        if let Some(h) = &k.hover {
            if !d.hover.iter().any(|x| x == h) {
                p.push(format!("the mark \"{}\" shows the hover card \"{h}\", which this plugin does not declare", k.id));
            }
        }
    }
    for k in &c.commands {
        if let Some(r) = &k.right {
            if !right_known(r) {
                p.push(format!(
                    "the command \"{}\" needs the right \"{r}\", which does not exist",
                    k.id
                ));
            }
        }
    }

    // The settings pages: exactly the manifest's.
    let mut want = declared_settings(m);
    let mut have = c.settings.clone();
    for list in [&mut want, &mut have] {
        list.sort_by(|a, b| a.id.cmp(&b.id));
        for s in list.iter_mut() {
            s.settings.sort_by(|a, b| a.key.cmp(&b.key));
        }
    }
    let have_ids: Vec<&str> = have.iter().map(|s| s.id.as_str()).collect();
    let want_ids: Vec<&str> = want.iter().map(|s| s.id.as_str()).collect();
    if have_ids != want_ids {
        p.push(format!(
            "init registers the settings pages [{}] but plugin.toml defines [{}]",
            have_ids.join(", "),
            want_ids.join(", ")
        ));
    } else {
        for (h, w) in have.iter().zip(&want) {
            if h != w {
                p.push(format!("the settings page \"{}\" that init registers is not the one plugin.toml defines (titles, keys, kinds, bounds and defaults must be the same)", w.id));
            }
        }
    }
    if p.is_empty() {
        Ok(())
    } else {
        Err(p)
    }
}

#[cfg(test)]
mod tests;
