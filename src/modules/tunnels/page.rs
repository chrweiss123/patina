// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Tunnels" page of the settings dialog: the list of SSH tunnels (`tunnels.toml`) and, for
//! the selected one, its fields.
//!
//! Nothing here starts a tunnel: they start only from a click on Start (header bar, command
//! palette, context menu). Adding, copying, deleting and the kind apply at once; the text
//! fields are applied after a pause in typing, when another tunnel or page is chosen and when
//! the dialog closes, like the names on the "Layouts" page. A tunnel with a problem is kept
//! but cannot start; the page says why. With the system policy against tunnels the page only
//! shows the list.

use std::time::Instant;

use iced::widget::{column, row, space};
use iced::{Element, Length, Subscription};

use crate::cleantext;
use crate::config::{Settings, Value};
use crate::focus;
use crate::i18n::{fill, tr};
use crate::listwindow;
use crate::policy::{self, Locked};
use crate::settings_pages::{
    advanced, after_remove, button_of, choice_pick, clamp_selected, confirm_row, error_hint, field,
    list_row, list_row_stop, muted, note_hint, page, policy_hint, section, segmented_of, setting,
    SaveTimer,
};
use crate::settings_ui::{Category, Message};
use crate::theme::{dim, ButtonKind};
use crate::tunnels::allowed::{self, PolicyRefusal};
use crate::tunnels::{
    self, check_set, parse_port, Kind, Tunnel, TunnelSet, DEFAULT_BIND, MAX_NAME_CHARS, MAX_TUNNELS,
};

/// Id of the box of a long list.
const LIST_ID: &str = "settings-tunnel-list";
/// The ids of the text fields (keyboard focus).
pub const NAME_FIELD: &str = "tunnel-name";
const HOST_FIELD: &str = "tunnel-host";
const USER_FIELD: &str = "tunnel-user";
const SSH_PORT_FIELD: &str = "tunnel-ssh-port";
const JUMP_FIELD: &str = "tunnel-jump";
const BIND_FIELD: &str = "tunnel-bind";
const LISTEN_FIELD: &str = "tunnel-listen";
const TARGET_FIELD: &str = "tunnel-target";
const TARGET_PORT_FIELD: &str = "tunnel-target-port";
const FIELD_WIDTH: f32 = 260.0;
const PORT_WIDTH: f32 = 120.0;
/// Most hosts offered in "Choose from your hosts".
const MAX_HOST_CHOICES: usize = 500;

/// A text field of the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Host,
    User,
    SshPort,
    /// Jump hosts, comma-separated.
    Jump,
    Bind,
    Listen,
    Target,
    TargetPort,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// A row of the list.
    Select(usize),
    Add,
    Duplicate,
    Delete,
    DeleteConfirm,
    DeleteCancel,
    Kind(Kind),
    /// Text typed into a field.
    Edit(Field, String),
    /// A host of "Choose from your hosts" (an index into `known_hosts`).
    PickHost(usize),
    /// The ssh hosts of the host sources (name, user), loaded by the application.
    Hosts(Vec<(String, Option<String>)>),
    /// Timer while a text edit waits to be applied.
    Tick(Instant),
    /// The box of a long list was scrolled.
    ListScrolled(listwindow::View),
}

/// The text of the fields of the selected tunnel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Form {
    pub name: String,
    pub host: String,
    pub user: String,
    pub ssh_port: String,
    pub jump: String,
    pub bind: String,
    pub listen: String,
    pub target: String,
    pub target_port: String,
}

impl Form {
    /// The fields of `tunnel`.
    fn of(tunnel: &Tunnel) -> Self {
        let port = |port: Option<u16>| port.map(|port| port.to_string()).unwrap_or_default();
        Self {
            name: tunnel.name.clone(),
            host: tunnel.host.clone(),
            user: tunnel.user.clone().unwrap_or_default(),
            ssh_port: port(tunnel.ssh_port),
            jump: tunnel.jump.join(", "),
            bind: tunnel.bind.clone(),
            listen: port(Some(tunnel.listen).filter(|port| *port > 0)),
            target: tunnel.target.clone().unwrap_or_default(),
            target_port: port(tunnel.target_port),
        }
    }

    fn text_mut(&mut self, field: Field) -> &mut String {
        match field {
            Field::Name => &mut self.name,
            Field::Host => &mut self.host,
            Field::User => &mut self.user,
            Field::SshPort => &mut self.ssh_port,
            Field::Jump => &mut self.jump,
            Field::Bind => &mut self.bind,
            Field::Listen => &mut self.listen,
            Field::Target => &mut self.target,
            Field::TargetPort => &mut self.target_port,
        }
    }

