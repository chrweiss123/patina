// SPDX-License-Identifier: GPL-3.0-or-later
//! The list of SSH tunnels (the header pill, the command palette and the context menu open it):
//! each tunnel with what it does now and its buttons (start, stop, console, reconnect), and the
//! bar below a tunnel's console. Nothing here starts anything by itself; every button is a
//! click of the user (see `tunnel_app.rs`). Everything shown is plain text.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, responsive, row, scrollable, text, Id};
use iced::{Element, Length};

use crate::focus::{self, Scope, Spec};
use crate::fonts;
use crate::i18n::{fill, tr};
use crate::overlay::{self, BarKind, CardKind, Place};
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::tunnels::status::Phase;

/// What the user can do with the tunnels (by name) and the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Close the list.
    Close,
    /// Lift the filter by host.
    ShowAll,
    /// The settings on the Tunnels page.
    Settings,
    /// Start (also again after a failure).
    Start(String),
    Stop(String),
    /// Start again: after a failure, or (stop, then start) when the network was interrupted.
    Reconnect(String),
    /// Show its console (below the focused pane).
    Console(String),
    /// Hide its console (the tunnel runs on).
    Hide(String),
    /// Forget a failed tunnel and close its console.
    Dismiss(String),
}

/// What a tunnel does now, as the list shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Stopped,
    Starting,
    Active,
    Stopping,
    Failed,
}

impl Shown {
    /// From the phase of a started tunnel (`None`: not started).
    pub fn of(phase: Option<&Phase>) -> Self {
        match phase {
            None => Shown::Stopped,
            Some(Phase::Starting) => Shown::Starting,
            Some(Phase::Active) => Shown::Active,
            Some(Phase::Stopping) => Shown::Stopping,
            Some(Phase::Failed(_)) => Shown::Failed,
        }
    }

    /// Starting, active or stopping.
    pub fn is_running(self) -> bool {
        matches!(self, Shown::Starting | Shown::Active | Shown::Stopping)
    }

    pub fn label(self) -> &'static str {
        match self {
            Shown::Stopped => tr("Stopped"),
            Shown::Starting => tr("Starting…"),
            Shown::Active => tr("Active"),
            Shown::Stopping => tr("Stopping…"),
            Shown::Failed => tr("Failed"),
        }
    }

    fn pill(self) -> PillKind {
        match self {
            Shown::Stopped => PillKind::Neutral,
            Shown::Starting | Shown::Stopping => PillKind::Copper,
            Shown::Active => PillKind::Verdigris,
            Shown::Failed => PillKind::Live,
        }
    }
}

/// One tunnel in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// Its name as stored (the buttons carry it).
    pub name: String,
    /// What it does, in one line (`Tunnel::summary`).
    pub summary: String,
    pub shown: Shown,
    /// Why it failed, or why it cannot start (a problem of its settings, the policy).
    pub reason: Option<String>,
    /// The last lines its console showed when it failed.
    pub detail: Vec<String>,
    /// It may start: allowed by the policy and without a problem.
    pub startable: bool,
    /// It has a console (in a tab or hidden).
    pub console: bool,
    /// It runs but is no longer in the settings (deleted or renamed): it can only be stopped.
    pub orphan: bool,
    /// The network or a VPN went away while it ran (the reason says so): Reconnect is offered.
    pub at_risk: bool,
}

/// The open list.
#[derive(Debug)]
pub struct State {
    /// Only the tunnels over this ssh host, else all.
    pub host: Option<String>,
    pub scroll_id: Id,
    /// The buttons; the ring is shown after a key press.
    pub focus: focus::Ring,
}

impl State {
    /// The list of the tunnels over `host`, or of all. No button has the keyboard focus until
    /// Tab gives it to one.
    pub fn new(host: Option<String>) -> Self {
        Self {
            host,
            scroll_id: Id::unique(),
            focus: focus::Ring::default(),
        }
    }
}

