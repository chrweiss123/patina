// SPDX-License-Identifier: GPL-3.0-or-later
//! The context menu in the application (see `menu.rs`): what the app fills in when a menu
//! opens — the SSH tunnels entry, what is set up, the entries the user hid and the host of the
//! host section — and the entries that need the app: the host's, "Search for the selection",
//! the groups and "Customize menu…".
//!
//! # The host section
//! Its host is a host name under the right click, else a selection that is one host name as a
//! whole (both found by `hostlinks.rs`, with the checks of every host passed to ssh), else the
//! pane's own connection (the ssh/tsh program in its foreground, or the host it was opened for).
//! "Open SSH pane" for the pane's own host starts the same connection once more in a new pane,
//! through the argument vector of `App::open_hosts` (never a shell). A host that only stands in
//! the text is never connected to at once: "Connect to host…" puts it into the quick connect,
//! where Enter connects, as a Ctrl+click on it does.

use iced::Task;

use crate::i18n::tr;
use crate::search::SearchMsg;
use crate::session::PaneId;
use crate::settings_ui::Change;
use crate::{hostlinks, hosts, menu, picker, App, Axis, Message};

/// The longest query "Search for the selection" takes (the rest of the line is left out).
const MAX_QUERY_CHARS: usize = 200;

/// The host of the open menu's host section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MenuHost {
    pub pane: PaneId,
    /// `host` or `user@host`, as the quick connect takes it.
    pub name: String,
    /// The pane's own connection, not a host name in its text.
    pub own: bool,
}

impl App {
    /// Fills in what the app knows for a menu of `pane` about to open (see [`App::finish_menu_at`]),
    /// without a host name under the pointer.
    pub(crate) fn finish_menu(&mut self, pane: PaneId, state: &mut menu::State) {
        self.finish_menu_at(pane, state, None);
    }

    /// Fills in what the app knows for a menu of `pane` about to open: the tunnels entry, what
    /// is set up (for the entries left out without it), what the user hid and the host of the
    /// host section (`pointer`: the host name under the right click).
    pub(crate) fn finish_menu_at(
        &mut self,
        pane: PaneId,
        state: &mut menu::State,
        pointer: Option<String>,
    ) {
        self.w.menu_host = None;
        if !state.block_only {
            state.tunnels = self.tunnel_menu_entry(pane);
            state.editor = self.editor_menu_entry(pane);
            state.watch = self.watch_menu_entry(pane);
            state.vpn = self.vpn_menu_entry(pane).map(|active| (pane, active));
            state.share = self.share_menu_entry(pane).map(|shared| (pane, shared));
            state.docs = self.docs_menu_entry(pane);
            state.preview = self.preview_menu_entry(pane);
            self.w.menu_host = self.menu_host_for(pane, pointer);
        }
        state.host = self.w.menu_host.as_ref().map(|host| (pane, host.own));
        state.setup = menu::Setup {
            no_snippets: self.settings.snippets.list.is_empty(),
            no_rules: self.settings.rules.list.is_empty(),
            plugin_commands: !self.plugin_palette_commands().is_empty(),
            ai: self.ai_enabled() && self.ai.ready(),
            ai_levels: self.ai_enabled() && self.ai.ready() && self.ai_level_rules().on(),
        };
        state.block_table = state
            .block
            .is_some_and(|block| self.block_table(block).is_some());
        state.block_compare = state
            .block
            .is_some_and(|block| self.offers_output_compare(block));
        state.hidden = menu::Hidden::from_ids(self.settings.menu.hidden.iter().map(String::as_str));
        self.finish_plugin_menu(pane, state);
        self.finish_module_menu(state);
    }

    /// The host of `pane`'s menu: the host name under the click (`pointer`), else a selection
    /// that is one host name, else the pane's own connection. A host of the text that is the
    /// pane's own host counts as its own.
    fn menu_host_for(&self, pane: PaneId, pointer: Option<String>) -> Option<MenuHost> {
        let shown = self.pane_by_id(pane)?;
        if shown.is_content_only() {
            return None;
        }
        let own = shown.connected_host().map(str::to_owned);
        let text = pointer.or_else(|| {
            shown
                .session
                .copy_text(false)
                .as_deref()
                .and_then(hostlinks::host_of_text)
        });
        match (text, own) {
            (Some(name), own) => {
                let bare = name
                    .rsplit_once('@')
                    .map_or(name.as_str(), |(_, host)| host);
                match own.filter(|own| own.eq_ignore_ascii_case(bare)) {
                    Some(own) => Some(MenuHost {
                        pane,
                        name: own,
                        own: true,
                    }),
                    None => Some(MenuHost {
                        pane,
                        name,
                        own: false,
                    }),
                }
            }
            (None, Some(name)) => Some(MenuHost {
                pane,
                name,
                own: true,
            }),
            (None, None) => None,
        }
    }