    /// The file keys of the fields that differ from those of `tunnel`: the user typed them.
    fn typed_keys(&self, tunnel: &Tunnel) -> Vec<&'static str> {
        let stored = Self::of(tunnel);
        [
            ("name", self.name == stored.name),
            ("host", self.host == stored.host),
            ("user", self.user == stored.user),
            ("ssh_port", self.ssh_port == stored.ssh_port),
            ("jump", self.jump == stored.jump),
            ("bind", self.bind == stored.bind),
            ("listen", self.listen == stored.listen),
            ("target", self.target == stored.target),
            ("target_port", self.target_port == stored.target_port),
        ]
        .into_iter()
        .filter_map(|(key, same)| (!same).then_some(key))
        .collect()
    }

    /// `tunnel` with the typed values (its kind and the keys Patina does not know stay). A port
    /// that is not a number becomes 0, which is a problem of the tunnel the page shows; a SOCKS
    /// tunnel has no target (the typed one comes back with another kind). A value of the file
    /// that could not be used (out of range, of the wrong type, a duplicate) goes once its field
    /// is typed in: the typed value replaces it.
    fn applied_to(&self, tunnel: &Tunnel) -> Tunnel {
        let text = |value: &str| Some(value.trim().to_owned()).filter(|value| !value.is_empty());
        let port = |value: &str| text(value).map(|value| parse_port(&value).unwrap_or(0));
        let target = tunnel.kind.has_target();
        let typed = self.typed_keys(tunnel);
        Tunnel {
            name: self.name.trim().to_owned(),
            host: self.host.trim().to_owned(),
            user: text(&self.user),
            ssh_port: port(&self.ssh_port),
            jump: self
                .jump
                .split(',')
                .map(str::trim)
                .filter(|hop| !hop.is_empty())
                .map(str::to_owned)
                .collect(),
            bind: text(&self.bind).unwrap_or_else(|| DEFAULT_BIND.to_owned()),
            listen: port(&self.listen).unwrap_or(0),
            target: text(&self.target).filter(|_| target),
            target_port: port(&self.target_port).filter(|_| target),
            extra: without_keys(&tunnel.extra, &typed),
            ..tunnel.clone()
        }
    }
}

/// `extra` without the entries of `keys`.
fn without_keys(extra: &[(String, Value)], keys: &[&str]) -> Vec<(String, Value)> {
    extra
        .iter()
        .filter(|(key, _)| !keys.contains(&key.as_str()))
        .cloned()
        .collect()
}

#[derive(Default)]
pub struct State {
    /// The tunnel being edited: an index into the list.
    pub selected: Option<usize>,
    /// Its name as stored (found again by it when the file changes while an edit waits).
    editing: Option<String>,
    pub form: Form,
    /// When the text edits are applied (an edit waits while it is pending).
    pub save: SaveTimer,
    pub confirm_delete: bool,
    /// Where the box of a long list is scrolled to.
    pub list_view: listwindow::View,
    /// The ssh hosts of the host sources (name, user) for "Choose from your hosts".
    pub known_hosts: Vec<(String, Option<String>)>,
    /// The page was opened: the application loads the hosts once (see `take_hosts_wanted`).
    hosts_wanted: bool,
    /// The keys (`Tunnel::key`) of the tunnels that run now (kept in step by the application).
    pub running: Vec<String>,
}

impl State {
    pub fn new() -> Self {
        Self::default()
    }

    /// The list box's id and the offset that shows the selected tunnel, if it is out of view
    /// in a list of `count`.
    pub fn reveal(&self, count: usize) -> Option<(&'static str, f32)> {
        let pitch = dim::menu_row_height() + dim::space_xs();
        listwindow::reveal(self.list_view, count, self.selected?, pitch).map(|y| (LIST_ID, y))
    }

    /// The page is shown: select the first tunnel, fill the fields and ask for the hosts.
    pub fn open(&mut self, settings: &Settings) {
        self.selected = (!settings.tunnels.list.is_empty()).then_some(0);
        self.load(settings);
        self.hosts_wanted = true;
    }

    /// Whether the application should load the hosts for "Choose from your hosts" (once per
    /// opening of the page).
    pub fn take_hosts_wanted(&mut self) -> bool {
        std::mem::take(&mut self.hosts_wanted)
    }

    /// Fills the fields from the selected tunnel.
    fn load(&mut self, settings: &Settings) {
        let tunnel = self
            .selected
            .and_then(|index| settings.tunnels.list.get(index));
        self.editing = tunnel.map(|tunnel| tunnel.name.clone());
        self.form = tunnel.map(Form::of).unwrap_or_default();
        self.save.clear();
        self.confirm_delete = false;
    }

    /// The tunnels file changed from outside: show it unless the user is typing.
    pub fn settings_reloaded(&mut self, settings: &Settings) {
        // An edit waits: it stays with its tunnel (found by name), or goes with it.
        if self.save.pending() {
            match self.position(settings) {
                Some(index) => {
                    self.selected = Some(index);
                    return;
                }
                None => self.save.clear(),
            }
        }
        self.selected = clamp_selected(self.selected, settings.tunnels.list.len());
        self.load(settings);
    }

