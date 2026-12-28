// SPDX-License-Identifier: GPL-3.0-or-later
//! The host cockpit: a panel of the sidebar (see `sidebar.rs`) with every host of the enabled
//! sources (the host lists, `~/.ssh/config`, the history, Teleport and the hosts of plugins,
//! loaded as for the host picker), their tags, a search over both, a reachability check and
//! Connect.
//!
//! Connect takes the path of the host picker (`App::open_hosts`): the host is validated again
//! and ssh or tsh starts with an argument vector, never through a shell. The tags are Patina's
//! own file (`cockpit.rs`); `~/.ssh/config` is only read. The check runs only when the user asks
//! for it (the button, F3), or for the first hosts shown when the setting `hosts.auto_check`
//! is on (off by default): opening the panel or reading the hosts again checks nothing. The
//! check never runs `ssh -G` by itself (it evaluates `Match exec`): a host whose configuration
//! Patina cannot read for sure shows "needs ssh -G", and only a click on "Resolve with ssh -G"
//! for that host runs it.

use crate::present_view::{text, text_input};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, column, container, row, scrollable};
use iced::{Element, Length, Task};

use crate::cockpit::{self, Check, Tags};
use crate::hosts::{self, Host};
use crate::i18n::{count_text, fill, tr};
use crate::icons::Glyph;
use crate::overlay;
use crate::sidebar::{self, Content};
use crate::theme::{self, dim, ButtonKind};
use crate::{fonts, updater, App, Message, Win};

/// Id of the scrollable of the panel.
const SCROLL: &str = "cockpit-scroll";
/// Id of the search field.
const SEARCH: &str = "cockpit-search";
/// Id of the tags field.
const TAGS: &str = "cockpit-tags";
/// Most rows shown (the search narrows the rest down).
pub const MAX_SHOWN: usize = 300;
/// Most hosts the automatic check takes (the first ones shown).
pub const AUTO_CHECKS: usize = 20;

/// Ids of the loads; older results are ignored.
static NEXT_LOAD: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Read the hosts and the tags again.
    Reload,
    /// The hosts of a load (its id), with one line per source that failed.
    Loaded(u64, Result<crate::picker::Found, String>),
    /// The search field changed.
    Query(String),
    /// Enter in the search field: connect to the highlighted host.
    Submit,
    /// A click on a row (its index among the shown rows).
    Select(usize),
    /// Connect to the shown row.
    Connect(usize),
    /// Check whether the shown row is reachable.
    Check(usize),
    /// Check the shown row with the address `ssh -G` prints (an explicit click only).
    CheckWithSshG(usize),
    /// The answer of a check, by host key.
    Checked(String, Check),
    /// Edit the tags of the highlighted host.
    EditTags,
    /// The tags field changed.
    TagsInput(String),
    /// Save the tags typed for the highlighted host.
    SaveTags,
}

/// One host as the panel lists it: hosts named alike by several sources are one row.
#[derive(Clone, Debug)]
pub struct Row {
    pub host: Host,
    /// The labels of its sources, in load order.
    pub sources: String,
    /// Its subtitle and badge (from the first of its sources that gave some; plugin API 3).
    pub extra: Option<hosts::extra::Extra>,
    /// The host info that fits it (see `host_info_app.rs`).
    pub info: Vec<crate::host_info::Entry>,
}

/// The panel's state in one window.
#[derive(Default)]
pub struct State {
    /// The load waited for (`None`: none runs).
    pub loading: Option<u64>,
    pub rows: Vec<Row>,
    /// One line per source (or tags file) that could not be read.
    pub errors: Vec<String>,
    pub query: String,
    /// Indexes into `rows` of the rows the search shows.
    pub shown: Vec<usize>,
    /// The highlighted row, an index into `shown`.
    pub selected: usize,
    pub tags: Tags,
    /// The tags typed for the highlighted host, while they are edited.
    pub draft: Option<String>,
    /// The results of the checks by host key (only of hosts the user checked).
    pub checks: HashMap<String, Check>,
    /// Checks started (for the tests: none without a click while `auto_check` is off).
    pub started: usize,
    /// Checks started with `ssh -G` (for the tests: only on the explicit click).
    pub ssh_g_started: usize,
}

impl State {
    /// The highlighted host.
    fn current(&self) -> Option<&Row> {
        self.row(self.selected)
    }

    /// The shown row `index`.
    fn row(&self, index: usize) -> Option<&Row> {
        self.rows.get(*self.shown.get(index)?)
    }

