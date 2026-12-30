// SPDX-License-Identifier: GPL-3.0-or-later
//! Host info in the application (the file and its rules are `host_info.rs`): the card a host
//! pane shows when it opens, "Open documentation" (context menu and palette), and the host
//! card of the cockpit (`cockpit_app.rs` draws it with [`entries_view`]).
//!
//! The file is read at the start, whenever it changes on disk (the config poll) and after a
//! team library changed it. A link opens only on a click (a link of the text, a link button,
//! the menu entry or the palette entry), always through `links::validate_link` and
//! `App::open_link`, never through a shell. While presentation mode is on, the texts and
//! links of every entry are hidden: a note may hold anything.

use std::sync::Arc;

use iced::widget::{button, column, container, rich_text, row};
use iced::{Element, Length, Task};

use crate::host_info::{self, Block, Entry, Level, Link, Style};
use crate::hosts::lists::HostList;
use crate::i18n::{count_text, tr};
use crate::icons::{self, Glyph};
use crate::overlay::{self, CardKind};
use crate::present_view::{span, text};
use crate::session::PaneId;
use crate::snippet_scope::Target;
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::{fonts, App, Message};

/// Widest card in a pane.
const CARD_WIDTH: f32 = 440.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Close the card of the pane.
    Close(PaneId),
    /// Open a link of an entry (a click on it): what it shows and its address.
    Open(String, String),
}

/// The notice when `dropped` entries or lines of the file were left out (none for none).
pub fn dropped_notice(dropped: usize) -> Option<String> {
    (dropped > 0).then(|| {
        count_text(
            dropped,
            "inventory.json: 1 host info entry could not be used and was left out.",
            "inventory.json: {count} host info entries could not be used and were left out.",
        )
    })
}

/// A target of the host `host` alone (a pane that is just opening, a row of the cockpit).
pub fn host_target(host: &str) -> Target {
    let mut target = Target::default();
    target.add_host(host);
    target
}

/// The host lists (groups) when an entry of `entries` names one (else none).
pub fn lists_for(entries: &[Entry], lists: &[HostList]) -> Vec<HostList> {
    if host_info::needs_lists(entries) {
        lists.to_vec()
    } else {
        Vec::new()
    }
}

/// The entries of `entries` that fit `target` (`lists`: see [`lists_for`]).
pub fn matching(entries: &[Entry], target: &Target, lists: &[HostList]) -> Vec<Entry> {
    host_info::matching(entries, target, lists)
        .into_iter()
        .cloned()
        .collect()
}

/// The tag of an entry's level.
pub fn level_tag<'a>(level: Level) -> Element<'a, Message> {
    match level {
        Level::Info => overlay::tag(tr("Info"), PillKind::Info),
        Level::Warning => overlay::tag(tr("Warning"), PillKind::Copper),
    }
}

impl App {
    /// The entries that fit `target`.
    pub(crate) fn host_info_for(&self, target: &Target) -> Vec<Entry> {
        matching(
            &self.host_info,
            target,
            &lists_for(&self.host_info, &self.inventory.host_lists()),
        )
    }

    /// The entries of a pane: its host, the ssh/tsh in it, the host its prompt shows, its
    /// tab's group (as for snippet scopes).
    fn pane_host_info(&self, pane: PaneId) -> Vec<Entry> {
        let Some((tab, pane)) = self.tab_and_pane(pane) else {
            return Vec::new();
        };
        let target = self.scope_target(tab, pane);
        if target.hosts.is_empty() && target.group.is_none() {
            return Vec::new();
        }
        self.host_info_for(&target)
    }

    /// The card for a host pane that opens now (empty: none).
    pub(crate) fn host_info_card(&self, host: Option<&str>) -> Vec<Entry> {
        match host {
            Some(host) if !self.host_info.is_empty() => self.host_info_for(&host_target(host)),
            _ => Vec::new(),
        }
    }

    /// Shows the host info the inventory holds now (after a change of the file on disk, a team
    /// library or the settings).
    pub(crate) fn host_info_reload(&mut self) {
        let _ = self.inventory.refresh();
        let (entries, dropped) = self.inventory.info();
        if let Some(notice) = dropped_notice(dropped) {
            self.add_notice(notice);
        }
        // An open card keeps only what the file still holds: a removed link is not offered.
        for win in self.windows_mut() {
            for tab in &mut win.tabs {
                for (_, pane) in tab.panes.iter_mut() {
                    pane.info.retain(|entry| entries.contains(entry));
                }
            }
        }
        self.host_info = Arc::new(entries);
        self.cockpit_info_refresh();
    }

