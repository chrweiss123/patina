// SPDX-License-Identifier: GPL-3.0-or-later
//! The `user@host` of a shell prompt: found in the prompt's text, drawn there in a bold
//! accent colour and shown in the pane's header row.
//!
//! # Where it comes from
//! Only from the text of a prompt as it stands in the terminal grid, never from an escape
//! sequence and never from anything else on the screen:
//! * With the shell integration (OSC 133, see `blocks.rs`) the newest prompt's rows are known
//!   exactly (from its start up to where the command is typed). A `user@host` in them counts,
//!   but only while the cursor still waits at the prompt's end: output can send these marks
//!   too, and a prompt it made up must not win over the real one at the cursor.
//! * Without it (an ssh or tsh session, `sudo -i`, `su`) only the row the cursor is on is
//!   looked at, only the text left of the cursor, and only when it has the shape of a
//!   prompt that ends right at the cursor: `[user@host dir]$ `, `user@host:dir$ `,
//!   `user@host dir # `, with `$`, `#`, `%` or `>` and an optional space. Output above the
//!   cursor and text in the middle of a line never match, and neither does a row with a
//!   second `@` (output left at the start of the row without a newline), nor a row that
//!   continues a soft-wrapped line (a prompt starts a line).
//! * Text that already stood left of the cursor at the previous look and was no prompt then
//!   is output left there (`chris@laptop:~` before a bare `$ `): no prompt on that row
//!   counts while it stays. This is best effort, it depends on when the app looks (after
//!   each wake-up from the terminal): output and a bare prompt that arrive between two
//!   looks (often over ssh, where both come in one packet) read like one prompt
//!   (`chris@laptop:~$ `) and count; a real prompt written in two parts with a look in
//!   between counts only from its next one. Only the shell integration's marks tell
//!   prompt and output apart for sure. The label is a hint.
//!
//! A resize to another width rewraps the rows and drops the marks (see `blocks.rs`). The
//! app looks at the prompt right before and right after it, without output in between
//! ([`Tracker::before_resize`]): the `user@host` the label showed is found again where it
//! stood in the rewrapped lines (only that one, so a resize cannot bring a new name).
//!
//! The newest prompt decides what the pane shows (so `ssh`, `sudo -i`, `su` and their `exit`
//! are followed). With the shell integration a prompt without a `user@host` clears the
//! label. Once the command of the label's prompt runs (or, without marks, once the cursor
//! has left the prompt's line and no prompt is recognised), the label may no longer be true:
//! it is *stale*, and a label that would be verdigris is drawn grey instead (copper and red
//! stay, they warn).
//!
//! # What it can do
//! Nothing but colour: the text in bold verdigris (copper for root, red for a live host or
//! any prompt in a pane opened as a live host, each made lighter or darker where needed to
//! hold 4.5:1 on the terminal's background) and a label in the header row. A program can
//! set the terminal's background (OSC 11), also to a mid grey on which no colour holds
//! 4.5:1: the names are then near black or white, a live host's stays red but faint (see
//! [`text_color`]). The label in the header row keeps the theme's colours, it is the
//! reliable sign. It
//! never triggers an action, a connection or a command; a click on the label only copies its
//! host name to the clipboard (`hostcopy_app.rs`). It never decides about the confirmation before dangerous commands (that follows the host a pane
//! was opened for, see `guard.rs`). A program can print a prompt-like line, so the label is
//! a hint about the shell, not a proof. User and host must pass the same strict checks as
//! the names Patina would connect to (`hosts::validate_user`, `hosts::validate_host`) and
//! are limited in length.
//!
//! One more reader: without the shell integration, a new prompt after Enter tells the done
//! notice that the command ended (`Tracker::prompt_count`, see `done_notice.rs`). A program
//! that prints a prompt-like line can at most end that early: the notice is Patina's own text,
//! its duration measured by Patina.

use std::collections::VecDeque;

use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::Rgb;

use crate::blocks::{self, BlockId, OpenPrompt};
use crate::colors;
use crate::search::{prefix_hash, row_id, wraps};
use crate::theme::{PillKind, Tokens};

/// Longest text left of the cursor that is looked at; a longer one is no prompt.
pub const MAX_LINE_CHARS: usize = 512;

/// Longest user name that is shown.
pub const MAX_USER_CHARS: usize = 32;

/// Longest host name that is shown.
pub const MAX_HOST_CHARS: usize = 128;

/// Longest label in the header row (longer ones are shortened in the middle).
pub const MAX_LABEL_CHARS: usize = 64;

/// Longest prefix in parentheses before the prompt (`(venv) `, `(base) `).
const MAX_PREFIX_CHARS: usize = 32;

/// Longest directory part of a prompt.
const MAX_DIR_CHARS: usize = 256;

/// How far into a row of a marked prompt a `user@host` is looked for.
const MAX_MARKED_CHARS: usize = 160;

/// Rows of a marked prompt that are looked at (from its first row).
const MAX_PROMPT_ROWS: i32 = 4;

/// Rows above the cursor a resize looks through for the label's `user@host` (a long
/// command typed after the prompt wraps onto more rows).
const MAX_KEPT_ROWS: i32 = 64;

/// Prompts remembered per pane for their colour; older ones lose it.
const MAX_SPANS: usize = 64;

/// The characters a prompt ends with.
const PROMPT_CHARS: [char; 4] = ['$', '#', '%', '>'];

/// Who the shell runs as, and where, as its prompt says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub user: String,
    pub host: String,
    /// The user is `root`, or the prompt ends with `#` (the shells' sign for uid 0).
    pub root: bool,
}

impl Identity {
    /// `user@host` for the header row: plain text, at most [`MAX_LABEL_CHARS`] characters.
    pub fn label(&self) -> String {
        let label = crate::cleantext::one_line(&format!("{}@{}", self.user, self.host));
        crate::urlhost::truncate_middle(&label, MAX_LABEL_CHARS)
    }
}

/// The colour of a `user@host`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Verdigris.
    Normal,
    /// Copper: root.
    Root,
    /// Red: a live host (wins over root).
    Live,
}

/// The tone for `identity`; `live_pattern` as in the settings (see `guard::is_live`, matched
/// against the host name as the prompt shows it, often the short one). In a pane opened as
/// a live host (`live_pane`, its LIVE mark) every prompt is at least live, whatever it says.
pub fn tone(identity: &Identity, live_pattern: &str, live_pane: bool) -> Tone {
    if live_pane || crate::guard::is_live(&identity.host, live_pattern) {
        Tone::Live
    } else if identity.root {
        Tone::Root
    } else {
        Tone::Normal
    }
}

/// The pill colours of a tone (the label in the header row).
pub fn pill_kind(tone: Tone) -> PillKind {
    match tone {
        Tone::Normal => PillKind::Verdigris,
        Tone::Root => PillKind::Copper,
        Tone::Live => PillKind::Live,
    }
}

/// The least contrast of a prompt's `user@host` on the terminal's background (WCAG AA).
pub const MIN_CONTRAST: f32 = 4.5;

/// The text colour of a tone's `user@host` in the prompt: the accent text colour of the
/// interface scheme (`tokens`), grey while `muted` (see [`Tint`]), made lighter or darker
/// until it holds [`MIN_CONTRAST`] on the `background` it is drawn on (a pane may draw with
/// another scheme than the window, and a program may set its own background).
///
/// On a background near mid grey (a program can set one with OSC 11) no colour holds that
/// contrast and keeps its hue: every accent ends near black or white. A live host's red is
/// then made readable on the scheme's own background (`scheme_background`) instead, so it
/// stays red and never looks like any other host's name.
pub fn text_color(
    tone: Tone,
    muted: bool,
    tokens: &Tokens,
    background: Rgb,
    scheme_background: Rgb,
) -> Rgb {
    let accent = match tone {
        Tone::Normal if muted => tokens.text_tertiary,
        Tone::Normal => tokens.verdigris_text,
        Tone::Root => tokens.copper_text_strong,
        Tone::Live => tokens.live_text,
    };
    let readable = colors::readable_on(accent, background, MIN_CONTRAST);
    // Mixed more than 60 % of the way to black or white, the hue is gone.
    if tone == Tone::Live && chroma(readable) * 5 < chroma(colors::from_iced(accent)) * 2 {
        colors::readable_on(accent, scheme_background, MIN_CONTRAST)
    } else {
        readable
    }
}

/// How far a colour is from grey (0: grey, 255: a pure hue).
fn chroma(color: Rgb) -> u16 {
    let max = color.r.max(color.g).max(color.b);
    let min = color.r.min(color.g).min(color.b);
    u16::from(max - min)
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

/// A `user@host` in a text: what it says and where it is (character indices, `end`
/// exclusive; `chars[start..end]` is exactly `user@host`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub identity: Identity,
    pub start: usize,
    pub end: usize,
}

/// The characters of user and host names (see `hosts::validate_user`, `hosts::validate_host`).
fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')
}

/// `user@host` starting at `at`: the identity (not yet root) and the index after the host.
/// Both parts must pass the checks for names Patina would connect to.
fn user_at_host(chars: &[char], at: usize) -> Option<(Identity, usize)> {
    let user_len = chars[at..].iter().take_while(|c| is_name_char(**c)).count();
    let at_sign = at + user_len;
    if user_len == 0 || user_len > MAX_USER_CHARS || chars.get(at_sign) != Some(&'@') {
        return None;
    }
    let host_start = at_sign + 1;
    let host_len = chars[host_start..]
        .iter()
        .take_while(|c| is_name_char(**c))
        .count();
    if host_len == 0 || host_len > MAX_HOST_CHARS {
        return None;
    }
    let user: String = chars[at..at_sign].iter().collect();
    let host: String = chars[host_start..host_start + host_len].iter().collect();
    if !crate::hosts::validate_user(&user) || !crate::hosts::validate_host(&host) {
        return None;
    }
    let root = user == "root";
    Some((Identity { user, host, root }, host_start + host_len))
}

