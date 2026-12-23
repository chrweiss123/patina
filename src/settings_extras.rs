// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Extras" page of the settings dialog: small conveniences, each with its own switch and
//! all off by default (see `extras.rs`). Switches apply at once; the field for the user's own
//! word separators after a pause in typing, when the page is left and when the dialog closes,
//! like the text fields of the other pages.

use std::time::Instant;

use iced::widget::{container, text};
use iced::{Element, Length, Subscription};

use crate::clock::ClockZone;
use crate::config::Settings;
use crate::extras::{valid_separators, Extras, WordBoundaries, DIM_MAX, DIM_MIN, MAX_SEPARATORS};
use crate::i18n::{fill, tr};
use crate::settings_pages::{
    error_hint, field, page, section, segmented, setting, step_targets, stepper, switch, SaveTimer,
};
use crate::settings_ui::{Change, Message};
use crate::theme::dim;

/// The id of the field for the user's own word separators.
pub const SEPARATORS_FIELD: &str = "extras-separators";

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// Text typed into the word separators field.
    Separators(String),
    /// Timer while the typed separators wait to be applied.
    Tick(Instant),
}

/// The text being typed into the separators field (`None`: the field shows the setting).
#[derive(Default)]
pub struct State {
    separators: Option<String>,
    pub save: SaveTimer,
}

impl State {
    /// The page is shown: the field shows the setting.
    pub fn open(&mut self) {
        self.separators = None;
        self.save.clear();
    }

    /// The config file changed from outside: show it unless the user is typing.
    pub fn settings_reloaded(&mut self) {
        if !self.save.pending() {
            self.separators = None;
        }
    }

    /// The settings with the typed separators, if they can be used and change something.
    /// Text that cannot be used stays in the field (with a hint) and keeps the old value.
    pub fn flush(&mut self, current: &Settings) -> Option<Settings> {
        if !self.save.take() {
            return None;
        }
        let typed = self.separators.as_ref()?;
        if !valid_separators(typed) || *typed == current.extras.word_separators {
            return None;
        }
        let mut settings = current.clone();
        settings.extras.word_separators = typed.clone();
        Some(settings)
    }

    /// A timer exists only while an edit waits to be applied.
    pub fn subscription(&self) -> Subscription<Msg> {
        self.save.subscription(Msg::Tick)
    }

    /// Handles a page message; returns new settings to apply, if any.
    pub fn update(&mut self, msg: Msg, current: &Settings) -> Option<Settings> {
        match msg {
            Msg::Separators(text) => {
                self.separators = Some(text);
                self.save.touch();
                None
            }
            Msg::Tick(now) if self.save.due(now) => self.flush(current),
            Msg::Tick(_) => None,
        }
    }

    /// What the separators field shows.
    fn separators_text<'a>(&'a self, extras: &'a Extras) -> &'a str {
        self.separators
            .as_deref()
            .unwrap_or(&extras.word_separators)
    }
}

/// One extra with its own switch: label, hint, and how it is read and set.
struct Switch {
    label: &'static str,
    hint: &'static str,
    get: fn(&Extras) -> bool,
    set: fn(&mut Extras, bool),
}

const COPY_SWITCHES: [Switch; 4] = [
    Switch {
        label: "Copy as Markdown",
        hint: "Adds “Copy as Markdown” to the menus and the palette: the selection or a command block as a Markdown code block.",
        get: |e| e.copy_markdown,
        set: |e, on| e.copy_markdown = on,
    },
    Switch {
        label: "Copy without prompts",
        hint: "Copying across command blocks leaves out the prompts and the spaces at line ends; adds “Copy command and output” to the block menu. Needs the shell integration.",
        get: |e| e.copy_without_prompt,
        set: |e, on| e.copy_without_prompt = on,
    },
    Switch {
        label: "Clean up pasted text",
        hint: "Typographic quotes, dashes, special spaces and invisible characters become plain ones before pasting; a short hint says how many.",
        get: |e| e.clean_paste,
        set: |e, on| e.clean_paste = on,
    },
    Switch {
        label: "PuTTY mode",
        hint: "Selecting copies to the clipboard at once, a right click pastes, Shift+right click opens the menu. Includes copy on select.",
        get: |e| e.putty_mode,
        set: |e, on| e.putty_mode = on,
    },
];

const HOST_SWITCHES: [Switch; 2] = [
    Switch {
        label: "Copy host names of a group",
        hint: "Adds “Copy host names” to the menu of a group's tabs: one per line, without the panes left out of the broadcast.",
        get: |e| e.copy_group_hosts,
        set: |e, on| e.copy_group_hosts = on,
    },
    Switch {
        label: "Ctrl+click on host names",
        hint: "Ctrl+click on a host name or IP address in the output opens the quick connect with it filled in; it never connects by itself. Links come first.",
        get: |e| e.ctrl_click_hosts,
        set: |e, on| e.ctrl_click_hosts = on,
    },
];

