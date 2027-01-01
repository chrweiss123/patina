// SPDX-License-Identifier: GPL-3.0-or-later
//! The connection of a pane started for a host (ssh/tsh): what it was started
//! with, whether it runs, and the bar a pane shows when it does not.
//!
//! A [`Launch`] keeps host, user and connection type only, never an argument
//! vector: every (re)connect builds the command again through
//! [`crate::hosts::command`], which validates host and user again.

use crate::present_view::text;
use iced::widget::container;
use iced::{Element, Length};

use crate::hosts::{self, Connect, Host, SourceId};
use crate::i18n::{fill, tr};
use crate::overlay::{self, BarKind};
use crate::session::PaneId;
use crate::theme::{self, ButtonKind};
use crate::titlebar;

/// What a pane connects to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    /// Host name as the user chose it (IPv6 possibly in brackets).
    pub host: String,
    /// Login passed to ssh/tsh with `-l`; `None` leaves it to ssh/tsh (and to
    /// `~/.ssh/config`).
    pub user: Option<String>,
    pub connect: Connect,
    /// `-J` and `-i` taken over from a typed ssh command (see `App::menu_host_ssh`). Not kept
    /// in session files: a restored pane connects as the plain host.
    pub extras: hosts::SshExtras,
}

impl Launch {
    /// The launch as a host, for `hosts::command` and the history.
    pub fn host(&self) -> Host {
        Host {
            name: self.host.clone(),
            user: self.user.clone(),
            source: SourceId::History,
            connect: self.connect,
        }
    }

    /// Program and arguments, validated again by `hosts::command`.
    pub fn command(&self) -> Result<(String, Vec<String>), String> {
        hosts::command_with(&self.host(), self.user.as_deref(), &self.extras)
    }

    /// `user@host`, or `host` without a user.
    pub fn title(&self) -> String {
        self.host().target()
    }

    /// The target as the connection bar shows it: with the warning for telnet, so the user sees
    /// it before pressing Connect (a telnet pane never connects by itself, see
    /// `App::spawn_member`).
    pub fn bar_title(&self) -> String {
        if self.connect.unencrypted() {
            fill(
                tr("{host} – Telnet, unencrypted"),
                &[("host", &self.title())],
            )
        } else {
            self.title()
        }
    }
}

/// State of a pane's connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// The process runs (every shell pane is always `Running`).
    #[default]
    Running,
    /// The program ended; its output stays visible. `code` is `None` when it was
    /// ended by a signal.
    Ended { code: Option<i32> },
    /// Not connected yet (restored session): an idle terminal without a process.
    Disconnected,
}

impl Status {
    /// Whether the pane has a live process that may receive input.
    pub fn is_running(self) -> bool {
        self == Self::Running
    }
}

/// Buttons of the connection bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Start the ended connection again in the same pane.
    Reconnect(PaneId),
    /// Close the pane of an ended connection.
    Close(PaneId),
    /// Connect a disconnected pane.
    Connect(PaneId),
    /// Connect every disconnected or ended pane of the pane's tab or group.
    ConnectAll(PaneId),
    /// Connect a running pane again (the network went away: its connection may be broken).
    ReconnectRunning(PaneId),
    /// Take the network warning of a running pane away.
    Dismiss(PaneId),
}

/// What a pane does with a key while it is not running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCommand {
    Reconnect,
    Close,
    Connect,
    /// The key is swallowed: nothing reaches the ended or missing process.
    Nothing,
}