    /// The host an entry of `pane`'s host section is for: the one the menu showed, else the one
    /// the pane has now (a command from the palette or a key).
    fn host_of_menu(&self, pane: PaneId) -> Option<MenuHost> {
        self.w
            .menu_host
            .clone()
            .filter(|host| host.pane == pane)
            .or_else(|| self.menu_host_for(pane, None))
    }

    /// "Open SSH pane": the pane's own connection once more in a new pane beside it (through
    /// `App::open_hosts`, which checks the host again and starts ssh/tsh without a shell);
    /// "Connect to host…": a host of the text only into the quick connect.
    pub(crate) fn menu_host_ssh(&mut self, pane: PaneId) -> Task<Message> {
        let Some(host) = self.host_of_menu(pane) else {
            return Task::none();
        };
        if !host.own {
            if !crate::extras_app::host_target_ok(&host.name) {
                return Task::none();
            }
            return self.open_picker(Some(host.name));
        }
        let Some(shown) = self.pane_by_id(pane) else {
            return Task::none();
        };
        let connection = shown
            .launch
            .as_ref()
            .map(|launch| (launch.host.clone(), launch.user.clone(), launch.connect))
            .or_else(|| {
                shown
                    .connection
                    .as_ref()
                    .map(|seen| (seen.host.clone(), seen.user.clone(), seen.connect))
            });
        // A pane Patina opened keeps its own options; of one the user typed into, the running
        // command line tells `-J` and `-i` (other options are left out, and said so).
        let typed = if shown.launch.is_none() {
            shown
                .session
                .foreground_command()
                .and_then(|argv| hosts::ssh_connection(&argv))
        } else {
            None
        };
        let kept = shown.launch.as_ref().map(|launch| launch.extras.clone());
        match connection {
            Some((name, user, connect)) => {
                let typed = typed.filter(|typed| connect.is_ssh() && typed.host == name);
                let (extras, skipped) = match typed {
                    Some(typed) if typed.invalid => (None, false),
                    Some(typed) => (Some(typed.extras), typed.skipped),
                    None => (Some(kept.unwrap_or_default()), false),
                };
                let Some(extras) = extras.filter(|extras| {
                    extras
                        .identity
                        .as_deref()
                        .is_none_or(hosts::SshExtras::identity_usable)
                }) else {
                    self.add_notice(
                        tr("No pane was opened: a jump host or the identity file of the typed ssh command is not usable.")
                            .to_owned(),
                    );
                    return Task::none();
                };
                let again = hosts::Host {
                    name: name.clone(),
                    user,
                    source: hosts::SourceId::Other {
                        id: picker::SOURCE_TYPED.to_owned(),
                        label: tr("typed").to_owned(),
                    },
                    connect,
                };
                if skipped {
                    self.add_notice(
                        tr("Some options of the typed ssh command were not taken over.").to_owned(),
                    );
                }
                self.open_hosts_to(
                    name,
                    vec![again],
                    None,
                    Some(Axis::Vertical),
                    false,
                    &extras,
                )
            }
            None => self.connect_named_host(&host.name),
        }
    }

    /// "Host note…": the note of the host opens in its editor (`host_note_app.rs`).
    pub(crate) fn menu_host_note(&mut self, pane: PaneId) -> Task<Message> {
        match self.host_of_menu(pane) {
            Some(host) => self.open_host_note(&host.name),
            None => Task::none(),
        }
    }

    /// "Search for the selection": the search bar of the focused `pane` opens with the first
    /// line of its selection as the query.
    pub(crate) fn search_selection(&mut self, pane: PaneId) -> Task<Message> {
        if self.focused().id != pane {
            return Task::none();
        }
        let Some(query) = self
            .focused()
            .session
            .copy_text(false)
            .as_deref()
            .and_then(selection_query)
        else {
            return Task::none();
        };
        let focus = self.open_search();
        let _ = self.update_search(pane, SearchMsg::Input(query));
        focus
    }

