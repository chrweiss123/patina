// SPDX-License-Identifier: GPL-3.0-or-later
//! The `user@host` of a shell prompt: found in the prompt's text, drawn as a pill behind
//! that text and shown in the pane's header row.
//!
//! # Where it comes from
//! Only from the text of a prompt as it stands in the terminal grid, never from an escape
//! sequence and never from anything else on the screen:
//! * With the shell integration (OSC 133, see `blocks.rs`) the newest prompt's rows are known
//!   exactly (from its start up to where the command is typed). A `user@host` in them counts.
//! * Without it (an ssh or tsh session, `sudo -i`, `su`) only the row the cursor is on is
//!   looked at, only the text left of the cursor, and only when it has the shape of a
//!   prompt that ends right at the cursor: `[user@host dir]$ `, `user@host:dir$ `,
//!   `user@host dir # `, with `$`, `#`, `%` or `>` and an optional space. Output above the
//!   cursor and text in the middle of a line never match.
//!
//! The newest prompt decides what the pane shows (so `ssh`, `sudo -i`, `su` and their `exit`
//! are followed); a prompt without a `user@host` clears it rather than leaving an old one.
//!
//! # What it can do
//! Nothing but colour: a pill behind the text (verdigris, copper for root, red for a live
//! host) and a label in the header row. It never triggers an action, a connection, a
//! command or a click target. A program can print a prompt-like line, so the label is a
//! hint about the shell, not a proof. User and host must pass the same strict checks as the
//! names Patina would connect to (`hosts::validate_user`, `hosts::validate_host`) and are
//! limited in length.

use std::collections::VecDeque;

use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Term, TermMode};

use crate::blocks::{self, BlockId};
use crate::search::row_id;
use crate::theme::PillKind;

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

/// Prompts remembered per pane for their pills; older ones lose theirs.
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

/// The colour of a pill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Verdigris.
    Normal,
    /// Copper: root.
    Root,
    /// Red: a live host (wins over root).
    Live,
}

/// The tone for `identity`; `live_pattern` as in the settings (see `guard::is_live`).
pub fn tone(identity: &Identity, live_pattern: &str) -> Tone {
    if crate::guard::is_live(&identity.host, live_pattern) {
        Tone::Live
    } else if identity.root {
        Tone::Root
    } else {
        Tone::Normal
    }
}