/// The key commands of a pane that is not running: ended, R reconnects and
/// Enter or Escape close; disconnected, Enter connects and Escape does nothing
/// (a restored group should not lose panes to a stray Escape).
pub fn key_command(
    status: Status,
    key: &iced::keyboard::Key,
    modifiers: iced::keyboard::Modifiers,
) -> KeyCommand {
    use iced::keyboard::key::Named;
    use iced::keyboard::Key;
    let plain = !modifiers.control() && !modifiers.alt() && !modifiers.logo();
    let is_r = matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("r"));
    match status {
        Status::Running => KeyCommand::Nothing,
        Status::Ended { .. } if plain && is_r => KeyCommand::Reconnect,
        Status::Ended { .. }
            if plain && matches!(key, Key::Named(Named::Enter | Named::Escape)) =>
        {
            KeyCommand::Close
        }
        Status::Disconnected if plain && matches!(key, Key::Named(Named::Enter)) => {
            KeyCommand::Connect
        }
        _ => KeyCommand::Nothing,
    }
}

/// "Connection ended (exit code N)", or without the code after a signal.
pub fn ended_text(code: Option<i32>) -> String {
    match code {
        Some(code) => fill(
            tr("Connection ended (exit code {code})"),
            &[("code", &code.to_string())],
        ),
        None => tr("Connection ended").to_owned(),
    }
}

/// "Disconnected – <target>".
pub fn disconnected_text(target: &str) -> String {
    fill(tr("Disconnected – {host}"), &[("host", target)])
}