/// Whether `dir` can be the directory part of a prompt: not too long, no control
/// characters, no brackets, no prompt character (text typed after a prompt always has one
/// before it) and no `@`: a second `user@host` means that the first one is output left at
/// the start of the row (no newline), and the real prompt follows it.
fn plain_dir(dir: &[char]) -> bool {
    dir.len() <= MAX_DIR_CHARS
        && dir.iter().all(|c| {
            !crate::cleantext::is_hidden(*c)
                && !PROMPT_CHARS.contains(c)
                && !matches!(c, '[' | ']' | '@')
        })
}

/// What may follow the host inside a prompt (`body` from the host's end): nothing, `:dir`
/// (the directory starts with `~` or `/`, or is empty) or ` dir`.
fn prompt_rest(rest: &[char]) -> bool {
    match rest.split_first() {
        None => true,
        Some((':', dir)) => matches!(dir.first(), None | Some('~' | '/')) && plain_dir(dir),
        Some((' ', dir)) => !dir.is_empty() && dir[0] != ' ' && plain_dir(dir),
        _ => false,
    }
}

/// The `user@host` of a prompt that ends `line`, the text left of the cursor.
///
/// The line must end with a prompt character (`$`, `#`, `%`, `>`) and at most one space,
/// and begin with the prompt (after at most one `(prefix) `, as virtual environments put
/// there):
/// * `[user@host dir]$` (also `[user@host:dir]`, `[user@host]`, and a space before the
///   prompt character),
/// * `user@host:dir$` (the directory starts with `~` or `/`),
/// * `user@host dir$`, `user@host dir $`, `user@host$`.
///
/// The directory part has no prompt character and no `@` in it, so a line with something
/// typed after its prompt never matches, nor does one with another name before the prompt.
pub fn parse_prompt(line: &[char]) -> Option<Found> {
    if line.len() > MAX_LINE_CHARS {
        return None;
    }
    let mut end = line.len();
    if end > 0 && line[end - 1] == ' ' {
        end -= 1;
    }
    let prompt = *line.get(end.checked_sub(1)?)?;
    if !PROMPT_CHARS.contains(&prompt) {
        return None;
    }
    let mut body = &line[..end - 1];
    if body.last() == Some(&' ') {
        body = &body[..body.len() - 1];
    }
    // An optional `(prefix) `.
    let mut start = 0;
    if body.first() == Some(&'(') {
        let close = body
            .iter()
            .take(MAX_PREFIX_CHARS + 2)
            .position(|c| *c == ')')?;
        if body.get(close + 1) != Some(&' ')
            || !body[1..close]
                .iter()
                .all(|c| !crate::cleantext::is_hidden(*c) && !PROMPT_CHARS.contains(c))
        {
            return None;
        }
        start = close + 2;
    }
    let (inner, at) = if body.get(start) == Some(&'[') {
        if body.last() != Some(&']') || body.len() < start + 2 {
            return None;
        }
        let inner = &body[..body.len() - 1];
        if inner[start + 1..].iter().any(|c| matches!(c, '[' | ']')) {
            return None;
        }
        (inner, start + 1)
    } else {
        (body, start)
    };
    let (mut identity, host_end) = user_at_host(inner, at)?;
    if !prompt_rest(&inner[host_end..]) {
        return None;
    }
    identity.root |= prompt == '#';
    Some(Found {
        identity,
        start: at,
        end: host_end,
    })
}

/// The first `user@host` in a row of a prompt the shell integration marked (so the row is
/// known to be part of a prompt): it starts the row or follows a character that is no part
/// of a name (`[`, `(`, a space, a box-drawing line), and nothing that belongs to a name
/// follows it. Only the first [`MAX_MARKED_CHARS`] characters are looked at.
pub fn parse_marked(row: &[char]) -> Option<Found> {
    names(row).next()
}

/// Every `user@host` in a row as [`parse_marked`] finds the first one.
fn names(row: &[char]) -> impl Iterator<Item = Found> + '_ {
    let row = &row[..row.len().min(MAX_MARKED_CHARS)];
    (0..row.len()).filter_map(move |at| {
        let inside_name = at
            .checked_sub(1)
            .is_some_and(|before| is_name_char(row[before]) || row[before] == '@');
        if inside_name || !is_name_char(row[at]) {
            return None;
        }
        let (identity, end) = user_at_host(row, at)?;
        (row.get(end) != Some(&'@')).then_some(Found {
            identity,
            start: at,
            end,
        })
    })
}

// ---------------------------------------------------------------------------
// Following a pane's prompts
// ---------------------------------------------------------------------------

/// Where a prompt's `user@host` is, for its colour. The row is known by the address of its
/// cells, which moves along with the row while it scrolls (as the search does it), and a
/// hash of its cells up to the end of the prompt tells whether it still holds that prompt
/// (what is typed after the prompt does not count).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Span {
    row: usize,
    hash: u64,
    /// The cells the hash covers, from the first.
    cells: usize,
    /// First column of `user@host` and the column after it.
    first: usize,
    last: usize,
    identity: Identity,
}

/// A `user@host` to colour: viewport row, first column, column after the last, colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tint {
    pub row: usize,
    pub first: usize,
    pub last: usize,
    pub tone: Tone,
    /// The label's own prompt while it is stale (its command runs): grey instead of
    /// verdigris, like the label (copper and red stay).
    pub muted: bool,
}

/// Where the prompt of the label ended: the first row of the line the cursor waited on (by
/// the address of its cells; a command typed after the prompt may wrap onto more rows) and
/// the marked block it belongs to (`None`: found without the shell integration, or again
/// after a resize).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Origin {
    row: usize,
    block: Option<BlockId>,
}

/// Where the label's `user@host` stood at the look right before a resize (see
/// [`Tracker::before_resize`]), in terms a reflow keeps: lines here are logical lines (rows
/// joined by soft wraps).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Kept {
    /// Lines between the name's line and the cursor's.
    lines_up: usize,
    /// The cell of the name's line its first character was in.
    offset: usize,
    /// Cells of the prompt after the name (`:~$ `), without what is typed after it.
    tail: usize,
}

/// Text left of the cursor that was no prompt at a look: the row (by the address of its
/// cells) and a hash of its first `cells` cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Leftover {
    row: usize,
    cells: usize,
    hash: u64,
}

/// What the prompts of a pane said.
#[derive(Debug, Default)]
pub struct Tracker {
    /// What the newest prompt says (`None`: unknown, or it showed no `user@host`).
    current: Option<Identity>,
    /// Where the prompt of `current` was.
    origin: Option<Origin>,
    /// `current` may no longer be true: its command runs (see the module docs).
    stale: bool,
    /// A `user@host` was shown once: the header row stays from then on, so the terminal
    /// does not change its size each time a prompt with or without one comes.
    shown: bool,
    spans: VecDeque<Span>,
    /// The newest marked prompt that was looked at.
    seen_block: Option<BlockId>,
    /// The grid's width at the last look: a reflow to another width moves every row.
    columns: usize,
    /// The row (by the address of its cells) of the label's `user@host`.
    label_row: Option<usize>,
    /// Set by [`Tracker::before_resize`] for the very next look only.
    kept: Option<Kept>,
    /// The label's `user@host` was cut in two by the last reflow: where it stood, for the
    /// next resize while the label stays fresh.
    cut: Option<Kept>,
    /// Output left of the cursor at the last look without marks (see the module docs).
    leftover: Option<Leftover>,
    /// How many new prompts with a `user@host` were found (a look at the same prompt again
    /// does not count, nor does finding it again after a reflow): a new one after Enter means
    /// the command ended (see `done_notice.rs`).
    prompts: u64,
    /// At the last look the cursor waited at a prompt the shell integration marked.
    marked_now: bool,
}

impl Tracker {
    /// What the newest prompt says (also the snippet scope's guess at the pane's host).
    pub fn current(&self) -> Option<&Identity> {
        self.current.as_ref()
    }

    /// The label for the header row and its colour: as the tone says, but grey instead of
    /// verdigris while the label is stale (copper and red stay). `live_pattern` and
    /// `live_pane` as for [`tone`].
    pub fn header(&self, live_pattern: &str, live_pane: bool) -> Option<(String, PillKind)> {
        let identity = self.current.as_ref()?;
        let tone = tone(identity, live_pattern, live_pane);
        let kind = if self.greyed(tone) {
            PillKind::Neutral
        } else {
            pill_kind(tone)
        };
        Some((identity.label(), kind))
    }

    /// Whether the label (and its own prompt's `user@host`) is drawn grey: stale and
    /// verdigris. Copper and red stay, they warn.
    fn greyed(&self, tone: Tone) -> bool {
        self.stale && tone == Tone::Normal
    }

    /// The label is known and not stale: its prompt waits for a command.
    pub fn fresh(&self) -> bool {
        self.current.is_some() && !self.stale
    }

    /// How many new prompts with a `user@host` were found so far.
    pub fn prompt_count(&self) -> u64 {
        self.prompts
    }

    /// While a prompt with a `user@host` that the shell integration did not mark waits at the
    /// cursor: the count of prompts so far (Enter there starts a command whose end only the
    /// next such prompt shows). `None` otherwise, and inside a marked prompt (its marks report
    /// the command's end with the exit code).
    pub fn unmarked_prompt(&self) -> Option<u64> {
        (self.fresh() && !self.marked_now).then_some(self.prompts)
    }

    /// At the last look the cursor waited at a prompt the shell integration marked.
    pub fn at_marked_prompt(&self) -> bool {
        self.marked_now
    }

    /// Whether the pane keeps a header row for the label.
    pub fn header_row(&self) -> bool {
        self.shown
    }

    /// Whether any `user@host` may be coloured.
    pub fn has_tints(&self) -> bool {
        !self.spans.is_empty()
    }

    /// Forgets everything (the highlight was switched off).
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Forgets the label (an ssh connection ended, or the terminal was reset): the next look
    /// takes the newest prompt again, also a marked one it saw before. The colours of older
    /// prompts and the header row stay.
    pub fn forget_label(&mut self) {
        self.current = None;
        self.origin = None;
        self.stale = false;
        self.label_row = None;
        self.seen_block = None;
        self.leftover = None;
    }