    /// Where the edited tunnel is in `settings`.
    fn position(&self, settings: &Settings) -> Option<usize> {
        let key = crate::tunnels::name_key(self.editing.as_deref()?);
        settings
            .tunnels
            .list
            .iter()
            .position(|tunnel| tunnel.key() == key)
    }

    /// The settings with the pending text edits, if there are some (and they change something).
    pub fn flush(&mut self, current: &Settings) -> Option<Settings> {
        if !self.save.take() {
            return None;
        }
        let index = self
            .selected
            .filter(|index| *index < current.tunnels.list.len())?;
        let mut settings = current.clone();
        let tunnel = self.form.applied_to(&settings.tunnels.list[index]);
        self.editing = Some(tunnel.name.clone());
        settings.tunnels.list[index] = tunnel;
        check_set(&mut settings.tunnels);
        (settings != *current).then_some(settings)
    }

    /// A timer exists only while an edit waits to be applied.
    pub fn subscription(&self) -> Subscription<Msg> {
        self.save.subscription(Msg::Tick)
    }

    /// The settings with the pending edits already in them (or a plain copy).
    fn base(&mut self, current: &Settings) -> Settings {
        self.flush(current).unwrap_or_else(|| current.clone())
    }

    /// Adds `tunnel` (under a free name) at the end and selects it.
    fn push(&mut self, current: &Settings, mut tunnel: Tunnel) -> Option<Settings> {
        let mut settings = self.base(current);
        if settings.tunnels.list.len() >= MAX_TUNNELS {
            return (settings != *current).then_some(settings);
        }
        tunnel.name = cleantext::free_name(&tunnel.name, MAX_NAME_CHARS, |name| {
            settings.tunnels.get(name).is_some()
        });
        settings.tunnels.list.push(tunnel);
        check_set(&mut settings.tunnels);
        self.selected = Some(settings.tunnels.list.len() - 1);
        self.load(&settings);
        Some(settings)
    }

    /// Handles a page message; returns new settings to apply, if any.
    pub fn update(&mut self, msg: Msg, current: &Settings) -> Option<Settings> {
        match msg {
            Msg::Select(index) => {
                let flushed = self.flush(current);
                let settings = flushed.as_ref().unwrap_or(current);
                self.selected = (index < settings.tunnels.list.len()).then_some(index);
                self.load(settings);
                flushed
            }
            Msg::Add => {
                let tunnel = Tunnel {
                    name: tr("New tunnel").to_owned(),
                    ..Tunnel::default()
                };
                self.push(current, tunnel)
            }
            Msg::Duplicate => {
                let settings = self.base(current);
                let copy = self
                    .selected
                    .and_then(|index| settings.tunnels.list.get(index))
                    .cloned();
                let added = copy.and_then(|tunnel| self.push(&settings, tunnel));
                added.or_else(|| (settings != *current).then_some(settings))
            }
            Msg::Delete => {
                self.confirm_delete = self.selected.is_some();
                None
            }
            Msg::DeleteCancel => {
                self.confirm_delete = false;
                None
            }
            Msg::DeleteConfirm => {
                let mut settings = self.base(current);
                if let Some(index) = self
                    .selected
                    .filter(|index| self.confirm_delete && *index < settings.tunnels.list.len())
                {
                    settings.tunnels.list.remove(index);
                    check_set(&mut settings.tunnels);
                    // The tunnel that moved up takes its place, else the one before.
                    self.selected = after_remove(index, settings.tunnels.list.len());
                }
                self.load(&settings);
                (settings != *current).then_some(settings)
            }
            Msg::Kind(kind) => {
                let mut settings = self.base(current);
                let index = self
                    .selected
                    .filter(|index| *index < settings.tunnels.list.len())?;
                let mut tunnel = settings.tunnels.list[index].clone();
                tunnel.kind = kind;
                // The chosen kind replaces one of the file that could not be used.
                tunnel.extra = without_keys(&tunnel.extra, &["kind"]);
                settings.tunnels.list[index] = self.form.applied_to(&tunnel);
                check_set(&mut settings.tunnels);
                (settings != *current).then_some(settings)
            }
            Msg::Edit(which, text) => {
                *self.form.text_mut(which) = text;
                self.save.touch();
                None
            }
            Msg::PickHost(index) => {
                let (host, user) = self.known_hosts.get(index)?.clone();
                self.form.host = host;
                self.form.user = user.unwrap_or_default();
                self.save.touch();
                self.flush(current)
            }
            Msg::Hosts(hosts) => {
                self.known_hosts = hosts;
                None
            }
            Msg::Tick(now) if self.save.due(now) => self.flush(current),
            Msg::Tick(_) => None,
            Msg::ListScrolled(view) => {
                self.list_view = view;
                None
            }
        }
    }
}

