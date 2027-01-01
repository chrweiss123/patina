// SPDX-License-Identifier: GPL-3.0-or-later
//! Remembering the window layout between runs (not to be confused with
//! `session.rs`, which wraps the PTY).
//!
//! What is stored: the tabs (order and which one is active), each tab's split
//! tree (axis and ratio of every split) and, per pane, its working directory,
//! its name and whether it is excluded from broadcast. Host panes also keep
//! their connection ([`LaunchSnap`]: host, optional user, ssh or tsh), and tabs
//! of a host group their fixed title and their group ([`GroupSnap`]). Nothing
//! else - in particular no screen contents, no commands or argument vectors and
//! no credentials. Whether broadcast was on is not kept either.
//!
//! The group and launch fields were added to format version 1 as optional
//! fields: files without them load as before (plain tabs and shells), and older
//! versions of the app ignore them. A field of the wrong shape counts as absent.
//!
//! Restoring (in the app): a host pane comes back disconnected, showing its host
//! and a button to connect; it never connects by itself. Use
//! [`PaneSnap::valid_launch`] per pane and [`groups`] per snapshot.
//!
//! Semantics:
//! - The file always describes the most recent state that had at least one pane.
//!   The app compares a fresh snapshot with the last written one every few
//!   seconds (and on every window close request) and writes only on change.
//!   That covers tabs/panes added, removed or moved, splits, divider drags, the
//!   active tab, directory changes and renames.
//! - Closing the last pane (for example `exit` in the last shell) ends the app
//!   without writing an empty session: the previous snapshot stays.
//! - The file is `$XDG_STATE_HOME/patina/session.json` (default
//!   `~/.local/state/patina/session.json`), mode 600, in a directory of mode
//!   700, written atomically (temporary file next to it, then rename).
//! - Reading never fails loudly: a missing, corrupt, oversized, hostile or
//!   foreign-version file simply means "no session" and a fresh tab is opened.
//! - Only the first Patina that runs restores and saves the file ([`claim`]); another window
//!   opened meanwhile starts with one fresh tab and leaves the file alone.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use patina_ids::TabId;
use patina_layout::{Leaf, Node, Page};

use crate::session::PaneId;
use serde::{Deserialize, Serialize};

use crate::hosts::{self, Connect};

/// Schema version of the file; other versions are ignored.
pub const VERSION: u32 = 2;
const MAX_FILE_BYTES: u64 = 1024 * 1024;
// Bounds against hostile files, far above what the app produces in practice (it
// enforces no limits itself). The JSON parser's recursion limit (128 levels)
// caps the readable nesting anyway; the layout crate allows less.
const MAX_TABS: usize = 256;
/// Most windows of a session.
pub const MAX_WINDOWS: usize = 16;
/// Bounds of a saved window side (logical pixels).
const MIN_WINDOW_SIDE: f32 = 100.0;
const MAX_WINDOW_SIDE: f32 = 16384.0;
const MAX_PANES_PER_TAB: usize = 256;
const MAX_PATH_BYTES: usize = 4096;
pub(crate) const FILE_NAME: &str = "session.json";
const DIR_NAME: &str = "patina";

/// Longest group name kept; the same room as `group.rs` leaves for " (12/12)"
/// in the tab title.
const MAX_GROUP_NAME_CHARS: usize = crate::panename::MAX_NAME_CHARS - 12;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: u32,
    /// Index of the visible tab in `tabs` (with several windows: that of the first window).
    pub active: usize,
    /// The tabs of all windows, window by window.
    pub tabs: Vec<TabSnap>,
    /// The windows, in order: how many tabs of `tabs` each one has. Added in 0.8 as an
    /// optional field: empty (and left out of the file) for one window; versions before 0.8
    /// ignore it and open every tab in one window.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "lenient"
    )]
    pub windows: Vec<WindowSnap>,
}

/// One window of a session: its share of the tab list (the next `tabs` tabs), the shown one
/// among them and its size.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowSnap {
    pub tabs: usize,
    /// The shown tab, counted in this window's tabs.
    #[serde(default)]
    pub active: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub maximized: bool,
    /// The dropdown window (at most one).
    #[serde(default, skip_serializing_if = "is_false")]
    pub dropdown: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TabSnap {
    /// Fixed tab title (tabs of a host group); `None`: the focused pane's title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The panes and how they are split: a `patina_layout::Page` (tree with weights, the focused
    /// pane). Every leaf is a `terminal` whose `state` is a [`PaneSnap`].
    #[serde(with = "page_json")]
    pub page: Page,
    /// The host group this tab belongs to. Build it with [`GroupSnap::new`] and the
    /// snapshot with [`Snapshot::new`]; read it back through [`groups`].
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient"
    )]
    pub group: Option<GroupSnap>,
    /// What the user set for the tab: name, colour, pinned, protected (keys `tab_name`,
    /// `tab_color`, `pinned`, `protected`; all optional).
    #[serde(flatten)]
    pub options: TabOptions,
}

/// The user's settings of a tab. Added to format version 1 as optional fields: files
/// without them load as plain tabs; a value of the wrong shape counts as absent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabOptions {
    /// Name given by the user (`None`: the automatic title).
    #[serde(
        rename = "tab_name",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient"
    )]
    pub name: Option<String>,
    #[serde(
        rename = "tab_color",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient"
    )]
    pub color: Option<TabColor>,
    /// Pinned tabs come first in the strip.
    #[serde(
        default,
        skip_serializing_if = "is_false",
        deserialize_with = "lenient"
    )]
    pub pinned: bool,
    /// Closing asks first.
    #[serde(
        default,
        skip_serializing_if = "is_false",
        deserialize_with = "lenient"
    )]
    pub protected: bool,
}

impl TabOptions {
    /// The options as they are kept: the name cleaned (`panename::sanitize_name`).
    pub fn sanitized(self) -> Self {
        Self {
            name: self
                .name
                .as_deref()
                .and_then(crate::panename::sanitize_name),
            ..self
        }
    }
}

/// The colour a tab can be marked with: a few of the theme's accent colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabColor {
    Verdigris,
    Copper,
    Blue,
    Red,
}

impl TabColor {
    pub const ALL: [TabColor; 4] = [
        TabColor::Verdigris,
        TabColor::Copper,
        TabColor::Blue,
        TabColor::Red,
    ];

    /// English name (the translation key).
    pub fn english_label(self) -> &'static str {
        match self {
            TabColor::Verdigris => "Verdigris",
            TabColor::Copper => "Copper",
            TabColor::Blue => "Blue",
            TabColor::Red => "Red",
        }
    }

    /// The id in the files (session, layouts): the serde name.
    pub fn id(self) -> &'static str {
        match self {
            TabColor::Verdigris => "verdigris",
            TabColor::Copper => "copper",
            TabColor::Blue => "blue",
            TabColor::Red => "red",
        }
    }

    /// The colour of an [`id`](Self::id) (exact, lowercase).
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|color| color.id() == id)
    }
}

/// Membership of a tab in a host group.
///
/// All tabs of one group carry the same `key`. It only ties them together in
/// the file: on load the app gives each group a fresh runtime id. `index` and
/// `count` number the group's tabs in tab order (0-based) and are filled in by
/// [`Snapshot::new`]; they let the loader detect a group whose tabs do not fit
/// together (such a group falls back to plain tabs that keep their titles).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupSnap {
    pub key: u64,
    /// Name of the group (without the " (1/2)" of the tab title).
    pub name: String,
    pub index: usize,
    pub count: usize,
}

/// The connection a pane ran: host, optional user and ssh/tsh - nothing else.
/// Never an argument vector, a command or credentials; the app builds the
/// command again from these with `hosts::command`.
///
/// The fields are private so that a value is either built by [`LaunchSnap::new`]
/// (validated) or read from a file (validated again by [`sanitize`] and by
/// [`PaneSnap::valid_launch`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchSnap {
    host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    user: Option<String>,
    #[serde(default)]
    connect: Connect,
}

/// A plugin view in a pane (see `plugin_app/view.rs`): the plugin and its view, by name only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewSnap {
    pub plugin: String,
    pub panel: String,
    /// `panel` is a sidebar view shown as a pane (customise mode), not a pane type.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub view: bool,
    /// The pane type has a terminal of its own (it comes back as a shell under the view).
    #[serde(default, skip_serializing_if = "is_false")]
    pub terminal: bool,
}

impl ViewSnap {
    /// Both names as a manifest allows them (`[a-z0-9-]`, at most 40 bytes).
    pub fn is_valid(&self) -> bool {
        crate::plugin::valid_name(&self.plugin) && crate::plugin::valid_name(&self.panel)
    }
}

/// Per-pane data of a snapshot: the `state` of a `terminal` leaf.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PaneSnap {
    pub cwd: Option<String>,
    pub name: Option<String>,
    /// The host connection of a host pane; `None` for a plain shell.
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub launch: Option<LaunchSnap>,
    /// Excluded from broadcast.
    #[serde(skip_serializing_if = "is_false", deserialize_with = "lenient")]
    pub excluded: bool,
    /// The profile the shell was started with, by name. Only the name: never the shell,
    /// arguments or variables.
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub profile: Option<String>,
    /// The coding agent (`modules::agents::detect::AGENTS`, by program name) that ran in the foreground of a
    /// local shell when it was saved. Only the name: the command that resumes it comes from
    /// Patina's own table.
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub agent: Option<String>,
    /// The plugin view the pane shows instead of a terminal.
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub plugin_view: Option<ViewSnap>,
}

impl PaneSnap {
    /// The leaf of a `terminal` pane with this id and this state.
    pub fn leaf(&self, id: u64) -> Leaf {
        let mut leaf = crate::pages::leaf(id);
        leaf.state = serde_json::to_value(self).unwrap_or_default();
        leaf
    }

    /// The state of a leaf; what is not understood counts as absent (a plain shell).
    pub fn of_leaf(leaf: &Leaf) -> Self {
        serde_json::from_value(leaf.state.clone()).unwrap_or_default()
    }

    /// The saved connection, only if it passes the host and user checks. Use this,
    /// not the field, to decide whether a restored pane is a host pane.
    pub fn valid_launch(&self) -> Option<&LaunchSnap> {
        self.launch.as_ref().filter(|launch| launch.is_valid())
    }
}

impl LaunchSnap {
    /// The connection to save for a host pane; `None` if `host` or `user` would not
    /// pass `hosts::validate_host` / `validate_user` (nothing invalid is written).
    pub fn new(host: &str, user: Option<&str>, connect: Connect) -> Option<Self> {
        let launch = Self {
            host: host.to_owned(),
            user: user.map(str::to_owned),
            connect,
        };
        launch.is_valid().then_some(launch)
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn user(&self) -> Option<&str> {
        self.user.as_deref()
    }

    pub fn connect(&self) -> Connect {
        self.connect
    }

    pub(crate) fn is_valid(&self) -> bool {
        hosts::validate_host(&self.host) && self.user.as_deref().is_none_or(hosts::validate_user)
    }
}

impl GroupSnap {
    /// Group membership for a tab while building a snapshot. `key` is the runtime
    /// group id (any value shared by the group's tabs will do); `index` and
    /// `count` are set by [`Snapshot::new`].
    pub fn new(key: u64, name: &str) -> Self {
        Self {
            key,
            name: name.to_owned(),
            index: 0,
            count: 0,
        }
    }
}

impl Snapshot {
    /// A snapshot ready to be written. Numbers the tabs of every group (`index`,
    /// `count` of [`GroupSnap`]) in tab order, so tabs closed or moved since the
    /// group was opened still form a consistent group.
    pub fn new(active: usize, mut tabs: Vec<TabSnap>) -> Self {
        let mut counts: HashMap<u64, usize> = HashMap::new();
        for group in tabs.iter().filter_map(|tab| tab.group.as_ref()) {
            *counts.entry(group.key).or_default() += 1;
        }
        let mut next: HashMap<u64, usize> = HashMap::new();
        for group in tabs.iter_mut().filter_map(|tab| tab.group.as_mut()) {
            let index = next.entry(group.key).or_default();
            group.index = *index;
            group.count = counts[&group.key];
            *index += 1;
        }
        Self {
            version: VERSION,
            active,
            tabs,
            windows: Vec::new(),
        }
    }