    /// [`Tracker::forget_label`] when a connection ended: a `user@host` prompt the cursor still
    /// waits on (its output came before the shell's own prompt) is the remote one, so it does
    /// not count while it stays (as output left of the cursor, see the module docs). Only the
    /// prompt of the label counts so: the shell's own prompt often came in the same output.
    pub fn forget_remote_label<T>(&mut self, term: &Term<T>) {
        let remote = self.current.take();
        self.forget_label();
        let grid = term.grid();
        let cursor = grid.cursor.point;
        let (line, col) = (cursor.line.0, cursor.column.0);
        if (1..=MAX_LINE_CHARS).contains(&col)
            && line_start(grid, line) == line
            && remote.is_some_and(|remote| {
                parse_prompt(&row_text(grid, line, 0, col).0).is_some_and(|found| {
                    (&found.identity.user, &found.identity.host) == (&remote.user, &remote.host)
                })
            })
        {
            self.leftover = Some(Leftover {
                row: row_id(grid, line),
                cells: col,
                hash: prefix_hash(grid, line, col),
            });
        }
    }

    /// Forgets what the prompts of an earlier session said (the pane connects again: its
    /// blocks and rows are new). The header row stays, so the terminal keeps its size.
    pub fn forget_session(&mut self) {
        *self = Self {
            shown: self.shown,
            ..Self::default()
        };
    }

    /// Looks at the newest prompt after new output: the marked one while the cursor waits at
    /// its end, else the cursor's row. Returns whether the label, its colour or a coloured
    /// `user@host` changed. Lock order: the caller holds the terminal; the blocks are locked
    /// here.
    pub fn refresh<T>(&mut self, term: &Term<T>, blocks: &blocks::Shared) -> bool {
        // A reflow moves every row to new storage: a prompt found there again is no new one.
        let reflow = self.columns != 0 && term.grid().columns() != self.columns;
        let prompts = self.prompts;
        let changed = self.look(term, blocks);
        if reflow {
            self.prompts = prompts;
        }
        changed
    }

    /// One look of [`Tracker::refresh`].
    fn look<T>(&mut self, term: &Term<T>, blocks: &blocks::Shared) -> bool {
        // What the look before a resize kept counts for this look only.
        let kept = self.kept.take();
        // Nothing to see over a full-screen program.
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return false;
        }
        let grid = term.grid();
        // A reflow to another width moves every row to new storage: the colours' rows are
        // gone, and the open marked prompt is looked at again.
        let mut changed = false;
        let reflowed = grid.columns() != self.columns;
        if reflowed {
            self.columns = grid.columns();
            changed = !self.spans.is_empty();
            self.spans.clear();
            self.seen_block = None;
            self.leftover = None;
        }
        let (open, origin_state) = {
            let mut list = blocks::lock(blocks);
            let open = list.open_prompt(term);
            let origin_state = self
                .origin
                .and_then(|origin| origin.block)
                .and_then(|id| list.get(id))
                .map(blocks::Block::state);
            (open, origin_state)
        };
        let cursor = grid.cursor.point;
        let (line, col) = (cursor.line.0, cursor.column.0);
        self.marked_now = open
            .as_ref()
            .is_some_and(|open| open.last == line && open.col <= col);
        let cursor_row = row_id(grid, line);
        let start = line_start(grid, line);
        let at_cursor = Origin {
            row: row_id(grid, start),
            block: None,
        };
        // A marked prompt counts only while the cursor waits at its end (or right of it,
        // where the command is typed): one that output made up is no longer there.
        if let Some(open) = open.filter(|open| open.last == line && open.col <= col) {
            // A prompt printed after the marked one's end is the newest one.
            let (chars, cols) = row_text(grid, line, open.col, col);
            if let Some(found) = parse_prompt(&chars) {
                self.seen_block = Some(open.id);
                return self.note(grid, line, &cols, found, col, at_cursor) | changed;
            }
            if self.seen_block != Some(open.id) {
                self.seen_block = Some(open.id);
                return match marked(grid, &open) {
                    Some((name_line, cols, found, cells)) => {
                        let origin = Origin {
                            block: Some(open.id),
                            ..at_cursor
                        };
                        self.note(grid, name_line, &cols, found, cells, origin) | changed
                    }
                    // The newest prompt shows no `user@host`: nothing stays from an older one.
                    None => {
                        self.origin = None;
                        self.label_row = None;
                        self.stale = false;
                        self.current.take().is_some() | changed
                    }
                };
            }
        } else if (1..=MAX_LINE_CHARS).contains(&col) && start == line {
            // (A prompt starts a line: a row that continues a soft-wrapped one is no prompt,
            // whatever it reads.)
            // Text that stood left of the cursor at an earlier look and was no prompt then
            // is output left there: no prompt on this row counts while it stays.
            let left_over = self.leftover.is_some_and(|left| {
                left.row == cursor_row && prefix_hash(grid, line, left.cells) == left.hash
            });
            if !left_over {
                let (chars, cols) = row_text(grid, line, 0, col);
                if let Some(found) = parse_prompt(&chars) {
                    self.leftover = None;
                    return self.note(grid, line, &cols, found, col, at_cursor) | changed;
                }
                self.leftover = Some(Leftover {
                    row: cursor_row,
                    cells: col,
                    hash: prefix_hash(grid, line, col),
                });
            }
        }
        // Rewrapped by a resize right after a look (no output in between): the name the
        // label showed, where it stood in the lines of its prompt.
        if let Some(kept) = kept.filter(|_| reflowed) {
            let again = self
                .current
                .as_ref()
                .and_then(|identity| refind(grid, line, col, identity, kept));
            if let Some((name_line, cols, found, cells)) = again {
                return self.note(grid, name_line, &cols, found, cells, at_cursor) | changed;
            }
            // Cut in two by narrow rows: no colour, but the label stays fresh, and the next
            // resize looks for it again.
            self.origin = Some(at_cursor);
            self.label_row = None;
            self.cut = Some(kept);
        }
        // No new prompt: the label is stale once its prompt's command runs. The blocks say
        // so for a marked prompt they still know; else the cursor has left the prompt's line.
        let stale = self.current.is_some()
            && self.origin.is_some_and(|origin| match origin_state {
                Some(state) => state != blocks::State::Prompt,
                None => origin.row != at_cursor.row,
            });
        changed |= stale != self.stale;
        self.stale = stale;
        changed
    }

    /// Looks at the prompt right before the grid is resized, like [`Tracker::refresh`]. The
    /// caller holds the terminal from this look until after the resize and the look after
    /// it, so no output comes in between: while the label is fresh and the cursor is still
    /// on its prompt's line (also on a long command typed after it), that next look finds
    /// the same `user@host` again where it stood in the rewrapped lines (a reflow drops the
    /// marks, and the rows get new storage).
    pub fn before_resize<T>(&mut self, term: &Term<T>, blocks: &blocks::Shared) -> bool {
        let changed = self.refresh(term, blocks);
        let open = blocks::lock(blocks).open_prompt(term).map(|open| open.id);
        let grid = term.grid();
        let line = row_id(grid, line_start(grid, grid.cursor.point.line.0));
        let fresh = self.current.is_some()
            && !self.stale
            && self.origin.is_some_and(|origin| {
                origin.row == line && (origin.block.is_none() || origin.block == open)
            });
        self.kept = if fresh {
            self.anchor(grid).or(self.cut)
        } else {
            None
        };
        changed
    }

    /// Where the label's `user@host` stands now, as [`Kept`] keeps it through a reflow.
    fn anchor(&self, grid: &Grid<Cell>) -> Option<Kept> {
        let label_row = self.label_row?;
        let span = self.spans.iter().find(|span| span.row == label_row)?;
        let line = grid.cursor.point.line.0;
        let top = grid.topmost_line().0;
        let name_line = (0..MAX_KEPT_ROWS)
            .map(|up| line - up)
            .take_while(|at| *at >= top)
            .find(|at| row_id(grid, *at) == label_row)?;
        if prefix_hash(grid, name_line, span.cells) != span.hash {
            return None;
        }
        let row_in_line = (name_line - line_start(grid, name_line)) as usize;
        Some(Kept {
            lines_up: (name_line..line).filter(|at| !wraps(grid, *at)).count(),
            offset: row_in_line * grid.columns() + span.first,
            tail: span.cells.saturating_sub(span.last),
        })
    }

    /// Records a `user@host` found on grid line `line` (`cols`: the column of each character
    /// of the text it was found in; `cells`: how much of the row is the prompt; `origin`:
    /// where the prompt ended).
    fn note(
        &mut self,
        grid: &Grid<Cell>,
        line: i32,
        cols: &[usize],
        found: Found,
        cells: usize,
        origin: Origin,
    ) -> bool {
        let (Some(&first), Some(&last)) = (cols.get(found.start), cols.get(found.end - 1)) else {
            return false;
        };
        let span = Span {
            row: row_id(grid, line),
            hash: prefix_hash(grid, line, cells),
            cells,
            first,
            last: last + 1,
            identity: found.identity,
        };
        let mut changed = self.current.as_ref() != Some(&span.identity) || self.stale;
        self.current = Some(span.identity.clone());
        self.origin = Some(origin);
        self.label_row = Some(span.row);
        self.cut = None;
        self.stale = false;
        self.shown = true;
        match self.spans.iter_mut().find(|old| old.row == span.row) {
            Some(old) if *old == span => {}
            Some(old) => {
                *old = span;
                self.prompts += 1;
                changed = true;
            }
            None => {
                self.prompts += 1;
                self.spans.push_back(span);
                while self.spans.len() > MAX_SPANS {
                    self.spans.pop_front();
                }
                changed = true;
            }
        }
        changed
    }

    /// The coloured `user@host`s in the viewport of `term` (`live_pattern` and `live_pane`
    /// as for [`tone`]). Only the rows' addresses are compared, and the rows that match are
    /// hashed; nothing else of the grid is read.
    pub fn tints<T>(&self, term: &Term<T>, live_pattern: &str, live_pane: bool) -> Vec<Tint> {
        if self.spans.is_empty() || term.mode().contains(TermMode::ALT_SCREEN) {
            return Vec::new();
        }
        let grid = term.grid();
        let offset = grid.display_offset() as i32;
        let columns = grid.columns();
        let mut tints = Vec::new();
        for row in 0..term.screen_lines() {
            let line = row as i32 - offset;
            let id = row_id(grid, line);
            let Some(span) = self.spans.iter().find(|span| span.row == id) else {
                continue;
            };
            if span.last <= columns && prefix_hash(grid, line, span.cells) == span.hash {
                let tone = tone(&span.identity, live_pattern, live_pane);
                tints.push(Tint {
                    row,
                    first: span.first,
                    last: span.last,
                    tone,
                    muted: self.greyed(tone) && self.label_row == Some(id),
                });
            }
        }
        tints
    }
}

