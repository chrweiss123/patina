// SPDX-License-Identifier: GPL-3.0-or-later
//! Two sections of the "Hosts & Broadcast" settings page: how hosts are reached (the
//! connection types of `inventory.json`, see `inventory_lists`) and the serial consoles
//! (`serial.toml`, see `serial.rs`). Both are plain text editors like the host notes: one entry
//! per line, checked after every edit, written on Save only (never through the config).

use std::path::{Path, PathBuf};

use iced::widget::{column, row, space, text_editor};
use iced::Element;

use crate::hosts::lists::{self, HostConnection};
use crate::hosts::{self, Connect};
use crate::i18n::{count_text, fill, tr};
use crate::serial::{self, Profile};
use crate::settings_pages::{button_of, error_hint, muted, section, text_area};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind};

const EDITOR_HEIGHT: f32 = 110.0;
/// Invalid lines named below an editor (the rest are counted in).
const SHOWN_PROBLEMS: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    ConnectionsEdit(text_editor::Action),
    ConnectionsSave,
    ConnectionsRevert,
    SerialEdit(text_editor::Action),
    SerialSave,
    SerialRevert,
}

/// One editor: its text, what it parses to, what is stored, and the last error or notice.
struct Editor<T> {
    content: text_editor::Content,
    parsed: Vec<T>,
    /// Lines (numbered from 1) that are no entry, and why.
    invalid: Vec<(usize, String)>,
    stored: Vec<T>,
    error: Option<String>,
    notice: Option<String>,
}

impl<T: Clone + PartialEq> Editor<T> {
    fn new() -> Self {
        Self {
            content: text_editor::Content::new(),
            parsed: Vec::new(),
            invalid: Vec::new(),
            stored: Vec::new(),
            error: None,
            notice: None,
        }
    }

    fn changed(&self) -> bool {
        !self.invalid.is_empty() || self.parsed != self.stored
    }

    /// Shows `stored` (or why it could not be read); `line` is the text of one entry.
    fn show(
        &mut self,
        stored: Result<Vec<T>, String>,
        line: impl Fn(&T) -> String,
        parse: impl Fn(&str) -> (Vec<T>, Vec<(usize, String)>),
    ) {
        match stored {
            Ok(entries) => {
                self.error = None;
                self.stored = entries;
            }
            Err(err) => {
                self.error = Some(err);
                self.stored = Vec::new();
            }
        }
        let text: Vec<String> = self.stored.iter().map(line).collect();
        let text = text.join("\n");
        (self.parsed, self.invalid) = parse(&text);
        self.content = text_editor::Content::with_text(&text);
    }

    fn edit(
        &mut self,
        action: text_editor::Action,
        parse: impl Fn(&str) -> (Vec<T>, Vec<(usize, String)>),
    ) {
        let edit = action.is_edit();
        self.content.perform(action);
        if edit {
            (self.parsed, self.invalid) = parse(&self.content.text());
            self.error = None;
            self.notice = None;
        }
    }
}

/// The two sections' state.
pub struct Page {
    serial_path: Option<PathBuf>,
    connections: Editor<HostConnection>,
    serial: Editor<Profile>,
    /// What the page says about mosh and telnet missing here, and the serial devices present.
    hints: Vec<String>,
}

impl Page {
    /// With the real serial profiles file (`None` in tests).
    pub fn new() -> Self {
        Self::with_path(serial::default_path())
    }

    pub fn with_path(serial_path: Option<PathBuf>) -> Self {
        Self {
            serial_path,
            connections: Editor::new(),
            serial: Editor::new(),
            hints: Vec::new(),
        }
    }

    /// The page is shown: read both files (`lists_path`: `inventory.json`).
    pub fn open(&mut self, lists_path: Option<&Path>) {
        let connections = match lists_path {
            Some(path) => crate::inventory_lists::load_file(path).map(|file| file.connections),
            None => Ok(Vec::new()),
        };
        self.connections
            .show(connections, connection_line, parse_connections);
        self.connections.notice = None;
        self.reload_serial();
        self.serial.notice = None;
        self.hints = [Connect::Mosh, Connect::Telnet(hosts::TELNET_PORT)]
            .into_iter()
            .filter_map(|connect| crate::conntype::require(connect).err())
            .collect();
        let devices = serial::present_devices();
        self.hints.push(if devices.is_empty() {
            tr("No USB serial adapter is plugged in right now.").to_owned()
        } else {
            fill(
                tr("Serial devices found: {devices}"),
                &[("devices", &devices.join(", "))],
            )
        });
    }

