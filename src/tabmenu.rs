// SPDX-License-Identifier: GPL-3.0-or-later
//! The menu of a tab (right click on it), the colours a tab can be marked with, and the
//! question before a protected tab is closed.
//!
//! The menu looks and works like the context menu of a pane: Up and Down move the
//! highlight (wrapping, the colour swatches are stops of their own, Left and Right step
//! through them too), Home and End jump, Enter and Space choose, Escape closes. The logic
//! is pure (`State`, `choices`, `key`); `overlay` and `confirm_dialog` only draw.

use crate::present_view::text;
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, column, container, row, Space};
use iced::{Background, Border, Color, Element, Length, Point, Size};

use crate::focus::{self, Scope, Spec};
use crate::fonts;
use crate::group::GroupAction;
use crate::i18n::{fill, tr};
use crate::icons::{self, Glyph};
use crate::keymap::{Action, Keymap};
use crate::menu::{menu_padding as padding, separator, separator_height};
use crate::overlay::{self, CardKind, Place};
use crate::session_state::TabColor;
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::tip;
use crate::titlebar::TabId;

/// The colour a tab mark is drawn in.
pub fn color_of(color: TabColor) -> Color {
    let t = theme::tokens();
    match color {
        TabColor::Verdigris => t.verdigris,
        TabColor::Copper => t.copper,
        TabColor::Blue => t.info_text,
        TabColor::Red => t.live_text,
    }
}

/// What a row of the menu does with the tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Rename,
    /// Mark the tab with a colour (`None`: no colour).
    Color(Option<TabColor>),
    /// Pin or unpin.
    TogglePin,
    /// Protect or stop protecting.
    ToggleProtect,
    Duplicate,
    /// Copy the host names of the tab's panes (of its whole group, if it has one).
    CopyHosts,
    /// Reconnect, disconnect or reconnect the ended host panes of the tab or its group.
    Group(GroupAction),
    /// The overview of failed connections (those of the tab's group, if it has one).
    Failures,
    /// Move the tab into a window of its own.
    MoveToNewWindow,
    /// Move the tab into another window: an index into the move targets (`State::targets`).
    MoveToWindow(u8),
    CloseOthers,
    CloseRight,
    Close,
}

/// What the menu sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// A click outside the menu.
    Dismiss,
    Choose(TabId, Choice),
}

/// The open menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct State {
    pub tab: TabId,
    /// Top-left corner, in window coordinates (moved into the window when drawn).
    pub position: Point,
    pub pinned: bool,
    pub protected: bool,
    pub color: Option<TabColor>,
    /// There are other tabs to close.
    pub others: bool,
    /// There are tabs to the right to close.
    pub right: bool,
    /// The tab can move into a new window (its window has other tabs).
    pub new_window: bool,
    /// The host actions offered.
    pub hosts: HostActions,
    /// The number of other windows the tab can move into (at most `MAX_TARGETS`).
    pub targets: u8,
    /// The stop the keyboard is on (an index into [`choices`]).
    pub highlight: Option<usize>,
}

/// The host actions a tab offers, in its menu and in the palette.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostActions {
    /// "Copy host names" is offered: a pane of the tab (or of its group) has a host.
    pub copy: bool,
    /// The group actions are offered: the tab (or its group, in any window) has host panes.
    pub group: bool,
    /// One of those host panes runs (disconnecting does something) ...
    pub running: bool,
    /// ... or one has ended or is disconnected (reconnecting the ended ones does something).
    pub stopped: bool,
}

/// The colour choices in display order: none first.
fn colors() -> impl Iterator<Item = Option<TabColor>> {
    std::iter::once(None).chain(TabColor::ALL.into_iter().map(Some))
}

/// The menu offers at most this many other windows to move a tab into.
pub const MAX_TARGETS: u8 = 8;

/// A window a tab can move into, as the menu shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// Its number ("Window 2").
    pub number: usize,
    /// The title of its visible tab (one plain line).
    pub title: String,
}

/// What each keyboard stop chooses, in display order; `None` for a disabled row.
pub fn choices(state: &State) -> Vec<Option<Choice>> {
    let mut list = vec![Some(Choice::Rename)];
    list.extend(colors().map(|color| Some(Choice::Color(color))));
    list.extend([
        Some(Choice::TogglePin),
        Some(Choice::ToggleProtect),
        Some(Choice::Duplicate),
    ]);
    if state.hosts.copy {
        list.push(Some(Choice::CopyHosts));
    }
    list.extend(
        group_rows(&state.hosts)
            .into_iter()
            .map(|(choice, enabled)| enabled.then_some(choice)),
    );
    list.push(state.new_window.then_some(Choice::MoveToNewWindow));
    list.extend((0..state.targets.min(MAX_TARGETS)).map(|index| Some(Choice::MoveToWindow(index))));
    list.extend([
        state.others.then_some(Choice::CloseOthers),
        state.right.then_some(Choice::CloseRight),
        Some(Choice::Close),
    ]);
    list
}

