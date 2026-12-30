// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Hosts" section of the hosts page: the one inventory of the app (`inventory_app.rs`).
//!
//! A table of the hosts with their tags, groups and source; the hosts the user typed in can be
//! added, changed and removed, every other host (the ssh configuration, a module) only gets
//! tags and groups. Under it the status of the import of `~/.ssh/config` with what the parser
//! refused, and the button that reads it again.
//!
//! The page keeps no copy of the inventory that it writes to: every change opens the file,
//! changes it and reads the page's rows again (as the lists of the page do). The application
//! notices the changed file by its modification time. Texts go through `present_view`, so
//! presentation mode masks the host names, users and addresses here as everywhere.

use crate::present_view::text;
use std::path::PathBuf;

use iced::widget::{column, container, row, space};
use iced::{Background, Border, Element, Length};
use patina_inventory::{valid_label, Source};

use crate::hosts;
use crate::i18n::{count_text, fill, tr};
use crate::inventory_app::InventoryApp;
use crate::inventory_import::Roots;
use crate::inventory_store::StoredHost;
use crate::overlay;
use crate::settings_pages::{button_of, card_row, error_hint, field, muted, section, setting};
use crate::settings_ui::Message;
use crate::theme::{self, dim, ButtonKind};

/// Most hosts shown at once (the filter narrows the rest down).
pub const MAX_SHOWN: usize = 40;
/// Most import issues shown (the page says how many more there are).
const MAX_ISSUES_SHOWN: usize = 8;
const FIELD_WIDTH: f32 = 220.0;
const PORT_WIDTH: f32 = 90.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Filter(String),
    New,
    Edit(String),
    Remove(String),
    RemoveConfirm,
    RemoveCancel,
    Name(String),
    Hostname(String),
    User(String),
    Port(String),
    Tags(String),
    Groups(String),
    Save,
    Cancel,
    Rescan,
}

/// A host of the table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostRow {
    pub name: String,
    pub hostname: String,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub tags: Vec<String>,
    pub groups: Vec<String>,
    /// "ssh config", "typed in" or the module.
    pub source: String,
    pub manual: bool,
}

/// The form of one host.
#[derive(Clone, Debug, Default)]
pub struct Draft {
    /// The host being changed; `None` for a new one.
    pub original: Option<String>,
    /// Typed in by the user (all fields can change); the others only get tags and groups.
    pub manual: bool,
    pub name: String,
    pub hostname: String,
    pub user: String,
    pub port: String,
    pub tags: String,
    pub groups: String,
    pub error: Option<String>,
}

pub struct Page {
    path: Option<PathBuf>,
    roots: Option<Roots>,
    pub rows: Vec<HostRow>,
    pub filter: String,
    pub draft: Option<Draft>,
    pub confirm_remove: Option<String>,
    /// What the last read said: the file could not be read, entries left out, hosts hidden.
    pub notes: Vec<String>,
    /// The problems of the ssh configuration: "file:line: text".
    pub issues: Vec<String>,
    pub issues_more: usize,
    /// How many files of the ssh configuration were read.
    pub ssh_files: usize,
    pub ssh_hosts: usize,
    /// The application has to read again (`Some(true)`: the ssh configuration too).
    changed: Option<bool>,
}

impl Page {
    pub fn new() -> Self {
        Self::with(None, None)
    }

    pub fn with(path: Option<PathBuf>, roots: Option<Roots>) -> Self {
        Self {
            path,
            roots,
            rows: Vec::new(),
            filter: String::new(),
            draft: None,
            confirm_remove: None,
            notes: Vec::new(),
            issues: Vec::new(),
            issues_more: 0,
            ssh_files: 0,
            ssh_hosts: 0,
            changed: None,
        }
    }

    /// The page is shown: read the inventory.
    pub fn open(&mut self, path: Option<PathBuf>) {
        self.path = path;
        if self.roots.is_none() {
            self.roots = Roots::real();
        }
        self.reload();
    }

    /// Whether there is a file to keep hosts in.
    pub fn available(&self) -> bool {
        self.path.is_some()
    }

    /// Takes the request to the application: it reads the inventory again (`true`: the ssh
    /// configuration from scratch).
    pub fn take_changed(&mut self) -> Option<bool> {
        self.changed.take()
    }

