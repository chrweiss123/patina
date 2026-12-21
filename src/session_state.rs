// SPDX-License-Identifier: GPL-3.0-or-later
//! Remembering the window layout between runs (not to be confused with
//! `session.rs`, which wraps the PTY).
//!
//! What is stored: the tabs (order and which one is active), each tab's split
//! tree (axis and ratio of every split) and, per pane, its working directory and
//! its user-chosen name, plus the fixed title of host group tabs. Nothing else -
//! in particular no screen contents. Group panes (e.g. `ssh`) come back as plain
//! shells without their host name; the group itself and broadcast are not kept.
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

use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use iced::widget::pane_grid::{self, Axis, Configuration};
use serde::{Deserialize, Serialize};

/// Schema version of the file; other versions are ignored.
pub const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 1024 * 1024;
// Bounds against hostile files, far above what the app produces in practice (it
// enforces no limits itself). The JSON parser's recursion limit (128 levels)
// caps the readable nesting anyway; `MAX_DEPTH` stays well below it.
const MAX_TABS: usize = 256;
const MAX_PANES_PER_TAB: usize = 256;
const MAX_DEPTH: usize = 100;
const MAX_PATH_BYTES: usize = 4096;
const MIN_RATIO: f32 = 0.1;
const MAX_RATIO: f32 = 0.9;
const FILE_NAME: &str = "session.json";
const DIR_NAME: &str = "patina";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: u32,
    /// Index of the visible tab in `tabs`.
    pub active: usize,
    pub tabs: Vec<TabSnap>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TabSnap {
    /// Fixed tab title (tabs of a host group); `None`: the focused pane's title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Focused pane, counted in leaves of `layout` (depth first, `a` before `b`).
    #[serde(default)]
    pub focus: usize,
    pub layout: Layout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SplitAxis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Layout {
    Split { axis: SplitAxis, ratio: f32, a: Box<Layout>, b: Box<Layout> },
    Pane {
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        name: Option<String>,
    },
}

/// Per-pane data of a snapshot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PaneSnap {
    pub cwd: Option<String>,
    pub name: Option<String>,
}

impl From<Axis> for SplitAxis {
    fn from(axis: Axis) -> Self {
        match axis {
            Axis::Horizontal => Self::Horizontal,
            Axis::Vertical => Self::Vertical,
        }
    }
}

impl From<SplitAxis> for Axis {
    fn from(axis: SplitAxis) -> Self {
        match axis {
            SplitAxis::Horizontal => Self::Horizontal,
            SplitAxis::Vertical => Self::Vertical,
        }
    }
}

impl Layout {
    /// Builds the tree from a live pane grid; `leaf` supplies the per-pane data.
    pub fn from_node(node: &pane_grid::Node, leaf: &dyn Fn(pane_grid::Pane) -> PaneSnap) -> Self {
        match node {
            pane_grid::Node::Split { axis, ratio, a, b, .. } => Self::Split {
                axis: (*axis).into(),
                ratio: *ratio,
                a: Box::new(Self::from_node(a, leaf)),
                b: Box::new(Self::from_node(b, leaf)),
            },
            pane_grid::Node::Pane(pane) => {
                let PaneSnap { cwd, name } = leaf(*pane);
                Self::Pane { cwd, name }
            }
        }
    }

    /// Turns the tree into a pane grid configuration. `make` creates the content
    /// of a leaf; if it fails (`None`), the split collapses onto the other side.
    /// `None` only if no leaf could be created at all.
    pub fn to_configuration<T>(&self, make: &mut dyn FnMut(PaneSnap) -> Option<T>) -> Option<Configuration<T>> {
        match self {
            Self::Pane { cwd, name } => make(PaneSnap { cwd: cwd.clone(), name: name.clone() }).map(Configuration::Pane),
            Self::Split { axis, ratio, a, b } => {
                let a = a.to_configuration(make);
                let b = b.to_configuration(make);
                match (a, b) {
                    (Some(a), Some(b)) => Some(Configuration::Split {
                        axis: (*axis).into(),
                        ratio: *ratio,
                        a: Box::new(a),
                        b: Box::new(b),
                    }),
                    (one, other) => one.or(other),
                }
            }
        }
    }

    #[cfg(test)]
    pub fn leaf_count(&self) -> usize {
        match self {
            Self::Pane { .. } => 1,
            Self::Split { a, b, .. } => a.leaf_count() + b.leaf_count(),
        }
    }
}

