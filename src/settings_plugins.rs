// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Plugins" page of the settings dialog: the master switch, installing a plugin from a
//! file after a review of what it asks for, and the installed plugins (switch, rights, servers,
//! remove).
//!
//! The page never touches files or the runtime. It shows what the application keeps up to date
//! (`State::rows`, the review), and what the user decides leaves as a [`Request`] through
//! `settings_ui::Outcome::Plugins`. A plugin that is not signed or whose signing key changed can
//! only be installed after the user ticks a box that says they trust it (the application checks
//! that again).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use iced::widget::{column, row};
use iced::{Alignment, Element, Length};

use crate::config::Settings;
use crate::i18n::{fill, tr};
use crate::plugin::install::{Need, Review};
use crate::plugin::trust::Trust;
use crate::present_view::text;
use crate::settings_pages::{
    button_of, confirm_row, error_hint, field_button, muted, note_hint, path_row, section, setting,
    switch, switch_with, tick,
};
use crate::settings_ui::{Change, Message};
use crate::theme::{dim, ButtonKind};

/// The id of the path field.
pub const PATH_FIELD: &str = "plugins-path";
/// The file name ending of plugin files (a dropped file must have it).
pub const EXTENSION: &str = "patina-plugin";
/// The plugin documentation.
pub const DOCS_URL: &str = "https://chrweiss123.github.io/patina/docs/plugins/";

/// What the user wants done; the application does it (`App::plugin_request`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Read and check this plugin file for the install review.
    Inspect(PathBuf),
    /// Install the reviewed plugin with these rights and approved servers (`name=host[:port]`).
    /// `accept`: the user ticked "I trust this plugin" (needed when it is not signed or its key
    /// changed).
    Install {
        granted: BTreeSet<String>,
        targets: BTreeSet<String>,
        accept: bool,
    },
    SetEnabled(String, bool),
    /// The rights and servers the user keeps for an installed plugin.
    SetConsent {
        id: String,
        granted: BTreeSet<String>,
        targets: BTreeSet<String>,
    },
    Remove(String),
    OpenDocs,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Path(String),
    Load,
    ReviewRight(String, bool),
    ReviewTarget(String, bool),
    ReviewAccept(bool),
    ReviewInstall,
    ReviewCancel,
    Enabled(String, bool),
    /// "Rights" on a plugin: shows or hides what it may do.
    Details(String),
    Right(String, String, bool),
    Target(String, String, bool),
    Remove(String),
    RemoveConfirm,
    RemoveCancel,
    OpenDocs,
}

/// Where an installed plugin stands, as the page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowState {
    /// Switched off (its own switch, or all plugins are off).
    Off,
    Running,
    Loading,
    /// Could not be loaded or stopped after errors; the reason.
    Failed(String),
}

/// An installed plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The plugin's id.
    pub name: String,
    pub title: String,
    pub version: String,
    pub author: String,
    pub description: String,
    /// The signing key (a fingerprint), if signed.
    pub key: Option<String>,
    pub enabled: bool,
    pub state: RowState,
    /// The rights the manifest asks for with the reason each gives, in its order.
    pub asked: Vec<(String, String)>,
    pub granted: BTreeSet<String>,
    /// The servers the manifest declares (`name=host[:port]`).
    pub targets: Vec<String>,
    pub approved: BTreeSet<String>,
}

/// A package waiting for the user's decision.
#[derive(Clone, Debug)]
struct Reviewing {
    review: Review,
    granted: BTreeSet<String>,
    targets: BTreeSet<String>,
    accept: bool,
}

#[derive(Debug, Default)]
pub struct State {
    pub rows: Vec<Row>,
    /// Folders of the plugins that could not be read, with the reason.
    pub problems: Vec<String>,
    path: String,
    review: Option<Reviewing>,
    /// The plugin whose rights are shown.
    open: Option<String>,
    removing: Option<String>,
    /// The last thing that went wrong or worked (text, is an error).
    pub note: Option<(String, bool)>,
}

impl State {
    pub fn set_path(&mut self, path: &Path) {
        self.path = path.display().to_string();
    }

    /// A package read and checked: the review opens with the defaults (a new plugin starts with
    /// nothing granted, an update with what was granted).
    pub fn set_review(&mut self, review: Review) {
        let (granted, targets) = match (&review.need, &review.previous) {
            (Need::Fresh, _) | (_, None) => (BTreeSet::new(), BTreeSet::new()),
            (_, Some(c)) => (c.granted.clone(), c.targets.clone()),
        };
        self.note = None;
        self.review = Some(Reviewing {
            review,
            granted,
            targets,
            accept: false,
        });
    }

    pub fn show_list(&mut self) {
        self.review = None;
    }

    /// The package under review.
    pub fn review(&self) -> Option<&Review> {
        self.review.as_ref().map(|r| &r.review)
    }