/// What a key does to the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Not a key of the menu: it closes.
    Other,
    /// Moved the highlight; the menu stays.
    Moved,
    /// Enter or Space on a row.
    Choose(Choice),
    /// Escape.
    Close,
}

/// Feeds a key to the menu.
pub fn key(state: &mut State, key: &Key, modifiers: Modifiers) -> Step {
    if modifiers.control() || modifiers.alt() || modifiers.logo() {
        return Step::Other;
    }
    let list = choices(state);
    let step = |delta| crate::menu::step_highlight(&list, state.highlight, delta);
    let highlight = match key {
        Key::Named(Named::Escape) => return Step::Close,
        Key::Named(Named::ArrowDown) => step(1),
        Key::Named(Named::ArrowUp) => step(-1),
        // Left and Right step through the colours (and on like Up and Down elsewhere).
        Key::Named(Named::ArrowRight) => step(1),
        Key::Named(Named::ArrowLeft) => step(-1),
        Key::Named(Named::Home) => crate::menu::edge_highlight(&list, false),
        Key::Named(Named::End) => crate::menu::edge_highlight(&list, true),
        Key::Named(Named::Enter | Named::Space) => {
            return match state
                .highlight
                .and_then(|index| list.get(index).copied().flatten())
            {
                Some(choice) => Step::Choose(choice),
                None => Step::Other,
            };
        }
        _ => return Step::Other,
    };
    state.highlight = highlight;
    Step::Moved
}

/// The rows of the group actions and the failed connections with whether each is enabled, in
/// display order (none when the tab has no host panes).
pub(crate) fn group_rows(hosts: &HostActions) -> Vec<(Choice, bool)> {
    if !hosts.group {
        return Vec::new();
    }
    vec![
        (Choice::Group(GroupAction::ReconnectAll), true),
        (Choice::Group(GroupAction::ReconnectEnded), hosts.stopped),
        (Choice::Group(GroupAction::DisconnectAll), hosts.running),
        (Choice::Failures, true),
    ]
}

fn width() -> f32 {
    dim::menu_width().max(dim::scaled(240.0))
}

/// Height of the card: nine rows (the colour row counts as one), a row per window to move to,
/// one for "Copy host names" when shown, three separators; the group actions with a separator
/// of their own when shown.
fn height(targets: usize, state: &State) -> f32 {
    let group = group_rows(&state.hosts).len();
    let rows = 9 + targets + usize::from(state.hosts.copy) + group;
    let separators = 3 + usize::from(group > 0);
    rows as f32 * dim::menu_row_height() + separators as f32 * separator_height() + 2.0 * padding()
}

/// The menu as a layer over the whole window; a click outside closes it. `targets`: the other
/// windows the tab can move into (`State::targets` of them are shown).
pub fn overlay<'a>(
    state: State,
    keymap: &Keymap,
    anim: f32,
    targets: Vec<Target>,
) -> Element<'a, Message> {
    let rename_key = keymap.shortcut_label(Action::RenameTab);
    let close_key = keymap.shortcut_label(Action::CloseTab);
    let mut targets = targets;
    targets.truncate(usize::from(state.targets.min(MAX_TARGETS)));
    let size = Size::new(width(), height(targets.len(), &state));
    crate::menu::anchored(state.position, size, 0.0, Message::Dismiss, move |_| {
        overlay::card(
            menu_rows(&state, &rename_key, &close_key, &targets),
            CardKind::Menu,
            anim,
        )
        .padding(padding())
        .width(Length::Fixed(size.width))
        .height(Length::Fixed(size.height))
        .into()
    })
}

