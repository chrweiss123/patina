// SPDX-License-Identifier: GPL-3.0-or-later
//! Workspaces: a named bundle of a saved layout, hosts, a snippet selection and environment
//! variables, switched from the command palette or with Ctrl+Shift+Alt+W.
//!
//! A workspace only *references* what already exists: the layout by its name (`layouts.rs`),
//! host entries (`[user@]host`, as in a host list) and host lists by name (`hosts.toml`), the
//! snippets by name (`snippets.toml`). Switching to a workspace makes it the active one and
//! opens its layout's tabs next to the tabs there are (nothing is closed, nothing that runs is
//! lost); its hosts are put into the "Open hosts" dialog, so nothing connects before the user
//! presses "Open". While it is active the palette offers only its snippets (none named: all) and
//! new local shells get its environment variables, passed to the process directly, never through
//! a shell. The active workspace is not remembered across a restart.
//!
//! This module is pure data and logic: the model and the file `workspaces.toml` next to
//! `config.toml` (the same small TOML subset, an array of tables `[[workspace]]`). A broken file
//! never crashes Patina and is never lost silently: a workspace with anything doubtful in it is
//! left out with one notice, and the next save backs the file up first
//! (`config::save_protected`). Notices and the log carry counts and kinds only, never a name, a
//! host or a value.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::cleantext::same_name;
use crate::config::{self, Line, Value};
use crate::formats::{self, Kind as Format};
use crate::hosts::lists::ListHost;
use crate::i18n::{count_text, fill, tr};
use crate::layouts::SavedLayout;
use crate::profiles;

/// Most workspaces kept from the file.
pub const MAX_WORKSPACES: usize = 50;
/// Largest workspaces file that is read (and written).
pub const MAX_FILE_BYTES: u64 = 512 << 10;
/// Longest workspace name, in characters.
pub const MAX_NAME_CHARS: usize = 60;
/// Most host entries, host lists or snippets of one workspace (each).
pub const MAX_ITEMS: usize = 64;
/// Longest host list, layout or snippet name a workspace names, in characters.
const MAX_REF_CHARS: usize = 120;
/// Most environment variables of one workspace (as many as a profile has).
pub const MAX_ENV_VARS: usize = profiles::MAX_ENV_VARS;

/// The comment lines at the top of the file as Patina writes it.
pub const HEADER: [&str; 6] = [
    "# Patina workspaces. Switch with Ctrl+Shift+Alt+W or \"Switch workspace…\" in the command palette.",
    "# layout: the name of a saved layout; its tabs open next to the ones there are.",
    "# hosts: [user@]host entries, host_lists: names of host lists; they fill the \"Open hosts\"",
    "# dialog and connect only when you press Open. snippets: the snippets offered (none: all).",
    "# env: NAME=value for new local shells. Plain text: do not store secrets here.",
    "# Example: env = [\"KUBECONFIG=/home/me/.kube/lab\"]",
];

/// One workspace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Workspace {
    /// Unique (case-insensitive), 1..=60 characters, no control or bidirectional characters.
    pub name: String,
    /// The saved layout it opens; empty: none.
    pub layout: String,
    /// Host entries (`user@host` or `host`), each valid.
    pub hosts: Vec<String>,
    /// Names of host lists whose hosts join `hosts` when switching.
    pub host_lists: Vec<String>,
    /// The snippets offered while the workspace is active; empty: all of them.
    pub snippets: Vec<String>,
    /// `NAME`, `value` pairs for new local shells (checked like a profile's, see
    /// [`profiles::check_env`]).
    pub env: Vec<(String, String)>,
}

impl Workspace {
    /// Whether the snippet `name` is offered while this workspace is active.
    pub fn offers_snippet(&self, name: &str) -> bool {
        self.snippets.is_empty() || self.snippets.iter().any(|own| same_name(own, name))
    }