/// The ssh hosts of a host list as name and user (for "Choose from your hosts"): `tsh` hosts
/// are left out, each name once, at most [`MAX_HOST_CHOICES`].
pub fn ssh_hosts(hosts: Vec<crate::hosts::Host>) -> Vec<(String, Option<String>)> {
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    for host in hosts {
        if !host.connect.is_ssh() || !tunnels::valid_host(&host.name) {
            continue;
        }
        if out.iter().any(|(name, _)| *name == host.name) {
            continue;
        }
        out.push((host.name, host.user));
        if out.len() == MAX_HOST_CHOICES {
            break;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

fn msg(msg: Msg) -> Message {
    Message::Tunnels(msg)
}

fn action_button<'a>(
    label: &'static str,
    on_press: Option<Msg>,
    kind: ButtonKind,
) -> Element<'a, Message> {
    button_of(tr(label), kind, on_press.map(msg))
}

pub fn view<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    let policy = policy::current();
    let locked = policy.locked(Locked::Tunnels);
    let mut sections = vec![
        intro_section(locked),
        list_section(state, &settings.tunnels, locked),
    ];
    if !locked {
        if let Some(tunnel) = state
            .selected
            .and_then(|index| settings.tunnels.list.get(index))
        {
            sections.push(editor_section(state, tunnel, policy));
            sections.push(advanced(Category::Tunnels, changed(tunnel), || {
                vec![section(
                    Some(tr("More options")),
                    advanced_rows(state, tunnel),
                )]
            }));
        }
    }
    page(sections)
}

/// How many options of the editor's "Advanced" block are set for `tunnel`.
pub(crate) fn changed(tunnel: &Tunnel) -> usize {
    usize::from(tunnel.user.is_some())
        + usize::from(tunnel.ssh_port.is_some())
        + usize::from(!tunnel.jump.is_empty())
        + usize::from(tunnel.bind != DEFAULT_BIND)
}

/// The fields that are optional or come from `~/.ssh/config`, and the listen address
/// (127.0.0.1 unless others must connect).
fn advanced_rows<'a>(state: &'a State, tunnel: &Tunnel) -> Vec<Element<'a, Message>> {
    let listen_hint = if tunnel.kind == Kind::Remote {
        tr("On the SSH host. 127.0.0.1 unless others there need it.")
    } else {
        tr("On this computer. 127.0.0.1 unless other computers need it.")
    };
    vec![
        setting(
            tr("User (optional)").to_owned(),
            None,
            text_field(state, USER_FIELD, Field::User, "", FIELD_WIDTH),
        ),
        setting(
            tr("SSH port (optional)").to_owned(),
            None,
            text_field(state, SSH_PORT_FIELD, Field::SshPort, "22", PORT_WIDTH),
        ),
        setting(
            tr("Jump hosts (optional)").to_owned(),
            Some(tr("[user@]host[:port], in order, separated by commas.").to_owned()),
            text_field(state, JUMP_FIELD, Field::Jump, "", FIELD_WIDTH),
        ),
        setting(
            tr("Listen address").to_owned(),
            Some(listen_hint.to_owned()),
            text_field(state, BIND_FIELD, Field::Bind, DEFAULT_BIND, FIELD_WIDTH),
        ),
    ]
}

fn intro_section<'a>(locked: bool) -> Element<'a, Message> {
    let mut rows = vec![muted(
        tr("Tunnels start only when you click Start: in the header bar, the command palette or the context menu. ssh reads your ~/.ssh/config as usual.")
            .to_owned(),
    )];
    if locked {
        rows.push(error_hint(PolicyRefusal::Disabled.message()));
        rows.push(muted(policy_hint()));
    }
    section(Some(tr("How it works")), rows)
}