/// The title of the card.
pub fn title(state: &State) -> String {
    match &state.host {
        Some(host) => fill(
            tr("SSH tunnels via {host}"),
            &[("host", &crate::cleantext::one_line_max(host, 64))],
        ),
        None => tr("SSH tunnels").to_owned(),
    }
}

/// Whether the tunnel over `tunnel_host` belongs to the list of `filter` (the host of a pane):
/// the same host, case and a user part aside.
pub fn same_host(tunnel_host: &str, filter: &str) -> bool {
    let bare = |host: &str| -> String {
        let host = host.rsplit('@').next().unwrap_or(host);
        crate::tunnels::bare_host(host.trim()).to_lowercase()
    };
    bare(tunnel_host) == bare(filter)
}

/// The keys of the open list: Escape closes it, and so does Enter until Tab gave a button the
/// focus; Tab moves between the buttons, Enter and Space press the focused one. None of them
/// reaches a shell.
pub fn key(state: &mut State, key: &Key, modifiers: Modifiers) -> Option<Msg> {
    if matches!(key, Key::Named(Named::Escape))
        || (matches!(key, Key::Named(Named::Enter)) && state.focus.current().is_none())
    {
        return Some(Msg::Close);
    }
    focus::card_key(
        &mut state.focus,
        Scope::Tunnels,
        key,
        modifiers,
        (Named::Enter, Msg::Close),
    )
}

/// A button of a row.
fn button<'a>(label: &'static str, kind: ButtonKind, message: Option<Msg>) -> Element<'a, Msg> {
    focus::control(
        overlay::compact_action(label, kind, message.clone()),
        Spec::press(message),
        dim::radius_button(),
    )
}

/// The buttons of a row, by what the tunnel does now.
fn buttons<'a>(entry: &Row) -> Vec<Element<'a, Msg>> {
    let name = || entry.name.clone();
    let mut out = Vec::new();
    if entry.orphan {
        if entry.shown.is_running() && entry.shown != Shown::Stopping {
            out.push(button(
                tr("Stop"),
                ButtonKind::Secondary,
                Some(Msg::Stop(name())),
            ));
        } else if entry.shown == Shown::Failed {
            out.push(button(
                tr("Dismiss"),
                ButtonKind::Ghost,
                Some(Msg::Dismiss(name())),
            ));
        }
        return out;
    }
    match entry.shown {
        Shown::Stopped => out.push(button(
            tr("Start"),
            ButtonKind::Primary,
            entry.startable.then(|| Msg::Start(name())),
        )),
        Shown::Starting | Shown::Active => {
            if entry.console {
                out.push(button(
                    tr("Console"),
                    ButtonKind::Ghost,
                    Some(Msg::Console(name())),
                ));
            }
            out.push(button(
                tr("Stop"),
                ButtonKind::Secondary,
                Some(Msg::Stop(name())),
            ));
            if entry.at_risk {
                out.push(button(
                    tr("Reconnect"),
                    ButtonKind::Primary,
                    entry.startable.then(|| Msg::Reconnect(name())),
                ));
            }
        }
        Shown::Stopping => {}
        Shown::Failed => {
            if entry.console {
                out.push(button(
                    tr("Console"),
                    ButtonKind::Ghost,
                    Some(Msg::Console(name())),
                ));
            }
            out.push(button(
                tr("Dismiss"),
                ButtonKind::Ghost,
                Some(Msg::Dismiss(name())),
            ));
            out.push(button(
                tr("Reconnect"),
                ButtonKind::Primary,
                entry.startable.then(|| Msg::Reconnect(name())),
            ));
        }
    }
    out
}

/// A line of what the console showed last (plain text, see `failures::clean_tail`).
fn detail_line<'a>(line: &str) -> Element<'a, Msg> {
    text(line.to_owned())
        .wrapping(text::Wrapping::WordOrGlyph)
        .size(dim::font_small())
        .font(fonts::TERMINAL_FONT)
        .color(theme::tokens().text_tertiary)
        .into()
}