    /// "Layout “Ops” · 3 hosts · 2 variables": what it holds, for lists and the palette.
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if !self.layout.is_empty() {
            parts.push(fill(tr("layout “{name}”"), &[("name", &self.layout)]));
        }
        let hosts = self.hosts.len() + self.host_lists.len();
        if hosts > 0 {
            parts.push(count_text(hosts, "1 host entry", "{count} host entries"));
        }
        if !self.snippets.is_empty() {
            parts.push(count_text(
                self.snippets.len(),
                "1 snippet",
                "{count} snippets",
            ));
        }
        if !self.env.is_empty() {
            parts.push(count_text(
                self.env.len(),
                "1 variable",
                "{count} variables",
            ));
        }
        if parts.is_empty() {
            return tr("empty").to_owned();
        }
        parts.join(" · ")
    }
}

/// All workspaces, in the order the user keeps them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Workspaces {
    /// Stored in `workspaces.toml`.
    pub list: Vec<Workspace>,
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
            NameProblem::Taken => tr("Another workspace already has this name."),
        }
    }
}

/// The notice for a full list.
pub fn full_text() -> String {
    fill(
        tr("There are already {count} workspaces; delete one first."),
        &[("count", &MAX_WORKSPACES.to_string())],
    )
}

/// A workspace name made harmless for one line; `None` if nothing is left.
pub fn sanitize_name(raw: &str) -> Option<String> {
    crate::cleantext::name(raw, MAX_NAME_CHARS)
}

/// Whether a name read from the file can be used as it is (it is not cleaned up there: a
/// workspace with a doubtful name is left out, so nothing changes silently).
fn text_ok(name: &str, max: usize) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && trimmed == name
        && trimmed.chars().count() <= max
        && !trimmed.chars().any(crate::cleantext::is_hidden)
}

/// Whether a host entry (`user@host` or `host`) can be used: the same checks as a connection.
pub fn host_entry_ok(entry: &str) -> bool {
    let host = ListHost::from_entry(entry);
    crate::hosts::validate_host(&host.host)
        && host.user.as_deref().is_none_or(crate::hosts::validate_user)
}

/// Why an entry of the hosts, host lists or snippets of a workspace is not usable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemProblem {
    /// A host entry that is not `[user@]host` with a valid host and user.
    Host,
    /// A name that is too long or holds control characters.
    Name,
    /// More than [`MAX_ITEMS`] entries.
    TooMany,
}

impl ItemProblem {
    pub fn message(self) -> &'static str {
        match self {
            ItemProblem::Host => tr("not a valid host name or user@host"),
            ItemProblem::Name => tr("a name that is too long or holds control characters"),
            ItemProblem::TooMany => tr("too many entries (at most 64)"),
        }
    }
}

/// The entries of a one-per-line editor (empty lines skipped, blanks around trimmed, a repeated
/// entry kept once): the usable ones and the problems as (line number, problem).
pub fn items_from_text(text: &str, hosts: bool) -> (Vec<String>, Vec<(usize, ItemProblem)>) {
    let mut items: Vec<String> = Vec::new();
    let mut problems = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let ok = if hosts {
            host_entry_ok(line)
        } else {
            text_ok(line, MAX_REF_CHARS)
        };
        if !ok {
            let problem = if hosts {
                ItemProblem::Host
            } else {
                ItemProblem::Name
            };
            problems.push((index + 1, problem));
        } else if items.iter().any(|known| same_name(known, line)) {
        } else if items.len() >= MAX_ITEMS {
            problems.push((index + 1, ItemProblem::TooMany));
        } else {
            items.push(line.to_owned());
        }
    }
    (items, problems)
}

/// The editor text for a list of entries.
pub fn items_to_text(items: &[String]) -> String {
    items.join("\n")
}

impl Workspaces {
    pub fn get(&self, name: &str) -> Option<&Workspace> {
        self.list.iter().find(|space| same_name(&space.name, name))
    }

