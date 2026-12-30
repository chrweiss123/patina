// SPDX-License-Identifier: GPL-3.0-or-later
//! Presentation mode in the app: switching it (the header button, its shortcut, the palette),
//! the button's menu, the masking of what Patina shows and copies, and its settings rows.
//!
//! The masking itself is `present.rs`. Here it gets the names Patina knows: the `user@host`
//! of every pane's prompt, the hosts panes were opened for or run ssh to, the hosts and users
//! of the host lists and of `~/.ssh/config`, the hosts the host picker and the host cockpit
//! loaded (also from Teleport or plugins), the SSH tunnels' hosts and the local user name.
//! They are gathered after every message (a few string compares) and the masking is built
//! again only when they or the settings changed.
//!
//! What is masked while the mode is on:
//! * the text of every terminal pane (also the scrollback when scrolled, and full-screen
//!   programs), in place, see `present.rs`;
//! * every text of Patina's own interface: cards, panels, lists, menus, notices, headers and
//!   bars (see `present_view.rs`), the link and host pills over the terminal, the label of a
//!   dragged pane, the tab titles, the window title and the desktop notifications;
//! * every copy of terminal text: the selection (keyboard, menu, mouse selection, Select
//!   all), a block's command, output, whole block and Markdown, "Copy as Markdown", "Copy
//!   block as evidence", copied host names and the comparison report. A short notice says
//!   that the copy is masked.

use std::cell::Cell;
use std::rc::Rc;

use iced::{Element, Point, Task};

use crate::hosts::lists::{HostList, ListUser};
use crate::i18n::{count_text, tr};
use crate::modules::case::evidence::redact::Category;
use crate::present::Masker;
use crate::present_menu;
use crate::settings_ui::{Change, Message as SettingsMessage};
use crate::{App, Message, Win, WinKey};

/// What the masking was built from: categories, own patterns, hosts, users, and the values
/// of the unlocked vault (their `secrets::mask::generation`).
type Built = (Vec<Category>, Vec<String>, Vec<String>, Vec<String>, u64);

/// Presentation mode while Patina runs (never saved: every start begins with it off).
#[derive(Debug, Default)]
pub(crate) struct State {
    pub(crate) on: bool,
    masker: Option<Rc<Masker>>,
    built: Option<Built>,
    /// The hosts and users of the host lists, read when the mode is switched on.
    listed: (Vec<String>, Vec<String>),
    /// Hosts and users of search results (their logs may stay open in a pane): kept while
    /// Patina runs.
    noted: (Vec<String>, Vec<String>),
    /// Something was copied masked since the last message (the notice follows).
    copied: Cell<bool>,
    /// The open menu: its window and where it stands.
    pub(crate) menu: Option<(WinKey, Point)>,
    /// Tests: what went to the clipboard or the primary selection.
    #[cfg(test)]
    pub(crate) copies: std::cell::RefCell<Vec<String>>,
}

/// Most names [`State::note_names`] keeps, each kind.
const MAX_NOTED: usize = 4096;

impl State {
    /// Keeps `hosts` and `users` of something Patina shows outside the known sources (a search
    /// result), so presentation mode masks them from now on.
    pub(crate) fn note_names(&mut self, hosts: &[String], users: &[String]) {
        for (list, names) in [(&mut self.noted.0, hosts), (&mut self.noted.1, users)] {
            for name in names {
                if list.len() < MAX_NOTED && !name.is_empty() && !list.contains(name) {
                    list.push(name.clone());
                }
            }
        }
    }
}

/// The hosts and users of the host lists.
fn listed_names(lists: &[HostList]) -> (Vec<String>, Vec<String>) {
    let mut hosts = Vec::new();
    let mut users = Vec::new();
    for list in lists {
        if let ListUser::Other(user) = &list.user {
            users.push(user.clone());
        }
        for entry in &list.hosts {
            hosts.push(entry.host.clone());
            users.extend(entry.user.clone());
        }
    }
    (hosts, users)
}

