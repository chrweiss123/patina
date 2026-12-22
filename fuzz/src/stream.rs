// SPDX-License-Identifier: GPL-3.0-or-later
//! Program output on its way from the PTY into a pane, as Patina runs it: the tap with
//! the OSC 133 scanner (`tap.rs`, `osc133.rs`), the terminal core's parser and terminal
//! with Patina's configuration and event listener (`session.rs`: OSC 52 off), the
//! command blocks (`blocks.rs`), and what the GUI does with the events and the grid
//! afterwards (titles, colour and size answers, finished commands, OSC 8 links, the
//! prompt's `user@host` and its colour, also through a resize).
//!
//! The event loop of the core is replaced by a copy of its read/parse cycle (the same
//! as in the tests of `tap.rs`), so everything runs on one thread and the input alone
//! decides what happens.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::{self, Read};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use alacritty_terminal::event::Event;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::Term;
use alacritty_terminal::vte::ansi::{Processor, Rgb, StdSyncHandler};
use iced::futures::channel::mpsc::{self, UnboundedReceiver};

use crate::blocks;
use crate::hyperlinks;
use crate::links;
use crate::osc133::Mark;
use crate::session::{self, GridSize, Listener, PaneId, Session, TermOptions};
use crate::tap::{Sink, TapReader};

/// What the event loop offers per read. The core uses 1 MiB; the tap works with any
/// constant size, and a small one keeps the runs fast.
const BUFFER: usize = 4096;
/// History of the terminal here (the default is far larger; the logic is the same).
const SCROLLBACK: usize = 200;
/// More passes than this for one input mean the loop does not come to an end.
const MAX_PASSES: usize = 100_000;
/// Longest title the GUI keeps (`MAX_TITLE_CHARS` in `session.rs`).
const MAX_TITLE_CHARS: usize = 128;

/// State shared by the harness and its sink.
struct World {
    term: Arc<FairMutex<Term<Listener>>>,
    blocks: blocks::Shared,
    /// The PTY: the pieces it still delivers, one per read.
    pipe: RefCell<VecDeque<Vec<u8>>>,
    /// The loop holds the terminal (a mark must not be recorded then).
    held: Cell<bool>,
    /// Another pass was asked for.
    wake: Cell<bool>,
    /// Everything the parser got, in order.
    parsed: RefCell<Vec<u8>>,
}

/// The PTY of the harness: delivers the queued pieces one per read, then "would block".
struct Pipe(Rc<World>);

impl Read for Pipe {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut pipe = self.0.pipe.borrow_mut();
        let Some(piece) = pipe.front_mut() else {
            return Err(io::ErrorKind::WouldBlock.into());
        };
        let n = piece.len().min(buf.len());
        buf[..n].copy_from_slice(&piece[..n]);
        piece.drain(..n);
        if piece.is_empty() {
            pipe.pop_front();
        }
        Ok(n)
    }
}

/// Does what `tap::PtySink` does, without the wake-up socket.
struct FuzzSink(Rc<World>);

impl Sink for FuzzSink {
    fn resolve(&mut self, mark: Mark, at: Instant) {
        // With the real event loop this would wait for the lock forever.
        assert!(
            !self.0.held.get(),
            "a mark is recorded while the event loop holds the terminal"
        );
        let term = self.0.term.lock_unfair();
        // A panic in there is caught in the program (blocks are switched off for the pane);
        // under the fuzzer it aborts and is reported, which is what we want to see.
        blocks::record_guarded(&self.0.blocks, &term, mark, at);
    }

    fn request_pass(&mut self) {
        self.0.wake.set(true);
    }

    fn pass_started(&mut self) {
        self.0.wake.set(false);
    }

    fn try_resolve(&mut self, mark: Mark, at: Instant) -> bool {
        let Some(term) = self.0.term.try_lock_unfair() else {
            return false;
        };
        blocks::record_guarded(&self.0.blocks, &term, mark, at);
        true
    }

