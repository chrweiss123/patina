// SPDX-License-Identifier: GPL-3.0-or-later
//! The connection of a pane started for a host (ssh/tsh): what it was started
//! with, whether it runs, and the bar a pane shows when it does not.
//!
//! A [`Launch`] keeps host, user and connection type only, never an argument
//! vector: every (re)connect builds the command again through
//! [`crate::hosts::command`], which validates host and user again.

use iced::widget::{button, container, row, space, text};
use iced::{Background, Border, Element, Length};

use crate::colors::{self, to_iced};
use crate::hosts::{self, Connect, Host, SourceId};
use crate::i18n::{fill, tr};
use crate::session::PaneId;

/// What a pane connects to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    /// Host name as the user chose it (IPv6 possibly in brackets).
    pub host: String,
    /// Login passed to ssh/tsh with `-l`; `None` leaves it to ssh/tsh (and to
    /// `~/.ssh/config`).
    pub user: Option<String>,
    pub connect: Connect,
}

impl Launch {
    /// The launch as a host, for `hosts::command` and the history.
    pub fn host(&self) -> Host {
        Host { name: self.host.clone(), user: self.user.clone(), source: SourceId::History, connect: self.connect }
    }

    /// Program and arguments, validated again by `hosts::command`.
    pub fn command(&self) -> Result<(String, Vec<String>), String> {
        hosts::command(&self.host(), self.user.as_deref())
    }

    /// `user@host`, or `host` without a user.
    pub fn title(&self) -> String {
        self.host().target()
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
pub fn key_command(status: Status, key: &iced::keyboard::Key, modifiers: iced::keyboard::Modifiers) -> KeyCommand {
    use iced::keyboard::key::Named;
    use iced::keyboard::Key;
    let plain = !modifiers.control() && !modifiers.alt() && !modifiers.logo();
    let is_r = matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("r"));
    match status {
        Status::Running => KeyCommand::Nothing,
        Status::Ended { .. } if plain && is_r => KeyCommand::Reconnect,
        Status::Ended { .. } if plain && matches!(key, Key::Named(Named::Enter | Named::Escape)) => KeyCommand::Close,
        Status::Disconnected if plain && matches!(key, Key::Named(Named::Enter)) => KeyCommand::Connect,
        _ => KeyCommand::Nothing,
    }
}

/// "Connection ended (exit code N)", or without the code after a signal.
pub fn ended_text(code: Option<i32>) -> String {
    match code {
        Some(code) => fill(tr("Connection ended (exit code {code})"), &[("code", &code.to_string())]),
        None => tr("Connection ended").to_owned(),
    }
}

/// "Disconnected – <target>".
pub fn disconnected_text(target: &str) -> String {
    fill(tr("Disconnected – {host}"), &[("host", target)])
}

/// Height of the bar; the terminal above it shrinks by this much.
pub const BAR_HEIGHT: f32 = 30.0;

/// The bar at the bottom of a pane that is not running, `None` while it runs.
/// `target` is the launch title; `connect_all` offers "Connect all" (the pane
/// belongs to a group, or its tab has several such panes).
pub fn bar<'a>(id: PaneId, status: Status, target: &str, connect_all: bool) -> Option<Element<'a, Msg>> {
    let palette = colors::palette();
    let (message, buttons): (String, Vec<Element<'a, Msg>>) = match status {
        Status::Running => return None,
        Status::Ended { code } => (
            ended_text(code),
            vec![action(tr("Reconnect (R)"), Msg::Reconnect(id), true), action(tr("Close (Enter)"), Msg::Close(id), false)],
        ),
        Status::Disconnected => {
            let mut buttons = vec![action(tr("Connect"), Msg::Connect(id), true)];
            if connect_all {
                buttons.push(action(tr("Connect all"), Msg::ConnectAll(id), false));
            }
            (disconnected_text(target), buttons)
        }
    };
    let ended = matches!(status, Status::Ended { .. });
    let label = text(message).size(13).color(to_iced(if ended { palette.foreground } else { palette.text_muted }));
    let content = row![label, space::horizontal()].extend(buttons).spacing(8).align_y(iced::Alignment::Center);
    Some(
        container(content)
            .padding([0, 8])
            .width(Length::Fill)
            .height(Length::Fixed(BAR_HEIGHT))
            .align_y(iced::alignment::Vertical::Center)
            .style(move |_theme| {
                let palette = colors::palette();
                container::Style {
                    background: Some(Background::Color(to_iced(palette.surface))),
                    border: Border {
                        color: to_iced(if ended { palette.accent } else { palette.border_inactive }),
                        width: 1.0,
                        radius: 0.0.into(),
                    },
                    ..container::Style::default()
                }
            })
            .into(),
    )
}

/// A small button in the style of the dialogs: the primary one filled with the accent.
fn action<'a>(label: &'static str, message: Msg, primary: bool) -> Element<'a, Msg> {
    button(text(label).size(13))
        .padding([2, 10])
        .on_press(message)
        .style(move |_theme, status| {
            let palette = colors::palette();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let background = match (primary, hovered) {
                (true, false) => palette.accent,
                (true, true) => palette.accent_light,
                (false, false) => palette.surface,
                (false, true) => palette.surface_hover,
            };
            let border = if hovered { palette.foreground } else { palette.border_inactive };
            button::Style {
                background: Some(Background::Color(to_iced(background))),
                text_color: to_iced(if primary { palette.background } else { palette.foreground }),
                border: Border { color: to_iced(border), width: 1.0, radius: 3.0.into() },
                ..button::Style::default()
            }
        })
        .into()
}