    /// The menu's messages that keep it open (a group, the list "Customize menu…" and its
    /// ticks); `None` for the others. A tick is saved at once, like the same tick in the
    /// settings (`[menu] hidden`).
    pub(crate) fn menu_nav_message(&mut self, message: menu::Message) -> Option<Task<Message>> {
        let change = match message {
            menu::Message::ToggleHidden(id) => {
                let hidden = self.w.menu.is_some_and(|state| !state.hidden.hides(id));
                Some(Change::MenuHidden { id, hidden })
            }
            menu::Message::ShowAll => Some(Change::MenuShowAll),
            menu::Message::OpenGroup(_)
            | menu::Message::Customize
            | menu::Message::CustomizeBack => None,
            _ => return None,
        };
        let Some(mut state) = self.w.menu else {
            return Some(Task::none());
        };
        let mut task = Task::none();
        match message {
            menu::Message::OpenGroup(group) => {
                menu::open_by_pointer(&mut state, &mut self.w.menu_highlight, &self.keymap, group);
            }
            menu::Message::Customize => menu::enter_customize(&mut state),
            menu::Message::CustomizeBack => {
                menu::leave_customize(&mut state, &mut self.w.menu_highlight, &self.keymap);
            }
            _ => {}
        }
        if let Some(change) = change {
            let settings = change.applied_to(&self.settings);
            task = self.update(Message::SettingsChanged(Box::new(settings)));
            state.hidden =
                menu::Hidden::from_ids(self.settings.menu.hidden.iter().map(String::as_str))
                    .union(state.off);
            // The list can end with "Show all again" or lose it.
            let rows = menu::custom_rows(&state).len();
            state.custom_highlight = state.custom_highlight.filter(|&index| index < rows);
        }
        self.w.menu = Some(state);
        Some(task)
    }
}

/// The query "Search for the selection" takes from a selected `text`: its first line that is
/// not blank, without the spaces around it and cut to [`MAX_QUERY_CHARS`].
fn selection_query(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(line.chars().take(MAX_QUERY_CHARS).collect())
}

#[cfg(test)]
mod tests {
    use crate::session::Shell;
    use iced::keyboard::key::Named;
    use iced::keyboard::{Key, Modifiers};

    use crate::blocks::{self, BlockId};
    use crate::keymap::Action;
    use crate::menu::{self, BlockOp};
    use crate::view::ViewEvent;
    use crate::{palette_entries, snippets, App, Message};

    fn quiet_app() -> App {
        let shell = Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
        App::with_shell(Some(shell)).0
    }

    /// A finished command block in the focused pane.
    fn finished_block(app: &App) -> BlockId {
        let session = &app.focused().session;
        blocks::tests::feed_session(session, &blocks::tests::command_output("c0", "out0\r\n", 0));
        blocks::tests::feed_session(session, "\x1b]133;A\x07$ \x1b]133;B\x07");
        let finished = session.take_finished();
        finished[0].block.id
    }

    /// The menu a right click opens (over `block`, if any).
    fn right_click(app: &mut App, block: Option<BlockId>) -> menu::State {
        let id = app.focused().id;
        let _ = app.update(Message::View(
            id,
            ViewEvent::ContextMenu {
                position: iced::Point::new(10.0, 20.0),
                block,
            },
        ));
        app.w.menu.take().expect("the menu opens")
    }

    /// The menu the Menu key opens.
    fn keyboard_menu(app: &mut App) -> menu::State {
        let _ = app.run_action(Action::ContextMenu);
        app.w.menu.take().expect("the menu opens")
    }

    /// What the rows of `state` send.
    fn rows(app: &App, state: &menu::State) -> Vec<menu::Message> {
        menu::choices(state, &app.keymap)
            .into_iter()
            .flatten()
            .collect()
    }

    fn offers_setup_entries(app: &App, state: &menu::State) -> Vec<menu::Message> {
        rows(app, state)
            .into_iter()
            .filter(|message| {
                matches!(
                    message,
                    menu::Message::Tunnels(_)
                        | menu::Message::PluginCommands
                        | menu::Message::Block(BlockOp::CreateRule, _)
                        | menu::Message::Choose(Action::OpenSnippets)
                )
            })
            .collect()
    }

    #[test]
    fn the_menu_fits_a_new_window_and_its_customize_list_scrolls() {
        let mut app = quiet_app();
        // The size of a new window: the menu of a fresh pane with its groups fits, the list of
        // all entries does not (see `menu::fit`: it scrolls).
        let size = iced::Size::new(960.0, 600.0);
        let mut state = right_click(&mut app, None);
        let menu = menu::size(&state, &app.keymap);
        assert!(menu.height < size.height / 2.0, "{menu:?} in {size:?}");
        menu::enter_customize(&mut state);
        let list = menu::size(&state, &app.keymap);
        assert!(list.height > size.height, "the case: {list:?} in {size:?}");
        // The groups fold the fullest menu: fewer rows than entries.
        let full = full_menu(&mut app, None);
        let rows = menu::rows(&full, &app.keymap).len();
        assert!(
            rows + 10 < menu::choices(&full, &app.keymap).len(),
            "{rows}"
        );
    }