/// The pill colours of a tone.
pub fn pill_kind(tone: Tone) -> PillKind {
    match tone {
        Tone::Normal => PillKind::Verdigris,
        Tone::Root => PillKind::Copper,
        Tone::Live => PillKind::Live,
    }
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
/// characters, no brackets, and no prompt character (text typed after a prompt always has
/// one before it).
fn plain_dir(dir: &[char]) -> bool {
    dir.len() <= MAX_DIR_CHARS
        && dir.iter().all(|c| {
            !crate::cleantext::is_hidden(*c) && !PROMPT_CHARS.contains(c) && !matches!(c, '[' | ']')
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
/// The directory part has no prompt character in it, so a line with something typed after
/// its prompt never matches.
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
    let row = &row[..row.len().min(MAX_MARKED_CHARS)];
    for (at, &c) in row.iter().enumerate() {
        let inside_name = at
            .checked_sub(1)
            .is_some_and(|before| is_name_char(row[before]) || row[before] == '@');
        if inside_name || !is_name_char(c) {
            continue;
        }
        let Some((identity, end)) = user_at_host(row, at) else {
            continue;
        };
        if row.get(end) == Some(&'@') {
            continue;
        }
        return Some(Found {
            identity,
            start: at,
            end,
        });
    }
    None
}

// ---------------------------------------------------------------------------
// Following a pane's prompts
// ---------------------------------------------------------------------------

/// Where a prompt's `user@host` is, for its pill. The row is known by the address of its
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

/// A pill to draw: viewport row, first column, column after the last, colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pill {
    pub row: usize,
    pub first: usize,
    pub last: usize,
    pub tone: Tone,
}

/// What the prompts of a pane said.
#[derive(Debug, Default)]
pub struct Tracker {
    /// What the newest prompt says (`None`: unknown, or it showed no `user@host`).
    current: Option<Identity>,
    /// A `user@host` was shown once: the header row stays from then on, so the terminal
    /// does not change its size each time a prompt with or without one comes.
    shown: bool,
    spans: VecDeque<Span>,
    /// The newest marked prompt that was looked at.
    seen_block: Option<BlockId>,
}

impl Tracker {
    /// What the newest prompt says.
    pub fn current(&self) -> Option<&Identity> {
        self.current.as_ref()
    }

    /// Whether the pane keeps a header row for the label.
    pub fn header_row(&self) -> bool {
        self.shown
    }

    /// Whether any pill may be drawn.
    pub fn has_pills(&self) -> bool {
        !self.spans.is_empty()
    }

    /// Forgets everything (the highlight was switched off).
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Looks at the newest prompt after new output: the marked one if the shell integration
    /// reported a new one, else the cursor's row. Returns whether the label or a pill changed.
    /// Lock order: the caller holds the terminal; the blocks are locked here.
    pub fn refresh<T>(&mut self, term: &Term<T>, blocks: &blocks::Shared) -> bool {
        // Nothing to see over a full-screen program.
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return false;
        }
        let grid = term.grid();
        let open = blocks::lock(blocks).open_prompt(term);
        if let Some((id, first, last, col)) = open {
            if self.seen_block != Some(id) {
                self.seen_block = Some(id);
                return match marked(grid, first, last, col) {
                    Some((line, cols, found, cells)) => self.note(grid, line, &cols, found, cells),
                    // The newest prompt shows no `user@host`: nothing stays from an older one.
                    None => self.current.take().is_some(),
                };
            }
        }
        let cursor = grid.cursor.point;
        let col = cursor.column.0;
        if col == 0 || col > MAX_LINE_CHARS {
            return false;
        }
        let (chars, cols) = row_text(grid, cursor.line.0, col);
        match parse_prompt(&chars) {
            Some(found) => self.note(grid, cursor.line.0, &cols, found, col),
            None => false,
        }
    }

    /// Records a `user@host` found on grid line `line` (`cols`: the column of each character
    /// of the text it was found in; `cells`: how much of the row is the prompt).
    fn note(
        &mut self,
        grid: &Grid<Cell>,
        line: i32,
        cols: &[usize],
        found: Found,
        cells: usize,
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
        let mut changed = self.current.as_ref() != Some(&span.identity);
        self.current = Some(span.identity.clone());
        self.shown = true;
        match self.spans.iter_mut().find(|old| old.row == span.row) {
            Some(old) if *old == span => {}
            Some(old) => {
                *old = span;
                changed = true;
            }
            None => {
                self.spans.push_back(span);
                while self.spans.len() > MAX_SPANS {
                    self.spans.pop_front();
                }
                changed = true;
            }
        }
        changed
    }

    /// The pills in the viewport of `term`. Only the rows' addresses are compared, and the
    /// rows that match are hashed; nothing else of the grid is read.
    pub fn pills<T>(&self, term: &Term<T>, live_pattern: &str) -> Vec<Pill> {
        if self.spans.is_empty() || term.mode().contains(TermMode::ALT_SCREEN) {
            return Vec::new();
        }
        let grid = term.grid();
        let offset = grid.display_offset() as i32;
        let columns = grid.columns();
        let mut pills = Vec::new();
        for row in 0..term.screen_lines() {
            let line = row as i32 - offset;
            let id = row_id(grid, line);
            let Some(span) = self.spans.iter().find(|span| span.row == id) else {
                continue;
            };
            if span.last <= columns && prefix_hash(grid, line, span.cells) == span.hash {
                pills.push(Pill {
                    row,
                    first: span.first,
                    last: span.last,
                    tone: tone(&span.identity, live_pattern),
                });
            }
        }
        pills
    }
}

/// The `user@host` of a marked prompt (grid lines `first..=last`, the command typed from
/// column `col` of `last`): the strict prompt form on the last row first, else the first
/// `user@host` in its rows. With the line it is on, the columns of the text, and how many
/// cells of that row belong to the prompt.
fn marked(
    grid: &Grid<Cell>,
    first: i32,
    last: i32,
    col: usize,
) -> Option<(i32, Vec<usize>, Found, usize)> {
    let col = col.min(grid.columns());
    let (chars, cols) = row_text(grid, last, col.min(MAX_LINE_CHARS + 1));
    if let Some(found) = parse_prompt(&chars) {
        return Some((last, cols, found, col));
    }
    let root_prompt = chars.iter().rev().find(|c| **c != ' ') == Some(&'#');
    for line in first..=last.min(first + MAX_PROMPT_ROWS - 1) {
        let cells = if line == last { col } else { grid.columns() };
        let (chars, cols) = row_text(grid, line, cells.min(MAX_MARKED_CHARS));
        if let Some(mut found) = parse_marked(&chars) {
            found.identity.root |= root_prompt;
            return Some((line, cols, found, cells));
        }
    }
    None
}

/// The characters of the first `end` cells of grid line `line` (the second half of a wide
/// character left out, empty cells as spaces) and the column of each.
fn row_text(grid: &Grid<Cell>, line: i32, end: usize) -> (Vec<char>, Vec<usize>) {
    let row = &grid[Line(line)];
    let end = end.min(grid.columns());
    let mut chars = Vec::with_capacity(end);
    let mut cols = Vec::with_capacity(end);
    for col in 0..end {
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

/// FNV-1a over characters and attributes of the first `cells` cells of a row.
fn prefix_hash(grid: &Grid<Cell>, line: i32, cells: usize) -> u64 {
    let row = &grid[Line(line)];
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for col in 0..cells.min(grid.columns()) {
        let cell = &row[Column(col)];
        for part in [u64::from(cell.c), u64::from(cell.flags.bits())] {
            hash = (hash ^ part).wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::osc133::Scanner;
    use crate::search::tests::{term_with_history, Quiet};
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
        assert_eq!(tone(&id("chris", "laptop", false), "-live-"), Tone::Normal);
        assert_eq!(tone(&id("root", "laptop", true), "-live-"), Tone::Root);
        assert_eq!(
            tone(&id("chris", "web-live-01", false), "-live-"),
            Tone::Live
        );
        // Live wins over root.
        assert_eq!(tone(&id("root", "web-live-01", true), "-live-"), Tone::Live);
        assert_eq!(tone(&id("chris", "prod-db1", false), "prod-*"), Tone::Live);
        assert_eq!(tone(&id("chris", "prod-db1", false), ""), Tone::Normal);
        assert_eq!(pill_kind(Tone::Normal), PillKind::Verdigris);
        assert_eq!(pill_kind(Tone::Root), PillKind::Copper);
        assert_eq!(pill_kind(Tone::Live), PillKind::Live);
        // The label is plain and bounded.
        assert_eq!(id("chris", "laptop", false).label(), "chris@laptop");
        let long = id("u", &"h".repeat(200), false).label();
        assert_eq!(long.chars().count(), MAX_LABEL_CHARS);
        assert!(long.starts_with("u@h") && long.contains('…'));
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

        fn label(&self) -> Option<String> {
            self.tracker.current().map(Identity::label)
        }

        fn pills(&self) -> Vec<Pill> {
            self.tracker.pills(&self.term, "-live-")
        }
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
        assert_eq!(tone(&current, "-live-"), Tone::Root);
        // An ssh hop to a live host.
        assert!(pane.feed("ssh admin@web-live-01\r\nadmin@web-live-01:~$ "));
        let current = pane.tracker.current().unwrap().clone();
        assert_eq!(current.label(), "admin@web-live-01");
        assert_eq!(tone(&current, "-live-"), Tone::Live);
        // Output that mentions another user@host changes nothing.
        assert!(!pane.feed("who\r\nbob@other.example.com logged in\r\n"));
        assert_eq!(pane.label().as_deref(), Some("admin@web-live-01"));
        // A prompt-looking line that does not end at the cursor changes nothing either.
        assert!(!pane.feed("root@evil:~# \r\nmore output"));
        assert_eq!(pane.label().as_deref(), Some("admin@web-live-01"));
        // Switched off: everything is forgotten.
        pane.tracker.clear();
        assert_eq!(pane.label(), None);
        assert!(!pane.tracker.header_row() && pane.pills().is_empty());
    }

    #[test]
    fn pills_stay_on_their_rows_while_they_scroll() {
        let mut pane = Pane::new();
        pane.feed("chris@laptop:~$ ");
        assert_eq!(
            pane.pills(),
            [Pill {
                row: 0,
                first: 0,
                last: 12,
                tone: Tone::Normal
            }]
        );
        // The command typed after the prompt keeps the pill.
        pane.feed("ls\r\na\r\nb\r\nc\r\nd\r\n[root@web-live-01 ~]# ");
        let live = Pill {
            row: 5,
            first: 1,
            last: 17,
            tone: Tone::Live,
        };
        assert_eq!(
            pane.pills(),
            [
                Pill {
                    row: 0,
                    first: 0,
                    last: 12,
                    tone: Tone::Normal
                },
                live
            ]
        );
        // Output moves both up; the first prompt goes into the history.
        pane.feed("\r\nout\r\n");
        assert_eq!(pane.pills(), [Pill { row: 3, ..live }]);
        // Scrolled back, both are in view again.
        pane.term
            .scroll_display(alacritty_terminal::grid::Scroll::Delta(2));
        assert_eq!(
            pane.pills(),
            [
                Pill {
                    row: 0,
                    first: 0,
                    last: 12,
                    tone: Tone::Normal
                },
                live
            ]
        );
        pane.term
            .scroll_display(alacritty_terminal::grid::Scroll::Bottom);
        // The live pattern is applied when drawing.
        assert_eq!(
            pane.tracker.pills(&pane.term, "")[0].tone,
            Tone::Root,
            "root, once the host is no longer live"
        );
        // Rows that now hold something else have no pill.
        pane.feed("\x1b[2J\x1b[H");
        assert!(pane.pills().is_empty());
    }

    #[test]
    fn marked_prompts_count_and_clear_what_an_older_prompt_said() {
        let mut pane = Pane::new();
        // A two-row prompt: the name is on its first row, the command goes on the second.
        assert!(pane.feed("\x1b]133;A\x07┌ chris@laptop ~/src\r\n└ ❯ \x1b]133;B\x07"));
        assert_eq!(pane.label().as_deref(), Some("chris@laptop"));
        assert_eq!(
            pane.pills(),
            [Pill {
                row: 0,
                first: 2,
                last: 14,
                tone: Tone::Normal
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
}