    fn reload_serial(&mut self) {
        let stored = match &self.serial_path {
            Some(path) => serial::load(path).map(|parsed| parsed.profiles),
            None => Ok(Vec::new()),
        };
        self.serial.show(stored, Profile::line, parse_profiles);
    }

    pub fn update(&mut self, message: Msg, lists_path: Option<&Path>) {
        match message {
            Msg::ConnectionsEdit(action) => self.connections.edit(action, parse_connections),
            Msg::ConnectionsRevert => self.open_connections(lists_path),
            Msg::ConnectionsSave => self.save_connections(lists_path),
            Msg::SerialEdit(action) => self.serial.edit(action, parse_profiles),
            Msg::SerialRevert => {
                self.reload_serial();
                self.serial.notice = None;
            }
            Msg::SerialSave => self.save_serial(),
        }
    }

    fn open_connections(&mut self, lists_path: Option<&Path>) {
        let stored = match lists_path {
            Some(path) => crate::inventory_lists::load_file(path).map(|file| file.connections),
            None => Ok(Vec::new()),
        };
        self.connections
            .show(stored, connection_line, parse_connections);
        self.connections.notice = None;
    }

    fn save_connections(&mut self, lists_path: Option<&Path>) {
        let Some(path) = lists_path else {
            return;
        };
        if !self.connections.invalid.is_empty() {
            return;
        }
        let entries = lists::clean_connections(self.connections.parsed.clone());
        match crate::inventory_lists::set_connections(path, entries.clone()) {
            Ok(notice) => {
                self.connections
                    .show(Ok(entries), connection_line, parse_connections);
                self.connections.notice =
                    Some(notice.unwrap_or_else(|| tr("Connections saved.").to_owned()));
            }
            Err(err) => {
                self.connections.error = Some(fill(
                    tr("The connections could not be saved: {error}"),
                    &[("error", &err)],
                ));
            }
        }
    }

    fn save_serial(&mut self) {
        let Some(path) = self.serial_path.clone() else {
            return;
        };
        if !self.serial.invalid.is_empty() {
            return;
        }
        let profiles = self.serial.parsed.clone();
        match serial::save(&path, &profiles) {
            Ok(notice) => {
                self.serial
                    .show(Ok(profiles), Profile::line, parse_profiles);
                self.serial.notice =
                    Some(notice.unwrap_or_else(|| tr("Serial consoles saved.").to_owned()));
            }
            Err(err) => {
                self.serial.error = Some(fill(
                    tr("The serial consoles could not be saved: {error}"),
                    &[("error", &err)],
                ));
            }
        }
    }
}

/// A connection as a line of the editor: `host type`, then the telnet port or serial profile.
fn connection_line(entry: &HostConnection) -> String {
    let mut line = format!("{} {}", entry.host, entry.kind);
    if let Some(port) = entry.port {
        line.push_str(&format!(" {port}"));
    }
    if let Some(serial) = &entry.serial {
        line.push_str(&format!(" {serial}"));
    }
    line
}

/// The connections typed into the editor: `host type [port|profile]` per line (`type`: ssh, tsh,
/// mosh, telnet or serial; a telnet port, or a serial console's profile). Blank lines are
/// skipped; a host twice is an error.
pub fn parse_connections(text: &str) -> (Vec<HostConnection>, Vec<(usize, String)>) {
    let mut entries: Vec<HostConnection> = Vec::new();
    let mut invalid = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let result = match words.as_slice() {
            [host, kind, rest @ ..] if rest.len() <= 1 => connection_of(host, kind, rest.first()),
            [_] => Err(tr("expected a host name and a connection type")),
            _ => Err(tr("too many values")),
        };
        match result {
            Ok(entry)
                if entries
                    .iter()
                    .any(|known| lists::note_key(&known.host) == lists::note_key(&entry.host)) =>
            {
                invalid.push((index + 1, tr("this host has a connection above").to_owned()));
            }
            Ok(entry) => entries.push(entry),
            Err(problem) => invalid.push((index + 1, problem.to_owned())),
        }
    }
    (entries, invalid)
}

fn connection_of(
    host: &str,
    kind: &str,
    extra: Option<&&str>,
) -> Result<HostConnection, &'static str> {
    if !hosts::validate_host(host) {
        return Err(tr("the first word is no host name"));
    }
    let kind = kind.to_ascii_lowercase();
    let connect = match (kind.as_str(), extra) {
        ("telnet", None) => Connect::Telnet(hosts::TELNET_PORT),
        ("telnet", Some(port)) => {
            Connect::from_id(&format!("telnet:{port}")).ok_or(tr("not a port from 1 to 65535"))?
        }
        ("serial", Some(profile)) if !hosts::launch::validate_profile_name(profile) => {
            return Err(tr("not a serial console name"))
        }
        ("serial", _) => Connect::Serial,
        ("ssh" | "tsh" | "mosh", None) => Connect::from_id(&kind).unwrap_or_default(),
        ("ssh" | "tsh" | "mosh", Some(_)) => return Err(tr("too many values")),
        _ => {
            return Err(tr(
                "unknown connection type (ssh, tsh, mosh, telnet or serial)",
            ))
        }
    };
    Ok(HostConnection::new(host, connect, extra.copied()))
}