    /// The config poll and the focus: reads again what changed on disk (the inventory file, the
    /// ssh configuration and its includes).
    pub(crate) fn reload_inventory(&mut self) {
        if self.inventory.refresh() {
            for notice in self.inventory.take_notices() {
                self.add_notice(notice);
            }
            self.host_info_reload();
            // A host may have got or lost the tag `live`.
            self.reevaluate_live();
        }
    }

    /// The settings page changed the inventory (`rescan`: or asked to read the ssh configuration
    /// again): read it now, as the poll would.
    pub(crate) fn inventory_changed(&mut self, rescan: bool) {
        if rescan {
            self.inventory.rescan_ssh();
        } else if !self.inventory.refresh() {
            return;
        }
        for notice in self.inventory.take_notices() {
            self.add_notice(notice);
        }
        self.host_info_reload();
        self.reevaluate_live();
    }

    /// The pane `pane` for the context menu's "Open documentation", when its entries have a
    /// link.
    pub(crate) fn docs_menu_entry(&self, pane: PaneId) -> Option<PaneId> {
        if self.host_info.is_empty() {
            return None;
        }
        self.pane_host_info(pane)
            .iter()
            .any(|entry| !entry.links.is_empty())
            .then_some(pane)
    }

    /// "Open documentation" for `pane`: its one link opens; with several, the card shows them
    /// all to pick one.
    pub(crate) fn host_docs(&mut self, pane: PaneId) -> Task<Message> {
        let entries = self.pane_host_info(pane);
        let links: Vec<&Link> = entries.iter().flat_map(|entry| &entry.links).collect();
        match links.as_slice() {
            [] => {}
            [link] => {
                let open = Msg::Open(link.shown().to_owned(), link.url.clone());
                return self.host_info_message(open);
            }
            _ => {
                if let Some(pane) = self.any_pane_mut(pane) {
                    pane.info = entries;
                }
            }
        }
        Task::none()
    }

    pub(crate) fn host_info_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Close(id) => {
                if let Some(pane) = self.any_pane_mut(id) {
                    pane.info.clear();
                }
            }
            // As a link in the terminal: checked again (it came through the view), and a text
            // that claims another host, a look-alike host or user information asks first.
            Msg::Open(text, url) => self.open_hyperlink(&text, &text, &url, false, false),
        }
        Task::none()
    }
}

/// The card over the top of a pane: its entries, and a button that closes it.
pub fn card(id: PaneId, entries: &[Entry]) -> Element<'_, Message> {
    let t = theme::tokens();
    let close = button(icons::icon(Glyph::Close, t.text_icon, dim::scaled(14.0)))
        .padding(dim::space_xs())
        .on_press(Message::HostInfo(Msg::Close(id)))
        .style(theme::button_style(ButtonKind::Ghost));
    let head = row![
        container(overlay::section_label(tr("Host info"))).width(Length::Fill),
        close
    ]
    .align_y(iced::Alignment::Center);
    let body = column![head, entries_view(entries)].spacing(dim::space_s());
    container(
        overlay::card(body, CardKind::Floating, 1.0)
            .padding(dim::space_m())
            .max_width(dim::scaled(CARD_WIDTH)),
    )
    .width(Length::Fill)
    .align_x(iced::alignment::Horizontal::Right)
    .padding(dim::space_s())
    .into()
}

/// The entries one below the other: level and name, the text, the links.
pub fn entries_view(entries: &[Entry]) -> Element<'_, Message> {
    column(entries.iter().map(entry_view))
        .spacing(dim::space_m())
        .into()
}