fn list_section<'a>(state: &'a State, set: &'a TunnelSet, locked: bool) -> Element<'a, Message> {
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    if set.list.is_empty() {
        rows.push(muted(
            tr("No tunnels yet. Add one with “Add tunnel”.").to_owned(),
        ));
    }
    let group = focus::new_group();
    let list = listwindow::page_list(
        LIST_ID,
        set.list.len(),
        state.list_view,
        dim::menu_row_height(),
        dim::space_xs(),
        |index| {
            let tunnel = &set.list[index];
            let badge = tunnel.problem.as_ref().map(|_| tr("cannot start"));
            list_row(
                group,
                msg(Msg::Select(index)),
                crate::palette_entries::plain(&tunnel.name),
                badge,
                tunnel.summary(),
                state.selected == Some(index),
            )
        },
        |index| list_row_stop(group, msg(Msg::Select(index))),
        |view| msg(Msg::ListScrolled(view)),
    );
    let selected = state
        .selected
        .filter(|index| !locked && *index < set.list.len());
    let full = set.list.len() >= MAX_TUNNELS;
    let delete: Element<'a, Message> = if state.confirm_delete && !locked {
        confirm_row(
            tr("Delete this tunnel?"),
            msg(Msg::DeleteCancel),
            tr("Delete"),
            msg(Msg::DeleteConfirm),
        )
    } else {
        action_button("Delete", selected.map(|_| Msg::Delete), ButtonKind::Danger)
    };
    let buttons = row![
        action_button(
            "Add tunnel",
            (!locked && !full).then_some(Msg::Add),
            ButtonKind::Secondary
        ),
        action_button(
            "Duplicate",
            selected.filter(|_| !full).map(|_| Msg::Duplicate),
            ButtonKind::Secondary
        ),
        space::horizontal(),
        delete
    ]
    .spacing(dim::space_m())
    .align_y(iced::Alignment::Center);
    section(
        Some(tr("SSH tunnels")),
        vec![
            column![column(rows).spacing(dim::space_xs()), list, buttons]
                .spacing(dim::space_m())
                .into(),
        ],
    )
}

/// A text field of the form.
fn text_field<'a>(
    state: &'a State,
    id: &'static str,
    which: Field,
    placeholder: &str,
    width: f32,
) -> Element<'a, Message> {
    let value = match which {
        Field::Name => &state.form.name,
        Field::Host => &state.form.host,
        Field::User => &state.form.user,
        Field::SshPort => &state.form.ssh_port,
        Field::Jump => &state.form.jump,
        Field::Bind => &state.form.bind,
        Field::Listen => &state.form.listen,
        Field::Target => &state.form.target,
        Field::TargetPort => &state.form.target_port,
    };
    field(
        id,
        placeholder,
        value,
        move |text| msg(Msg::Edit(which, text)),
        Length::Fixed(dim::scaled(width)),
    )
}