    fn wait_for_terminal(&mut self) {}
}

/// One pass of the core's event loop over the reader (`EventLoop::pty_read`): read, take the
/// terminal lock on the first data (after `busy` failed attempts), parse, read again until
/// the reader would block.
fn pass(
    reader: &mut TapReader<Pipe, FuzzSink>,
    world: &World,
    parser: &mut Processor<StdSyncHandler>,
    buf: &mut [u8],
    busy: usize,
) {
    let mut unprocessed = 0;
    let mut guard = None;
    let mut failures = 0;
    loop {
        match reader.read(&mut buf[unprocessed..]) {
            Ok(0) if unprocessed == 0 => break,
            Ok(got) => unprocessed += got,
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                if unprocessed == 0 {
                    break;
                }
            }
            Err(err) => panic!("the tap reported an error: {err}"),
        }
        if guard.is_none() {
            if failures < busy {
                failures += 1;
                continue;
            }
            world.held.set(true);
            guard = Some(world.term.lock_unfair());
        }
        let term = guard.as_mut().expect("held");
        parser.advance(&mut **term, &buf[..unprocessed]);
        world
            .parsed
            .borrow_mut()
            .extend_from_slice(&buf[..unprocessed]);
        unprocessed = 0;
    }
    drop(guard);
    world.held.set(false);
}

/// What the GUI does with the events of a pane (`Message::Term` in `main.rs`), minus drawing.
fn handle_events(rx: &mut UnboundedReceiver<(PaneId, Event)>, session: &Session) {
    while let Ok((_, event)) = rx.try_recv() {
        match event {
            // The listener drops these and OSC 52 is off in the core: none may arrive.
            Event::ClipboardStore(..) | Event::ClipboardLoad(..) => {
                panic!("a program reached the clipboard")
            }
            Event::Title(title) => {
                let title = session::sanitize_title(&title);
                assert!(
                    !title.chars().any(char::is_control),
                    "control character in a title: {title:?}"
                );
                assert!(title.chars().count() <= MAX_TITLE_CHARS, "title too long");
            }
            Event::ColorRequest(_, format) => {
                let _ = format(Rgb {
                    r: 0x12,
                    g: 0x34,
                    b: 0x56,
                });
            }
            Event::TextAreaSizeRequest(format) => {
                let _ = format(session.window_size());
            }
            Event::Wakeup => {
                session.wakeup_handled();
                let _ = session.take_finished();
            }
            _ => {}
        }
    }
}

