// SPDX-License-Identifier: GPL-3.0-or-later
//! Many command blocks in the largest scrollback (100 000 lines): tens of thousands of commands with their
//! OSC 133 marks per round, so the oldest blocks leave the history while new ones come.
//! Afterwards the blocks must still sit on their prompts, the jumps between prompts and
//! failed commands must stay quick, frames are drawn with a hovered and a selected block
//! (its header laid out over the terminal), and an old block's output is copied and saved.

use std::time::{Duration, Instant};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};

use super::{Harness, Spec};
use crate::blocks::{self, BlockId, State};
use crate::keymap::Action;
use crate::view::ViewEvent;
use crate::{config, menu, Message};

pub(crate) const SPEC: Spec = Spec {
    name: "many_blocks",
    rounds: 4,
    budget: Duration::from_secs(120),
    hwm_cap_mib: 1024,
    heap_noise_mib: 0,
    settings,
};

/// Commands per round (before `PATINA_STRESS_SCALE`).
const COMMANDS: usize = 60_000;

/// The largest scrollback; a scaled run gets a smaller one, so that its first round fills
/// it too (a round writes about four lines per command) and the growth rule holds.
fn settings() -> config::Settings {
    let mut settings = super::settings();
    let lines = (COMMANDS as f64 * super::scale() * 2.0) as u32;
    settings.terminal.scrollback_lines = lines.clamp(1000, config::MAX_SCROLLBACK_LINES);
    settings
}

/// Lines of output of command `i` (0 to 6).
fn output_lines(i: usize) -> usize {
    i % 7
}

pub(crate) fn round(h: &mut Harness, index: usize) -> Result<(), String> {
    let pane = h.focused();
    let commands = h.n(COMMANDS);
    let path = h.payload("blocks", || {
        let mut out = Vec::new();
        for i in 0..commands {
            out.extend_from_slice(
                format!("\x1b]133;A\x07$ \x1b]133;B\x07cmd{i}\r\n\x1b]133;C\x07").as_bytes(),
            );
            for line in 0..output_lines(i) {
                out.extend_from_slice(format!("out {i}.{line}\r\n").as_bytes());
            }
            let exit = u8::from(i % 5 == 0);
            out.extend_from_slice(format!("\x1b]133;D;{exit}\x07").as_bytes());
        }
        out
    });
    h.run_with(pane, &format!("cat '{}'", path.display()), false)?;

    // The blocks grew with the scrollback and went with it.
    let (count, history, sample) = {
        let session = &h.pane(pane).ok_or("the pane is gone")?.session;
        let term = session.term.lock();
        let mut list = blocks::lock(session.blocks());
        list.sync(&term);
        list.check()?;
        let history = term.history_size();
        let all: Vec<_> = list
            .iter()
            .map(|block| (block.id, block.prompt_line))
            .collect();
        // 200 blocks spread over all: their prompt row starts with the prompt.
        let step = (all.len() / 200).max(1);
        let grid = term.grid();
        let top = i64::from(grid.topmost_line().0);
        for (index, (id, line)) in all.iter().enumerate().step_by(step) {
            let row = list.grid_line(*line);
            // The oldest block stays while some of its output is still in the history.
            if row < top && index == 0 {
                continue;
            }
            if row < top {
                return Err(format!("block {id} lies above the history ({row} < {top})"));
            }
            let first = grid[Line(row as i32)][Column(0)].c;
            if first != '$' {
                return Err(format!("block {id}: its prompt row starts with {first:?}"));
            }
        }
        let sample = all
            .iter()
            .find(|(id, _)| {
                list.get(*id).is_some_and(|block| {
                    block.state() == State::Finished
                        && block
                            .output_start
                            .zip(block.output_end)
                            .is_some_and(|(start, end)| start < end)
                })
            })
            .map(|(id, _)| *id);
        (all.len(), history, sample)
    };
    let screen = h
        .pane(pane)
        .ok_or("the pane is gone")?
        .session
        .term
        .lock()
        .screen_lines();
    if count > history + screen + 1 {
        return Err(format!("{count} blocks for {history} + {screen} lines"));
    }
    // About four lines per command: the history holds a fifth of them at the least.
    let expected = commands.min(h.app.settings.terminal.scrollback_lines as usize / 5);
    if count < expected {
        return Err(format!("only {count} blocks, {expected} expected"));
    }
    h.note("blocks", count.into());

    // The jumps between prompts and to failed commands.
    let started = Instant::now();
    for _ in 0..250 {
        h.action(Action::PrevPrompt);
    }
    for _ in 0..250 {
        h.action(Action::NextPrompt);
    }
    for step in 0..200 {
        let action = if step < 150 {
            Action::PrevFailedPrompt
        } else {
            Action::NextFailedPrompt
        };
        h.action(action);
        let selected = h.pane(pane).ok_or("the pane is gone")?.blocks.selected;
        let failed = selected.is_some_and(|id| failed(h, pane, id));
        if !failed {
            return Err(format!(
                "jump {step} to a failed command selected {selected:?}"
            ));
        }
    }
    let jumps = started.elapsed();
    h.note("jumps_ms", (jumps.as_millis() as u64).into());
    if jumps > Duration::from_secs(10) {
        return Err(format!("700 jumps took {jumps:?}"));
    }

    // Frames with the header of the hovered block and of the selected one.
    let Some(old) = sample else {
        return Err("no finished block with output".into());
    };
    let _ = h
        .app
        .update(Message::View(pane, ViewEvent::BlockHover(Some(old))));
    h.idle(Duration::from_millis(100))?;
    let _ = h
        .app
        .update(Message::View(pane, ViewEvent::BlockHover(None)));
    h.idle(Duration::from_millis(100))?;

    // The oldest block with output: it is copied and saved (into the temporary folder).
    let target = menu::BlockRef { pane, block: old };
    let _ = h.app.update(Message::Menu(menu::Message::Block(
        menu::BlockOp::CopyOutput,
        target,
    )));
    // (`HOME` is the scenario's temporary folder, see `Harness::new`.)
    let home = std::env::var("HOME").map_err(|_| "no HOME")?;
    h.app.settings.recording.folder = format!("{home}/saved-output");
    let (folder, name, text, _cut) = h
        .app
        .output_save(target)
        .ok_or("nothing to save of the oldest block")?;
    let saved = crate::modules::blocks::app::write_output(&folder, &name, &text)?;
    let written = std::fs::read_to_string(&saved).map_err(|err| err.to_string())?;
    if written.trim_end() != text {
        return Err("the saved output differs".into());
    }
    let _ = std::fs::remove_file(&saved);
    if index == 0 {
        h.note("saved_bytes", text.len().into());
    }
    // Everything is taken in before the round ends.
    h.idle(Duration::from_millis(200))
}

/// Whether block `id` of `pane` failed.
fn failed(h: &Harness, pane: crate::session::PaneId, id: BlockId) -> bool {
    h.pane(pane).is_some_and(|pane| {
        blocks::lock(pane.session.blocks())
            .get(id)
            .is_some_and(blocks::Block::failed)
    })
}