    #[test]
    fn the_pane_host_has_its_section_and_opens_the_same_connection_again() {
        let dir = crate::test_dir::TempDir::sub("menu-host-own");
        let mut app = crate::test_env::app_with_config(dir.path());
        app.launch_program = Some(Shell::new(
            "sh".to_owned(),
            vec!["-c".into(), "sleep 60".into()],
        ));
        let id = app.focused().id;
        // A plain shell: no host, no section.
        let state = right_click(&mut app, None);
        assert_eq!(state.host, None);
        assert!(!rows(&app, &state).contains(&menu::Message::HostSsh(id)));
        // A pane opened for a host.
        {
            let pane = app.focused_mut();
            pane.host = Some("web-api-07".to_owned());
            pane.launch = Some(crate::connection::Launch {
                extras: Default::default(),
                host: "web-api-07".to_owned(),
                user: Some("chris".to_owned()),
                connect: crate::hosts::Connect::Ssh,
            });
        }
        let state = right_click(&mut app, None);
        assert_eq!(state.host, Some((id, true)));
        assert_eq!(
            app.w.menu_host.as_ref().map(|host| host.name.as_str()),
            Some("web-api-07")
        );
        let lines = menu::lines(&state, &app.keymap);
        let heading = lines
            .iter()
            .position(|line| *line == menu::Line::Heading)
            .expect("the host's heading");
        assert!(matches!(
            &lines[heading + 1],
            menu::Line::Choice(choice) if choice.message == Some(menu::Message::HostSsh(id))
        ));
        assert!(rows(&app, &state).contains(&menu::Message::HostNote(id)));
        // "Open SSH pane": the same connection in a new pane beside it, as an argument vector.
        let panes = app.tab().panes.len();
        let _ = app.update(Message::Menu(menu::Message::HostSsh(id)));
        assert_eq!(app.tab().panes.len(), panes + 1);
        assert_eq!(app.focused().host.as_deref(), Some("web-api-07"));
        assert_eq!(
            app.focused()
                .launch
                .as_ref()
                .and_then(|l| l.user.as_deref()),
            Some("chris")
        );
        let started = app.mux.started.borrow().last().cloned().unwrap_or_default();
        assert!(started.iter().any(|arg| arg == "web-api-07"), "{started:?}");
        // "Host note…": the editor of the host's note.
        let id = app.focused().id;
        let _ = app.update(Message::Menu(menu::Message::HostNote(id)));
        assert_eq!(
            app.w.host_note.as_ref().map(|card| card.host.as_str()),
            Some("web-api-07")
        );
    }

    #[test]
    fn open_ssh_pane_keeps_the_jump_hosts_and_identity_of_its_pane() {
        let dir = crate::test_dir::TempDir::sub("menu-host-extras");
        let key = dir.path().join("id");
        std::fs::write(&key, "x").unwrap();
        let mut app = crate::test_env::app_with_config(dir.path());
        app.launch_program = Some(Shell::new(
            "sh".to_owned(),
            vec!["-c".into(), "sleep 60".into()],
        ));
        let id = app.focused().id;
        let set = |app: &mut App, identity: String| {
            let pane = app.focused_mut();
            pane.host = Some("web-api-07".to_owned());
            pane.launch = Some(crate::connection::Launch {
                host: "web-api-07".to_owned(),
                user: None,
                connect: crate::hosts::Connect::Ssh,
                extras: crate::hosts::SshExtras {
                    jump: vec!["bastion".to_owned()],
                    identity: Some(identity),
                },
            });
        };
        set(&mut app, key.display().to_string());
        let panes = app.tab().panes.len();
        let _ = app.update(Message::Menu(menu::Message::HostSsh(id)));
        assert_eq!(app.tab().panes.len(), panes + 1);
        let started = app.mux.started.borrow().last().cloned().unwrap_or_default();
        let at = started.iter().position(|arg| arg == "-J").expect("-J");
        assert_eq!(started[at + 1], "bastion");
        assert!(started.contains(&key.display().to_string()), "{started:?}");
        // The new pane keeps them for its own reconnects and for the next "Open SSH pane".
        assert_eq!(
            app.focused().launch.as_ref().map(|l| l.extras.jump.clone()),
            Some(vec!["bastion".to_owned()])
        );
        // An identity file that is gone: no pane, and the notice names no path.
        let id = app.focused().id;
        set(&mut app, dir.path().join("gone").display().to_string());
        let panes = app.tab().panes.len();
        let _ = app.update(Message::Menu(menu::Message::HostSsh(id)));
        assert_eq!(app.tab().panes.len(), panes);
        let notice = app.notices.last().expect("a notice");
        assert!(
            notice.contains("not usable") && !notice.contains("gone"),
            "{notice}"
        );
    }