    pub fn reviewing(&self) -> bool {
        self.review.is_some()
    }

    /// The review is done (installed or dropped).
    pub fn close_review(&mut self) {
        self.review = None;
    }

    pub fn update(&mut self, msg: Msg) -> Option<Request> {
        match msg {
            Msg::Path(path) => {
                self.path = path;
                None
            }
            Msg::Load => {
                let path = self.path.trim().to_owned();
                (!path.is_empty()).then(|| Request::Inspect(PathBuf::from(path)))
            }
            Msg::ReviewRight(right, on) => {
                if let Some(r) = &mut self.review {
                    set(&mut r.granted, right, on);
                    if !r.granted.contains("net.fetch") {
                        r.targets.clear();
                    }
                }
                None
            }
            Msg::ReviewTarget(target, on) => {
                if let Some(r) = &mut self.review {
                    if r.granted.contains("net.fetch") {
                        set(&mut r.targets, target, on);
                    }
                }
                None
            }
            Msg::ReviewAccept(on) => {
                if let Some(r) = &mut self.review {
                    r.accept = on;
                }
                None
            }
            Msg::ReviewInstall => {
                let r = self.review.as_ref()?;
                if r.review.danger() && !r.accept {
                    return None;
                }
                Some(Request::Install {
                    granted: r.granted.clone(),
                    targets: r.targets.clone(),
                    accept: r.accept,
                })
            }
            Msg::ReviewCancel => {
                self.review = None;
                None
            }
            Msg::Enabled(id, on) => Some(Request::SetEnabled(id, on)),
            Msg::Details(id) => {
                self.open = if self.open.as_deref() == Some(&id) {
                    None
                } else {
                    Some(id)
                };
                None
            }
            Msg::Right(id, right, on) => {
                let row = self.rows.iter().find(|r| r.name == id)?;
                let mut granted = row.granted.clone();
                set(&mut granted, right, on);
                let mut targets = row.approved.clone();
                if !granted.contains("net.fetch") {
                    targets.clear();
                }
                Some(Request::SetConsent {
                    id,
                    granted,
                    targets,
                })
            }
            Msg::Target(id, target, on) => {
                let row = self.rows.iter().find(|r| r.name == id)?;
                if !row.granted.contains("net.fetch") {
                    return None;
                }
                let mut targets = row.approved.clone();
                set(&mut targets, target, on);
                Some(Request::SetConsent {
                    id,
                    granted: row.granted.clone(),
                    targets,
                })
            }
            Msg::Remove(id) => {
                self.removing = Some(id);
                None
            }
            Msg::RemoveCancel => {
                self.removing = None;
                None
            }
            Msg::RemoveConfirm => self.removing.take().map(Request::Remove),
            Msg::OpenDocs => Some(Request::OpenDocs),
        }
    }
}

fn set(into: &mut BTreeSet<String>, value: String, on: bool) {
    if on {
        into.insert(value);
    } else {
        into.remove(&value);
    }
}

/// Whether `path` is a plugin file by its name.
pub fn is_plugin_file(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == EXTENSION)
}

/// `path` with the home folder as `~`, made safe to show.
pub fn shown_path(path: &Path, home: Option<&Path>) -> String {
    let text = match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if !rest.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    };
    crate::plugin::shown(&text, 200)
}

fn msg(msg: Msg) -> Message {
    Message::Plugins(msg)
}

/// The short form of a key fingerprint.
fn short(key: &str) -> String {
    key.chars().take(16).collect()
}

pub fn view<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    let mut sections: Vec<Element<'a, Message>> = vec![section(
        None,
        vec![
            setting(
                tr("Plugins").to_owned(),
                Some(tr("Plugins add views, commands and bar items. Each one only gets what you allow.").to_owned()),
                switch(settings.plugins.enabled, Change::PluginsEnabled),
            ),
            setting(
                tr("Documentation").to_owned(),
                None,
                button_of(tr("Open"), ButtonKind::Secondary, Some(msg(Msg::OpenDocs))),
            ),
        ],
    )];
    if !settings.plugins.enabled {
        sections.push(muted(tr("All plugins are off.").to_owned()));
    }
    sections.push(install_section(state));
    if let Some(r) = &state.review {
        sections.push(review_section(r));
    }
    sections.push(list_section(state));
    column(sections)
        .spacing(dim::space_xxl())
        .width(Length::Fill)
        .into()
}

