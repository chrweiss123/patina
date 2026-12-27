// SPDX-License-Identifier: GPL-3.0-or-later
//! Saved layouts: a tab or a whole window kept under a name, opened again from the
//! command palette or the menu at "+".
//!
//! A layout holds what the session file holds for its tabs (see `session_state.rs`): the
//! split tree of every tab with its ratios and, per pane, the working directory, the name,
//! the profile, the broadcast exclusion and, for a host pane, only host, user and ssh/tsh.
//! Each tab also keeps its options (the session's [`TabOptions`]: name, colour, pinned,
//! protected).
//! Nothing else: no screen contents, no commands, no credentials. The tree types are the
//! session's ([`session_state::Layout`], [`PaneSnap`]), and opening a layout goes through
//! the same code as restoring the session ([`SavedLayout::to_snapshot`]): a host pane comes
//! back disconnected and never connects by itself.
//!
//! This module is pure data and logic: the model, the start modes ([`start`]) and the file
//! `layouts.toml` next to `config.toml` (the same small TOML subset, with the nested arrays
//! `[[layout]]`, `[[layout.tab]]` and `[[layout.tab.pane]]`). The split tree of a tab is
//! one string (`split`, see [`HEADER`]), its panes follow in the same order.
//!
//! A broken file never crashes Patina and is never lost silently: a layout with anything
//! doubtful in it is left out with one notice, and the next save backs the file up first
//! (`config::save_protected`). Notices and the log carry counts and kinds only, never a
//! name, a folder or a host.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::cleantext::same_name;
use crate::config::{self, Line, OnStart, Value};
use crate::formats::{self, Kind as Format};
use crate::hosts::Connect;
use crate::i18n::{count_text, fill, tr};
use crate::session_state::{
    self, LaunchSnap, Layout as Tree, PaneSnap, Snapshot, SplitAxis, TabColor, TabOptions, TabSnap,
    WindowSnap,
};

/// Most layouts kept from the file.
pub const MAX_LAYOUTS: usize = 100;
/// Largest layouts file that is read (and written).
pub const MAX_FILE_BYTES: u64 = 2 << 20;
/// Longest layout name, in characters.
pub const MAX_NAME_CHARS: usize = 60;
/// Most tabs in one layout.
pub const MAX_TABS: usize = 64;
/// Most panes in one layout, over all its tabs (each one starts a shell when it opens).
pub const MAX_PANES: usize = 256;
/// Deepest nesting of splits in one tab.
const MAX_DEPTH: usize = 64;
/// Longest `split` text that is read.
const MAX_SPLIT_BYTES: usize = 16 * 1024;

/// The comment lines at the top of the file as Patina writes it.
pub const HEADER: [&str; 8] = [
    "# Patina layouts. Open them from the command palette (Ctrl+Shift+P) or the menu at \"+\".",
    "# Host panes keep only host and user name; they open disconnected and never connect by themselves.",
    "# split: the panes of a tab, in order: \"pane\" is one pane (the next [[layout.tab.pane]]),",
    "# \"beside <ratio> A B\" puts A left of B, \"below <ratio> A B\" puts A above B;",
    "# the ratio (0.1 to 0.9) is the share of A.",
    "# Example: split = \"beside 0.5 pane below 0.3 pane pane\" (three panes).",
    "# window: the window of a tab (1, 2, ...) in a layout of several windows; absent: 1.",
    "# shown = true: the tab a window shows when it opens (absent: \"active\" or the first tab).",
];

/// One tab of a layout.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedTab {
    pub options: TabOptions,
    /// The focused pane, counted in leaves of `tree` (depth first, `a` before `b`).
    pub focus: usize,
    /// The panes and how they are split (the session's tree).
    pub tree: Tree,
}

/// Identifies a layout while Patina runs; it is not written to the file. Renaming keeps
/// it, and a reload of the file keeps it for every layout whose name is unchanged
/// ([`keep_ids`]). The app marks the tabs a layout opened or was saved from with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LayoutId(u64);

impl LayoutId {
    pub fn fresh() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// A named layout: one tab, the tabs of a window or those of several windows. Two layouts are
/// equal when their content is (the id is left out).
#[derive(Clone, Debug)]
pub struct SavedLayout {
    pub id: LayoutId,
    /// Unique (case-insensitive), 1..=60 characters, no control or bidirectional characters.
    pub name: String,
    /// The tab shown after opening, an index into `tabs`.
    pub active: usize,
    /// At least one.
    pub tabs: Vec<SavedTab>,
    /// With several windows: how many of `tabs` each window has, window by window (each at
    /// least one, together all). Empty: one window.
    pub windows: Vec<usize>,
    /// With several windows: the tab each window shows, counted in its own tabs. The window
    /// of `active` shows that tab. Empty (or missing entries): the first tab. Kept as
    /// [`shown_of`] makes it, so that equal layouts compare equal.
    pub shown: Vec<usize>,
}

impl PartialEq for SavedLayout {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.active == other.active
            && self.tabs == other.tabs
            && self.windows == other.windows
            && self.shown == other.shown
    }
}

/// The shown tab of every window of a layout, in the form [`SavedLayout::shown`] keeps it:
/// an entry per window, 0 where the window shows its first tab or holds `active` (that one
/// wins), and no entries at all when every window shows its first tab.
fn shown_of(counts: &[usize], active: usize, wanted: &[usize]) -> Vec<usize> {
    let mut start = 0;
    let shown: Vec<usize> = counts
        .iter()
        .enumerate()
        .map(|(window, &count)| {
            let range = start..start + count;
            start = range.end;
            match wanted.get(window) {
                Some(&index) if index < count && !range.contains(&active) => index,
                _ => 0,
            }
        })
        .collect();
    if shown.iter().all(|&index| index == 0) {
        Vec::new()
    } else {
        shown
    }
}

/// Gives the layouts of `fresh` (just read from the file) the ids of the layouts of `old`
/// with the same name, so that a reload does not cut them off from their tabs.
pub fn keep_ids(old: &[SavedLayout], fresh: &mut [SavedLayout]) {
    for layout in fresh {
        if let Some(known) = old
            .iter()
            .find(|known| same_name(&known.name, &layout.name))
        {
            layout.id = known.id;
        }
    }
}

/// Panes of the layouts started with profile `old` take its new name `new` (a renamed profile;
/// names compare as profile names do, ignoring case). Whether anything changed.
pub fn rename_profile(list: &mut [SavedLayout], old: &str, new: &str) -> bool {
    let mut changed = false;
    for layout in list {
        for tab in &mut layout.tabs {
            let mut stack = vec![&mut tab.tree];
            while let Some(node) = stack.pop() {
                match node {
                    Tree::Split { a, b, .. } => {
                        stack.push(b);
                        stack.push(a);
                    }
                    Tree::Pane { profile, .. } => {
                        if let Some(name) = profile {
                            if name.to_lowercase() == old.to_lowercase() && name != new {
                                new.clone_into(name);
                                changed = true;
                            }
                        }
                    }
                }
            }
        }
    }
    changed
}

/// All layouts, in the order the user keeps them, and the one used at start.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layouts {
    /// Stored in `layouts.toml`.
    pub list: Vec<SavedLayout>,
    /// The name of the start layout (`general.start_layout` in `config.toml`; empty: none).
    pub start: String,
}

/// Why a name is not usable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameProblem {
    Empty,
    Taken,
}

impl NameProblem {
    pub fn message(self) -> &'static str {
        match self {
            NameProblem::Empty => tr("The name must not be empty."),
            NameProblem::Taken => tr("Another layout already has this name."),
        }
    }
}

/// Why tabs cannot be saved as a layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveProblem {
    /// More tabs, panes or nesting than a layout holds.
    TooLarge,
    /// The list is full.
    Full,
}

impl SaveProblem {
    pub fn message(self) -> String {
        match self {
            SaveProblem::TooLarge => fill(
                tr("This is too large for a layout (at most {tabs} tabs and {panes} panes)."),
                &[
                    ("tabs", &MAX_TABS.to_string()),
                    ("panes", &MAX_PANES.to_string()),
                ],
            ),
            SaveProblem::Full => fill(
                tr("There are already {count} layouts; delete one first."),
                &[("count", &MAX_LAYOUTS.to_string())],
            ),
        }
    }
}

/// A layout name made harmless for one line; `None` if nothing is left.
pub fn sanitize_name(raw: &str) -> Option<String> {
    crate::cleantext::name(raw, MAX_NAME_CHARS)
}

/// Whether a layout name read from the file can be used as it is (it is not cleaned up
/// there: a layout with a doubtful name is left out, so nothing changes silently).
fn name_ok(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && trimmed.chars().count() <= MAX_NAME_CHARS
        && !trimmed.chars().any(crate::cleantext::is_hidden)
}

/// Pinned tabs come first in every window (as in the tab strip and the session): a pinned tab
/// after an unpinned one is not pinned. `counts`: the tabs of each window (empty: one window).
fn pinned_first(mut tabs: &mut [SavedTab], counts: &[usize]) {
    for &count in counts {
        let (window, rest) = tabs.split_at_mut(count.min(tabs.len()));
        session_state::unpin_after_unpinned(window.iter_mut().map(|tab| &mut tab.options));
        tabs = rest;
    }
    session_state::unpin_after_unpinned(tabs.iter_mut().map(|tab| &mut tab.options));
}

/// "1 window" or "2 windows".
pub fn windows_text(count: usize) -> String {
    count_text(count, "1 window", "{count} windows")
}

/// "1 tab" or "3 tabs".
pub fn tabs_text(count: usize) -> String {
    count_text(count, "1 tab", "{count} tabs")
}

/// "1 pane" or "3 panes".
pub fn panes_text(count: usize) -> String {
    count_text(count, "1 pane", "{count} panes")
}

/// The notice for `count` of `total` panes that did not start.
pub fn not_started_text(count: usize, total: usize) -> String {
    match (count, total) {
        (_, 1) => tr("Could not start the pane.").to_owned(),
        (1, _) => fill(
            tr("Could not start 1 of {total} panes."),
            &[("total", &total.to_string())],
        ),
        _ => fill(
            tr("Could not start {count} of {total} panes."),
            &[("count", &count.to_string()), ("total", &total.to_string())],
        ),
    }
}

impl SavedLayout {
    /// A layout with a new id.
    pub fn new(name: String, active: usize, tabs: Vec<SavedTab>) -> Self {
        Self {
            id: LayoutId::fresh(),
            name,
            active,
            tabs,
            windows: Vec::new(),
            shown: Vec::new(),
        }
    }