/// The bar at the bottom of a pane that is not running, `None` while it runs.
/// `target` is the launch title; `connect_all` offers "Connect all" (the pane
/// belongs to a group, or its tab has several such panes). The terminal above
/// it shrinks by the bar's height. `width` is the bar's width in px: the message
/// stays on one line ("…" when cut), and when even a short message has no room
/// only the primary button is shown (its key keeps working, see [`key_command`]).
pub fn bar<'a>(
    id: PaneId,
    status: Status,
    target: &str,
    connect_all: bool,
    width: f32,
) -> Option<Element<'a, Msg>> {
    let t = theme::tokens();
    // A message that does not fit gives way to its short form ("Connection ended", without
    // the exit code) before it is cut.
    let mut short = None;
    let (message, mut actions): (String, Vec<(&'static str, Msg, bool)>) = match status {
        Status::Running => return None,
        Status::Ended { code } => (
            {
                if code.is_some() {
                    short = Some(ended_text(None));
                }
                ended_text(code)
            },
            vec![
                (tr("Reconnect (R)"), Msg::Reconnect(id), true),
                (tr("Close (Enter)"), Msg::Close(id), false),
            ],
        ),
        Status::Disconnected => {
            let mut actions = vec![(tr("Connect"), Msg::Connect(id), true)];
            if connect_all {
                actions.push((tr("Connect all"), Msg::ConnectAll(id), false));
            }
            (disconnected_text(target), actions)
        }
    };
    let labels = |actions: &[(&'static str, Msg, bool)]| -> Vec<&'static str> {
        actions.iter().map(|(label, _, _)| *label).collect()
    };
    if actions.len() > 1 && message_room(&labels(&actions), width) < theme::dim::scaled(60.0) {
        actions.retain(|(_, _, primary)| *primary);
    }
    let shown = fitted(&message, short.as_deref(), &labels(&actions), width);
    let ended = matches!(status, Status::Ended { .. });
    let label = text(shown)
        .size(theme::dim::font_ui())
        .wrapping(text::Wrapping::None)
        .color(if ended { t.text } else { t.text_secondary });
    // Clipped as well, in case the estimate is a few px short.
    let label = container(label).width(Length::Fill).clip(true);
    let buttons = actions
        .into_iter()
        .map(|(label, message, primary)| action(label, message, primary))
        .collect();
    let kind = if ended {
        BarKind::Accent
    } else {
        BarKind::Neutral
    };
    Some(overlay::bar(overlay::bar_row(label.into(), buttons), kind).into())
}

/// The bar of a running connection that may be broken (the network or a VPN went away):
/// `text` says why, Reconnect starts it again in the pane (only on a click), Dismiss takes the
/// bar away. `width` as in [`bar`].
pub fn warning_bar<'a>(id: PaneId, text: &str, width: f32) -> Element<'a, Msg> {
    let message = fill(
        tr("{cause} The connection may be broken."),
        &[("cause", text)],
    );
    let mut actions = vec![
        (tr("Reconnect"), Msg::ReconnectRunning(id), true),
        (tr("Dismiss"), Msg::Dismiss(id), false),
    ];
    let labels = |actions: &[(&'static str, Msg, bool)]| -> Vec<&'static str> {
        actions.iter().map(|(label, _, _)| *label).collect()
    };
    if message_room(&labels(&actions), width) < theme::dim::scaled(60.0) {
        actions.truncate(1);
    }
    let shown = fitted(&message, Some(text), &labels(&actions), width);
    let label = text_widget(shown);
    let buttons = actions
        .into_iter()
        .map(|(label, message, primary)| action(label, message, primary))
        .collect();
    overlay::bar(overlay::bar_row(label, buttons), BarKind::Accent).into()
}

/// The one-line message of a bar (clipped, in case the estimate is a few px short).
fn text_widget<'a>(shown: String) -> Element<'a, Msg> {
    let label = text(shown)
        .size(theme::dim::font_ui())
        .wrapping(text::Wrapping::None)
        .color(theme::tokens().text);
    container(label).width(Length::Fill).clip(true).into()
}

/// The px left for the message beside the buttons `labels` in a bar `width` px wide.
fn message_room(labels: &[&str], width: f32) -> f32 {
    use theme::dim;
    let size = dim::font_ui();
    // Semibold labels are a little wider than the estimate; each button has its
    // padding, the row its gaps.
    let buttons: f32 = labels
        .iter()
        .map(|label| {
            titlebar::text_width(label, size) * 1.05 + 2.0 * dim::space_l() + dim::space_m()
        })
        .sum();
    width - 2.0 * dim::space_l() - 2.0 * dim::border_width() - buttons
}

/// The message as it fits beside the buttons `labels` in a bar `width` px wide (one line,
/// "…" when cut). When it would be cut, its `short` form is used, cut in turn if needed.
fn fitted(message: &str, short: Option<&str>, labels: &[&str], width: f32) -> String {
    let room = message_room(labels, width).max(0.0);
    let size = theme::dim::font_ui();
    let full = titlebar::fit_title(message, room, size);
    match short {
        Some(short) if full != message => titlebar::fit_title(short, room, size),
        _ => full,
    }
}

/// A bar button: the primary one filled with the accent.
fn action<'a>(label: &'static str, message: Msg, primary: bool) -> Element<'a, Msg> {
    overlay::compact_action(
        label,
        if primary {
            ButtonKind::Primary
        } else {
            ButtonKind::Secondary
        },
        Some(message),
    )
}

#[cfg(test)]
mod tests {
    use iced::keyboard::key::Named;
    use iced::keyboard::{Key, Modifiers};

    use super::*;

    fn launch(host: &str, user: Option<&str>, connect: Connect) -> Launch {
        Launch {
            extras: Default::default(),
            host: host.to_owned(),
            user: user.map(str::to_owned),
            connect,
        }
    }

    #[test]
    fn launch_builds_a_validated_command() {
        let ssh = launch("web01", Some("root"), Connect::Ssh);
        assert_eq!(
            ssh.command().unwrap(),
            (
                "ssh".to_owned(),
                ["-l", "root", "--", "web01"].map(str::to_owned).to_vec()
            )
        );
        assert_eq!(ssh.title(), "root@web01");
        assert_eq!(ssh.host().source, SourceId::History);
        let tsh = launch("[::1]", None, Connect::Tsh);
        assert_eq!(tsh.command().unwrap().1, ["ssh", "--", "::1"]);
        assert_eq!(tsh.title(), "[::1]");
        // Validation runs again on every command.
        assert!(launch("-oProxyCommand=x", None, Connect::Ssh)
            .command()
            .is_err());
        assert!(launch("web01", Some("-oUser=x"), Connect::Ssh)
            .command()
            .is_err());
        assert!(launch("web01", Some("a b"), Connect::Tsh)
            .command()
            .is_err());
    }

    #[test]
    fn bar_texts() {
        assert_eq!(ended_text(Some(255)), "Connection ended (exit code 255)");
        assert_eq!(ended_text(None), "Connection ended");
        assert_eq!(disconnected_text("root@db1"), "Disconnected – root@db1");
        assert!(bar(1, Status::Running, "x", true, 400.0).is_none());
        let _ = warning_bar(1, "The network connection was lost.", 600.0);
        let _ = warning_bar(1, "The network connection was lost.", 100.0);
        assert!(bar(1, Status::Ended { code: Some(1) }, "x", false, 400.0).is_some());
        assert!(bar(1, Status::Disconnected, "x", true, 400.0).is_some());
        // Even a pane too narrow for anything gets its bar.
        assert!(bar(1, Status::Ended { code: None }, "x", false, 10.0).is_some());
    }

    #[test]
    fn the_message_fits_on_one_line() {
        let labels = ["Reconnect (R)", "Close (Enter)"];
        let long = "Connection ended (exit code 255)";
        assert_eq!(fitted(long, None, &labels, 2000.0), long);
        let cut = fitted(long, None, &labels, 360.0);
        assert!(cut.ends_with('…'), "{cut}");
        assert!(cut.chars().count() < long.chars().count());
        // No room at all: at most the ellipsis, never a panic.
        let none = fitted(long, None, &labels, 120.0);
        assert!(none.chars().count() <= 2, "{none}");
        assert!(message_room(&labels, 120.0) < message_room(&labels[..1], 120.0));
    }

    #[test]
    fn a_message_that_does_not_fit_gives_way_to_its_short_form() {
        let labels = ["Reconnect (R)"];
        let long = "Verbindung beendet (Exit-Code 255)";
        let short = "Verbindung beendet";
        let mut seen_short = false;
        for width in (100..900).step_by(5) {
            let shown = fitted(long, Some(short), &labels, width as f32);
            // The whole message, the short form, or the short form cut: never the long one cut.
            let cut_short = shown
                .strip_suffix('…')
                .is_some_and(|start| short.starts_with(start.trim_end()));
            assert!(
                shown == long || shown == short || cut_short || shown.is_empty(),
                "{width}: {shown}"
            );
            seen_short |= shown == short;
        }
        assert!(seen_short, "some width shows just the short form");
        assert_eq!(fitted(long, Some(short), &labels, 2000.0), long);
    }

    #[test]
    fn keys_of_panes_that_are_not_running() {
        let ended = Status::Ended { code: Some(0) };
        let r = Key::Character("r".into());
        let shift_r = Key::Character("R".into());
        let enter = Key::Named(Named::Enter);
        let escape = Key::Named(Named::Escape);
        let none = Modifiers::empty();
        assert_eq!(key_command(ended, &r, none), KeyCommand::Reconnect);
        assert_eq!(
            key_command(ended, &shift_r, Modifiers::SHIFT),
            KeyCommand::Reconnect
        );
        assert_eq!(key_command(ended, &r, Modifiers::CTRL), KeyCommand::Nothing);
        assert_eq!(key_command(ended, &enter, none), KeyCommand::Close);
        assert_eq!(key_command(ended, &escape, none), KeyCommand::Close);
        assert_eq!(
            key_command(ended, &Key::Character("x".into()), none),
            KeyCommand::Nothing
        );
        assert_eq!(
            key_command(Status::Disconnected, &enter, none),
            KeyCommand::Connect
        );
        assert_eq!(
            key_command(Status::Disconnected, &escape, none),
            KeyCommand::Nothing
        );
        assert_eq!(
            key_command(Status::Disconnected, &r, none),
            KeyCommand::Nothing
        );
        assert_eq!(
            key_command(Status::Running, &enter, none),
            KeyCommand::Nothing
        );
    }

    #[test]
    fn the_texts_are_translated() {
        crate::i18n::tests::assert_translated(include_str!("connection.rs"));
    }
}