    fn refilter(&mut self) {
        let tags = &self.tags;
        let query = &self.query;
        self.shown = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                // The subtitle and badge are searched like the sources.
                let sources = match &row.extra {
                    Some(extra) => Cow::Owned(format!("{} {}", row.sources, extra.search_text())),
                    None => Cow::Borrowed(row.sources.as_str()),
                };
                cockpit::matches(
                    &row.host,
                    &sources,
                    cockpit::tags_of(tags, &row.host.name),
                    query,
                )
            })
            .map(|(index, _)| index)
            .collect();
        self.selected = self.selected.min(self.shown.len().saturating_sub(1));
    }
}

/// The hosts as rows: one per host name, user and way to connect, the first source first.
fn rows_of(hosts: Vec<Host>, extras: &hosts::extra::Extras) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let mut index: HashMap<(String, Option<String>, hosts::Connect), usize> = HashMap::new();
    for host in hosts {
        let key = (hosts::host_key(&host.name), host.user.clone(), host.connect);
        let label = host.source.label();
        let extra = extras.get(&host);
        match index.get(&key) {
            Some(&at) => {
                let row = &mut rows[at];
                if row.extra.is_none() {
                    row.extra = extra.cloned();
                }
                if !row.sources.split(" · ").any(|known| known == label) {
                    row.sources = format!("{} · {label}", row.sources);
                }
            }
            None => {
                index.insert(key, rows.len());
                rows.push(Row {
                    sources: label,
                    extra: extra.cloned(),
                    host,
                    info: Vec::new(),
                });
            }
        }
    }
    rows
}

impl App {
    /// The tags file (none without a config file: tests).
    fn cockpit_tags_path(&self) -> Option<PathBuf> {
        self.config_file
            .path
            .as_deref()
            .map(cockpit::tags_path_beside)
    }

    /// The panel was opened: the hosts and tags are read again. Checks nothing (unless
    /// `hosts.auto_check` is on, once the hosts are there).
    pub(crate) fn cockpit_opened(&mut self) -> Task<Message> {
        let load = self.cockpit_reload();
        Task::batch([load, crate::focus::release_text()])
    }

    /// Reads the tags and starts loading the hosts on a background thread.
    fn cockpit_reload(&mut self) -> Task<Message> {
        self.cockpit_read_tags();
        let id = NEXT_LOAD.fetch_add(1, Ordering::Relaxed);
        self.w.cockpit.loading = Some(id);
        let crate::config::Hosts {
            ssh_config,
            lists,
            history,
            teleport,
            ..
        } = self.settings.hosts;
        let extra = self.plugin_host_sources();
        Task::perform(
            updater::blocking(move || {
                crate::picker::load(ssh_config, lists, history, teleport, extra)
            }),
            move |result| panel_message(Msg::Loaded(id, result)),
        )
    }

    fn cockpit_read_tags(&mut self) {
        let path = self.cockpit_tags_path();
        let state = &mut self.w.cockpit;
        state.errors.clear();
        let Some(path) = path else {
            return;
        };
        match cockpit::load(&path) {
            Ok((tags, bad)) => {
                state.tags = tags;
                if bad > 0 {
                    state.errors.push(fill(
                        count_text(
                            bad,
                            "{file}: 1 line could not be read.",
                            "{file}: {count} lines could not be read.",
                        )
                        .as_str(),
                        &[("file", &hosts::printable(&path.display().to_string()))],
                    ));
                }
            }
            Err(error) => state.errors.push(error),
        }
    }

    fn cockpit_loaded(
        &mut self,
        id: u64,
        result: Result<crate::picker::Found, String>,
    ) -> Task<Message> {
        self.plugin_host_outcomes();
        let state = &mut self.w.cockpit;
        if state.loading != Some(id) {
            return Task::none();
        }
        state.loading = None;
        let highlighted = state.current().map(|row| row.host.clone());
        match result {
            Ok((hosts, errors, extras)) => {
                state.rows = rows_of(hosts, &extras);
                state.errors.extend(errors);
            }
            Err(error) => {
                state.rows.clear();
                state.errors.push(error);
            }
        }
        self.cockpit_info_refresh();
        let state = &mut self.w.cockpit;
        state.refilter();
        state.selected = highlighted
            .and_then(|host| {
                state
                    .shown
                    .iter()
                    .position(|&index| state.rows[index].host == host)
            })
            .unwrap_or(0);
        if !self.settings.hosts.auto_check {
            return Task::none();
        }
        let first = self.w.cockpit.shown.len().min(AUTO_CHECKS);
        Task::batch((0..first).map(|index| self.cockpit_check(index, false)))
    }