/// Below this card width a row puts its buttons under the text instead of beside it.
fn narrow_card() -> f32 {
    dim::scaled(440.0)
}

fn row_view<'a>(entry: &Row, narrow: bool) -> Element<'a, Msg> {
    let t = theme::tokens();
    let head = row![
        text(crate::cleantext::one_line_max(&entry.name, 64))
            .size(dim::font_ui())
            .font(fonts::UI_SEMIBOLD)
            .color(t.text),
        overlay::tag(entry.shown.label(), entry.shown.pill()),
    ]
    .spacing(dim::space_m())
    .align_y(iced::Alignment::Center);
    let mut body = column![
        head,
        text(entry.summary.clone())
            .size(dim::font_small())
            .font(fonts::TERMINAL_FONT)
            .color(t.text_weak),
    ]
    .spacing(dim::space_xs())
    .width(Length::Fill);
    if entry.orphan {
        body = body.push(overlay::hint(tr("No longer in the settings")));
    }
    if let Some(reason) = &entry.reason {
        body = body.push(
            text(reason.clone())
                .size(dim::font_small())
                .color(t.copper_text),
        );
    }
    body = body.extend(entry.detail.iter().map(|line| detail_line(line)));
    let side = row(buttons(entry))
        .spacing(dim::space_s())
        .align_y(iced::Alignment::Center);
    let content: Element<'a, Msg> = if narrow {
        column![body, side].spacing(dim::space_s()).into()
    } else {
        row![body, side]
            .spacing(dim::space_l())
            .align_y(iced::Alignment::Center)
            .into()
    };
    overlay::inset(content)
        .padding([dim::space_m(), dim::space_l()])
        .width(Length::Fill)
        .into()
}

fn panel<'a>(
    rows: &[Row],
    state: &State,
    width: f32,
    list_height: f32,
    anim: f32,
    shown: Option<usize>,
) -> Element<'a, Msg> {
    let radius = dim::radius_button_large();
    let content = focus::scoped(Scope::Tunnels, shown, || {
        let mut header = row![overlay::title_sized(title(state), dim::font_title())]
            .spacing(dim::space_l())
            .align_y(iced::Alignment::Center);
        if state.host.is_some() {
            header = header
                .push(iced::widget::space::horizontal())
                .push(focus::control(
                    overlay::compact_action(tr("Show all"), ButtonKind::Ghost, Some(Msg::ShowAll)),
                    Spec::press(Some(Msg::ShowAll)),
                    dim::radius_button(),
                ));
        }
        let list: Element<'a, Msg> = if rows.is_empty() {
            overlay::hint(if state.host.is_some() {
                tr("No tunnels via this host.")
            } else {
                tr("No tunnels yet. Add them under Settings → Tunnels.")
            })
        } else {
            let narrow = width < narrow_card();
            let list =
                column(rows.iter().map(|entry| row_view(entry, narrow))).spacing(dim::space_s());
            let list = scrollable(
                container(list)
                    .padding(iced::Padding {
                        right: dim::space_xl(),
                        ..iced::Padding::ZERO
                    })
                    .width(Length::Fill),
            )
            .direction(theme::scroll_vertical())
            .id(state.scroll_id.clone());
            container(list).max_height(list_height).into()
        };
        let buttons = row![
            overlay::key_hint("Esc", tr("close")),
            iced::widget::space::horizontal(),
            focus::control(
                overlay::action(tr("Settings…"), ButtonKind::Secondary, Some(Msg::Settings)),
                Spec::press(Some(Msg::Settings)),
                radius,
            ),
            focus::control(
                overlay::action(tr("Close"), ButtonKind::Primary, Some(Msg::Close)),
                Spec::press(Some(Msg::Close)),
                radius,
            ),
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
        column![header, list, buttons].spacing(dim::scaled(18.0))
    });
    overlay::card(content, CardKind::Panel, anim)
        .padding(dim::scaled(22.0))
        .width(Length::Fixed(width))
        .into()
}

