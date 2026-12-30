// SPDX-License-Identifier: GPL-3.0-or-later
//! The classification part of Settings → Security & privacy → Privacy: levels (their names,
//! the levels of the providers, hosts, broadcast groups and workspaces) and redaction before
//! sending (see `ai/levels.rs`). What the system policy holds is shown locked.
//!
//! Every change builds the new `levels::Settings` and hands it to the application, which keeps
//! and saves it (`ai-levels.toml`). A pane's level is set from the pane's context menu ("AI level
//! for this pane…") and lasts until Patina ends.

use iced::widget::{column, row};
use iced::{Element, Length};

use crate::modules::ai::levels::{self, Kind, Settings};
use crate::modules::ai::provider::Provider;
use crate::evidence::redact::Category;
use crate::i18n::{fill, tr};
use crate::policy::AiPolicy;
use crate::settings_pages::{
    button_of, choice_pick, error_hint, field, locked_switch, locked_tick, muted, policy_hint,
    section, setting, switch_with, tick,
};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind};

const NAMES_FIELD: &str = "ai-level-names";
const HOST_FIELD: &str = "ai-level-host";
const PICK_WIDTH: f32 = 220.0;
const FIELD_WIDTH: f32 = 300.0;

/// What the application shows of the classification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Data {
    pub settings: Settings,
    /// The `[ai]` keys of the system policy.
    pub policy: AiPolicy,
    /// The names of the workspaces and of the saved broadcast selections.
    pub workspaces: Vec<String>,
    pub groups: Vec<String>,
}

impl Default for Data {
    fn default() -> Self {
        Data {
            settings: Settings::default(),
            policy: AiPolicy::unrestricted(),
            workspaces: Vec::new(),
            groups: Vec::new(),
        }
    }
}

impl Data {
    /// The level names that count (the policy's over the user's).
    fn names(&self) -> &[String] {
        self.policy
            .level_names
            .as_deref()
            .unwrap_or(&self.settings.names)
    }

    fn levels_on(&self) -> bool {
        self.policy.levels.unwrap_or(self.settings.on)
    }

    fn redact_on(&self) -> bool {
        self.policy.redact.unwrap_or(self.settings.redact)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    On(bool),
    /// The level names typed (comma-separated, lowest first).
    NamesText(String),
    ApplyNames,
    /// The level of a provider, host, group or workspace: a position among the names (`None`:
    /// no level).
    Level(Kind, String, Option<usize>),
    HostText(String),
    HostLevel(Option<usize>),
    AddHost,
    Redact(bool),
    Category(Category, bool),
}

/// What is being typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Form {
    /// The level names being edited (`None`: the field shows the names as they are).
    pub names: Option<String>,
    pub host: String,
    pub host_level: Option<usize>,
    pub error: Option<String>,
}

impl Form {
    /// The settings after `msg`, if it changes them.
    pub fn update(&mut self, msg: Msg, data: &Data) -> Option<Settings> {
        let mut settings = data.settings.clone();
        let names = data.names();
        let name = |rank: Option<usize>| rank.and_then(|rank| names.get(rank)).cloned();
        self.error = None;
        match msg {
            Msg::On(on) => settings.on = on,
            Msg::NamesText(text) => {
                self.names = Some(text);
                return None;
            }
            Msg::ApplyNames => {
                let typed: Vec<String> = self
                    .names
                    .as_deref()?
                    .split(',')
                    .map(str::to_owned)
                    .collect();
                match levels::clean_names(&typed) {
                    Some(names) => {
                        settings.names = names;
                        self.names = None;
                    }
                    None => {
                        self.error = Some(fill(
                            tr("Give {min} to {max} different names, separated by commas, lowest first."),
                            &[
                                ("min", &levels::MIN_LEVELS.to_string()),
                                ("max", &levels::MAX_LEVELS.to_string()),
                            ],
                        ));
                        return None;
                    }
                }
            }
            Msg::Level(kind, thing, rank) => {
                settings.set(kind, &thing, name(rank).as_deref());
            }
            Msg::HostText(text) => {
                self.host = text;
                return None;
            }
            Msg::HostLevel(rank) => {
                self.host_level = rank;
                return None;
            }
            Msg::AddHost => {
                let level = name(self.host_level);
                let host = Kind::Host.clean(self.host.trim());
                match (host, level) {
                    (Some(host), Some(level)) if settings.set(Kind::Host, &host, Some(&level)) => {
                        self.host.clear();
                    }
                    (None, _) => {
                        self.error = Some(tr("Enter a valid host name.").to_owned());
                        return None;
                    }
                    (_, None) => {
                        self.error = Some(tr("Choose a level for the host.").to_owned());
                        return None;
                    }
                    _ => return None,
                }
            }
            Msg::Redact(on) => settings.redact = on,
            Msg::Category(category, on) => {
                settings.categories = crate::modules::presentation::settings::ticked(
                    std::mem::take(&mut settings.categories),
                    category,
                    on,
                );
            }
        }
        (settings != data.settings).then_some(settings)
    }
}

