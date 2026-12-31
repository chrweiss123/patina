// SPDX-License-Identifier: GPL-3.0-or-later
//! The section "AI agent" of the "AI assistant" page of the settings dialog: where the agent's
//! read commands run, and which plugins' data it may read (`[agent]` in `config.toml`; see
//! `docs/ai-agent.md`). What the agent may do is chosen in its panel, never here.

use iced::Element;

use crate::config::Settings;
use crate::i18n::tr;
use crate::modules::ai::rights::{ExecPlace, KeepHistory};
use crate::settings_pages::{button_of, muted, section, segmented_of, setting};
use crate::settings_plugins::State as Plugins;
use crate::settings_ui::{Change, Message};
use crate::theme::{dim, ButtonKind};

/// The "AI agent" section.
pub fn view<'a>(plugins: &'a Plugins, settings: &'a Settings) -> Element<'a, Message> {
    let places = [ExecPlace::Channel, ExecPlace::Pane]
        .into_iter()
        .map(|place| (place, place_title(place).to_owned()))
        .collect::<Vec<_>>();
    let mut rows = vec![setting(
        tr("Where the agent runs read commands").to_owned(),
        Some(
            tr("Beside the pane: commands that only read run as a separate process on this computer or over the pane's shared ssh connection, and the pane is not touched. In the pane: every command is typed there, where you see it. Commands that change something are always typed into the pane, after your approval.")
                .to_owned(),
        ),
        segmented_of(places, settings.agent.place, |place| {
            Message::Set(Change::AgentPlace(place))
        }),
    )];
    let keeps = KeepHistory::ALL
        .into_iter()
        .map(|keep| (keep, keep_title(keep).to_owned()))
        .collect::<Vec<_>>();
    rows.push(setting(
        tr("Keep the conversation of an ended session").to_owned(),
        Some(
            tr("A session ends when the last pane it reaches closes or Patina quits. Never: the conversation is dropped. Ask: you decide whether it goes into the open case file. Always: it goes there at once (as a redacted transcript, only while a case file is open). Only the log stays in every case.")
                .to_owned(),
        ),
        segmented_of(keeps, settings.agent.keep_history, |keep| {
            Message::Set(Change::AgentKeepHistory(keep))
        }),
    ));
    let listed = |name: &str| settings.agent.plugins.iter().any(|id| id == name);
    let control: Element<'a, Message> = if plugins.rows.is_empty() {
        muted(tr("No plugins installed.").to_owned())
    } else {
        iced::widget::Row::with_children(plugins.rows.iter().map(|plugin| {
            let on = listed(&plugin.name);
            button_of(
                &plugin.title,
                if on {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Secondary
                },
                Some(Message::Set(Change::AgentPlugin(plugin.name.clone(), !on))),
            )
        }))
        .spacing(dim::space_xs())
        .wrap()
        .into()
    };
    rows.push(setting(
        tr("Plugins whose data the agent may read").to_owned(),
        Some(
            tr("A plugin on this list may publish data under a name that starts with ai. for the agent; nothing else of a plugin reaches it.")
                .to_owned(),
        ),
        control,
    ));
    section(Some(tr("AI agent")), rows)
}

fn place_title(place: ExecPlace) -> &'static str {
    match place {
        ExecPlace::Channel => tr("Beside the pane (invisible)"),
        ExecPlace::Pane => tr("In the pane (visible)"),
    }
}

fn keep_title(keep: KeepHistory) -> &'static str {
    match keep {
        KeepHistory::Off => tr("Never"),
        KeepHistory::Ask => tr("Ask"),
        KeepHistory::Case => tr("Always, into the case file"),
    }
}