    /// The host info of every row of the panel in every window, after the hosts or the host
    /// info changed.
    pub(crate) fn cockpit_info_refresh(&mut self) {
        use crate::host_info;
        let lists = if host_info::needs_lists(&self.host_info) {
            hosts::lists::saved()
        } else {
            Vec::new()
        };
        let entries = std::sync::Arc::clone(&self.host_info);
        for win in self.windows_mut() {
            for row in &mut win.cockpit.rows {
                let target = crate::host_info_app::host_target(&row.host.name);
                row.info = host_info::matching(&entries, &target, &lists)
                    .into_iter()
                    .cloned()
                    .collect();
            }
        }
    }

    /// Starts the check of the shown row `index` on a background thread; with `ssh_g` the
    /// address comes from `ssh -G` (only ever on the user's click for this host).
    fn cockpit_check(&mut self, index: usize, ssh_g: bool) -> Task<Message> {
        let state = &mut self.w.cockpit;
        let Some(host) = state.row(index).map(|row| row.host.clone()) else {
            return Task::none();
        };
        let key = hosts::host_key(&host.name);
        // One check per host at a time.
        if state.checks.get(&key) == Some(&Check::Running) {
            return Task::none();
        }
        state.checks.insert(key.clone(), Check::Running);
        state.started += 1;
        state.ssh_g_started += usize::from(ssh_g);
        Task::perform(
            updater::blocking(move || {
                if ssh_g {
                    cockpit::check_with_ssh_g(&host)
                } else {
                    cockpit::check(&host)
                }
            }),
            move |result| {
                let check = result.unwrap_or_else(Check::NotPossible);
                panel_message(Msg::Checked(key.clone(), check))
            },
        )
    }

    fn cockpit_connect(&mut self, index: usize) -> Task<Message> {
        let Some(host) = self.w.cockpit.row(index).map(|row| row.host.clone()) else {
            return Task::none();
        };
        self.w.cockpit.selected = index;
        let before = self.focused().id;
        let task = self.open_hosts(String::new(), vec![host], None);
        // A new pane opened: the keyboard goes to it.
        if self.focused().id == before {
            return task;
        }
        self.w.sidebar.focused = false;
        Task::batch([crate::focus::release_text(), task])
    }

    fn cockpit_save_tags(&mut self) {
        let path = self.cockpit_tags_path();
        let state = &mut self.w.cockpit;
        let (Some(draft), Some(name)) = (
            state.draft.clone(),
            state.current().map(|row| row.host.name.clone()),
        ) else {
            return;
        };
        let Some(path) = path else {
            return;
        };
        let (list, _) = cockpit::parse_typed(&draft);
        match cockpit::set(&path, &name, list) {
            Ok(tags) => {
                state.tags = tags;
                state.draft = None;
                state.refilter();
            }
            Err(error) => self.show_toast(error),
        }
    }

    pub(crate) fn cockpit_message(&mut self, message: Msg) -> Task<Message> {
        let state = &mut self.w.cockpit;
        match message {
            Msg::Reload => return self.cockpit_reload(),
            Msg::Loaded(id, result) => return self.cockpit_loaded(id, result),
            Msg::Query(query) => {
                state.query = query;
                state.selected = 0;
                state.draft = None;
                state.refilter();
            }
            Msg::Submit => {
                let selected = state.selected;
                return self.cockpit_connect(selected);
            }
            Msg::Select(index) => {
                if state.selected != index {
                    state.draft = None;
                }
                state.selected = index.min(state.shown.len().saturating_sub(1));
            }
            Msg::Connect(index) => return self.cockpit_connect(index),
            Msg::Check(index) => return self.cockpit_check(index, false),
            Msg::CheckWithSshG(index) => return self.cockpit_check(index, true),
            Msg::Checked(key, check) => {
                state.checks.insert(key, check);
                return Task::none();
            }
            Msg::EditTags => {
                let Some(row) = state.current() else {
                    return Task::none();
                };
                let typed = cockpit::tags_of(&state.tags, &row.host.name).join(" ");
                state.draft = Some(typed);
                return Task::batch([
                    self.cockpit_scroll(),
                    iced::widget::operation::focus(iced::widget::Id::from(TAGS)),
                ]);
            }
            Msg::TagsInput(value) => {
                state.draft = Some(value);
                return Task::none();
            }
            Msg::SaveTags => self.cockpit_save_tags(),
        }
        self.cockpit_scroll()
    }

    /// Keeps the highlighted row in view.
    fn cockpit_scroll(&self) -> Task<Message> {
        crate::focus::scroll_into_view(SCROLL.into(), row_id(self.w.cockpit.selected))
    }

