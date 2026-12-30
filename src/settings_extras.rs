// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Extras" page of the settings dialog: small conveniences, each with its own switch and
//! all off by default (see `extras.rs`). Switches apply at once; the field for the user's own
//! word separators after a pause in typing, when the page is left and when the dialog closes,
//! like the text fields of the other pages.

use crate::present_view::text;
use std::time::Instant;

use iced::widget::{column, container, row, space};
use iced::{Alignment, Element, Length, Subscription};

use crate::clock::ClockZone;
use crate::config::Settings;
use crate::extras::{valid_separators, Extras, WordBoundaries, DIM_MAX, DIM_MIN, MAX_SEPARATORS};
use crate::i18n::{fill, tr};
use crate::keymap::Keymap;
use crate::menu::{self, Elsewhere, EntryDef, Place};
use crate::settings_pages::{
    advanced, button_of, error_hint, field, heading, locked_tick, muted, page, section, segmented,
    setting, step_targets, stepper, stepper_value, switch, tick, SaveTimer,
};
use crate::settings_ui::{Category, Change, Message};
use crate::theme::{self, dim, ButtonKind};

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
    flag: ExtraFlag,
}

/// An extra that is on or off: what one switch of the page changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtraFlag {
    CopyMarkdown,
    CopyWithoutPrompt,
    CleanPaste,
    PuttyMode,
    CtrlClickHosts,
    TabNameFromHost,
    DimInactivePanes,
    BlockTimestamps,
    TabProgress,
    VisualBell,
    FocusFollowsMouse,
    PaneZoom,
    ConfirmCloseRunning,
}

impl ExtraFlag {
    /// Turns the extra on or off in `extras`.
    pub fn set(self, extras: &mut Extras, on: bool) {
        let slot = match self {
            ExtraFlag::CopyMarkdown => &mut extras.copy_markdown,
            ExtraFlag::CopyWithoutPrompt => &mut extras.copy_without_prompt,
            ExtraFlag::CleanPaste => &mut extras.clean_paste,
            ExtraFlag::PuttyMode => &mut extras.putty_mode,
            ExtraFlag::CtrlClickHosts => &mut extras.ctrl_click_hosts,
            ExtraFlag::TabNameFromHost => &mut extras.tab_name_from_host,
            ExtraFlag::DimInactivePanes => &mut extras.dim_inactive_panes,
            ExtraFlag::BlockTimestamps => &mut extras.block_timestamps,
            ExtraFlag::TabProgress => &mut extras.tab_progress,
            ExtraFlag::VisualBell => &mut extras.visual_bell,
            ExtraFlag::FocusFollowsMouse => &mut extras.focus_follows_mouse,
            ExtraFlag::PaneZoom => &mut extras.pane_zoom,
            ExtraFlag::ConfirmCloseRunning => &mut extras.confirm_close_running,
        };
        *slot = on;
    }
}

const COPY_SWITCHES: [Switch; 4] = [
    Switch {
        label: "Copy as Markdown",
        hint: "Adds “Copy as Markdown” to the menus and the palette: the selection or a command block as a Markdown code block.",
        get: |e| e.copy_markdown,
        flag: ExtraFlag::CopyMarkdown,
    },
    Switch {
        label: "Copy without prompts",
        hint: "Copying across command blocks leaves out the prompts and the spaces at line ends; adds “Copy command and output” to the block menu. Needs the shell integration.",
        get: |e| e.copy_without_prompt,
        flag: ExtraFlag::CopyWithoutPrompt,
    },
    Switch {
        label: "Clean up pasted text",
        hint: "Typographic quotes, dashes, special spaces and invisible characters become plain ones before pasting; a short hint says how many.",
        get: |e| e.clean_paste,
        flag: ExtraFlag::CleanPaste,
    },
    Switch {
        label: "PuTTY mode",
        hint: "Selecting copies to the clipboard at once, a right click pastes, Shift+right click opens the menu. Includes copy on select.",
        get: |e| e.putty_mode,
        flag: ExtraFlag::PuttyMode,
    },
];

const HOST_SWITCHES: [Switch; 1] = [
    Switch {
        label: "Ctrl+click on host names",
        hint: "Ctrl+click on a host name or IP address in the output opens the quick connect with it filled in; it never connects by itself. Links come first.",
        get: |e| e.ctrl_click_hosts,
        flag: ExtraFlag::CtrlClickHosts,
    },
];

const TAB_NAME_SWITCH: Switch = Switch {
    label: "Name tabs after the ssh host",
    hint: "A tab without a name of its own shows the host its pane is connected to (checked every few seconds).",
    get: |e| e.tab_name_from_host,
    flag: ExtraFlag::TabNameFromHost,
};

const DIM_SWITCH: Switch = Switch {
    label: "Dim inactive panes",
    hint: "In a tab with several panes, the text of the panes without the focus is dimmed.",
    get: |e| e.dim_inactive_panes,
    flag: ExtraFlag::DimInactivePanes,
};