fn menu_rows<'a>(
    state: &State,
    rename_key: &str,
    close_key: &str,
    targets: &[Target],
) -> Element<'a, Message> {
    let tab = state.tab;
    let lit_choice = state
        .highlight
        .and_then(|index| choices(state).get(index).copied().flatten());
    let lit = |choice: Choice| lit_choice == Some(choice);
    let entry = |glyph, label: &'static str, shortcut: &str, choice: Choice, enabled: bool| {
        crate::menu::row_widget(
            glyph,
            label,
            shortcut,
            enabled,
            choice == Choice::Close,
            lit(choice),
            enabled.then_some(Message::Choose(tab, choice)),
        )
    };
    // "Move to window 2", with the title of that window's visible tab where a shortcut would be.
    let moves = targets.iter().enumerate().map(|(index, target)| {
        let choice = Choice::MoveToWindow(index as u8);
        crate::menu::row_widget_text(
            Glyph::Restore,
            fill(
                tr("Move to window {number}"),
                &[("number", &target.number.to_string())],
            ),
            &target.title,
            true,
            false,
            lit(choice),
            Some(Message::Choose(tab, choice)),
        )
    });
    let moves = column(moves).spacing(0);
    let group_rows = group_rows(&state.hosts);
    let group = (!group_rows.is_empty()).then(|| {
        column![separator()]
            .extend(group_rows.into_iter().map(|(choice, enabled)| {
                let (glyph, label) = match choice {
                    Choice::Group(GroupAction::ReconnectAll) => (Glyph::Server, "Reconnect all"),
                    Choice::Group(GroupAction::ReconnectEnded) => {
                        (Glyph::Restore, "Reconnect ended connections")
                    }
                    Choice::Group(GroupAction::DisconnectAll) => (Glyph::Close, "Disconnect all"),
                    _ => (Glyph::Warning, "Failed connections…"),
                };
                entry(glyph, label, "", choice, enabled)
            }))
            .spacing(0)
    });
    column![
        entry(
            Glyph::Pencil,
            "Rename tab",
            rename_key,
            Choice::Rename,
            true
        ),
        color_row(state, &lit),
        separator(),
        entry(
            Glyph::Pin,
            if state.pinned { "Unpin tab" } else { "Pin tab" },
            "",
            Choice::TogglePin,
            true
        ),
        entry(
            Glyph::Lock,
            if state.protected {
                "Unprotect tab"
            } else {
                "Protect tab"
            },
            "",
            Choice::ToggleProtect,
            true
        ),
        entry(Glyph::Copy, "Duplicate tab", "", Choice::Duplicate, true),
        column(state.hosts.copy.then(|| entry(
            Glyph::Copy,
            "Copy host names",
            "",
            Choice::CopyHosts,
            true
        ))),
        column(group.map(Element::from)),
        separator(),
        entry(
            Glyph::Restore,
            "Move to new window",
            "",
            Choice::MoveToNewWindow,
            state.new_window
        ),
        moves,
        separator(),
        entry(
            Glyph::Close,
            "Close other tabs",
            "",
            Choice::CloseOthers,
            state.others
        ),
        entry(
            Glyph::Close,
            "Close tabs to the right",
            "",
            Choice::CloseRight,
            state.right
        ),
        entry(Glyph::Close, "Close tab", close_key, Choice::Close, true),
    ]
    .spacing(0)
    .into()
}

/// "Colour" with a swatch per colour; the current one has a ring, "none" is a crossed circle.
fn color_row<'a>(state: &State, lit: &dyn Fn(Choice) -> bool) -> Element<'a, Message> {
    let t = theme::tokens();
    let mut swatches = row![]
        .spacing(dim::space_xs())
        .align_y(iced::Alignment::Center);
    for color in colors() {
        let choice = Choice::Color(color);
        swatches = swatches.push(swatch(
            color,
            state.color == color,
            lit(choice),
            Message::Choose(state.tab, choice),
        ));
    }
    let content = row![
        icons::icon(Glyph::Palette, t.text_tertiary, dim::scaled(15.0)),
        text(tr("Colour"))
            .size(dim::font_ui())
            .color(t.text)
            .width(Length::Fill)
            .wrapping(text::Wrapping::None),
        swatches,
    ]
    .spacing(dim::scaled(10.0))
    .align_y(iced::Alignment::Center);
    container(content)
        .center_y(Length::Fixed(dim::menu_row_height()))
        .width(Length::Fill)
        .padding([0.0, dim::space_m()])
        .into()
}