    /// The panel's keys while the sidebar has the keyboard (and no text field took them): Up,
    /// Down, Home, End, Page Up and Page Down move the highlight, Enter connects, F2 edits the
    /// tags, F3 checks, F5 reads again; typed text goes into the search field. `None`: not one
    /// of them.
    pub(crate) fn cockpit_key(&mut self, key: &Key, modifiers: Modifiers) -> Option<Task<Message>> {
        if modifiers.control() || modifiers.alt() || modifiers.logo() {
            return None;
        }
        let state = &mut self.w.cockpit;
        let last = state.shown.len().saturating_sub(1);
        let before = state.selected;
        match key {
            Key::Named(Named::ArrowUp) => state.selected = state.selected.saturating_sub(1),
            Key::Named(Named::ArrowDown) => state.selected = (state.selected + 1).min(last),
            Key::Named(Named::PageUp) => state.selected = state.selected.saturating_sub(10),
            Key::Named(Named::PageDown) => state.selected = (state.selected + 10).min(last),
            Key::Named(Named::Home) => state.selected = 0,
            Key::Named(Named::End) => state.selected = last,
            Key::Named(Named::Enter) => return Some(self.cockpit_message(Msg::Submit)),
            Key::Named(Named::F2) => return Some(self.cockpit_message(Msg::EditTags)),
            Key::Named(Named::F3) => return Some(self.cockpit_message(Msg::Check(before))),
            Key::Named(Named::F5) => return Some(self.cockpit_message(Msg::Reload)),
            Key::Named(Named::Backspace) => {
                let mut query = state.query.clone();
                query.pop();
                return Some(self.cockpit_message(Msg::Query(query)));
            }
            Key::Character(typed) => {
                let query = format!("{}{typed}", state.query);
                return Some(Task::batch([
                    self.cockpit_message(Msg::Query(query)),
                    iced::widget::operation::focus(iced::widget::Id::from(SEARCH)),
                ]));
            }
            _ => return None,
        }
        if state.selected != before {
            state.draft = None;
        }
        Some(self.cockpit_scroll())
    }

    /// What the sidebar shows for the host cockpit.
    pub(crate) fn cockpit_panel<'a>(&'a self, win: &'a Win) -> Content<'a> {
        let state = &win.cockpit;
        let t = theme::tokens();
        let buttons = vec![sidebar::header_button(
            Glyph::Clock,
            tr("Read again"),
            panel_message(Msg::Reload),
        )];
        let search = text_input(tr("Search hosts and #tags"), &state.query)
            .id(SEARCH)
            .on_input(|query| panel_message(Msg::Query(query)))
            .on_submit(panel_message(Msg::Submit))
            .size(dim::font_ui())
            .padding([dim::space_s(), dim::space_m()])
            .width(Length::Fill)
            .style(overlay::input_style(dim::radius_button()));
        let mut rows: Vec<Element<'_, Message>> = Vec::new();
        for error in &state.errors {
            rows.push(overlay::hint_colored(error.clone(), t.copper_text));
        }
        if state.loading.is_some() && state.rows.is_empty() {
            rows.push(overlay::hint(tr("Loading hosts…")));
        } else if state.rows.is_empty() {
            rows.push(overlay::hint(tr(
                "No hosts. Add host lists in Settings → Hosts & Broadcast, or hosts to ~/.ssh/config.",
            )));
        } else if state.shown.is_empty() {
            rows.push(overlay::hint(tr("No host matches the search.")));
        }
        for (index, &at) in state.shown.iter().enumerate().take(MAX_SHOWN) {
            rows.push(host_row(state, index, &state.rows[at]));
        }
        if state.shown.len() > MAX_SHOWN {
            rows.push(overlay::hint(fill(
                tr("Only the first {count} hosts are shown; search to find the others."),
                &[("count", &MAX_SHOWN.to_string())],
            )));
        }
        let list = scrollable(column(rows).spacing(dim::space_xs()))
            .id(SCROLL)
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style)
            .height(Length::Fill);
        let title = if state.rows.is_empty() {
            tr("Hosts").to_owned()
        } else {
            format!(
                "{} · {}",
                tr("Hosts"),
                count_text(state.rows.len(), "1 host", "{count} hosts")
            )
        };
        Content {
            title,
            buttons,
            body: column![search, list].spacing(dim::space_s()).into(),
            hint: tr("↑↓ choose · Enter connect · F2 tags · F3 check · Esc terminal").to_owned(),
        }
    }
}