const TAB_NAME_SWITCH: Switch = Switch {
    label: "Name tabs after the ssh host",
    hint: "A tab without a name of its own shows the host its pane is connected to (checked every few seconds).",
    get: |e| e.tab_name_from_host,
    set: |e, on| e.tab_name_from_host = on,
};

const DIM_SWITCH: Switch = Switch {
    label: "Dim inactive panes",
    hint: "In a tab with several panes, the text of the panes without the focus is dimmed.",
    get: |e| e.dim_inactive_panes,
    set: |e, on| e.dim_inactive_panes = on,
};

const TIMESTAMP_SWITCH: Switch = Switch {
    label: "Start time at command blocks",
    hint: "Shows when each command started at the right end of its prompt line, in the time zone below (the same as the performance meter's clock). Needs the shell integration.",
    get: |e| e.block_timestamps,
    set: |e, on| e.block_timestamps = on,
};

const DISPLAY_SWITCHES: [Switch; 5] = [
    Switch {
        label: "Progress in the tab",
        hint: "Programs that report their progress (OSC 9;4) show it as a thin bar in their tab.",
        get: |e| e.tab_progress,
        set: |e, on| e.tab_progress = on,
    },
    Switch {
        label: "Visual bell",
        hint: "The bell makes the pane light up briefly (at most once a second) and marks its tab while it is in the background. No sound.",
        get: |e| e.visual_bell,
        set: |e, on| e.visual_bell = on,
    },
    Switch {
        label: "Focus follows the mouse",
        hint: "The pane under the pointer gets the keyboard focus after a short pause.",
        get: |e| e.focus_follows_mouse,
        set: |e, on| e.focus_follows_mouse = on,
    },
    Switch {
        label: "Zoom panes with Ctrl+mouse wheel",
        hint: "Changes the text size of the pane under the pointer only; “Reset pane zoom” in the palette goes back.",
        get: |e| e.pane_zoom,
        set: |e, on| e.pane_zoom = on,
    },
    Switch {
        label: "Ask before closing running programs",
        hint: "Closing a pane, tab or window asks first when a program other than the shell still runs there.",
        get: |e| e.confirm_close_running,
        set: |e, on| e.confirm_close_running = on,
    },
];

/// Steps of the dimming strength, in percent.
const DIM_STEP: f32 = 10.0;

impl Switch {
    /// The row: label, hint and the switch.
    fn row<'a>(&self, extras: &'a Extras) -> Element<'a, Message> {
        let set = self.set;
        setting(
            tr(self.label).to_owned(),
            Some(tr(self.hint).to_owned()),
            switch((self.get)(extras), move |on| {
                let mut next = extras.clone();
                set(&mut next, on);
                Change::Extras(next)
            }),
        )
    }
}

/// The hint below the word boundaries: what the chosen preset does.
fn boundaries_hint(mode: WordBoundaries) -> &'static str {
    match mode {
        WordBoundaries::Default => {
            tr("A double click selects a word up to spaces, quotes, brackets, : and |.")
        }
        WordBoundaries::Hosts => {
            tr("Selects host names with - and . completely; stops at @, :, / and =.")
        }
        WordBoundaries::Custom => tr("A double click selects up to the characters below."),
    }
}

pub fn view<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    let extras = &settings.extras;
    let copy = COPY_SWITCHES.iter().map(|s| s.row(extras)).collect();
    let modes = vec![
        (WordBoundaries::Default, tr("Standard").to_owned()),
        (WordBoundaries::Hosts, tr("Hosts").to_owned()),
        (WordBoundaries::Custom, tr("Custom").to_owned()),
    ];
    let mut hosts: Vec<Element<'a, Message>> =
        HOST_SWITCHES.iter().map(|s| s.row(extras)).collect();
    hosts.push(setting(
        tr("Word boundaries for double click").to_owned(),
        Some(boundaries_hint(extras.word_boundaries).to_owned()),
        segmented(modes, extras.word_boundaries, move |mode| {
            let mut next = extras.clone();
            next.word_boundaries = mode;
            Change::Extras(next)
        }),
    ));
    if extras.word_boundaries == WordBoundaries::Custom {
        let typed = state.separators_text(extras);
        hosts.push(setting(
            tr("Characters that end a word").to_owned(),
            Some(tr("Space and tab always end a word.").to_owned()),
            field(
                SEPARATORS_FIELD,
                ",;:@=/",
                typed,
                |text| Message::Extras(Msg::Separators(text)),
                Length::Fixed(crate::theme::dim::scaled(180.0)),
            ),
        ));
        if !valid_separators(typed) {
            hosts.push(error_hint(fill(
                tr("At most {count} visible characters."),
                &[("count", &MAX_SEPARATORS.to_string())],
            )));
        }
    }
    hosts.push(TAB_NAME_SWITCH.row(extras));
    page(vec![
        section(Some(tr("Copy and paste")), copy),
        section(Some(tr("Hosts and groups")), hosts),
        section(Some(tr("Display and control")), display(settings)),
    ])
}