fn swatch<'a>(
    color: Option<TabColor>,
    current: bool,
    highlighted: bool,
    message: Message,
) -> Element<'a, Message> {
    let size = dim::scaled(22.0);
    let dot = dim::scaled(14.0);
    let fill_color = color.map(color_of);
    let inner: Element<'a, Message> = match fill_color {
        Some(fill) => container(Space::new())
            .width(dot)
            .height(dot)
            .style(move |_| container::Style {
                background: Some(Background::Color(fill)),
                border: Border {
                    radius: (dot / 2.0).into(),
                    ..Border::default()
                },
                ..container::Style::default()
            })
            .into(),
        None => icons::icon(
            Glyph::Close,
            theme::tokens().text_tertiary,
            dim::scaled(10.0),
        ),
    };
    let help = color.map_or(tr("No colour"), |color| tr(color.english_label()));
    let swatch = button(container(inner).center(Length::Fill))
        .on_press(message)
        .padding(0)
        .width(size)
        .height(size)
        .style(move |_, status| {
            let t = theme::tokens();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: (highlighted || hovered).then_some(Background::Color(t.verdigris_soft)),
                border: Border {
                    color: if current {
                        t.verdigris_border
                    } else if color.is_none() {
                        t.line
                    } else {
                        Color::TRANSPARENT
                    },
                    width: dim::border_width(),
                    radius: (size / 2.0).into(),
                },
                ..button::Style::default()
            }
        });
    tip::tip(swatch, help, tip::Position::Bottom)
}

/// Closing that has to be confirmed: protected tabs would be closed, or programs that still
/// run (extra "Ask before closing running programs"). Both are asked in one question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingClose {
    /// The tabs that close on "Close" (protected or not).
    pub tabs: Vec<TabId>,
    pub why: CloseWhy,
    /// Protected tabs whose shell ended: they get a new shell unless "Close" closes them.
    /// A question that comes while one about them is open takes them along.
    pub ended: Vec<TabId>,
    /// The pane that closes on "Close" (a pane of a tab with others; `tabs` is empty then).
    pub pane: Option<crate::session::PaneId>,
    /// The programs that still run in what closes (shown below the question).
    pub running: Vec<String>,
    /// SSH tunnels that stop too, because closing ends Patina (shown below the question).
    pub tunnels: usize,
}

impl PendingClose {
    pub fn new(tabs: Vec<TabId>, why: CloseWhy) -> Self {
        Self {
            tabs,
            why,
            ended: Vec::new(),
            pane: None,
            running: Vec::new(),
            tunnels: 0,
        }
    }

    /// The same, naming the programs that still run there.
    pub fn running(mut self, running: Vec<String>) -> Self {
        self.running = running;
        self
    }
}

/// Where programs still run that closing would end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunScope {
    /// This program runs in the pane that closes.
    Pane(String),
    /// The tab of this name.
    Tab(String),
    /// This many of the tabs that close.
    Tabs(usize),
    /// The window.
    Window,
}

/// Most program names listed below the question; the rest are counted.
const MAX_PROGRAMS_SHOWN: usize = 5;

/// "Still running: vim, top and 3 more".
pub fn running_hint(programs: &[String]) -> String {
    let names: Vec<&str> = programs
        .iter()
        .take(MAX_PROGRAMS_SHOWN)
        .map(String::as_str)
        .collect();
    let names = names.join(", ");
    // One template for the end, so that a language can put it without a comma.
    let list = if programs.len() > MAX_PROGRAMS_SHOWN {
        fill(
            tr("{names} and {count} more"),
            &[
                ("names", &names),
                ("count", &(programs.len() - MAX_PROGRAMS_SHOWN).to_string()),
            ],
        )
    } else {
        names
    };
    fill(tr("Still running: {programs}"), &[("programs", &list)])
}

/// What asked to close.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloseWhy {
    /// The protected tab of this name (its menu, a shortcut, its last pane closed).
    Tab(String),
    /// Several tabs, `protected` of them protected ("Close others", "Close to the right").
    Tabs { protected: usize },
    /// The window, with `protected` protected tabs.
    Window { protected: usize },
    /// The shell in the last pane of the protected tab of this name ended; "Keep" starts a
    /// new one.
    Ended(String),
    /// The same for this many protected tabs at once.
    EndedMany(usize),
    /// Nothing is protected, but programs other than the shell still run.
    Running(RunScope),
    /// Closing ends Patina while shells are held by the session service (persistent
    /// sessions): keep them running, or end them all.
    KeepShells,
    /// Closing ends Patina while this many AI sessions hold a conversation that the case file
    /// could keep (`[agent] keep_history = ask`). Both answers go on closing: the first button
    /// ("Discard", the default) drops the conversation, the second saves it first.
    AiHistory(usize),
    /// Closing ends Patina while this many SSH tunnels run.
    Tunnels(usize),
}