    fn inventory(&self) -> InventoryApp {
        InventoryApp::open(self.path.clone(), self.roots.clone())
    }

    fn reload(&mut self) {
        let mut app = self.inventory();
        self.fill_from(&mut app);
    }

    fn fill_from(&mut self, app: &mut InventoryApp) {
        self.notes = app.take_notices();
        if let Some(error) = app.store_error() {
            self.notes.push(error.to_owned());
        }
        let ssh = app.ssh();
        self.ssh_files = ssh.files;
        self.ssh_hosts = ssh.hosts.len();
        self.issues = ssh
            .issues
            .iter()
            .take(MAX_ISSUES_SHOWN)
            .map(|issue| {
                if issue.line == 0 {
                    format!("{}: {}", hosts::printable(&issue.file), issue.text)
                } else {
                    format!(
                        "{}:{}: {}",
                        hosts::printable(&issue.file),
                        issue.line,
                        issue.text
                    )
                }
            })
            .collect();
        self.issues_more = ssh.issues.len().saturating_sub(MAX_ISSUES_SHOWN);
        self.rows = app
            .inventory()
            .iter()
            .map(|host| HostRow {
                name: host.name.clone(),
                hostname: host.hostname.clone(),
                user: host.user.clone(),
                port: host.port,
                tags: host.tags.iter().cloned().collect(),
                groups: host.groups.iter().cloned().collect(),
                source: match &host.source {
                    Source::SshConfig { .. } => tr("ssh config").to_owned(),
                    Source::Manual => tr("typed in").to_owned(),
                    Source::Module(module) => module.to_string(),
                },
                manual: host.source == Source::Manual,
            })
            .collect();
        self.rows
            .sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    }

    /// The rows the filter keeps (words in the name, user, source, tags and groups), at most
    /// [`MAX_SHOWN`], and how many more there are.
    pub fn shown(&self) -> (Vec<&HostRow>, usize) {
        let words: Vec<String> = self
            .filter
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let hit = |row: &HostRow| {
            let hay = [
                row.name.to_lowercase(),
                row.hostname.to_lowercase(),
                row.user.clone().unwrap_or_default().to_lowercase(),
                row.source.to_lowercase(),
                row.tags.join(" "),
                row.groups.join(" "),
            ]
            .join("\n");
            words.iter().all(|word| hay.contains(word))
        };
        let all: Vec<&HostRow> = self.rows.iter().filter(|row| hit(row)).collect();
        let more = all.len().saturating_sub(MAX_SHOWN);
        (all.into_iter().take(MAX_SHOWN).collect(), more)
    }

    pub fn update(&mut self, msg: Msg) {
        match msg {
            Msg::Filter(text) => self.filter = text,
            Msg::New => {
                self.confirm_remove = None;
                self.draft = Some(Draft {
                    manual: true,
                    ..Draft::default()
                });
            }
            Msg::Edit(name) => {
                self.confirm_remove = None;
                if let Some(row) = self.rows.iter().find(|row| row.name == name) {
                    self.draft = Some(Draft {
                        original: Some(row.name.clone()),
                        manual: row.manual,
                        name: row.name.clone(),
                        hostname: if row.hostname == row.name {
                            String::new()
                        } else {
                            row.hostname.clone()
                        },
                        user: row.user.clone().unwrap_or_default(),
                        port: row.port.map(|port| port.to_string()).unwrap_or_default(),
                        tags: row.tags.join(" "),
                        groups: row.groups.join(" "),
                        error: None,
                    });
                }
            }
            Msg::Remove(name) => {
                self.draft = None;
                self.confirm_remove = Some(name);
            }
            Msg::RemoveCancel => self.confirm_remove = None,
            Msg::RemoveConfirm => {
                if let Some(name) = self.confirm_remove.take() {
                    let mut app = self.inventory();
                    match app.remove_manual(&name) {
                        Ok(()) => {
                            self.changed = Some(false);
                            self.fill_from(&mut app);
                        }
                        Err(error) => self.notes = vec![error],
                    }
                }
            }
            Msg::Name(value) => self.edit(|draft| draft.name = value),
            Msg::Hostname(value) => self.edit(|draft| draft.hostname = value),
            Msg::User(value) => self.edit(|draft| draft.user = value),
            Msg::Port(value) => self.edit(|draft| draft.port = value),
            Msg::Tags(value) => self.edit(|draft| draft.tags = value),
            Msg::Groups(value) => self.edit(|draft| draft.groups = value),
            Msg::Cancel => self.draft = None,
            Msg::Save => self.save(),
            Msg::Rescan => {
                self.changed = Some(true);
                self.reload();
            }
        }
    }

