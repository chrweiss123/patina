// SPDX-License-Identifier: GPL-3.0-or-later
//! The context menu in the application (see `menu.rs`): what the app fills in when a menu
//! opens — the SSH tunnels entry, what is set up, and the entries the user hid.

use crate::session::PaneId;
use crate::{menu, App};

impl App {
    /// Fills in what the app knows for a menu of `pane` about to open: the tunnels entry, what
    /// is set up (for the entries left out without it), and what the user hid.
    pub(crate) fn finish_menu(&mut self, pane: PaneId, state: &mut menu::State) {
        if !state.block_only {
            state.tunnels = self.tunnel_menu_entry(pane);
            state.editor = self.editor_menu_entry(pane);
            state.watch = self.watch_menu_entry(pane);
            state.vpn = self.vpn_menu_entry(pane).map(|active| (pane, active));
            state.share = self.share_menu_entry(pane).map(|shared| (pane, shared));
            state.docs = self.docs_menu_entry(pane);
            state.preview = self.preview_menu_entry(pane);
        }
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
}

#[cfg(test)]
mod tests {
    use crate::session::Shell;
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
    fn the_context_menu_is_taller_than_the_default_window() {
        let mut app = quiet_app();
        // The size of a new window: the menu does not fit (see `menu::fit`: it scrolls).
        let size = iced::Size::new(960.0, 600.0);
        let id = app.focused().id;
        let _ = app.update(Message::View(
            id,
            ViewEvent::ContextMenu {
                position: iced::Point::new(10.0, 20.0),
                block: None,
            },
        ));
        let full = menu::size(app.w.menu.as_ref().expect("the menu opens"), &app.keymap);
        assert!(full.height > size.height, "the case: {full:?} in {size:?}");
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
}