/// The answer to the question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseMsg {
    /// Keep everything (the default).
    Cancel,
    Confirm,
    /// Close, and keep the held shells running in the background (`CloseWhy::KeepShells`).
    Keep,
}

/// The question in the header of the card.
pub fn question(why: &CloseWhy) -> String {
    match why {
        CloseWhy::Tab(name) => fill(
            tr("The tab “{name}” is protected. Close it anyway?"),
            &[("name", name)],
        ),
        CloseWhy::Tabs { protected: 1 } => {
            tr("One of these tabs is protected. Close them anyway?").to_owned()
        }
        CloseWhy::Tabs { protected } => fill(
            tr("{n} of these tabs are protected. Close them anyway?"),
            &[("n", &protected.to_string())],
        ),
        CloseWhy::Window { protected: 1 } => {
            tr("A protected tab is open. Close the window anyway?").to_owned()
        }
        CloseWhy::Window { protected } => fill(
            tr("{n} protected tabs are open. Close the window anyway?"),
            &[("n", &protected.to_string())],
        ),
        CloseWhy::Ended(name) => fill(
            tr("The shell in the protected tab “{name}” ended. Close the tab?"),
            &[("name", name)],
        ),
        CloseWhy::EndedMany(count) => fill(
            tr("The shells in {n} protected tabs ended. Close the tabs?"),
            &[("n", &count.to_string())],
        ),
        CloseWhy::Running(RunScope::Pane(program)) => fill(
            tr("“{program}” is still running in this pane. Close it anyway?"),
            &[("program", program)],
        ),
        CloseWhy::Running(RunScope::Tab(name)) => fill(
            tr("Programs are still running in the tab “{name}”. Close it anyway?"),
            &[("name", name)],
        ),
        CloseWhy::Running(RunScope::Tabs(1)) => {
            tr("Programs are still running in one of these tabs. Close them anyway?").to_owned()
        }
        CloseWhy::Running(RunScope::Tabs(count)) => fill(
            tr("Programs are still running in {n} tabs. Close them anyway?"),
            &[("n", &count.to_string())],
        ),
        CloseWhy::Running(RunScope::Window) => {
            tr("Programs are still running in this window. Close it anyway?").to_owned()
        }
        CloseWhy::KeepShells => tr("Keep your shells running?").to_owned(),
        CloseWhy::AiHistory(_) => crate::modules::ai::t("history-offer-question").to_owned(),
        CloseWhy::Tunnels(1) => tr("An SSH tunnel is active. Quit Patina and stop it?").to_owned(),
        CloseWhy::Tunnels(count) => fill(
            tr("{n} SSH tunnels are active. Quit Patina and stop them?"),
            &[("n", &count.to_string())],
        ),
    }
}

/// The labels of the two buttons: keep (the default), close.
pub fn buttons(why: &CloseWhy) -> (&'static str, &'static str) {
    match why {
        CloseWhy::Ended(_) => (tr("Keep tab"), tr("Close tab")),
        CloseWhy::EndedMany(_) => (tr("Keep tabs"), tr("Close tabs")),
        CloseWhy::Window { .. } | CloseWhy::Running(RunScope::Window) => {
            (tr("Cancel"), tr("Close window"))
        }
        CloseWhy::Tab(_) | CloseWhy::Running(RunScope::Tab(_)) => (tr("Cancel"), tr("Close tab")),
        CloseWhy::Tabs { .. } | CloseWhy::Running(RunScope::Tabs(_)) => {
            (tr("Cancel"), tr("Close tabs"))
        }
        CloseWhy::Running(RunScope::Pane(_)) => (tr("Cancel"), tr("Close pane")),
        CloseWhy::Tunnels(_) => (tr("Cancel"), tr("Quit Patina")),
        CloseWhy::KeepShells => (tr("Cancel"), tr("End all")),
        CloseWhy::AiHistory(_) => (tr("Discard"), tr("Save")),
    }
}