/// The serial profiles typed into the editor: one per line (see `serial::parse_line`); a name
/// twice is an error.
pub fn parse_profiles(text: &str) -> (Vec<Profile>, Vec<(usize, String)>) {
    let mut profiles: Vec<Profile> = Vec::new();
    let mut invalid = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serial::parse_line(line) {
            Ok(profile) if serial::find(&profiles, &profile.name).is_some() => {
                invalid.push((index + 1, tr("this name is used above").to_owned()));
            }
            Ok(_) if profiles.len() >= serial::MAX_PROFILES => {
                invalid.push((index + 1, tr("too many serial consoles").to_owned()));
            }
            Ok(profile) => profiles.push(profile),
            Err(problem) => invalid.push((index + 1, problem)),
        }
    }
    (profiles, invalid)
}

fn msg(message: Msg) -> Message {
    Message::Hosts(crate::settings_hosts::Msg::Conn(message))
}

/// The rows below an editor: its problems, error, notice and the Revert/Save buttons.
fn editor_rows<'a, T: Clone + PartialEq>(
    editor: &'a Editor<T>,
    revert: Msg,
    save: Msg,
) -> Vec<Element<'a, Message>> {
    let mut rows = Vec::new();
    for (line, problem) in editor.invalid.iter().take(SHOWN_PROBLEMS) {
        rows.push(error_hint(fill(
            tr("Invalid line {line}: {problem}"),
            &[("line", &line.to_string()), ("problem", problem)],
        )));
    }
    if editor.invalid.len() > SHOWN_PROBLEMS {
        rows.push(error_hint(count_text(
            editor.invalid.len() - SHOWN_PROBLEMS,
            "1 more invalid line",
            "{count} more invalid lines",
        )));
    }
    if let Some(err) = &editor.error {
        rows.push(error_hint(err.clone()));
    }
    if let Some(notice) = &editor.notice {
        rows.push(muted(notice.clone()));
    }
    let changed = editor.changed();
    rows.push(
        row![
            space::horizontal(),
            button_of(
                tr("Revert"),
                ButtonKind::Secondary,
                changed.then(|| msg(revert))
            ),
            button_of(
                tr("Save"),
                ButtonKind::Primary,
                (changed && editor.invalid.is_empty()).then(|| msg(save))
            ),
        ]
        .spacing(dim::space_m())
        .into(),
    );
    rows
}