/// Index (among the created panes) of the pane to focus after a restore.
/// `origins[i]` is the snapshot leaf index the i-th created pane came from;
/// leaves whose shell failed to start are missing. Falls back to the first pane
/// if the saved focus is among the missing ones.
pub fn restored_focus(origins: &[usize], saved_focus: usize) -> usize {
    origins.iter().position(|origin| *origin == saved_focus).unwrap_or(0)
}

/// The panes of a live grid in the order used by `TabSnap::focus`.
pub fn leaf_handles(node: &pane_grid::Node) -> Vec<pane_grid::Pane> {
    match node {
        pane_grid::Node::Pane(pane) => vec![*pane],
        pane_grid::Node::Split { a, b, .. } => {
            let mut leaves = leaf_handles(a);
            leaves.extend(leaf_handles(b));
            leaves
        }
    }
}

// ---------------------------------------------------------------------------
// Validation of untrusted input
// ---------------------------------------------------------------------------

/// Clamps and validates a snapshot read from disk. `None`: unusable (wrong
/// version or nothing left). Tabs beyond `MAX_TABS` are cut off; a tab with too
/// many panes or too deep nesting is dropped (both are logged).
pub fn sanitize(snapshot: Snapshot) -> Option<Snapshot> {
    if snapshot.version != VERSION {
        return None;
    }
    let wanted = snapshot.active;
    let mut dropped_before = 0;
    let mut tabs = Vec::new();
    let total = snapshot.tabs.len();
    for (index, tab) in snapshot.tabs.into_iter().enumerate() {
        if tabs.len() >= MAX_TABS {
            eprintln!("Session: only the first {MAX_TABS} tabs are restored, {} more are left out", total - index);
            break;
        }
        let mut panes = 0;
        let Some(layout) = sanitize_layout(tab.layout, 0, &mut panes) else {
            eprintln!(
                "Session: tab {} is not restored (more than {MAX_PANES_PER_TAB} panes or nested deeper than {MAX_DEPTH})",
                index + 1
            );
            // A dropped tab shifts the ones behind it.
            if index < wanted {
                dropped_before += 1;
            }
            continue;
        };
        let focus = if tab.focus < panes { tab.focus } else { 0 };
        let title = tab.title.as_deref().and_then(crate::panename::sanitize_name);
        tabs.push(TabSnap { title, focus, layout });
    }
    if tabs.is_empty() {
        return None;
    }
    let active = wanted - dropped_before.min(wanted);
    let active = if active < tabs.len() { active } else { 0 };
    Some(Snapshot { version: VERSION, active, tabs })
}

fn sanitize_layout(layout: Layout, depth: usize, panes: &mut usize) -> Option<Layout> {
    if depth > MAX_DEPTH {
        return None;
    }
    match layout {
        Layout::Pane { cwd, name } => {
            *panes += 1;
            if *panes > MAX_PANES_PER_TAB {
                return None;
            }
            Some(Layout::Pane { cwd: cwd.and_then(valid_cwd), name: name.as_deref().and_then(crate::panename::sanitize_name) })
        }
        Layout::Split { axis, ratio, a, b } => {
            let ratio = if ratio.is_finite() { ratio.clamp(MIN_RATIO, MAX_RATIO) } else { 0.5 };
            let a = sanitize_layout(*a, depth + 1, panes)?;
            let b = sanitize_layout(*b, depth + 1, panes)?;
            Some(Layout::Split { axis, ratio, a: Box::new(a), b: Box::new(b) })
        }
    }
}