    /// A layout of the tabs of `snapshot` with its windows (all windows of the app), cleaned
    /// like [`SavedLayout::from_tabs`].
    pub fn from_snapshot(name: String, snapshot: &Snapshot) -> Result<Self, SaveProblem> {
        let counts = snapshot.window_counts();
        if counts.len() < 2 {
            return Self::from_tabs(name, snapshot.active, &snapshot.tabs);
        }
        // Pinned tabs come first in each window, not in all of them together.
        let mut layout = Self::from_tabs_in(name, snapshot.active, &snapshot.tabs, &counts)?;
        let wanted: Vec<usize> = snapshot
            .windows
            .iter()
            .map(|window| window.active)
            .collect();
        layout.shown = shown_of(&counts, layout.active, &wanted);
        layout.windows = counts;
        Ok(layout)
    }

    /// How many tabs each window has (one window: all of them).
    pub fn window_counts(&self) -> Vec<usize> {
        if self.windows.is_empty() {
            vec![self.tabs.len()]
        } else {
            self.windows.clone()
        }
    }

    /// A layout of `tabs` (the session's tabs: a whole window, or one tab of it), cleaned the
    /// way the file reader checks them, so that a saved layout always reads back. Ratios are
    /// limited, directories, names and profiles that would not read back are left out (the
    /// pane opens in the home folder or without a name), host groups are not kept (a group
    /// tab without a name of its own keeps its title as its name). The tab options (name,
    /// colour, pinned, protected) are kept; pinned tabs come first.
    pub fn from_tabs(name: String, active: usize, tabs: &[TabSnap]) -> Result<Self, SaveProblem> {
        Self::from_tabs_in(name, active, tabs, &[])
    }

    /// Like `from_tabs`, for the tabs of several windows (`counts`: how many each window has).
    fn from_tabs_in(
        name: String,
        active: usize,
        tabs: &[TabSnap],
        counts: &[usize],
    ) -> Result<Self, SaveProblem> {
        if tabs.is_empty() || tabs.len() > MAX_TABS {
            return Err(SaveProblem::TooLarge);
        }
        let mut saved = Vec::with_capacity(tabs.len());
        let mut panes = 0;
        for tab in tabs {
            let (split, leaves) = walk(&tab.layout);
            panes += leaves.len();
            if panes > MAX_PANES {
                return Err(SaveProblem::TooLarge);
            }
            let leaves: Vec<PaneSnap> = leaves
                .into_iter()
                .map(|leaf| session_state::clean_pane(leaf.pane()))
                .collect();
            let count = leaves.len();
            let tree = build_tree(&split, leaves).ok_or(SaveProblem::TooLarge)?;
            let mut options = tab.options.clone().sanitized();
            // The fixed title of a group tab ("name (1/2)") is kept as its name.
            options.name = options.name.or_else(|| {
                tab.title
                    .as_deref()
                    .and_then(crate::panename::sanitize_name)
            });
            saved.push(SavedTab {
                options,
                focus: if tab.focus < count { tab.focus } else { 0 },
                tree,
            });
        }
        pinned_first(&mut saved, counts);
        let active = if active < saved.len() { active } else { 0 };
        Ok(Self::new(name, active, saved))
    }

    /// The layout as a session snapshot, ready for the code that restores a session (it
    /// appends the tabs; host panes come back disconnected).
    pub fn to_snapshot(&self) -> Snapshot {
        let tabs = self
            .tabs
            .iter()
            .map(|tab| TabSnap {
                title: None,
                focus: tab.focus,
                layout: tab.tree.clone(),
                group: None,
                options: tab.options.clone(),
            })
            .collect();
        // The shown tab is that of the window it is in; the other windows show the tab they
        // keep in `shown`, else their first.
        let mut start = 0;
        let windows: Vec<WindowSnap> = self
            .window_counts()
            .into_iter()
            .enumerate()
            .map(|(window, count)| {
                let range = start..start + count;
                start = range.end;
                WindowSnap {
                    tabs: count,
                    active: if range.contains(&self.active) {
                        self.active - range.start
                    } else {
                        self.shown
                            .get(window)
                            .copied()
                            .filter(|&index| index < count)
                            .unwrap_or(0)
                    },
                    ..WindowSnap::default()
                }
            })
            .collect();
        let active = windows.first().map_or(0, |window| window.active);
        Snapshot::new(active, tabs).with_windows(windows)
    }

    /// Number of panes over all tabs.
    pub fn pane_count(&self) -> usize {
        self.tabs.iter().map(|tab| walk(&tab.tree).1.len()).sum()
    }

    /// The second line of the layout in lists: "2 tabs, 5 panes".
    pub fn summary(&self) -> String {
        let text = format!(
            "{}, {}",
            tabs_text(self.tabs.len()),
            panes_text(self.pane_count())
        );
        match self.windows.len() {
            0 | 1 => text,
            count => format!("{}, {text}", windows_text(count)),
        }
    }
}

impl Layouts {
    pub fn get(&self, name: &str) -> Option<&SavedLayout> {
        self.list.iter().find(|layout| layout.name == name)
    }

    /// Where the layout `id` is in the list now.
    pub fn index_of(&self, id: LayoutId) -> Option<usize> {
        self.list.iter().position(|layout| layout.id == id)
    }

    /// Whether `name` is taken by a layout other than the one at `except`.
    pub fn name_taken(&self, name: &str, except: Option<usize>) -> bool {
        self.list
            .iter()
            .enumerate()
            .any(|(index, layout)| Some(index) != except && same_name(&layout.name, name))
    }

    /// A free name starting with `base`: `base`, `base 2`, `base 3`, ...
    pub fn free_name(&self, base: &str) -> String {
        let base = sanitize_name(base).unwrap_or_else(|| tr("New layout").to_owned());
        crate::cleantext::free_name(&base, MAX_NAME_CHARS, |name| self.name_taken(name, None))
    }

    /// Adds `layout` at the end under a free name based on its own; returns its index.
    pub fn add(&mut self, mut layout: SavedLayout) -> Result<usize, SaveProblem> {
        if self.list.len() >= MAX_LAYOUTS {
            return Err(SaveProblem::Full);
        }
        layout.name = self.free_name(&layout.name);
        self.list.push(layout);
        Ok(self.list.len() - 1)
    }

    /// Renames the layout at `index` (the start layout stays the start layout). `Err` says why not.
    pub fn rename(&mut self, index: usize, raw: &str) -> Result<(), NameProblem> {
        let name = sanitize_name(raw).ok_or(NameProblem::Empty)?;
        if self.name_taken(&name, Some(index)) {
            return Err(NameProblem::Taken);
        }
        let Some(layout) = self.list.get_mut(index) else {
            return Ok(());
        };
        if same_name(&self.start, &layout.name) {
            self.start = name.clone();
        }
        layout.name = name;
        Ok(())
    }

    /// Removes the layout at `index`; if it was the start layout, there is none afterwards.
    pub fn remove(&mut self, index: usize) -> bool {
        if index >= self.list.len() {
            return false;
        }
        let removed = self.list.remove(index);
        if same_name(&self.start, &removed.name) {
            self.start.clear();
        }
        true
    }

    /// Whether the layout at `index` is the start layout.
    pub fn is_start(&self, index: usize) -> bool {
        !self.start.is_empty()
            && self
                .list
                .get(index)
                .is_some_and(|layout| same_name(&layout.name, &self.start))
    }

    /// The start layout, if one is chosen and still there.
    pub fn start_layout(&self) -> Option<&SavedLayout> {
        if self.start.is_empty() {
            return None;
        }
        self.list
            .iter()
            .find(|layout| same_name(&layout.name, &self.start))
    }

    /// Brings values from the UI into their limits (the file reader does the full check).
    pub fn limited(&mut self) {
        self.list.truncate(MAX_LAYOUTS);
    }
}

// ---------------------------------------------------------------------------
// The start
// ---------------------------------------------------------------------------

/// What the window opens at start.
#[derive(Debug, PartialEq)]
pub struct Start<'a> {
    /// The start layout to open first.
    pub layout: Option<&'a SavedLayout>,
    /// Whether the remembered session is restored (after the layout).
    pub session: bool,
    /// A hint when the start layout was asked for but cannot be used (translated).
    pub notice: Option<String>,
}

/// What a window opens at start. Only the first window (the one that owns the session,
/// `first_window`) uses a start layout: another window always starts with one fresh tab,
/// like it does for the session. A start layout that is not there (none chosen, deleted)
/// gives the start as without one, with a hint. `restore_session` is the setting that
/// remembers the session.
pub fn start(
    on_start: OnStart,
    layouts: &Layouts,
    first_window: bool,
    restore_session: bool,
) -> Start<'_> {
    let plain = Start {
        layout: None,
        session: restore_session,
        notice: None,
    };
    if !first_window || on_start == OnStart::Session {
        return plain;
    }
    let Some(layout) = layouts.start_layout() else {
        let notice = if layouts.start.is_empty() {
            tr("No start layout is chosen (Settings, Layouts); Patina started without one.")
                .to_owned()
        } else {
            fill(
                tr("The start layout “{name}” was not found; Patina started without it."),
                &[("name", &crate::palette_entries::plain(&layouts.start))],
            )
        };
        return Start {
            notice: Some(notice),
            ..plain
        };
    };
    Start {
        layout: Some(layout),
        session: restore_session && on_start == OnStart::Both,
        notice: None,
    }
}

// ---------------------------------------------------------------------------
// Split trees as text
// ---------------------------------------------------------------------------

/// The words of `tree` in prefix order (`pane`, `beside <ratio>`, `below <ratio>`) and its
/// leaves in the same order. Without recursion; ratios are limited as the reader limits them.
fn walk(tree: &Tree) -> (String, Vec<&Tree>) {
    let mut words: Vec<String> = Vec::new();
    let mut leaves = Vec::new();
    let mut stack = vec![tree];
    while let Some(node) = stack.pop() {
        match node {
            Tree::Split { axis, ratio, a, b } => {
                let word = match axis {
                    SplitAxis::Vertical => "beside",
                    SplitAxis::Horizontal => "below",
                };
                words.push(format!("{word} {}", session_state::clamp_ratio(*ratio)));
                // `a` comes first: it is taken from the stack first.
                stack.push(b);
                stack.push(a);
            }
            leaf @ Tree::Pane { .. } => {
                words.push("pane".to_owned());
                leaves.push(leaf);
            }
        }
    }
    (words.join(" "), leaves)
}

/// One word of a `split` text.
enum Node {
    Pane,
    Split(SplitAxis, f32),
}

fn split_nodes(text: &str) -> Option<Vec<Node>> {
    if text.len() > MAX_SPLIT_BYTES {
        return None;
    }
    let mut nodes = Vec::new();
    let mut words = text.split_whitespace();
    while let Some(word) = words.next() {
        let node = match word {
            "pane" => Node::Pane,
            "beside" | "below" => {
                let ratio = words
                    .next()?
                    .parse::<f32>()
                    .ok()
                    .filter(|ratio| ratio.is_finite())?;
                let axis = if word == "beside" {
                    SplitAxis::Vertical
                } else {
                    SplitAxis::Horizontal
                };
                Node::Split(axis, session_state::clamp_ratio(ratio))
            }
            _ => return None,
        };
        nodes.push(node);
        if nodes.len() > 2 * MAX_PANES {
            return None;
        }
    }
    Some(nodes)
}