fn install_section<'a>(state: &'a State) -> Element<'a, Message> {
    let load = field_button(
        tr("Load"),
        ButtonKind::Primary,
        (!state.path.trim().is_empty()).then(|| msg(Msg::Load)),
    );
    let mut rows = vec![path_row(
        PATH_FIELD,
        tr("Path of a .patina-plugin file"),
        &state.path,
        |value| msg(Msg::Path(value)),
        Some(msg(Msg::Load)),
        load,
    )];
    rows.push(muted(
        tr("You can also drop a plugin file on the window.").to_owned(),
    ));
    if let Some((note, is_error)) = &state.note {
        rows.push(if *is_error {
            error_hint(note.clone())
        } else {
            note_hint(note.clone())
        });
    }
    section(Some(tr("Install from file")), rows)
}

fn review_section<'a>(r: &'a Reviewing) -> Element<'a, Message> {
    let m = &r.review.package.manifest;
    let title = fill(
        tr("{name} {version} by {author}"),
        &[
            ("name", &crate::plugin::shown(&m.name, 60)),
            ("version", &m.version),
            ("author", &crate::plugin::shown(&m.authors.join(", "), 80)),
        ],
    );
    let mut rows: Vec<Element<'a, Message>> = vec![
        text(title).size(dim::font_ui()).into(),
        muted(crate::plugin::shown(&m.description, 400)),
    ];
    rows.push(match &r.review.trust {
        Trust::Unsigned { .. } => {
            error_hint(tr("Not signed. Nobody vouches for who made it.").to_owned())
        }
        Trust::NewKey { key } => note_hint(fill(
            tr("Signed with a key not seen before: {key}"),
            &[("key", &short(key))],
        )),
        Trust::Known { key } => muted(fill(
            tr("Signed with the key you know: {key}"),
            &[("key", &short(key))],
        )),
        Trust::Changed { old, new } => error_hint(fill(
            tr("Signed with another key than before. Before: {old}. Now: {new}."),
            &[("old", &short(old)), ("new", &short(new))],
        )),
    });
    if let Some(version) = &r.review.installed_version {
        rows.push(muted(fill(
            tr("Replaces the installed version {version}."),
            &[("version", version)],
        )));
    }
    if m.rights.is_empty() {
        rows.push(muted(tr("It asks for no rights.").to_owned()));
    }
    for ask in &m.rights {
        let id = ask.id.clone();
        let label = format!("{}: {}", ask.id, crate::plugin::shown(&ask.why, 160));
        rows.push(tick(&label, r.granted.contains(&ask.id), move |on| {
            msg(Msg::ReviewRight(id.clone(), on))
        }));
    }
    if r.granted.contains("net.fetch") {
        for target in &m.net {
            let id = target.id();
            let label = fill(tr("May contact {server}"), &[("server", &id)]);
            rows.push(tick(&label, r.targets.contains(&id), move |on| {
                msg(Msg::ReviewTarget(id.clone(), on))
            }));
        }
    }
    if r.review.danger() {
        rows.push(tick(tr("I trust this plugin"), r.accept, |on| {
            msg(Msg::ReviewAccept(on))
        }));
    }
    let can = !r.review.danger() || r.accept;
    rows.push(
        row![
            button_of(
                tr("Cancel"),
                ButtonKind::Secondary,
                Some(msg(Msg::ReviewCancel))
            ),
            button_of(
                tr("Install"),
                ButtonKind::Primary,
                can.then(|| msg(Msg::ReviewInstall)),
            ),
        ]
        .spacing(dim::space_m())
        .align_y(Alignment::Center)
        .into(),
    );
    section(Some(tr("Review")), rows)
}

fn list_section<'a>(state: &'a State) -> Element<'a, Message> {
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    if state.rows.is_empty() {
        rows.push(muted(tr("No plugins are installed.").to_owned()));
    }
    for plugin in &state.rows {
        rows.push(plugin_row(state, plugin));
    }
    for problem in &state.problems {
        rows.push(error_hint(problem.clone()));
    }
    section(Some(tr("Installed plugins")), rows)
}