    fn edit(&mut self, change: impl FnOnce(&mut Draft)) {
        if let Some(draft) = &mut self.draft {
            change(draft);
            draft.error = None;
        }
    }

    fn save(&mut self) {
        let Some(draft) = self.draft.clone() else {
            return;
        };
        let result = self.save_draft(&draft);
        match result {
            Ok(()) => {
                self.draft = None;
                self.changed = Some(false);
                self.reload();
            }
            Err(error) => {
                if let Some(draft) = &mut self.draft {
                    draft.error = Some(error);
                }
            }
        }
    }

    fn save_draft(&self, draft: &Draft) -> Result<(), String> {
        let tags = labels_from(&draft.tags)?;
        let groups = labels_from(&draft.groups)?;
        let mut app = self.inventory();
        if !draft.manual {
            let name = draft.original.as_deref().unwrap_or_default();
            return app.set_labels(name, &tags, &groups);
        }
        let port = match draft.port.trim() {
            "" => None,
            text => Some(
                text.parse::<u16>()
                    .ok()
                    .filter(|port| *port > 0)
                    .ok_or_else(|| tr("The port is a number from 1 to 65535.").to_owned())?,
            ),
        };
        let name = draft.name.trim().to_owned();
        let stored = StoredHost {
            hostname: Some(draft.hostname.trim().to_owned()).filter(|h| !h.is_empty()),
            user: Some(draft.user.trim().to_owned()).filter(|u| !u.is_empty()),
            port,
            tags,
            groups,
            name: name.clone(),
            listed: false,
        };
        match &draft.original {
            Some(old) => app.update_manual(old, stored),
            None => app.add_manual(stored),
        }
    }
}

/// Tags or groups typed in: separated by spaces or commas, lower case, each once.
fn labels_from(text: &str) -> Result<std::collections::BTreeSet<String>, String> {
    let mut out = std::collections::BTreeSet::new();
    for word in text.split(|c: char| c.is_whitespace() || c == ',') {
        if word.is_empty() {
            continue;
        }
        let word = word.trim_start_matches('#').to_lowercase();
        if !valid_label(&word) {
            return Err(
                tr("A tag or group has no spaces or commas and at most 64 characters.").to_owned(),
            );
        }
        out.insert(word);
    }
    Ok(out)
}

fn msg(msg: Msg) -> Message {
    Message::Hosts(crate::settings_hosts::Msg::Inventory(msg))
}

fn action_button<'a>(
    label: &'static str,
    on_press: Option<Msg>,
    kind: ButtonKind,
) -> Element<'a, Message> {
    button_of(tr(label), kind, on_press.map(msg))
}

/// The section.
pub fn view(page: &Page) -> Element<'_, Message> {
    let title = Some(tr("Hosts"));
    if !page.available() {
        return section(
            title,
            vec![muted(
                tr("Not available: no folder for the host lists.").to_owned(),
            )],
        );
    }
    let mut rows: Vec<Element<'_, Message>> = Vec::new();
    for note in &page.notes {
        rows.push(error_hint(note.clone()));
    }
    rows.push(import_status(page));
    rows.push(field(
        "inventory-filter",
        tr("Search hosts"),
        &page.filter,
        |text| msg(Msg::Filter(text)),
        Length::Fixed(dim::scaled(FIELD_WIDTH)),
    ));
    let (shown, more) = page.shown();
    if shown.is_empty() {
        rows.push(muted(tr("No matching hosts").to_owned()));
    }
    for host in shown {
        match &page.draft {
            Some(draft) if draft.original.as_deref() == Some(host.name.as_str()) => {
                rows.push(editor(draft));
            }
            _ => rows.push(host_row(page, host)),
        }
    }
    if more > 0 {
        rows.push(muted(fill(
            tr("{count} more hosts: narrow the search."),
            &[("count", &more.to_string())],
        )));
    }
    match &page.draft {
        Some(draft) if draft.original.is_none() => rows.push(editor(draft)),
        _ => rows.push(
            row![
                space::horizontal(),
                action_button(
                    "Add host",
                    page.draft.is_none().then_some(Msg::New),
                    ButtonKind::Secondary
                )
            ]
            .into(),
        ),
    }
    section(title, vec![column(rows).spacing(dim::space_m()).into()])
}