/// The tree a `split` text describes, with `panes` as its leaves in order. `None` if the
/// text is not valid, has another number of panes or nests deeper than allowed. Built from
/// the end without recursion, so a hostile text cannot exhaust the stack.
fn build_tree(text: &str, mut panes: Vec<PaneSnap>) -> Option<Tree> {
    let nodes = split_nodes(text)?;
    let leaves = nodes
        .iter()
        .filter(|node| matches!(node, Node::Pane))
        .count();
    if leaves == 0 || leaves != panes.len() {
        return None;
    }
    let mut stack: Vec<(Tree, usize)> = Vec::new();
    for node in nodes.into_iter().rev() {
        match node {
            Node::Pane => stack.push((Tree::from(panes.pop()?), 0)),
            Node::Split(axis, ratio) => {
                let (a, depth_a) = stack.pop()?;
                let (b, depth_b) = stack.pop()?;
                let depth = depth_a.max(depth_b) + 1;
                if depth > MAX_DEPTH {
                    return None;
                }
                stack.push((
                    Tree::Split {
                        axis,
                        ratio,
                        a: Box::new(a),
                        b: Box::new(b),
                    },
                    depth,
                ));
            }
        }
    }
    let (tree, _) = stack.pop()?;
    stack.is_empty().then_some(tree)
}

// ---------------------------------------------------------------------------
// The file
// ---------------------------------------------------------------------------

/// `layouts.toml` next to the config file (`$XDG_CONFIG_HOME/patina/`).
pub fn path_beside(config_file: &Path) -> PathBuf {
    config_file.with_file_name("layouts.toml")
}

/// What was wrong with a layout that was left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Fault {
    Name,
    Duplicate,
    Empty,
    Size,
    Split,
    Text,
    Host,
    Value,
    /// `window` numbers that do not start at 1 and go up one by one.
    Windows,
}

impl Fault {
    fn reason(self) -> &'static str {
        match self {
            Fault::Name => tr("name missing, empty or too long"),
            Fault::Duplicate => tr("name used twice"),
            Fault::Empty => tr("no tabs"),
            Fault::Size => tr("too many tabs or panes"),
            Fault::Split => tr("split does not fit the panes"),
            Fault::Text => tr("a tab, pane or profile name that is not valid"),
            Fault::Host => tr("a host or user name that is not valid"),
            Fault::Value => tr("a value of the wrong kind"),
            Fault::Windows => tr("window numbers out of order"),
        }
    }
}

/// A pane as it was read, before it is checked.
#[derive(Default)]
struct RawPane {
    cwd: Option<Value>,
    name: Option<Value>,
    profile: Option<Value>,
    excluded: Option<Value>,
    host: Option<Value>,
    user: Option<Value>,
    connect: Option<Value>,
    seen: HashSet<String>,
}

/// A tab as it was read, before it is checked.
#[derive(Default)]
struct RawTab {
    name: Option<Value>,
    color: Option<Value>,
    pinned: Option<Value>,
    protected: Option<Value>,
    focus: Option<Value>,
    split: Option<Value>,
    window: Option<Value>,
    shown: Option<Value>,
    panes: Vec<RawPane>,
    seen: HashSet<String>,
}

/// A layout as it was read, before it is checked.
#[derive(Default)]
struct RawLayout {
    name: Option<Value>,
    active: Option<Value>,
    tabs: Vec<RawTab>,
    /// Panes read over all tabs.
    panes: usize,
    /// More tabs or panes than allowed: the rest was not kept, the layout is left out.
    oversized: bool,
    seen: HashSet<String>,
}

/// Where the keys of the following lines go.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Before the first entry.
    Outside,
    Layout,
    Tab,
    Pane,
    /// Keys of an unknown or dropped section.
    Skip,
}

/// The dotted headers of the file, which the shared line parser does not know.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Nested {
    Tab,
    Pane,
}

fn nested_header(line: &str) -> Option<Nested> {
    let (name, rest) = line.trim().strip_prefix("[[")?.split_once("]]")?;
    let rest = rest.trim_start();
    if !(rest.is_empty() || rest.starts_with('#')) {
        return None;
    }
    match name.trim() {
        "layout.tab" => Some(Nested::Tab),
        "layout.tab.pane" => Some(Nested::Pane),
        _ => None,
    }
}

/// The result of reading the file text.
#[derive(Debug, Default, PartialEq)]
pub struct Parsed {
    pub layouts: Layouts,
    /// What could not be used (`entries`: `[[layout]]` entries seen).
    report: config::FileReport<Fault>,
}

impl Parsed {
    /// Whether rewriting the file would drop anything it holds.
    pub fn lossy(&self) -> bool {
        self.report.lossy()
    }

    /// How many layouts were left out.
    #[cfg(test)]
    pub fn dropped(&self) -> usize {
        self.report.dropped()
    }

    /// The hints for the user (already translated); empty for a clean file.
    pub fn notices(&self) -> Vec<String> {
        let texts = config::ReportTexts {
            syntax: tr(
                "The layouts file has lines that were not understood; they are ignored ({count}).",
            ),
            unknown: tr(
                "The layouts file has unknown sections or settings; they are ignored ({count}).",
            ),
            faults: tr(
                "Layouts ignored because of problems in the layouts file: {count} ({reasons}).",
            ),
            over_limit: tr("There are more than {count} layouts; the rest is ignored."),
            max: MAX_LAYOUTS,
            kind: Format::Layouts,
        };
        self.report.notices(&texts, Fault::reason)
    }

    /// A line for the log: counts only, never a name, a folder or a host.
    pub fn log_line(&self) -> String {
        self.report.log_line("layouts")
    }
}

/// Reads the text of a layouts file. Never fails: what cannot be used is counted and dropped.
pub fn parse(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    let mut raw: Option<RawLayout> = None;
    let mut place = Place::Outside;
    let mut names: HashSet<String> = HashSet::new();
    for line in text.strip_prefix('\u{feff}').unwrap_or(text).lines() {
        if let Some(nested) = nested_header(line) {
            place = open_nested(nested, place, raw.as_mut(), &mut parsed);
            continue;
        }
        match config::parse_line(line) {
            None if config::is_header_line(line) => {
                // A header that is not understood: the layout before it ends, its keys are skipped.
                finish(&mut raw, &mut parsed, &mut names);
                place = Place::Skip;
                parsed.report.syntax_errors += 1;
            }
            None | Some(Line::ArrayStart(..)) => parsed.report.syntax_errors += 1,
            Some(Line::Blank) => {}
            Some(Line::Table(_)) => {
                finish(&mut raw, &mut parsed, &mut names);
                place = Place::Skip;
                parsed.report.unknown += 1;
            }
            Some(Line::TableArray(name)) => {
                finish(&mut raw, &mut parsed, &mut names);
                if name == "layout" {
                    raw = Some(RawLayout::default());
                    place = Place::Layout;
                } else {
                    place = Place::Skip;
                    parsed.report.unknown += 1;
                }
            }
            Some(Line::Pair(key, value)) => {
                let known = match (place, raw.as_mut()) {
                    (Place::Skip, _) => continue,
                    (Place::Outside, None) if key == "version" => {
                        parsed.report.version(Format::Layouts, &value);
                        true
                    }
                    (Place::Layout, Some(layout)) => layout_pair(layout, key, value),
                    (Place::Tab, Some(layout)) => match layout.tabs.last_mut() {
                        Some(tab) => tab_pair(tab, key, value),
                        None => false,
                    },
                    (Place::Pane, Some(layout)) => {
                        match layout.tabs.last_mut().and_then(|tab| tab.panes.last_mut()) {
                            Some(pane) => pane_pair(pane, key, value),
                            None => false,
                        }
                    }
                    // A setting outside any entry.
                    _ => false,
                };
                if !known {
                    parsed.report.unknown += 1;
                }
            }
        }
    }
    finish(&mut raw, &mut parsed, &mut names);
    parsed
}

/// `[[layout.tab]]` or `[[layout.tab.pane]]`: a new tab or pane of the current layout.
/// Returns where the following keys go.
fn open_nested(
    nested: Nested,
    place: Place,
    layout: Option<&mut RawLayout>,
    parsed: &mut Parsed,
) -> Place {
    let Some(layout) = layout else {
        // A tab or pane without a layout before it (the keys of a skipped section are not counted again).
        if place != Place::Skip {
            parsed.report.unknown += 1;
        }
        return Place::Skip;
    };
    match nested {
        Nested::Tab => {
            if layout.tabs.len() >= MAX_TABS {
                // The layout is left out; what follows is not kept.
                layout.oversized = true;
                return Place::Skip;
            }
            layout.tabs.push(RawTab::default());
            Place::Tab
        }
        Nested::Pane => {
            let Some(tab) = layout.tabs.last_mut() else {
                // A pane right after the layout, before any of its tabs.
                parsed.report.unknown += 1;
                return Place::Skip;
            };
            if layout.panes >= MAX_PANES {
                layout.oversized = true;
                return Place::Skip;
            }
            layout.panes += 1;
            tab.panes.push(RawPane::default());
            Place::Pane
        }
    }
}

/// Takes a key of a `[[layout]]` entry; `false` for an unknown or repeated key.
fn layout_pair(layout: &mut RawLayout, key: String, value: Value) -> bool {
    if !layout.seen.insert(key.clone()) {
        return false;
    }
    let slot = match key.as_str() {
        "name" => &mut layout.name,
        "active" => &mut layout.active,
        _ => return false,
    };
    *slot = Some(value);
    true
}

fn tab_pair(tab: &mut RawTab, key: String, value: Value) -> bool {
    if !tab.seen.insert(key.clone()) {
        return false;
    }
    let slot = match key.as_str() {
        "name" => &mut tab.name,
        "color" => &mut tab.color,
        "pinned" => &mut tab.pinned,
        "protected" => &mut tab.protected,
        "focus" => &mut tab.focus,
        "split" => &mut tab.split,
        "window" => &mut tab.window,
        "shown" => &mut tab.shown,
        _ => return false,
    };
    *slot = Some(value);
    true
}

fn pane_pair(pane: &mut RawPane, key: String, value: Value) -> bool {
    if !pane.seen.insert(key.clone()) {
        return false;
    }
    let slot = match key.as_str() {
        "cwd" => &mut pane.cwd,
        "name" => &mut pane.name,
        "profile" => &mut pane.profile,
        "excluded" => &mut pane.excluded,
        "host" => &mut pane.host,
        "user" => &mut pane.user,
        "connect" => &mut pane.connect,
        _ => return false,
    };
    *slot = Some(value);
    true
}