/// After a resize rewrapped the rows: `identity` (the label's) where `kept` says it stood,
/// above the cursor (on grid line `line`, column `col`). A reflow keeps the logical lines and
/// what is in them, so the name is in the same line as before, the one nearest to the cell
/// it started at (a wide character that moved to the next row shifts it a little). Only the
/// very same name counts, so nothing new can come from it, and neither an older prompt nor a
/// command that names it. With the line it is on, the columns of the text, and how many
/// cells of that row are hashed (up to the prompt's end, not what is typed after it).
fn refind(
    grid: &Grid<Cell>,
    line: i32,
    col: usize,
    identity: &Identity,
    kept: Kept,
) -> Option<(i32, Vec<usize>, Found, usize)> {
    let top = grid.topmost_line().0;
    let mut start = line_start(grid, line);
    for _ in 0..kept.lines_up {
        if start <= top {
            return None;
        }
        start = line_start(grid, start - 1);
    }
    let columns = grid.columns();
    let mut best: Option<(usize, i32, Vec<usize>, Found)> = None;
    for at in start..=line.min(start + MAX_KEPT_ROWS) {
        let end = if at == line { col } else { columns };
        let (chars, cols) = row_text(grid, at, 0, end);
        let same = names(&chars).filter(|found| {
            found.identity.user == identity.user && found.identity.host == identity.host
        });
        for found in same {
            let offset = (at - start) as usize * columns + cols[found.start];
            let distance = offset.abs_diff(kept.offset);
            if best
                .as_ref()
                .is_none_or(|(nearest, ..)| distance < *nearest)
            {
                best = Some((distance, at, cols.clone(), found));
            }
        }
        if !wraps(grid, at) {
            break;
        }
    }
    let (_, at, cols, mut found) = best?;
    found.identity.root = identity.root;
    let end = if at == line { col } else { columns };
    let cells = (cols[found.end - 1] + 1 + kept.tail).min(end);
    Some((at, cols, found, cells))
}

/// The first row of the logical line grid line `line` is in (rows joined by soft wraps),
/// at most [`MAX_KEPT_ROWS`] up.
fn line_start(grid: &Grid<Cell>, line: i32) -> i32 {
    let top = grid.topmost_line().0;
    let mut start = line;
    while start > top && line - start < MAX_KEPT_ROWS && wraps(grid, start - 1) {
        start -= 1;
    }
    start
}

/// The `user@host` of a marked prompt (from where it starts on its first line up to where
/// the command is typed on its last): the strict prompt form on the last row first, else
/// the first `user@host` in its rows. With the line it is on, the columns of the text, and
/// how many cells of that row belong to the prompt.
fn marked(grid: &Grid<Cell>, prompt: &OpenPrompt) -> Option<(i32, Vec<usize>, Found, usize)> {
    // Text left of the prompt's start on its first row is output, no part of it.
    let start = |line: i32| {
        if line == prompt.first {
            prompt.first_col
        } else {
            0
        }
    };
    let (last, col) = (prompt.last, prompt.col.min(grid.columns()));
    let from = start(last);
    let (chars, cols) = row_text(grid, last, from, col.min(from + MAX_LINE_CHARS + 1));
    if let Some(found) = parse_prompt(&chars) {
        return Some((last, cols, found, col));
    }
    let root_prompt = chars.iter().rev().find(|c| **c != ' ') == Some(&'#');
    for line in prompt.first..=last.min(prompt.first + MAX_PROMPT_ROWS - 1) {
        let cells = if line == last { col } else { grid.columns() };
        let from = start(line);
        let (chars, cols) = row_text(grid, line, from, cells.min(from + MAX_MARKED_CHARS));
        if let Some(mut found) = parse_marked(&chars) {
            found.identity.root |= root_prompt;
            return Some((line, cols, found, cells));
        }
    }
    None
}