    #[test]
    fn a_host_in_the_text_only_goes_into_the_quick_connect() {
        let mut app = quiet_app();
        let id = app.focused().id;
        // A host name under the right click.
        let mut state = menu::State::at(iced::Point::ORIGIN);
        app.finish_menu_at(id, &mut state, Some("admin@db7.example.org".to_owned()));
        assert_eq!(state.host, Some((id, false)));
        app.w.menu = Some(state);
        assert!(menu::extras(&state)
            .iter()
            .any(|extra| extra.label == "Connect to host…"));
        let panes = app.tab().panes.len();
        let _ = app.update(Message::Menu(menu::Message::HostSsh(id)));
        assert_eq!(app.tab().panes.len(), panes, "nothing connects by itself");
        assert!(app.w.picker.is_some(), "the quick connect opens with it");
        // A selection that is one host name as a whole counts too; other text does not.
        app.w.picker = None;
        let session = &app.focused().session;
        blocks::tests::feed_session(session, "db8.example.org");
        session.select_all();
        let state = right_click(&mut app, None);
        assert_eq!(state.host, Some((id, false)));
        assert_eq!(
            app.w.menu_host.as_ref().map(|host| host.name.as_str()),
            Some("db8.example.org")
        );
        blocks::tests::feed_session(&app.focused().session, " and more words\r\n");
        app.focused().session.select_all();
        assert_eq!(right_click(&mut app, None).host, None);
        // Never in the menu of a block's exit marker.
        let mut marker = menu::State {
            block_only: true,
            ..menu::State::at(iced::Point::ORIGIN)
        };
        app.finish_menu_at(id, &mut marker, Some("db7.example.org".to_owned()));
        assert_eq!(marker.host, None);
    }

    #[test]
    fn search_for_the_selection_fills_the_search_bar() {
        let mut app = quiet_app();
        let id = app.focused().id;
        blocks::tests::feed_session(&app.focused().session, "  needle 42  \r\nsecond line");
        // Without a selection it is not offered.
        let state = right_click(&mut app, None);
        assert!(!rows(&app, &state).contains(&menu::Message::SearchSelection(id)));
        app.focused().session.select_all();
        let state = right_click(&mut app, None);
        assert!(rows(&app, &state).contains(&menu::Message::SearchSelection(id)));
        let top = menu::lines(&state, &app.keymap);
        assert!(top
            .iter()
            .take_while(|line| **line != menu::Line::Separator)
            .any(|line| matches!(
                line,
                menu::Line::Choice(choice)
                    if choice.message == Some(menu::Message::SearchSelection(id))
            )));
        let _ = app.update(Message::Menu(menu::Message::SearchSelection(id)));
        let search = app.focused().search.as_ref().expect("the search bar opens");
        assert_eq!(search.query, "needle 42");
        assert_eq!(
            super::selection_query(" \n\n  x  \n y"),
            Some("x".to_owned())
        );
        assert_eq!(super::selection_query(" \n \n"), None);
        assert_eq!(
            super::selection_query(&"a".repeat(500)).map(|query| query.len()),
            Some(super::MAX_QUERY_CHARS)
        );
    }