    /// The snapshot with its tabs shared out over `windows` (their `tabs` must add up to
    /// the number of tabs). One normal window (or none) leaves the field empty: the file
    /// stays the same as before 0.8.
    pub fn with_windows(mut self, windows: Vec<WindowSnap>) -> Self {
        self.windows = if worth_listing(&windows) {
            windows
        } else {
            Vec::new()
        };
        self
    }

    /// How many tabs each window has (one window: all of them).
    pub fn window_counts(&self) -> Vec<usize> {
        if self.windows.is_empty() {
            vec![self.tabs.len()]
        } else {
            self.windows.iter().map(|window| window.tabs).collect()
        }
    }

    /// The snapshot with only the tabs for which `keep` says so (missing entries: kept). In
    /// every window the shown tab follows (the first one if it is left out); windows left
    /// without tabs go. With "Both" the tabs of the start layout are not written to the
    /// session: the start layout brings them back. With every tab kept the snapshot stays as it is.
    pub fn keep_tabs(self, keep: &[bool]) -> Snapshot {
        if !keep.contains(&false) {
            return self;
        }
        let kept = |index: usize| keep.get(index).copied().unwrap_or(true);
        let parts = if self.windows.is_empty() {
            vec![WindowSnap {
                tabs: self.tabs.len(),
                active: self.active,
                ..WindowSnap::default()
            }]
        } else {
            self.windows
        };
        let mut windows = Vec::new();
        let mut start = 0;
        for part in parts {
            let range = start..start + part.tabs;
            start = range.end;
            let count = range.clone().filter(|&index| kept(index)).count();
            if count == 0 {
                continue;
            }
            let shown = range.start + part.active;
            let active = if kept(shown) {
                (range.start..shown).filter(|&index| kept(index)).count()
            } else {
                0
            };
            windows.push(WindowSnap {
                tabs: count,
                active,
                ..part
            });
        }
        let tabs = self
            .tabs
            .into_iter()
            .enumerate()
            .filter(|(index, _)| kept(*index))
            .map(|(_, tab)| tab)
            .collect();
        let active = windows.first().map_or(0, |window| window.active);
        Snapshot::new(active, tabs).with_windows(windows)
    }
}

/// The host groups of a snapshot: for each group, the indices of its tabs in
/// `snapshot.tabs`, in tab order; groups in the order of their first tab. Only
/// consistent groups are listed (see [`GroupSnap`]); tabs of any other group
/// are plain tabs. All tabs of one inner list belong to one group, whose name is
/// in their `group`.
pub fn groups(snapshot: &Snapshot) -> Vec<Vec<usize>> {
    valid_groups(&snapshot.tabs)
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Reads one of the optional fields added after the first file format
/// leniently: a value of the wrong shape counts as absent instead of rejecting
/// the whole session.
fn lenient<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

impl TabSnap {
    /// The data of every pane of the tab, in reading order (a leaf of another kind counts as a
    /// plain pane).
    pub fn panes(&self) -> Vec<PaneSnap> {
        self.page
            .root
            .leaves()
            .into_iter()
            .map(PaneSnap::of_leaf)
            .collect()
    }

    /// The number of panes of the tab.
    pub fn leaf_count(&self) -> usize {
        self.page.root.leaves().len()
    }

    /// A tab of one pane.
    pub fn single(pane: &PaneSnap) -> Page {
        Page::new(TabId(1), pane.leaf(1))
    }
}

/// The page of a tab as the session keeps it: the tree of `page` with the leaf of every pane
/// from `data` (a terminal's state, or the kind and state of a pane of another kind), without the panes `skip` names (their room goes to a neighbour). No zoom: the
/// full tree is kept. `None` when every pane is left out.
pub fn snapshot_page(
    page: &Page,
    skip: &dyn Fn(PaneId) -> bool,
    data: &dyn Fn(PaneId) -> Leaf,
) -> Option<Page> {
    let mut page = page.clone();
    page.id = TabId(1);
    page.title = None;
    page.zoom = None;
    crate::pages::map_leaves(&mut page.root, &mut |leaf| {
        *leaf = data(leaf.id.0);
    });
    let skipped: Vec<PaneId> = page
        .root
        .leaves()
        .iter()
        .map(|leaf| leaf.id.0)
        .filter(|id| skip(*id))
        .collect();
    for id in skipped {
        page.close(patina_ids::PaneId(id)).ok()?;
    }
    Some(page)
}

/// The page of a restored tab: `saved` with the panes that did not start taken out (their
/// room goes to a neighbour) and the others named by the ids they got (`started`: saved id to
/// new id). The focus is the saved one, or the first pane if that did not start. `None` if no
/// pane started.
pub fn restored_page(saved: &Page, started: &HashMap<PaneId, PaneId>) -> Option<Page> {
    let mut page = saved.clone();
    page.zoom = None;
    let focus = saved.focus.0;
    let failed: Vec<PaneId> = saved
        .root
        .leaves()
        .iter()
        .map(|leaf| leaf.id.0)
        .filter(|id| !started.contains_key(id))
        .collect();
    for id in failed {
        page.close(patina_ids::PaneId(id)).ok()?;
    }
    crate::pages::map_leaves(&mut page.root, &mut |leaf| {
        if let Some(new) = started.get(&leaf.id.0) {
            leaf.id = patina_ids::PaneId(*new);
        }
    });
    let first = page.root.first_visible()?;
    page.focus = started
        .get(&focus)
        .map_or(first, |new| patina_ids::PaneId(*new));
    Some(page)
}

/// The panes of a live tab in reading order.
pub fn leaf_handles(node: &Node) -> Vec<PaneId> {
    node.leaves().iter().map(|l| l.id.0).collect()
}

/// `Page` in a session file: the JSON of `patina_layout` with `{"format": 1}`; a page that
/// breaks a rule of the crate is refused (with the whole file).
mod page_json {
    use patina_layout::Page;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(page: &Page, out: S) -> Result<S::Ok, S::Error> {
        let mut value = serde_json::to_value(page).map_err(serde::ser::Error::custom)?;
        if let Some(map) = value.as_object_mut() {
            map.insert("format".to_owned(), patina_layout::FORMAT.into());
        }
        value.serialize(out)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<Page, D::Error> {
        let value = serde_json::Value::deserialize(input)?;
        Page::from_json(&value.to_string()).map_err(serde::de::Error::custom)
    }
}

// ---------------------------------------------------------------------------
// Validation of untrusted input
// ---------------------------------------------------------------------------

/// Clamps and validates a snapshot read from disk. `None`: unusable (wrong
/// version or nothing left). Tabs beyond `MAX_TABS` are cut off; a tab with too
/// many panes or too deep nesting is dropped (both are logged). Below that level
/// nothing is rejected, only dropped (and logged once): a launch with an invalid
/// host or user (the pane becomes a plain shell), a group that is incomplete or
/// inconsistent (its tabs become plain tabs and keep their titles).
pub fn sanitize(snapshot: Snapshot) -> Option<Snapshot> {
    if snapshot.version != VERSION {
        return None;
    }
    let wanted = snapshot.active;
    let mut dropped_before = 0;
    let mut dropped_launches = 0;
    let mut tabs = Vec::new();
    let total = snapshot.tabs.len();
    let partition = window_partition(&snapshot.windows, total);
    // The index in the saved list of every tab kept.
    let mut kept = Vec::new();
    for (index, tab) in snapshot.tabs.into_iter().enumerate() {
        if tabs.len() >= MAX_TABS {
            eprintln!(
                "Session: only the first {MAX_TABS} tabs are restored, {} more are left out",
                total - index
            );
            break;
        }
        let Some(page) = sanitize_page(tab.page, &mut dropped_launches) else {
            eprintln!(
                "Session: tab {} is not restored (more than {MAX_PANES_PER_TAB} panes)",
                index + 1
            );
            // A dropped tab shifts the ones behind it.
            if index < wanted {
                dropped_before += 1;
            }
            continue;
        };
        let title = tab
            .title
            .as_deref()
            .and_then(crate::panename::sanitize_name);
        let group = tab.group.map(|group| GroupSnap {
            name: clean_group_name(&group.name).unwrap_or_default(),
            ..group
        });
        tabs.push(TabSnap {
            title,
            page,
            group,
            options: tab.options.sanitized(),
        });
        kept.push(index);
    }
    if tabs.is_empty() {
        return None;
    }
    let windows = partition.map_or_else(Vec::new, |parts| kept_windows(parts, &kept));
    let counts = if windows.is_empty() {
        vec![tabs.len()]
    } else {
        windows.iter().map(|window| window.tabs).collect()
    };
    // The window of every tab kept.
    let owner: Vec<usize> = counts
        .iter()
        .enumerate()
        .flat_map(|(window, &count)| std::iter::repeat_n(window, count))
        .collect();
    if dropped_launches > 0 {
        eprintln!("Session: {dropped_launches} host panes come back as plain shells (invalid host or user name)");
    }
    // A group lives in one window (a tab moved to another window leaves its group).
    let grouped: HashSet<usize> = valid_groups(&tabs)
        .into_iter()
        .filter(|indices| {
            indices
                .iter()
                .all(|&index| owner[index] == owner[indices[0]])
        })
        .flatten()
        .collect();
    let mut ungrouped = 0;
    for (index, tab) in tabs.iter_mut().enumerate() {
        if !grouped.contains(&index) && tab.group.take().is_some() {
            ungrouped += 1;
        }
    }
    if ungrouped > 0 {
        eprintln!("Session: {ungrouped} tabs come back without their host group (the saved group is incomplete or inconsistent)");
    }
    // Pinned tabs come first in every window.
    let mut unpinned = 0;
    let mut rest = tabs.as_mut_slice();
    for &count in &counts {
        let (window, behind) = rest.split_at_mut(count);
        unpinned += unpin_after_unpinned(window.iter_mut().map(|tab| &mut tab.options));
        rest = behind;
    }
    if unpinned > 0 {
        eprintln!("Session: {unpinned} tabs come back unpinned (pinned tabs must come first)");
    }
    let active = match windows.first() {
        Some(first) => first.active,
        None => wanted - dropped_before.min(wanted),
    };
    let active = if active < tabs.len() { active } else { 0 };
    let windows = if worth_listing(&windows) {
        windows
    } else {
        Vec::new()
    };
    Some(Snapshot {
        version: VERSION,
        active,
        tabs,
        windows,
    })
}

/// Whether the windows are written to the session: several of them, the dropdown window
/// alone (it opens hidden), or one normal window with its size or maximised state (since
/// 0.8.0; versions before 0.8 ignore the field and open the tabs as one list, as before).
fn worth_listing(windows: &[WindowSnap]) -> bool {
    windows.len() > 1
        || windows.iter().any(|window| {
            window.dropdown
                || window.maximized
                || (window.width.is_some() && window.height.is_some())
        })
}

/// The saved windows if they share out the `total` saved tabs (each one has tabs, the
/// numbers add up, at most `MAX_WINDOWS`), with sizes kept in bounds and at most one
/// dropdown window; `None` for one window or a partition that does not fit (logged: then
/// every tab opens in one window).
fn window_partition(windows: &[WindowSnap], total: usize) -> Option<Vec<WindowSnap>> {
    if !worth_listing(windows) {
        return None;
    }
    let sum = windows
        .iter()
        .try_fold(0usize, |sum, window| sum.checked_add(window.tabs));
    let fits = windows.len() <= MAX_WINDOWS
        && windows.iter().all(|window| window.tabs > 0)
        && sum == Some(total);
    if !fits {
        eprintln!(
            "Session: the saved windows do not fit the saved tabs; all tabs open in one window"
        );
        return None;
    }
    let side = |value: Option<f32>| {
        value
            .filter(|value| value.is_finite())
            .map(|value| value.clamp(MIN_WINDOW_SIDE, MAX_WINDOW_SIDE))
    };
    let mut dropdown = false;
    let windows = windows
        .iter()
        .map(|window| {
            let first_dropdown = window.dropdown && !dropdown;
            dropdown |= window.dropdown;
            WindowSnap {
                width: side(window.width),
                height: side(window.height),
                dropdown: first_dropdown,
                ..window.clone()
            }
        })
        .collect();
    Some(windows)
}

/// The windows of `parts` with only the tabs `kept` (their indices in the saved list, in
/// order): every window loses the tabs left out, its shown tab follows (the next one if it
/// is left out, the first one if none is behind it), windows left without tabs go.
fn kept_windows(parts: Vec<WindowSnap>, kept: &[usize]) -> Vec<WindowSnap> {
    let mut windows = Vec::new();
    let mut start = 0;
    for part in parts {
        let range = start..start + part.tabs;
        start = range.end;
        let tabs = kept.iter().filter(|&&index| range.contains(&index)).count();
        if tabs == 0 {
            continue;
        }
        let shown = range.start + part.active.min(part.tabs);
        let active = kept
            .iter()
            .filter(|&&index| index >= range.start && index < shown)
            .count();
        windows.push(WindowSnap {
            tabs,
            active: if active < tabs { active } else { 0 },
            ..part
        });
    }
    windows
}

/// The panes of a tab as they may be restored (see `clean_pane`); `None` if there are too
/// many. The page itself is checked when it is read (`page_json`).
fn sanitize_page(mut page: Page, dropped_launches: &mut usize) -> Option<Page> {
    if page.root.leaves().len() > MAX_PANES_PER_TAB {
        return None;
    }
    crate::pages::map_leaves(&mut page.root, &mut |leaf| {
        // A pane of another kind keeps its state: only its kind knows what it holds.
        if leaf.kind.as_str() != crate::pages::TERMINAL {
            return;
        }
        let pane = PaneSnap::of_leaf(leaf);
        *dropped_launches += usize::from(pane.launch.as_ref().is_some_and(|l| !l.is_valid()));
        let id = leaf.id.0;
        *leaf = clean_pane(pane).leaf(id);
    });
    Some(page)
}

/// The data of a pane as it may be restored: a directory, names and a connection that would
/// not pass the checks are left out (also the check of `layouts.rs`).
pub(crate) fn clean_pane(pane: PaneSnap) -> PaneSnap {
    // Only a known agent of a local pane: the name picks a command of Patina's own table.
    let agent = pane
        .agent
        .filter(|_| pane.launch.is_none())
        .filter(|agent| crate::modules::agents::detect::by_program(agent).is_some());
    // Only names a manifest allows (a pane with others comes back as a shell), never beside a
    // connection.
    let plugin_view = pane
        .plugin_view
        .filter(|view| pane.launch.is_none() && view.is_valid());
    PaneSnap {
        cwd: pane.cwd.and_then(valid_cwd),
        name: pane
            .name
            .as_deref()
            .and_then(crate::panename::sanitize_name),
        launch: pane.launch.filter(LaunchSnap::is_valid),
        excluded: pane.excluded,
        profile: pane
            .profile
            .as_deref()
            .and_then(crate::profiles::sanitize_name),
        agent,
        plugin_view,
    }
}

/// Pinned tabs come first (as in the tab strip): a pinned tab after an unpinned one is not
/// pinned. Returns how many lost their pin.
pub(crate) fn unpin_after_unpinned<'a>(options: impl Iterator<Item = &'a mut TabOptions>) -> usize {
    let mut unpinned = 0;
    let mut seen_unpinned = false;
    for options in options {
        if options.pinned && seen_unpinned {
            options.pinned = false;
            unpinned += 1;
        }
        seen_unpinned |= !options.pinned;
    }
    unpinned
}

/// A group name as shown: like a pane name (no control characters, trimmed),
/// cut to `MAX_GROUP_NAME_CHARS`. `None` if nothing is left.
fn clean_group_name(raw: &str) -> Option<String> {
    let name: String = crate::panename::sanitize_name(raw)?
        .chars()
        .take(MAX_GROUP_NAME_CHARS)
        .collect();
    let name = name.trim_end();
    (!name.is_empty()).then(|| name.to_owned())
}

/// The consistent groups among `tabs` (see [`groups`]). A group is consistent
/// when its tabs, in tab order, carry `index` 0, 1, 2, ..., all carry the same
/// `count` equal to the number of its tabs, and the same valid name.
fn valid_groups(tabs: &[TabSnap]) -> Vec<Vec<usize>> {
    let mut order = Vec::new();
    let mut members: HashMap<u64, Vec<usize>> = HashMap::new();
    for (index, tab) in tabs.iter().enumerate() {
        if let Some(group) = &tab.group {
            members
                .entry(group.key)
                .or_insert_with(|| {
                    order.push(group.key);
                    Vec::new()
                })
                .push(index);
        }
    }
    order
        .into_iter()
        .filter_map(|key| {
            let indices = members.remove(&key)?;
            let name = &tabs[*indices.first()?].group.as_ref()?.name;
            let name_ok = clean_group_name(name).as_ref() == Some(name);
            let consistent = indices.iter().enumerate().all(|(position, &tab)| {
                tabs[tab].group.as_ref().is_some_and(|group| {
                    group.index == position && group.count == indices.len() && group.name == *name
                })
            });
            (name_ok && consistent).then_some(indices)
        })
        .collect()
}

/// A working directory must be an absolute path without control characters (also the check
/// of `layouts.rs`).
pub(crate) fn valid_cwd(path: String) -> Option<String> {
    let ok = path.len() <= MAX_PATH_BYTES
        && path.starts_with('/')
        && !path.chars().any(char::is_control);
    ok.then_some(path)
}

/// The directory a restored shell starts in: the saved one if it still exists
/// and is a directory, otherwise the home directory (`None` if that is unknown too).
pub fn resolve_cwd(saved: Option<&str>, home: Option<PathBuf>) -> Option<PathBuf> {
    match saved {
        Some(path) if Path::new(path).is_dir() => Some(PathBuf::from(path)),
        _ => home,
    }
}

// ---------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------

/// Directory for the session file from the given environment values:
/// `$XDG_STATE_HOME/patina` (must be absolute), otherwise `~/.local/state/patina`.
pub fn state_dir_from(xdg_state_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    crate::envpath::state_home_from(xdg_state_home, home).map(|base| base.join(DIR_NAME))
}

/// The real session file. Tests never touch the user's real state directory:
/// they get `None` and pass explicit paths where they need a file.
pub fn default_file() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    let dir = state_dir_from(std::env::var_os("XDG_STATE_HOME"), std::env::var_os("HOME"))?;
    Some(dir.join(FILE_NAME))
}

/// Reads and validates the session file (also `recovery.json`). Any problem means `None`, also
/// anything but a regular file: a FIFO there must not hang the start, and a link is not followed.
pub fn load(file: &Path) -> Option<Snapshot> {
    let text = String::from_utf8(read_regular(file, MAX_FILE_BYTES)?).ok()?;
    match serde_json::from_str(&text) {
        Ok(snapshot) => sanitize(snapshot),
        Err(error) => {
            // Only where it went wrong, never what the file holds.
            log::warn!(
                target: "session",
                "the session file is not used: {:?} at line {} column {}",
                error.classify(),
                error.line(),
                error.column()
            );
            None
        }
    }
}

/// Writes the snapshot atomically: directory mode 700 (a symbolic link in its place is refused),
/// file mode 600.
pub fn save(file: &Path, snapshot: &Snapshot) -> std::io::Result<()> {
    let json = serde_json::to_vec_pretty(snapshot).map_err(std::io::Error::other)?;
    // No fsync: this runs on the UI thread every few seconds while the layout changes, and a
    // layout lost to a power failure only means a fresh tab (a damaged file is not used).
    crate::logging::write_state_file(file, false, |out| out.write_all(&json))
}

/// Copies the session file `file` to `backup` before a save may overwrite it: as a new file
/// (mode 600, never over another file or through a link). A backup that holds the same bytes
/// already (a regular file) is fine; one with other bytes is never replaced (an error). A
/// session file that is a link (or no regular file of at most 1 MiB) is not read: an error.
pub fn back_up(file: &Path, backup: &Path) -> std::io::Result<()> {
    let bytes = read_regular(file, MAX_FILE_BYTES).ok_or_else(|| {
        std::io::Error::other("the session file is no regular file of at most 1 MiB")
    })?;
    match crate::config::write_new(backup, &bytes) {
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            if read_regular(backup, MAX_FILE_BYTES).is_some_and(|found| found == bytes) {
                Ok(())
            } else {
                Err(err)
            }
        }
        other => other,
    }
}