/// Adds an ssh target (`host` or `user@host`) to the names.
fn push_target(target: &str, hosts: &mut Vec<String>, users: &mut Vec<String>) {
    match target.rsplit_once('@') {
        Some((user, host)) => {
            users.push(user.to_owned());
            hosts.push(host.to_owned());
        }
        None => hosts.push(target.to_owned()),
    }
}

impl App {
    /// The masking while presentation mode is on.
    pub(crate) fn present_masker(&self) -> Option<&Masker> {
        self.present.masker.as_deref().filter(|_| self.present.on)
    }

    /// [`App::present_masker`] as a shared handle, to keep while the window state is borrowed.
    pub(crate) fn present_masker_shared(&self) -> Option<Rc<Masker>> {
        self.present.masker.clone().filter(|_| self.present.on)
    }

    /// Before a window's view is built: its widgets mask while the mode is on (see
    /// `present_view.rs`).
    pub(crate) fn present_view_begin(&self) {
        crate::present_view::set(self.present.masker.clone().filter(|_| self.present.on));
    }

    /// `text` as Patina's own interface shows it (tab and window titles, the pane header).
    pub(crate) fn present_text(&self, text: String) -> String {
        match self.present_masker() {
            Some(masker) => masker.text(&text),
            None => text,
        }
    }

    /// `text` as a copy holds it: masked while the mode is on (a notice says so after the
    /// message).
    pub(crate) fn present_copy(&self, text: String) -> String {
        match self.present_masker() {
            Some(masker) => {
                self.present.copied.set(true);
                masker.text(&text)
            }
            None => text,
        }
    }

    /// Puts terminal text into the clipboard (every copy of terminal text goes this way):
    /// masked while the mode is on. The clipboard history keeps it (see `modules/clipboard/app.rs`).
    pub(crate) fn copy_to_clipboard(&self, text: String) -> Task<Message> {
        self.write_clipboard(text, true)
    }

    /// [`App::copy_to_clipboard`] for a one-time code: never kept in the clipboard history.
    pub(crate) fn copy_code_to_clipboard(&self, text: String) -> Task<Message> {
        self.write_clipboard(text, false)
    }

    fn write_clipboard(&self, text: String, keep: bool) -> Task<Message> {
        let text = self.present_copy(text);
        if keep {
            self.clip_keep(&text);
        }
        #[cfg(test)]
        self.present.copies.borrow_mut().push(text.clone());
        iced::clipboard::write(text)
    }

    /// Puts a selection into the primary selection (and the clipboard with copy-on-select,
    /// see `terminal_settings::publish_selection`): masked while the mode is on. A copy to the
    /// clipboard goes into the clipboard history too.
    pub(crate) fn copy_to_selection(&self, text: String, copy_on_select: bool) -> Task<Message> {
        let text = self.present_copy(text);
        if copy_on_select {
            self.clip_keep(&text);
        }
        #[cfg(test)]
        self.present.copies.borrow_mut().push(text.clone());
        crate::terminal_settings::publish_selection(text, copy_on_select)
    }

    /// Switches presentation mode on or off.
    pub(crate) fn present_toggle(&mut self) -> Task<Message> {
        self.present.on = !self.present.on;
        if self.present.on {
            // An open palette's titles were cut unmasked, and a cut name or address is no
            // longer recognised by the view's masking.
            self.w.palette = None;
            self.present.listed = listed_names(&crate::inventory_lists::saved());
            // The aliases and users of `~/.ssh/config` (read here, never with `ssh -G`).
            let (hosts, users) = &mut self.present.listed;
            let config =
                crate::hosts::HostSource::load(&crate::hosts::ssh_config::SshConfigSource::new());
            for host in config.unwrap_or_default() {
                hosts.push(host.name);
                users.extend(host.user);
            }
            self.present_sync();
            let mut notice =
                tr("Presentation mode is on: the screen and copies are masked.").to_owned();
            let skipped = self.present.masker.as_deref().map_or(0, Masker::skipped);
            if skipped > 0 {
                notice.push(' ');
                notice.push_str(&skipped_text(skipped));
            }
            self.show_toast(notice);
        } else {
            self.present.masker = None;
            self.present.built = None;
            self.present.listed = Default::default();
            self.present_redraw();
            self.show_toast(tr("Presentation mode is off.").to_owned());
        }
        Task::none()
    }