/// Input: three bytes of set-up (columns, lines, how the PTY cuts the stream and how the
/// loop behaves), then the program output.
pub fn terminal(data: &[u8]) {
    let [columns, lines, shape, stream @ ..] = data else {
        return;
    };
    // Not below Patina's smallest grid (`MIN_COLUMNS`, `MIN_LINES` in `main.rs`: 2 x 1).
    let size = GridSize {
        columns: 2 + usize::from(columns % 119),
        lines: 1 + usize::from(lines % 40),
    };
    // 1..=253 bytes per read of the PTY.
    let piece = 1 + usize::from(shape & 0x3f) * 4;
    // The terminal is busy at the first attempt to lock it in a pass.
    let busy = usize::from(shape & 0x40 != 0);
    // The child has ended: one last pass must bring everything.
    let exited = shape & 0x80 != 0;

    let (tx, mut rx) = mpsc::unbounded();
    let options = TermOptions {
        scrollback_lines: SCROLLBACK,
        ..TermOptions::default()
    };
    let mut session = Session::idle(1, size, (8, 16), tx, options);
    blocks::lock(session.blocks()).set_scrollback(SCROLLBACK);

    let world = Rc::new(World {
        term: session.term.clone(),
        blocks: session.blocks().clone(),
        pipe: RefCell::new(stream.chunks(piece).map(<[u8]>::to_vec).collect()),
        held: Cell::new(false),
        wake: Cell::new(false),
        parsed: RefCell::new(Vec::with_capacity(stream.len())),
    });
    let mut reader = TapReader::new(Pipe(world.clone()), FuzzSink(world.clone()));
    if exited {
        reader.finish();
    }
    let mut parser: Processor<StdSyncHandler> = Processor::new();
    let mut buf = vec![0u8; BUFFER];

    let mut passes = 0;
    while !world.pipe.borrow().is_empty() || world.wake.get() {
        assert!(
            !exited || passes == 0,
            "the last pass of an ended child left data behind"
        );
        assert!(
            passes < MAX_PASSES,
            "the event loop does not come to an end"
        );
        pass(&mut reader, &world, &mut parser, &mut buf, busy);
        handle_events(&mut rx, &session);
        passes += 1;
    }
    assert!(
        *world.parsed.borrow() == stream,
        "the terminal did not get the stream unchanged"
    );

    // The prompt's user@host, as the app reads it after output and colours it.
    let mut prompt = crate::userhost::Tracker::default();
    let _ = prompt.refresh(&*session.term.lock(), session.blocks());
    check_tints(&prompt, &*session.term.lock(), size);

    // What drawing and hovering look at.
    let ids = {
        let term = session.term.lock();
        let mut blocks = blocks::lock(session.blocks());
        let _ = blocks.plan_for(&*term);
        // The finished blocks on screen, found the way the context menu finds them (`view.rs`).
        let top = blocks.viewport_top(&*term);
        let mut ids: Vec<blocks::BlockId> = (0..size.lines as i64)
            .filter_map(|row| blocks.finished_block_at(top + row).map(|block| block.id))
            .collect();
        ids.dedup();
        drop(blocks);
        for line in 0..size.lines as i32 {
            for col in 0..size.columns {
                if hyperlinks::has_link(&*term, line, col) {
                    if let Some(span) = hyperlinks::span_at(&*term, line, col) {
                        crate::input::check_link(&span.text, &span.link.url);
                        crate::input::check_link(&span.word, &span.link.url);
                        let verdict =
                            hyperlinks::decide_in_word(&span.text, &span.word, &span.link.url);
                        if verdict == hyperlinks::Verdict::Open {
                            assert_eq!(
                                hyperlinks::decide(&span.word, &span.link.url),
                                hyperlinks::Verdict::Open,
                                "the word claims another host: {span:?}"
                            );
                        }
                        let _ = hyperlinks::pill_text(&span.link.url, 60);
                    }
                }
            }
            if let Some(link) = links::link_at(&*term, line, 0) {
                crate::input::check_link(&link.url, &link.url);
            }
        }
        ids
    };
    for id in ids {
        let _ = session.block_command(id);
        let _ = session.block_output(id, 64 * 1024);
    }
    session.select_all();
    let _ = session.selection_text();

    // A resize to another width, looked at right before and after as the app does it
    // (`resize_grid` in `main.rs`): the prompt's name is found again in the rewrapped rows.
    let other = GridSize {
        columns: 2 + (size.columns + usize::from(*lines)) % 119,
        lines: size.lines,
    };
    let blocks = session.blocks().clone();
    session.resize_watched(other, (8, 16), |term, resized| {
        let _ = if resized {
            prompt.refresh(term, &blocks)
        } else {
            prompt.before_resize(term, &blocks)
        };
    });
    check_tints(&prompt, &*session.term.lock(), other);
}

/// The coloured names of the prompts lie inside the grid.
fn check_tints<T>(prompt: &crate::userhost::Tracker, term: &Term<T>, size: GridSize) {
    for tint in prompt.tints(term, "-live-", false) {
        assert!(
            tint.row < size.lines && tint.first < tint.last && tint.last <= size.columns,
            "a coloured name outside the grid: {tint:?}"
        );
    }
}
