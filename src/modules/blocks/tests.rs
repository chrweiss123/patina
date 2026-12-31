// SPDX-License-Identifier: GPL-3.0-or-later
//! The `blocks` module: on and off with the window open, and what "off" means: no command or
//! palette entry, no header, no block menu, no settings section, no action on a block, while the
//! blocks themselves (the detection) and the settings stay.

use iced::Point;

use crate::blocks::{self, BlockId};
use crate::i18n::{self, Lang};
use crate::menu;
use crate::modules::probe::*;
use crate::session::PaneId;
use crate::view::ViewEvent;
use crate::{App, Message};

const COMMANDS: &[&str] = &[
    "blocks.copy-output",
    "blocks.copy-command",
    "blocks.copy-block",
    "blocks.copy-markdown",
    "blocks.copy-evidence",
    "blocks.add-to-case",
    "blocks.save-output",
    "blocks.select-output",
    "blocks.open-table",
    "blocks.mark-compare",
    "blocks.compare-marked",
    "blocks.run-again",
    "blocks.create-rule",
    "blocks.ask-ai",
];

/// An app whose focused pane has two finished blocks and waits at a prompt.
fn app_with_blocks() -> (App, PaneId, Vec<BlockId>) {
    let mut app = crate::test_env::app();
    let pane = app.focused().id;
    let mut text = String::new();
    for (command, exit) in [("a", 0), ("b", 2)] {
        text.push_str(&blocks::tests::command_output(command, "out\r\n", exit));
    }
    text.push_str("\x1b]133;A\x07$ \x1b]133;B\x07");
    blocks::tests::feed_session(&app.focused().session, &text);
    let _ = app.update(Message::Term(pane, crate::TermEvent::Wakeup));
    let ids = blocks::lock(app.focused().session.blocks())
        .iter()
        .map(|block| block.id)
        .collect();
    (app, pane, ids)
}

/// An entry of this module: the IOC card on a block is the SOC module's.
fn is_block_entry(row: &menu::Message) -> bool {
    matches!(row, menu::Message::Block(op, _) if *op != menu::BlockOp::FindIocs)
}

/// How many blocks of the focused pane ended.
fn finished(app: &App) -> usize {
    blocks::lock(app.focused().session.blocks())
        .iter()
        .filter(|block| block.state() == blocks::State::Finished)
        .count()
}

fn block_menu(app: &mut App, pane: PaneId, block: BlockId) {
    let _ = app.update(Message::View(
        pane,
        ViewEvent::BlockMenu {
            block,
            position: Point::ORIGIN,
        },
    ));
}

#[test]
fn off_takes_the_commands_and_the_settings_away_and_on_brings_them_back() {
    let (mut app, _, _) = app_with_blocks();
    for command in COMMANDS {
        assert!(app.keymap.ids().contains(&id(command)), "{command}");
    }
    assert!(palette_ids(&app).contains(&"cmd:blocks.copy-output".to_owned()));
    assert!(palette_ids(&app).contains(&"cmd:blocks.copy-command".to_owned()));
    assert!(settings_has_section(&mut app, "blocks"));

    let _ = app.switch_module("blocks", false);
    assert!(!app.modules.is_enabled("blocks"));
    let ids = palette_ids(&app);
    assert!(
        !ids.iter().any(|id| id.starts_with("cmd:blocks.")),
        "{ids:?}"
    );
    assert!(!settings_has_section(&mut app, "blocks"));
    for command in COMMANDS {
        let result = app.run_command_with(
            &id(command),
            &patina_commands::Args::new(),
            &patina_commands::Caller::User,
            &crate::command_rights::CommandRights,
        );
        assert!(
            matches!(result, Err(patina_commands::RunError::Disabled(_))),
            "{command}: {result:?}"
        );
    }

    let _ = app.switch_module("blocks", true);
    assert!(palette_ids(&app).contains(&"cmd:blocks.copy-output".to_owned()));
    assert!(settings_has_section(&mut app, "blocks"));
}

#[test]
fn the_commands_run_where_the_palette_offered_them() {
    let (app, _, _) = app_with_blocks();
    // A block is there: copying its command is offered, running it again needs a waiting prompt.
    let ids = palette_ids(&app);
    assert!(ids.contains(&"cmd:blocks.copy-command".to_owned()));
    // A pane without a block has none of them.
    let app = crate::test_env::app();
    let ids = palette_ids(&app);
    assert!(
        !ids.iter().any(|id| id.starts_with("cmd:blocks.")),
        "{ids:?}"
    );
}