/// The bytes of the regular file at `path` (never through a link, never waiting for a FIFO),
/// if it has at most `limit` of them.
pub(crate) fn read_regular(path: &Path, limit: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
        .ok()?;
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

/// Held for as long as this process owns the session file (see [`claim`]); dropping it (the
/// process ends) lets the next Patina take over.
pub struct InstanceLock {
    _file: std::fs::File,
}

/// The session lock of this process while the app runs (see [`hold`]).
static HELD: std::sync::Mutex<Option<InstanceLock>> = std::sync::Mutex::new(None);

/// Keeps `lock` outside the app state until [`release`]: the app state is dropped inside the
/// event loop, before `main` removes the run files (`recovery::finish_clean`), and the next
/// Patina must not take over the session in between.
pub fn hold(lock: InstanceLock) {
    *HELD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(lock);
}

/// Lets the session lock that [`hold`] kept go (`main`, after the clean end was recorded).
pub fn release() {
    let lock = HELD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    drop(lock);
}

/// Who restores and saves the session file.
pub enum Claim {
    /// This process: it holds the lock while the value lives. `None`: no lock could be taken
    /// (no state folder, a file system without locks); the session is used as without one.
    Owner(Option<InstanceLock>),
    /// Another Patina that is still running.
    Busy,
}

/// Only the first Patina restores and saves the session: two windows would otherwise both
/// rebuild the same tabs and then overwrite each other's layout. The first one holds an advisory
/// lock (`flock`) on `<file>.lock` next to the session file until it ends (also by a crash: the
/// system drops the lock with the process). The lock is not inherited by the shells (the file is
/// closed on exec). Failing to lock for any other reason than another holder keeps the behaviour
/// without a lock, so a file system without lock support never costs the session.
pub fn claim(file: &Path) -> Claim {
    use std::os::fd::AsRawFd;
    let Some(dir) = file.parent().filter(|dir| !dir.as_os_str().is_empty()) else {
        return Claim::Owner(None);
    };
    if let Err(err) = crate::logging::make_state_dir(dir) {
        log::warn!(
            "session lock: the state folder cannot be used ({:?})",
            err.kind()
        );
        return Claim::Owner(None);
    }
    let mut name = file
        .file_name()
        .map_or_else(|| FILE_NAME.into(), std::ffi::OsStr::to_os_string);
    name.push(".lock");
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(file.with_file_name(name));
    let lock = match opened {
        Ok(lock) => lock,
        Err(err) => {
            log::warn!(
                "session lock: the lock file cannot be opened ({:?})",
                err.kind()
            );
            return Claim::Owner(None);
        }
    };
    // SAFETY: `flock` on a file descriptor that `lock` owns and keeps open for the call.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Claim::Owner(Some(InstanceLock { _file: lock }));
    }
    let err = std::io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
        return Claim::Busy;
    }
    log::warn!(
        "session lock: locking failed ({:?}); going on without it",
        err.kind()
    );
    Claim::Owner(None)
}

/// Whether no other Patina holds the session lock of `file` (see [`claim`]) right now: the lock
/// is tried and let go at once. Also true without a lock file, when it cannot be opened or is
/// not a regular file (the start then behaves as without a lock). Never creates anything, never
/// follows a link, never waits (a FIFO there must not hang the start).
pub fn lock_is_free(file: &Path) -> bool {
    use std::os::fd::AsRawFd;
    let mut name = file
        .file_name()
        .map_or_else(|| FILE_NAME.into(), std::ffi::OsStr::to_os_string);
    name.push(".lock");
    let Ok(lock) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(file.with_file_name(name))
    else {
        return true;
    };
    if !lock.metadata().is_ok_and(|meta| meta.file_type().is_file()) {
        return true;
    }
    // SAFETY: `flock` on a file descriptor that `lock` owns and keeps open for the call.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        // Closing the file lets the lock go.
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() != Some(libc::EWOULDBLOCK)
}