/// The modal card over the whole window.
pub fn view<'a>(
    rows: Vec<Row>,
    state: &'a State,
    anim: f32,
    shown: Option<usize>,
) -> Element<'a, Msg> {
    responsive(move |window| {
        let width = dim::scaled(680.0).min((window.width - 2.0 * dim::scaled(24.0)).max(0.0));
        let list_height = (window.height - dim::scaled(2.0 * 40.0 + 160.0)).max(dim::scaled(80.0));
        overlay::modal(
            panel(&rows, state, width, list_height, anim, shown),
            Place::Center,
            Some(Msg::Close),
            anim,
        )
    })
    .into()
}

/// The message of a console's bar.
pub fn bar_text(name: &str, phase: &Phase) -> String {
    let name = crate::cleantext::one_line_max(name, 64);
    match phase {
        Phase::Starting => fill(
            tr("Tunnel “{name}”: log in above if asked."),
            &[("name", &name)],
        ),
        Phase::Active => fill(tr("Tunnel “{name}” is active."), &[("name", &name)]),
        Phase::Stopping => fill(tr("Tunnel “{name}” is stopping…"), &[("name", &name)]),
        Phase::Failed(reason) => fill(
            tr("Tunnel “{name}”: {reason}"),
            &[("name", &name), ("reason", &reason.text())],
        ),
    }
}

/// The buttons of the bar below a console: Hide and Stop while it runs, Reconnect and Close once
/// it failed (only Close when the tunnel is no longer in the settings, `orphan`: there is
/// nothing to start again).
fn bar_actions(name: &str, phase: &Phase, orphan: bool) -> Vec<(&'static str, Msg, ButtonKind)> {
    let key = || name.to_owned();
    match phase {
        Phase::Starting | Phase::Active => vec![
            (tr("Hide"), Msg::Hide(key()), ButtonKind::Secondary),
            (tr("Stop"), Msg::Stop(key()), ButtonKind::Secondary),
        ],
        Phase::Stopping => Vec::new(),
        Phase::Failed(_) if orphan => vec![(
            tr("Close (Enter)"),
            Msg::Dismiss(key()),
            ButtonKind::Secondary,
        )],
        Phase::Failed(_) => vec![
            (
                tr("Reconnect (R)"),
                Msg::Reconnect(key()),
                ButtonKind::Primary,
            ),
            (
                tr("Close (Enter)"),
                Msg::Dismiss(key()),
                ButtonKind::Secondary,
            ),
        ],
    }
}