/// The two sections; `lists`: whether there is a host lists file (none in tests).
pub fn view(page: &Page, lists: bool) -> Vec<Element<'_, Message>> {
    let mut connections: Vec<Element<'_, Message>> = vec![
        muted(
            tr("One host per line: the host name, then how it is reached: ssh (the default), tsh, mosh, telnet with an optional port, or serial with the name of a serial console. It applies to the host in every host list.")
                .to_owned(),
        ),
        text_area(
            "host-connections",
            &page.connections.content,
            Some(tr("sw01 telnet 2001")),
            EDITOR_HEIGHT,
            |action| msg(Msg::ConnectionsEdit(action)),
        ),
    ];
    connections.extend(editor_rows(
        &page.connections,
        Msg::ConnectionsRevert,
        Msg::ConnectionsSave,
    ));
    if !lists {
        connections = vec![muted(
            tr("Not available: no folder for the host lists.").to_owned(),
        )];
    }
    let mut consoles: Vec<Element<'_, Message>> = vec![
        muted(
            tr("One serial console per line: a name, the device, then optionally the baud rate (115200), the framing (8N1) and the flow control (none, rtscts or xonxoff). It appears in the host picker and the host cockpit.")
                .to_owned(),
        ),
        text_area(
            "serial-consoles",
            &page.serial.content,
            Some(tr("usb0 /dev/ttyUSB0 115200 8N1 none")),
            EDITOR_HEIGHT,
            |action| msg(Msg::SerialEdit(action)),
        ),
    ];
    consoles.extend(editor_rows(
        &page.serial,
        Msg::SerialRevert,
        Msg::SerialSave,
    ));
    if page.serial_path.is_none() {
        consoles = vec![muted(
            tr("Not available: no folder for the host lists.").to_owned(),
        )];
    }
    for hint in &page.hints {
        consoles.push(muted(hint.clone()));
    }
    vec![
        section(
            Some(tr("Connection types")),
            vec![column(connections).spacing(dim::space_m()).into()],
        ),
        section(
            Some(tr("Serial consoles")),
            vec![column(consoles).spacing(dim::space_m()).into()],
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;

    fn type_into(page: &mut Page, serial: bool, text: &str, lists: &Path) {
        let edit = |edit| {
            if serial {
                Msg::SerialEdit(text_editor::Action::Edit(edit))
            } else {
                Msg::ConnectionsEdit(text_editor::Action::Edit(edit))
            }
        };
        let select = if serial {
            Msg::SerialEdit(text_editor::Action::SelectAll)
        } else {
            Msg::ConnectionsEdit(text_editor::Action::SelectAll)
        };
        page.update(select, Some(lists));
        page.update(
            edit(text_editor::Edit::Paste(std::sync::Arc::new(
                text.to_owned(),
            ))),
            Some(lists),
        );
    }

    #[test]
    fn connection_lines() {
        let (entries, invalid) = parse_connections(
            "sw01 telnet 2001\n\nedge mosh\nconsole-a serial usb0\nusb1 SERIAL\nweb ssh\nsw01 mosh\nbad rsh\n-x ssh\nm mosh 22\nt telnet 0\nc serial a:b\nalone\nx ssh a b\n",
        );
        let lines: Vec<String> = entries.iter().map(connection_line).collect();
        assert_eq!(
            lines,
            [
                "sw01 telnet 2001",
                "edge mosh",
                "console-a serial usb0",
                "usb1 serial",
                "web ssh"
            ]
        );
        let bad: Vec<usize> = invalid.iter().map(|(line, _)| *line).collect();
        assert_eq!(bad, [7, 8, 9, 10, 11, 12, 13, 14]);
        assert_eq!(entries[0].connect(), Some(Connect::Telnet(2001)));
        assert_eq!(entries[2].serial.as_deref(), Some("usb0"));
        // Each line reads back as it is shown.
        let text = lines.join("\n");
        assert_eq!(parse_connections(&text).0, entries);
    }

    #[test]
    fn profile_lines() {
        let (profiles, invalid) = parse_profiles(
            "usb0 /dev/ttyUSB0\nUSB0 /dev/ttyUSB1\ndisk /dev/sda\n\nsw /dev/ttyS0 9600 7E1\n",
        );
        let names: Vec<&str> = profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["usb0", "sw"]);
        let bad: Vec<usize> = invalid.iter().map(|(line, _)| *line).collect();
        assert_eq!(bad, [2, 3]);
    }

    #[test]
    fn saving_writes_both_files() {
        let temp = TempDir::new();
        let lists_path = temp.0.join("hosts.toml");
        let serial_path = temp.0.join("serial.toml");
        crate::inventory_lists::set_notes(
            &lists_path,
            vec![lists::HostNote {
                host: "sw01".into(),
                text: "core".into(),
            }],
        )
        .unwrap();
        let mut page = Page::with_path(Some(serial_path.clone()));
        page.open(Some(&lists_path));
        assert!(!page.connections.changed() && !page.serial.changed());
        type_into(
            &mut page,
            false,
            "sw01 telnet 2001\nbad line here too",
            &lists_path,
        );
        assert!(!page.connections.invalid.is_empty());
        // Nothing is saved while a line is invalid.
        page.update(Msg::ConnectionsSave, Some(&lists_path));
        assert!(crate::inventory_lists::load_file(&lists_path)
            .unwrap()
            .connections
            .is_empty());
        type_into(&mut page, false, "sw01 telnet 2001", &lists_path);
        page.update(Msg::ConnectionsSave, Some(&lists_path));
        let file = crate::inventory_lists::load_file(&lists_path).unwrap();
        assert_eq!(
            file.connections,
            [HostConnection::new("sw01", Connect::Telnet(2001), None)]
        );
        assert_eq!(file.notes.len(), 1, "the notes stay");
        assert!(page.connections.notice.is_some() && !page.connections.changed());

        type_into(&mut page, true, "usb0 /dev/ttyUSB0 9600", &lists_path);
        page.update(Msg::SerialSave, Some(&lists_path));
        let profiles = serial::load(&serial_path).unwrap().profiles;
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].baud, 9600);
        assert_eq!(crate::hosts::files::test_support::mode(&serial_path), 0o600);
        // Revert shows what is stored.
        type_into(&mut page, true, "", &lists_path);
        assert!(page.serial.changed());
        page.update(Msg::SerialRevert, Some(&lists_path));
        assert!(!page.serial.changed());
        let _ = view(&page, true);
    }
}