#[cfg(test)]
mod tests {
    use iced::keyboard::key::Named;
    use iced::keyboard::{Key, Modifiers};

    use super::*;

    fn launch(host: &str, user: Option<&str>, connect: Connect) -> Launch {
        Launch { host: host.to_owned(), user: user.map(str::to_owned), connect }
    }

    #[test]
    fn launch_builds_a_validated_command() {
        let ssh = launch("web01", Some("root"), Connect::Ssh);
        assert_eq!(ssh.command().unwrap(), ("ssh".to_owned(), ["-l", "root", "--", "web01"].map(str::to_owned).to_vec()));
        assert_eq!(ssh.title(), "root@web01");
        assert_eq!(ssh.host().source, SourceId::History);
        let tsh = launch("[::1]", None, Connect::Tsh);
        assert_eq!(tsh.command().unwrap().1, ["ssh", "--", "::1"]);
        assert_eq!(tsh.title(), "[::1]");
        // Validation runs again on every command.
        assert!(launch("-oProxyCommand=x", None, Connect::Ssh).command().is_err());
        assert!(launch("web01", Some("-oUser=x"), Connect::Ssh).command().is_err());
        assert!(launch("web01", Some("a b"), Connect::Tsh).command().is_err());
    }

    #[test]
    fn bar_texts() {
        assert_eq!(ended_text(Some(255)), "Connection ended (exit code 255)");
        assert_eq!(ended_text(None), "Connection ended");
        assert_eq!(disconnected_text("root@db1"), "Disconnected – root@db1");
        assert!(bar(1, Status::Running, "x", true).is_none());
        assert!(bar(1, Status::Ended { code: Some(1) }, "x", false).is_some());
        assert!(bar(1, Status::Disconnected, "x", true).is_some());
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
        assert_eq!(key_command(ended, &shift_r, Modifiers::SHIFT), KeyCommand::Reconnect);
        assert_eq!(key_command(ended, &r, Modifiers::CTRL), KeyCommand::Nothing);
        assert_eq!(key_command(ended, &enter, none), KeyCommand::Close);
        assert_eq!(key_command(ended, &escape, none), KeyCommand::Close);
        assert_eq!(key_command(ended, &Key::Character("x".into()), none), KeyCommand::Nothing);
        assert_eq!(key_command(Status::Disconnected, &enter, none), KeyCommand::Connect);
        assert_eq!(key_command(Status::Disconnected, &escape, none), KeyCommand::Nothing);
        assert_eq!(key_command(Status::Disconnected, &r, none), KeyCommand::Nothing);
        assert_eq!(key_command(Status::Running, &enter, none), KeyCommand::Nothing);
    }
}