fn msg(msg: Msg) -> Message {
    Message::Ai(crate::modules::ai::settings::Msg::Levels(msg))
}

/// A choice of the level of `thing`: none, or one of the names.
fn level_pick<'a>(data: &Data, kind: Kind, thing: &str, none: String) -> Element<'a, Message> {
    let names = data.names();
    let mut options = vec![(None, none)];
    options.extend(names.iter().cloned().enumerate().map(|(i, n)| (Some(i), n)));
    let current = data.settings.level(kind, thing).and_then(|level| {
        names
            .iter()
            .position(|n| crate::cleantext::same_name(n, level))
    });
    let thing = thing.to_owned();
    choice_pick(
        options,
        current,
        move |rank| msg(Msg::Level(kind, thing.clone(), rank)),
        PICK_WIDTH,
    )
}

/// The sections "Classification levels" and "Redaction".
pub fn sections<'a>(
    data: &'a Data,
    providers: &'a [Provider],
    form: &'a Form,
) -> Vec<Element<'a, Message>> {
    vec![
        levels_section(data, providers, form),
        redaction_section(data),
    ]
}

fn levels_section<'a>(
    data: &'a Data,
    providers: &'a [Provider],
    form: &'a Form,
) -> Element<'a, Message> {
    let on = data.levels_on();
    let switch = match data.policy.levels {
        Some(held) => locked_switch(held),
        None => switch_with(on, |on| msg(Msg::On(on))),
    };
    let hint = if data.policy.levels.is_some() {
        policy_hint()
    } else {
        tr("Each provider only gets data up to its own level. Data without a level counts as the highest.").to_owned()
    };
    let mut rows = vec![setting(
        tr("Use classification levels").to_owned(),
        Some(hint),
        switch,
    )];
    if !on {
        return section(Some(tr("Classification levels")), rows);
    }
    let names = data.names();
    let highest = names.last().cloned().unwrap_or_default();
    let lowest = names.first().cloned().unwrap_or_default();
    // The names.
    let names_control: Element<'a, Message> = if data.policy.level_names.is_some() {
        muted(names.join(", "))
    } else {
        let shown = form.names.clone().unwrap_or_else(|| names.join(", "));
        row![
            field(
                NAMES_FIELD,
                "public, internal, confidential, secret",
                &shown,
                |text| msg(Msg::NamesText(text)),
                Length::Fixed(dim::scaled(FIELD_WIDTH)),
            ),
            button_of(
                tr("Apply"),
                ButtonKind::Secondary,
                form.names.is_some().then(|| msg(Msg::ApplyNames)),
            ),
        ]
        .spacing(dim::space_s())
        .align_y(iced::Alignment::Center)
        .into()
    };
    let names_hint = if data.policy.level_names.is_some() {
        policy_hint()
    } else {
        tr("Lowest first. Levels are given by name: a level renamed here counts as unclassified.")
            .to_owned()
    };
    rows.push(setting(
        tr("Level names").to_owned(),
        Some(names_hint),
        names_control,
    ));
    if let Some(error) = &form.error {
        rows.push(error_hint(error.clone()));
    }
    rows.push(muted(fill(
        tr("Unclassified data counts as “{highest}” and only goes to a provider of that level. A provider without a level only gets “{lowest}” data."),
        &[("highest", &highest), ("lowest", &lowest)],
    )));
    // Providers.
    let provider_none = fill(tr("No level (only “{lowest}”)"), &[("lowest", &lowest)]);
    for provider in providers {
        rows.push(setting(
            provider.label(),
            Some(tr("Provider").to_owned()),
            level_pick(data, Kind::Provider, &provider.id, provider_none.clone()),
        ));
    }
    let unclassified = tr("Unclassified").to_owned();
    // Hosts.
    for (host, _) in data.settings.of(Kind::Host) {
        rows.push(setting(
            host.to_owned(),
            Some(tr("Host").to_owned()),
            level_pick(data, Kind::Host, host, tr("Remove").to_owned()),
        ));
    }
    let mut host_options = vec![(None, tr("Level").to_owned())];
    host_options.extend(names.iter().cloned().enumerate().map(|(i, n)| (Some(i), n)));
    rows.push(
        row![
            field(
                HOST_FIELD,
                tr("Host name, e.g. db1.example.com"),
                &form.host,
                |text| msg(Msg::HostText(text)),
                Length::Fixed(dim::scaled(FIELD_WIDTH)),
            ),
            choice_pick(
                host_options,
                form.host_level,
                |rank| msg(Msg::HostLevel(rank)),
                PICK_WIDTH
            ),
            button_of(
                tr("Add host level"),
                ButtonKind::Secondary,
                Some(msg(Msg::AddHost))
            ),
        ]
        .spacing(dim::space_s())
        .align_y(iced::Alignment::Center)
        .wrap()
        .into(),
    );
    // Broadcast groups and workspaces.
    for name in &data.groups {
        rows.push(setting(
            name.clone(),
            Some(tr("Broadcast group").to_owned()),
            level_pick(data, Kind::Group, name, unclassified.clone()),
        ));
    }
    for name in &data.workspaces {
        rows.push(setting(
            name.clone(),
            Some(tr("Workspace").to_owned()),
            level_pick(data, Kind::Workspace, name, unclassified.clone()),
        ));
    }
    rows.push(muted(
        tr("A pane gets its own level from its context menu, “AI level for this pane…”, until Patina ends. A pane counts as the highest level of its own, its host's, its broadcast groups' and the active workspace's.").to_owned(),
    ));
    section(
        Some(tr("Classification levels")),
        vec![column(rows).spacing(dim::space_xs()).into()],
    )
}