    /// Whether `name` is used by another workspace than the one at `except`.
    pub fn name_taken(&self, name: &str, except: Option<usize>) -> bool {
        self.list
            .iter()
            .enumerate()
            .any(|(index, space)| Some(index) != except && same_name(&space.name, name))
    }

    /// `base`, or `base 2`, `base 3`, ... if it is taken.
    pub fn free_name(&self, base: &str) -> String {
        crate::cleantext::free_name(base, MAX_NAME_CHARS, |name| self.name_taken(name, None))
    }

    /// Adds `space` under a free name; its index, or `None` when the list is full.
    pub fn add(&mut self, mut space: Workspace) -> Option<usize> {
        if self.list.len() >= MAX_WORKSPACES {
            return None;
        }
        space.name = self.free_name(&space.name);
        self.list.push(space);
        Some(self.list.len() - 1)
    }

    pub fn rename(&mut self, index: usize, raw: &str) -> Result<(), NameProblem> {
        let name = sanitize_name(raw).ok_or(NameProblem::Empty)?;
        if self.name_taken(&name, Some(index)) {
            return Err(NameProblem::Taken);
        }
        if let Some(space) = self.list.get_mut(index) {
            space.name = name;
        }
        Ok(())
    }

    pub fn remove(&mut self, index: usize) -> bool {
        if index >= self.list.len() {
            return false;
        }
        self.list.remove(index);
        true
    }
}

/// Workspaces that name a layout which was renamed between `old` and `new` (the same id, another
/// name) take its new name. Whether anything changed.
pub fn follow_layout_renames(
    list: &mut [Workspace],
    old: &[SavedLayout],
    new: &[SavedLayout],
) -> bool {
    let mut changed = false;
    for before in old {
        let Some(after) = new.iter().find(|layout| layout.id == before.id) else {
            continue;
        };
        if after.name == before.name {
            continue;
        }
        for space in list.iter_mut() {
            if same_name(&space.layout, &before.name) {
                space.layout.clone_from(&after.name);
                changed = true;
            }
        }
    }
    changed
}

// ---------------------------------------------------------------------------
// The file
// ---------------------------------------------------------------------------

/// `workspaces.toml` next to the config file (`$XDG_CONFIG_HOME/patina/`).
pub fn path_beside(config_file: &Path) -> PathBuf {
    config_file.with_file_name("workspaces.toml")
}

/// What was wrong with a workspace that was left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Fault {
    Name,
    Duplicate,
    Host,
    Text,
    Env,
    Size,
    Value,
}

impl Fault {
    fn reason(self) -> &'static str {
        match self {
            Fault::Name => tr("name missing, empty or too long"),
            Fault::Duplicate => tr("name used twice"),
            Fault::Host => tr("a host or user name that is not valid"),
            Fault::Text => tr("a layout, host list or snippet name that is not valid"),
            Fault::Env => tr("an environment variable that is not allowed"),
            Fault::Size => tr("too many entries"),
            Fault::Value => tr("a value of the wrong kind"),
        }
    }
}

/// A workspace as it was read, before it is checked.
#[derive(Default)]
struct Raw {
    name: Option<Value>,
    layout: Option<Value>,
    hosts: Option<Value>,
    host_lists: Option<Value>,
    snippets: Option<Value>,
    env: Option<Value>,
    seen: HashSet<String>,
}

/// The result of reading the file text.
#[derive(Debug, Default, PartialEq)]
pub struct Parsed {
    pub workspaces: Workspaces,
    report: config::FileReport<Fault>,
}

impl Parsed {
    /// Whether rewriting the file would drop anything it holds.
    pub fn lossy(&self) -> bool {
        self.report.lossy()
    }

    /// How many workspaces were left out.
    #[cfg(test)]
    pub fn dropped(&self) -> usize {
        self.report.dropped()
    }