/// The rows of "Display and control".
fn display(settings: &Settings) -> Vec<Element<'_, Message>> {
    let extras = &settings.extras;
    let mut rows = vec![DIM_SWITCH.row(extras)];
    if extras.dim_inactive_panes {
        let strength = extras.dim_strength.clamp(DIM_MIN, DIM_MAX);
        let (down, up) = step_targets(strength as f32, DIM_STEP, DIM_MIN as f32, DIM_MAX as f32);
        let set = move |value: f32| {
            let mut next = extras.clone();
            next.dim_strength = value as u32;
            Message::Set(Change::Extras(next))
        };
        rows.push(setting(
            tr("Strength").to_owned(),
            None,
            stepper(
                container(text(strength.to_string()).size(dim::font_ui()))
                    .center_x(Length::Fixed(dim::scaled(34.0)))
                    .into(),
                Some("%"),
                down.map(set),
                up.map(set),
                false,
            ),
        ));
    }
    rows.push(TIMESTAMP_SWITCH.row(extras));
    if extras.block_timestamps {
        let zones = vec![
            (ClockZone::Utc, tr("UTC").to_owned()),
            (ClockZone::Local, tr("Local time").to_owned()),
        ];
        rows.push(setting(
            tr("Time zone").to_owned(),
            None,
            crate::settings_meter::segmented_msg(zones, settings.meter.clock),
        ));
    }
    rows.extend(DISPLAY_SWITCHES.iter().map(|s| s.row(extras)));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_separators_apply_only_when_usable_and_after_the_pause() {
        let current = Settings::default();
        let mut state = State::default();
        assert_eq!(state.update(Msg::Separators(",;".into()), &current), None);
        // Not yet due.
        assert_eq!(state.update(Msg::Tick(Instant::now()), &current), None);
        let applied = state.flush(&current).expect("applied when flushed");
        assert_eq!(applied.extras.word_separators, ",;");
        // Nothing waits any more.
        assert_eq!(state.flush(&applied), None);
        // Unusable text keeps the old value and stays in the field.
        state.update(Msg::Separators("a\u{7}".into()), &applied);
        assert_eq!(state.flush(&applied), None);
        assert_eq!(state.separators_text(&applied.extras), "a\u{7}");
        // Opening the page again shows the setting.
        state.open();
        assert_eq!(state.separators_text(&applied.extras), ",;");
    }

    #[test]
    fn every_text_of_the_page_has_a_german_translation() {
        use crate::i18n::{tr_in, Lang};
        let switches = COPY_SWITCHES
            .iter()
            .chain(&HOST_SWITCHES)
            .chain([&TAB_NAME_SWITCH, &DIM_SWITCH, &TIMESTAMP_SWITCH])
            .chain(&DISPLAY_SWITCHES);
        for switch in switches {
            for key in [switch.label, switch.hint] {
                assert_ne!(tr_in(Lang::De, key), key, "missing German text: {key}");
            }
        }
    }

    #[test]
    fn every_switch_changes_exactly_its_extra() {
        let switches = COPY_SWITCHES
            .iter()
            .chain(&HOST_SWITCHES)
            .chain([&TAB_NAME_SWITCH, &DIM_SWITCH, &TIMESTAMP_SWITCH])
            .chain(&DISPLAY_SWITCHES);
        for switch in switches {
            let mut extras = Extras::default();
            (switch.set)(&mut extras, true);
            assert!((switch.get)(&extras), "{}", switch.label);
            (switch.set)(&mut extras, false);
            assert_eq!(extras, Extras::default(), "{}", switch.label);
        }
    }

    #[test]
    fn the_page_builds_off_and_with_everything_on() {
        let _ = crate::view::measure_cell(14.0);
        let state = State::default();
        let mut settings = Settings::default();
        let _ = view(&state, &settings);
        settings.extras = Extras {
            copy_markdown: true,
            copy_without_prompt: true,
            clean_paste: true,
            putty_mode: true,
            copy_group_hosts: true,
            ctrl_click_hosts: true,
            word_boundaries: WordBoundaries::Custom,
            word_separators: "\u{7}".into(),
            tab_name_from_host: true,
            dim_inactive_panes: true,
            dim_strength: 70,
            block_timestamps: true,
            tab_progress: true,
            visual_bell: true,
            focus_follows_mouse: true,
            pane_zoom: true,
            confirm_close_running: true,
        };
        let _ = view(&state, &settings);
    }
}