#[test]
fn off_there_is_no_header_no_block_menu_and_no_action_on_a_block() {
    let (mut app, pane, ids) = app_with_blocks();
    let count = finished(&app);
    // On: the pointer over a block shows its header, a click on its marker opens its menu.
    let _ = app.update(Message::View(pane, ViewEvent::BlockHover(Some(ids[1]))));
    assert_eq!(app.focused().blocks.hover, Some(ids[1]));
    block_menu(&mut app, pane, ids[1]);
    assert!(app.w.menu.as_ref().is_some_and(|menu| menu.block.is_some()));
    assert_eq!(app.focused().blocks.selected, Some(ids[1]));

    // Off: hover and selection let go, the menu closes.
    let _ = app.switch_module("blocks", false);
    assert_eq!(app.focused().blocks.hover, None);
    assert_eq!(app.focused().blocks.selected, None);
    assert!(app.w.menu.is_none());
    // The blocks themselves stay.
    assert_eq!(finished(&app), count);
    // Nothing is hovered or opened by the pointer any more.
    let _ = app.update(Message::View(pane, ViewEvent::BlockHover(Some(ids[1]))));
    assert_eq!(app.focused().blocks.hover, None);
    block_menu(&mut app, pane, ids[1]);
    assert!(app.w.menu.is_none());
    assert_eq!(app.focused().blocks.selected, None);
    // A button of a header that was drawn before does nothing either.
    let task = app.update(Message::BlockHeader {
        pane,
        block: ids[1],
        op: super::header::Op::Block(menu::BlockOp::CopyCommand),
    });
    assert_eq!(task.units(), 0);
    assert!(app.w.menu.is_none());
    let task = app.update(Message::Menu(menu::Message::Block(
        menu::BlockOp::CopyOutput,
        menu::BlockRef {
            pane,
            block: ids[1],
        },
    )));
    assert_eq!(task.units(), 0);
    // The context menu over a block has none of its entries.
    let _ = app.update(Message::View(
        pane,
        ViewEvent::ContextMenu {
            position: Point::new(10.0, 20.0),
            block: Some(ids[1]),
        },
    ));
    if let Some(state) = app.w.menu.take() {
        let rows = menu_rows(&app, &state);
        assert!(!rows.iter().any(is_block_entry), "{rows:?}");
    }

    // On again: the same pointer opens the menu again.
    let _ = app.switch_module("blocks", true);
    let _ = app.update(Message::View(pane, ViewEvent::BlockHover(Some(ids[1]))));
    assert_eq!(app.focused().blocks.hover, Some(ids[1]));
    block_menu(&mut app, pane, ids[1]);
    assert!(app.w.menu.is_some());
}

#[test]
fn the_entries_for_a_block_in_the_context_menu_follow_the_module() {
    let (mut app, pane, ids) = app_with_blocks();
    let open = |app: &mut App| {
        let _ = app.update(Message::View(
            pane,
            ViewEvent::ContextMenu {
                position: Point::new(10.0, 20.0),
                block: Some(ids[1]),
            },
        ));
        app.w.menu.take().expect("the menu opens")
    };
    let state = open(&mut app);
    assert!(
        menu_rows(&app, &state)
            .iter()
            .any(|row| matches!(row, menu::Message::Block(menu::BlockOp::CopyCommand, _))),
        "the block's entries are there"
    );
    let _ = app.switch_module("blocks", false);
    let state = open(&mut app);
    assert!(
        !menu_rows(&app, &state).iter().any(is_block_entry),
        "gone with the module"
    );
}

#[test]
fn the_detection_of_blocks_and_the_jumps_between_prompts_work_while_it_is_off() {
    let (mut app, pane, _) = app_with_blocks();
    let count = finished(&app);
    let _ = app.switch_module("blocks", false);
    // More output makes more blocks: the data layer belongs to the core.
    let mut text = blocks::tests::command_output("c", "out\r\n", 0);
    text.push_str("\x1b]133;A\x07$ \x1b]133;B\x07");
    blocks::tests::feed_session(&app.focused().session, &text);
    let _ = app.update(Message::Term(pane, crate::TermEvent::Wakeup));
    assert_eq!(finished(&app), count + 1);
    // The jump between prompts still selects (the bar shows, the header does not).
    let _ = app.run_action(crate::keymap::Action::PrevFailedPrompt);
    assert!(app.focused().blocks.selected.is_some());
}

#[test]
fn the_texts_are_in_german_and_english() {
    let _reset = ResetLanguage;
    let (mut app, _, _) = app_with_blocks();
    assert_eq!(
        app.keymap.title_of("blocks.copy-output"),
        "Command block: copy output"
    );
    i18n::set_language(Lang::De);
    assert_eq!(
        app.keymap.title_of("blocks.copy-output"),
        "Befehlsblock: Ausgabe kopieren"
    );
    assert_eq!(
        app.keymap.title_of("blocks.ask-ai"),
        "Befehlsblock: KI fragen"
    );
    assert_eq!(
        crate::modules::mt("blocks", "header-copy-command"),
        "Befehl kopieren"
    );
    assert_eq!(
        crate::modules::mt("blocks", "rerun-clear-line"),
        "Leere zuerst die Befehlszeile."
    );
    // The palette offers the German title.
    let entries = crate::palette_entries::build(&app.palette_snapshot());
    let entry = entries
        .iter()
        .find(|entry| entry.id == "cmd:blocks.copy-command")
        .expect("offered");
    assert_eq!(entry.title, "Befehlsblock: Befehl kopieren");
    let _ = app.switch_module("blocks", false);
}

/// The start time at a command block is shown by this module: off, the row of the setting is
/// gone and the times must be gone too (the feature must not run without a way to switch it).
#[test]
fn the_start_times_follow_the_module_with_their_setting() {
    let mut app = crate::test_env::app();
    assert!(app.block_stamps().is_none(), "off by default");
    app.settings.extras.block_timestamps = true;
    assert!(app.block_stamps().is_some());
    let _ = app.switch_module("blocks", false);
    assert!(app.block_stamps().is_none());
    assert!(app.settings.extras.block_timestamps, "the setting stays");
    let _ = app.switch_module("blocks", true);
    assert!(app.block_stamps().is_some());
}