const TIMESTAMP_SWITCH: Switch = Switch {
    label: "Start time at command blocks",
    hint: "Shows when each command started at the right end of its prompt line, in the time zone below (the same as the performance meter's clock). Needs the shell integration.",
    get: |e| e.block_timestamps,
    flag: ExtraFlag::BlockTimestamps,
};

const DISPLAY_SWITCHES: [Switch; 5] = [
    Switch {
        label: "Progress in the tab",
        hint: "Programs that report their progress (OSC 9;4) show it as a thin bar in their tab.",
        get: |e| e.tab_progress,
        flag: ExtraFlag::TabProgress,
    },
    Switch {
        label: "Visual bell",
        hint: "The bell makes the pane light up briefly (at most once a second) and marks its tab while it is in the background. No sound.",
        get: |e| e.visual_bell,
        flag: ExtraFlag::VisualBell,
    },
    Switch {
        label: "Focus follows the mouse",
        hint: "The pane under the pointer gets the keyboard focus after a short pause.",
        get: |e| e.focus_follows_mouse,
        flag: ExtraFlag::FocusFollowsMouse,
    },
    Switch {
        label: "Zoom panes with Ctrl+mouse wheel",
        hint: "Changes the text size of the pane under the pointer only; “Reset pane zoom” in the palette goes back.",
        get: |e| e.pane_zoom,
        flag: ExtraFlag::PaneZoom,
    },
    Switch {
        label: "Ask before closing running programs",
        hint: "Closing a pane, tab or window asks first when a program other than the shell still runs there.",
        get: |e| e.confirm_close_running,
        flag: ExtraFlag::ConfirmCloseRunning,
    },
];

/// Steps of the dimming strength, in percent.
const DIM_STEP: f32 = 10.0;

impl Switch {
    /// The row: label, hint and the switch.
    fn row<'a>(&self, extras: &Extras) -> Element<'a, Message> {
        let flag = self.flag;
        setting(
            tr(self.label).to_owned(),
            Some(tr(self.hint).to_owned()),
            switch((self.get)(extras), move |on| Change::Extra(flag, on)),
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

pub fn view<'a>(state: &'a State, settings: &'a Settings, keymap: &Keymap) -> Element<'a, Message> {
    let extras = &settings.extras;
    let copy = COPY_SWITCHES.iter().map(|s| s.row(extras)).collect();
    let modes = vec![
        (WordBoundaries::Default, tr("Standard").to_owned()),
        (WordBoundaries::Hosts, tr("Hosts").to_owned()),
        (WordBoundaries::Custom, tr("Custom").to_owned()),
    ];
    let mut hosts: Vec<Element<'a, Message>> =
        HOST_SWITCHES.iter().map(|s| s.row(extras)).collect();
    hosts.push(TAB_NAME_SWITCH.row(extras));
    page(vec![
        section(Some(tr("Copy and paste")), copy),
        section(Some(tr("Hosts and groups")), hosts),
        section(Some(tr("Display and control")), display(settings)),
        section(Some(tr("Context menu")), context_menu(settings, keymap)),
        advanced(Category::Extras, changed(extras), || {
            vec![section(
                Some(tr("Hosts and groups")),
                boundary_rows(state, extras, modes),
            )]
        }),
    ])
}

/// How many options of the page's "Advanced" block differ from the default: the word
/// boundaries (the characters belong to them).
pub(crate) fn changed(extras: &Extras) -> usize {
    usize::from(extras.word_boundaries != Extras::default().word_boundaries)
}

/// The word boundaries for a double click, and the user's own characters while "Custom" is
/// chosen (in the page's "Advanced" block).
fn boundary_rows<'a>(
    state: &'a State,
    extras: &'a Extras,
    modes: Vec<(WordBoundaries, String)>,
) -> Vec<Element<'a, Message>> {
    let mut hosts = vec![setting(
        tr("Word boundaries for double click").to_owned(),
        Some(boundaries_hint(extras.word_boundaries).to_owned()),
        segmented(modes, extras.word_boundaries, Change::WordBoundaries),
    )];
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
                Length::Fixed(dim::scaled(180.0)),
            ),
        ));
        if !valid_separators(typed) {
            hosts.push(error_hint(fill(
                tr("At most {count} visible characters."),
                &[("count", &MAX_SEPARATORS.to_string())],
            )));
        }
    }
    hosts
}

/// The rows of "Context menu": a tick per entry of the pane menu and the command block menu
/// (ticked: shown), with the other way to it at the right, and "Show all again".
fn context_menu<'a>(settings: &Settings, keymap: &Keymap) -> Vec<Element<'a, Message>> {
    let hidden = &settings.menu.hidden;
    let mut rows = vec![container(muted(
        tr("Untick an entry to hide it from the context menu. Hidden entries stay in the command palette and keep their shortcuts. Entries for things that are not set up (SSH tunnels, rules, snippets, plugin commands) are left out automatically.").to_owned(),
    ))
    .padding(iced::Padding {
        bottom: dim::space_s(),
        ..iced::Padding::ZERO
    })
    .into()];
    for (place, title) in [
        (Place::Pane, tr("Pane menu")),
        (Place::Block, tr("Command block menu")),
    ] {
        rows.push(menu_list_heading(title));
        for entry in menu::ENTRIES.iter().filter(|entry| entry.place == place) {
            let shown = !hidden.iter().any(|id| id == entry.id);
            rows.push(menu_entry_row(entry, shown, keymap));
        }
    }
    // Only for an entry of this list: ids of other versions stay and are no reason to offer it.
    let show_all = hidden
        .iter()
        .any(|id| menu::is_hideable(id))
        .then_some(Message::Set(Change::MenuShowAll));
    rows.push(
        row![
            space::horizontal(),
            button_of(tr("Show all again"), ButtonKind::Secondary, show_all)
        ]
        .align_y(Alignment::Center)
        .padding(iced::Padding {
            top: dim::space_s(),
            ..iced::Padding::ZERO
        })
        .into(),
    );
    rows
}