    /// After every message: the notice of a masked copy, and the masking built again when
    /// the settings or the names Patina knows changed.
    pub(crate) fn present_sync(&mut self) {
        if !self.present.on {
            return;
        }
        if self.present.copied.take() {
            self.show_toast(tr("Copied masked: presentation mode is on.").to_owned());
        }
        let (hosts, users) = self.present_names();
        let built = (
            self.settings.presentation.mask.clone(),
            self.settings.recording.redact_patterns.clone(),
            hosts,
            users,
            crate::modules::secrets::vault::mask::generation(),
        );
        if self.present.built.as_ref() == Some(&built) {
            return;
        }
        let masker = Masker::new(&built.0, &built.1, built.2.clone(), built.3.clone());
        // Settings changed while the mode is on: unusable own patterns are said again.
        let rules_changed = self
            .present
            .built
            .as_ref()
            .is_some_and(|old| old.0 != built.0 || old.1 != built.1);
        if rules_changed && masker.skipped() > 0 {
            self.show_toast(skipped_text(masker.skipped()));
        }
        self.present.masker = Some(Rc::new(masker));
        self.present.built = Some(built);
        self.present_redraw();
    }

    /// Every pane is drawn again (masked or not).
    fn present_redraw(&self) {
        for win in self.windows() {
            for tab in &win.tabs {
                for (_, pane) in tab.panes.iter() {
                    pane.cache.clear();
                }
            }
        }
    }

    /// The host and user names Patina knows (sorted, no repeats).
    pub(crate) fn present_names(&self) -> (Vec<String>, Vec<String>) {
        let (mut hosts, mut users) = self.present.listed.clone();
        hosts.extend(self.present.noted.0.iter().cloned());
        users.extend(self.present.noted.1.iter().cloned());
        for tunnel in &self.settings.tunnels.list {
            hosts.push(tunnel.host.clone());
            hosts.extend(tunnel.target.clone());
            users.extend(tunnel.user.clone());
            // Jump hosts are `[user@]host[:port]`.
            for jump in &tunnel.jump {
                let target = jump
                    .rsplit_once(':')
                    .filter(|(_, port)| port.bytes().all(|byte| byte.is_ascii_digit()))
                    .map_or(jump.as_str(), |(target, _)| target);
                push_target(target, &mut hosts, &mut users);
            }
        }
        // Names only the open case or a workspace may hold (a pane closed since, a typed host).
        // Each pair once: this runs after every message, a case has up to 10,000 entries.
        let mut seen = std::collections::HashSet::new();
        for entry in self.case.iter().flat_map(|open| &open.case.entries) {
            if seen.insert((&entry.host, &entry.user)) {
                hosts.push(entry.host.clone());
                users.push(entry.user.clone());
            }
        }
        for entry in self.settings.workspaces.list.iter().flat_map(|w| &w.hosts) {
            push_target(entry, &mut hosts, &mut users);
        }
        for win in self.windows() {
            // The hosts the picker and the cockpit loaded (any source).
            let picked = win.picker.as_ref().map(|picker| picker.all_hosts());
            let rows = win.cockpit.rows.iter().map(|row| &row.host);
            for host in picked.into_iter().flatten().chain(rows) {
                hosts.push(host.name.clone());
                users.extend(host.user.clone());
            }
            for tab in &win.tabs {
                for (_, pane) in tab.panes.iter() {
                    if let Some(identity) = pane.prompt.current() {
                        users.push(identity.user.clone());
                        hosts.push(identity.host.clone());
                    }
                    for target in [pane.connected_host(), pane.host.as_deref()]
                        .into_iter()
                        .flatten()
                    {
                        push_target(target, &mut hosts, &mut users);
                    }
                }
            }
        }
        // Paired devices and the hosts of their kept shells (lists, tab titles).
        hosts.extend(self.remote_shells_known().iter().cloned());
        // The hosts and users of the evidence logs listed.
        for win in self.windows() {
            let card = win.evidence_logs.as_ref().map(|card| &card.listing);
            if let Some(crate::modules::case::evidence_list::Listing::Ready(logs)) = card {
                for header in logs.iter().map(|log| &log.header) {
                    hosts.extend(header.host.clone());
                    users.extend(header.user.clone());
                }
            }
        }
        // Every paired device, also one whose shells were never listed.
        let devices = self.remote_devices.registry().list().into_iter();
        hosts.extend(devices.map(|device| device.name));
        users.extend(std::env::var("USER").ok());
        // The users and hosts of the unlocked vault's entries.
        let (vault_hosts, vault_users) = self.secrets_names();
        hosts.extend(vault_hosts);
        users.extend(vault_users);
        for names in [&mut hosts, &mut users] {
            names.retain(|name| !name.trim().is_empty());
            names.sort();
            names.dedup();
        }
        (hosts, users)
    }