    #[test]
    fn customize_menu_hides_and_shows_entries_and_saves_them() {
        let dir = crate::test_dir::TempDir::sub("menu-customize");
        let mut app = crate::test_env::app_with_config(dir.path());
        let id = app.focused().id;
        let config = dir.path().join("patina").join("config.toml");
        let open = |app: &mut App| {
            let _ = app.update(Message::View(
                id,
                ViewEvent::ContextMenu {
                    position: iced::Point::new(10.0, 20.0),
                    block: None,
                },
            ));
        };
        open(&mut app);
        let _ = app.update(Message::Menu(menu::Message::Customize));
        let state = app.w.menu.expect("the menu stays open");
        assert!(state.customize);
        assert!(menu::custom_rows(&state)
            .contains(&Some(menu::Message::ToggleHidden("pane.split.down"))));
        // A tick hides the entry at once: in the open menu, in the settings and in the file.
        let _ = app.update(Message::Menu(menu::Message::ToggleHidden(
            "pane.split.down",
        )));
        let state = app.w.menu.expect("still open");
        assert!(state.customize && state.hidden.hides("pane.split.down"));
        assert_eq!(app.settings.menu.hidden, ["pane.split.down"]);
        assert_eq!(
            crate::config::load_from(&config).settings.menu.hidden,
            ["pane.split.down"]
        );
        assert_eq!(
            menu::custom_rows(&state).last(),
            Some(&Some(menu::Message::ShowAll))
        );
        // Back in the menu the pane group no longer has it; a new menu neither.
        let _ = app.update(Message::Menu(menu::Message::CustomizeBack));
        let state = app.w.menu.expect("still open");
        assert!(!state.customize);
        assert!(!rows(&app, &state).contains(&menu::Message::Choose(Action::SplitBelow)));
        let state = right_click(&mut app, None);
        assert!(!rows(&app, &state).contains(&menu::Message::Choose(Action::SplitBelow)));
        // Ticked again: shown again and saved.
        open(&mut app);
        let _ = app.update(Message::Menu(menu::Message::Customize));
        let _ = app.update(Message::Menu(menu::Message::ToggleHidden(
            "pane.split.down",
        )));
        assert!(app.settings.menu.hidden.is_empty());
        assert!(crate::config::load_from(&config)
            .settings
            .menu
            .hidden
            .is_empty());
        // "Show all again" shows everything (ids of other versions stay).
        app.settings.menu.hidden = vec!["edit.paste".into(), "future.thing".into()];
        open(&mut app);
        let _ = app.update(Message::Menu(menu::Message::Customize));
        let _ = app.update(Message::Menu(menu::Message::ShowAll));
        assert_eq!(app.settings.menu.hidden, ["future.thing"]);
        let state = app.w.menu.expect("still open");
        assert!(!state.hidden.hides("edit.paste"));
        let _ = app.update(Message::Menu(menu::Message::CustomizeBack));
        // From the keyboard: End, Enter opens the list; Down, Space ticks; Escape goes back,
        // Escape again closes the menu.
        let key = |app: &mut App, named| {
            let _ = app.update(crate::test_env::key_press(
                Key::Named(named),
                Modifiers::empty(),
                None,
            ));
        };
        key(&mut app, Named::End);
        key(&mut app, Named::Enter);
        assert!(app.w.menu.is_some_and(|state| state.customize));
        key(&mut app, Named::ArrowDown);
        key(&mut app, Named::Space);
        assert_eq!(app.settings.menu.hidden, ["future.thing", "edit.copy"]);
        key(&mut app, Named::Escape);
        assert!(app.w.menu.is_some_and(|state| !state.customize));
        key(&mut app, Named::Escape);
        assert!(app.w.menu.is_none());
    }

    #[test]
    fn a_plugin_entry_that_reads_the_host_stands_in_its_section() {
        let mut app = quiet_app();
        let id = app.focused().id;
        app.focused_mut().host = Some("web-api-07".to_owned());
        let mut state = right_click(&mut app, None);
        // As `finish_plugin_menu` leaves it for two entries, the second reading `pane.host`.
        state.plugin_entries = 2;
        state.plugin_host = 0b10;
        let lines = menu::lines(&state, &app.keymap);
        let heading = lines
            .iter()
            .position(|line| *line == menu::Line::Heading)
            .expect("heading");
        let host: Vec<_> = lines[heading..]
            .iter()
            .take_while(|line| **line != menu::Line::Separator)
            .filter_map(|line| match line {
                menu::Line::Choice(choice) => choice.message,
                _ => None,
            })
            .collect();
        assert!(host.contains(&menu::Message::Plugin(1)), "{host:?}");
        assert!(!host.contains(&menu::Message::Plugin(0)));
        assert_eq!(
            menu::group_rows(&state, &app.keymap, menu::Group::Plugins),
            [Some(menu::Target::Send(menu::Message::Plugin(0)))]
        );
        assert_eq!(state.host, Some((id, true)));
    }

    #[test]
    fn the_context_menu_leaves_out_what_is_not_set_up() {
        let mut app = quiet_app();
        let block = finished_block(&app);
        // A fresh app: no tunnels, rules, snippets or plugins.
        for state in [
            right_click(&mut app, None),
            right_click(&mut app, Some(block)),
            keyboard_menu(&mut app),
        ] {
            assert!(offers_setup_entries(&app, &state).is_empty(), "{state:?}");
            assert_eq!(
                state.setup,
                menu::Setup {
                    no_snippets: true,
                    no_rules: true,
                    plugin_commands: false,
                    ai: false,
                    ai_levels: false,
                }
            );
        }
        // A rule: "Create rule from this block" over a block.
        app.settings.rules.list.push(crate::rules::Spec {
            name: "Disk".into(),
            ..crate::rules::Spec::default()
        });
        let id = app.focused().id;
        let target = menu::BlockRef { pane: id, block };
        let state = right_click(&mut app, Some(block));
        assert_eq!(
            offers_setup_entries(&app, &state),
            [menu::Message::Block(BlockOp::CreateRule, target)]
        );
        // A snippet: "Snippets…".
        app.settings.snippets.list.push(snippets::Snippet {
            name: "Disk usage".into(),
            text: "df -h".into(),
            ..snippets::Snippet::default()
        });
        let state = right_click(&mut app, None);
        assert_eq!(
            offers_setup_entries(&app, &state),
            [menu::Message::Choose(Action::OpenSnippets)]
        );
        let state = keyboard_menu(&mut app);
        assert!(rows(&app, &state).contains(&menu::Message::Choose(Action::OpenSnippets)));
    }