/// One host: its name, sources, tags and the result of its check; the highlighted one with
/// Connect, Check and Tags (and the tags field while they are edited).
fn host_row<'a>(state: &'a State, index: usize, item: &'a Row) -> Element<'a, Message> {
    let t = theme::tokens();
    let host = &item.host;
    let tags = cockpit::tags_of(&state.tags, &host.name);
    let check = state.checks.get(&hosts::host_key(&host.name));
    let (status, color) = match check {
        None => (String::new(), t.text_tertiary),
        Some(Check::Running) => (tr("checking…").to_owned(), t.text_tertiary),
        Some(Check::Reachable { millis, .. }) => (
            fill(tr("reachable · {ms} ms"), &[("ms", &millis.to_string())]),
            t.verdigris,
        ),
        Some(Check::Unreachable { .. }) => (tr("unreachable").to_owned(), t.copper_text),
        Some(Check::NotPossible(_)) => (tr("not checked").to_owned(), t.text_tertiary),
        Some(Check::NeedsSshG(_)) => (tr("not checked · needs ssh -G").to_owned(), t.text_tertiary),
    };
    let mut detail = item.sources.clone();
    // How the host is reached, when it is not ssh.
    match host.connect {
        hosts::Connect::Ssh => {}
        hosts::Connect::Telnet(_) => detail = format!("{detail} · {}", tr("telnet, unencrypted")),
        other => detail = format!("{detail} · {}", other.kind()),
    }
    if !tags.is_empty() {
        let marked: Vec<String> = tags.iter().map(|tag| format!("#{tag}")).collect();
        detail = format!("{detail} · {}", marked.join(" "));
    }
    let mut top = row![text(host.target())
        .size(dim::font_ui())
        .font(fonts::UI_MEDIUM)
        .wrapping(text::Wrapping::None)
        .width(Length::Fill)]
    .spacing(dim::space_xs())
    .align_y(iced::Alignment::Center);
    let extra = item.extra.as_ref();
    if let Some((badge, severity)) = extra.and_then(|extra| Some((extra.badge()?, extra.severity)))
    {
        top = top.push(overlay::tag(badge, crate::picker::severity_kind(severity)));
    }
    if let Some(first) = item.info.first() {
        top = top.push(match first.level {
            crate::host_info::Level::Info => overlay::tag(tr("Info"), theme::PillKind::Info),
            crate::host_info::Level::Warning => {
                overlay::tag(tr("Warning"), theme::PillKind::Copper)
            }
        });
    }
    let mut label = column![
        top.push(text(status).size(dim::font_small()).color(color)),
        text(detail)
            .size(dim::font_small())
            .color(t.text_tertiary)
            .wrapping(text::Wrapping::None),
    ];
    if let Some(subtitle) = extra.and_then(hosts::extra::Extra::subtitle_shown) {
        label = label.push(
            text(subtitle)
                .size(dim::font_small())
                .color(t.text_weak)
                .wrapping(text::Wrapping::None),
        );
    }
    let selected = index == state.selected;
    let head = button(label)
        .on_press(panel_message(Msg::Select(index)))
        .width(Length::Fill)
        .padding([dim::space_s(), dim::space_m()])
        .style(overlay::row_style(selected, dim::radius_button()));
    if !selected {
        return container(head).id(row_id(index)).into();
    }
    let mut parts: Vec<Element<'a, Message>> = vec![head.into()];
    match check {
        Some(Check::Reachable { target, .. }) => parts.push(overlay::hint(target.clone())),
        Some(Check::Unreachable { target, reason }) => parts.push(overlay::hint_colored(
            format!("{target}: {reason}"),
            t.copper_text,
        )),
        Some(Check::NotPossible(reason)) => parts.push(overlay::hint(reason.clone())),
        Some(Check::NeedsSshG(reason)) => {
            parts.push(overlay::hint(fill(
                tr("{reason} ssh -G would run commands of Match exec lines."),
                &[("reason", reason)],
            )));
            parts.push(overlay::compact_action(
                tr("Resolve with ssh -G"),
                ButtonKind::Secondary,
                Some(panel_message(Msg::CheckWithSshG(index))),
            ));
        }
        _ => {}
    }
    // The host card: its notes and documentation links.
    if !item.info.is_empty() {
        parts.push(crate::host_info_app::entries_view(&item.info));
    }
    parts.push(
        row![
            overlay::compact_action(
                tr("Connect"),
                ButtonKind::Primary,
                Some(panel_message(Msg::Connect(index)))
            ),
            overlay::compact_action(
                tr("Check"),
                ButtonKind::Secondary,
                (check != Some(&Check::Running)).then(|| panel_message(Msg::Check(index)))
            ),
            overlay::compact_action(
                tr("Tags…"),
                ButtonKind::Ghost,
                Some(panel_message(Msg::EditTags))
            ),
        ]
        .spacing(dim::space_xs())
        .into(),
    );
    if let Some(draft) = &state.draft {
        let field = text_input(tr("Tags, separated by spaces"), draft)
            .id(TAGS)
            .on_input(|value| panel_message(Msg::TagsInput(value)))
            .on_submit(panel_message(Msg::SaveTags))
            .size(dim::font_small())
            .padding([dim::space_xs(), dim::space_s()])
            .width(Length::Fill)
            .style(overlay::input_style(dim::radius_button()));
        parts.push(
            row![
                field,
                overlay::compact_action(
                    tr("Save"),
                    ButtonKind::Secondary,
                    Some(panel_message(Msg::SaveTags))
                ),
            ]
            .spacing(dim::space_xs())
            .align_y(iced::Alignment::Center)
            .into(),
        );
    }
    container(column(parts).spacing(dim::space_xs()))
        .id(row_id(index))
        .padding([0.0, 0.0])
        .into()
}