    /// Tests: `hosts` and `users` are known as if the host lists named them.
    #[cfg(test)]
    pub(crate) fn present_know(&mut self, hosts: &[&str], users: &[&str]) {
        let (known_hosts, known_users) = &mut self.present.listed;
        known_hosts.extend(hosts.iter().map(|host| (*host).to_owned()));
        known_users.extend(users.iter().map(|user| (*user).to_owned()));
        self.present_sync();
    }

    /// Right click on the button: opens its menu (or closes it).
    pub(crate) fn present_open_menu(&mut self) -> Task<Message> {
        if self.present.menu.take().is_some() {
            return Task::none();
        }
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.broadcast_menu = None;
        self.w.tab_menu = None;
        let wide = self.tab().ring().is_some();
        let anchor = crate::titlebar::presentation_anchor(self.w.window_width, wide);
        self.present.menu = Some((self.w.key, anchor));
        crate::focus::release_text()
    }

    /// The menu as a layer over the window `win`, while it is open there.
    pub(crate) fn present_menu<'a>(&self, win: &Win, anim: f32) -> Option<Element<'a, Message>> {
        let (key, position) = self.present.menu?;
        (key == win.key).then(|| {
            present_menu::overlay(
                position,
                self.present.on,
                &self.settings.presentation.mask,
                anim,
            )
            .map(Message::PresentMenu)
        })
    }

    /// A choice in the menu: a tick changes the setting and keeps the menu open.
    pub(crate) fn present_menu_message(&mut self, message: present_menu::Message) -> Task<Message> {
        match message {
            present_menu::Message::Close => {
                self.present.menu = None;
                Task::none()
            }
            present_menu::Message::Choose(present_menu::Choice::Toggle) => self.present_toggle(),
            present_menu::Message::Choose(present_menu::Choice::Mask(category)) => {
                let on = !self.settings.presentation.mask.contains(&category);
                let settings = Change::PresentationMask(category, on).applied_to(&self.settings);
                Task::done(Message::SettingsChanged(Box::new(settings)))
            }
            present_menu::Message::Choose(present_menu::Choice::Settings) => {
                self.present.menu = None;
                self.open_settings();
                self.settings_message(SettingsMessage::Select(
                    crate::settings_ui::Category::Privacy,
                ))
            }
        }
    }
}