/// A working directory must be an absolute path without control characters.
fn valid_cwd(path: String) -> Option<String> {
    let ok = path.len() <= MAX_PATH_BYTES && path.starts_with('/') && !path.chars().any(char::is_control);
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
    let base = match xdg_state_home.map(PathBuf::from).filter(|p| p.is_absolute()) {
        Some(base) => base,
        None => {
            let home = PathBuf::from(home.filter(|h| !h.is_empty())?);
            home.is_absolute().then(|| home.join(".local/state"))?
        }
    };
    Some(base.join(DIR_NAME))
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

/// Reads and validates the session file. Any problem means `None`.
pub fn load(file: &Path) -> Option<Snapshot> {
    let mut text = String::new();
    std::fs::File::open(file).ok()?.take(MAX_FILE_BYTES + 1).read_to_string(&mut text).ok()?;
    if text.len() as u64 > MAX_FILE_BYTES {
        return None;
    }
    sanitize(serde_json::from_str(&text).ok()?)
}

/// Writes the snapshot atomically: directory mode 700, file mode 600.
pub fn save(file: &Path, snapshot: &Snapshot) -> std::io::Result<()> {
    let dir = file.parent().ok_or_else(|| std::io::Error::other("session file has no directory"))?;
    if !dir.is_dir() {
        if let Some(parent) = dir.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::DirBuilder::new().mode(0o700).create(dir)?;
    }
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let json = serde_json::to_vec_pretty(snapshot).map_err(std::io::Error::other)?;
    let tmp = dir.join(format!(".{FILE_NAME}.{}.tmp", std::process::id()));
    let written = (|| {
        // `create_new` never follows a symbolic link; a leftover from a crash is removed once.
        let open = || std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp);
        let mut out = match open() {
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                std::fs::remove_file(&tmp)?;
                open()?
            }
            other => other?,
        };
        out.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        out.write_all(&json)?;
        out.sync_all()?;
        std::fs::rename(&tmp, file)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(cwd: &str, name: Option<&str>) -> Layout {
        Layout::Pane { cwd: Some(cwd.to_owned()), name: name.map(str::to_owned) }
    }

    fn split(axis: SplitAxis, ratio: f32, a: Layout, b: Layout) -> Layout {
        Layout::Split { axis, ratio, a: Box::new(a), b: Box::new(b) }
    }

    fn sample() -> Snapshot {
        Snapshot {
            version: VERSION,
            active: 1,
            tabs: vec![
                TabSnap { title: None, focus: 0, layout: pane("/usr", None) },
                TabSnap {
                    title: None,
                    focus: 2,
                    layout: split(
                        SplitAxis::Vertical,
                        0.3,
                        pane("/tmp", Some("build")),
                        split(SplitAxis::Horizontal, 0.7, pane("/usr/bin", None), pane("/", Some("logs"))),
                    ),
                },
            ],
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("patina-state-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn layout_round_trips_through_a_pane_grid() {
        let snapshot = sample();
        let layout = &snapshot.tabs[1].layout;
        let mut next = 0;
        let config = layout
            .to_configuration(&mut |leaf| {
                next += 1;
                Some((next, leaf))
            })
            .unwrap();
        let state = pane_grid::State::with_configuration(config);
        assert_eq!(state.len(), 3);
        let handles = leaf_handles(state.layout());
        assert_eq!(handles.len(), 3);
        let back = Layout::from_node(state.layout(), &|handle| state.get(handle).unwrap().1.clone());
        assert_eq!(&back, layout);
        // Leaves are numbered in snapshot order.
        let order: Vec<i32> = handles.iter().map(|h| state.get(*h).unwrap().0).collect();
        assert_eq!(order, vec![1, 2, 3]);
    }

    #[test]
    fn failing_leaves_collapse_the_split() {
        let layout = split(SplitAxis::Vertical, 0.5, pane("/a", None), pane("/b", None));
        let mut calls = 0;
        let config = layout
            .to_configuration(&mut |leaf| {
                calls += 1;
                (calls == 2).then_some(leaf)
            })
            .unwrap();
        assert!(matches!(config, Configuration::Pane(PaneSnap { cwd: Some(ref c), .. }) if c == "/b"));
        assert!(layout.to_configuration::<()>(&mut |_| None).is_none());
    }

    #[test]
    fn focus_follows_the_saved_leaf_when_shells_fail() {
        // Leaves [A, B, C], focus on B. A failed: created panes are [B, C].
        assert_eq!(restored_focus(&[1, 2], 1), 0);
        assert_eq!(restored_focus(&[0, 1, 2], 1), 1);
        assert_eq!(restored_focus(&[0, 2], 2), 1);
        // The focused leaf itself failed: the first pane.
        assert_eq!(restored_focus(&[0, 2], 1), 0);
        assert_eq!(restored_focus(&[], 0), 0);
    }

    #[test]
    fn limits_are_generous_and_survive_the_json_round_trip() {
        let dir = temp_dir("limits");
        let file = dir.join("session.json");
        // Many tabs: the first MAX_TABS are kept, in order.
        let tabs: Vec<TabSnap> = (0..MAX_TABS + 44).map(|i| TabSnap { title: None, focus: 0, layout: pane(&format!("/t{i}"), None) }).collect();
        save(&file, &Snapshot { version: VERSION, active: 3, tabs }).unwrap();
        let loaded = load(&file).unwrap();
        assert_eq!(loaded.tabs.len(), MAX_TABS);
        assert_eq!(loaded.tabs[MAX_TABS - 1].layout, pane(&format!("/t{}", MAX_TABS - 1), None));
        assert_eq!(loaded.active, 3);
        // A tab nested as deep as allowed, with as many panes as allowed, still loads.
        let mut chain = pane("/", None);
        for _ in 0..MAX_DEPTH {
            chain = split(SplitAxis::Vertical, 0.5, chain, pane("/", None));
        }
        let mut wide = pane("/", None);
        while wide.leaf_count() < MAX_PANES_PER_TAB {
            wide = split(SplitAxis::Horizontal, 0.5, wide.clone(), wide);
        }
        assert_eq!(wide.leaf_count(), MAX_PANES_PER_TAB);
        let snapshot = Snapshot {
            version: VERSION,
            active: 1,
            tabs: vec![TabSnap { title: None, focus: MAX_DEPTH, layout: chain }, TabSnap { title: None, focus: 200, layout: wide }],
        };
        save(&file, &snapshot).unwrap();
        assert_eq!(load(&file), Some(snapshot));
        assert!(MAX_TABS >= 256 && MAX_PANES_PER_TAB >= 256 && MAX_DEPTH >= 64);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_replaces_a_stale_temp_file_without_following_it() {
        let dir = temp_dir("stale");
        let file = dir.join("patina").join("session.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, "precious").unwrap();
        let stale = file.parent().unwrap().join(format!(".{FILE_NAME}.{}.tmp", std::process::id()));
        std::os::unix::fs::symlink(&victim, &stale).unwrap();
        save(&file, &sample()).unwrap();
        assert_eq!(load(&file), Some(sample()));
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "precious");
        assert!(!stale.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn json_round_trip_keeps_everything() {
        let snapshot = sample();
        let json = serde_json::to_string(&snapshot).unwrap();
        let back: Snapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(back, snapshot);
        assert_eq!(sanitize(back), Some(snapshot));
    }

    #[test]
    fn sanitize_clamps_and_cleans() {
        let layout = split(
            SplitAxis::Horizontal,
            f32::NAN,
            split(SplitAxis::Vertical, 5.0, pane("relative/path", Some("  \u{1b}[31mred\n  ")), pane("/ok\nbad", Some("   "))),
            pane(&"/".repeat(MAX_PATH_BYTES + 1), Some(&"x".repeat(500))),
        );
        let snapshot = Snapshot { version: VERSION, active: 9, tabs: vec![TabSnap { title: None, focus: 7, layout }] };
        let clean = sanitize(snapshot).unwrap();
        assert_eq!(clean.active, 0);
        assert_eq!(clean.tabs[0].focus, 0);
        let Layout::Split { ratio, a, b, .. } = &clean.tabs[0].layout else { panic!() };
        assert_eq!(*ratio, 0.5);
        let Layout::Split { ratio, a: x, b: y, .. } = &**a else { panic!() };
        assert_eq!(*ratio, MAX_RATIO);
        assert_eq!(**x, Layout::Pane { cwd: None, name: Some("[31mred".to_owned()) });
        assert_eq!(**y, Layout::Pane { cwd: None, name: None });
        let Layout::Pane { cwd, name } = &**b else { panic!() };
        assert_eq!(*cwd, None);
        assert_eq!(name.as_ref().unwrap().chars().count(), crate::panename::MAX_NAME_CHARS);
        let low = sanitize(Snapshot {
            version: VERSION,
            active: 0,
            tabs: vec![TabSnap { title: None, focus: 0, layout: split(SplitAxis::Vertical, -3.0, pane("/", None), pane("/", None)) }],
        })
        .unwrap();
        assert!(matches!(low.tabs[0].layout, Layout::Split { ratio, .. } if ratio == MIN_RATIO));
    }

    #[test]
    fn sanitize_enforces_limits_and_version() {
        let mut snapshot = sample();
        snapshot.version = 2;
        assert_eq!(sanitize(snapshot), None);
        let mut snapshot = sample();
        snapshot.version = 0;
        assert_eq!(sanitize(snapshot), None);
        // Too many tabs: cut off.
        let tabs = (0..MAX_TABS + 10).map(|_| TabSnap { title: None, focus: 0, layout: pane("/", None) }).collect();
        let many = sanitize(Snapshot { version: VERSION, active: 5, tabs }).unwrap();
        assert_eq!(many.tabs.len(), MAX_TABS);
        // Too many panes or too deep: the tab is dropped, the active index follows.
        let mut chain = pane("/", None);
        for _ in 0..MAX_DEPTH + 2 {
            chain = split(SplitAxis::Vertical, 0.5, chain, pane("/", None));
        }
        let mut wide = pane("/", None);
        for _ in 0..MAX_PANES_PER_TAB {
            wide = split(SplitAxis::Vertical, 0.5, wide, pane("/", None));
        }
        let cleaned = sanitize(Snapshot {
            version: VERSION,
            active: 3,
            tabs: vec![
                TabSnap { title: None, focus: 0, layout: chain },
                TabSnap { title: None, focus: 0, layout: wide },
                TabSnap { title: None, focus: 0, layout: pane("/a", None) },
                TabSnap { title: None, focus: 0, layout: pane("/b", None) },
            ],
        })
        .unwrap();
        assert_eq!(cleaned.tabs.len(), 2);
        assert_eq!(cleaned.active, 1);
        assert_eq!(cleaned.tabs[1].layout, pane("/b", None));
        // Nothing usable at all.
        assert_eq!(sanitize(Snapshot { version: VERSION, active: 0, tabs: vec![] }), None);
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
            b"{\"version\":1,\"active\":0,\"tabs\":[{\"layout\":{\"type\":\"nope\"}}]}",
            b"{\"version\":99,\"active\":0,\"tabs\":[{\"layout\":{\"type\":\"pane\"}}]}",
            b"{\"version\":1,\"active\":-1,\"tabs\":[]}",
            b"\xff\xfe\x00",
        ] {
            write(content);
            assert_eq!(load(&file), None, "{:?}", String::from_utf8_lossy(content));
        }
        // Absurd nesting is rejected by the parser's recursion limit, not by a stack overflow.
        let deep = format!(
            "{{\"version\":1,\"active\":0,\"tabs\":[{{\"layout\":{}{}}}]}}",
            "{\"type\":\"split\",\"axis\":\"vertical\",\"ratio\":0.5,\"b\":{\"type\":\"pane\"},\"a\":".repeat(5000),
            "{\"type\":\"pane\"}"
        );
        write(deep.as_bytes());
        assert_eq!(load(&file), None);
        // Oversized file.
        let big = format!("{{\"version\":1,\"active\":0,\"tabs\":[],\"pad\":\"{}\"}}", "a".repeat(MAX_FILE_BYTES as usize));
        write(big.as_bytes());
        assert_eq!(load(&file), None);
        // Unknown extra fields and missing optional ones are fine.
        write(b"{\"version\":1,\"active\":0,\"extra\":true,\"tabs\":[{\"layout\":{\"type\":\"pane\",\"cwd\":\"/tmp\"}}]}");
        let loaded = load(&file).unwrap();
        assert_eq!(loaded.tabs[0].layout, Layout::Pane { cwd: Some("/tmp".to_owned()), name: None });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_directory_falls_back_to_home() {
        let home = Some(PathBuf::from("/home/someone"));
        assert_eq!(resolve_cwd(Some("/usr"), home.clone()), Some(PathBuf::from("/usr")));
        assert_eq!(resolve_cwd(Some("/definitely/not/here"), home.clone()), home);
        // A file is not a directory.
        assert_eq!(resolve_cwd(Some("/etc/passwd"), home.clone()), home);
        assert_eq!(resolve_cwd(None, home.clone()), home);
        assert_eq!(resolve_cwd(Some("/nope"), None), None);
    }

    #[test]
    fn state_directory_follows_xdg() {
        let os = |s: &str| Some(OsString::from(s));
        assert_eq!(state_dir_from(os("/x/state"), os("/home/u")), Some(PathBuf::from("/x/state/patina")));
        assert_eq!(state_dir_from(None, os("/home/u")), Some(PathBuf::from("/home/u/.local/state/patina")));
        // Empty or relative XDG values are ignored, as the specification demands.
        assert_eq!(state_dir_from(os(""), os("/home/u")), Some(PathBuf::from("/home/u/.local/state/patina")));
        assert_eq!(state_dir_from(os("rel/dir"), os("/home/u")), Some(PathBuf::from("/home/u/.local/state/patina")));
        assert_eq!(state_dir_from(None, None), None);
        assert_eq!(state_dir_from(None, os("")), None);
        assert_eq!(default_file(), None, "tests must never address the real state directory");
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
        std::fs::set_permissions(file.parent().unwrap(), std::fs::Permissions::from_mode(0o755)).unwrap();
        save(&file, &changed).unwrap();
        assert_eq!(load(&file), Some(changed));
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(file.parent().unwrap()), 0o700);
        assert_eq!(std::fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&base);
    }
}