    /// The hints for the user (already translated); empty for a clean file.
    pub fn notices(&self) -> Vec<String> {
        let texts = config::ReportTexts {
            syntax: tr(
                "The workspaces file has lines that were not understood; they are ignored ({count}).",
            ),
            unknown: tr(
                "The workspaces file has unknown sections or settings; they are ignored ({count}).",
            ),
            faults: tr(
                "Workspaces ignored because of problems in the workspaces file: {count} ({reasons}).",
            ),
            over_limit: tr("There are more than {count} workspaces; the rest is ignored."),
            max: MAX_WORKSPACES,
            kind: Format::Workspaces,
        };
        self.report.notices(&texts, Fault::reason)
    }

    /// A line for the log: counts only, never a name, a host or a value.
    pub fn log_line(&self) -> String {
        self.report.log_line("workspaces")
    }
}

/// Where the keys of the following lines go.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Top,
    Workspace,
    Skip,
}

/// Reads the text of a workspaces file. Never fails: what cannot be used is counted and dropped.
pub fn parse(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    let mut section = Section::Top;
    let mut raw: Option<Raw> = None;
    let mut names: HashSet<String> = HashSet::new();
    let lines: Vec<&str> = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .lines()
        .collect();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        index += 1;
        // An array may go on in the next lines; a broken one costs only its own lines.
        let parsed_line = match config::parse_line(line) {
            Some(Line::ArrayStart(key, first)) => {
                match config::scan_array(first, &lines[index..]) {
                    Ok((items, used)) => {
                        index += used;
                        Some(Line::Pair(key, Value::Array(items)))
                    }
                    Err(skip) => {
                        index += skip;
                        None
                    }
                }
            }
            other => other,
        };
        match parsed_line {
            None if config::is_header_line(line) => {
                finish(&mut raw, &mut parsed, &mut names);
                section = Section::Skip;
                parsed.report.syntax_errors += 1;
            }
            None | Some(Line::ArrayStart(..)) => {
                parsed.report.syntax_errors += 1;
                // A broken line inside a workspace may have been its environment or hosts:
                // the workspace is left out rather than used without them.
                if let (Section::Workspace, Some(raw)) = (section, raw.as_mut()) {
                    raw.seen.insert(String::new());
                    raw.name = None;
                }
            }
            Some(Line::Blank) => {}
            Some(Line::Table(_)) => {
                finish(&mut raw, &mut parsed, &mut names);
                section = Section::Skip;
                parsed.report.unknown += 1;
            }
            Some(Line::TableArray(name)) => {
                finish(&mut raw, &mut parsed, &mut names);
                if name == "workspace" {
                    raw = Some(Raw::default());
                    section = Section::Workspace;
                } else {
                    section = Section::Skip;
                    parsed.report.unknown += 1;
                }
            }
            Some(Line::Pair(key, value)) => match (section, raw.as_mut()) {
                (Section::Top, _) if key == "version" => {
                    parsed.report.version(Format::Workspaces, &value);
                }
                (Section::Skip, _) => {}
                (Section::Workspace, Some(raw)) => {
                    if !raw_pair(raw, key, value) {
                        parsed.report.unknown += 1;
                    }
                }
                _ => parsed.report.unknown += 1,
            },
        }
    }
    finish(&mut raw, &mut parsed, &mut names);
    parsed
}

/// Takes a key of a `[[workspace]]` entry; `false` for an unknown or repeated key.
fn raw_pair(raw: &mut Raw, key: String, value: Value) -> bool {
    if !raw.seen.insert(key.clone()) {
        return false;
    }
    let slot = match key.as_str() {
        "name" => &mut raw.name,
        "layout" => &mut raw.layout,
        "hosts" => &mut raw.hosts,
        "host_lists" => &mut raw.host_lists,
        "snippets" => &mut raw.snippets,
        "env" => &mut raw.env,
        _ => return false,
    };
    *slot = Some(value);
    true
}