fn row_id(index: usize) -> iced::widget::Id {
    iced::widget::Id::from(format!("cockpit-row-{index}"))
}

fn panel_message(message: Msg) -> Message {
    Message::Sidebar(sidebar::Msg::Hosts(message))
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use iced::keyboard::key::Named;
    use iced::keyboard::{Key, Modifiers};

    use super::*;
    use crate::hosts::ssh_config::SshConfigSource;
    use crate::hosts::{Connect, HostSource, SourceId};
    use crate::test_dir::TempDir;
    use crate::test_env::key_press as press;
    use std::collections::HashSet;

    /// Ctrl+Shift+Alt+H.
    fn shortcut(app: &mut App) {
        let _ = app.update(press(
            Key::Character("H".into()),
            Modifiers::CTRL | Modifiers::SHIFT | Modifiers::ALT,
            None,
        ));
    }

    fn key(app: &mut App, key: Key, text: Option<&str>) {
        let _ = app.update(press(key, Modifiers::empty(), text));
    }

    fn host(name: &str, source: SourceId) -> Host {
        Host {
            name: name.to_owned(),
            user: None,
            source,
            connect: Connect::Ssh,
        }
    }

    /// The load the panel waits for answers with `hosts`.
    fn deliver(app: &mut App, hosts: Vec<Host>) {
        deliver_with(app, hosts, hosts::extra::Extras::new());
    }

    /// [`deliver`] with the subtitles and badges of some hosts.
    fn deliver_with(app: &mut App, hosts: Vec<Host>, extras: hosts::extra::Extras) {
        let id = app.w.cockpit.loading.expect("a load runs");
        let result = Ok((hosts, Vec::new(), std::sync::Arc::new(extras)));
        let _ = app.update(panel_message(Msg::Loaded(id, result)));
    }

    fn shown_names(app: &App) -> Vec<String> {
        let state = &app.w.cockpit;
        state
            .shown
            .iter()
            .map(|&index| state.rows[index].host.name.clone())
            .collect()
    }

    /// The host keys of `rows`.
    fn keys(rows: &[Row]) -> HashSet<String> {
        rows.iter()
            .map(|row| hosts::host_key(&row.host.name))
            .collect()
    }

    /// A file's bytes and time of change.
    fn stamp(path: &std::path::Path) -> (Vec<u8>, SystemTime) {
        (
            std::fs::read(path).unwrap(),
            std::fs::metadata(path).unwrap().modified().unwrap(),
        )
    }

    #[test]
    fn hosts_from_all_sources_are_searched_by_name_and_tag() {
        let dir = TempDir::sub("cockpit-search");
        let mut app = crate::test_env::app_with_config(&dir);
        shortcut(&mut app);
        assert!(app.w.sidebar.shows(sidebar::Panel::Hosts) && app.w.sidebar.focused);
        let plugin = SourceId::Other {
            id: "cmdb".into(),
            label: "CMDB".into(),
        };
        deliver(
            &mut app,
            vec![
                host("web01", SourceId::History),
                host("WEB01", SourceId::SshConfig),
                host("db01", SourceId::List("Data".into())),
                host("cam01", plugin),
            ],
        );
        // One row per host; its sources together.
        assert_eq!(shown_names(&app), ["web01", "db01", "cam01"]);
        assert_eq!(app.w.cockpit.rows[0].sources, "History · SSH config");
        let _ = app.view();
        // Tags: F2 on the highlighted host, typed, saved with Enter in the field.
        key(&mut app, Key::Named(Named::ArrowDown), None);
        key(&mut app, Key::Named(Named::F2), None);
        assert_eq!(app.w.cockpit.draft.as_deref(), Some(""));
        let _ = app.update(panel_message(Msg::TagsInput("prod, #Database".into())));
        let _ = app.update(panel_message(Msg::SaveTags));
        assert_eq!(app.w.cockpit.draft, None);
        let path = app.cockpit_tags_path().unwrap();
        assert_eq!(
            cockpit::load(&path).unwrap().0["db01"],
            ["prod", "database"]
        );
        // Typing in the sidebar searches; `#` only the tags.
        key(&mut app, Key::Character("d".into()), Some("d"));
        key(&mut app, Key::Character("b".into()), Some("b"));
        key(&mut app, Key::Character("0".into()), Some("0"));
        assert_eq!(app.w.cockpit.query, "db0");
        assert_eq!(shown_names(&app), ["db01"]);
        assert_eq!(app.focused().line.line(), "", "nothing reached the shell");
        let _ = app.update(panel_message(Msg::Query("#prod".into())));
        assert_eq!(shown_names(&app), ["db01"]);
        let _ = app.update(panel_message(Msg::Query("cmdb".into())));
        assert_eq!(shown_names(&app), ["cam01"]);
        let _ = app.update(panel_message(Msg::Query("#web".into())));
        assert!(shown_names(&app).is_empty());
        let _ = app.view();
        // The tags are there again after reading.
        let _ = app.update(panel_message(Msg::Reload));
        assert_eq!(app.w.cockpit.tags["db01"], ["prod", "database"]);
    }

    #[test]
    fn plugin_hosts_show_and_are_searched_by_subtitle_and_badge() {
        use crate::hosts::extra::{Extra, Severity};
        let dir = TempDir::sub("cockpit-extras");
        let mut app = crate::test_env::app_with_config(&dir);
        shortcut(&mut app);
        let plugin = SourceId::Other {
            id: "plugin:alarms".into(),
            label: "Alarms".into(),
        };
        let alarm = host("alarm1", plugin.clone());
        let quiet = host("alarm2", plugin);
        let mut extras = hosts::extra::Extras::new();
        extras.insert(
            alarm.clone(),
            Extra::new(Some("3 open alarms"), Severity::Critical, Some("2 crit")).unwrap(),
        );
        extras.insert(
            quiet.clone(),
            Extra::new(Some("all quiet"), Severity::None, None).unwrap(),
        );
        // The same host from the history first: the row takes the plugin's extras.
        deliver_with(
            &mut app,
            vec![
                host("alarm1", SourceId::History),
                alarm,
                quiet,
                host("web01", SourceId::History),
            ],
            extras,
        );
        assert_eq!(shown_names(&app), ["alarm1", "alarm2", "web01"]);
        let row = &app.w.cockpit.rows[0];
        assert_eq!(row.sources, "History · Alarms");
        assert_eq!(
            row.extra.as_ref().and_then(|e| e.badge()).as_deref(),
            Some("2 crit")
        );
        crate::present_view::start_recording();
        let _ = app.view();
        let shown = crate::present_view::take_shown();
        for expected in ["3 open alarms", "2 crit", "all quiet"] {
            assert!(
                shown.iter().any(|text| text == expected),
                "{expected}: {shown:?}"
            );
        }
        // Searched by subtitle, label and severity word.
        for (query, names) in [
            ("open alarms", vec!["alarm1"]),
            ("crit", vec!["alarm1"]),
            ("critical", vec!["alarm1"]),
            ("quiet", vec!["alarm2"]),
            ("alarm", vec!["alarm1", "alarm2"]),
        ] {
            let _ = app.update(panel_message(Msg::Query(query.into())));
            assert_eq!(shown_names(&app), names, "{query}");
        }
    }

    #[test]
    fn connecting_uses_the_argument_vector_of_the_picker() {
        let dir = TempDir::sub("cockpit-connect");
        let mut app = crate::test_env::app_with_config(&dir);
        app.launch_program = Some(crate::Shell::new(
            "sh".to_owned(),
            vec!["-c".into(), "sleep 60".into()],
        ));
        let _ = app.run_action(crate::keymap::Action::ToggleHostCockpit);
        deliver(
            &mut app,
            vec![
                host("web01; rm -rf ~", SourceId::History),
                host("web02", SourceId::History),
            ],
        );
        let panes = app.tab().panes.len();
        // An invalid name is not started at all.
        let _ = app.update(panel_message(Msg::Connect(0)));
        assert_eq!(app.tab().panes.len(), panes);
        assert!(app.w.sidebar.focused, "the keyboard stays in the sidebar");
        key(&mut app, Key::Named(Named::ArrowDown), None);
        key(&mut app, Key::Named(Named::Enter), None);
        assert_eq!(app.tab().panes.len(), panes + 1);
        assert_eq!(
            app.mux.started.borrow().last().cloned().unwrap_or_default(),
            ["--", "web02"]
        );
        assert_eq!(app.focused().host.as_deref(), Some("web02"));
        assert!(!app.w.sidebar.focused, "the keyboard went to the new pane");
    }

    #[test]
    fn checks_run_only_on_click_while_auto_check_is_off() {
        assert!(!crate::config::Settings::default().hosts.auto_check);
        let dir = TempDir::sub("cockpit-check");
        let mut app = crate::test_env::app_with_config(&dir);
        assert!(!app.settings.hosts.auto_check, "off by default");
        shortcut(&mut app);
        let many: Vec<Host> = (0..5)
            .map(|i| host(&format!("h{i}"), SourceId::History))
            .collect();
        deliver(&mut app, many.clone());
        let _ = app.update(panel_message(Msg::Reload));
        deliver(&mut app, many.clone());
        let _ = app.update(panel_message(Msg::Query("h".into())));
        shortcut(&mut app);
        shortcut(&mut app);
        deliver(&mut app, many.clone());
        assert_eq!(app.w.cockpit.started, 0, "no check without a click");
        assert!(app.w.cockpit.checks.is_empty());
        // A click (or F3) checks the one host.
        let _ = app.update(panel_message(Msg::Check(1)));
        assert_eq!(app.w.cockpit.started, 1);
        assert_eq!(app.w.cockpit.checks.get("h1"), Some(&Check::Running));
        key(&mut app, Key::Named(Named::F3), None);
        assert_eq!(app.w.cockpit.started, 2);
        // Asked again while it runs: still one check.
        let _ = app.update(panel_message(Msg::Check(1)));
        assert_eq!(app.w.cockpit.started, 2);
        let answer = Check::Reachable {
            target: "h1:22".into(),
            millis: 3,
        };
        let _ = app.update(panel_message(Msg::Checked("h1".into(), answer.clone())));
        assert_eq!(app.w.cockpit.checks.get("h1"), Some(&answer));
        let _ = app.view();
        // With the setting on, the first hosts are checked when they arrive.
        app.settings.hosts.auto_check = true;
        app.w.cockpit.checks.clear();
        let _ = app.update(panel_message(Msg::Reload));
        deliver(&mut app, many);
        assert_eq!(app.w.cockpit.started, 2 + 5);
        assert_eq!(app.w.cockpit.ssh_g_started, 0, "never ssh -G by itself");
        // Unsure hosts offer ssh -G; only the explicit click runs it, for that host.
        let unsure = Check::NeedsSshG("A Match block may set where ssh connects.".into());
        let _ = app.update(panel_message(Msg::Checked("h0".into(), unsure)));
        let _ = app.view();
        let _ = app.update(panel_message(Msg::CheckWithSshG(0)));
        assert_eq!(app.w.cockpit.ssh_g_started, 1);
        assert_eq!(app.w.cockpit.checks.get("h0"), Some(&Check::Running));
    }

    #[test]
    fn the_ssh_config_is_never_written() {
        let dir = TempDir::sub("cockpit-ssh-config");
        let ssh = dir.join("home").join(".ssh");
        std::fs::create_dir_all(&ssh).unwrap();
        let config = ssh.join("config");
        std::fs::write(&config, "Host web01 db01\n    User ann\n").unwrap();
        let before = stamp(&config);
        let source = SshConfigSource::with_paths(config.clone(), ssh.clone(), None);
        let loaded = source.load().unwrap();
        let mut app = crate::test_env::app_with_config(&dir);
        shortcut(&mut app);
        deliver(&mut app, loaded);
        assert_eq!(keys(&app.w.cockpit.rows).len(), 2);
        // Tags, a check and reading again touch only Patina's own file.
        let _ = app.update(panel_message(Msg::EditTags));
        let _ = app.update(panel_message(Msg::TagsInput("prod".into())));
        let _ = app.update(panel_message(Msg::SaveTags));
        let _ = app.update(panel_message(Msg::Check(0)));
        let _ = app.update(panel_message(Msg::Reload));
        deliver(&mut app, source.load().unwrap());
        assert_eq!(app.w.cockpit.tags["web01"], ["prod"]);
        assert_eq!(stamp(&config), before);
        let names: Vec<_> = std::fs::read_dir(&ssh)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["config"]);
        assert!(app
            .cockpit_tags_path()
            .unwrap()
            .starts_with(dir.join("patina")));
    }
}