/// A heading inside the list of "Context menu" (pane menu, command block menu): room above
/// it, so it does not stick to the row before, and a little below.
fn menu_list_heading<'a>(title: &str) -> Element<'a, Message> {
    container(heading(title))
        .padding(iced::Padding {
            top: dim::space_l(),
            bottom: dim::space_xs(),
            ..iced::Padding::ZERO
        })
        .into()
}

/// One entry of the list: its tick (locked for "Settings"), when it is left out by itself
/// below, and the other way to it (its shortcut, else the command palette) at the right.
fn menu_entry_row<'a>(entry: &EntryDef, shown: bool, keymap: &Keymap) -> Element<'a, Message> {
    let id = entry.id;
    let mark = if entry.hideable {
        tick(tr(entry.label), shown, move |on| {
            Message::Set(Change::MenuHidden { id, hidden: !on })
        })
    } else {
        locked_tick(tr(entry.label))
    };
    let hint = if entry.hideable {
        entry.only.map(tr)
    } else {
        Some(tr("Always shown, so the menu leads back to the settings."))
    };
    let mut left = column![mark].spacing(dim::space_xxs());
    if let Some(hint) = hint {
        left = left.push(container(muted(hint.to_owned())).padding(iced::Padding {
            // As far in as the label of the tick: its padding, the box, the gap and the room
            // of the focus ring around the tick.
            left: dim::scaled(18.0) + dim::space_m() + dim::space_xs() + dim::focus_ring_room(),
            ..iced::Padding::ZERO
        }));
    }
    let elsewhere = match entry.elsewhere {
        Elsewhere::Shortcut(action) => keymap.shortcut_label(action),
        Elsewhere::Palette(_) => String::new(),
        Elsewhere::Click => tr("Ctrl+click").to_owned(),
    };
    let elsewhere = if elsewhere.is_empty() {
        tr("Command palette").to_owned()
    } else {
        elsewhere
    };
    row![
        container(left).width(Length::Fill),
        text(elsewhere)
            .size(dim::font_caption())
            .color(theme::tokens().text_weak)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(dim::space_l())
    .align_y(Alignment::Center)
    .into()
}

/// The rows of "Display and control".
fn display(settings: &Settings) -> Vec<Element<'_, Message>> {
    let extras = &settings.extras;
    let mut rows = vec![DIM_SWITCH.row(extras)];
    if extras.dim_inactive_panes {
        let strength = extras.dim_strength.clamp(DIM_MIN, DIM_MAX);
        let (down, up) = step_targets(strength as f32, DIM_STEP, DIM_MIN as f32, DIM_MAX as f32);
        let set = |value: f32| Message::Set(Change::DimStrength(value as u32));
        rows.push(setting(
            tr("Strength").to_owned(),
            None,
            stepper(
                stepper_value(strength.to_string(), 34.0),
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
            switch.flag.set(&mut extras, true);
            assert!((switch.get)(&extras), "{}", switch.label);
            switch.flag.set(&mut extras, false);
            assert_eq!(extras, Extras::default(), "{}", switch.label);
        }
    }

    #[test]
    fn the_page_builds_off_and_with_everything_on() {
        let _ = crate::view::measure_cell(14.0);
        let state = State::default();
        let keymap = Keymap::default();
        let mut settings = Settings::default();
        crate::settings_pages::with_all_open(|| drop(view(&state, &settings, &keymap)));
        settings.extras = Extras {
            copy_markdown: true,
            copy_without_prompt: true,
            clean_paste: true,
            putty_mode: true,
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
        settings.menu.hidden = vec!["copy".into(), "blocks.run-again".into(), "future.id".into()];
        crate::settings_pages::with_all_open(|| drop(view(&state, &settings, &keymap)));
    }

    #[test]
    fn the_context_menu_list_has_a_row_per_entry_and_names_the_other_way() {
        let keymap = Keymap::default();
        let settings = Settings::default();
        assert_eq!(
            context_menu(&settings, &keymap).len(),
            1 + 2 + menu::ENTRIES.len() + 1,
            "the intro, two headings, the entries, the button"
        );
        for key in [
            "Context menu",
            "Pane menu",
            "Command block menu",
            "Always shown, so the menu leads back to the settings.",
            "Show all again",
        ] {
            assert_ne!(crate::i18n::tr_in(crate::i18n::Lang::De, key), key);
        }
    }
}
