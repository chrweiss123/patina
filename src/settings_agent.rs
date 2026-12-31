// SPDX-License-Identifier: GPL-3.0-or-later
//! The cards of the AI agent on the "AI assistant" page of the settings dialog: what it may do
//! (the rights, with what the policy fixes), where its read commands run, its reach and event
//! hints, and which plugins' data it may read (`[agent]` in `config.toml`; see
//! `docs/ai-agent.md`). The level of rights a window works with is chosen in the agent's panel,
//! never here; this page says what the levels are and whether autonomous mode is offered at all.
//!
//! The page is a confirm page (`PageMode::Confirm`): a change waits for "Apply".

use iced::widget::row;
use iced::{Alignment, Element};

use crate::config::Settings;
use crate::i18n::tr;
use crate::modules::ai::rights::{AgentReach, ExecPlace, Rights};
use crate::rights_app::{self, AgentCmd, AgentRun};
use crate::settings_pages::{
    button_of, locked_switch, muted, section, segmented_of, setting, setting_stacked, switch,
};
use crate::settings_plugins::State as Plugins;
use crate::settings_ui::{Change, Message};
use crate::theme::{dim, ButtonKind};
use crate::ui::{self, Access, Hue};

/// The cards, each with about how many rows it has (to even out the two columns).
pub fn sections<'a>(
    plugins: &'a Plugins,
    settings: &'a Settings,
) -> Vec<(f32, Element<'a, Message>)> {
    vec![
        (4.0, rights_card(settings)),
        (2.0, place_card(settings)),
        (3.0, reach_card(settings)),
        (2.0, plugins_card(plugins, settings)),
    ]
}

/// What the agent may do. The first rows are facts of the rights engine (fixed by Patina or by
/// the policy); the switch is the one choice here.
fn rights_card(settings: &Settings) -> Element<'_, Message> {
    let reads = rights_app::agent_run(Rights::Confirm, AgentCmd::Reads);
    let writes = rights_app::agent_run(
        Rights::Confirm,
        AgentCmd::Other {
            on_allow_list: false,
        },
    );
    // Reading is free and writing asks unless the policy changed them: then the row says so
    // and carries the lock.
    let (read_chip, read_fixed) = match reads {
        AgentRun::Alone => (ui::badge(tr("free"), Hue::Success), false),
        AgentRun::Dialog => (ui::access_chip(Access::Confirm), true),
        AgentRun::Refused => (ui::access_chip(Access::Blocked), true),
    };
    let (write_chip, write_fixed) = match writes {
        AgentRun::Dialog => (ui::access_chip(Access::Confirm), false),
        AgentRun::Alone => (ui::badge(tr("free"), Hue::Success), true),
        AgentRun::Refused => (ui::access_chip(Access::Blocked), true),
    };
    fn fixed(chip: Element<'_, Message>, by_policy: bool) -> Element<'_, Message> {
        if by_policy {
            locked_chip(chip)
        } else {
            chip
        }
    }
    let autonomous_closed = rights_app::agent_forbidden().contains(&Rights::Autonomous);
    let autonomous: Element<'_, Message> = if autonomous_closed {
        locked_switch(false)
    } else {
        switch(settings.agent.autonomous, Change::AgentAutonomous)
    };
    let rows = vec![
        setting(
            tr("Reading").to_owned(),
            Some(
                tr("Commands that only read (a parser decides, in doubt a command counts as writing) run without asking.")
                    .to_owned(),
            ),
            fixed(read_chip, read_fixed),
        ),
        setting(
            tr("Writing and changing").to_owned(),
            Some(
                tr("Every command that may change something asks first, in the approval card and then in a dialog.")
                    .to_owned(),
            ),
            fixed(write_chip, write_fixed),
        ),
        setting(
            tr("Credentials").to_owned(),
            Some(
                tr("A command that names a key, token, password file or Patina's own settings never runs, at no level.")
                    .to_owned(),
            ),
            locked_chip(ui::access_chip(Access::Blocked)),
        ),
        setting(
            tr("Offer autonomous mode").to_owned(),
            Some(
                if autonomous_closed {
                    tr("Set by the system policy.")
                } else {
                    tr("Autonomous mode runs every command without asking. Every window still asks with a warning first, it is never saved and live hosts keep asking. Off by default.")
                }
                .to_owned(),
            ),
            autonomous,
        ),
    ];
    section(Some(tr("What the AI agent may do")), rows)
}

fn place_card(settings: &Settings) -> Element<'_, Message> {
    let places = [ExecPlace::Channel, ExecPlace::Pane]
        .into_iter()
        .map(|place| (place, place_title(place).to_owned()))
        .collect::<Vec<_>>();
    section(
        Some(tr("Where commands run")),
        vec![setting_stacked(
            tr("Where the agent runs read commands").to_owned(),
            Some(
                tr("Beside the pane: commands that only read run as a separate process on this computer or over the pane's shared ssh connection, and the pane is not touched. In the pane: every command is typed there, where you see it. Commands that change something are always typed into the pane, after your approval.")
                    .to_owned(),
            ),
            segmented_of(places, settings.agent.place, |place| {
                Message::Set(Change::AgentPlace(place))
            }),
        )],
    )
}

fn reach_card(settings: &Settings) -> Element<'_, Message> {
    let reaches = [AgentReach::One, AgentReach::All]
        .into_iter()
        .map(|reach| {
            (
                reach,
                match reach {
                    AgentReach::One => tr("This pane"),
                    AgentReach::All => tr("All panes"),
                }
                .to_owned(),
            )
        })
        .collect::<Vec<_>>();
    section(
        Some(tr("Reach and hints")),
        vec![
            setting_stacked(
                tr("Panes the AI may read at the start").to_owned(),
                Some(
                    tr("Which panes a new run reads. You can change it before each run in the panel; \"Chosen panes\" is picked there. At most 8 panes.")
                        .to_owned(),
                ),
                segmented_of(reaches, settings.agent.reach, |reach| {
                    Message::Set(Change::AgentReach(reach))
                }),
            ),
            setting(
                tr("Event hints").to_owned(),
                Some(
                    tr("Short hints that a command finished, failed or printed something in a pane the AI reads. A hint holds no output, no command and no host name.")
                        .to_owned(),
                ),
                switch(settings.agent.hints, Change::AgentHints),
            ),
        ],
    )
}

fn plugins_card<'a>(plugins: &'a Plugins, settings: &'a Settings) -> Element<'a, Message> {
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
    section(
        Some(tr("Plugin data")),
        vec![setting_stacked(
            tr("Plugins whose data the agent may read").to_owned(),
            Some(
                tr("A plugin on this list may publish data under a name that starts with ai. for the agent; nothing else of a plugin reaches it.")
                    .to_owned(),
            ),
            control,
        )],
    )
}

/// A chip with the lock of the system policy before it.
fn locked_chip(chip: Element<'_, Message>) -> Element<'_, Message> {
    row![
        crate::tip::tip(
            ui::icon(ui::Name::Lock, 14.0, ui::tokens().c.muted),
            tr("Fixed: Patina or the system policy sets this."),
            crate::tip::Position::Bottom,
        ),
        chip,
    ]
    .spacing(ui::tokens().space.s)
    .align_y(Alignment::Center)
    .into()
}

fn place_title(place: ExecPlace) -> &'static str {
    match place {
        ExecPlace::Channel => tr("Beside the pane (invisible)"),
        ExecPlace::Pane => tr("In the pane (visible)"),
    }
}