/// Checks the layout that was just read and keeps or drops it.
fn finish(raw: &mut Option<RawLayout>, parsed: &mut Parsed, names: &mut HashSet<String>) {
    let Some(raw) = raw.take() else {
        return;
    };
    parsed.report.entries += 1;
    let layout = match check_layout(raw) {
        Ok(layout) => layout,
        Err(fault) => {
            *parsed.report.faults.entry(fault).or_insert(0) += 1;
            return;
        }
    };
    if !names.insert(layout.name.to_lowercase()) {
        *parsed.report.faults.entry(Fault::Duplicate).or_insert(0) += 1;
        return;
    }
    if parsed.layouts.list.len() >= MAX_LAYOUTS {
        parsed.report.over_limit += 1;
        return;
    }
    parsed.layouts.list.push(layout);
}

fn check_layout(raw: RawLayout) -> Result<SavedLayout, Fault> {
    let name = match raw.name {
        Some(Value::Str(name)) if name_ok(&name) => name.trim().to_owned(),
        _ => return Err(Fault::Name),
    };
    if raw.oversized {
        return Err(Fault::Size);
    }
    if raw.tabs.is_empty() {
        return Err(Fault::Empty);
    }
    let mut counts: Vec<usize> = Vec::new();
    // Per window, the first of its tabs marked `shown = true`, counted in its tabs.
    let mut wanted: Vec<Option<usize>> = Vec::new();
    let mut tabs = Vec::with_capacity(raw.tabs.len());
    for mut tab in raw.tabs {
        let number = match tab.window.take() {
            None => 1,
            Some(Value::Int(number)) => usize::try_from(number).map_err(|_| Fault::Windows)?,
            Some(_) => return Err(Fault::Value),
        };
        // Window numbers start at 1 and go up one by one, the tabs of a window together.
        let windows = counts.len();
        if number == windows && windows > 0 {
            counts[windows - 1] += 1;
        } else if number == windows + 1 && number <= session_state::MAX_WINDOWS {
            counts.push(1);
            wanted.push(None);
        } else {
            return Err(Fault::Windows);
        }
        if flag(tab.shown.take())? {
            let window = counts.len() - 1;
            wanted[window].get_or_insert(counts[window] - 1);
        }
        tabs.push(check_tab(tab)?);
    }
    pinned_first(&mut tabs, &counts);
    let active = index_value(raw.active, tabs.len())?;
    let mut layout = SavedLayout::new(name, active, tabs);
    if counts.len() > 1 {
        let wanted: Vec<usize> = wanted.into_iter().map(Option::unwrap_or_default).collect();
        layout.shown = shown_of(&counts, active, &wanted);
        layout.windows = counts;
    }
    Ok(layout)
}

/// An optional index below `count` (missing: 0).
fn index_value(value: Option<Value>, count: usize) -> Result<usize, Fault> {
    match value {
        None => Ok(0),
        Some(Value::Int(index)) => usize::try_from(index)
            .ok()
            .filter(|index| *index < count)
            .ok_or(Fault::Value),
        Some(_) => Err(Fault::Value),
    }
}

fn flag(value: Option<Value>) -> Result<bool, Fault> {
    match value {
        None => Ok(false),
        Some(Value::Bool(flag)) => Ok(flag),
        Some(_) => Err(Fault::Value),
    }
}

/// An optional name that must already be clean: `clean` may only trim it. An empty text
/// is no name.
fn clean_name(
    value: Option<Value>,
    clean: fn(&str) -> Option<String>,
) -> Result<Option<String>, Fault> {
    match value {
        None => Ok(None),
        Some(Value::Str(text)) if text.trim().is_empty() => Ok(None),
        Some(Value::Str(text)) => match clean(&text) {
            Some(cleaned) if cleaned == text.trim() => Ok(Some(cleaned)),
            _ => Err(Fault::Text),
        },
        Some(_) => Err(Fault::Value),
    }
}

fn check_tab(raw: RawTab) -> Result<SavedTab, Fault> {
    let name = clean_name(raw.name, crate::panename::sanitize_name)?;
    let color = match raw.color {
        None => None,
        Some(Value::Str(id)) => Some(TabColor::from_id(&id).ok_or(Fault::Value)?),
        Some(_) => return Err(Fault::Value),
    };
    let pinned = flag(raw.pinned)?;
    let protected = flag(raw.protected)?;
    let mut panes = raw
        .panes
        .into_iter()
        .map(check_pane)
        .collect::<Result<Vec<_>, _>>()?;
    let split = match raw.split {
        // Without a split the tab has one pane (it may be described or not).
        None if panes.len() <= 1 => {
            if panes.is_empty() {
                panes.push(PaneSnap::default());
            }
            "pane".to_owned()
        }
        None => return Err(Fault::Split),
        Some(Value::Str(text)) => text,
        Some(_) => return Err(Fault::Value),
    };
    let count = panes.len();
    let tree = build_tree(&split, panes).ok_or(Fault::Split)?;
    let focus = index_value(raw.focus, count)?;
    Ok(SavedTab {
        options: TabOptions {
            name,
            color,
            pinned,
            protected,
        },
        focus,
        tree,
    })
}

fn check_pane(raw: RawPane) -> Result<PaneSnap, Fault> {
    let cwd = match raw.cwd {
        None => None,
        Some(Value::Str(path)) => Some(session_state::valid_cwd(path).ok_or(Fault::Value)?),
        Some(_) => return Err(Fault::Value),
    };
    let name = clean_name(raw.name, crate::panename::sanitize_name)?;
    let profile = clean_name(raw.profile, crate::profiles::sanitize_name)?;
    let excluded = flag(raw.excluded)?;
    let launch = match (raw.host, raw.user, raw.connect) {
        (None, None, None) => None,
        (Some(Value::Str(host)), user, connect) => {
            let user = match user {
                None => None,
                Some(Value::Str(user)) => Some(user),
                Some(_) => return Err(Fault::Value),
            };
            let connect = match connect {
                None => Connect::Ssh,
                Some(Value::Str(id)) => Connect::from_id(&id).ok_or(Fault::Value)?,
                Some(_) => return Err(Fault::Value),
            };
            Some(LaunchSnap::new(&host, user.as_deref(), connect).ok_or(Fault::Host)?)
        }
        // A user or a way to connect without a host.
        _ => return Err(Fault::Host),
    };
    Ok(PaneSnap {
        cwd,
        name,
        launch,
        excluded,
        profile,
    })
}

/// The text of the file for a list of layouts.
#[cfg(any(test, fuzzing))]
pub fn serialize(layouts: &Layouts) -> String {
    serialize_capped(layouts).0
}

/// The notice for `omitted` layouts left out of a full file (see [`serialize_capped`]).
pub fn file_full_text(omitted: usize) -> String {
    count_text(
        omitted,
        "The layouts file is full: 1 layout was not saved. Delete some large layouts.",
        "The layouts file is full: {count} layouts were not saved. Delete some large layouts.",
    )
}

/// The file content, and how many layouts did not fit under [`MAX_FILE_BYTES`] (they are
/// left out, so that a file Patina wrote is always one Patina reads back).
pub fn serialize_capped(layouts: &Layouts) -> (String, usize) {
    let mut omitted = 0;
    let mut out = formats::header_with_version(&(HEADER.join("\n") + "\n"), Format::Layouts);
    for layout in layouts.list.iter().take(MAX_LAYOUTS) {
        let entry = entry_text(layout);
        if out.len() as u64 + entry.len() as u64 > MAX_FILE_BYTES {
            omitted += 1;
        } else {
            out.push_str(&entry);
        }
    }
    (out, omitted)
}

fn entry_text(layout: &SavedLayout) -> String {
    let mut out = String::from("\n[[layout]]\n");
    out.push_str(&format!("name = {}\n", config::quote(&layout.name)));
    out.push_str(&format!("active = {}\n", layout.active));
    // The window of every tab, written only for a layout of several windows.
    let windows: Vec<usize> = layout
        .windows
        .iter()
        .enumerate()
        .flat_map(|(window, &count)| std::iter::repeat_n(window + 1, count))
        .collect();
    // The tabs other windows show, as indexes into `tabs` (the window of `active` shows it).
    let mut start = 0;
    let shown: Vec<usize> = layout
        .windows
        .iter()
        .enumerate()
        .filter_map(|(window, &count)| {
            let first = start;
            start += count;
            layout
                .shown
                .get(window)
                .filter(|&&index| index != 0 && index < count)
                .filter(|_| !(first..start).contains(&layout.active))
                .map(|index| first + index)
        })
        .collect();
    for (index, tab) in layout.tabs.iter().enumerate() {
        out.push_str("\n[[layout.tab]]\n");
        if let Some(window) = windows.get(index) {
            out.push_str(&format!("window = {window}\n"));
        }
        if shown.contains(&index) {
            out.push_str("shown = true\n");
        }
        let options = &tab.options;
        if let Some(name) = &options.name {
            out.push_str(&format!("name = {}\n", config::quote(name)));
        }
        if let Some(color) = options.color {
            out.push_str(&format!("color = {}\n", config::quote(color.id())));
        }
        if options.pinned {
            out.push_str("pinned = true\n");
        }
        if options.protected {
            out.push_str("protected = true\n");
        }
        if tab.focus != 0 {
            out.push_str(&format!("focus = {}\n", tab.focus));
        }
        let (split, leaves) = walk(&tab.tree);
        out.push_str(&format!("split = {}\n", config::quote(&split)));
        for leaf in leaves {
            out.push_str("\n[[layout.tab.pane]]\n");
            pane_text(leaf, &mut out);
        }
    }
    out
}

fn pane_text(leaf: &Tree, out: &mut String) {
    let Tree::Pane {
        cwd,
        name,
        launch,
        excluded,
        profile,
    } = leaf
    else {
        return;
    };
    if let Some(cwd) = cwd {
        out.push_str(&format!("cwd = {}\n", config::quote(cwd)));
    }
    if let Some(name) = name {
        out.push_str(&format!("name = {}\n", config::quote(name)));
    }
    if let Some(profile) = profile {
        out.push_str(&format!("profile = {}\n", config::quote(profile)));
    }
    if *excluded {
        out.push_str("excluded = true\n");
    }
    if let Some(launch) = launch {
        out.push_str(&format!("host = {}\n", config::quote(launch.host())));
        if let Some(user) = launch.user() {
            out.push_str(&format!("user = {}\n", config::quote(user)));
        }
        out.push_str(&format!(
            "connect = {}\n",
            config::quote(launch.connect().id())
        ));
    }
}

/// Outcome of reading the file.
#[derive(Debug, PartialEq)]
pub enum Reload {
    /// There is no file (any more): keep what is there.
    Missing,
    /// The file cannot be used at all: keep the current layouts and show the notice.
    Unusable(String),
    Loaded(Loaded),
}

#[derive(Debug, PartialEq)]
pub struct Loaded {
    /// The layouts of the file (`start` is not in it: empty).
    pub list: Vec<SavedLayout>,
    /// Hints about problems in the file (translated).
    pub notices: Vec<String>,
    /// For the log (counts only), if something was dropped.
    pub log: Option<String>,
}