fn import_status(page: &Page) -> Element<'_, Message> {
    let status = fill(
        count_text(
            page.ssh_files,
            "ssh config: 1 file, {hosts} hosts",
            "ssh config: {count} files, {hosts} hosts",
        )
        .as_str(),
        &[("hosts", &page.ssh_hosts.to_string())],
    );
    let mut content = column![row![
        text(status).size(dim::font_ui()),
        space::horizontal(),
        action_button(
            "Rescan ssh config",
            Some(Msg::Rescan),
            ButtonKind::Secondary
        ),
    ]
    .align_y(iced::Alignment::Center)]
    .spacing(dim::space_s());
    for issue in &page.issues {
        content = content.push(error_hint(issue.clone()));
    }
    if page.issues_more > 0 {
        content = content.push(muted(fill(
            tr("{count} more problems."),
            &[("count", &page.issues_more.to_string())],
        )));
    }
    content.into()
}

fn host_row<'a>(page: &'a Page, host: &'a HostRow) -> Element<'a, Message> {
    let mut name = row![text(hosts::printable(&host.name)).size(dim::font_ui())]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
    name = name.push(overlay::tag(host.source.clone(), theme::PillKind::Neutral));
    for tag in &host.tags {
        name = name.push(overlay::tag(format!("#{tag}"), theme::PillKind::Neutral));
    }
    for group in &host.groups {
        name = name.push(overlay::tag(group.clone(), theme::PillKind::Copper));
    }
    let mut details = Vec::new();
    if host.hostname != host.name {
        details.push(hosts::printable(&host.hostname));
    }
    if let Some(user) = &host.user {
        details.push(hosts::printable(user));
    }
    if let Some(port) = host.port {
        details.push(fill(tr("port {port}"), &[("port", &port.to_string())]));
    }
    let mut controls = row![]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center);
    let confirming = page.confirm_remove.as_deref() == Some(host.name.as_str());
    if confirming {
        controls = controls.push(text(tr("Remove this host?")).size(dim::font_ui()));
        controls = controls.push(action_button(
            "Cancel",
            Some(Msg::RemoveCancel),
            ButtonKind::Secondary,
        ));
        controls = controls.push(action_button(
            "Remove",
            Some(Msg::RemoveConfirm),
            ButtonKind::Danger,
        ));
    } else {
        let idle = page.draft.is_none();
        controls = controls.push(action_button(
            "Edit",
            idle.then(|| Msg::Edit(host.name.clone())),
            ButtonKind::Secondary,
        ));
        // Only a typed-in host can go: the others come from their source.
        if host.manual {
            controls = controls.push(action_button(
                "Remove",
                idle.then(|| Msg::Remove(host.name.clone())),
                ButtonKind::Danger,
            ));
        }
    }
    card_row(name, details.join(" · "), controls)
}

