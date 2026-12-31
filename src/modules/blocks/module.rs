// SPDX-License-Identifier: GPL-3.0-or-later
//! The manifest of the `blocks` module: the commands on a command block, and what happens when
//! it goes off.
//!
//! Switched off, the module has no command or palette entry, the header of a block (its buttons)
//! no longer shows, the block menu and the entries for a block in the context menu are gone, the
//! block settings section is gone, and nothing acts on a block (the exit marker still shows, a
//! click on it opens nothing). The detection of blocks (the shell integration marks, the guessed
//! blocks) is core and stays: the done notices, the jump between prompts, the evidence log and the
//! SOC tools read the blocks too. What the module keeps is only what it shows and does.
//!
//! A command's `when` is where it runs; where the palette used to offer a command in a narrower
//! place than it runs, the command now runs only there too.

use iced::Task;
use patina_docks::Contributions;

use super::ID;
use crate::menu::BlockOp;
use crate::modules::{command, Builtin};
use crate::{App, Message};

pub(crate) const MODULE: Builtin = Builtin {
    id: ID,
    needs: &[],
    default_on: true,
    en: include_str!("locales/en.ftl"),
    de: include_str!("locales/de.ftl"),
    contributes,
    on_enable: |app| app.clear_pane_caches(),
    on_disable,
    run,
};

/// The commands: id, where it runs, the right it needs.
const COMMANDS: &[(&str, &str, &str)] = &[
    ("blocks.copy-output", "pane.block", "commands.invoke"),
    ("blocks.copy-command", "pane.block", "commands.invoke"),
    (
        "blocks.copy-block",
        "pane.block && setting.copy_whole_block",
        "commands.invoke",
    ),
    ("blocks.copy-markdown", "pane.block", "commands.invoke"),
    ("blocks.copy-evidence", "pane.block", "commands.invoke"),
    ("blocks.add-to-case", "pane.block", "commands.invoke"),
    ("blocks.save-output", "pane.block", "commands.invoke"),
    ("blocks.select-output", "pane.block", "commands.invoke"),
    ("blocks.open-table", "pane.block_table", "commands.invoke"),
    ("blocks.mark-compare", "pane.block", "commands.invoke"),
    ("blocks.compare-marked", "pane.block", "commands.invoke"),
    // It types the command into the pane's input line, as a paste does.
    ("blocks.run-again", "pane.block_rerun", "pane.send"),
    ("blocks.create-rule", "pane.block", "commands.invoke"),
    // Asks the AI gate: it goes with the `ai` module.
    (
        "blocks.ask-ai",
        "pane.block && module.ai.enabled",
        "ai.chat",
    ),
];

fn contributes() -> Contributions {
    Contributions {
        commands: COMMANDS
            .iter()
            .map(|(id, when, right)| command(ID, id, right, when, false))
            .collect(),
        ..Contributions::default()
    }
}

fn run(app: &mut App, id: &str) -> Option<Task<Message>> {
    let op = match id {
        "blocks.copy-output" => BlockOp::CopyOutput,
        "blocks.copy-command" => BlockOp::CopyCommand,
        "blocks.copy-block" => BlockOp::CopyBlock,
        "blocks.copy-markdown" => BlockOp::CopyMarkdown,
        "blocks.copy-evidence" => BlockOp::CopyEvidence,
        "blocks.add-to-case" => BlockOp::AddToCase,
        "blocks.save-output" => BlockOp::SaveOutput,
        "blocks.select-output" => BlockOp::SelectOutput,
        "blocks.open-table" => BlockOp::OpenTable,
        "blocks.mark-compare" => BlockOp::MarkCompare,
        "blocks.compare-marked" => BlockOp::CompareMarked,
        "blocks.run-again" => BlockOp::RunAgain,
        "blocks.create-rule" => BlockOp::CreateRule,
        "blocks.ask-ai" => BlockOp::AskAi,
        _ => return None,
    };
    Some(app.palette_block_action(op))
}

/// Switched off: the hovered and the selected block let go (their header and bar go), and a menu
/// that was opened on a block closes.
fn on_disable(app: &mut App) {
    app.blocks_let_go();
}