/// Reads the file at `path`. Never fails and never panics.
pub fn reload_from(path: &Path) -> Reload {
    let text = match config::read_bounded(path, MAX_FILE_BYTES) {
        Ok(Some(text)) => text,
        Ok(None) => return Reload::Missing,
        // A folder that is a file (a broken config folder) holds no layouts file either; saving says so.
        Err(err) if err.kind() == std::io::ErrorKind::NotADirectory => return Reload::Missing,
        Err(err) => {
            log::warn!("the layouts file could not be read: {:?}", err.kind());
            return Reload::Unusable(fill(
                tr("The layouts file could not be read: {error}"),
                &[("error", &err.to_string())],
            ));
        }
    };
    let parsed = parse(&text);
    if parsed.report.syntax_errors > 0 && parsed.report.entries == 0 {
        log::warn!("{}", parsed.log_line());
        return Reload::Unusable(
            tr("The layouts file could not be understood; the layouts stay as they are.")
                .to_owned(),
        );
    }
    let log = parsed.lossy().then(|| parsed.log_line());
    Reload::Loaded(Loaded {
        notices: parsed.notices(),
        log,
        list: parsed.layouts.list,
    })
}

/// Atomic, protected save (see `config::save_protected`): a file whose content could not be
/// kept (also comments of the user's own) is copied to `layouts.toml.bak` first. The file
/// gets mode 600, its folder 700. Also returns how many layouts did not fit into the file.
pub fn save(
    path: &Path,
    layouts: &Layouts,
    backups: &mut config::Backups,
) -> Result<(config::Saved, usize), config::SaveError> {
    let (text, omitted) = serialize_capped(layouts);
    let saved = config::save_protected(
        path,
        Format::Layouts,
        backups,
        MAX_FILE_BYTES,
        |old| {
            let parsed = parse(old);
            parsed.lossy()
                || config::has_own_comments(old, &serialize_capped(&parsed.layouts).0, &HEADER)
        },
        |file| std::io::Write::write_all(file, text.as_bytes()),
    )?;
    Ok((saved, omitted))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_of_one_read_in_the_singular() {
        let texts = || {
            [
                not_started_text(1, 1),
                not_started_text(1, 4),
                not_started_text(2, 4),
                file_full_text(1),
                file_full_text(2),
                crate::snippets::file_full_text(1),
                crate::rules::file::file_full_text(1),
                crate::tunnels::file::file_full_text(1),
                crate::tunnels::file::file_full_text(3),
            ]
        };
        assert_eq!(
            texts(),
            [
                "Could not start the pane.",
                "Could not start 1 of 4 panes.",
                "Could not start 2 of 4 panes.",
                "The layouts file is full: 1 layout was not saved. Delete some large layouts.",
                "The layouts file is full: 2 layouts were not saved. Delete some large layouts.",
                "The snippets file is full: 1 snippet was not saved. Delete some large snippets.",
                "The rules file is full: 1 rule was not saved.",
                "The tunnels file is full: 1 tunnel was not saved.",
                "The tunnels file is full: 3 tunnels were not saved.",
            ]
        );
        crate::i18n::set_language(crate::i18n::Lang::De);
        let german = texts();
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert_eq!(
            german,
            [
                "Das Pane konnte nicht gestartet werden.",
                "1 von 4 Panes konnte nicht gestartet werden.",
                "2 von 4 Panes konnten nicht gestartet werden.",
                "Die Layout-Datei ist voll: 1 Layout wurde nicht gespeichert. Lösche einige große Layouts.",
                "Die Layout-Datei ist voll: 2 Layouts wurden nicht gespeichert. Lösche einige große Layouts.",
                "Die Snippet-Datei ist voll: 1 Snippet wurde nicht gespeichert. Lösche einige große Snippets.",
                "Die Regeldatei ist voll: 1 Regel wurde nicht gespeichert.",
                "Die Tunneldatei ist voll: 1 Tunnel wurde nicht gespeichert.",
                "Die Tunneldatei ist voll: 3 Tunnel wurden nicht gespeichert.",
            ]
        );
    }
    use crate::test_dir::TempDir;
    use std::os::unix::fs::PermissionsExt;

    fn leaf(pane: PaneSnap) -> Tree {
        Tree::from(pane)
    }

    fn pane(cwd: &str, name: Option<&str>) -> PaneSnap {
        PaneSnap {
            cwd: Some(cwd.to_owned()),
            name: name.map(str::to_owned),
            ..PaneSnap::default()
        }
    }

    fn split(axis: SplitAxis, ratio: f32, a: Tree, b: Tree) -> Tree {
        Tree::Split {
            axis,
            ratio,
            a: Box::new(a),
            b: Box::new(b),
        }
    }

    fn host(name: &str, user: Option<&str>, connect: Connect) -> PaneSnap {
        PaneSnap {
            name: Some(name.to_owned()),
            launch: LaunchSnap::new(name, user, connect),
            ..PaneSnap::default()
        }
    }

    /// A layout of two tabs: three panes (one a host pane) and one pane with a profile.
    fn sample(name: &str) -> SavedLayout {
        let tree = split(
            SplitAxis::Vertical,
            0.3,
            leaf(pane("/tmp", Some("build"))),
            split(
                SplitAxis::Horizontal,
                0.7,
                leaf(host("db1", Some("root"), Connect::Tsh)),
                leaf(PaneSnap {
                    excluded: true,
                    ..pane("/", Some("logs"))
                }),
            ),
        );
        SavedLayout {
            windows: Vec::new(),
            shown: Vec::new(),
            id: LayoutId::fresh(),
            name: name.to_owned(),
            active: 1,
            tabs: vec![
                SavedTab {
                    options: TabOptions {
                        name: Some("Dev".into()),
                        color: Some(TabColor::Copper),
                        pinned: true,
                        protected: true,
                    },
                    focus: 2,
                    tree,
                },
                SavedTab {
                    options: TabOptions::default(),
                    focus: 0,
                    tree: leaf(PaneSnap {
                        profile: Some("Work".into()),
                        ..pane("/usr", None)
                    }),
                },
            ],
        }
    }

    fn list_of(layouts: Vec<SavedLayout>) -> Layouts {
        Layouts {
            list: layouts,
            start: String::new(),
        }
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    // --- the model ---

    #[test]
    fn split_texts_build_trees_in_leaf_order() {
        let panes = vec![pane("/a", None), pane("/b", None), pane("/c", None)];
        let tree = build_tree("beside 0.5 pane below 0.25 pane pane", panes).unwrap();
        assert_eq!(
            tree,
            split(
                SplitAxis::Vertical,
                0.5,
                leaf(pane("/a", None)),
                split(
                    SplitAxis::Horizontal,
                    0.25,
                    leaf(pane("/b", None)),
                    leaf(pane("/c", None))
                )
            )
        );
        let (text, leaves) = walk(&tree);
        assert_eq!(text, "beside 0.5 pane below 0.25 pane pane");
        assert_eq!(leaves.len(), 3);
        // Ratios are limited, white space does not matter.
        let tree = build_tree("  below\t5 pane\n pane ", vec![pane("/", None); 2]).unwrap();
        assert!(matches!(tree, Tree::Split { ratio, .. } if ratio == session_state::MAX_RATIO));
        assert_eq!(walk(&tree).0, "below 0.9 pane pane");
    }

    #[test]
    fn broken_split_texts_are_refused() {
        let two = || vec![pane("/", None); 2];
        for bad in [
            "",
            "pane",
            "pane pane",
            "beside pane pane",
            "beside 0.5 pane",
            "beside 0.5 pane pane pane",
            "beside NaN pane pane",
            "beside inf pane pane",
            "beside 0.5 pane window",
            "aside 0.5 pane pane",
        ] {
            assert_eq!(build_tree(bad, two()), None, "{bad:?}");
        }
        assert_eq!(build_tree("pane", vec![]), None);
        // Too deep: refused without exhausting the stack.
        let deep = format!("{}pane", "beside 0.5 pane ".repeat(MAX_DEPTH + 1));
        let many = vec![pane("/", None); MAX_DEPTH + 2];
        assert_eq!(build_tree(&deep, many), None);
        let ok = format!("{}pane", "beside 0.5 pane ".repeat(MAX_DEPTH));
        assert!(build_tree(&ok, vec![pane("/", None); MAX_DEPTH + 1]).is_some());
        let huge = "beside 0.5 ".repeat(100_000);
        assert_eq!(build_tree(&huge, two()), None);
    }

    #[test]
    fn tabs_of_the_session_become_a_layout_and_back() {
        let layout = sample("Work");
        let snapshot = layout.to_snapshot();
        assert_eq!(snapshot.active, 1);
        assert_eq!(snapshot.tabs[0].title, None);
        assert_eq!(snapshot.tabs[0].options, layout.tabs[0].options);
        assert!(snapshot.tabs.iter().all(|tab| tab.group.is_none()));
        // A layout restores like a session: the session's checks change nothing.
        assert_eq!(
            session_state::sanitize(snapshot.clone()),
            Some(snapshot.clone())
        );
        let back = SavedLayout::from_tabs("Work".into(), 1, &snapshot.tabs).unwrap();
        assert_eq!(back.tabs[0].tree, layout.tabs[0].tree);
        assert_eq!(back.tabs[0].focus, 2);
        assert_eq!(back.tabs[0].options, layout.tabs[0].options);
        assert_eq!(back.pane_count(), 4);
        assert_eq!(back.summary(), "2 tabs, 4 panes");
        // Odd values of a live window are cleaned the way the reader checks them.
        let odd = TabSnap {
            title: Some("  t\u{1b}ab  ".into()),
            focus: 9,
            layout: split(
                SplitAxis::Vertical,
                f32::NAN,
                leaf(pane("relative", Some("\u{202e}x"))),
                leaf(PaneSnap {
                    profile: Some("  Wo  rk ".into()),
                    ..pane(&format!("/{}", "a".repeat(5000)), None)
                }),
            ),
            group: Some(session_state::GroupSnap::new(3, "g")),
            options: TabOptions::default(),
        };
        let saved = SavedLayout::from_tabs("x".into(), 7, &[odd]).unwrap();
        assert_eq!(saved.active, 0);
        assert_eq!(saved.tabs[0].focus, 0);
        assert_eq!(saved.tabs[0].options.name.as_deref(), Some("tab"));
        let text = serialize(&list_of(vec![saved.clone()]));
        let parsed = parse(&text);
        assert!(!parsed.lossy(), "{:?}\n{text}", parsed.notices());
        assert_eq!(parsed.layouts.list, [saved]);
    }

    #[test]
    fn too_large_windows_are_not_saved() {
        let tab = |panes: usize| {
            let mut tree = leaf(pane("/", None));
            for _ in 1..panes {
                tree = split(SplitAxis::Vertical, 0.5, leaf(pane("/", None)), tree);
            }
            TabSnap {
                title: None,
                focus: 0,
                layout: tree,
                group: None,
                options: TabOptions::default(),
            }
        };
        assert_eq!(
            SavedLayout::from_tabs("x".into(), 0, &[]),
            Err(SaveProblem::TooLarge)
        );
        let many: Vec<TabSnap> = (0..=MAX_TABS).map(|_| tab(1)).collect();
        assert_eq!(
            SavedLayout::from_tabs("x".into(), 0, &many),
            Err(SaveProblem::TooLarge)
        );
        assert!(SavedLayout::from_tabs("x".into(), 0, &many[..MAX_TABS]).is_ok());
        assert_eq!(
            SavedLayout::from_tabs("x".into(), 0, &[tab(MAX_DEPTH + 2)]),
            Err(SaveProblem::TooLarge),
            "nested too deep"
        );
        let wide: Vec<TabSnap> = (0..5).map(|_| tab(MAX_PANES / 4)).collect();
        assert_eq!(
            SavedLayout::from_tabs("x".into(), 0, &wide),
            Err(SaveProblem::TooLarge)
        );
        assert!(SaveProblem::TooLarge.message().contains("256"));
    }

    #[test]
    fn the_list_adds_renames_and_removes_and_keeps_the_start_layout() {
        let mut layouts = Layouts::default();
        assert_eq!(layouts.add(sample("Work")), Ok(0));
        assert_eq!(layouts.add(sample("work")), Ok(1));
        assert_eq!(layouts.list[1].name, "work 2", "a free name");
        layouts.start = "WORK".into();
        assert!(layouts.is_start(0) && !layouts.is_start(1));
        assert_eq!(
            layouts.start_layout().map(|l| l.name.as_str()),
            Some("Work")
        );
        // Renaming: taken names (any case) and empty names are refused; the start follows.
        assert_eq!(layouts.rename(0, "Work 2"), Err(NameProblem::Taken));
        assert_eq!(layouts.rename(0, " \u{1b} "), Err(NameProblem::Empty));
        assert_eq!(layouts.rename(0, "  Office\tday "), Ok(()));
        assert_eq!(layouts.list[0].name, "Office day");
        assert_eq!(layouts.start, "Office day");
        assert_eq!(layouts.rename(1, "work"), Ok(()));
        assert_eq!(
            layouts.start, "Office day",
            "only the start layout moves it"
        );
        // Removing the start layout leaves none.
        assert!(!layouts.remove(5));
        assert!(layouts.remove(0));
        assert!(layouts.start.is_empty());
        assert_eq!(layouts.start_layout(), None);
        // The list is limited.
        let mut full = list_of((0..MAX_LAYOUTS).map(|i| sample(&format!("l{i}"))).collect());
        assert_eq!(full.add(sample("one more")), Err(SaveProblem::Full));
        full.list.push(sample("extra"));
        full.limited();
        assert_eq!(full.list.len(), MAX_LAYOUTS);
        let long = list_of(vec![sample(&"n".repeat(MAX_NAME_CHARS))]);
        assert!(long.free_name(&"n".repeat(MAX_NAME_CHARS)).chars().count() <= MAX_NAME_CHARS);
        assert_eq!(Layouts::default().free_name("\u{7}"), "New layout");
    }

    // --- the start ---

    #[test]
    fn start_modes_choose_layout_and_session() {
        let mut layouts = list_of(vec![sample("Work")]);
        layouts.start = "Work".into();
        let work = layouts.get("Work");
        let plan = |mode, first, restore| start(mode, &layouts, first, restore);
        // The last session (default): as before, the layout is not used.
        assert_eq!(
            plan(OnStart::Session, true, true),
            Start {
                layout: None,
                session: true,
                notice: None
            }
        );
        assert!(!plan(OnStart::Session, true, false).session);
        // The start layout alone.
        let only = plan(OnStart::Layout, true, true);
        assert_eq!((only.layout, only.session), (work, false));
        // Both: the layout, then the rest of the session (if the session is remembered).
        let both = plan(OnStart::Both, true, true);
        assert_eq!((both.layout, both.session), (work, true));
        let both = plan(OnStart::Both, true, false);
        assert_eq!((both.layout, both.session), (work, false));
        // A second window starts fresh: no start layout there, whatever the mode.
        for mode in [OnStart::Layout, OnStart::Both] {
            assert_eq!(plan(mode, false, true).layout, None);
            assert_eq!(plan(mode, false, true).notice, None);
        }
        // A start layout that is gone, or none chosen: a hint, the start as without one.
        layouts.start = "Gone".into();
        let missing = start(OnStart::Layout, &layouts, true, true);
        assert_eq!((missing.layout, missing.session), (None, true));
        assert!(missing.notice.unwrap().contains("Gone"));
        layouts.start.clear();
        assert!(start(OnStart::Both, &layouts, true, false).notice.is_some());
    }

    #[test]
    fn keeping_tabs_moves_the_active_one_along() {
        let snapshot = sample("x").to_snapshot();
        let mut three = snapshot.clone();
        three.tabs.push(snapshot.tabs[0].clone());
        three.active = 2;
        let kept = three.clone().keep_tabs(&[false, true, true]);
        assert_eq!((kept.tabs.len(), kept.active), (2, 1));
        let kept = three.clone().keep_tabs(&[true, true, false]);
        assert_eq!(
            (kept.tabs.len(), kept.active),
            (2, 0),
            "the active tab is left out"
        );
        let kept = three.clone().keep_tabs(&[false]);
        assert_eq!(
            (kept.tabs.len(), kept.active),
            (2, 1),
            "missing entries are kept"
        );
        assert!(three.keep_tabs(&[false; 3]).tabs.is_empty());
    }

    // --- the file ---

    #[test]
    fn the_file_round_trips_everything() {
        let mut odd = sample("Quote \"q\" and \\ back — 日本");
        if let Tree::Pane { cwd, name, .. } = &mut odd.tabs[1].tree {
            *cwd = Some("/tmp/a \"b\" # c\\d".into());
            *name = Some("[[layout]] # not a header".into());
        }
        let layouts = list_of(vec![sample("Work"), odd]);
        let text = serialize(&layouts);
        let parsed = parse(&text);
        assert!(!parsed.lossy(), "{:?}\n{text}", parsed.notices());
        assert_eq!(parsed.layouts.list, layouts.list);
        // A second round gives the same text.
        assert_eq!(serialize(&parsed.layouts), text);
        // Only host, user and ssh/tsh of a host pane: no command line.
        assert!(
            text.contains("host = \"db1\"\nuser = \"root\"\nconnect = \"tsh\"\n"),
            "{text}"
        );
        assert!(text.contains("split = \"beside 0.3 pane below 0.7 pane pane\"\n"));
        assert!(text.contains("[[layout.tab.pane]]\ncwd = \"/tmp\"\nname = \"build\"\n"));
        assert!(text.contains("color = \"copper\"\npinned = true\nprotected = true\nfocus = 2\n"));
    }

    #[test]
    fn hand_written_layouts_are_read() {
        let text = "# mine\n[[layout]]\nname = 'Ops'   # comment\n\n[[layout.tab]]\nname = \"Logs\"\n\
                    [[layout.tab]]\nsplit = \"below 0.5 pane pane\"\n[[ layout.tab.pane ]]\nhost = \"web01\"\n\
                    [[layout.tab.pane]]\ncwd = '/var/log'\n\n[[layout]]\nname = \"Empty tab\"\n[[layout.tab]]\n";
        let parsed = parse(text);
        assert!(!parsed.lossy(), "{:?}", parsed.notices());
        let [ops, empty] = &parsed.layouts.list[..] else {
            panic!("{:?}", parsed.layouts.list);
        };
        assert_eq!(ops.name, "Ops");
        assert_eq!(ops.tabs.len(), 2);
        assert_eq!(ops.tabs[0].options.name.as_deref(), Some("Logs"));
        assert_eq!(ops.tabs[0].tree, leaf(PaneSnap::default()));
        let Tree::Split { a, b, .. } = &ops.tabs[1].tree else {
            panic!()
        };
        assert!(matches!(&**a, Tree::Pane { launch: Some(launch), .. }
            if launch.host() == "web01" && launch.user().is_none() && launch.connect() == Connect::Ssh));
        assert!(
            matches!(&**b, Tree::Pane { cwd: Some(cwd), launch: None, .. } if cwd == "/var/log")
        );
        assert_eq!(empty.tabs.len(), 1);
        // A BOM and Windows line ends are fine.
        let parsed = parse(&format!("\u{feff}{}", text.replace('\n', "\r\n")));
        assert_eq!(parsed.layouts.list.len(), 2);
    }

    #[test]
    fn broken_layouts_are_dropped_and_counted_never_a_crash() {
        let tab = "[[layout.tab]]\n";
        let entry = |name: &str, body: &str| format!("[[layout]]\nname = \"{name}\"\n{body}");
        let text = [
            entry("ok", tab),
            entry("", tab),
            "[[layout]]\n[[layout.tab]]\n".to_owned(),
            entry(&"n".repeat(MAX_NAME_CHARS + 1), tab),
            entry("tabless", ""),
            entry("OK", tab),
            entry(
                "bad split",
                "[[layout.tab]]\nsplit = \"beside 0.5 pane\"\n[[layout.tab.pane]]\n",
            ),
            entry(
                "two panes",
                "[[layout.tab]]\n[[layout.tab.pane]]\n[[layout.tab.pane]]\n",
            ),
            entry(
                "bad cwd",
                "[[layout.tab]]\n[[layout.tab.pane]]\ncwd = \"relative\"\n",
            ),
            entry(
                "bad host",
                "[[layout.tab]]\n[[layout.tab.pane]]\nhost = \"-oProxyCommand=x\"\n",
            ),
            entry(
                "bad user",
                "[[layout.tab]]\n[[layout.tab.pane]]\nhost = \"a\"\nuser = \"-l\"\n",
            ),
            entry(
                "user only",
                "[[layout.tab]]\n[[layout.tab.pane]]\nuser = \"root\"\n",
            ),
            entry(
                "bad connect",
                "[[layout.tab]]\n[[layout.tab.pane]]\nhost = \"a\"\nconnect = \"rsh\"\n",
            ),
            entry(
                "bad pane name",
                "[[layout.tab]]\n[[layout.tab.pane]]\nname = \"a\\u001Bb\"\n",
            ),
            entry("bad color", "[[layout.tab]]\ncolor = \"Red!\"\n"),
            entry("bad flag", "[[layout.tab]]\npinned = \"yes\"\n"),
            entry("bad focus", "[[layout.tab]]\nfocus = 1\n"),
            entry("bad active", "active = 1\n[[layout.tab]]\n"),
            entry("negative", "active = -1\n[[layout.tab]]\n"),
            entry(
                "bad profile",
                "[[layout.tab]]\n[[layout.tab.pane]]\nprofile = \"a\\u0007\"\n",
            ),
            entry("last", tab),
        ]
        .concat();
        let parsed = parse(&text);
        let names: Vec<&str> = parsed
            .layouts
            .list
            .iter()
            .map(|l| l.name.as_str())
            .collect();
        assert_eq!(names, ["ok", "last"]);
        assert_eq!(parsed.dropped(), 19);
        assert!(parsed.lossy());
        let notices = parsed.notices().join("\n");
        assert!(notices.contains("19"), "{notices}");
        // Notices and the log line never contain a name, a folder or a host.
        for secret in ["tabless", "relative", "ProxyCommand", "bad host", "last"] {
            assert!(
                !notices.contains(secret) && !parsed.log_line().contains(secret),
                "{secret}"
            );
        }
    }

    #[test]
    fn unknown_sections_keys_and_misplaced_entries_are_counted() {
        // The version line is no unknown key, a stray key before the first entry is.
        let text = "version = 1\nstray = 1\n[[layout.tab]]\nname = \"orphan\"\n[[layout]]\nname = \"a\"\ncolor = \"x\"\n\
                    name = \"again\"\n[[layout.tab.pane]]\n[[layout.tab]]\nextra = 1\n[[layout.tab.pane]]\nshell = \"/bin/sh\"\n\
                    nonsense\n[other]\nx = 1\n[[layout.tab]]\n[[snippet]]\nname = \"s\"\n[[layout]]\nname = \"b\"\n[[layout.tab]]\n\
                    split = \"\"\"\n";
        let parsed = parse(text);
        // "a" keeps its tab (a pane before it is not counted for it); the broken split
        // line of "b" is ignored, so its tab has one pane.
        let names: Vec<&str> = parsed
            .layouts
            .list
            .iter()
            .map(|l| l.name.as_str())
            .collect();
        assert_eq!(names, ["a", "b"]);
        assert_eq!(parsed.layouts.list[0].tabs.len(), 1);
        assert_eq!(parsed.layouts.list[0].pane_count(), 1);
        assert_eq!(parsed.report.syntax_errors, 2);
        assert_eq!(parsed.report.unknown, 9);
        assert!(parsed.lossy());
        assert_eq!(parsed.notices().len(), 2);
    }

    #[test]
    fn limits_hold_and_duplicates_keep_the_first() {
        // Too many tabs or panes: the layout is left out, the next one is read again.
        let mut text = String::from("[[layout]]\nname = \"tabs\"\n");
        text.push_str(&"[[layout.tab]]\n[[layout.tab.pane]]\n".repeat(MAX_TABS + 1));
        text.push_str("[[layout]]\nname = \"panes\"\n[[layout.tab]]\n");
        text.push_str(&"[[layout.tab.pane]]\n".repeat(MAX_PANES + 1));
        text.push_str("[[layout]]\nname = \"fine\"\n[[layout.tab]]\n");
        let parsed = parse(&text);
        let names: Vec<&str> = parsed
            .layouts
            .list
            .iter()
            .map(|l| l.name.as_str())
            .collect();
        assert_eq!(names, ["fine"]);
        assert_eq!(parsed.report.faults.get(&Fault::Size), Some(&2));
        // As many as allowed still load.
        let mut text = String::from("[[layout]]\nname = \"max\"\n");
        for _ in 0..MAX_TABS {
            text.push_str(
                "[[layout.tab]]\nsplit = \"beside 0.5 pane below 0.5 pane beside 0.5 pane pane\"\n",
            );
            text.push_str(&"[[layout.tab.pane]]\n".repeat(4));
        }
        let parsed = parse(&text);
        assert!(!parsed.lossy(), "{:?}", parsed.notices());
        assert_eq!(parsed.layouts.list[0].pane_count(), MAX_TABS * 4);
        const { assert!(MAX_TABS * 4 == MAX_PANES) };
        // The list is capped; a duplicate (any case) keeps the first and does not count.
        let mut text = String::new();
        for i in 0..MAX_LAYOUTS + 3 {
            text.push_str(&format!("[[layout]]\nname = \"l{i}\"\n[[layout.tab]]\n"));
        }
        text.push_str("[[layout]]\nname = \"L0\"\n[[layout.tab]]\n");
        let parsed = parse(&text);
        assert_eq!(parsed.layouts.list.len(), MAX_LAYOUTS);
        assert_eq!(parsed.report.over_limit, 3);
        assert_eq!(parsed.report.faults.get(&Fault::Duplicate), Some(&1));
        assert!(parsed.notices().iter().any(|n| n.contains("100")));
    }

    #[test]
    fn garbage_never_panics() {
        for text in [
            "\u{0}\u{1}\u{2}".to_owned(),
            "[[".to_owned(),
            "[[layout]]\nname = ".to_owned(),
            "[[layout.tab.pane]]\n".repeat(1000),
            "[[layout]]\n[[layout.tab.pane]]\n[[layout.tab]]\n".to_owned(),
            "[[layout]]\nname=\"a\"\n[[layout.tab]]\nsplit = \"beside 1e40 pane pane\"\n"
                .to_owned(),
            format!(
                "[[layout]]\nname=\"a\"\n[[layout.tab]]\nsplit = \"{}\"\n",
                "below 0.5 ".repeat(5000)
            ),
            "\"\"\"".repeat(1000),
        ] {
            let parsed = parse(&text);
            let _ = serialize(&parsed.layouts);
        }
    }

    #[test]
    fn an_empty_or_comment_only_file_has_no_layouts() {
        for text in ["", "\n", "# a note\n", &serialize(&Layouts::default())] {
            let parsed = parse(text);
            assert!(parsed.layouts.list.is_empty() && !parsed.lossy());
            assert!(parsed.notices().is_empty());
        }
    }

    #[test]
    fn saving_is_private_atomic_and_protected() {
        let temp = TempDir::new();
        let path = temp.0.join("patina").join("layouts.toml");
        let layouts = list_of(vec![sample("Work")]);
        let mut backups = config::Backups::default();
        assert_eq!(
            save(&path, &layouts, &mut backups).unwrap(),
            (config::Saved::Written, 0)
        );
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        match reload_from(&path) {
            Reload::Loaded(loaded) => {
                assert_eq!(loaded.list, layouts.list);
                assert!(loaded.notices.is_empty() && loaded.log.is_none());
            }
            other => panic!("{other:?}"),
        }
        let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(leftovers, ["layouts.toml"]);
        // Patina's own file needs no backup; one with a comment of the user's own does.
        assert_eq!(
            save(&path, &layouts, &mut backups).unwrap(),
            (config::Saved::Written, 0)
        );
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str("# my note\n");
        std::fs::write(&path, &text).unwrap();
        let backup = temp.0.join("patina").join("layouts.toml.bak");
        assert_eq!(
            save(&path, &layouts, &mut backups).unwrap(),
            (config::Saved::BackedUp(backup.clone()), 0)
        );
        assert!(std::fs::read_to_string(&backup)
            .unwrap()
            .contains("my note"));
        assert_eq!(mode(&backup), 0o600);
        // A broken layout is kept in the backup too; a second backup in the same run is refused.
        std::fs::write(&path, "[[layout]]\nname = \"\"\n[[layout.tab]]\n").unwrap();
        assert!(matches!(
            save(&path, &layouts, &mut backups),
            Err(config::SaveError::BackupInUse(_))
        ));
        // A symbolic link in the way is replaced, not followed.
        let target = temp.0.join("target.txt");
        std::fs::write(&target, "keep").unwrap();
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        save(&path, &layouts, &mut config::Backups::default()).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
        assert_eq!(mode(&path), 0o600);
    }

    #[test]
    fn reading_broken_files_gives_notices_never_a_crash() {
        let temp = TempDir::new();
        let path = temp.0.join("layouts.toml");
        assert_eq!(reload_from(&path), Reload::Missing);
        std::fs::write(
            &path,
            "[[layout]]\nname = \"good\"\n[[layout.tab]]\n[[layout]]\nname = \"\"\n[[layout.tab]]\n",
        )
        .unwrap();
        match reload_from(&path) {
            Reload::Loaded(loaded) => {
                assert_eq!(loaded.list.len(), 1);
                assert_eq!(loaded.notices.len(), 1);
                assert!(loaded.log.is_some());
            }
            other => panic!("{other:?}"),
        }
        // Not understood at all: unusable, the caller keeps its layouts.
        std::fs::write(&path, "this is not toml\nat all\n").unwrap();
        assert!(matches!(reload_from(&path), Reload::Unusable(_)));
        // Not UTF-8, too large.
        std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        assert!(matches!(reload_from(&path), Reload::Unusable(_)));
        std::fs::write(&path, vec![b'#'; (MAX_FILE_BYTES + 10) as usize]).unwrap();
        assert!(matches!(reload_from(&path), Reload::Unusable(_)));
        // A FIFO gives up at once instead of waiting for a writer.
        std::fs::remove_file(&path).unwrap();
        config::make_fifo(&path);
        let (done, finished) = std::sync::mpsc::channel();
        let reader = path.clone();
        std::thread::spawn(move || {
            let _ = done.send(matches!(reload_from(&reader), Reload::Unusable(_)));
        });
        assert_eq!(
            finished.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(true)
        );
        // A directory instead of a file does not crash either.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(matches!(
            reload_from(&path),
            Reload::Unusable(_) | Reload::Missing
        ));
    }

    #[test]
    fn the_writer_never_exceeds_the_limit() {
        // Large layouts (long folders in every pane): the writer leaves out what does not fit.
        let long = format!("/{}", "d".repeat(4000));
        let big = |name: String| {
            let tabs = (0..8)
                .map(|_| {
                    let mut tree = leaf(pane(&long, None));
                    for _ in 1..32 {
                        tree = split(SplitAxis::Vertical, 0.5, leaf(pane(&long, None)), tree);
                    }
                    SavedTab {
                        options: TabOptions::default(),
                        focus: 0,
                        tree,
                    }
                })
                .collect();
            SavedLayout {
                windows: Vec::new(),
                shown: Vec::new(),
                id: LayoutId::fresh(),
                name,
                active: 0,
                tabs,
            }
        };
        let layouts = list_of((0..3).map(|i| big(format!("big {i}"))).collect());
        let (text, omitted) = serialize_capped(&layouts);
        assert!(
            omitted > 0 && text.len() as u64 <= MAX_FILE_BYTES,
            "{omitted}"
        );
        let parsed = parse(&text);
        assert!(!parsed.lossy());
        assert_eq!(parsed.layouts.list.len(), 3 - omitted);
        // Saving says how many did not fit.
        let temp = TempDir::new();
        let path = temp.0.join("layouts.toml");
        let (_, not_saved) = save(&path, &layouts, &mut config::Backups::default()).unwrap();
        assert_eq!(not_saved, omitted);
    }

    #[test]
    fn tab_colours_and_pins_read_and_write() {
        for color in TabColor::ALL {
            assert_eq!(TabColor::from_id(color.id()), Some(color));
            // The same ids as in the session file.
            assert_eq!(
                serde_json::to_string(&color).unwrap(),
                format!("\"{}\"", color.id())
            );
        }
        assert_eq!(TabColor::from_id("Copper"), None);
        assert_eq!(TabColor::from_id("purple"), None);
        // An unknown colour drops the layout (counted), like any other doubtful value.
        let text = "[[layout]]\nname = \"a\"\n[[layout.tab]]\ncolor = \"purple\"\n\
                    [[layout]]\nname = \"b\"\n[[layout.tab]]\ncolor = \"blue\"\n";
        let parsed = parse(text);
        assert_eq!(parsed.dropped(), 1);
        assert_eq!(parsed.layouts.list.len(), 1);
        assert_eq!(
            parsed.layouts.list[0].tabs[0].options.color,
            Some(TabColor::Blue)
        );
        // Pinned tabs come first: one after an unpinned tab is read as not pinned.
        let text = "[[layout]]\nname = \"p\"\n[[layout.tab]]\npinned = true\n[[layout.tab]]\n\
                    [[layout.tab]]\npinned = true\nprotected = true\n";
        let tabs = &parse(text).layouts.list[0].tabs;
        let pins: Vec<(bool, bool)> = tabs
            .iter()
            .map(|tab| (tab.options.pinned, tab.options.protected))
            .collect();
        assert_eq!(pins, [(true, false), (false, false), (false, true)]);
        // Saving a window keeps the options and the same rule.
        let tab = |pinned: bool| TabSnap {
            title: None,
            focus: 0,
            layout: leaf(pane("/", None)),
            group: None,
            options: TabOptions {
                name: Some("  n\u{1b}  ".into()),
                color: Some(TabColor::Red),
                pinned,
                protected: true,
            },
        };
        let saved = SavedLayout::from_tabs("w".into(), 0, &[tab(false), tab(true)]).unwrap();
        let options: Vec<&TabOptions> = saved.tabs.iter().map(|tab| &tab.options).collect();
        assert!(options
            .iter()
            .all(|options| options.name.as_deref() == Some("n")
                && options.color == Some(TabColor::Red)
                && options.protected
                && !options.pinned));
        // A group tab without a name keeps its title as its name.
        let group = TabSnap {
            title: Some("db (1/2)".into()),
            options: TabOptions::default(),
            ..tab(false)
        };
        let saved = SavedLayout::from_tabs("g".into(), 0, &[group]).unwrap();
        assert_eq!(saved.tabs[0].options.name.as_deref(), Some("db (1/2)"));
    }

    #[test]
    fn the_path_is_next_to_the_config_file() {
        assert_eq!(
            path_beside(Path::new("/a/b/config.toml")),
            Path::new("/a/b/layouts.toml")
        );
    }

    /// The text of a layout "Two" whose tabs are in the windows `numbers` (`None`: no key).
    fn windowed_text(numbers: &[Option<&str>]) -> String {
        windowed_text_active(numbers, 0)
    }

    fn windowed_text_active(numbers: &[Option<&str>], active: usize) -> String {
        let mut text = format!("[[layout]]\nname = \"Two\"\nactive = {active}\n");
        for number in numbers {
            text.push_str("\n[[layout.tab]]\n");
            if let Some(number) = number {
                text.push_str(&format!("window = {number}\n"));
            }
        }
        text
    }

    #[test]
    fn a_layout_of_several_windows_reads_back() {
        let parsed = parse(&windowed_text_active(
            &[None, Some("1"), Some("2"), Some("2"), Some("3")],
            3,
        ));
        assert!(
            parsed.report.faults.is_empty(),
            "{:?}",
            parsed.report.faults
        );
        let layout = &parsed.layouts.list[0];
        assert_eq!(layout.windows, [2, 2, 1]);
        assert_eq!(layout.summary(), "3 windows, 5 tabs, 5 panes");
        assert_eq!(windows_text(1), "1 window");
        crate::i18n::set_language(crate::i18n::Lang::De);
        let german = (windows_text(1), windows_text(3));
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert_eq!(german, ("1 Fenster".to_owned(), "3 Fenster".to_owned()));
        let text = serialize(&parsed.layouts);
        assert_eq!(text.matches("window = 2").count(), 2, "{text}");
        assert_eq!(parse(&text).layouts, parsed.layouts);
        // Opened, each window shows its tab: the active one in its window, else the first.
        let snapshot = layout.to_snapshot();
        assert_eq!(snapshot.window_counts(), [2, 2, 1]);
        let shown: Vec<usize> = snapshot.windows.iter().map(|w| w.active).collect();
        assert_eq!((snapshot.active, shown), (0, vec![0, 1, 0]));
        assert_eq!(
            session_state::sanitize(snapshot.clone()),
            Some(snapshot.clone())
        );
        // Saved from the windows again: the same layout.
        let back = SavedLayout::from_snapshot("Two".into(), &snapshot).unwrap();
        assert_eq!(back.windows, layout.windows);
        // One window: no window keys (the file of a layout of one window stays as it was).
        let one = parse(&windowed_text(&[Some("1"), None]));
        assert!(one.layouts.list[0].windows.is_empty());
        assert!(!serialize(&one.layouts).contains("window = "));
    }

    #[test]
    fn every_window_of_a_layout_keeps_the_tab_it_showed() {
        // Window 1 shows its second tab, window 2 its third, window 3 its first.
        let tab = sample("x").tabs[1].clone();
        let mut snapshot = SavedLayout::new("Three".into(), 0, vec![tab; 6]).to_snapshot();
        snapshot = snapshot.with_windows(
            [(2, 1), (3, 2), (1, 0)]
                .into_iter()
                .map(|(tabs, active)| WindowSnap {
                    tabs,
                    active,
                    ..WindowSnap::default()
                })
                .collect(),
        );
        snapshot.active = 1;
        let layout = SavedLayout::from_snapshot("Three".into(), &snapshot).unwrap();
        assert_eq!((layout.active, layout.shown.clone()), (1, vec![0, 2, 0]));
        let list = Layouts {
            list: vec![layout.clone()],
            ..Layouts::default()
        };
        let text = serialize(&list);
        assert_eq!(text.matches("\nshown = true").count(), 1, "{text}");
        let back = parse(&text);
        assert!(back.report.faults.is_empty(), "{:?}", back.report.faults);
        assert_eq!(back.layouts, list);
        let opened = back.layouts.list[0].to_snapshot();
        let shown: Vec<usize> = opened.windows.iter().map(|w| w.active).collect();
        assert_eq!((opened.active, shown), (1, vec![1, 2, 0]));
        // Every window showing its first tab keeps nothing; a mark in the window of
        // `active`, a second mark and a mark that is not `true` change nothing.
        let first = SavedLayout::from_snapshot(
            "Three".into(),
            &opened.clone().with_windows(
                opened
                    .windows
                    .iter()
                    .map(|w| WindowSnap {
                        active: 0,
                        ..w.clone()
                    })
                    .collect(),
            ),
        );
        assert!(first.unwrap().shown.is_empty());
        let text = "[[layout]]\nname = \"Two\"\nactive = 1\n\
                    [[layout.tab]]\nwindow = 1\n[[layout.tab]]\nwindow = 1\n\
                    [[layout.tab]]\nwindow = 2\nshown = false\n\
                    [[layout.tab]]\nwindow = 2\nshown = true\n\
                    [[layout.tab]]\nwindow = 2\nshown = true\n";
        let marked = parse(text);
        assert!(
            marked.report.faults.is_empty(),
            "{:?}",
            marked.report.faults
        );
        assert_eq!(marked.layouts.list[0].shown, [0, 1]);
        let wrong = parse(&text.replace("shown = false", "shown = 1"));
        assert_eq!(wrong.report.faults.get(&Fault::Value), Some(&1));
    }

    #[test]
    fn pinned_tabs_of_later_windows_stay_pinned_when_saved_again() {
        let text = "[[layout]]\nname = \"Two\"\n[[layout.tab]]\nwindow = 1\n\
                    [[layout.tab]]\nwindow = 2\npinned = true\n[[layout.tab]]\nwindow = 2\n";
        let parsed = parse(text);
        assert!(
            parsed.report.faults.is_empty(),
            "{:?}",
            parsed.report.faults
        );
        let layout = &parsed.layouts.list[0];
        assert!(layout.tabs[1].options.pinned);
        let back = SavedLayout::from_snapshot("Two".into(), &layout.to_snapshot()).unwrap();
        assert_eq!(back.windows, [1, 2]);
        assert!(
            back.tabs[1].options.pinned,
            "the first tab of window 2 stays pinned"
        );
        assert!(!back.tabs[2].options.pinned);
        let again = parse(&serialize(&Layouts {
            list: vec![back.clone()],
            ..Layouts::default()
        }));
        assert_eq!(again.layouts.list, [back]);
    }

    #[test]
    fn window_numbers_out_of_order_leave_the_layout_out() {
        for numbers in [
            vec![Some("2")],
            vec![Some("0")],
            vec![Some("-1")],
            vec![None, Some("3"), Some("3")],
            vec![Some("1"), Some("2"), Some("1")],
        ] {
            let parsed = parse(&windowed_text(&numbers));
            assert!(parsed.layouts.list.is_empty(), "{numbers:?}");
            assert_eq!(
                parsed.report.faults.get(&Fault::Windows),
                Some(&1),
                "{numbers:?}"
            );
        }
        let wrong = parse(&windowed_text(&[Some("\"1\""), None, None]));
        assert_eq!(wrong.report.faults.get(&Fault::Value), Some(&1));
        // At most `MAX_WINDOWS` windows.
        let many: Vec<String> = (1..=session_state::MAX_WINDOWS + 1)
            .map(|n| n.to_string())
            .collect();
        let numbers: Vec<Option<&str>> = many.iter().map(|n| Some(n.as_str())).collect();
        assert_eq!(
            parse(&windowed_text(&numbers))
                .report
                .faults
                .get(&Fault::Windows),
            Some(&1)
        );
        let fits = &numbers[..session_state::MAX_WINDOWS];
        assert_eq!(
            parse(&windowed_text(fits)).layouts.list[0].windows.len(),
            session_state::MAX_WINDOWS
        );
    }

    #[test]
    fn pinned_tabs_come_first_in_every_window_of_a_layout() {
        let text = "[[layout]]\nname = \"P\"\n\n[[layout.tab]]\n\n[[layout.tab]]\nwindow = 2\npinned = true\n\n[[layout.tab]]\nwindow = 2\n";
        let parsed = parse(text);
        let pins: Vec<bool> = parsed.layouts.list[0]
            .tabs
            .iter()
            .map(|tab| tab.options.pinned)
            .collect();
        assert_eq!(pins, [false, true, false]);
    }
}