/// The card. `shown`: the control the keyboard focus ring is drawn on (keep, close).
pub fn confirm_dialog(
    pending: &PendingClose,
    anim: f32,
    shown: Option<usize>,
) -> Element<'_, CloseMsg> {
    let glyph = match pending.why {
        CloseWhy::Running(_) | CloseWhy::KeepShells | CloseWhy::AiHistory(_) => Glyph::Prompt,
        CloseWhy::Tunnels(_) => Glyph::Tunnel,
        _ => Glyph::Lock,
    };
    let mut hints = Vec::new();
    match pending.why {
        CloseWhy::Ended(_) => {
            hints.push(overlay::hint(tr(
                "Keeping the tab starts a new shell in it.",
            )));
        }
        CloseWhy::EndedMany(_) => {
            hints.push(overlay::hint(tr(
                "Keeping the tabs starts a new shell in each of them.",
            )));
        }
        CloseWhy::KeepShells => {
            hints.push(overlay::hint(tr(
                "Your shells can keep running in the background, ssh connections included. The next start of Patina brings them back with their tabs and output.",
            )));
        }
        CloseWhy::AiHistory(count) => {
            hints.push(overlay::hint(crate::modules::ai::tn(
                "history-quit-hint",
                count,
            )));
        }
        _ => {}
    }
    if !pending.running.is_empty() {
        hints.push(overlay::hint(running_hint(&pending.running)));
    }
    if pending.tunnels > 0 {
        hints.push(overlay::hint(fill(
            tr("Patina ends: the SSH tunnels that run stop too ({count})."),
            &[("count", &pending.tunnels.to_string())],
        )));
    }
    let keep = matches!(pending.why, CloseWhy::KeepShells).then(|| tr("Keep running"));
    // Saving a history is no danger: the second button is a plain one there.
    let close_kind = match pending.why {
        CloseWhy::AiHistory(_) => ButtonKind::Primary,
        _ => ButtonKind::Danger,
    };
    card(
        glyph,
        question(&pending.why),
        hints,
        Scope::CloseConfirm,
        buttons(&pending.why),
        close_kind,
        keep,
        anim,
        shown,
    )
}

/// A question card: the copper icon tile beside the question, `hints` below it, and Cancel
/// (`keep`) and the confirming Danger button (`close`) in the focus scope `scope`. A click
/// beside the card cancels. `shown`: the button the keyboard focus ring is drawn on.
pub fn confirm_card<'a>(
    glyph: Glyph,
    question: String,
    hints: Vec<Element<'a, CloseMsg>>,
    scope: Scope,
    (keep, close): (&'static str, &'static str),
    anim: f32,
    shown: Option<usize>,
) -> Element<'a, CloseMsg> {
    card(
        glyph,
        question,
        hints,
        scope,
        (keep, close),
        ButtonKind::Danger,
        None,
        anim,
        shown,
    )
}