fn entry_view(entry: &Entry) -> Element<'_, Message> {
    let head = row![
        level_tag(entry.level),
        text(entry.name.as_str())
            .size(dim::font_ui())
            .font(fonts::UI_SEMIBOLD)
    ]
    .spacing(dim::space_s())
    .align_y(iced::Alignment::Center);
    let mut parts: Vec<Element<'_, Message>> = vec![head.into()];
    if crate::present_view::active() {
        parts.push(overlay::hint(tr("Hidden in presentation mode.")));
        return column(parts).spacing(dim::space_xs()).into();
    }
    parts.extend(markdown(&entry.text, true, dim::font_ui()));
    for link in &entry.links {
        parts.push(overlay::compact_action(
            link.shown().to_owned(),
            ButtonKind::Secondary,
            Some(Message::HostInfo(Msg::Open(
                link.shown().to_owned(),
                link.url.clone(),
            ))),
        ));
    }
    column(parts).spacing(dim::space_xs()).into()
}

/// The Markdown subset of `text` (see `host_info::blocks`) at `size`. With `links` a link
/// opens on a click; without, it shows as "label (address)" and cannot be clicked (text a
/// model wrote must not open a browser).
pub(crate) fn markdown<'a>(text: &str, links: bool, size: f32) -> Vec<Element<'a, Message>> {
    host_info::blocks(text)
        .into_iter()
        .map(|block| block_view(block, links, size))
        .collect()
}

fn block_view<'a>(block: Block, links: bool, size: f32) -> Element<'a, Message> {
    let t = theme::tokens();
    match block {
        Block::Heading(spans) => rich(spans, fonts::UI_SEMIBOLD, links, size),
        Block::Paragraph(spans) => rich(spans, fonts::UI_FONT, links, size),
        Block::Item(marker, spans) => row![
            text(marker).size(size).color(t.text_tertiary),
            rich(spans, fonts::UI_FONT, links, size)
        ]
        .spacing(dim::space_xs())
        .into(),
        Block::Code(code) => container(
            text(code)
                .size(dim::font_small())
                .font(fonts::TERMINAL_FONT),
        )
        .padding(dim::space_xs())
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(iced::Background::Color(t.fill_faint)),
            border: iced::Border {
                radius: dim::radius_button().into(),
                ..iced::Border::default()
            },
            ..container::Style::default()
        })
        .into(),
    }
}