fn editor_section<'a>(
    state: &'a State,
    tunnel: &'a Tunnel,
    rules: &crate::policy::Policy,
) -> Element<'a, Message> {
    let mut rows: Vec<Element<'a, Message>> = vec![setting(
        tr("Name").to_owned(),
        Some(tr("Shown in the list, the header bar and the command palette.").to_owned()),
        text_field(
            state,
            NAME_FIELD,
            Field::Name,
            tr("e.g. Postgres prod"),
            FIELD_WIDTH,
        ),
    )];
    let kinds: Vec<(Kind, String)> = Kind::ALL
        .into_iter()
        .map(|kind| (kind, kind.label().to_owned()))
        .collect();
    rows.push(setting(
        tr("Kind of tunnel").to_owned(),
        Some(
            tr("Local: a port here leads to a target seen from the SSH host. SOCKS: a proxy here. Remote: a port on the SSH host leads to a target seen from here.")
                .to_owned(),
        ),
        segmented_of(kinds, tunnel.kind, |kind| msg(Msg::Kind(kind))),
    ));
    if !allowed::kind_allowed(rules, tunnel.kind) {
        rows.push(error_hint(PolicyRefusal::Kind(tunnel.kind).message()));
    }
    rows.push(setting(
        tr("SSH host").to_owned(),
        Some(tr("An alias of your ~/.ssh/config, a host name or an IP address.").to_owned()),
        text_field(state, HOST_FIELD, Field::Host, "db-bastion", FIELD_WIDTH),
    ));
    if !state.known_hosts.is_empty() {
        let mut options: Vec<(Option<usize>, String)> =
            vec![(None, tr("Choose from your hosts").to_owned())];
        options.extend(
            state
                .known_hosts
                .iter()
                .enumerate()
                .map(|(index, (host, user))| {
                    let shown = match user {
                        Some(user) => format!("{user}@{host}"),
                        None => host.clone(),
                    };
                    (Some(index), shown)
                }),
        );
        rows.push(setting(
            String::new(),
            None,
            choice_pick(
                options,
                None,
                |pick| match pick {
                    Some(index) => msg(Msg::PickHost(index)),
                    None => Message::FieldSubmitted,
                },
                FIELD_WIDTH,
            ),
        ));
    }
    rows.push(setting(
        tr("Listen port").to_owned(),
        None,
        text_field(state, LISTEN_FIELD, Field::Listen, "5432", PORT_WIDTH),
    ));
    if tunnel.kind.has_target() {
        let target_hint = if tunnel.kind == Kind::Remote {
            tr("Seen from this computer, e.g. localhost.")
        } else {
            tr("Seen from the SSH host, e.g. db.internal or localhost.")
        };
        rows.push(setting(
            tr("Target host").to_owned(),
            Some(target_hint.to_owned()),
            text_field(state, TARGET_FIELD, Field::Target, "", FIELD_WIDTH),
        ));
        rows.push(setting(
            tr("Target port").to_owned(),
            None,
            text_field(state, TARGET_PORT_FIELD, Field::TargetPort, "", PORT_WIDTH),
        ));
    }
    // The listen address is in the "Advanced" block; what the policy refuses stays in sight.
    if !allowed::bind_allowed(rules, &tunnel.bind) {
        rows.push(error_hint(PolicyRefusal::Bind.message()));
    }
    rows.push(muted(tunnel.summary()));
    if state.running.contains(&tunnel.key()) {
        rows.push(muted(
            tr("Running: changes apply when you start it again.").to_owned(),
        ));
    }
    match &tunnel.problem {
        Some(problem) => rows.push(error_hint(problem.message())),
        None => {
            for warning in tunnels::check(tunnel).unwrap_or_default() {
                rows.push(note_hint(warning.message(tunnel)));
            }
        }
    }
    let title = fill(
        tr("Tunnel “{name}”"),
        &[("name", &crate::palette_entries::plain(&tunnel.name))],
    );
    section(Some(&title), rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::Keymap;
    use crate::settings_ui::{Category, Message as UiMessage, Outcome, State as UiState};
    use crate::tunnels::tests::local;
    use crate::tunnels::Problem;

    fn settings_with(names: &[&str]) -> Settings {
        let mut settings = Settings::default();
        settings.tunnels.list = names.iter().map(|name| local(name)).collect();
        check_set(&mut settings.tunnels);
        settings
    }

    fn names(settings: &Settings) -> Vec<&str> {
        settings
            .tunnels
            .list
            .iter()
            .map(|tunnel| tunnel.name.as_str())
            .collect()
    }

    #[test]
    fn adding_copying_and_deleting() {
        let mut state = State::new();
        let mut settings = settings_with(&["db"]);
        state.open(&settings);
        assert!(state.take_hosts_wanted());
        assert!(!state.take_hosts_wanted(), "asked once");
        assert_eq!(state.form.host, "db-bastion");
        settings = state.update(Msg::Add, &settings).unwrap();
        assert_eq!(names(&settings), ["db", "New tunnel"]);
        assert_eq!(state.selected, Some(1));
        // A new tunnel cannot start before it has a host.
        assert_eq!(
            settings.tunnels.list[1].problem,
            Some(Problem::BadHost(String::new()))
        );
        settings = state.update(Msg::Add, &settings).unwrap();
        assert_eq!(names(&settings), ["db", "New tunnel", "New tunnel 2"]);
        let _ = state.update(Msg::Select(0), &settings);
        settings = state.update(Msg::Duplicate, &settings).unwrap();
        assert_eq!(names(&settings)[3], "db 2");
        assert_eq!(settings.tunnels.list[3].host, "db-bastion");
        assert_eq!(settings.tunnels.list[3].problem, None);
        assert_eq!(
            state.update(Msg::DeleteConfirm, &settings),
            None,
            "asks first"
        );
        let _ = state.update(Msg::Delete, &settings);
        assert!(state.confirm_delete);
        settings = state.update(Msg::DeleteConfirm, &settings).unwrap();
        assert_eq!(names(&settings), ["db", "New tunnel", "New tunnel 2"]);
        assert_eq!(state.selected, Some(2));
    }

    #[test]
    fn the_fields_apply_on_flush() {
        let mut state = State::new();
        let mut settings = settings_with(&["db"]);
        state.open(&settings);
        for (field, text) in [
            (Field::Name, " Prod "),
            (Field::User, "deploy"),
            (Field::SshPort, "2222"),
            (Field::Jump, "j1, admin@j2:22 ,"),
            (Field::Listen, "15432"),
        ] {
            assert_eq!(state.update(Msg::Edit(field, text.into()), &settings), None);
        }
        assert!(state.save.pending());
        settings = state.flush(&settings).unwrap();
        let tunnel = &settings.tunnels.list[0];
        assert_eq!(tunnel.name, "Prod");
        assert_eq!(tunnel.user.as_deref(), Some("deploy"));
        assert_eq!(tunnel.ssh_port, Some(2222));
        assert_eq!(tunnel.jump, ["j1", "admin@j2:22"]);
        assert_eq!(tunnel.listen, 15432);
        assert_eq!(tunnel.problem, None);
        assert_eq!(state.flush(&settings), None, "nothing is pending any more");
        // A port that is no number is a problem the page shows; an empty user is none.
        let _ = state.update(Msg::Edit(Field::TargetPort, "http".into()), &settings);
        let _ = state.update(Msg::Edit(Field::User, " ".into()), &settings);
        settings = state.flush(&settings).unwrap();
        assert_eq!(settings.tunnels.list[0].target_port, Some(0));
        assert_eq!(settings.tunnels.list[0].user, None);
        assert_eq!(settings.tunnels.list[0].problem, Some(Problem::BadPort));
        // An option smuggled into the host is a problem, never a value for ssh.
        let _ = state.update(Msg::Edit(Field::TargetPort, "5432".into()), &settings);
        let _ = state.update(Msg::Edit(Field::Host, "-oProxyCommand=x".into()), &settings);
        settings = state.flush(&settings).unwrap();
        assert!(matches!(
            settings.tunnels.list[0].problem,
            Some(Problem::BadHost(_))
        ));
    }

    #[test]
    fn a_bad_value_of_the_file_goes_once_its_field_is_typed_in() {
        let text = "[[tunnel]]\nname = \"db\"\nkind = \"Local\"\nhost = \"h\"\nlisten = 70000\n\
                    target = \"t\"\ntarget_port = 5432\ncolour = \"red\"\n";
        let mut settings = Settings {
            tunnels: crate::tunnels::file::parse(text).set,
            ..Settings::default()
        };
        assert_eq!(settings.tunnels.list[0].problem, Some(Problem::BadKind));
        let mut state = State::new();
        state.open(&settings);
        // Another field typed: the bad values stay.
        let _ = state.update(Msg::Edit(Field::User, "deploy".into()), &settings);
        settings = state.flush(&settings).unwrap();
        assert_eq!(settings.tunnels.list[0].problem, Some(Problem::BadKind));
        // The kind chosen on the page replaces the bad one.
        settings = state.update(Msg::Kind(Kind::Local), &settings).unwrap();
        assert_eq!(settings.tunnels.list[0].problem, Some(Problem::BadPort));
        // So does the typed port.
        let _ = state.update(Msg::Edit(Field::Listen, "8080".into()), &settings);
        settings = state.flush(&settings).unwrap();
        let tunnel = &settings.tunnels.list[0];
        assert_eq!(tunnel.listen, 8080);
        // A key Patina does not know stays (a later version's), and keeps the tunnel off.
        assert_eq!(tunnel.problem, Some(Problem::UnknownKey("colour".into())));
        assert_eq!(tunnel.extra.len(), 1);
    }

    #[test]
    fn the_kind_applies_at_once_and_socks_has_no_target() {
        let mut state = State::new();
        let mut settings = settings_with(&["db"]);
        state.open(&settings);
        settings = state.update(Msg::Kind(Kind::Socks), &settings).unwrap();
        let tunnel = &settings.tunnels.list[0];
        assert_eq!(tunnel.kind, Kind::Socks);
        assert_eq!((tunnel.target.as_deref(), tunnel.target_port), (None, None));
        assert_eq!(tunnel.problem, None);
        // The typed target comes back with another kind.
        settings = state.update(Msg::Kind(Kind::Remote), &settings).unwrap();
        let tunnel = &settings.tunnels.list[0];
        assert_eq!(tunnel.target.as_deref(), Some("db.internal"));
        assert_eq!(tunnel.kind, Kind::Remote);
    }

    #[test]
    fn a_host_can_be_chosen_from_the_lists() {
        let mut state = State::new();
        let settings = settings_with(&["db"]);
        state.open(&settings);
        let hosts = ssh_hosts(vec![
            crate::hosts::Host {
                name: "web01".into(),
                user: Some("root".into()),
                source: crate::hosts::SourceId::History,
                connect: crate::hosts::Connect::Ssh,
            },
            crate::hosts::Host {
                name: "node".into(),
                user: None,
                source: crate::hosts::SourceId::Teleport,
                connect: crate::hosts::Connect::Tsh,
            },
            crate::hosts::Host {
                name: "web01".into(),
                user: None,
                source: crate::hosts::SourceId::History,
                connect: crate::hosts::Connect::Ssh,
            },
            // A host with a port of its own is a host too.
            crate::hosts::Host {
                name: "nas".into(),
                user: None,
                source: crate::hosts::SourceId::History,
                connect: crate::hosts::Connect::SshPort(2222),
            },
        ]);
        assert_eq!(
            hosts,
            [
                ("web01".to_owned(), Some("root".to_owned())),
                ("nas".to_owned(), None)
            ]
        );
        assert_eq!(state.update(Msg::Hosts(hosts), &settings), None);
        let changed = state.update(Msg::PickHost(0), &settings).unwrap();
        assert_eq!(changed.tunnels.list[0].host, "web01");
        assert_eq!(changed.tunnels.list[0].user.as_deref(), Some("root"));
        assert_eq!(state.update(Msg::PickHost(7), &changed), None);
    }

    #[test]
    fn a_reload_shows_the_file_unless_the_user_types() {
        let mut state = State::new();
        let settings = settings_with(&["db", "web"]);
        state.open(&settings);
        let mut outside = settings.clone();
        outside.tunnels.list[0].host = "other".into();
        state.settings_reloaded(&outside);
        assert_eq!(state.form.host, "other");
        let _ = state.update(Msg::Edit(Field::Host, "typing".into()), &outside);
        state.settings_reloaded(&settings);
        assert_eq!(state.form.host, "typing");
        let mut shorter = settings_with(&["db"]);
        let _ = state.flush(&outside);
        state.selected = Some(1);
        shorter.tunnels.list.truncate(1);
        state.settings_reloaded(&shorter);
        assert_eq!(state.selected, Some(0));
    }

    #[test]
    fn a_waiting_edit_stays_with_its_tunnel_when_the_file_changes() {
        let mut state = State::new();
        let settings = settings_with(&["db", "web"]);
        state.open(&settings);
        let _ = state.update(Msg::Select(1), &settings);
        let _ = state.update(Msg::Edit(Field::Host, "typing".into()), &settings);
        // The file now has the tunnels the other way round: the edit goes to "web".
        let mut swapped = settings.clone();
        swapped.tunnels.list.reverse();
        state.settings_reloaded(&swapped);
        assert_eq!(state.selected, Some(0));
        assert_eq!(state.form.host, "typing");
        let applied = state.flush(&swapped).expect("the edit is applied");
        assert_eq!(applied.tunnels.list[0].name, "web");
        assert_eq!(applied.tunnels.list[0].host, "typing");
        assert_eq!(
            applied.tunnels.list[1], swapped.tunnels.list[1],
            "db untouched"
        );
        // The edited tunnel was deleted outside: the edit goes, the file is shown.
        let _ = state.update(Msg::Edit(Field::Host, "lost".into()), &applied);
        let only_db = settings_with(&["db"]);
        state.settings_reloaded(&only_db);
        assert_eq!(state.selected, Some(0));
        assert_eq!(state.form.name, "db");
        assert_eq!(state.flush(&only_db), None, "nothing waits");
    }

    fn ui() -> UiState {
        UiState::with_hosts(crate::settings_hosts::State::with_paths(None, None))
    }

    #[test]
    fn the_dialog_wires_the_page_in() {
        let mut ui = ui();
        let mut settings = settings_with(&["db"]);
        let _ = ui.update(
            UiMessage::Select(Category::Tunnels),
            &settings,
            &Keymap::default(),
        );
        assert_eq!(ui.tunnels.selected, Some(0));
        assert!(ui.tunnels.take_hosts_wanted());
        let _ = ui.update(
            UiMessage::Tunnels(Msg::Edit(Field::Host, "bastion".into())),
            &settings,
            &Keymap::default(),
        );
        assert_eq!(ui.subscription().units(), 1);
        // Leaving the page applies the pending edit.
        match ui.update(
            UiMessage::Select(Category::General),
            &settings,
            &Keymap::default(),
        ) {
            Outcome::Apply(new) => settings = new,
            other => panic!("expected Apply, got {other:?}"),
        }
        assert_eq!(settings.tunnels.list[0].host, "bastion");
        let _ = ui.update(
            UiMessage::Select(Category::Tunnels),
            &settings,
            &Keymap::default(),
        );
        let _ = ui.update(
            UiMessage::Tunnels(Msg::Edit(Field::Host, "closing".into())),
            &settings,
            &Keymap::default(),
        );
        assert_eq!(
            ui.finish(&settings).map(|s| s.tunnels.list[0].host.clone()),
            Some("closing".to_owned())
        );
        let mut outside = settings.clone();
        outside.tunnels.list[0].name = "From the file".into();
        ui.settings_reloaded(&outside);
        assert_eq!(ui.tunnels.form.name, "From the file");
    }

    #[test]
    fn the_page_builds_in_every_language_and_with_the_policy() {
        let _ = crate::view::measure_cell(14.0);
        let mut settings = settings_with(&["db", "web"]);
        settings.tunnels.list[1].kind = Kind::Remote;
        settings.tunnels.list[1].bind = "0.0.0.0".into();
        settings.tunnels.list.push(Tunnel {
            name: "broken".into(),
            ..Tunnel::default()
        });
        check_set(&mut settings.tunnels);
        for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_language(language);
            for policy in [
                crate::policy::Policy::unrestricted(),
                crate::policy::Policy::strictest(),
                crate::policy::Policy::rules(
                    "only = [\"tunnel.start=local\", \"tunnel.listen=127.0.0.1\", \"tunnel.listen=::1\"]",
                ),
            ] {
                crate::policy::set_policy_for_test(policy);
                let mut state = State::new();
                state.known_hosts = vec![("web01".into(), Some("root".into()))];
                for selected in [None, Some(0), Some(1), Some(2)] {
                    state.open(&settings);
                    state.selected = selected;
                    state.confirm_delete = selected == Some(2);
                    crate::settings_pages::with_all_open(|| drop(view(&state, &settings)));
                }
                crate::settings_pages::with_all_open(|| {
                    drop(view(&State::new(), &Settings::default()))
                });
            }
        }
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
        crate::i18n::set_language(crate::i18n::Lang::En);
    }
}