/// The 2.x binary tree as a builder of pages for the tests: they write a tree of panes with
/// ratios and read it back, the file holds the page.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum SplitAxis {
        Horizontal,
        Vertical,
    }

    #[derive(Clone, Debug, PartialEq)]
    pub enum Layout {
        Split {
            axis: SplitAxis,
            ratio: f32,
            a: Box<Layout>,
            b: Box<Layout>,
        },
        Pane {
            cwd: Option<String>,
            name: Option<String>,
            launch: Option<LaunchSnap>,
            excluded: bool,
            profile: Option<String>,
            agent: Option<String>,
            plugin_view: Option<ViewSnap>,
        },
    }

    impl From<PaneSnap> for Layout {
        fn from(p: PaneSnap) -> Self {
            Self::Pane {
                cwd: p.cwd,
                name: p.name,
                launch: p.launch,
                excluded: p.excluded,
                profile: p.profile,
                agent: p.agent,
                plugin_view: p.plugin_view,
            }
        }
    }

    impl Layout {
        pub fn pane(&self) -> PaneSnap {
            match self {
                Self::Pane {
                    cwd,
                    name,
                    launch,
                    excluded,
                    profile,
                    agent,
                    plugin_view,
                } => PaneSnap {
                    cwd: cwd.clone(),
                    name: name.clone(),
                    launch: launch.clone(),
                    excluded: *excluded,
                    profile: profile.clone(),
                    agent: agent.clone(),
                    plugin_view: plugin_view.clone(),
                },
                Self::Split { .. } => PaneSnap::default(),
            }
        }

        /// Whether both trees split the same way with the same ratios (within rounding),
        /// whatever the panes hold.
        pub fn same_shape(&self, other: &Self) -> bool {
            match (self, other) {
                (Self::Pane { .. }, Self::Pane { .. }) => true,
                (
                    Self::Split { axis, ratio, a, b },
                    Self::Split {
                        axis: axis2,
                        ratio: ratio2,
                        a: a2,
                        b: b2,
                    },
                ) => {
                    axis == axis2
                        && (ratio - ratio2).abs() < 1e-4
                        && a.same_shape(a2)
                        && b.same_shape(b2)
                }
                _ => false,
            }
        }

        pub fn leaf_count(&self) -> usize {
            match self {
                Self::Pane { .. } => 1,
                Self::Split { a, b, .. } => a.leaf_count() + b.leaf_count(),
            }
        }

        fn node(&self, next: &mut u64) -> Node {
            match self {
                Self::Pane { .. } => {
                    *next += 1;
                    Node::Leaf(self.pane().leaf(*next))
                }
                Self::Split { axis, ratio, a, b } => {
                    let axis = match axis {
                        SplitAxis::Horizontal => patina_layout::Axis::Horizontal,
                        SplitAxis::Vertical => patina_layout::Axis::Vertical,
                    };
                    let a = a.node(next);
                    Node::binary(axis, *ratio, a, b.node(next))
                }
            }
        }

        /// The tree as a page; the pane at reading position `focus` is the focused one.
        pub fn page(&self, focus: usize) -> Page {
            let mut next = 0;
            let root = self.node(&mut next);
            let ids = leaf_handles(&root);
            let focus = ids.get(focus).or(ids.first()).copied().unwrap_or(1);
            Page {
                id: TabId(1),
                title: None,
                root,
                focus: patina_ids::PaneId(focus),
                zoom: None,
            }
        }

        /// The binary tree of a page (a split of more parts is a chain).
        pub fn of(node: &Node) -> Self {
            match node {
                Node::Leaf(leaf) => PaneSnap::of_leaf(leaf).into(),
                Node::Stack { items, active } => Self::of(&items[*active]),
                Node::Split { axis, parts } => {
                    let axis = match axis {
                        patina_layout::Axis::Horizontal => SplitAxis::Horizontal,
                        patina_layout::Axis::Vertical => SplitAxis::Vertical,
                    };
                    chain(axis, parts)
                }
            }
        }
    }

    fn chain(axis: SplitAxis, parts: &[patina_layout::Part]) -> Layout {
        match parts {
            [only] => Layout::of(&only.node),
            [first, rest @ ..] => {
                let all: f32 = parts.iter().map(|p| p.weight).sum();
                Layout::Split {
                    axis,
                    ratio: first.weight / all,
                    a: Box::new(Layout::of(&first.node)),
                    b: Box::new(chain(axis, rest)),
                }
            }
            [] => PaneSnap::default().into(),
        }
    }

    /// A session text written with the 2.x tree (`layout` per tab: panes with `cwd`, `launch` ...
    /// and binary splits) as the file of this version: the same panes as a page. What a pane
    /// holds is carried over as it is, so a hostile field stays hostile.
    pub fn upgrade(old: &str) -> String {
        use serde_json::{json, Value};
        fn node(v: &Value, next: &mut u64) -> Value {
            if v.get("type") == Some(&json!("split")) {
                let ratio = v.get("ratio").and_then(Value::as_f64).unwrap_or(0.5);
                let a = node(&v["a"], next);
                let b = node(&v["b"], next);
                return json!({"type": "split", "axis": v["axis"], "parts": [
                    {"weight": ratio, "node": a}, {"weight": 1.0 - ratio, "node": b}]});
            }
            *next += 1;
            let mut state = v.clone();
            if let Some(map) = state.as_object_mut() {
                map.remove("type");
            }
            json!({"type": "leaf", "id": *next, "kind": "terminal", "state": state})
        }
        let mut v: Value = serde_json::from_str(old).expect("old session text");
        if v["version"] == json!(1) {
            v["version"] = json!(VERSION);
        }
        if let Some(tabs) = v["tabs"].as_array_mut() {
            for tab in tabs {
                let Some(map) = tab.as_object_mut() else {
                    continue;
                };
                let Some(layout) = map.remove("layout") else {
                    continue;
                };
                let focus = map.remove("focus").and_then(|f| f.as_u64()).unwrap_or(0) + 1;
                let mut next = 0;
                let root = node(&layout, &mut next);
                map.insert(
                    "page".into(),
                    json!({"format": 1, "id": 1, "root": root, "focus": focus.min(next)}),
                );
            }
        }
        v.to_string()
    }

    /// The page of a tab written as a tree.
    pub fn page(layout: Layout, focus: usize) -> Page {
        layout.page(focus)
    }

    /// The tree of a tab.
    pub fn tree(tab: &TabSnap) -> Layout {
        Layout::of(&tab.page.root)
    }

    /// The reading position of the focused pane.
    pub fn focus(tab: &TabSnap) -> usize {
        focus_of(&tab.page)
    }

    /// The reading position of the focused pane of a page.
    pub fn focus_of(page: &Page) -> usize {
        leaf_handles(&page.root)
            .iter()
            .position(|id| *id == page.focus.0)
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_sidebar_view_in_a_pane_is_told_from_a_pane_type_and_odd_names_are_refused() {
        let pane_type = ViewSnap {
            plugin: "alarms".into(),
            panel: "board".into(),
            view: false,
            terminal: false,
        };
        let view = ViewSnap {
            view: true,
            ..pane_type.clone()
        };
        let text = |v: &ViewSnap| serde_json::to_string(v).unwrap();
        assert!(
            !text(&pane_type).contains("view"),
            "files stay as they were"
        );
        assert!(text(&view).contains("\"view\":true"));
        for v in [&pane_type, &view] {
            let back: ViewSnap = serde_json::from_str(&text(v)).unwrap();
            assert_eq!(&back, v);
        }
        let old: ViewSnap = serde_json::from_str(r#"{"plugin":"a","panel":"b"}"#).unwrap();
        assert!(!old.view && old.is_valid());
        assert!(!ViewSnap {
            plugin: "../x".into(),
            ..view
        }
        .is_valid());
    }

    use super::testing::{self, upgrade, Layout, SplitAxis};
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_lock_probe_sees_a_running_owner() {
        let dir = crate::test_dir::TempDir::new();
        let file = dir.join("session.json");
        // No lock file yet: free, and the probe creates none.
        assert!(lock_is_free(&file));
        assert!(!dir.join("session.json.lock").exists());
        let Claim::Owner(Some(lock)) = claim(&file) else {
            panic!("the lock was not taken");
        };
        assert!(!lock_is_free(&file));
        drop(lock);
        assert_freed(&file);
    }

    #[test]
    fn a_fifo_in_place_of_the_lock_does_not_hang_the_probe() {
        let dir = crate::test_dir::TempDir::new();
        let file = dir.join("session.json");
        crate::config::make_fifo(&dir.join("session.json.lock"));
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(lock_is_free(&file));
        });
        let free = receive
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("the probe waits on the FIFO");
        assert!(free);
    }

    #[test]
    fn a_held_lock_is_kept_until_it_is_released() {
        let dir = crate::test_dir::TempDir::new();
        let file = dir.join("session.json");
        let Claim::Owner(Some(lock)) = claim(&file) else {
            panic!("the lock was not taken");
        };
        hold(lock);
        assert!(!lock_is_free(&file));
        release();
        assert_freed(&file);
    }

    /// Asserts that the lock of `file` becomes free after its owner let it go. A child another
    /// test forks in this moment holds a copy of the descriptor (and so the lock) until it runs
    /// its program, which on a busy machine can take a while.
    fn assert_freed(file: &Path) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !lock_is_free(file) {
            assert!(std::time::Instant::now() < until, "the lock stays taken");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    fn pane(cwd: &str, name: Option<&str>) -> Layout {
        Layout::Pane {
            cwd: Some(cwd.to_owned()),
            name: name.map(str::to_owned),
            launch: None,
            excluded: false,
            profile: None,
            agent: None,
            plugin_view: None,
        }
    }

    fn split(axis: SplitAxis, ratio: f32, a: Layout, b: Layout) -> Layout {
        Layout::Split {
            axis,
            ratio,
            a: Box::new(a),
            b: Box::new(b),
        }
    }

    fn sample() -> Snapshot {
        Snapshot {
            windows: Vec::new(),
            version: VERSION,
            active: 1,
            tabs: vec![
                TabSnap {
                    options: TabOptions::default(),
                    title: None,
                    group: None,
                    page: crate::session_state::testing::page(pane("/usr", None), 0),
                },
                TabSnap {
                    options: TabOptions::default(),
                    title: None,
                    group: None,
                    page: crate::session_state::testing::page(
                        split(
                            SplitAxis::Vertical,
                            0.3,
                            pane("/tmp", Some("build")),
                            split(
                                SplitAxis::Horizontal,
                                0.7,
                                pane("/usr/bin", None),
                                pane("/", Some("logs")),
                            ),
                        ),
                        2,
                    ),
                },
            ],
        }
    }

    fn temp_dir(tag: &str) -> crate::test_dir::TempDir {
        crate::test_dir::TempDir::sub(tag)
    }

    /// More panes in a tab than a session keeps.
    fn too_wide() -> Layout {
        let mut wide = pane("/", None);
        for _ in 0..MAX_PANES_PER_TAB {
            wide = split(SplitAxis::Vertical, 0.5, wide, pane("/", None));
        }
        wide
    }

    #[test]
    fn a_tab_page_round_trips_through_the_panes_of_a_tab() {
        let snapshot = sample();
        let tab = &snapshot.tabs[1];
        let contents: HashMap<PaneId, PaneSnap> = tab
            .page
            .root
            .leaves()
            .into_iter()
            .map(|leaf| (leaf.id.0, PaneSnap::of_leaf(leaf)))
            .collect();
        let state = crate::pages::Panes::from_valid_page(tab.page.clone(), contents).unwrap();
        assert_eq!(state.len(), 3);
        assert_eq!(leaf_handles(state.layout()).len(), 3);
        let back = snapshot_page(state.page(), &|_| false, &|id| {
            state.get(id).unwrap().leaf(id)
        })
        .unwrap();
        assert_eq!(back, tab.page);
        // Leaves are numbered in snapshot order.
        assert_eq!(leaf_handles(&back.root), vec![1, 2, 3]);
    }

    #[test]
    fn leaves_left_out_collapse_their_split() {
        let layout = split(
            SplitAxis::Vertical,
            0.5,
            pane("/a", None),
            split(
                SplitAxis::Horizontal,
                0.7,
                pane("/b", None),
                pane("/c", None),
            ),
        );
        let page = layout.page(0);
        let leaf = |id: PaneId| PaneSnap::of_leaf(page.root.find(patina_ids::PaneId(id)).unwrap());
        let named = |cwd: &'static str| move |id: PaneId| leaf(id).cwd.as_deref() == Some(cwd);
        let tree = |skip: &dyn Fn(PaneId) -> bool| {
            snapshot_page(&page, skip, &|id| leaf(id).leaf(id)).map(|page| Layout::of(&page.root))
        };
        // Nothing left out: as it is.
        assert_eq!(tree(&|_| false), Some(layout.clone()));
        // "/c" left out: its split becomes "/b".
        assert_eq!(
            tree(&named("/c")),
            Some(split(
                SplitAxis::Vertical,
                0.5,
                pane("/a", None),
                pane("/b", None)
            ))
        );
        // "/a" left out: the other side as it is.
        let rest = tree(&named("/a")).unwrap();
        let Layout::Split { axis, ratio, .. } = rest else {
            panic!("a split")
        };
        assert_eq!(axis, SplitAxis::Horizontal);
        assert!((ratio - 0.7).abs() < 1e-5);
        assert_eq!(tree(&|_| true), None);
    }

    #[test]
    fn failing_leaves_collapse_the_split() {
        let layout = split(SplitAxis::Vertical, 0.5, pane("/a", None), pane("/b", None));
        let saved = layout.page(0);
        // Only the second shell started, and got the id 7.
        let page = restored_page(&saved, &HashMap::from([(2, 7)])).unwrap();
        assert_eq!(Layout::of(&page.root), pane("/b", None));
        assert_eq!((leaf_handles(&page.root), page.focus.0), (vec![7], 7));
        assert!(restored_page(&saved, &HashMap::new()).is_none());
    }

    #[test]
    fn focus_follows_the_saved_leaf_when_shells_fail() {
        let layout = split(
            SplitAxis::Vertical,
            0.5,
            pane("/a", None),
            split(SplitAxis::Vertical, 0.5, pane("/b", None), pane("/c", None)),
        );
        // Leaves [A, B, C] (ids 1, 2, 3), focus on B. A failed: B and C got ids 11 and 12.
        let saved = layout.page(1);
        let page = restored_page(&saved, &HashMap::from([(2, 11), (3, 12)])).unwrap();
        assert_eq!((leaf_handles(&page.root), page.focus.0), (vec![11, 12], 11));
        let page = restored_page(&saved, &HashMap::from([(1, 10), (2, 11), (3, 12)])).unwrap();
        assert_eq!(page.focus.0, 11);
        // The focused leaf itself failed: the first pane.
        let page = restored_page(&saved, &HashMap::from([(1, 10), (3, 12)])).unwrap();
        assert_eq!((leaf_handles(&page.root), page.focus.0), (vec![10, 12], 10));
    }

    #[test]
    fn limits_are_generous_and_survive_the_json_round_trip() {
        let dir = temp_dir("limits");
        let file = dir.join("session.json");
        // Many tabs: the first MAX_TABS are kept, in order.
        let tabs: Vec<TabSnap> = (0..MAX_TABS + 44)
            .map(|i| TabSnap {
                options: TabOptions::default(),
                title: None,
                group: None,
                page: crate::session_state::testing::page(pane(&format!("/t{i}"), None), 0),
            })
            .collect();
        save(
            &file,
            &Snapshot {
                windows: Vec::new(),
                version: VERSION,
                active: 3,
                tabs,
            },
        )
        .unwrap();
        let loaded = load(&file).unwrap();
        assert_eq!(loaded.tabs.len(), MAX_TABS);
        assert_eq!(
            testing::tree(&loaded.tabs[MAX_TABS - 1]),
            pane(&format!("/t{}", MAX_TABS - 1), None)
        );
        assert_eq!(loaded.active, 3);
        // A tab nested as deep as allowed, with as many panes as allowed, still loads.
        let mut chain = pane("/", None);
        for level in 1..patina_layout::MAX_DEPTH {
            let axis = if level % 2 == 0 {
                SplitAxis::Horizontal
            } else {
                SplitAxis::Vertical
            };
            chain = split(axis, 0.5, chain, pane("/", None));
        }
        let mut wide = pane("/", None);
        while wide.leaf_count() < MAX_PANES_PER_TAB {
            wide = split(SplitAxis::Horizontal, 0.5, wide.clone(), wide);
        }
        assert_eq!(wide.leaf_count(), MAX_PANES_PER_TAB);
        let snapshot = Snapshot {
            windows: Vec::new(),
            version: VERSION,
            active: 1,
            tabs: vec![
                TabSnap {
                    options: TabOptions::default(),
                    title: None,
                    group: None,
                    page: crate::session_state::testing::page(chain, patina_layout::MAX_DEPTH),
                },
                TabSnap {
                    options: TabOptions::default(),
                    title: None,
                    group: None,
                    page: crate::session_state::testing::page(wide, 200),
                },
            ],
        };
        save(&file, &snapshot).unwrap();
        assert_eq!(load(&file), Some(snapshot));
        const { assert!(MAX_TABS >= 256 && MAX_PANES_PER_TAB >= 256) };
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_replaces_a_stale_temp_file_without_following_it() {
        let dir = temp_dir("stale");
        let file = dir.join("patina").join("session.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, "precious").unwrap();
        let stale = crate::config::next_temp_path(&file);
        std::os::unix::fs::symlink(&victim, &stale).unwrap();
        save(&file, &sample()).unwrap();
        assert_eq!(load(&file), Some(sample()));
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "precious");
        assert!(!stale.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_fifo_or_a_linked_folder_is_no_session() {
        let dir = temp_dir("fifo");
        // Reading a FIFO gives up at once instead of waiting for a writer.
        let fifo = dir.join("session.json");
        crate::config::make_fifo(&fifo);
        let (done, finished) = std::sync::mpsc::channel();
        let reader = fifo.clone();
        std::thread::spawn(move || {
            let _ = done.send(load(&reader));
        });
        assert_eq!(
            finished.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(None)
        );
        // A state folder that is a symbolic link is not written through.
        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let link = dir.join("linked");
        std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
        assert!(save(&link.join("session.json"), &sample()).is_err());
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_backup_copies_only_a_regular_session_file() {
        let dir = temp_dir("back-up");
        let file = dir.join("session.json");
        let backup = dir.join("session.json.bak");
        // A link in place of the session file is not read: an error, and no copy.
        let elsewhere = dir.join("elsewhere.json");
        std::fs::write(&elsewhere, "not the session").unwrap();
        std::os::unix::fs::symlink(&elsewhere, &file).unwrap();
        assert!(back_up(&file, &backup).is_err());
        assert!(std::fs::symlink_metadata(&backup).is_err());
        // A regular one is copied (mode 600), and copying it again is fine.
        std::fs::remove_file(&file).unwrap();
        save(&file, &sample()).unwrap();
        back_up(&file, &backup).unwrap();
        assert_eq!(
            std::fs::read(&backup).unwrap(),
            std::fs::read(&file).unwrap()
        );
        assert_eq!(mode_of(&backup), 0o600);
        back_up(&file, &backup).unwrap();
        assert_eq!(
            std::fs::read_to_string(&elsewhere).unwrap(),
            "not the session"
        );
    }

    #[test]
    fn only_one_process_claims_the_session() {
        let dir = temp_dir("claim");
        let file = dir.join("patina").join("session.json");
        let Claim::Owner(Some(first)) = claim(&file) else {
            panic!("the first claim gets the lock");
        };
        assert_eq!(
            mode_of(&dir.join("patina").join("session.json.lock")),
            0o600
        );
        // A second claim (another window; here another open file in the same process) is refused.
        assert!(matches!(claim(&file), Claim::Busy));
        drop(first);
        assert!(matches!(claim(&file), Claim::Owner(Some(_))));
        // A symbolic link in place of the lock file is not followed.
        let other = dir.join("other").join("session.json");
        std::fs::create_dir_all(other.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(
            dir.join("victim"),
            dir.join("other").join("session.json.lock"),
        )
        .unwrap();
        assert!(matches!(claim(&other), Claim::Owner(None)));
        assert!(!dir.join("victim").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn mode_of(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn json_round_trip_keeps_everything() {
        let snapshot = sample();
        let json = serde_json::to_string(&snapshot).unwrap();
        let back: Snapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(back, snapshot);
        assert_eq!(sanitize(back), Some(snapshot));
    }

    fn tab_with(options: TabOptions) -> TabSnap {
        TabSnap {
            title: None,
            page: crate::session_state::testing::page(pane("/tmp", None), 0),
            group: None,
            options,
        }
    }

    #[test]
    fn tab_options_are_saved_and_read_back() {
        let options = TabOptions {
            name: Some("Logs".to_owned()),
            color: Some(TabColor::Copper),
            pinned: true,
            protected: true,
        };
        let snapshot = Snapshot::new(
            0,
            vec![tab_with(options.clone()), tab_with(TabOptions::default())],
        );
        let json = serde_json::to_string(&snapshot).unwrap();
        assert!(json.contains("\"tab_name\":\"Logs\""), "{json}");
        assert!(json.contains("\"tab_color\":\"copper\""), "{json}");
        assert!(json.contains("\"pinned\":true") && json.contains("\"protected\":true"));
        // Plain tabs write none of the fields.
        assert_eq!(json.matches("pinned").count(), 1, "{json}");
        let back: Snapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(back, snapshot);
        assert_eq!(sanitize(back).unwrap().tabs[0].options, options);
    }

    #[test]
    fn tab_options_of_older_files_and_wrong_shapes_count_as_absent() {
        let old = r#"{"version":1,"active":0,"tabs":[{"layout":{"type":"pane"}}]}"#;
        let snapshot: Snapshot = serde_json::from_str(&upgrade(old)).unwrap();
        assert_eq!(snapshot.tabs[0].options, TabOptions::default());
        let odd = r#"{"version":1,"active":0,"tabs":[{"layout":{"type":"pane"},
            "tab_name":7,"tab_color":"purple","pinned":"yes","protected":null}]}"#;
        let snapshot: Snapshot = serde_json::from_str(&upgrade(odd)).unwrap();
        assert_eq!(snapshot.tabs[0].options, TabOptions::default());
    }

    #[test]
    fn tab_names_are_cleaned_and_pinned_tabs_come_first() {
        let hostile = TabOptions {
            name: Some(format!("  a\u{202e}b\x1b[31m{}  ", "x".repeat(300))),
            ..TabOptions::default()
        };
        let blank = TabOptions {
            name: Some(" \t ".to_owned()),
            ..TabOptions::default()
        };
        let pinned = TabOptions {
            pinned: true,
            ..TabOptions::default()
        };
        let snapshot = Snapshot::new(
            0,
            vec![
                tab_with(pinned.clone()),
                tab_with(hostile),
                tab_with(blank),
                tab_with(pinned.clone()),
            ],
        );
        let clean = sanitize(snapshot).unwrap();
        let name = clean.tabs[1].options.name.clone().unwrap();
        assert!(name.starts_with("ab[31m"), "{name:?}");
        assert!(!name
            .chars()
            .any(|c| c.is_control() || crate::cleantext::is_hidden(c)));
        assert_eq!(name.chars().count(), crate::panename::MAX_NAME_CHARS);
        assert_eq!(
            clean.tabs[2].options.name, None,
            "blank: the automatic title"
        );
        let pins: Vec<bool> = clean.tabs.iter().map(|tab| tab.options.pinned).collect();
        assert_eq!(
            pins,
            [true, false, false, false],
            "a pinned tab after others is not pinned"
        );
        // Sanitising again changes nothing.
        assert_eq!(sanitize(clean.clone()), Some(clean));
    }

    #[test]
    fn sanitize_clamps_and_cleans() {
        let layout = split(
            SplitAxis::Horizontal,
            f32::NAN,
            split(
                SplitAxis::Vertical,
                5.0,
                pane("relative/path", Some("  \u{1b}[31mred\n  ")),
                pane("/ok\nbad", Some("   ")),
            ),
            pane(&"/".repeat(MAX_PATH_BYTES + 1), Some(&"x".repeat(500))),
        );
        let snapshot = Snapshot {
            windows: Vec::new(),
            version: VERSION,
            active: 9,
            tabs: vec![TabSnap {
                options: TabOptions::default(),
                title: None,
                group: None,
                page: crate::session_state::testing::page(layout, 7),
            }],
        };
        let clean = sanitize(snapshot).unwrap();
        assert_eq!(clean.active, 0);
        let Layout::Split { a, b, .. } = &testing::tree(&clean.tabs[0]) else {
            panic!()
        };
        let Layout::Split { a: x, b: y, .. } = &**a else {
            panic!()
        };
        assert_eq!(
            **x,
            Layout::Pane {
                cwd: None,
                name: Some("[31mred".to_owned()),
                launch: None,
                excluded: false,
                profile: None,
                agent: None,
                plugin_view: None,
            }
        );
        assert_eq!(
            **y,
            Layout::Pane {
                cwd: None,
                name: None,
                launch: None,
                excluded: false,
                profile: None,
                agent: None,
                plugin_view: None,
            }
        );
        let Layout::Pane { cwd, name, .. } = &**b else {
            panic!()
        };
        assert_eq!(*cwd, None);
        assert_eq!(
            name.as_ref().unwrap().chars().count(),
            crate::panename::MAX_NAME_CHARS
        );
    }

    #[test]
    fn weights_outside_the_limits_are_put_right_when_a_file_is_read() {
        let dir = temp_dir("weights");
        let file = dir.join("session.json");
        let text = |first: f64| {
            upgrade(&format!(
                r#"{{"version":1,"active":0,"tabs":[{{"layout":{{"type":"split","axis":"vertical","ratio":{first},
                "a":{{"type":"pane","cwd":"/a"}},"b":{{"type":"pane","cwd":"/b"}}}}}}]}}"#
            ))
        };
        std::fs::write(&file, text(0.0001)).unwrap();
        let loaded = load(&file).unwrap();
        let Layout::Split { ratio, .. } = testing::tree(&loaded.tabs[0]) else {
            panic!("a split")
        };
        assert!(ratio >= patina_layout::MIN_SHARE - 1e-6, "{ratio}");
        // A weight that is not positive is no layout at all.
        std::fs::write(&file, text(-1.0)).unwrap();
        assert_eq!(load(&file), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_enforces_limits_and_version() {
        let mut snapshot = sample();
        snapshot.version = VERSION + 1;
        assert_eq!(sanitize(snapshot), None);
        let mut snapshot = sample();
        snapshot.version = 0;
        assert_eq!(sanitize(snapshot), None);
        // Too many tabs: cut off.
        let tabs = (0..MAX_TABS + 10)
            .map(|_| TabSnap {
                options: TabOptions::default(),
                title: None,
                group: None,
                page: crate::session_state::testing::page(pane("/", None), 0),
            })
            .collect();
        let many = sanitize(Snapshot {
            windows: Vec::new(),
            version: VERSION,
            active: 5,
            tabs,
        })
        .unwrap();
        assert_eq!(many.tabs.len(), MAX_TABS);
        // Too many panes: the tab is dropped, the active index follows.
        let chain = too_wide();
        let wide = too_wide();
        let cleaned = sanitize(Snapshot {
            windows: Vec::new(),
            version: VERSION,
            active: 3,
            tabs: vec![
                TabSnap {
                    options: TabOptions::default(),
                    title: None,
                    group: None,
                    page: crate::session_state::testing::page(chain, 0),
                },
                TabSnap {
                    options: TabOptions::default(),
                    title: None,
                    group: None,
                    page: crate::session_state::testing::page(wide, 0),
                },
                TabSnap {
                    options: TabOptions::default(),
                    title: None,
                    group: None,
                    page: crate::session_state::testing::page(pane("/a", None), 0),
                },
                TabSnap {
                    options: TabOptions::default(),
                    title: None,
                    group: None,
                    page: crate::session_state::testing::page(pane("/b", None), 0),
                },
            ],
        })
        .unwrap();
        assert_eq!(cleaned.tabs.len(), 2);
        assert_eq!(cleaned.active, 1);
        assert_eq!(testing::tree(&cleaned.tabs[1]), pane("/b", None));
        // Nothing usable at all.
        assert_eq!(
            sanitize(Snapshot {
                windows: Vec::new(),
                version: VERSION,
                active: 0,
                tabs: vec![]
            }),
            None
        );
    }

    #[test]
    fn hostile_files_never_load() {
        let dir = temp_dir("hostile");
        let file = dir.join("session.json");
        let write = |content: &[u8]| std::fs::write(&file, content).unwrap();
        assert_eq!(load(&dir.join("missing.json")), None);
        for content in [
            &b""[..],
            b"not json",
            b"{\"version\":1}",
            b"{\"version\":2,\"active\":0,\"tabs\":[{\"page\":{\"nope\":1}}]}",
            b"{\"version\":2,\"active\":0,\"tabs\":[{\"layout\":{\"type\":\"pane\"}}]}",
            b"{\"version\":99,\"active\":0,\"tabs\":[{\"page\":{\"format\":1,\"id\":1,\"root\":{\"type\":\"leaf\",\"id\":1,\"kind\":\"terminal\"},\"focus\":1}}]}",
            // Pages that break a rule of the layout crate: an unknown pane in the focus, a
            // pane twice, a weight below zero, a kind that is no id.
            b"{\"version\":2,\"active\":0,\"tabs\":[{\"page\":{\"format\":1,\"id\":1,\"root\":{\"type\":\"leaf\",\"id\":1,\"kind\":\"terminal\"},\"focus\":2}}]}",
            b"{\"version\":2,\"active\":0,\"tabs\":[{\"page\":{\"format\":1,\"id\":1,\"root\":{\"type\":\"leaf\",\"id\":1,\"kind\":\"Terminal!\"},\"focus\":1}}]}",
            b"{\"version\":2,\"active\":0,\"tabs\":[{\"page\":{\"id\":1,\"root\":{\"type\":\"leaf\",\"id\":1,\"kind\":\"terminal\"},\"focus\":1}}]}",
            b"{\"version\":1,\"active\":-1,\"tabs\":[]}",
            b"\xff\xfe\x00",
        ] {
            write(content);
            assert_eq!(load(&file), None, "{:?}", String::from_utf8_lossy(content));
        }
        // Absurd nesting is rejected by the parser's recursion limit, not by a stack overflow.
        let deep = format!(
            "{{\"version\":2,\"active\":0,\"tabs\":[{{\"page\":{{\"format\":1,\"id\":1,\"focus\":1,\"root\":{}{}}}}}]}}",
            "{\"type\":\"split\",\"axis\":\"vertical\",\"parts\":[{\"weight\":0.5,\"node\":{\"type\":\"leaf\",\"id\":1,\"kind\":\"terminal\"}},{\"weight\":0.5,\"node\":".repeat(5000),
            "{\"type\":\"leaf\",\"id\":2,\"kind\":\"terminal\"}"
        );
        write(deep.as_bytes());
        assert_eq!(load(&file), None);
        // Oversized file.
        let big = format!(
            "{{\"version\":1,\"active\":0,\"tabs\":[],\"pad\":\"{}\"}}",
            "a".repeat(MAX_FILE_BYTES as usize)
        );
        write(big.as_bytes());
        assert_eq!(load(&file), None);
        // Unknown extra fields and missing optional ones are fine.
        write(upgrade(r#"{"version":1,"active":0,"extra":true,"tabs":[{"layout":{"type":"pane","cwd":"/tmp","unknown":[1]}}]}"#).as_bytes());
        let loaded = load(&file).unwrap();
        assert_eq!(
            testing::tree(&loaded.tabs[0]),
            Layout::Pane {
                cwd: Some("/tmp".to_owned()),
                name: None,
                launch: None,
                excluded: false,
                profile: None,
                agent: None,
                plugin_view: None,
            }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn host_pane(host: &str, user: Option<&str>, connect: Connect, excluded: bool) -> Layout {
        Layout::Pane {
            cwd: None,
            name: Some(host.to_owned()),
            launch: LaunchSnap::new(host, user, connect),
            excluded,
            profile: None,
            agent: None,
            plugin_view: None,
        }
    }

    fn group_tab(key: u64, name: &str, layout: Layout) -> TabSnap {
        TabSnap {
            options: TabOptions::default(),
            title: Some(format!("{name} tab")),
            group: Some(GroupSnap::new(key, name)),
            page: crate::session_state::testing::page(layout, 0),
        }
    }

    fn launch_of(layout: &Layout) -> Option<&LaunchSnap> {
        match layout {
            Layout::Pane { launch, .. } => launch.as_ref(),
            Layout::Split { .. } => panic!("not a pane"),
        }
    }

    /// A tab built by hand with arbitrary group numbers (as a hostile file could).
    fn raw_group_tab(key: u64, name: &str, index: usize, count: usize) -> TabSnap {
        TabSnap {
            options: TabOptions::default(),
            title: Some(format!("t{key}/{index}")),
            group: Some(GroupSnap {
                key,
                name: name.to_owned(),
                index,
                count,
            }),
            page: crate::session_state::testing::page(pane("/", None), 0),
        }
    }

    #[test]
    fn a_file_of_2x_is_not_read_and_the_new_one_has_no_extras() {
        // The 2.x file (a `layout` tree per tab) is not migrated: it is no session.
        let old = r#"{"version": 1, "active": 0, "tabs": [
            { "focus": 0, "layout": { "type": "pane", "cwd": "/usr", "name": null } } ]}"#;
        let dir = temp_dir("old-format");
        let file = dir.join("session.json");
        std::fs::write(&file, old).unwrap();
        assert_eq!(load(&file), None);
        // The same panes in the new shape load.
        std::fs::write(&file, upgrade(old)).unwrap();
        assert_eq!(load(&file).unwrap().tabs.len(), 1);
        // A session without hosts, groups or exclusions has none of their keys.
        let json = serde_json::to_string(&sample()).unwrap();
        for key in ["launch", "excluded", "group", "profile"] {
            assert!(!json.contains(key), "{json}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hosts_groups_and_exclusions_round_trip() {
        let dir = temp_dir("groups");
        let file = dir.join("session.json");
        let grid = split(
            SplitAxis::Vertical,
            0.5,
            host_pane("dns-live-01", Some("root"), Connect::Ssh, false),
            host_pane("fe80::1%eth0", None, Connect::Tsh, true),
        );
        let snapshot = Snapshot::new(
            2,
            vec![
                TabSnap {
                    options: TabOptions::default(),
                    title: None,
                    group: None,
                    page: crate::session_state::testing::page(pane("/usr", Some("mine")), 0),
                },
                group_tab(41, "DNS live", grid),
                group_tab(
                    41,
                    "DNS live",
                    host_pane("[2001:db8::1]", Some("ops.user"), Connect::Ssh, false),
                ),
            ],
        );
        assert_eq!(snapshot.version, VERSION);
        assert_eq!(
            snapshot.tabs[1].group,
            Some(GroupSnap {
                key: 41,
                name: "DNS live".into(),
                index: 0,
                count: 2
            })
        );
        assert_eq!(
            snapshot.tabs[2].group,
            Some(GroupSnap {
                key: 41,
                name: "DNS live".into(),
                index: 1,
                count: 2
            })
        );
        save(&file, &snapshot).unwrap();
        let loaded = load(&file).unwrap();
        assert_eq!(loaded, snapshot);
        assert_eq!(groups(&loaded), vec![vec![1, 2]]);
        // Only host, user and ssh/tsh are written: no command line.
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(
            text.contains("\"connect\": \"tsh\"")
                && !text.contains("argv")
                && !text.contains("\"-l\""),
            "{text}"
        );

        // Per pane, in leaf order.
        let leaves = loaded.tabs[1].panes();
        let first = leaves[0].valid_launch().unwrap();
        assert_eq!(
            (first.host(), first.user(), first.connect()),
            ("dns-live-01", Some("root"), Connect::Ssh)
        );
        assert!(!leaves[0].excluded);
        let second = leaves[1].valid_launch().unwrap();
        assert_eq!(
            (second.host(), second.user(), second.connect()),
            ("fe80::1%eth0", None, Connect::Tsh)
        );
        assert!(leaves[1].excluded);
        assert_eq!(loaded.tabs[0].panes()[0].valid_launch(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn excluded_survives_the_panes_and_json() {
        let layout = split(
            SplitAxis::Horizontal,
            0.4,
            Layout::Pane {
                cwd: None,
                name: None,
                launch: None,
                excluded: true,
                profile: None,
                agent: None,
                plugin_view: None,
            },
            pane("/", None),
        );
        let page = layout.page(1);
        let contents = page
            .root
            .leaves()
            .into_iter()
            .map(|leaf| (leaf.id.0, PaneSnap::of_leaf(leaf)))
            .collect();
        let state = crate::pages::Panes::from_valid_page(page, contents).unwrap();
        let back = snapshot_page(state.page(), &|_| false, &|id| {
            state.get(id).unwrap().leaf(id)
        });
        assert_eq!(
            back.map(|page| Layout::of(&page.root)),
            Some(layout.clone())
        );
        let snapshot = Snapshot::new(
            0,
            vec![TabSnap {
                options: TabOptions::default(),
                title: None,
                group: None,
                page: testing::page(layout, 1),
            }],
        );
        let json = serde_json::to_string(&snapshot).unwrap();
        assert_eq!(json.matches("\"excluded\":true").count(), 1, "{json}");
        assert_eq!(
            sanitize(serde_json::from_str(&json).unwrap()),
            Some(snapshot)
        );
    }

    #[test]
    fn invalid_host_or_user_drops_only_the_launch() {
        assert!(LaunchSnap::new("-oProxyCommand=evil", None, Connect::Ssh).is_none());
        assert!(LaunchSnap::new("web01", Some("-l"), Connect::Ssh).is_none());
        assert!(LaunchSnap::new("web01", Some(""), Connect::Tsh).is_none());
        assert!(LaunchSnap::new("web 01", None, Connect::Ssh).is_none());
        assert!(LaunchSnap::new("web01", Some("root"), Connect::Tsh).is_some());
        let json = r#"{"version":1,"active":0,"tabs":[{"layout":{"type":"split","axis":"vertical","ratio":0.5,
            "a":{"type":"pane","cwd":"/tmp","name":"web01","launch":{"host":"web01","user":"root;id","connect":"ssh"},"excluded":true},
            "b":{"type":"pane","launch":{"host":"db1","connect":"tsh"}}}}]}"#;
        let loaded = sanitize(serde_json::from_str(&upgrade(json)).unwrap()).unwrap();
        let tree = testing::tree(&loaded.tabs[0]);
        let Layout::Split { a, b, .. } = &tree else {
            panic!()
        };
        // The pane stays (a plain shell in its directory), only its launch is gone.
        assert_eq!(
            **a,
            Layout::Pane {
                cwd: Some("/tmp".into()),
                name: Some("web01".into()),
                launch: None,
                excluded: true,
                profile: None,
                agent: None,
                plugin_view: None,
            }
        );
        assert_eq!(
            launch_of(b),
            LaunchSnap::new("db1", None, Connect::Tsh).as_ref()
        );
        // The accessor checks again, even on a snapshot that never went through `sanitize`.
        let unchecked = PaneSnap {
            launch: Some(LaunchSnap {
                host: "-x".into(),
                user: None,
                connect: Connect::Ssh,
            }),
            ..PaneSnap::default()
        };
        assert_eq!(unchecked.valid_launch(), None);
    }

    #[test]
    fn hostile_group_and_host_fields_are_cleaned_or_dropped() {
        let huge = "N".repeat(100_000);
        // A pane keeps at most 64 KiB of state in a page: a host just under that is oversized
        // for a host and goes, a pane with more refuses the whole file (below).
        let big = "N".repeat(60_000);
        let json = format!(
            r#"{{"version":1,"active":0,"tabs":[
              {{"title":"a","group":{{"key":1,"name":"{huge}","index":0,"count":1}},"layout":{{"type":"split","axis":"vertical","ratio":0.5,
                "a":{{"type":"pane","launch":{{"host":"-oProxyCommand=sh","connect":"ssh"}}}},
                "b":{{"type":"pane","launch":{{"host":"web01\u001b[2J","user":"root"}}}}}}}},
              {{"title":"b","group":{{"key":2,"name":"\u001b]0;pwned\u0007 ops\n","index":0,"count":1}},"layout":{{"type":"split","axis":"vertical","ratio":0.5,
                "a":{{"type":"pane","launch":{{"host":"{big}"}}}},
                "b":{{"type":"pane","launch":{{"host":"ok","connect":"rsh"}},"excluded":"yes"}}}}}},
              {{"title":"c","group":{{"key":3,"name":"\u0007\u0008  ","index":0,"count":1}},"layout":{{"type":"pane","launch":5}}}},
              {{"title":"d","group":"everything","layout":{{"type":"pane","launch":null,"excluded":null}}}},
              {{"title":"e","group":{{"key":-1,"name":"x","index":0,"count":1}},"layout":{{"type":"pane"}}}}
            ]}}"#
        );
        let dir = temp_dir("hostile-groups");
        let file = dir.join("session.json");
        std::fs::write(&file, upgrade(&json)).unwrap();
        // Nothing of this rejects the session.
        let loaded = load(&file).unwrap();
        assert_eq!(loaded.tabs.len(), 5);
        let titles: Vec<_> = loaded
            .tabs
            .iter()
            .map(|tab| tab.title.as_deref().unwrap())
            .collect();
        assert_eq!(titles, ["a", "b", "c", "d", "e"]);
        // A huge name is cut, control characters are removed.
        let name = &loaded.tabs[0].group.as_ref().unwrap().name;
        assert_eq!(name.chars().count(), MAX_GROUP_NAME_CHARS);
        assert_eq!(loaded.tabs[1].group.as_ref().unwrap().name, "]0;pwned ops");
        // A name that is empty once cleaned, or a group of the wrong shape: plain tabs.
        assert!(loaded.tabs[2..].iter().all(|tab| tab.group.is_none()));
        assert_eq!(groups(&loaded), vec![vec![0], vec![1]]);
        // No launch survives: option-like host, control characters, oversized host,
        // unknown connect value, wrong shapes. Wrong shapes elsewhere count as absent.
        let leaves: Vec<PaneSnap> = loaded.tabs.iter().flat_map(TabSnap::panes).collect();
        assert_eq!(leaves.len(), 7);
        assert!(
            leaves
                .iter()
                .all(|leaf| leaf.launch.is_none() && !leaf.excluded),
            "{leaves:?}"
        );
        // The cleaned file is small again.
        save(&file, &loaded).unwrap();
        assert!(std::fs::metadata(&file).unwrap().len() < 4096);
        // A pane with more state than a page allows: the file is not used.
        let over = format!(
            r#"{{"version":1,"active":0,"tabs":[{{"layout":{{"type":"pane","cwd":"/{}"}}}}]}}"#,
            "d".repeat(70_000)
        );
        std::fs::write(&file, upgrade(&over)).unwrap();
        assert!(load(&file).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn groups_regroup_by_key_and_inconsistent_groups_become_plain_tabs() {
        // Interleaved groups (tabs moved by the user) regroup by key, in tab order.
        let snapshot = Snapshot::new(
            0,
            vec![
                group_tab(7, "web", pane("/", None)),
                group_tab(3, "db", pane("/", None)),
                TabSnap {
                    options: TabOptions::default(),
                    title: None,
                    group: None,
                    page: crate::session_state::testing::page(pane("/", None), 0),
                },
                group_tab(7, "web", pane("/", None)),
                group_tab(3, "db", pane("/", None)),
                group_tab(7, "web", pane("/", None)),
            ],
        );
        let loaded = sanitize(snapshot.clone()).unwrap();
        assert_eq!(loaded, snapshot);
        assert_eq!(groups(&loaded), vec![vec![0, 3, 5], vec![1, 4]]);
        assert_eq!(
            loaded.tabs[5].group.as_ref().map(|g| (g.index, g.count)),
            Some((2, 3))
        );

        // Inconsistent groups: wrong count, a missing or repeated index, indices out
        // of tab order, differing names, never numbered. A good group stays.
        let cleaned = sanitize(Snapshot {
            windows: Vec::new(),
            version: VERSION,
            active: 0,
            tabs: vec![
                raw_group_tab(1, "count", 0, 3),
                raw_group_tab(1, "count", 1, 3),
                raw_group_tab(2, "gap", 0, 2),
                raw_group_tab(2, "gap", 0, 2),
                raw_group_tab(3, "order", 1, 2),
                raw_group_tab(3, "order", 0, 2),
                raw_group_tab(4, "name", 0, 2),
                raw_group_tab(4, "other", 1, 2),
                group_tab(5, "unnumbered", pane("/", None)),
                raw_group_tab(6, "good", 0, 2),
                raw_group_tab(6, "good", 1, 2),
            ],
        })
        .unwrap();
        assert_eq!(groups(&cleaned), vec![vec![9, 10]]);
        assert!(cleaned.tabs[..9].iter().all(|tab| tab.group.is_none()));
        // The tabs themselves and their titles stay.
        assert_eq!(cleaned.tabs.len(), 11);
        assert_eq!(cleaned.tabs[3].title.as_deref(), Some("t2/0"));

        // A group tab dropped for its size leaves the rest of its group incomplete.
        let mut wide = pane("/", None);
        for _ in 0..MAX_PANES_PER_TAB {
            wide = split(SplitAxis::Vertical, 0.5, wide, pane("/", None));
        }
        let partial = sanitize(Snapshot::new(
            0,
            vec![
                group_tab(9, "big", wide),
                group_tab(9, "big", pane("/", None)),
            ],
        ))
        .unwrap();
        assert_eq!(partial.tabs.len(), 1);
        assert_eq!(partial.tabs[0].group, None);
        assert_eq!(partial.tabs[0].title.as_deref(), Some("big tab"));
        assert!(groups(&partial).is_empty());
    }

    #[test]
    fn missing_directory_falls_back_to_home() {
        let home = Some(PathBuf::from("/home/someone"));
        assert_eq!(
            resolve_cwd(Some("/usr"), home.clone()),
            Some(PathBuf::from("/usr"))
        );
        assert_eq!(
            resolve_cwd(Some("/definitely/not/here"), home.clone()),
            home
        );
        // A file is not a directory.
        assert_eq!(resolve_cwd(Some("/etc/passwd"), home.clone()), home);
        assert_eq!(resolve_cwd(None, home.clone()), home);
        assert_eq!(resolve_cwd(Some("/nope"), None), None);
    }

    #[test]
    fn state_directory_follows_xdg() {
        let os = |s: &str| Some(OsString::from(s));
        assert_eq!(
            state_dir_from(os("/x/state"), os("/home/u")),
            Some(PathBuf::from("/x/state/patina"))
        );
        assert_eq!(
            state_dir_from(None, os("/home/u")),
            Some(PathBuf::from("/home/u/.local/state/patina"))
        );
        // Empty or relative XDG values are ignored, as the specification demands.
        assert_eq!(
            state_dir_from(os(""), os("/home/u")),
            Some(PathBuf::from("/home/u/.local/state/patina"))
        );
        assert_eq!(
            state_dir_from(os("rel/dir"), os("/home/u")),
            Some(PathBuf::from("/home/u/.local/state/patina"))
        );
        assert_eq!(state_dir_from(None, None), None);
        assert_eq!(state_dir_from(None, os("")), None);
        assert_eq!(
            default_file(),
            None,
            "tests must never address the real state directory"
        );
    }

    #[test]
    fn saving_is_private_atomic_and_readable() {
        let base = temp_dir("save");
        let file = base.join("state").join("patina").join("session.json");
        save(&file, &sample()).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(file.parent().unwrap()), 0o700);
        assert_eq!(load(&file), Some(sample()));
        // Overwriting leaves no temporary files behind and keeps the modes.
        let mut changed = sample();
        changed.active = 0;
        std::fs::set_permissions(
            file.parent().unwrap(),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        save(&file, &changed).unwrap();
        assert_eq!(load(&file), Some(changed));
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(file.parent().unwrap()), 0o700);
        assert_eq!(
            std::fs::read_dir(file.parent().unwrap()).unwrap().count(),
            1
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_profile_name_round_trips_and_old_or_odd_files_still_load() {
        let dir = temp_dir("profile");
        let file = dir.join("session.json");
        let with = Layout::Pane {
            cwd: Some("/tmp".into()),
            name: None,
            launch: None,
            excluded: false,
            profile: Some("Work".into()),
            agent: None,
            plugin_view: None,
        };
        let snapshot = Snapshot::new(
            0,
            vec![TabSnap {
                options: TabOptions::default(),
                title: None,
                group: None,
                page: crate::session_state::testing::page(with.clone(), 0),
            }],
        );
        save(&file, &snapshot).unwrap();
        assert!(std::fs::read_to_string(&file)
            .unwrap()
            .contains("\"profile\": \"Work\""));
        assert_eq!(load(&file).unwrap(), snapshot);
        // The profile is per pane, through the panes of a page.
        assert_eq!(with.pane().profile, Some("Work".to_owned()));

        // Files without the field, with a wrong type, or with a hostile name.
        for (text, expected) in [
            (r#"{"type":"pane","cwd":null,"name":null}"#, None),
            (r#"{"type":"pane","profile":null}"#, None),
            (r#"{"type":"pane","profile":42}"#, None),
            (r#"{"type":"pane","profile":["a"]}"#, None),
            (
                r#"{"type":"pane","profile":"  Wo\u001b[31mrk\u202e  "}"#,
                Some("Wo[31mrk"),
            ),
            (r#"{"type":"pane","profile":"\u001b"}"#, None),
        ] {
            let json = upgrade(&format!(
                r#"{{"version":1,"active":0,"tabs":[{{"focus":0,"layout":{text}}}]}}"#
            ));
            std::fs::write(&file, json).unwrap();
            let loaded = load(&file).unwrap_or_else(|| panic!("{text} should load"));
            let Layout::Pane { profile, .. } = &testing::tree(&loaded.tabs[0]) else {
                panic!()
            };
            assert_eq!(profile.as_deref(), expected, "{text}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_coding_agent_round_trips_and_old_or_odd_files_still_load() {
        let dir = temp_dir("agent");
        let file = dir.join("session.json");
        let with = Layout::Pane {
            cwd: Some("/tmp".into()),
            name: None,
            launch: None,
            excluded: false,
            profile: None,
            agent: Some("claude".into()),
            plugin_view: None,
        };
        let snapshot = Snapshot::new(
            0,
            vec![TabSnap {
                options: TabOptions::default(),
                title: None,
                group: None,
                page: crate::session_state::testing::page(with.clone(), 0),
            }],
        );
        save(&file, &snapshot).unwrap();
        assert!(std::fs::read_to_string(&file)
            .unwrap()
            .contains("\"agent\": \"claude\""));
        assert_eq!(load(&file).unwrap(), snapshot);
        assert_eq!(with.pane().agent, Some("claude".to_owned()));
        // Without an agent the field is not written: the file stays as older versions wrote it.
        let without = Snapshot::new(
            0,
            vec![TabSnap {
                page: crate::session_state::testing::page(
                    Layout::Pane {
                        cwd: Some("/tmp".into()),
                        name: None,
                        launch: None,
                        excluded: false,
                        profile: None,
                        agent: None,
                        plugin_view: None,
                    },
                    0,
                ),
                ..snapshot.tabs[0].clone()
            }],
        );
        save(&file, &without).unwrap();
        assert!(!std::fs::read_to_string(&file).unwrap().contains("agent"));

        // Files of older versions, a wrong type, an unknown program, a host pane.
        for (text, expected) in [
            (r#"{"type":"pane","cwd":"/tmp","name":null}"#, None),
            (r#"{"type":"pane","agent":null}"#, None),
            (r#"{"type":"pane","agent":42}"#, None),
            (r#"{"type":"pane","agent":["claude"]}"#, None),
            (
                r#"{"type":"pane","agent":"claude --continue; rm -rf ~"}"#,
                None,
            ),
            (r#"{"type":"pane","agent":"vim"}"#, None),
            (
                r#"{"type":"pane","name":"web","launch":{"host":"web01","connect":"ssh"},"agent":"claude"}"#,
                None,
            ),
            (r#"{"type":"pane","agent":"codex"}"#, Some("codex")),
        ] {
            let json = upgrade(&format!(
                r#"{{"version":1,"active":0,"tabs":[{{"focus":0,"layout":{text}}}]}}"#
            ));
            std::fs::write(&file, json).unwrap();
            let loaded = load(&file).unwrap_or_else(|| panic!("{text} should load"));
            let Layout::Pane { agent, .. } = &testing::tree(&loaded.tabs[0]) else {
                panic!()
            };
            assert_eq!(agent.as_deref(), expected, "{text}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn plain_tabs(count: usize) -> Vec<TabSnap> {
        (0..count)
            .map(|index| TabSnap {
                title: Some(format!("tab {index}")),
                ..tab_with(TabOptions::default())
            })
            .collect()
    }

    fn part(tabs: usize, active: usize) -> WindowSnap {
        WindowSnap {
            tabs,
            active,
            width: Some(800.0),
            height: Some(600.0),
            ..WindowSnap::default()
        }
    }

    fn titles(snapshot: &Snapshot) -> Vec<String> {
        snapshot
            .tabs
            .iter()
            .map(|tab| tab.title.clone().unwrap_or_default())
            .collect()
    }

    #[test]
    fn one_window_is_written_as_before_with_only_its_size() {
        let sizeless = WindowSnap {
            tabs: 2,
            ..WindowSnap::default()
        };
        let one = Snapshot::new(0, plain_tabs(2)).with_windows(vec![sizeless]);
        assert!(one.windows.is_empty());
        let text = serde_json::to_string(&one).unwrap();
        assert!(!text.contains("windows"), "{text}");
        // A file of 0.7 (no windows) reads as one window.
        let read: Snapshot = serde_json::from_str(&text).unwrap();
        assert_eq!(sanitize(read).unwrap().windows, Vec::new());
        // One window with its size (or maximised) keeps it; the tabs stay one list.
        let sized = Snapshot::new(1, plain_tabs(2)).with_windows(vec![part(2, 1)]);
        let text = serde_json::to_string(&sized).unwrap();
        assert!(text.contains("\"width\":800"), "{text}");
        let read = sanitize(serde_json::from_str(&text).unwrap()).unwrap();
        assert_eq!(read.window_counts(), [2]);
        assert_eq!(
            (read.windows[0].width, read.windows[0].height),
            (Some(800.0), Some(600.0))
        );
        assert_eq!(read.active, 1);
        let maximized = WindowSnap {
            tabs: 2,
            maximized: true,
            ..WindowSnap::default()
        };
        let one = Snapshot::new(0, plain_tabs(2)).with_windows(vec![maximized]);
        assert!(one.windows[0].maximized);
        // Versions before 0.8 read the same file as one list of tabs.
        let old: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(old["tabs"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn the_windows_of_a_session_are_read_back() {
        let saved = Snapshot::new(1, plain_tabs(5)).with_windows(vec![part(2, 1), part(3, 2)]);
        let text = serde_json::to_string(&saved).unwrap();
        assert!(text.contains("\"windows\""), "{text}");
        let read = sanitize(serde_json::from_str(&text).unwrap()).unwrap();
        assert_eq!(read, saved);
        assert_eq!(read.window_counts(), [2, 3]);
        // Versions before 0.8 read the same file as one list of tabs.
        let old: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(old["tabs"].as_array().unwrap().len(), 5);
    }

    #[test]
    fn windows_that_do_not_fit_the_tabs_are_ignored() {
        let windows = |windows: Vec<WindowSnap>| {
            let snapshot = Snapshot {
                version: VERSION,
                active: 1,
                tabs: plain_tabs(4),
                windows,
            };
            let clean = sanitize(snapshot).unwrap();
            assert_eq!(clean.tabs.len(), 4, "every tab is kept");
            assert_eq!(clean.active, 1);
            clean.windows
        };
        assert!(windows(vec![part(2, 0), part(1, 0)]).is_empty(), "too few");
        assert!(windows(vec![part(2, 0), part(3, 0)]).is_empty(), "too many");
        assert!(
            windows(vec![part(4, 0), part(0, 0)]).is_empty(),
            "empty window"
        );
        assert!(windows(vec![part(usize::MAX, 0), part(5, 0)]).is_empty());
        let many = vec![part(1, 0); MAX_WINDOWS + 1];
        let snapshot = Snapshot {
            version: VERSION,
            active: 0,
            tabs: plain_tabs(MAX_WINDOWS + 1),
            windows: many,
        };
        assert!(sanitize(snapshot).unwrap().windows.is_empty());
        // A value of the wrong shape counts as absent.
        let mut text: serde_json::Value =
            serde_json::to_value(Snapshot::new(0, plain_tabs(2))).unwrap();
        text["windows"] = serde_json::json!("two");
        let read: Snapshot = serde_json::from_value(text).unwrap();
        assert!(read.windows.is_empty());
        assert_eq!(read.tabs.len(), 2);
    }

    #[test]
    fn a_dropped_tab_leaves_its_window() {
        let chain = too_wide();
        let mut tabs = plain_tabs(5);
        // Window 2 shows its second tab, which is dropped: the next one is shown.
        tabs[3].page = chain.page(0);
        let snapshot = Snapshot {
            version: VERSION,
            active: 1,
            tabs: tabs.clone(),
            windows: vec![part(2, 1), part(3, 1)],
        };
        let clean = sanitize(snapshot).unwrap();
        assert_eq!(titles(&clean), ["tab 0", "tab 1", "tab 2", "tab 4"]);
        assert_eq!(clean.window_counts(), [2, 2]);
        assert_eq!(clean.windows[1].active, 1);
        assert_eq!(clean.active, 1);
        // A window without tabs goes; the one window left keeps its size.
        tabs[2].page = chain.page(0);
        tabs[4].page = chain.page(0);
        let snapshot = Snapshot {
            version: VERSION,
            active: 1,
            tabs,
            windows: vec![part(2, 1), part(3, 0)],
        };
        let clean = sanitize(snapshot).unwrap();
        assert_eq!(titles(&clean), ["tab 0", "tab 1"]);
        assert_eq!(clean.window_counts(), [2]);
        assert_eq!(clean.active, 1);
    }

    #[test]
    fn the_windows_of_a_session_are_cleaned() {
        let mut tabs = plain_tabs(4);
        // Pinned tabs come first in every window, not in the whole list.
        tabs[2].options.pinned = true;
        tabs[1].options.pinned = true;
        // A group that spans windows is no group.
        tabs[0].group = Some(GroupSnap::new(7, "web"));
        tabs[3].group = Some(GroupSnap::new(7, "web"));
        let mut snapshot = Snapshot::new(0, tabs);
        snapshot.windows = vec![
            WindowSnap {
                width: Some(f32::NAN),
                height: Some(1.0e9),
                dropdown: true,
                ..part(2, 5)
            },
            WindowSnap {
                width: Some(1.0),
                dropdown: true,
                ..part(2, 1)
            },
        ];
        let clean = sanitize(snapshot).unwrap();
        let pins: Vec<bool> = clean.tabs.iter().map(|tab| tab.options.pinned).collect();
        assert_eq!(pins, [false, false, true, false]);
        assert!(clean.tabs.iter().all(|tab| tab.group.is_none()));
        let [first, second] = &clean.windows[..] else {
            panic!("{:?}", clean.windows)
        };
        assert_eq!((first.width, first.height), (None, Some(MAX_WINDOW_SIDE)));
        assert_eq!(second.width, Some(MIN_WINDOW_SIDE));
        assert!(first.dropdown && !second.dropdown, "one dropdown window");
        assert_eq!(
            (first.active, clean.active),
            (0, 0),
            "out of range: the first"
        );
        assert_eq!(second.active, 1);
        assert_eq!(sanitize(clean.clone()), Some(clean));
    }

    #[test]
    fn the_dropdown_window_alone_is_kept_and_one_normal_window_only_with_its_size() {
        let alone = Snapshot::new(1, plain_tabs(2)).with_windows(vec![WindowSnap {
            dropdown: true,
            ..part(2, 1)
        }]);
        assert_eq!(alone.windows.len(), 1);
        let clean = sanitize(alone.clone()).unwrap();
        assert_eq!(clean, alone);
        assert_eq!(
            Snapshot::new(0, plain_tabs(2))
                .with_windows(vec![part(2, 1)])
                .windows
                .len(),
            1
        );
        assert!(Snapshot::new(0, plain_tabs(2))
            .with_windows(vec![WindowSnap {
                tabs: 2,
                ..WindowSnap::default()
            }])
            .windows
            .is_empty());
    }

    #[test]
    fn kept_tabs_keep_their_windows() {
        let three = Snapshot::new(1, plain_tabs(5)).with_windows(vec![part(2, 1), part(3, 2)]);
        let kept = three.clone().keep_tabs(&[true, false, true, true, true]);
        assert_eq!(kept.window_counts(), [1, 3]);
        assert_eq!((kept.active, kept.windows[0].active), (0, 0));
        assert_eq!(kept.windows[1].active, 2);
        let kept = three.clone().keep_tabs(&[true, true, true, false, true]);
        assert_eq!(kept.window_counts(), [2, 2]);
        assert_eq!(kept.windows[1].active, 1, "the shown tab follows");
        assert_eq!(kept.active, 1);
        let kept = three.keep_tabs(&[false, false]);
        assert_eq!(kept.window_counts(), [3], "one window left");
        assert_eq!(titles(&kept), ["tab 2", "tab 3", "tab 4"]);
        assert_eq!(kept.active, 2);
        let one = Snapshot::new(1, plain_tabs(2));
        assert_eq!(
            one.clone().keep_tabs(&[true, true]),
            one,
            "all kept: unchanged"
        );
    }
}