    /// A menu of the focused pane with everything on that the app can offer.
    fn full_menu(app: &mut App, block: Option<BlockId>) -> menu::State {
        let mut state = right_click(app, block);
        let pane = app.focused().id;
        state.can_copy = true;
        state.broadcast = Some((pane, false));
        state.recording = Some((pane, false));
        state.editor = Some((pane, false));
        state.tunnels = Some(pane);
        state.shared = Some(pane);
        state.reset = Some(pane);
        state.preview = Some(pane);
        state.watch = Some((pane, false));
        state.vpn = Some((pane, false));
        state.share = Some((pane, false));
        state.docs = Some(pane);
        state.link = Some(pane);
        state.ioc_mark = Some(pane);
        state.host = Some((pane, true));
        state.block_output = true;
        state.block_table = true;
        state.block_compare = true;
        state.rerun = true;
        state.scrollback = Some(menu::Scrollback {
            pane,
            viewer: true,
            line: Some(0),
        });
        state.setup = menu::Setup {
            no_snippets: false,
            no_rules: false,
            plugin_commands: true,
            ai: true,
            ai_levels: true,
        };
        state
    }

    #[test]
    fn every_row_of_a_full_context_menu_runs_and_leaves_the_app_whole() {
        let mut seen = 0;
        for over_block in [false, true] {
            let probe = {
                let mut app = quiet_app();
                let block = over_block.then(|| finished_block(&app));
                let state = full_menu(&mut app, block);
                rows(&app, &state)
            };
            assert!(
                probe.len() > 20,
                "the full menu has many rows: {}",
                probe.len()
            );
            for (index, row) in probe.iter().enumerate() {
                // A new app per row: no row may depend on what another one did.
                let mut app = quiet_app();
                let block = over_block.then(|| finished_block(&app));
                let state = full_menu(&mut app, block);
                let rows = rows(&app, &state);
                assert_eq!(rows.len(), probe.len(), "the same menu twice");
                let message = rows[index];
                assert_eq!(message, *row);
                let _ = app.update(Message::Menu(message));
                // Whatever the row did, the window is still a window with a focused pane.
                assert!(!app.w.tabs.is_empty(), "{message:?}");
                let tab = app.tab();
                assert!(tab.panes.get(tab.focus()).is_some(), "{message:?}");
                seen += 1;
            }
        }
        assert!(seen > 40, "{seen}");
    }

    /// An app with a little of everything the palette lists.
    fn busy_app() -> App {
        let mut app = quiet_app();
        app.settings.snippets.list.push(snippets::Snippet {
            name: "Disk usage".into(),
            text: "df -h".into(),
            ..snippets::Snippet::default()
        });
        app.settings.rules.list.push(crate::rules::Spec {
            name: "Disk".into(),
            ..crate::rules::Spec::default()
        });
        let _ = app.run_action(Action::NewTab);
        let _ = app.run_action(Action::SplitBeside);
        let _ = app.run_action(Action::CloseTab);
        app
    }

    #[test]
    fn every_entry_of_the_palette_runs_and_leaves_the_app_whole() {
        let ids: Vec<(String, palette_entries::Command)> = {
            let app = busy_app();
            palette_entries::build(&app.palette_snapshot())
                .into_iter()
                .map(|entry| (entry.id, entry.command))
                .collect()
        };
        assert!(ids.len() > 100, "{}", ids.len());
        for (id, command) in ids {
            let mut app = busy_app();
            let _ = app.run_palette_command(command);
            assert!(!app.w.tabs.is_empty(), "{id}");
            let tab = app.tab();
            assert!(tab.panes.get(tab.focus()).is_some(), "{id}");
            // Whatever it opened, the palette can be built again from the state it left.
            let _ = palette_entries::build(&app.palette_snapshot());
        }
    }