fn plugin_row<'a>(state: &'a State, p: &'a Row) -> Element<'a, Message> {
    let id = p.name.clone();
    let title = fill(
        tr("{title} {version}"),
        &[("title", &p.title), ("version", &p.version)],
    );
    let status = match &p.state {
        RowState::Off => tr("Off").to_owned(),
        RowState::Loading => tr("Starting…").to_owned(),
        RowState::Running => tr("Running").to_owned(),
        RowState::Failed(why) => fill(tr("Stopped: {reason}"), &[("reason", why)]),
    };
    let mut hint = status;
    if !p.author.is_empty() {
        hint = format!("{hint} · {}", p.author);
    }
    if !p.description.is_empty() {
        hint = format!("{hint} · {}", p.description);
    }
    let toggle = {
        let id = id.clone();
        switch_with(p.enabled, move |on| msg(Msg::Enabled(id.clone(), on)))
    };
    let shown = state.open.as_deref() == Some(p.name.as_str());
    let controls = row![
        button_of(
            if shown {
                tr("Hide rights")
            } else {
                tr("Rights")
            },
            ButtonKind::Secondary,
            Some(msg(Msg::Details(id.clone()))),
        ),
        button_of(
            tr("Remove"),
            ButtonKind::Danger,
            Some(msg(Msg::Remove(id.clone())))
        ),
        toggle,
    ]
    .spacing(dim::space_m())
    .align_y(Alignment::Center);
    let mut body = column![setting(title, Some(hint), controls.into())].width(Length::Fill);
    if shown {
        if p.asked.is_empty() {
            body = body.push(muted(tr("It asks for no rights.").to_owned()));
        }
        for (right, why) in &p.asked {
            let (plugin, name) = (id.clone(), right.clone());
            let label = format!("{right}: {}", crate::plugin::shown(why, 160));
            body = body.push(tick(&label, p.granted.contains(right), move |on| {
                msg(Msg::Right(plugin.clone(), name.clone(), on))
            }));
        }
        if p.granted.contains("net.fetch") {
            for target in &p.targets {
                let (plugin, name) = (id.clone(), target.clone());
                let label = fill(tr("May contact {server}"), &[("server", target)]);
                body = body.push(tick(&label, p.approved.contains(target), move |on| {
                    msg(Msg::Target(plugin.clone(), name.clone(), on))
                }));
            }
        }
        if let Some(key) = &p.key {
            body = body.push(muted(fill(
                tr("Signed with the key {key}"),
                &[("key", &short(key))],
            )));
        } else {
            body = body.push(muted(tr("Not signed.").to_owned()));
        }
    }
    if state.removing.as_deref() == Some(p.name.as_str()) {
        body = body.push(confirm_row(
            &fill(tr("Remove “{plugin}”?"), &[("plugin", &p.title)]),
            msg(Msg::RemoveCancel),
            tr("Remove"),
            msg(Msg::RemoveConfirm),
        ));
    }
    body.spacing(dim::space_s()).into()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A row for tests of other pages.
    pub(crate) fn row(name: &str) -> Row {
        Row {
            name: name.to_owned(),
            title: name.to_owned(),
            version: "1.0.0".to_owned(),
            author: String::new(),
            description: String::new(),
            key: None,
            enabled: true,
            state: RowState::Running,
            asked: Vec::new(),
            granted: BTreeSet::new(),
            targets: Vec::new(),
            approved: BTreeSet::new(),
        }
    }

    fn with_rows() -> State {
        let mut state = State::default();
        let mut a = row("alarms");
        a.asked = vec![
            ("net.fetch".into(), "x".into()),
            ("store".into(), "y".into()),
        ];
        a.granted = ["net.fetch".to_owned()].into();
        a.targets = vec!["api=example.org".into()];
        a.approved = ["api=example.org".to_owned()].into();
        state.rows = vec![a];
        state
    }

    #[test]
    fn load_needs_a_path() {
        let mut state = State::default();
        assert_eq!(state.update(Msg::Load), None);
        state.update(Msg::Path("  /tmp/a.patina-plugin ".into()));
        assert_eq!(
            state.update(Msg::Load),
            Some(Request::Inspect(PathBuf::from("/tmp/a.patina-plugin")))
        );
    }

    #[test]
    fn revoking_net_fetch_drops_the_servers() {
        let mut state = with_rows();
        let request = state.update(Msg::Right("alarms".into(), "net.fetch".into(), false));
        assert_eq!(
            request,
            Some(Request::SetConsent {
                id: "alarms".into(),
                granted: BTreeSet::new(),
                targets: BTreeSet::new(),
            })
        );
    }

    #[test]
    fn a_server_needs_the_net_right() {
        let mut state = with_rows();
        state.rows[0].granted.clear();
        assert_eq!(
            state.update(Msg::Target(
                "alarms".into(),
                "api=example.org".into(),
                false
            )),
            None
        );
    }

    #[test]
    fn remove_asks_first() {
        let mut state = with_rows();
        assert_eq!(state.update(Msg::Remove("alarms".into())), None);
        assert_eq!(state.update(Msg::RemoveCancel), None);
        assert_eq!(state.update(Msg::RemoveConfirm), None);
        state.update(Msg::Remove("alarms".into()));
        assert_eq!(
            state.update(Msg::RemoveConfirm),
            Some(Request::Remove("alarms".into()))
        );
    }

    #[test]
    fn plugin_files_are_known_by_their_ending() {
        assert!(is_plugin_file(Path::new("/a/b.patina-plugin")));
        assert!(!is_plugin_file(Path::new("/a/b.zip")));
    }

    #[test]
    fn paths_show_the_home_as_tilde() {
        assert_eq!(
            shown_path(Path::new("/home/u/x/a"), Some(Path::new("/home/u"))),
            "~/x/a"
        );
    }
}