/// Checks the workspace that was just read and keeps or drops it.
fn finish(raw: &mut Option<Raw>, parsed: &mut Parsed, names: &mut HashSet<String>) {
    let Some(raw) = raw.take() else {
        return;
    };
    parsed.report.entries += 1;
    let space = match check(raw) {
        Ok(space) => space,
        Err(fault) => {
            *parsed.report.faults.entry(fault).or_insert(0) += 1;
            return;
        }
    };
    if !names.insert(space.name.to_lowercase()) {
        *parsed.report.faults.entry(Fault::Duplicate).or_insert(0) += 1;
        return;
    }
    if parsed.workspaces.list.len() >= MAX_WORKSPACES {
        parsed.report.over_limit += 1;
        return;
    }
    parsed.workspaces.list.push(space);
}

/// An array of entries, each checked by `ok`.
fn items(
    value: Option<Value>,
    ok: impl Fn(&str) -> bool,
    fault: Fault,
) -> Result<Vec<String>, Fault> {
    let items = match value {
        None => return Ok(Vec::new()),
        Some(Value::Array(items)) => items,
        Some(_) => return Err(Fault::Value),
    };
    if items.len() > MAX_ITEMS {
        return Err(Fault::Size);
    }
    if items.iter().all(|item| ok(item)) {
        Ok(items)
    } else {
        Err(fault)
    }
}

fn check(raw: Raw) -> Result<Workspace, Fault> {
    let name = match raw.name {
        // Only a name the app itself would give (see `sanitize_name`): runs of blanks or tabs
        // inside would be changed on the next rename, so such a workspace is left out instead.
        Some(Value::Str(name)) if sanitize_name(&name).as_deref() == Some(name.as_str()) => name,
        _ => return Err(Fault::Name),
    };
    let layout = match raw.layout {
        None => String::new(),
        Some(Value::Str(layout)) if layout.is_empty() || text_ok(&layout, MAX_REF_CHARS) => layout,
        Some(Value::Str(_)) => return Err(Fault::Text),
        Some(_) => return Err(Fault::Value),
    };
    let name_ok = |text: &str| text_ok(text, MAX_REF_CHARS);
    let hosts = items(raw.hosts, host_entry_ok, Fault::Host)?;
    let host_lists = items(raw.host_lists, name_ok, Fault::Text)?;
    let snippets = items(raw.snippets, name_ok, Fault::Text)?;
    let entries = match raw.env {
        None => Vec::new(),
        Some(Value::Array(entries)) => entries,
        Some(_) => return Err(Fault::Value),
    };
    if entries.len() > MAX_ENV_VARS {
        return Err(Fault::Size);
    }
    let mut env: Vec<(String, String)> = Vec::with_capacity(entries.len());
    for entry in &entries {
        let pair = profiles::parse_env_entry(entry).map_err(|_| Fault::Env)?;
        // A name given twice would be ambiguous: the workspace is left out.
        if env.iter().any(|(key, _)| *key == pair.0) {
            return Err(Fault::Env);
        }
        env.push(pair);
    }
    Ok(Workspace {
        name,
        layout,
        hosts,
        host_lists,
        snippets,
        env,
    })
}

/// The text of the file for a list of workspaces.
#[cfg(any(test, fuzzing))]
pub fn serialize(workspaces: &Workspaces) -> String {
    serialize_capped(workspaces).0
}

/// The file content, and how many workspaces did not fit under [`MAX_FILE_BYTES`] (they are
/// left out, so that a file Patina wrote is always one Patina reads back).
pub fn serialize_capped(workspaces: &Workspaces) -> (String, usize) {
    let mut omitted = 0;
    let mut out = formats::header_with_version(&(HEADER.join("\n") + "\n"), Format::Workspaces);
    for space in workspaces.list.iter().take(MAX_WORKSPACES) {
        let entry = entry_text(space);
        if out.len() as u64 + entry.len() as u64 > MAX_FILE_BYTES {
            omitted += 1;
        } else {
            out.push_str(&entry);
        }
    }
    (out, omitted)
}