fn redaction_section<'a>(data: &'a Data) -> Element<'a, Message> {
    let on = data.redact_on();
    let switch = match data.policy.redact {
        Some(held) => locked_switch(held),
        None => switch_with(on, |on| msg(Msg::Redact(on))),
    };
    let hint = if data.policy.redact.is_some() {
        policy_hint()
    } else {
        tr("Replaces what is found in every text before it is sent, as the evidence log does (e.g. [IP-1]). The chat says how many places.").to_owned()
    };
    let mut rows = vec![setting(
        tr("Redact before sending").to_owned(),
        Some(hint),
        switch,
    )];
    if on {
        let mut ticks = column![].spacing(dim::space_xxs());
        match &data.policy.redact_categories {
            Some(held) => {
                for category in held {
                    ticks = ticks.push(locked_tick(tr(category.label())));
                }
                ticks = ticks.push(muted(policy_hint()));
            }
            None => {
                for category in Category::ALL {
                    let ticked = data.settings.categories.contains(&category);
                    ticks = ticks.push(tick(tr(category.label()), ticked, move |on| {
                        msg(Msg::Category(category, on))
                    }));
                }
                ticks = ticks.push(muted(
                    tr("Own patterns are those of the evidence log.").to_owned(),
                ));
            }
        }
        rows.push(ticks.into());
    }
    section(Some(tr("Redaction")), rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> Data {
        Data {
            settings: Settings {
                on: true,
                ..Settings::default()
            },
            workspaces: vec!["Ops".into()],
            groups: vec!["DNS live".into()],
            ..Data::default()
        }
    }

    #[test]
    fn levels_are_given_by_name_and_names_are_checked() {
        let data = data();
        let mut form = Form::default();
        let changed = form
            .update(Msg::Level(Kind::Workspace, "Ops".into(), Some(2)), &data)
            .expect("changed");
        assert_eq!(changed.level(Kind::Workspace, "ops"), Some("confidential"));
        let data = Data {
            settings: changed,
            ..data
        };
        let back = form
            .update(Msg::Level(Kind::Workspace, "Ops".into(), None), &data)
            .unwrap();
        assert_eq!(back.level(Kind::Workspace, "Ops"), None);
        // Names: typed, then applied; bad ones say why and change nothing.
        assert_eq!(form.update(Msg::NamesText("low".into()), &data), None);
        assert_eq!(form.update(Msg::ApplyNames, &data), None);
        assert!(form.error.is_some());
        form.update(Msg::NamesText(" low , high ".into()), &data);
        let renamed = form.update(Msg::ApplyNames, &data).unwrap();
        assert_eq!(renamed.names, ["low", "high"]);
        assert_eq!(form.names, None);
        // A host needs a name and a level.
        form.update(Msg::HostText("root@DB1.example.com".into()), &data);
        assert_eq!(form.update(Msg::AddHost, &data), None);
        form.update(Msg::HostLevel(Some(3)), &data);
        let added = form.update(Msg::AddHost, &data).unwrap();
        assert_eq!(added.level(Kind::Host, "db1.example.com"), Some("secret"));
        assert!(form.host.is_empty());
        form.update(Msg::HostText("-x".into()), &data);
        assert_eq!(form.update(Msg::AddHost, &data), None);
        assert!(form.error.is_some());
    }

    #[test]
    fn what_the_policy_holds_counts_and_the_page_builds() {
        let mut data = data();
        data.policy.levels = Some(false);
        data.policy.redact = Some(true);
        data.policy.redact_categories = Some(vec![Category::Ip]);
        assert!(!data.levels_on() && data.redact_on());
        data.policy.levels = Some(true);
        data.policy.level_names = Some(vec!["a".into(), "b".into()]);
        assert_eq!(data.names(), ["a", "b"]);
        let mut form = Form::default();
        let set = form
            .update(Msg::Level(Kind::Group, "DNS live".into(), Some(1)), &data)
            .unwrap();
        assert_eq!(set.level(Kind::Group, "dns live"), Some("b"));
        let provider = Provider {
            id: "p1".into(),
            name: "Here".into(),
            kind: crate::modules::ai::provider::Kind::Ollama,
            url: "http://localhost:11434".into(),
            model: "m".into(),
            approved: None,
        };
        let providers = [provider];
        drop(sections(&data, &providers, &form));
        data.policy = AiPolicy::unrestricted();
        drop(sections(&data, &providers, &form));
    }
}