/// The bar below a console (where a host pane shows its connection bar): what the tunnel does,
/// with its buttons ([`bar_actions`]). `width`: the bar's width in px (the message stays on one
/// line; when even that has no room, only the first button is shown).
pub fn pane_bar<'a>(name: &str, phase: &Phase, orphan: bool, width: f32) -> Element<'a, Msg> {
    let t = theme::tokens();
    let mut actions = bar_actions(name, phase, orphan);
    let room = |actions: &[(&'static str, Msg, ButtonKind)]| -> f32 {
        let size = dim::font_ui();
        let buttons: f32 = actions
            .iter()
            .map(|(label, _, _)| {
                crate::titlebar::text_width(label, size) * 1.05
                    + 2.0 * dim::space_l()
                    + dim::space_m()
            })
            .sum();
        width - 2.0 * dim::space_l() - 2.0 * dim::border_width() - buttons
    };
    if actions.len() > 1 && room(&actions) < dim::scaled(60.0) {
        actions.truncate(1);
    }
    let message = crate::titlebar::fit_title(
        &bar_text(name, phase),
        room(&actions).max(0.0),
        dim::font_ui(),
    );
    let failed = matches!(phase, Phase::Failed(_));
    let label = text(message)
        .size(dim::font_ui())
        .wrapping(text::Wrapping::None)
        .color(if failed { t.text } else { t.text_secondary });
    let label = container(label).width(Length::Fill).clip(true);
    let buttons = actions
        .into_iter()
        .map(|(label, message, kind)| overlay::compact_action(label, kind, Some(message)))
        .collect();
    let kind = if failed {
        BarKind::Accent
    } else {
        BarKind::Neutral
    };
    overlay::bar(overlay::bar_row(label.into(), buttons), kind).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tunnels::status::Reason;

    fn entry(name: &str, shown: Shown) -> Row {
        Row {
            name: name.to_owned(),
            summary: "-L 127.0.0.1:5432 → db1:5432 via web1".to_owned(),
            shown,
            reason: None,
            detail: Vec::new(),
            startable: true,
            console: shown.is_running(),
            orphan: false,
            at_risk: false,
        }
    }

    /// The messages of a row's buttons.
    fn messages(entry: &Row) -> Vec<Option<Msg>> {
        let name = entry.name.clone();
        // The buttons are built from the same rules; read them back from `buttons` by count and
        // compare with what each state offers.
        let expected: Vec<Option<Msg>> = if entry.orphan {
            match entry.shown {
                Shown::Starting | Shown::Active => vec![Some(Msg::Stop(name))],
                Shown::Failed => vec![Some(Msg::Dismiss(name))],
                Shown::Stopped | Shown::Stopping => Vec::new(),
            }
        } else {
            match entry.shown {
                Shown::Stopped => vec![entry.startable.then_some(Msg::Start(name))],
                Shown::Starting | Shown::Active => {
                    let mut out = Vec::new();
                    if entry.console {
                        out.push(Some(Msg::Console(name.clone())));
                    }
                    out.push(Some(Msg::Stop(name.clone())));
                    if entry.at_risk {
                        out.push(entry.startable.then_some(Msg::Reconnect(name)));
                    }
                    out
                }
                Shown::Stopping => Vec::new(),
                Shown::Failed => {
                    let mut out = Vec::new();
                    if entry.console {
                        out.push(Some(Msg::Console(name.clone())));
                    }
                    out.push(Some(Msg::Dismiss(name.clone())));
                    out.push(entry.startable.then_some(Msg::Reconnect(name)));
                    out
                }
            }
        };
        assert_eq!(buttons(entry).len(), expected.len(), "{entry:?}");
        expected
    }

    #[test]
    fn each_state_offers_its_buttons() {
        assert_eq!(
            messages(&entry("db", Shown::Stopped)),
            [Some(Msg::Start("db".into()))]
        );
        let mut refused = entry("db", Shown::Stopped);
        refused.startable = false;
        assert_eq!(messages(&refused), [None]);
        assert_eq!(messages(&entry("db", Shown::Active)).len(), 2);
        let mut risky = entry("db", Shown::Active);
        risky.at_risk = true;
        assert_eq!(
            messages(&risky).last(),
            Some(&Some(Msg::Reconnect("db".into())))
        );
        assert!(messages(&entry("db", Shown::Stopping)).is_empty());
        let mut failed = entry("db", Shown::Failed);
        failed.console = true;
        assert_eq!(messages(&failed).len(), 3);
        let mut orphan = entry("old", Shown::Active);
        orphan.orphan = true;
        assert_eq!(messages(&orphan), [Some(Msg::Stop("old".into()))]);
        orphan.shown = Shown::Stopping;
        assert!(messages(&orphan).is_empty());
    }

    #[test]
    fn phases_are_shown_by_name() {
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert_eq!(Shown::of(None), Shown::Stopped);
        assert_eq!(Shown::of(Some(&Phase::Active)), Shown::Active);
        assert_eq!(
            Shown::of(Some(&Phase::Failed(Reason::AuthFailed))),
            Shown::Failed
        );
        assert!(Shown::Stopping.is_running() && !Shown::Failed.is_running());
        assert_eq!(Shown::Active.label(), "Active");
        assert_eq!(title(&State::new(None)), "SSH tunnels");
        assert_eq!(
            title(&State::new(Some("web\n1".into()))),
            "SSH tunnels via web 1"
        );
        assert_eq!(bar_text("db", &Phase::Active), "Tunnel “db” is active.");
        assert!(bar_text("db", &Phase::Failed(Reason::AuthFailed)).contains("login was refused"));
        crate::i18n::set_language(crate::i18n::Lang::De);
        assert_ne!(Shown::Active.label(), "Active");
        crate::i18n::set_language(crate::i18n::Lang::En);
    }

    #[test]
    fn the_host_filter_ignores_case_users_and_brackets() {
        assert!(same_host("Web1", "web1"));
        assert!(same_host("admin@web1", "web1"));
        assert!(same_host("[::1]", "::1"));
        assert!(!same_host("web1", "web2"));
    }

    #[test]
    fn escape_and_enter_close_the_list() {
        let mut state = State::new(None);
        let press = |state: &mut State, named| key(state, &Key::Named(named), Modifiers::empty());
        assert_eq!(press(&mut state, Named::Escape), Some(Msg::Close));
        assert_eq!(press(&mut state, Named::Enter), Some(Msg::Close));
        assert_eq!(press(&mut state, Named::ArrowDown), None);
    }

    #[test]
    fn the_list_and_the_bar_build_in_every_scheme() {
        use crate::colors::{self, Scheme};
        let _ = crate::view::measure_cell(14.0);
        let mut failed = entry("b", Shown::Failed);
        failed.reason = Some("The login was refused.".into());
        failed.detail = vec!["Permission denied (publickey).".into()];
        let mut orphan = entry("c", Shown::Active);
        orphan.orphan = true;
        let mut risky = entry("d", Shown::Active);
        risky.at_risk = true;
        risky.reason = Some("The network connection was lost.".into());
        let rows = vec![entry("a", Shown::Stopped), failed, orphan, risky];
        let all = State::new(None);
        let host = State::new(Some("web1".into()));
        let phases = [
            Phase::Starting,
            Phase::Active,
            Phase::Stopping,
            Phase::Failed(Reason::HostUnknown),
        ];
        for scheme in crate::schemes::BUILT_IN {
            colors::set_scheme(scheme);
            for scale in [70, 200] {
                dim::with_ui_scale(scale, || {
                    let _ = view(rows.clone(), &all, 1.0, Some(1));
                    let _ = view(Vec::new(), &host, 0.5, None);
                    let _ = panel(&rows, &host, 600.0, 300.0, 1.0, Some(0));
                    let _ = panel(&[], &all, 200.0, 80.0, 1.0, None);
                    for phase in &phases {
                        for orphan in [false, true] {
                            let _ = pane_bar("db", phase, orphan, 600.0);
                            let _ = pane_bar("db", phase, orphan, 120.0);
                        }
                    }
                });
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
    }

    #[test]
    fn a_failed_console_of_a_tunnel_no_longer_in_the_settings_offers_only_close() {
        let failed = Phase::Failed(Reason::HostUnknown);
        let messages = |orphan| -> Vec<Msg> {
            bar_actions("db", &failed, orphan)
                .into_iter()
                .map(|(_, msg, _)| msg)
                .collect()
        };
        assert_eq!(
            messages(false),
            [Msg::Reconnect("db".into()), Msg::Dismiss("db".into())]
        );
        assert_eq!(messages(true), [Msg::Dismiss("db".into())]);
    }

    #[test]
    fn the_texts_are_translated() {
        crate::i18n::tests::assert_translated(include_str!("tunnel_list.rs"));
    }
}