fn entry_text(space: &Workspace) -> String {
    let mut out = String::from("\n[[workspace]]\n");
    out.push_str(&format!("name = {}\n", config::quote(&space.name)));
    if !space.layout.is_empty() {
        out.push_str(&format!("layout = {}\n", config::quote(&space.layout)));
    }
    for (key, items) in [
        ("hosts", &space.hosts),
        ("host_lists", &space.host_lists),
        ("snippets", &space.snippets),
    ] {
        if !items.is_empty() {
            out.push_str(&format!("{key} = {}\n", config::array(items)));
        }
    }
    if !space.env.is_empty() {
        let entries: Vec<String> = space
            .env
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect();
        out.push_str(&format!("env = {}\n", config::array(&entries)));
    }
    out
}

/// Outcome of reading the file.
#[derive(Debug, PartialEq)]
pub enum Reload {
    /// There is no file (any more): keep what is there.
    Missing,
    /// The file cannot be used at all: keep the current workspaces and show the notice.
    Unusable(String),
    Loaded(Loaded),
}

#[derive(Debug, PartialEq)]
pub struct Loaded {
    pub workspaces: Workspaces,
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
        Err(err) if err.kind() == std::io::ErrorKind::NotADirectory => return Reload::Missing,
        Err(err) => {
            log::warn!("the workspaces file could not be read: {:?}", err.kind());
            return Reload::Unusable(fill(
                tr("The workspaces file could not be read: {error}"),
                &[("error", &err.to_string())],
            ));
        }
    };
    let parsed = parse(&text);
    if parsed.report.syntax_errors > 0 && parsed.report.entries == 0 {
        log::warn!("{}", parsed.log_line());
        return Reload::Unusable(
            tr("The workspaces file could not be understood; the workspaces stay as they are.")
                .to_owned(),
        );
    }
    let log = parsed.lossy().then(|| parsed.log_line());
    Reload::Loaded(Loaded {
        notices: parsed.notices(),
        log,
        workspaces: parsed.workspaces,
    })
}