/// [`confirm_card`], with a third, primary button `keep_running` after the others
/// (`CloseMsg::Keep`).
#[allow(
    clippy::too_many_arguments,
    reason = "the parts of one card, passed straight through"
)]
fn card<'a>(
    glyph: Glyph,
    question: String,
    hints: Vec<Element<'a, CloseMsg>>,
    scope: Scope,
    (keep, close): (&'static str, &'static str),
    close_kind: ButtonKind,
    keep_running: Option<&'static str>,
    anim: f32,
    shown: Option<usize>,
) -> Element<'a, CloseMsg> {
    let header = row![
        overlay::icon_tile(glyph, PillKind::Copper),
        text(question)
            .size(dim::font_heading())
            .font(fonts::UI_SEMIBOLD)
            .width(Length::Fill),
    ]
    .spacing(dim::space_l())
    .align_y(iced::Alignment::Center);
    let content = column![header].extend(hints).spacing(dim::space_xxl());
    let radius = dim::radius_button_large();
    let buttons = focus::scoped(scope, shown, || {
        row![
            iced::widget::space::horizontal(),
            focus::control(
                overlay::action(keep, ButtonKind::Secondary, Some(CloseMsg::Cancel)),
                Spec::press(Some(CloseMsg::Cancel)),
                radius
            ),
            focus::control(
                overlay::action(close, close_kind, Some(CloseMsg::Confirm)),
                Spec::press(Some(CloseMsg::Confirm)),
                radius
            ),
        ]
        .push(keep_running.map(|label| {
            focus::control(
                overlay::action(label, ButtonKind::Primary, Some(CloseMsg::Keep)),
                Spec::press(Some(CloseMsg::Keep)),
                radius,
            )
        }))
        .spacing(dim::space_m())
    });
    let card = overlay::card(content.push(buttons), CardKind::Panel, anim)
        .padding(dim::scaled(22.0))
        .width(Length::Fixed(dim::confirm_width()));
    // A click beside the card cancels.
    overlay::modal(card, Place::Center, Some(CloseMsg::Cancel), anim)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        State {
            tab: 3,
            position: Point::new(10.0, 40.0),
            pinned: false,
            protected: false,
            color: None,
            others: true,
            right: false,
            new_window: false,
            hosts: HostActions::default(),
            targets: 0,
            highlight: None,
        }
    }

    fn press(state: &mut State, named: Named) -> Step {
        key(state, &Key::Named(named), Modifiers::empty())
    }

    #[test]
    fn the_keyboard_walks_the_rows_and_the_swatches() {
        let mut state = state();
        let list = choices(&state);
        assert_eq!(list.len(), 1 + 5 + 7);
        assert_eq!(list[1], Some(Choice::Color(None)));
        assert_eq!(list[5], Some(Choice::Color(Some(TabColor::Red))));
        assert_eq!(list[9], None, "the only tab of its window: disabled");
        assert_eq!(list[11], None, "nothing to the right: disabled");
        assert_eq!(
            press(&mut state, Named::Enter),
            Step::Other,
            "nothing highlighted"
        );
        assert_eq!(press(&mut state, Named::ArrowDown), Step::Moved);
        assert_eq!(
            press(&mut state, Named::Enter),
            Step::Choose(Choice::Rename)
        );
        assert_eq!(press(&mut state, Named::ArrowRight), Step::Moved);
        assert_eq!(press(&mut state, Named::ArrowRight), Step::Moved);
        assert_eq!(
            press(&mut state, Named::Space),
            Step::Choose(Choice::Color(Some(TabColor::Verdigris)))
        );
        assert_eq!(press(&mut state, Named::End), Step::Moved);
        assert_eq!(press(&mut state, Named::Enter), Step::Choose(Choice::Close));
        assert_eq!(press(&mut state, Named::ArrowUp), Step::Moved);
        assert_eq!(
            press(&mut state, Named::Enter),
            Step::Choose(Choice::CloseOthers),
            "the disabled row is skipped"
        );
        assert_eq!(press(&mut state, Named::ArrowDown), Step::Moved);
        assert_eq!(press(&mut state, Named::ArrowDown), Step::Moved);
        assert_eq!(
            press(&mut state, Named::Enter),
            Step::Choose(Choice::Rename),
            "wraps"
        );
        assert_eq!(press(&mut state, Named::Escape), Step::Close);
        assert_eq!(press(&mut state, Named::Tab), Step::Other);
        assert_eq!(
            key(&mut state, &Key::Named(Named::ArrowDown), Modifiers::CTRL),
            Step::Other
        );
    }

    #[test]
    fn copy_host_names_has_a_row_after_duplicate_when_offered() {
        let mut state = state();
        assert!(!choices(&state).contains(&Some(Choice::CopyHosts)));
        let without = height(0, &state);
        state.hosts.copy = true;
        let list = choices(&state);
        assert_eq!(list[8], Some(Choice::Duplicate));
        assert_eq!(list[9], Some(Choice::CopyHosts));
        assert_eq!(list.len(), 1 + 5 + 8);
        assert!((height(0, &state) - without - dim::menu_row_height()).abs() < 0.01);
    }

    #[test]
    fn the_group_actions_have_rows_of_their_own() {
        let mut state = state();
        state.hosts.group = true;
        state.hosts.running = true;
        let list = choices(&state);
        assert_eq!(list.len(), 1 + 5 + 8 + 3);
        assert_eq!(list[9], Some(Choice::Group(GroupAction::ReconnectAll)));
        assert_eq!(list[10], None, "nothing ended: disabled");
        assert_eq!(list[11], Some(Choice::Group(GroupAction::DisconnectAll)));
        assert_eq!(list[12], Some(Choice::Failures));
        // Down from "Duplicate tab" reaches the group rows, the disabled one is skipped.
        state.highlight = Some(8);
        assert_eq!(press(&mut state, Named::ArrowDown), Step::Moved);
        assert_eq!(
            press(&mut state, Named::Enter),
            Step::Choose(Choice::Group(GroupAction::ReconnectAll))
        );
        assert_eq!(press(&mut state, Named::ArrowDown), Step::Moved);
        assert_eq!(
            press(&mut state, Named::Enter),
            Step::Choose(Choice::Group(GroupAction::DisconnectAll))
        );
        state.hosts.running = false;
        state.hosts.stopped = true;
        let list = choices(&state);
        assert_eq!(list[10], Some(Choice::Group(GroupAction::ReconnectEnded)));
        assert_eq!(list[11], None, "nothing runs: disabled");
        // The card is taller by the rows and their separator.
        let plain = height(0, &self::state());
        let rows = 4.0 * dim::menu_row_height() + separator_height();
        assert!((height(0, &state) - plain - rows).abs() < 0.01);
    }

    #[test]
    fn questions_name_what_closes() {
        assert!(question(&CloseWhy::Tab("Logs".into())).contains("Logs"));
        assert!(question(&CloseWhy::Tabs { protected: 3 }).contains('3'));
        assert!(question(&CloseWhy::Window { protected: 2 }).contains('2'));
        assert!(question(&CloseWhy::Ended("db".into())).contains("db"));
        assert!(question(&CloseWhy::EndedMany(2)).contains('2'));
        assert_eq!(buttons(&CloseWhy::EndedMany(2)).0, "Keep tabs");
        assert_eq!(buttons(&CloseWhy::Ended(String::new())).0, "Keep tab");
        assert_eq!(buttons(&CloseWhy::Tab(String::new())).0, "Cancel");
        assert!(question(&CloseWhy::Tunnels(1)).contains("An SSH tunnel"));
        assert!(question(&CloseWhy::Tunnels(3)).contains('3'));
        assert_eq!(buttons(&CloseWhy::Tunnels(2)).1, "Quit Patina");
    }

    #[test]
    fn the_menu_and_the_card_build_in_every_scheme() {
        use crate::colors::{self, Scheme};
        let _ = crate::view::measure_cell(14.0);
        let keymap = Keymap::default();
        for scheme in crate::schemes::BUILT_IN {
            colors::set_scheme(scheme);
            for scale in [70, 200] {
                dim::with_ui_scale(scale, || {
                    for highlight in [None, Some(0), Some(3), Some(11)] {
                        let mut state = state();
                        state.highlight = highlight;
                        state.color = Some(TabColor::Blue);
                        let _ = overlay(state, &keymap, 1.0, Vec::new());
                        state.new_window = true;
                        state.targets = 2;
                        let target = |number| Target {
                            number,
                            title: "vim".into(),
                        };
                        let _ = overlay(state, &keymap, 1.0, vec![target(1), target(3)]);
                        state.hosts.group = true;
                        state.hosts.running = true;
                        let _ = overlay(state, &keymap, 1.0, Vec::new());
                    }
                    for why in [
                        CloseWhy::Tab("a".into()),
                        CloseWhy::Tabs { protected: 2 },
                        CloseWhy::Window { protected: 1 },
                        CloseWhy::Ended("b".into()),
                        CloseWhy::EndedMany(3),
                        CloseWhy::Tunnels(2),
                    ] {
                        let mut pending = PendingClose::new(vec![1], why);
                        let _ = confirm_dialog(&pending, 1.0, Some(0));
                        pending.tunnels = 1;
                        let _ = confirm_dialog(&pending, 1.0, Some(0));
                    }
                    for color in TabColor::ALL {
                        let _ = color_of(color);
                    }
                });
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
    }

    #[test]
    fn running_programs_get_their_own_question_and_buttons() {
        let pane = CloseWhy::Running(RunScope::Pane("vim".into()));
        assert_eq!(
            question(&pane),
            "“vim” is still running in this pane. Close it anyway?"
        );
        assert_eq!(buttons(&pane), ("Cancel", "Close pane"));
        let tab = CloseWhy::Running(RunScope::Tab("build".into()));
        assert_eq!(buttons(&tab), ("Cancel", "Close tab"));
        assert!(question(&tab).contains("“build”"));
        assert_eq!(
            buttons(&CloseWhy::Running(RunScope::Tabs(2))),
            ("Cancel", "Close tabs")
        );
        assert_eq!(
            buttons(&CloseWhy::Running(RunScope::Window)),
            ("Cancel", "Close window")
        );
        let names: Vec<String> = ["a", "b", "c", "d", "e", "f", "g"]
            .iter()
            .map(|name| (*name).to_owned())
            .collect();
        assert_eq!(running_hint(&names[..2]), "Still running: a, b");
        assert_eq!(
            running_hint(&names),
            "Still running: a, b, c, d, e and 2 more"
        );
        // One tab of several, in either language.
        let one = CloseWhy::Running(RunScope::Tabs(1));
        for lang in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_language(lang);
            let text = question(&one);
            assert!(
                !text.contains("1 tabs") && !text.contains("1 Tabs"),
                "{text}"
            );
            assert!(!running_hint(&names).contains(", und"));
        }
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert_eq!(
            question(&one),
            "Programs are still running in one of these tabs. Close them anyway?"
        );
        let pending = PendingClose::new(vec![1], tab).running(names);
        let _ = confirm_dialog(&pending, 1.0, None);
    }
}