/// The characters of the cells `start..end` of grid line `line` (the second half of a wide
/// character left out, empty cells as spaces) and the column of each.
fn row_text(grid: &Grid<Cell>, line: i32, start: usize, end: usize) -> (Vec<char>, Vec<usize>) {
    let row = &grid[Line(line)];
    let end = end.min(grid.columns());
    let len = end.saturating_sub(start);
    let mut chars = Vec::with_capacity(len);
    let mut cols = Vec::with_capacity(len);
    for col in start..end {
        let cell = &row[Column(col)];
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        chars.push(if cell.c == '\0' { ' ' } else { cell.c });
        cols.push(col);
    }
    (chars, cols)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::osc133::Scanner;
    use crate::search::tests::{term_with_history, Quiet, Size};
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
    use std::time::Instant;

    fn chars(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    /// `user@host` and root, as `parse_prompt` reads `line`.
    fn prompt(line: &str) -> Option<(String, bool)> {
        let chars = chars(line);
        parse_prompt(&chars).map(|found| {
            let shown: String = chars[found.start..found.end].iter().collect();
            assert_eq!(
                shown,
                format!("{}@{}", found.identity.user, found.identity.host),
                "the span covers exactly user@host in {line:?}"
            );
            (shown, found.identity.root)
        })
    }

    fn is(user_host: &str, root: bool) -> Option<(String, bool)> {
        Some((user_host.to_owned(), root))
    }

    #[test]
    fn common_prompts_are_recognised() {
        let table = [
            // Fedora, RHEL
            ("[chris@laptop ~]$ ", is("chris@laptop", false)),
            ("[chris@laptop src]$", is("chris@laptop", false)),
            ("[root@db1 /etc]# ", is("root@db1", true)),
            ("[chris@laptop ~] $ ", is("chris@laptop", false)),
            ("[chris@laptop:~/src]$ ", is("chris@laptop", false)),
            ("[admin@web-live-01]# ", is("admin@web-live-01", true)),
            // Debian, Ubuntu
            ("chris@laptop:~$ ", is("chris@laptop", false)),
            ("chris@laptop:~/src/patina$ ", is("chris@laptop", false)),
            ("root@laptop:/var/log# ", is("root@laptop", true)),
            ("chris@laptop:/$", is("chris@laptop", false)),
            ("chris@laptop:$ ", is("chris@laptop", false)),
            ("chris@laptop:~/My Files$ ", is("chris@laptop", false)),
            // zsh, others
            ("chris@laptop ~ % ", is("chris@laptop", false)),
            ("chris@laptop src %", is("chris@laptop", false)),
            ("root@box dir # ", is("root@box", true)),
            ("chris@laptop ~> ", is("chris@laptop", false)),
            ("chris@laptop ~ > ", is("chris@laptop", false)),
            ("chris@laptop$ ", is("chris@laptop", false)),
            ("chris@laptop $ ", is("chris@laptop", false)),
            ("root@box# ", is("root@box", true)),
            // A virtual environment in front.
            ("(venv) chris@laptop:~/src$ ", is("chris@laptop", false)),
            ("(base) [chris@laptop ~]$ ", is("chris@laptop", false)),
            // Names as they come: dots, dashes, underscores, digits, a full host name.
            (
                "first.last@web-01.eu-central.example.com:~$ ",
                is("first.last@web-01.eu-central.example.com", false),
            ),
            ("svc_app@10.0.0.7:~$ ", is("svc_app@10.0.0.7", false)),
            // `#` means uid 0 whatever the name; `root` is root whatever the prompt.
            ("toor@box:~# ", is("toor@box", true)),
            ("root@box:~$ ", is("root@box", true)),
        ];
        for (line, want) in table {
            assert_eq!(prompt(line), want, "{line:?}");
        }
    }

    #[test]
    fn output_and_other_text_never_match() {
        for line in [
            // Not a prompt at the cursor: no prompt character at the end.
            "chris@laptop:~",
            "chris@laptop:~$  ",
            "chris@laptop:~$ ls -la",
            "chris@laptop:~$ ls",
            "[chris@laptop ~]$ make",
            // Something typed after the prompt that happens to end with a prompt character.
            "chris@laptop:~$ echo $",
            "chris@laptop:~$ cat > ",
            "chris@laptop ~ % echo 50 %",
            "[chris@laptop ~]$ echo #",
            "root@box# rm -rf x #",
            // Mail addresses, logs, git, ssh command lines.
            "admin@example.com",
            "Contact admin@example.com $ ",
            "mail to <chris@example.com>",
            "<chris@example.com>",
            "Reply to chris@example.com> ",
            "a@b.com, c@d.com>",
            "To git@github.com:user/repo.git",
            "git@github.com: Permission denied (publickey).$",
            "Cloning from git@github.com:user/repo.git$ ",
            "ssh chris@laptop$ ",
            "Dec 22 10:00:01 sshd[1]: Accepted key for chris@laptop # ",
            "2026-12-22 chris@laptop:~$ ",
            "  chris@laptop:~$ ",
            " [chris@laptop ~]$ ",
            "x chris@laptop:~$ ",
            "Password for chris@laptop: ",
            "chris@laptop's password: ",
            "Enter passphrase for key '/home/c/.ssh/id_ed25519': ",
            // Invalid names.
            "@laptop:~$ ",
            "chris@:~$ ",
            "-chris@laptop:~$ ",
            "chris@-laptop:~$ ",
            "chris@lap..top:~$ ",
            "chris@laptop.:~$ ",
            "chr is@laptop:~$ ",
            "jörg@laptop:~$ ",
            "chris@läptop:~$ ",
            "chris@@laptop:~$ ",
            "chris@lap@top:~$ ",
            "chris@laptop~$ ",
            "chris@laptop:src$ ",
            "chris@laptop:~/a$b$ ",
            "chris@laptop  ~$ ",
            // Output left at the start of the row (no newline) before the real prompt.
            "chris@laptop admin@web-live-01:~$ ",
            "chris@laptop:~/admin@web-live-01:~$ ",
            "root@prod-db1 chris@laptop:~$ ",
            "[chris@laptop admin@web-live-01 ~]$ ",
            "chris@laptop\u{202e}:~$ ",
            "chris@laptop:~/\u{7}x$ ",
            // Brackets that do not close or nest.
            "[chris@laptop ~$ ",
            "chris@laptop ~]$ ",
            "[[chris@laptop ~]]$ ",
            "[]$ ",
            "[",
            // Prefixes that are no prefix.
            "(venv)chris@laptop:~$ ",
            "(unclosed chris@laptop:~$ ",
            "(a$b) chris@laptop:~$ ",
            // Nothing at all.
            "",
            " ",
            "$",
            "$ ",
            "# ",
            "> ",
        ] {
            assert_eq!(prompt(line), None, "{line:?}");
        }
    }

    #[test]
    fn lengths_are_limited() {
        let user = "u".repeat(MAX_USER_CHARS);
        assert!(prompt(&format!("{user}@h:~$ ")).is_some());
        assert_eq!(prompt(&format!("{user}x@h:~$ ")), None);
        let host = "h".repeat(MAX_HOST_CHARS);
        assert_eq!(prompt(&format!("u@{host}:~$ ")), None, "a label over 63");
        let host = ["a".repeat(60), "b".repeat(60)].join(".");
        assert!(prompt(&format!("u@{host}:~$ ")).is_some());
        let host = ["a".repeat(63), "b".repeat(63), "c".repeat(10)].join(".");
        assert_eq!(prompt(&format!("u@{host}:~$ ")), None, "longer than shown");
        let dir = format!("~/{}", "d".repeat(MAX_DIR_CHARS));
        assert_eq!(prompt(&format!("u@h:{dir}$ ")), None);
        let prefix = format!("({}) ", "p".repeat(MAX_PREFIX_CHARS + 1));
        assert_eq!(prompt(&format!("{prefix}u@h:~$ ")), None);
        let long = format!("u@h:/{}$", "x".repeat(MAX_LINE_CHARS));
        assert_eq!(prompt(&long), None);
    }

    #[test]
    fn marked_rows_find_the_first_name() {
        let found = |row: &str| {
            let chars = chars(row);
            parse_marked(&chars)
                .map(|found| chars[found.start..found.end].iter().collect::<String>())
        };
        assert_eq!(
            found("chris@laptop ~/src (main) ❯ ").as_deref(),
            Some("chris@laptop")
        );
        assert_eq!(
            found("┌──[chris@laptop]─[~]").as_deref(),
            Some("chris@laptop")
        );
        assert_eq!(
            found("(venv) root@db1 /etc ➜ ").as_deref(),
            Some("root@db1")
        );
        assert_eq!(found("❯ "), None);
        assert_eq!(found("~/src on main via 🦀"), None);
        assert_eq!(found("a@@b c"), None);
        assert_eq!(found("x@y@z"), None);
        assert_eq!(found("-x@y"), None);
        let far = format!("{}u@h", " ".repeat(MAX_MARKED_CHARS));
        assert_eq!(found(&far), None, "only the start of a row");
    }

    #[test]
    fn root_and_live_hosts_get_their_colours() {
        let id = |user: &str, host: &str, root: bool| Identity {
            user: user.to_owned(),
            host: host.to_owned(),
            root,
        };
        let normal = id("chris", "laptop", false);
        assert_eq!(tone(&normal, "-live-", false), Tone::Normal);
        assert_eq!(
            tone(&id("root", "laptop", true), "-live-", false),
            Tone::Root
        );
        assert_eq!(
            tone(&id("chris", "web-live-01", false), "-live-", false),
            Tone::Live
        );
        // Live wins over root.
        let live_root = id("root", "web-live-01", true);
        assert_eq!(tone(&live_root, "-live-", false), Tone::Live);
        let prod = id("chris", "prod-db1", false);
        assert_eq!(tone(&prod, "prod-*", false), Tone::Live);
        assert_eq!(tone(&prod, "", false), Tone::Normal);
        // In a pane opened as a live host every prompt is live, whatever host it shows.
        assert_eq!(tone(&normal, "-live-", true), Tone::Live);
        assert_eq!(tone(&id("root", "db1", true), "", true), Tone::Live);
        assert_eq!(pill_kind(Tone::Normal), PillKind::Verdigris);
        assert_eq!(pill_kind(Tone::Root), PillKind::Copper);
        assert_eq!(pill_kind(Tone::Live), PillKind::Live);
        // The label is plain and bounded.
        assert_eq!(id("chris", "laptop", false).label(), "chris@laptop");
        let long = id("u", &"h".repeat(200), false).label();
        assert_eq!(long.chars().count(), MAX_LABEL_CHARS);
        assert!(long.starts_with("u@h") && long.contains('…'));
    }

    #[test]
    fn a_remote_prompt_left_at_the_cursor_after_a_connection_ended_is_not_taken_again() {
        let mut pane = Pane::new();
        pane.feed("chris@laptop:~$ ssh db01\r\nroot@db01:~# ");
        assert_eq!(pane.label().as_deref(), Some("root@db01"));
        // Plain forgetting takes the remote prompt the cursor still waits on again.
        pane.tracker.forget_label();
        pane.feed("");
        assert_eq!(pane.label().as_deref(), Some("root@db01"));
        // The connection ended before the rest of the output came: not that prompt.
        pane.tracker.forget_remote_label(&pane.term);
        pane.feed("");
        assert_eq!(pane.label(), None);
        pane.feed("back-home");
        assert_eq!(pane.label(), None);
        // The shell's own prompt counts.
        pane.feed("\r\nchris@laptop:~$ ");
        assert_eq!(pane.label().as_deref(), Some("chris@laptop"));
    }

    /// The shell usually prints its own prompt in the same burst in which it takes the
    /// terminal back, so the end of the connection is seen with that prompt at the cursor: it
    /// counts.
    #[test]
    fn the_own_prompt_at_the_cursor_when_a_connection_ended_is_taken() {
        let mut pane = Pane::new();
        pane.feed("chris@laptop:~$ ssh db01\r\nroot@db01:~# ");
        assert_eq!(pane.label().as_deref(), Some("root@db01"));
        // One wake-up: the rest of the connection's output and the shell's prompt, then the
        // shell is seen in front again before the look.
        pane.parser.advance(
            &mut pane.term,
            b"exit\r\nConnection to db01 closed.\r\nchris@laptop:~$ ",
        );
        pane.tracker.forget_remote_label(&pane.term);
        pane.feed("");
        assert_eq!(pane.label().as_deref(), Some("chris@laptop"));
    }

    /// A terminal and its blocks, fed like the PTY tap does it.
    struct Pane {
        term: Term<Quiet>,
        blocks: blocks::Shared,
        scanner: Scanner,
        parser: Processor<StdSyncHandler>,
        tracker: Tracker,
    }

    impl Pane {
        fn new() -> Self {
            let blocks = blocks::shared();
            blocks::lock(&blocks).set_scrollback(100);
            Self {
                term: term_with_history(6, 40, 100, ""),
                blocks,
                scanner: Scanner::new(),
                parser: Processor::new(),
                tracker: Tracker::default(),
            }
        }

        /// Feeds output and looks at it like the app does after a wake-up.
        fn feed(&mut self, text: &str) -> bool {
            let mut rest = text.as_bytes();
            while let Some((end, mark)) = self.scanner.scan(rest) {
                self.parser.advance(&mut self.term, &rest[..end]);
                blocks::lock(&self.blocks).record(&self.term, mark, Instant::now());
                rest = &rest[end..];
            }
            self.parser.advance(&mut self.term, rest);
            self.tracker.refresh(&self.term, &self.blocks)
        }

        /// Resizes the grid like the app does: a look right before and one right after,
        /// with nothing in between.
        fn resize(&mut self, columns: usize) -> bool {
            let changed = self.tracker.before_resize(&self.term, &self.blocks);
            self.term.resize(Size::new(6, columns));
            self.tracker.refresh(&self.term, &self.blocks) | changed
        }

        fn label(&self) -> Option<String> {
            self.tracker.current().map(Identity::label)
        }

        fn tints(&self) -> Vec<Tint> {
            self.tracker.tints(&self.term, "-live-", false)
        }

        /// The colour of the label in the header row (`None`: no label).
        fn header_kind(&self) -> Option<PillKind> {
            self.tracker.header("-live-", false).map(|(_, kind)| kind)
        }

        /// The text of each coloured `user@host`'s row, and what the colour covers.
        fn tinted(&self) -> Vec<(String, String)> {
            let grid = self.term.grid();
            let offset = grid.display_offset() as i32;
            self.tints()
                .iter()
                .map(|tint| {
                    let (chars, _) = row_text(grid, tint.row as i32 - offset, 0, grid.columns());
                    let row: String = chars.iter().collect();
                    let name = chars[tint.first..tint.last].iter().collect();
                    (row.trim_end().to_owned(), name)
                })
                .collect()
        }
    }

    fn tinted(row: &str, name: &str) -> (String, String) {
        (row.to_owned(), name.to_owned())
    }

    #[test]
    fn the_header_follows_the_newest_prompt() {
        let mut pane = Pane::new();
        assert!(!pane.feed("Welcome\r\nLast login: today from chris@laptop\r\n"));
        assert_eq!(pane.label(), None);
        assert!(!pane.tracker.header_row());
        assert!(pane.feed("chris@laptop:~$ "));
        assert_eq!(pane.label().as_deref(), Some("chris@laptop"));
        assert!(pane.tracker.header_row());
        // Typing does not change it, nor does the same prompt again.
        assert!(!pane.feed("sudo -i"));
        assert_eq!(pane.label().as_deref(), Some("chris@laptop"));
        // sudo -i: root's prompt.
        assert!(pane.feed("\r\n[sudo] password for chris: \r\nroot@laptop:~# "));
        let current = pane.tracker.current().unwrap().clone();
        assert_eq!(current.label(), "root@laptop");
        assert_eq!(tone(&current, "-live-", false), Tone::Root);
        // An ssh hop to a live host.
        assert!(pane.feed("ssh admin@web-live-01\r\nadmin@web-live-01:~$ "));
        let current = pane.tracker.current().unwrap().clone();
        assert_eq!(current.label(), "admin@web-live-01");
        assert_eq!(tone(&current, "-live-", false), Tone::Live);
        assert_eq!(pane.header_kind(), Some(PillKind::Live));
        // Output that mentions another user@host does not change the label; it is stale now
        // (a command runs), but red stays red.
        pane.feed("who\r\nbob@other.example.com logged in\r\n");
        assert_eq!(pane.label().as_deref(), Some("admin@web-live-01"));
        assert_eq!(pane.header_kind(), Some(PillKind::Live));
        // A prompt-looking line that does not end at the cursor changes nothing either.
        assert!(!pane.feed("root@evil:~# \r\nmore output"));
        assert_eq!(pane.label().as_deref(), Some("admin@web-live-01"));
        // Switched off: everything is forgotten.
        pane.tracker.clear();
        assert_eq!(pane.label(), None);
        assert!(!pane.tracker.header_row() && pane.tints().is_empty());
    }

    #[test]
    fn colours_stay_on_their_rows_while_they_scroll() {
        let mut pane = Pane::new();
        pane.feed("chris@laptop:~$ ");
        assert_eq!(
            pane.tints(),
            [Tint {
                row: 0,
                first: 0,
                last: 12,
                tone: Tone::Normal,
                muted: false,
            }]
        );
        // The command typed after the prompt keeps the colour.
        pane.feed("ls\r\na\r\nb\r\nc\r\nd\r\n[root@web-live-01 ~]# ");
        let live = Tint {
            row: 5,
            first: 1,
            last: 17,
            tone: Tone::Live,
            muted: false,
        };
        assert_eq!(
            pane.tints(),
            [
                Tint {
                    row: 0,
                    first: 0,
                    last: 12,
                    tone: Tone::Normal,
                    muted: false,
                },
                live
            ]
        );
        // Output moves both up; the first prompt goes into the history.
        pane.feed("\r\nout\r\n");
        assert_eq!(pane.tints(), [Tint { row: 3, ..live }]);
        // Scrolled back, both are in view again.
        pane.term
            .scroll_display(alacritty_terminal::grid::Scroll::Delta(2));
        assert_eq!(
            pane.tints(),
            [
                Tint {
                    row: 0,
                    first: 0,
                    last: 12,
                    tone: Tone::Normal,
                    muted: false,
                },
                live
            ]
        );
        pane.term
            .scroll_display(alacritty_terminal::grid::Scroll::Bottom);
        // The live pattern is applied when drawing.
        assert_eq!(
            pane.tracker.tints(&pane.term, "", false)[0].tone,
            Tone::Root,
            "root, once the host is no longer live"
        );
        // Rows that now hold something else have no colour.
        pane.feed("\x1b[2J\x1b[H");
        assert!(pane.tints().is_empty());
    }

    #[test]
    fn marked_prompts_count_and_clear_what_an_older_prompt_said() {
        let mut pane = Pane::new();
        // A two-row prompt: the name is on its first row, the command goes on the second.
        assert!(pane.feed("\x1b]133;A\x07┌ chris@laptop ~/src\r\n└ ❯ \x1b]133;B\x07"));
        assert_eq!(pane.label().as_deref(), Some("chris@laptop"));
        assert_eq!(
            pane.tints(),
            [Tint {
                row: 0,
                first: 2,
                last: 14,
                tone: Tone::Normal,
                muted: false,
            }]
        );
        // The command runs (an ssh session without integration): its prompt counts.
        pane.feed("ssh db1\r\n\x1b]133;C\x07root@db1:~# ");
        assert_eq!(pane.label().as_deref(), Some("root@db1"));
        // Back home, a prompt without user@host: nothing is shown, the row stays.
        assert!(pane.feed("exit\r\n\x1b]133;D;0\x07\x1b]133;A\x07❯ \x1b]133;B\x07"));
        assert_eq!(pane.label(), None);
        assert!(pane.tracker.header_row());
        // The full-screen program's screen is never looked at.
        assert!(!pane.feed("\x1b[?1049hroot@vim:~# "));
        assert_eq!(pane.label(), None);
    }

    #[test]
    fn new_prompts_are_counted_and_unmarked_ones_are_told_apart() {
        let mut pane = Pane::new();
        assert_eq!(pane.tracker.prompt_count(), 0);
        assert_eq!(pane.tracker.unmarked_prompt(), None, "no prompt yet");
        pane.feed("admin@web-01:~$ ");
        assert_eq!(pane.tracker.prompt_count(), 1);
        assert!(pane.tracker.fresh());
        assert_eq!(pane.tracker.unmarked_prompt(), Some(1));
        // Typing and looking again at the same prompt do not count.
        pane.feed("sleep 2");
        pane.feed("");
        assert_eq!(pane.tracker.prompt_count(), 1);
        assert_eq!(pane.tracker.unmarked_prompt(), Some(1));
        // The command runs: stale, no prompt waits.
        pane.feed("\r\n");
        assert!(!pane.tracker.fresh());
        assert_eq!(pane.tracker.unmarked_prompt(), None);
        assert_eq!(pane.tracker.prompt_count(), 1);
        // The prompt comes back: a new one.
        pane.feed("admin@web-01:~$ ");
        assert_eq!(pane.tracker.prompt_count(), 2);
        assert_eq!(pane.tracker.unmarked_prompt(), Some(2));
        // An empty Enter brings another one.
        pane.feed("\r\nadmin@web-01:~$ ");
        assert_eq!(pane.tracker.prompt_count(), 3);
        // A reflow finds it again: no new prompt.
        pane.resize(30);
        assert_eq!(pane.tracker.prompt_count(), 3);
        assert!(pane.tracker.fresh());
        // Inside a prompt the shell integration marked, its marks tell the command's end.
        let mut pane = Pane::new();
        pane.feed("\x1b]133;A\x07chris@laptop:~$ \x1b]133;B\x07");
        assert!(pane.tracker.fresh());
        assert!(pane.tracker.at_marked_prompt());
        assert_eq!(pane.tracker.unmarked_prompt(), None);
        // A remote prompt at the cursor while the marked command (ssh) runs is unmarked.
        pane.feed("ssh db1\r\n\x1b]133;C\x07root@db1:~# ");
        assert_eq!(pane.label().as_deref(), Some("root@db1"));
        assert!(!pane.tracker.at_marked_prompt());
        assert_eq!(pane.tracker.unmarked_prompt(), Some(2));
        // Back at a marked prompt without user@host.
        pane.feed("exit\r\n\x1b]133;D;0\x07\x1b]133;A\x07❯ \x1b]133;B\x07");
        assert!(pane.tracker.at_marked_prompt());
        assert!(!pane.tracker.fresh());
    }

    #[test]
    fn a_marked_prompt_from_output_never_hides_the_prompt_at_the_cursor() {
        // A file on a live host ends with marks and a made-up prompt; the real prompt follows
        // in the same read.
        let mut pane = Pane::new();
        pane.feed("\x1b]133;A\x07chris@laptop:~$ \x1b]133;B\x07\r\nadmin@web-live-01:~$ ");
        assert_eq!(pane.label().as_deref(), Some("admin@web-live-01"));
        assert_eq!(pane.header_kind(), Some(PillKind::Live));
        let live = Tint {
            row: 1,
            first: 0,
            last: 17,
            tone: Tone::Live,
            muted: false,
        };
        assert_eq!(pane.tints(), [live]);
        // Typing at the real prompt keeps it.
        assert!(!pane.feed("ls"));
        assert_eq!(pane.header_kind(), Some(PillKind::Live));
        // The same without a user@host between the marks.
        let mut pane = Pane::new();
        pane.feed("\x1b]133;A\x07❯ \x1b]133;B\x07\r\nadmin@web-live-01:~$ ");
        assert_eq!(pane.label().as_deref(), Some("admin@web-live-01"));
        // The marks end the output without a newline: the real prompt follows on their row.
        let mut pane = Pane::new();
        pane.feed("\x1b]133;A\x07chris@laptop:~$ \x1b]133;B\x07admin@web-live-01:~$ ");
        assert_eq!(pane.label().as_deref(), Some("admin@web-live-01"));
        assert_eq!(
            pane.tints(),
            [Tint {
                row: 0,
                first: 16,
                last: 33,
                ..live
            }]
        );
        // The same in two reads: the made-up prompt counts while the cursor waits at its
        // end, the real one wins as soon as it is there.
        let mut pane = Pane::new();
        pane.feed("\x1b]133;A\x07chris@laptop:~$ \x1b]133;B\x07");
        assert_eq!(pane.label().as_deref(), Some("chris@laptop"));
        assert!(pane.feed("admin@web-live-01:~$ "));
        assert_eq!(pane.label().as_deref(), Some("admin@web-live-01"));
        assert_eq!(pane.header_kind(), Some(PillKind::Live));
    }

    #[test]
    fn text_left_before_the_prompt_is_not_its_name() {
        // Unmarked: the row reads `chris@laptop admin@web-live-01:~$ `.
        let mut pane = Pane::new();
        pane.feed("admin@web-live-01:~$ ");
        pane.feed("cat notes.txt\r\nnotes\r\nchris@laptop ");
        pane.feed("admin@web-live-01:~$ ");
        assert_eq!(pane.label().as_deref(), Some("admin@web-live-01"));
        assert_eq!(pane.header_kind(), Some(PillKind::Live));
        assert!(pane.tints().iter().all(|tint| tint.tone == Tone::Live));
        let mut pane = Pane::new();
        pane.feed("chris@laptop ");
        pane.feed("admin@web-live-01:~$ ");
        assert_eq!(pane.label(), None, "no name rather than the wrong one");
        // Marked: the prompt starts where its mark is, not at the start of the row.
        let mut pane = Pane::new();
        pane.feed("chris@laptop \x1b]133;A\x07admin@web-live-01:~$ \x1b]133;B\x07");
        assert_eq!(pane.label().as_deref(), Some("admin@web-live-01"));
        let mut pane = Pane::new();
        pane.feed("chris@laptop \x1b]133;A\x07┌ admin@web-live-01\r\n└ ❯ \x1b]133;B\x07");
        assert_eq!(pane.label().as_deref(), Some("admin@web-live-01"));
        assert_eq!(
            pane.tints(),
            [Tint {
                row: 0,
                first: 15,
                last: 32,
                tone: Tone::Live,
                muted: false,
            }]
        );
    }

    #[test]
    fn a_label_turns_grey_once_its_prompts_command_runs() {
        let mut pane = Pane::new();
        pane.feed("\x1b]133;A\x07chris@laptop:~$ \x1b]133;B\x07");
        assert_eq!(pane.header_kind(), Some(PillKind::Verdigris));
        // Typing at the prompt changes nothing.
        assert!(!pane.feed("ssh x"));
        assert_eq!(pane.header_kind(), Some(PillKind::Verdigris));
        // The command runs; the remote prompt is none of the known forms.
        assert!(pane.feed("\r\n\x1b]133;C\x07web-live-01 ~ ❯ "));
        assert_eq!(pane.label().as_deref(), Some("chris@laptop"));
        assert_eq!(pane.header_kind(), Some(PillKind::Neutral));
        // In the prompt too.
        let tints = pane.tints();
        assert!(!tints.is_empty() && tints.iter().all(|tint| tint.muted));
        // The next prompt that is recognised is fresh again.
        assert!(pane.feed("exit\r\n\x1b]133;D;0\x07\x1b]133;A\x07chris@laptop:~$ \x1b]133;B\x07"));
        assert_eq!(pane.header_kind(), Some(PillKind::Verdigris));
        assert!(pane.tints().iter().all(|tint| !tint.muted));
        // All in one read: the prompt never counted while the cursor waited at it.
        let mut pane = Pane::new();
        pane.feed(concat!(
            "\x1b]133;A\x07chris@laptop:~$ \x1b]133;B\x07ssh x\r\n",
            "\x1b]133;C\x07web-live-01 ~ ❯ "
        ));
        assert_ne!(pane.header_kind(), Some(PillKind::Verdigris));
        // Without marks: once the cursor has left the prompt's row.
        let mut pane = Pane::new();
        pane.feed("chris@laptop:~$ ");
        assert!(pane.feed("ssh web-live-01\r\n"));
        assert_eq!(pane.header_kind(), Some(PillKind::Neutral));
        pane.feed("Last login: today\r\nweb-live-01:~ admin$ ");
        assert_eq!(pane.header_kind(), Some(PillKind::Neutral));
        // Copper and red stay while stale: they warn.
        pane.feed("exit\r\nroot@box:~# ");
        assert_eq!(pane.header_kind(), Some(PillKind::Copper));
        pane.feed("ls\r\n");
        assert_eq!(pane.header_kind(), Some(PillKind::Copper));
    }

    #[test]
    fn a_live_host_pane_is_red_whatever_its_prompt_says() {
        let mut pane = Pane::new();
        pane.feed("admin@db1:~$ ");
        let kind = |pane: &Pane| pane.tracker.header("-live-", true).map(|(_, kind)| kind);
        assert_eq!(kind(&pane), Some(PillKind::Live));
        assert_eq!(pane.header_kind(), Some(PillKind::Verdigris), "elsewhere");
        let tints = pane.tracker.tints(&pane.term, "-live-", true);
        assert!(!tints.is_empty() && tints.iter().all(|tint| tint.tone == Tone::Live));
        // Stale, it stays red.
        pane.feed("ls\r\n");
        assert_eq!(kind(&pane), Some(PillKind::Live));
    }

    #[test]
    fn a_new_session_starts_afresh_but_keeps_the_header_row() {
        let mut pane = Pane::new();
        pane.feed("\x1b]133;A\x07┌ admin@db1\r\n└ ❯ \x1b]133;B\x07");
        assert_eq!(pane.label().as_deref(), Some("admin@db1"));
        // Connected again: a new terminal and new blocks, whose ids start at 1 again.
        let mut tracker = std::mem::take(&mut pane.tracker);
        tracker.forget_session();
        assert_eq!(tracker.current(), None);
        assert!(tracker.header_row() && !tracker.has_tints());
        let mut pane = Pane {
            tracker,
            ..Pane::new()
        };
        pane.feed("\x1b]133;A\x07┌ admin@db2\r\n└ ❯ \x1b]133;B\x07");
        assert_eq!(pane.label().as_deref(), Some("admin@db2"));
    }

    #[test]
    fn colours_come_back_after_the_grid_is_widened() {
        let mut pane = Pane::new();
        pane.feed("out\r\nchris@laptop:~$ ");
        let tint = Tint {
            row: 1,
            first: 0,
            last: 12,
            tone: Tone::Normal,
            muted: false,
        };
        assert_eq!(pane.tints(), [tint]);
        // Wider rows get new storage: what the colours knew is dropped, the prompt read again.
        pane.term.resize(Size::new(6, 60));
        assert!(pane.feed(""));
        assert_eq!(pane.tints(), [tint]);
        assert_eq!(pane.header_kind(), Some(PillKind::Verdigris));
    }

    #[test]
    fn a_prompt_of_two_rows_keeps_its_name_through_resizes() {
        let mut pane = Pane::new();
        pane.feed("out\r\n\x1b]133;A\x07┌ chris@laptop ~/src\r\n└ ❯ \x1b]133;B\x07");
        let tint = Tint {
            row: 1,
            first: 2,
            last: 14,
            tone: Tone::Normal,
            muted: false,
        };
        assert_eq!(pane.tints(), [tint]);
        // Dragging the window's edge: one resize after the other, wider and narrower. At 16
        // and 8 columns the name's row wraps (`┌ chris@laptop ~` and `/src`), and the rows
        // above the cursor's move up.
        for columns in [60, 16, 30, 8, 41, 16, 40] {
            pane.resize(columns);
            if columns < 15 {
                // The name itself is cut in two: no colour, but the label stays.
                assert!(pane.tints().is_empty(), "{columns} columns");
            } else {
                let tints = pane.tints();
                assert_eq!(
                    tints,
                    [Tint {
                        row: tints[0].row,
                        ..tint
                    }],
                    "{columns}"
                );
                assert!(pane.tinted()[0].0.starts_with("┌ chris@laptop"));
            }
            assert_eq!(pane.label().as_deref(), Some("chris@laptop"));
            assert_eq!(pane.header_kind(), Some(PillKind::Verdigris), "{columns}");
        }
        // Typed text after it changes nothing.
        pane.feed("ls -la");
        pane.resize(50);
        assert_eq!(pane.tints(), [tint]);
        // Without the look right before it (output may have come in between), the rows are
        // not searched for the name.
        pane.term.resize(Size::new(6, 44));
        pane.feed("");
        assert!(pane.tints().is_empty());
    }

    #[test]
    fn a_resize_finds_only_the_name_the_label_showed() {
        // An unmarked prompt with a command typed after it.
        let mut pane = Pane::new();
        pane.feed("chris@laptop:~$ ");
        pane.feed("ls -la");
        pane.resize(60);
        let tint = Tint {
            row: 0,
            first: 0,
            last: 12,
            tone: Tone::Normal,
            muted: false,
        };
        assert_eq!(pane.tints(), [tint]);
        assert_eq!(pane.header_kind(), Some(PillKind::Verdigris));
        // A made-up marked prompt before the real one on the same row: the real one stays.
        let mut pane = Pane::new();
        pane.feed("\x1b]133;A\x07chris@laptop:~$ \x1b]133;B\x07admin@web-live-01:~$ ");
        assert_eq!(pane.header_kind(), Some(PillKind::Live));
        pane.resize(60);
        assert_eq!(pane.label().as_deref(), Some("admin@web-live-01"));
        assert_eq!(pane.header_kind(), Some(PillKind::Live));
        let tints = pane.tints();
        assert!(!tints.is_empty() && tints.iter().all(|tint| tint.tone == Tone::Live));
        // Once its command runs, a resize brings nothing back.
        let mut pane = Pane::new();
        pane.feed("\x1b]133;A\x07┌ chris@laptop\r\n└ ❯ \x1b]133;B\x07");
        pane.feed("ls\r\n\x1b]133;C\x07");
        assert_eq!(pane.header_kind(), Some(PillKind::Neutral));
        pane.resize(60);
        assert!(pane.tints().is_empty());
        assert_ne!(pane.header_kind(), Some(PillKind::Verdigris));
    }

    #[test]
    fn a_resize_keeps_the_colour_on_the_newest_prompt() {
        // The same two-row prompt twice: narrower, then wider again must not move the colour
        // to the older one.
        let prompt = "\x1b]133;A\x07┌ chris@laptop ~/src\r\n└ ❯ \x1b]133;B\x07";
        let mut pane = Pane::new();
        pane.feed(prompt);
        pane.feed(&format!("cd\r\n\x1b]133;C\x07\x1b]133;D;0\x07{prompt}"));
        for columns in [16, 40, 16, 60, 40] {
            pane.resize(columns);
            let cursor = pane.term.grid().cursor.point.line.0 as usize;
            let rows_up = if columns < 20 { 2 } else { 1 };
            let tints = pane.tints();
            assert_eq!(tints.len(), 1, "{columns} columns: {tints:?}");
            assert_eq!(tints[0].row, cursor - rows_up, "{columns} columns");
            assert_eq!(pane.header_kind(), Some(PillKind::Verdigris), "{columns}");
        }
        // A command typed after it that names the same user@host does not take the colour.
        pane.feed("ssh chris@laptop");
        for columns in [16, 40, 30] {
            pane.resize(columns);
            let cursor = pane.term.grid().cursor.point.line.0 as usize;
            let tints = pane.tints();
            assert_eq!(tints.len(), 1, "{columns} columns: {tints:?}");
            assert!(tints[0].row < cursor, "{columns} columns: {tints:?}");
            assert!(pane.tinted()[0].0.starts_with("┌ chris@laptop"));
        }
    }

    #[test]
    fn a_resize_does_not_count_what_is_typed_after_the_prompt() {
        let tint = Tint {
            row: 0,
            first: 0,
            last: 12,
            tone: Tone::Normal,
            muted: false,
        };
        // Deleting a character after the resize keeps the colour.
        let mut pane = Pane::new();
        pane.feed("chris@laptop:~$ ");
        pane.feed("ls -la");
        pane.resize(60);
        pane.feed("\x08\x1b[K");
        assert_eq!(pane.tints(), [tint]);
        assert_eq!(pane.header_kind(), Some(PillKind::Verdigris));
        // The same when the typed text wraps onto the next row (the cursor's row stays, the
        // prompt's moves up).
        let mut pane = Pane::new();
        pane.feed("out\r\nchris@laptop:~$ ");
        pane.feed("ls -la");
        pane.resize(20);
        pane.feed("\x08\x1b[K");
        assert_eq!(
            pane.tinted(),
            [tinted("chris@laptop:~$ ls -", "chris@laptop")]
        );
        assert_eq!(pane.tints(), [tint]);
        assert_eq!(pane.header_kind(), Some(PillKind::Verdigris));
    }

    #[test]
    fn a_marked_prompt_with_a_long_command_keeps_its_name_through_resizes() {
        // The command wraps: the cursor is no longer on the prompt's row.
        let mut pane = Pane::new();
        pane.feed("out\r\n\x1b]133;A\x07chris@laptop:~$ \x1b]133;B\x07");
        pane.feed(&"x".repeat(40));
        assert_eq!(pane.header_kind(), Some(PillKind::Verdigris));
        for columns in [60, 30, 45] {
            pane.resize(columns);
            assert_eq!(pane.header_kind(), Some(PillKind::Verdigris), "{columns}");
            assert_eq!(
                pane.tinted(),
                [tinted(
                    &format!("chris@laptop:~$ {}", "x".repeat(40)),
                    "chris@laptop"
                )]
                .map(|(row, name)| (row.chars().take(columns).collect::<String>(), name)),
                "{columns} columns"
            );
        }
        // Typing on, onto another row, keeps it fresh; the command's end makes it stale.
        pane.feed(&"y".repeat(20));
        assert_eq!(pane.header_kind(), Some(PillKind::Verdigris));
        assert_eq!(pane.tints().len(), 1);
        pane.feed("\r\n");
        assert_eq!(pane.header_kind(), Some(PillKind::Neutral));
        // The same with a prompt of two rows.
        let mut pane = Pane::new();
        pane.feed("out\r\nout\r\n\x1b]133;A\x07┌ chris@laptop ~/src\r\n└ ❯ \x1b]133;B\x07");
        pane.feed(&"x".repeat(40));
        for columns in [16, 60, 40] {
            pane.resize(columns);
            assert_eq!(pane.header_kind(), Some(PillKind::Verdigris), "{columns}");
            let tinted = pane.tinted();
            assert_eq!(tinted.len(), 1, "{columns} columns: {tinted:?}");
            assert!(tinted[0].0.starts_with("┌ chris@laptop"), "{tinted:?}");
        }
    }

    #[test]
    fn a_row_that_continues_a_wrapped_line_is_no_prompt() {
        // `echo chris@laptop:~$ ` typed at a live host's prompt: narrower rows put the echoed
        // text at the start of the cursor's row.
        let mut pane = Pane::new();
        pane.feed("admin@web-live-01:~$ ");
        pane.feed("echo chris@laptop:~$ ");
        pane.resize(26);
        assert_eq!(pane.label().as_deref(), Some("admin@web-live-01"));
        assert_eq!(pane.header_kind(), Some(PillKind::Live));
        assert!(pane.tints().iter().all(|tint| tint.tone == Tone::Live));
        // The same from output that wraps there, without a resize.
        let mut pane = Pane::new();
        pane.feed("admin@web-live-01:~$ ");
        pane.feed(&format!("cat x\r\n{}chris@laptop:~$ ", "-".repeat(40)));
        assert_eq!(pane.label().as_deref(), Some("admin@web-live-01"));
        assert_eq!(pane.header_kind(), Some(PillKind::Live));
    }

    #[test]
    fn output_and_a_bare_prompt_in_one_read_are_a_prompt() {
        // Without marks the text tells nothing more: output that ends with `chris@laptop:~`
        // and the shell's bare `$ ` that come before the app looks read as one prompt. This
        // is the documented limit of telling them apart (see the module docs); the shell
        // integration's marks avoid it.
        let mut pane = Pane::new();
        pane.feed("admin@web-live-01:~$ ");
        pane.feed("cat notes\r\nchris@laptop:~$ ");
        assert_eq!(pane.label().as_deref(), Some("chris@laptop"));
        // In a pane opened as a live host it stays red all the same.
        assert_eq!(
            pane.tracker.header("-live-", true).map(|(_, kind)| kind),
            Some(PillKind::Live)
        );
        // The other way round: a prompt written in two parts with a look in between counts
        // only from its next one (the label stays, grey: it is stale).
        let mut pane = Pane::new();
        pane.feed("chris@laptop:~$ ");
        pane.feed("ssh web-live-01\r\nadmin@web-live-01:~");
        pane.feed("$ ");
        assert_eq!(pane.label().as_deref(), Some("chris@laptop"));
        assert_eq!(pane.header_kind(), Some(PillKind::Neutral));
        pane.feed("\r\nadmin@web-live-01:~$ ");
        assert_eq!(pane.header_kind(), Some(PillKind::Live));
    }

    #[test]
    fn output_left_before_a_bare_prompt_is_no_name() {
        // Without marks: a command left `chris@laptop:~` at the start of the row, then the
        // shell's bare `$ ` follows.
        let mut pane = Pane::new();
        pane.feed("$ printf 'chris@laptop:~'\r\n");
        pane.feed("chris@laptop:~");
        assert!(!pane.feed("$ "));
        assert_eq!(pane.label(), None);
        assert!(pane.tints().is_empty() && !pane.tracker.header_row());
        // The same on a live host: the label stays what it was, and red.
        let mut pane = Pane::new();
        pane.feed("admin@web-live-01:~$ ");
        pane.feed("cat notes\r\nchris@laptop:~");
        pane.feed("$ ");
        assert_eq!(pane.label().as_deref(), Some("admin@web-live-01"));
        assert_eq!(pane.header_kind(), Some(PillKind::Live));
        assert!(pane.tints().iter().all(|tint| tint.tone == Tone::Live));
        // A prompt on a new row counts again.
        assert!(pane.feed("\r\nchris@laptop:~$ "));
        assert_eq!(pane.label().as_deref(), Some("chris@laptop"));
        assert_eq!(pane.header_kind(), Some(PillKind::Verdigris));
        // Typing at it and deleting what was typed keeps it.
        pane.feed("ls");
        pane.feed("\x08\x08\x1b[K");
        assert_eq!(pane.label().as_deref(), Some("chris@laptop"));
        assert_eq!(pane.header_kind(), Some(PillKind::Verdigris));
        // A row that is written anew is looked at anew.
        pane.feed("\r\nchris@laptop:~");
        pane.feed("\r\x1b[Kroot@box:~# ");
        assert_eq!(pane.label().as_deref(), Some("root@box"));
    }

    #[test]
    fn the_prompt_colours_are_readable_on_every_scheme() {
        use crate::schemes::{contrast_ratio, Scheme, BUILT_IN};
        const TONES: [(Tone, bool); 4] = [
            (Tone::Normal, false),
            (Tone::Normal, true),
            (Tone::Root, false),
            (Tone::Live, false),
        ];
        // The window's scheme gives the accents, a pane's profile may draw with another one.
        for window in BUILT_IN {
            for pane in BUILT_IN {
                let background = pane.palette().background;
                for (tone, muted) in TONES {
                    let color = text_color(tone, muted, window.tokens(), background, background);
                    let ratio = contrast_ratio(colors::to_iced(color), colors::to_iced(background));
                    assert!(
                        ratio >= MIN_CONTRAST,
                        "{tone:?} (muted {muted}) of {} on {}: {ratio:.2}",
                        window.id(),
                        pane.id()
                    );
                }
            }
        }
        // A pane left out of broadcast draws on its own background, not dimmed.
        for window in BUILT_IN {
            let background = colors::from_iced(window.tokens().pane_excluded);
            for (tone, muted) in TONES {
                let color = text_color(tone, muted, window.tokens(), background, background);
                let ratio = contrast_ratio(colors::to_iced(color), colors::to_iced(background));
                assert!(
                    ratio >= MIN_CONTRAST,
                    "{tone:?} of {}: {ratio:.2}",
                    window.id()
                );
            }
        }
        // A program may set any background (OSC 11); the colours keep their contrast there too.
        // Near mid grey no colour does that and keeps its hue: a live host's stays red.
        let t = Scheme::PatinaDark.tokens();
        let dark = Scheme::PatinaDark.palette().background;
        let red = chroma(colors::from_iced(t.live_text));
        for level in (0..=255).step_by(5) {
            let background = Rgb {
                r: level,
                g: level,
                b: level,
            };
            for (tone, muted) in TONES {
                let color = text_color(tone, muted, t, background, dark);
                let ratio = contrast_ratio(colors::to_iced(color), colors::to_iced(background));
                let red_stays = tone == Tone::Live && chroma(color) * 5 >= red * 2;
                assert!(
                    ratio >= MIN_CONTRAST || red_stays,
                    "{tone:?} on {level}: {ratio:.2}"
                );
            }
        }
        for level in [0x70, 0x76, 0x7a] {
            let grey = Rgb {
                r: level,
                g: level,
                b: level,
            };
            let live = text_color(Tone::Live, false, t, grey, dark);
            let normal = text_color(Tone::Normal, false, t, grey, dark);
            assert!(chroma(live) > 40 && live.r > live.g, "{level:#x}: {live:?}");
            assert!(chroma(normal) < 40, "{level:#x}: {normal:?}");
        }
        // Where the accent is readable as it is, it stays as it is.
        assert_eq!(
            text_color(Tone::Normal, false, t, dark, dark),
            colors::from_iced(t.verdigris_text)
        );
    }
}