fn editor(draft: &Draft) -> Element<'_, Message> {
    let t = theme::tokens();
    let input = |id: &'static str,
                 placeholder: &'static str,
                 value: &str,
                 on: fn(String) -> Msg,
                 width: f32| {
        field(
            id,
            tr(placeholder),
            value,
            move |text| msg(on(text)),
            Length::Fixed(dim::scaled(width)),
        )
    };
    let mut content = column![].spacing(dim::space_m());
    if draft.manual {
        content = content
            .push(setting(
                tr("Name").to_owned(),
                None,
                input(
                    "inventory-name",
                    "e.g. web01",
                    &draft.name,
                    Msg::Name,
                    FIELD_WIDTH,
                ),
            ))
            .push(setting(
                tr("Address").to_owned(),
                Some(tr("The host name or address ssh connects to; empty: the name.").to_owned()),
                input(
                    "inventory-hostname",
                    "e.g. web01.example.org",
                    &draft.hostname,
                    Msg::Hostname,
                    FIELD_WIDTH,
                ),
            ))
            .push(setting(
                tr("User").to_owned(),
                None,
                input(
                    "inventory-user",
                    "optional",
                    &draft.user,
                    Msg::User,
                    FIELD_WIDTH,
                ),
            ))
            .push(setting(
                tr("Port").to_owned(),
                None,
                input("inventory-port", "22", &draft.port, Msg::Port, PORT_WIDTH),
            ));
    } else {
        content = content.push(text(hosts::printable(&draft.name)).size(dim::font_ui()));
    }
    content = content
        .push(setting(
            tr("Tags").to_owned(),
            Some(tr("Separated by spaces. The tag live marks a live host.").to_owned()),
            input(
                "inventory-tags",
                "e.g. prod dns",
                &draft.tags,
                Msg::Tags,
                FIELD_WIDTH,
            ),
        ))
        .push(setting(
            tr("Groups").to_owned(),
            Some(tr("Separated by spaces.").to_owned()),
            input(
                "inventory-groups",
                "e.g. berlin",
                &draft.groups,
                Msg::Groups,
                FIELD_WIDTH,
            ),
        ));
    if let Some(error) = &draft.error {
        content = content.push(error_hint(error.clone()));
    }
    content = content.push(
        row![
            space::horizontal(),
            action_button("Cancel", Some(Msg::Cancel), ButtonKind::Secondary),
            action_button("Save", Some(Msg::Save), ButtonKind::Primary),
        ]
        .spacing(dim::space_m()),
    );
    container(content)
        .padding(dim::space_xl())
        .width(Length::Fill)
        .style(move |_theme| container::Style {
            background: Some(Background::Color(t.verdigris_glow)),
            border: Border {
                color: t.verdigris_border_soft,
                width: dim::border_width(),
                radius: dim::radius_card().into(),
            },
            ..container::Style::default()
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;
    use std::fs;

    fn page_with(ssh: &str) -> (TempDir, Page) {
        let dir = TempDir::new();
        let home = dir.0.join("home");
        fs::create_dir_all(home.join(".ssh")).unwrap();
        fs::write(home.join(".ssh").join("config"), ssh).unwrap();
        let roots = Roots {
            home,
            system: dir.0.join("etc-ssh"),
        };
        let path = dir.0.join("cfg").join("inventory.json");
        let mut page = Page::with(None, Some(roots));
        page.open(Some(path));
        (dir, page)
    }

    fn type_in(page: &mut Page, fields: &[(&str, &str)]) {
        for (field, value) in fields {
            let value = (*value).to_owned();
            page.update(match *field {
                "name" => Msg::Name(value),
                "hostname" => Msg::Hostname(value),
                "user" => Msg::User(value),
                "port" => Msg::Port(value),
                "tags" => Msg::Tags(value),
                _ => Msg::Groups(value),
            });
        }
    }

    fn row<'a>(page: &'a Page, name: &str) -> &'a HostRow {
        page.rows.iter().find(|row| row.name == name).unwrap()
    }

    #[test]
    fn the_page_shows_ssh_hosts_typed_in_hosts_and_the_import_problems() {
        let (_dir, mut page) = page_with("Host web01\n  User ann\nHost bad;rm\n  HostName x\n");
        assert_eq!(row(&page, "web01").source, "ssh config");
        assert!(!row(&page, "web01").manual);
        assert!(page.rows.iter().all(|row| !row.name.contains(';')));
        assert!(
            page.issues.iter().any(|issue| issue.contains(":3:")),
            "the refused entry is shown with its line: {:?}",
            page.issues
        );
        page.update(Msg::New);
        type_in(
            &mut page,
            &[
                ("name", "nas"),
                ("hostname", "nas.example.org"),
                ("user", "root"),
                ("port", "2222"),
                ("tags", "#Backup live"),
                ("groups", "home"),
            ],
        );
        page.update(Msg::Save);
        assert!(page.draft.is_none(), "{:?}", page.draft);
        let nas = row(&page, "nas");
        assert!(nas.manual && nas.port == Some(2222) && nas.hostname == "nas.example.org");
        assert_eq!(nas.tags, ["backup", "live"]);
        assert_eq!(page.take_changed(), Some(false));
        assert_eq!(page.take_changed(), None);
        // The view builds, in presentation mode too.
        let _ = view(&page);
        crate::present_view::set(None);
    }

    #[test]
    fn a_host_of_the_ssh_config_takes_tags_but_cannot_be_changed_or_removed() {
        let (_dir, mut page) = page_with("Host web01\n  HostName 10.0.0.1\n");
        page.update(Msg::Edit("web01".into()));
        let draft = page.draft.clone().unwrap();
        assert!(!draft.manual);
        type_in(
            &mut page,
            &[("tags", "prod"), ("name", "other"), ("hostname", "evil")],
        );
        page.update(Msg::Save);
        let web = row(&page, "web01");
        assert_eq!(web.tags, ["prod"]);
        assert_eq!(
            (web.hostname.as_str(), web.source.as_str()),
            ("10.0.0.1", "ssh config")
        );
        // The tag stays when the configuration is read again.
        page.update(Msg::Rescan);
        assert_eq!(page.take_changed(), Some(true));
        assert_eq!(row(&page, "web01").tags, ["prod"]);
        // Removing is for typed-in hosts only.
        page.update(Msg::Remove("web01".into()));
        page.update(Msg::RemoveConfirm);
        assert!(page.rows.iter().any(|row| row.name == "web01"));
    }

    #[test]
    fn bad_input_is_refused_and_the_form_stays() {
        let (_dir, mut page) = page_with("");
        for (fields, wrong) in [
            (vec![("name", "a;b")], "name"),
            (vec![("name", "ok"), ("port", "70000")], "port"),
            (vec![("name", "ok"), ("tags", "a,b c,\u{7}")], "tag"),
            (vec![("name", "ok"), ("hostname", "$(id)")], "address"),
            (vec![("name", "")], "empty"),
        ] {
            page.update(Msg::New);
            type_in(&mut page, &fields);
            page.update(Msg::Save);
            let draft = page
                .draft
                .as_ref()
                .unwrap_or_else(|| panic!("{wrong} was taken"));
            assert!(draft.error.is_some(), "{wrong}");
            assert!(page.rows.is_empty(), "{wrong}");
            page.update(Msg::Cancel);
        }
        // A name taken twice.
        for _ in 0..2 {
            page.update(Msg::New);
            type_in(&mut page, &[("name", "dup")]);
            page.update(Msg::Save);
        }
        assert!(page.draft.as_ref().unwrap().error.is_some());
        assert_eq!(page.rows.len(), 1);
    }

    #[test]
    fn typed_in_hosts_can_be_changed_and_removed_and_the_filter_narrows_down() {
        let (_dir, mut page) = page_with("");
        for name in ["alpha", "beta"] {
            page.update(Msg::New);
            type_in(
                &mut page,
                &[
                    ("name", name),
                    ("tags", if name == "beta" { "prod" } else { "dev" }),
                ],
            );
            page.update(Msg::Save);
        }
        page.update(Msg::Filter("PROD".into()));
        assert_eq!(page.shown().0.len(), 1);
        page.update(Msg::Filter(String::new()));
        page.update(Msg::Edit("alpha".into()));
        type_in(&mut page, &[("name", "gamma")]);
        page.update(Msg::Save);
        assert!(
            page.rows.iter().any(|row| row.name == "gamma")
                && !page.rows.iter().any(|row| row.name == "alpha")
        );
        page.update(Msg::Remove("gamma".into()));
        assert_eq!(page.confirm_remove.as_deref(), Some("gamma"));
        page.update(Msg::RemoveCancel);
        assert_eq!(page.rows.len(), 2);
        page.update(Msg::Remove("gamma".into()));
        page.update(Msg::RemoveConfirm);
        assert_eq!(page.rows.len(), 1);
    }

    #[test]
    fn a_long_list_shows_the_first_hosts_and_says_how_many_more() {
        let (_dir, mut page) = page_with("");
        page.rows = (0..MAX_SHOWN + 5)
            .map(|i| HostRow {
                name: format!("h{i:03}"),
                hostname: format!("h{i:03}"),
                user: None,
                port: None,
                tags: Vec::new(),
                groups: Vec::new(),
                source: "typed in".into(),
                manual: true,
            })
            .collect();
        let (shown, more) = page.shown();
        assert_eq!((shown.len(), more), (MAX_SHOWN, 5));
        let _ = view(&page);
    }
}