/// The notice that own patterns cannot be used.
fn skipped_text(count: usize) -> String {
    count_text(
        count,
        "1 own pattern cannot be used and is skipped.",
        "{count} own patterns cannot be used and are skipped.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::lists::ListHost;
    use crate::i18n::tr;

    #[test]
    fn the_menu_opens_the_settings_page_of_the_presentation_mode() {
        let mut app = crate::test_env::app();
        let _ = app.present_menu_message(present_menu::Message::Choose(
            present_menu::Choice::Settings,
        ));
        assert_eq!(
            app.settings_dialog.as_ref().map(|dialog| dialog.category),
            Some(crate::settings_ui::Category::Privacy)
        );
    }

    #[test]
    fn ticking_keeps_the_order_of_the_categories() {
        let mask = crate::present_settings::ticked(vec![Category::Email], Category::Ip, true);
        assert_eq!(mask, vec![Category::Ip, Category::Email]);
        assert_eq!(
            crate::present_settings::ticked(mask, Category::Email, false),
            vec![Category::Ip]
        );
    }

    #[test]
    fn hosts_of_evidence_logs_and_case_entries_are_known() {
        use crate::modules::case::file::{store, Draft, Kind};
        let mut app = crate::test_env::app();
        let _ = app.open_evidence_logs();
        let card = app.w.evidence_logs.as_mut().expect("open");
        card.listing =
            crate::modules::case::evidence_list::Listing::Ready(std::sync::Arc::new(vec![
                crate::modules::case::evidence::store::Summary {
                    path: "/logs/jumpbox-20261223.log".into(),
                    kind: crate::modules::case::evidence::format::LogKind::Evidence,
                    header: crate::modules::case::evidence::format::Header {
                        host: Some("jumpbox".into()),
                        user: Some("carol".into()),
                        ..Default::default()
                    },
                    ended: None,
                    size: 1,
                    modified: 0,
                    running: false,
                },
            ]));
        let dir = crate::test_dir::TempDir::new();
        let folder = store::folder(dir.path());
        let (path, _) = store::create(&folder, "INC-1", "t", 1).expect("created");
        let draft = Draft {
            kind: Some(Kind::Note),
            host: "gateway3".into(),
            user: "dave".into(),
            text: "x".into(),
            ..Draft::default()
        };
        let case = store::append(&path, &draft, 2).expect("added");
        app.case = Some(crate::modules::case::card::Open {
            path,
            case: std::sync::Arc::new(case),
        });
        let (hosts, users) = app.present_names();
        for host in ["jumpbox", "gateway3"] {
            assert!(hosts.contains(&host.to_owned()), "{hosts:?}");
        }
        for user in ["carol", "dave"] {
            assert!(users.contains(&user.to_owned()), "{users:?}");
        }
    }

    #[test]
    fn host_lists_give_hosts_and_users() {
        let lists = [HostList {
            name: "web".to_owned(),
            user: ListUser::Other("deploy".to_owned()),
            hosts: vec![
                ListHost::from_entry("web-1.example.com"),
                ListHost::from_entry("ops@web-2"),
            ],
            device_only: false,
        }];
        let (hosts, users) = listed_names(&lists);
        assert_eq!(hosts, vec!["web-1.example.com", "web-2"]);
        assert_eq!(users, vec!["deploy", "ops"]);
    }

    use crate::blocks;
    use crate::menu::{BlockOp, BlockRef};
    use crate::present::MASK;

    const SECRET_LINE: &str = "ping 10.20.30.40 token=hunter2 bob@example.org";

    /// An app with one pane that ran `echo` printing [`SECRET_LINE`] in a command block,
    /// and the block's reference.
    fn app_with_output() -> (App, BlockRef) {
        let shell = crate::Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
        let mut app = App::with_shell(Some(shell)).0;
        let text =
            blocks::tests::command_output("echo 10.20.30.40", &format!("{SECRET_LINE}\r\n"), 0);
        blocks::tests::feed_session(&app.focused().session, &text);
        blocks::tests::feed_session(&app.focused().session, "\x1b]133;A\x07$ \x1b]133;B\x07");
        let pane = app.focused().id;
        let block = blocks::lock(app.focused().session.blocks())
            .iter()
            .next()
            .expect("a block")
            .id;
        app.settings.presentation.mask = Category::ALL.to_vec();
        let _ = app.present_toggle();
        (app, BlockRef { pane, block })
    }

    /// Asserts that a copy was made and none of the copies holds a secret of [`SECRET_LINE`].
    fn assert_masked(app: &App, what: &str) {
        let copies = app.present.copies.borrow();
        assert!(!copies.is_empty(), "{what}: nothing copied");
        for copy in copies.iter() {
            for secret in ["10.20.30.40", "hunter2", "bob@example.org"] {
                assert!(!copy.contains(secret), "{what}: {copy:?}");
            }
        }
        assert!(copies.iter().any(|copy| copy.contains(MASK)), "{what}");
    }

    #[test]
    fn presentation_mode_masks_the_display_and_every_copy() {
        let (mut app, target) = app_with_output();
        assert!(app.present.on);
        // The display: the address in the grid is masked in place, the rest is not.
        let masker = app.present_masker().expect("masking while on");
        let row = output_line(&app) as usize;
        let rows = masker.rows(&app.focused().session.term.lock());
        assert_eq!(rows[row].first(), Some(&(5..16)));
        // Patina's own interface: tab titles (and the window title through the same text).
        app.w.tabs[0].name = Some("db 10.1.2.3".to_owned());
        let labels = app.tab_labels(&app.w, std::time::Instant::now());
        assert_eq!(
            labels[0].title,
            format!("db {}", MASK.to_string().repeat(8))
        );
        // Every copy path.
        type Copy = fn(&mut App, BlockRef);
        let copies: [(&str, Copy); 8] = [
            ("copy of a block's output", |app, target| {
                let _ = app.block_action(BlockOp::CopyOutput, target);
            }),
            ("copy of a block's command", |app, target| {
                let _ = app.block_action(BlockOp::CopyCommand, target);
            }),
            ("copy of the whole block", |app, target| {
                let _ = app.block_action(BlockOp::CopyBlock, target);
            }),
            ("copy of the block as Markdown", |app, target| {
                let _ = app.block_action(BlockOp::CopyMarkdown, target);
            }),
            ("selection of a block's output", |app, target| {
                let _ = app.block_action(BlockOp::SelectOutput, target);
            }),
            ("Select all (the whole output)", |app, _| {
                let _ = app.select_all();
            }),
            ("Copy of the selection", |app, _| {
                app.focused().session.select_all();
                let _ = app.copy_selection();
            }),
            ("Copy as Markdown", |app, target| {
                app.focused().session.select_all();
                let _ = app.copy_markdown(target.pane);
            }),
        ];
        for (what, copy) in copies {
            app.present.copies.borrow_mut().clear();
            copy(&mut app, target);
            assert_masked(&app, what);
        }
        // A mouse selection (primary selection, with copy-on-select also the clipboard).
        app.present.copies.borrow_mut().clear();
        app.settings.terminal.copy_on_select = true;
        select_with_the_mouse(&mut app, target.pane);
        assert_masked(&app, "mouse selection");
        // Copied host names.
        app.present.copies.borrow_mut().clear();
        let _ = app.copy_host_names(vec!["10.20.30.40".to_owned()]);
        assert_masked(&app, "host names");
        // The notice says the copy is masked.
        app.present_sync();
        let toast = app.w.toast.as_ref().map(|toast| toast.text.clone());
        assert_eq!(
            toast.as_deref(),
            Some(tr("Copied masked: presentation mode is on."))
        );
        // Off: copies are as they were.
        let _ = app.present_toggle();
        app.present.copies.borrow_mut().clear();
        let _ = app.block_action(BlockOp::CopyOutput, target);
        assert!(app.present.copies.borrow()[0].contains("10.20.30.40"));
        assert!(app.present_masker().is_none());
    }

    /// The screen line showing [`SECRET_LINE`].
    fn output_line(app: &App) -> i32 {
        use alacritty_terminal::grid::Dimensions;
        let term = app.focused().session.term.lock();
        (0..term.screen_lines() as i32)
            .find(|&line| {
                let row = &term.grid()[alacritty_terminal::index::Line(line)];
                crate::session::row_text(row, term.columns(), false).starts_with("ping ")
            })
            .expect("the output row")
    }

    /// Drags a selection over the first row of the output with the mouse.
    fn select_with_the_mouse(app: &mut App, pane: crate::session::PaneId) {
        use crate::view::{Selecting, ViewEvent};
        use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
        use alacritty_terminal::selection::SelectionType;
        let line = output_line(app);
        let point = |column| GridPoint::new(Line(line), Column(column));
        let steps = [
            Selecting::Start {
                kind: SelectionType::Simple,
                point: point(0),
                side: Side::Left,
            },
            Selecting::Update {
                point: point(40),
                side: Side::Right,
            },
            Selecting::End,
        ];
        for step in steps {
            let _ = app.update(Message::View(pane, ViewEvent::Select(step)));
        }
    }

    #[test]
    fn every_copy_of_terminal_text_goes_through_the_masking() {
        // A new copy path must use `copy_to_clipboard` / `copy_to_selection`. The exceptions:
        // the input editor's own field (what the user types), the crash report's path, and
        // the helpers themselves.
        let allowed = [
            ("present_app.rs", 1),
            ("terminal_settings.rs", 1),
            ("editor_app.rs", 1),
            ("main.rs", 1),
        ];
        let sources = [
            ("main.rs", include_str!("main.rs")),
            ("extras_app.rs", include_str!("extras_app.rs")),
            ("hostcopy_app.rs", include_str!("hostcopy_app.rs")),
            (
                "evidence_app.rs",
                include_str!("modules/case/evidence_app.rs"),
            ),
            ("compare_app.rs", include_str!("compare_app.rs")),
            ("blocks_app.rs", include_str!("blocks_app.rs")),
            ("comfort_app.rs", include_str!("comfort_app.rs")),
            ("editor_app.rs", include_str!("editor_app.rs")),
            ("terminal_settings.rs", include_str!("terminal_settings.rs")),
            ("present_app.rs", include_str!("present_app.rs")),
            ("loghl_app.rs", include_str!("loghl_app.rs")),
            ("table_app.rs", include_str!("table_app.rs")),
            ("case_app.rs", include_str!("modules/case/app.rs")),
            ("watch_app.rs", include_str!("watch_app.rs")),
            ("runbooks_app.rs", include_str!("runbooks_app.rs")),
            ("ai/chat_app.rs", include_str!("ai/chat_app.rs")),
            ("ai/docs_app.rs", include_str!("ai/docs_app.rs")),
            (
                "ai/docs_confluence.rs",
                include_str!("ai/docs_confluence.rs"),
            ),
            ("ai/agent/app.rs", include_str!("ai/agent/app.rs")),
            ("settings_ai.rs", include_str!("settings_ai.rs")),
            ("semsearch_app.rs", include_str!("semsearch_app.rs")),
            ("dnd_app.rs", include_str!("dnd_app.rs")),
            ("plugin_app/file.rs", include_str!("plugin_app/file.rs")),
            ("password_app.rs", include_str!("modules/filler/app.rs")),
            ("serial_app.rs", include_str!("serial_app.rs")),
            (
                "modules/tunnels/vpn_app.rs",
                include_str!("modules/tunnels/vpn_app.rs"),
            ),
            (
                "modules/relay/share/app.rs",
                include_str!("modules/relay/share/app.rs"),
            ),
            (
                "modules/tunnels/vpn_page.rs",
                include_str!("modules/tunnels/vpn_page.rs"),
            ),
            ("library_app.rs", include_str!("library_app.rs")),
            ("settings_library.rs", include_str!("settings_library.rs")),
            (
                "modules/relay/devices/app.rs",
                include_str!("modules/relay/devices/app.rs"),
            ),
            (
                "modules/relay/devices/page.rs",
                include_str!("modules/relay/devices/page.rs"),
            ),
            (
                "plugin_display_app.rs",
                include_str!("plugin_display_app.rs"),
            ),
            ("plugin_panel_app.rs", include_str!("plugin_panel_app.rs")),
        ];
        for (name, source) in sources {
            // Only the code, not the tests at the end of the file.
            let code = source
                .split("#[cfg(test)]\nmod tests")
                .next()
                .unwrap_or(source);
            let writes = code.matches("iced::clipboard::write(").count();
            let limit = allowed
                .iter()
                .find(|(file, _)| *file == name)
                .map_or(0, |(_, count)| *count);
            assert!(writes <= limit, "{name}: {writes} direct clipboard writes");
        }
    }

    #[test]
    fn targets_split_at_the_last_at() {
        let (mut hosts, mut users) = (Vec::new(), Vec::new());
        push_target("me@box", &mut hosts, &mut users);
        push_target("box2", &mut hosts, &mut users);
        assert_eq!(hosts, vec!["box", "box2"]);
        assert_eq!(users, vec!["me"]);
    }
}