/// A paragraph of styled pieces; with `links` a link opens on a click.
fn rich<'a>(
    spans: Vec<host_info::Span>,
    font: iced::Font,
    links: bool,
    size: f32,
) -> Element<'a, Message> {
    let t = theme::tokens();
    let pieces: Vec<iced::widget::text::Span<'a, (String, String)>> = spans
        .into_iter()
        .map(|mut piece| {
            if !links {
                if let Some(url) = piece.link.take() {
                    piece.text = format!("{} ({url})", piece.text);
                }
            }
            let label = piece.link.is_some().then(|| piece.text.clone());
            let shown = span(piece.text);
            let shown = match piece.style {
                Style::Plain => shown,
                Style::Bold => shown.font(fonts::UI_SEMIBOLD),
                Style::Italic => shown.font(iced::Font {
                    style: iced::font::Style::Italic,
                    ..fonts::UI_FONT
                }),
                Style::Code => shown.font(fonts::TERMINAL_FONT),
            };
            match (label, piece.link) {
                (Some(label), Some(url)) => shown
                    .link((label, url))
                    .underline(true)
                    .color(t.verdigris_text),
                _ => shown,
            }
        })
        .collect();
    let shown = rich_text::<(String, String), Message, iced::Theme, iced::Renderer>(pieces)
        .size(size)
        .font(font)
        .color(t.text);
    if links {
        shown
            .on_link_click(|(text, url)| Message::HostInfo(Msg::Open(text, url)))
            .into()
    } else {
        shown.into()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use iced::Point;

    use super::*;
    use crate::session::GridSize;
    use crate::test_env::app;
    use crate::view::ViewEvent;
    use crate::{cockpit_app, connection, hosts, menu, sidebar};

    const FILE_TEXT: &str =
        "version = 1\n\n[[info]]\nname = \"Web servers\"\nhosts = [\"web-*\"]\n\
        level = \"warning\"\ntext = '''\nMaintenance on **Tuesdays**.\n'''\n\
        links = [\"Wiki https://wiki.example.org/web\", \"https://docs.example.org/web\"]\n\n\
        [[info]]\nname = \"Database\"\nhosts = [\"db1\"]\ntext = \"Backups at 3:00\"\n\
        links = [\"Runbook https://wiki.example.org/db\"]\n";

    thread_local! {
        /// The addresses the fake opener was asked to open (the real one starts a browser).
        static OPENED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    fn fake_opener(url: &str) -> Result<(), String> {
        OPENED.with(|opened| opened.borrow_mut().push(url.to_owned()));
        Ok(())
    }

    fn opened() -> Vec<String> {
        OPENED.with(|opened| opened.borrow_mut().drain(..).collect())
    }

    /// An app with the entries of [`FILE_TEXT`] and a fake browser.
    fn app_with_info() -> App {
        let mut app = app();
        app.host_info = Arc::new(host_info::parse(FILE_TEXT).entries);
        app.link_opener = fake_opener;
        let _ = opened();
        app
    }

    fn names(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.name.as_str()).collect()
    }

    /// Makes the focused pane a pane of `host`.
    fn host_pane(app: &mut App, host: &str) -> PaneId {
        let id = app.focused().id;
        app.pane_mut(id).unwrap().host = Some(host.to_owned());
        id
    }

    #[test]
    fn a_host_pane_opens_with_its_card_until_it_is_closed() {
        let mut app = app_with_info();
        let size = GridSize {
            columns: 40,
            lines: 10,
        };
        let launch = |host: &str| connection::Launch {
            host: host.to_owned(),
            user: None,
            connect: hosts::Connect::Ssh,
        };
        let pane = app
            .spawn_disconnected(size, launch("WEB-01"), None)
            .unwrap();
        assert_eq!(names(&pane.info), ["Web servers"]);
        let pane = app.spawn_disconnected(size, launch("mail1"), None).unwrap();
        assert!(pane.info.is_empty(), "no card without host info");

        // The card in the view: the text with its styles, the links as buttons.
        let id = host_pane(&mut app, "web-01");
        app.pane_mut(id).unwrap().info = app.host_info_card(Some("web-01"));
        crate::present_view::start_recording();
        let _ = app.view();
        let shown = crate::present_view::take_shown();
        for expected in ["HOST INFO", "Warning", "Web servers", "Tuesdays", "Wiki"] {
            assert!(
                shown.iter().any(|text| text.contains(expected)),
                "{expected}: {shown:?}"
            );
        }
        let _ = app.update(Message::HostInfo(Msg::Close(id)));
        assert!(app.focused().info.is_empty());
    }

    #[test]
    fn presentation_mode_hides_text_and_links() {
        let mut app = app_with_info();
        let id = host_pane(&mut app, "db1");
        app.pane_mut(id).unwrap().info = app.host_info_card(Some("db1"));
        let _ = app.present_toggle();
        assert!(app.present.on);
        crate::present_view::start_recording();
        let _ = app.view();
        let shown = crate::present_view::take_shown();
        assert!(shown
            .iter()
            .any(|text| text == "Hidden in presentation mode."));
        assert!(
            !shown
                .iter()
                .any(|text| text.contains("Backups") || text.contains("Runbook")),
            "{shown:?}"
        );
    }

    #[test]
    fn the_host_picker_opens_documentation_links_on_a_click() {
        use crate::picker;
        let mut app = app_with_info();
        let _ = app.open_picker(None);
        let host = |name: &str| hosts::Host {
            name: name.into(),
            user: None,
            source: hosts::SourceId::History,
            connect: hosts::Connect::Ssh,
        };
        let id = app.w.picker.as_ref().unwrap().load_id;
        let found = (
            vec![host("db1"), host("web-7"), host("mail1")],
            Vec::new(),
            Arc::default(),
        );
        let _ = app.update(Message::Picker(picker::Msg::Loaded(id, Ok(found))));
        let row = |app: &App, name: &str| {
            let picker = app.w.picker.as_ref().unwrap();
            picker.rows().iter().position(|h| h.name == name).unwrap()
        };
        let _ = app.view();
        assert!(opened().is_empty(), "nothing opens before a click");
        // One link: the pill opens it; the picker stays.
        let db = row(&app, "db1");
        let _ = app.update(Message::Picker(picker::Msg::Docs(db)));
        assert_eq!(opened(), ["https://wiki.example.org/db"]);
        assert!(app.w.picker.is_some());
        // Several: listed to pick one.
        let web = row(&app, "web-7");
        let _ = app.update(Message::Picker(picker::Msg::Docs(web)));
        assert!(opened().is_empty());
        assert!(app.w.picker.as_ref().unwrap().docs_shown().is_some());
        let _ = app.view();
        let open = |app: &mut App, text: &str, url: &str| {
            let message = picker::Msg::OpenDoc(text.into(), url.into());
            let _ = app.update(Message::Picker(message));
        };
        open(&mut app, "Wiki", "https://wiki.example.org/web");
        assert_eq!(opened(), ["https://wiki.example.org/web"]);
        // Checked again: no other scheme reaches the opener.
        open(&mut app, "Wiki", "file:///etc/passwd");
        assert!(opened().is_empty());
        assert!(app.w.picker.is_some());
        // A label that names another host asks first: the picker closes so the question shows.
        open(
            &mut app,
            "https://bank.example.com",
            "https://wiki.example.org/web",
        );
        assert!(opened().is_empty());
        assert!(app.w.link_confirm.is_some());
        assert!(app.w.picker.is_none());
    }

    #[test]
    fn open_documentation_opens_the_one_link_or_shows_them_all() {
        let mut app = app_with_info();
        let right_click = |app: &mut App| {
            let id = app.focused().id;
            let _ = app.update(Message::View(
                id,
                ViewEvent::ContextMenu {
                    position: Point::new(10.0, 20.0),
                    block: None,
                },
            ));
            app.w.menu.take().expect("the menu opens")
        };
        // A shell pane has no host info: no entry.
        assert_eq!(right_click(&mut app).docs, None);
        assert_eq!(app.docs_menu_entry(app.focused().id), None);

        // One link: the menu entry opens it (a click), nothing else.
        let id = host_pane(&mut app, "db1");
        let state = right_click(&mut app);
        assert_eq!(state.docs, Some(id));
        assert!(menu::extras(&state)
            .iter()
            .any(|extra| extra.message == menu::Message::Docs(id)));
        let _ = app.update(Message::Menu(menu::Message::Docs(id)));
        assert_eq!(opened(), ["https://wiki.example.org/db"]);
        assert!(app.focused().info.is_empty());

        // Several links: the card shows them, nothing opens before a click on one.
        let id = host_pane(&mut app, "web-7");
        let _ = app.update(Message::Menu(menu::Message::Docs(id)));
        assert!(opened().is_empty());
        assert_eq!(names(&app.focused().info), ["Web servers"]);
        let open = |app: &mut App, text: &str, url: &str| {
            let _ = app.update(Message::HostInfo(Msg::Open(text.into(), url.into())));
        };
        open(
            &mut app,
            "https://docs.example.org/web",
            "https://docs.example.org/web",
        );
        assert_eq!(opened(), ["https://docs.example.org/web"]);
        // Only http(s) addresses ever reach the opener.
        for url in ["file:///etc/passwd", "javascript:alert(1)", "https://x y"] {
            open(&mut app, "Wiki", url);
        }
        assert!(opened().is_empty());
        assert!(app.w.link_confirm.is_none());
        // A label that names another host, user information or a look-alike host asks first.
        for (text, url) in [
            ("wiki.example.org", "https://evil.example/"),
            ("Wiki", "https://wiki.example.org@evil.example/"),
            ("Wiki", "https://wіki.example.org/"),
        ] {
            open(&mut app, text, url);
            assert!(opened().is_empty(), "{url}");
            let pending = app.w.link_confirm.take().expect("a question");
            assert_eq!(pending.uri, url);
        }
    }

    #[test]
    fn the_cockpit_marks_hosts_and_shows_their_card() {
        let mut app = app_with_info();
        let _ = app.run_action(crate::keymap::Action::ToggleHostCockpit);
        let id = app.w.cockpit.loading.expect("a load runs");
        let host = |name: &str| hosts::Host {
            name: name.to_owned(),
            user: None,
            source: hosts::SourceId::History,
            connect: hosts::Connect::Ssh,
        };
        let found = (
            vec![host("web-01"), host("mail1")],
            Vec::new(),
            Arc::new(hosts::extra::Extras::new()),
        );
        let _ = app.update(Message::Sidebar(sidebar::Msg::Hosts(
            cockpit_app::Msg::Loaded(id, Ok(found)),
        )));
        let rows = &app.w.cockpit.rows;
        assert_eq!(names(&rows[0].info), ["Web servers"]);
        assert!(rows[1].info.is_empty());
        // The highlighted row is the host card: notes and link buttons.
        crate::present_view::start_recording();
        let _ = app.view();
        let shown = crate::present_view::take_shown();
        for expected in [
            "Warning",
            "Tuesdays",
            "Wiki",
            "https://docs.example.org/web",
        ] {
            assert!(
                shown.iter().any(|text| text.contains(expected)),
                "{expected}: {shown:?}"
            );
        }
        // New host info reaches the rows at once.
        app.host_info = Arc::new(Vec::new());
        app.cockpit_info_refresh();
        assert!(app.w.cockpit.rows[0].info.is_empty());
    }

    /// The text of an inventory file holding the info entries of [`FILE_TEXT`] (the one that the
    /// list names) and a warning for `web-*`.
    fn inventory_text(extra: &str) -> String {
        format!(
            r#"{{"version": 1, "info": [
              {{"name": "Web servers", "hosts": ["web-*"], "level": "warning",
                "text": "Maintenance on **Tuesdays**.",
                "links": ["Wiki https://wiki.example.org/web"]}},
              {{"name": "Database", "hosts": ["db1"], "text": "Backups at 3:00"}}{extra}]}}"#
        )
    }

    #[test]
    fn a_hand_edit_of_the_file_shows_at_the_next_poll() {
        let dir = crate::test_dir::TempDir::sub("host-info-poll");
        let mut app = crate::test_env::app_with_config(&dir);
        assert!(app.host_info.is_empty());
        let path = app
            .inventory
            .path()
            .expect("beside the config file")
            .to_owned();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, inventory_text("")).unwrap();
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(names(&app.host_info), ["Web servers", "Database"]);
        // An open card loses an entry that is gone from the file, with its links.
        let id = host_pane(&mut app, "web-01");
        app.pane_mut(id).unwrap().info = app.host_info_card(Some("web-01"));
        assert_eq!(names(&app.focused().info), ["Web servers"]);
        std::fs::write(
            &path,
            r#"{"version": 1, "info": [{"name": "Database", "hosts": ["db1"], "text": "x"}]}"#,
        )
        .unwrap();
        let _ = app.update(Message::ConfigPoll);
        assert!(app.focused().info.is_empty(), "{:?}", app.focused().info);
        // An entry Patina cannot use is left out, with a notice.
        let bad = inventory_text(
            r#", {"name": "bad", "hosts": ["x"], "links": ["javascript:alert(1)"]}"#,
        );
        std::fs::write(&path, bad).unwrap();
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(app.host_info.len(), 2);
        assert!(
            app.notices.iter().any(|n| n.contains("inventory.json")),
            "{:?}",
            app.notices
        );
        // The same notice at the next start.
        app = crate::test_env::app_with_config(&dir);
        assert_eq!(app.host_info.len(), 2);
        assert!(
            app.notices.iter().any(|n| n.contains("inventory.json")),
            "{:?}",
            app.notices
        );
        // Gone: nothing left.
        std::fs::remove_file(&path).unwrap();
        let _ = app.update(Message::ConfigPoll);
        assert!(app.host_info.is_empty());
    }

    #[test]
    fn the_inventory_is_read_again_when_the_window_gets_the_focus_and_live_follows_the_tag() {
        let dir = crate::test_dir::TempDir::sub("inventory-focus");
        let mut app = crate::test_env::app_with_config(&dir);
        assert!(!app.inventory.knows("db9"));
        let path = app
            .inventory
            .path()
            .expect("beside the config file")
            .to_owned();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            r#"{"version": 1, "hosts": [{"name": "db9", "tags": ["live"]}]}"#,
        )
        .unwrap();
        let _ = app.update(Message::WindowFocus(false));
        assert!(
            !app.inventory.knows("db9"),
            "no watcher thread: nothing changes while away"
        );
        let _ = app.update(Message::WindowFocus(true));
        assert!(app.inventory.knows("db9") && app.is_live_host("db9"));
        // Without a change the file is not read again.
        assert!(!app.inventory.refresh());
    }
}