/// Atomic, protected save (see `config::save_protected`): a file whose content could not be
/// kept (also comments of the user's own) is copied to `workspaces.toml.bak` first. The file
/// gets mode 600, its folder 700. Also returns how many workspaces did not fit into the file.
pub fn save(
    path: &Path,
    workspaces: &Workspaces,
    backups: &mut config::Backups,
) -> Result<(config::Saved, usize), config::SaveError> {
    let (text, omitted) = serialize_capped(workspaces);
    let saved = config::save_protected(
        path,
        Format::Workspaces,
        backups,
        MAX_FILE_BYTES,
        |old| {
            let parsed = parse(old);
            parsed.lossy()
                || config::has_own_comments(old, &serialize_capped(&parsed.workspaces).0, &HEADER)
        },
        |file| std::io::Write::write_all(file, text.as_bytes()),
    )?;
    Ok((saved, omitted))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Workspace {
        Workspace {
            name: "Lab \"west\" ä".into(),
            layout: "Ops".into(),
            hosts: vec!["web1".into(), "root@db.lab".into()],
            host_lists: vec!["Lab hosts".into()],
            snippets: vec!["Disk usage".into()],
            env: vec![
                ("KUBECONFIG".into(), "/home/me/.kube/lab".into()),
                ("STAGE".into(), "a=b c".into()),
            ],
        }
    }

    #[test]
    fn the_file_reads_back_what_was_written() {
        let workspaces = Workspaces {
            list: vec![
                sample(),
                Workspace {
                    name: "Empty".into(),
                    ..Workspace::default()
                },
            ],
        };
        let text = serialize(&workspaces);
        assert!(text.contains("version = 1\n"));
        let parsed = parse(&text);
        assert!(!parsed.lossy(), "{:?}", parsed.notices());
        assert!(parsed.notices().is_empty());
        assert_eq!(parsed.workspaces, workspaces);
        // Written again, the text is the same.
        assert_eq!(serialize(&parsed.workspaces), text);
    }

    #[test]
    fn doubtful_workspaces_are_left_out_with_one_notice() {
        let text = "\
[[workspace]]
name = \"Good\"
env = [\"A=1\"]

[[workspace]]
name = \"good\"

[[workspace]]
name = \"Bad env\"
env = [\"LD_PRELOAD=/tmp/x.so\"]

[[workspace]]
name = \"Bad key\"
env = [\"1A=x\"]

[[workspace]]
name = \"Twice\"
env = [\"A=1\", \"A=2\"]

[[workspace]]
name = \"Bad host\"
hosts = [\"-oProxyCommand=x\"]

[[workspace]]
name = \"Bad kind\"
hosts = \"web1\"

[[workspace]]
name = \"  \"

[[workspace]]
name = \"Control\u{1b}\"

[[workspace]]
name = \"Two  blanks\"

[[workspace]]
name = \"A\ttab\"

[[workspace]]
name = \"Unknown key\"
colour = \"red\"
";
        let parsed = parse(text);
        let names: Vec<&str> = parsed
            .workspaces
            .list
            .iter()
            .map(|space| space.name.as_str())
            .collect();
        assert_eq!(names, ["Good", "Unknown key"]);
        assert_eq!(parsed.dropped(), 10);
        assert!(parsed.lossy());
        let notices = parsed.notices();
        // Lines not understood (the control character), unknown keys, the workspaces left out.
        assert_eq!(notices.len(), 3, "{notices:?}");
        // Counts and kinds only: no name, host or value.
        for text in notices.iter().chain(std::iter::once(&parsed.log_line())) {
            for secret in ["LD_PRELOAD", "ProxyCommand", "Bad", "colour", "x.so"] {
                assert!(!text.contains(secret), "{text}");
            }
        }
    }

    #[test]
    fn limits_are_kept() {
        let mut text = String::new();
        for index in 0..MAX_WORKSPACES + 3 {
            text.push_str(&format!("[[workspace]]\nname = \"W{index}\"\n"));
        }
        let parsed = parse(&text);
        assert_eq!(parsed.workspaces.list.len(), MAX_WORKSPACES);
        assert!(parsed.lossy());
        let many: Vec<String> = (0..=MAX_ITEMS).map(|i| format!("\"h{i}\"")).collect();
        let text = format!(
            "[[workspace]]\nname = \"W\"\nhosts = [{}]\n",
            many.join(", ")
        );
        assert!(parse(&text).workspaces.list.is_empty());
        let env: Vec<String> = (0..=MAX_ENV_VARS).map(|i| format!("\"V{i}=x\"")).collect();
        let text = format!("[[workspace]]\nname = \"W\"\nenv = [{}]\n", env.join(", "));
        assert!(parse(&text).workspaces.list.is_empty());
        let long = "v".repeat(profiles::MAX_ENV_VALUE_CHARS + 1);
        let text = format!("[[workspace]]\nname = \"W\"\nenv = [\"A={long}\"]\n");
        assert!(parse(&text).workspaces.list.is_empty());
        let name = "n".repeat(MAX_NAME_CHARS + 1);
        assert!(parse(&format!("[[workspace]]\nname = \"{name}\"\n"))
            .workspaces
            .list
            .is_empty());
        // What does not fit into the file is left out, so the file always reads back.
        let big = Workspaces {
            list: (0..MAX_WORKSPACES)
                .map(|index| Workspace {
                    name: format!("W{index}"),
                    env: (0..MAX_ENV_VARS)
                        .map(|var| (format!("V{var}"), "x".repeat(1000)))
                        .collect(),
                    ..Workspace::default()
                })
                .collect(),
        };
        let (text, omitted) = serialize_capped(&big);
        assert!(omitted > 0);
        assert!(text.len() as u64 <= MAX_FILE_BYTES);
        assert_eq!(parse(&text).workspaces.list.len(), MAX_WORKSPACES - omitted);
    }

    #[test]
    fn a_broken_line_inside_a_workspace_drops_it() {
        let text = "[[workspace]]\nname = \"A\"\nenv = [\"X=1\"\n[[workspace]]\nname = \"B\"\n";
        let parsed = parse(text);
        let names: Vec<&str> = parsed
            .workspaces
            .list
            .iter()
            .map(|space| space.name.as_str())
            .collect();
        assert_eq!(names, ["B"]);
        assert!(parsed.lossy());
    }

    #[test]
    fn environment_names_and_values_are_checked() {
        let (pairs, problems) = profiles::env_from_text("A_1=x\n_B=\n9C=x\nPATINA_X=1\nNOEQ");
        assert_eq!(
            pairs,
            [
                ("A_1".to_owned(), "x".to_owned()),
                ("_B".into(), String::new())
            ]
        );
        assert_eq!(problems.iter().map(|p| p.0).collect::<Vec<_>>(), [3, 4, 5]);
        // The file takes the same rules: a value with a control character is refused.
        let text = "[[workspace]]\nname = \"W\"\nenv = [\"A=x\\u001by\"]\n";
        assert!(parse(text).workspaces.list.is_empty());
    }

    #[test]
    fn editor_entries_are_checked() {
        let (items, problems) = items_from_text("web1\n\n root@db \nWEB1\n-x\nbad host", true);
        assert_eq!(items, ["web1", "root@db"]);
        assert_eq!(problems, [(5, ItemProblem::Host), (6, ItemProblem::Host)]);
        let (items, problems) = items_from_text("Disk usage\nb\u{202e}x", false);
        assert_eq!(items, ["Disk usage"]);
        assert_eq!(problems, [(2, ItemProblem::Name)]);
        let many: Vec<String> = (0..=MAX_ITEMS).map(|i| format!("n{i}")).collect();
        let (items, problems) = items_from_text(&many.join("\n"), false);
        assert_eq!(items.len(), MAX_ITEMS);
        assert_eq!(problems, [(MAX_ITEMS + 1, ItemProblem::TooMany)]);
    }

    #[test]
    fn names_snippets_and_layout_renames() {
        let mut workspaces = Workspaces::default();
        assert_eq!(workspaces.add(sample()), Some(0));
        assert_eq!(workspaces.add(sample()), Some(1));
        assert_eq!(workspaces.list[1].name, "Lab \"west\" ä 2");
        assert_eq!(
            workspaces.rename(1, "lab \"WEST\" ä"),
            Err(NameProblem::Taken)
        );
        assert_eq!(workspaces.rename(1, " \u{7} "), Err(NameProblem::Empty));
        assert_eq!(workspaces.rename(1, "Other"), Ok(()));
        assert!(workspaces.get("other").is_some());
        assert!(workspaces.remove(0) && !workspaces.remove(5));
        let space = &workspaces.list[0];
        assert!(space.offers_snippet("disk USAGE") && !space.offers_snippet("Other"));
        assert!(Workspace::default().offers_snippet("anything"));

        let old = vec![SavedLayout::new("Ops".into(), 0, Vec::new())];
        let mut new = old.clone();
        new[0].name = "Operations".into();
        assert!(follow_layout_renames(&mut workspaces.list, &old, &new));
        assert_eq!(workspaces.list[0].layout, "Operations");
        assert!(!follow_layout_renames(&mut workspaces.list, &new, &new));
    }

    #[test]
    fn saved_with_private_modes_and_read_back() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::test_dir::TempDir::new();
        let path = dir.path().join("patina").join("workspaces.toml");
        let workspaces = Workspaces {
            list: vec![sample()],
        };
        let mut backups = config::Backups::default();
        save(&path, &workspaces, &mut backups).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let folder = std::fs::metadata(path.parent().unwrap()).unwrap();
        assert_eq!(folder.permissions().mode() & 0o777, 0o700);
        match reload_from(&path) {
            Reload::Loaded(loaded) => {
                assert_eq!(loaded.workspaces, workspaces);
                assert!(loaded.notices.is_empty() && loaded.log.is_none());
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(reload_from(&dir.path().join("none.toml")), Reload::Missing);
    }
}