    #[test]
    fn hidden_entries_leave_the_menus_but_keep_their_shortcuts_and_palette_entries() {
        let mut app = quiet_app();
        let block = finished_block(&app);
        app.settings.menu.hidden = vec!["pane.split.down".into(), "blocks.copy-command".into()];
        let id = app.focused().id;
        let target = menu::BlockRef { pane: id, block };
        for state in [right_click(&mut app, Some(block)), keyboard_menu(&mut app)] {
            let rows = rows(&app, &state);
            assert!(!rows.contains(&menu::Message::Choose(Action::SplitBelow)));
            assert!(!rows.contains(&menu::Message::Block(BlockOp::CopyCommand, target)));
            assert!(rows.contains(&menu::Message::Choose(Action::SplitBeside)));
        }
        let marker = {
            let _ = app.update(Message::View(
                id,
                ViewEvent::BlockMenu {
                    block,
                    position: iced::Point::ORIGIN,
                },
            ));
            app.w.menu.take().expect("the marker's menu")
        };
        let rows = rows(&app, &marker);
        assert!(!rows.contains(&menu::Message::Block(BlockOp::CopyCommand, target)));
        assert!(rows.contains(&menu::Message::Block(BlockOp::CopyOutput, target)));
        // The palette still has both.
        let ids: Vec<String> = palette_entries::build(&app.palette_snapshot())
            .into_iter()
            .map(|entry| entry.id)
            .collect();
        assert!(ids.iter().any(|id| id == "cmd:pane.split.down"), "{ids:?}");
        assert!(
            ids.iter().any(|id| id == "cmd:blocks.copy-command"),
            "{ids:?}"
        );
        // Ctrl+Shift+O still splits.
        let panes = app.tab().panes.len();
        let _ = app.update(crate::test_env::key_press(
            Key::Character("O".into()),
            Modifiers::CTRL | Modifiers::SHIFT,
            None,
        ));
        assert_eq!(app.tab().panes.len(), panes + 1);
    }

    #[test]
    fn a_marker_menu_with_nothing_left_does_not_open() {
        let mut app = quiet_app();
        let block = finished_block(&app);
        app.settings.menu.hidden = menu::ENTRIES
            .iter()
            .filter(|entry| entry.place == menu::Place::Block)
            .map(|entry| entry.id.to_owned())
            .collect();
        let id = app.focused().id;
        let _ = app.update(Message::View(
            id,
            ViewEvent::BlockMenu {
                block,
                position: iced::Point::ORIGIN,
            },
        ));
        assert!(app.w.menu.is_none());
        assert_eq!(
            app.focused().blocks.selected,
            Some(block),
            "selected anyway"
        );
        // The pane menu still opens, with "Settings" at least.
        let state = right_click(&mut app, Some(block));
        assert!(rows(&app, &state).contains(&menu::Message::Choose(Action::OpenSettings)));
    }

    #[test]
    fn the_context_menu_turns_the_input_editor_on_and_off() {
        let mut app = quiet_app();
        let id = app.focused().id;
        let on = menu::Message::ToggleEditor(id);
        for state in [right_click(&mut app, None), keyboard_menu(&mut app)] {
            assert_eq!(state.editor, Some((id, false)));
            assert!(rows(&app, &state).contains(&on));
        }
        let _ = app.update(Message::Menu(on));
        assert!(app.focused().editor.is_some());
        let state = right_click(&mut app, None);
        assert_eq!(state.editor, Some((id, true)));
        let _ = app.update(Message::Menu(on));
        assert!(app.focused().editor.is_none());
        // Hidden in the settings: gone from the menu, the shortcut stays.
        app.settings.menu.hidden = vec!["editor.toggle".to_owned()];
        let state = right_click(&mut app, None);
        assert!(!rows(&app, &state).contains(&on));
    }

    /// Pictures of the context menu with an open group in small windows and at 200 %, to look at:
    /// `PATINA_SCREENS_DIR=<dir> cargo test menu_shots -- --ignored`.
    #[test]
    #[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
    fn menu_shots() {
        let Some(dir) = std::env::var_os("PATINA_SCREENS_DIR") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::i18n::set_language(crate::i18n::Lang::En);
        crate::colors::set_scheme(crate::colors::Scheme::PatinaDark);
        for (size, percent, name) in [
            (iced::Size::new(640.0, 360.0), 100, "menu-640x360"),
            (iced::Size::new(640.0, 360.0), 200, "menu-640x360-200"),
            (iced::Size::new(320.0, 240.0), 100, "menu-320x240"),
            (iced::Size::new(960.0, 600.0), 100, "menu-960x600"),
        ] {
            crate::theme::dim::with_ui_scale(percent, || {
                let mut app = quiet_app();
                crate::theme::dim::set_ui_scale(percent);
                app.w.window_width = size.width;
                app.w.window_height = size.height;
                let mut state = full_menu(&mut app, None);
                state.position = iced::Point::new(size.width * 0.3, size.height * 0.1);
                menu::open_by_pointer(&mut state, &mut None, &app.keymap, menu::Group::Pane);
                app.w.menu = Some(state);
                crate::shots::shot(&app, size, &dir, name);
            });
        }
    }
}
