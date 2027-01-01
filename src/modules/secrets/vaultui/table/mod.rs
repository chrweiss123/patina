// SPDX-License-Identifier: GPL-3.0-or-later
//! "Entries & sources": one table over the vault and every unlocked password manager (mockup
//! "Passwortmanager als Tabelle"), drawn by `view.rs`.
//!
//! * Source chips with their state and number of entries; a chip filters the table, its gear
//!   opens the source's settings (lock, unlock with the vault, read only, remove).
//! * The columns Name, User, URL / used by, Source, Changed and Level; each can be hidden and
//!   sorts the table. The search looks through every text of a row (never a value).
//! * A detail area for the chosen row: copy the user, the password, the one-time code and the
//!   URL; show the password or the code for a moment.
//!
//! The state keeps what the application shows (rows without values) and what the user chose.
//! Filtering and sorting run when the data or a choice changes, not in `view`, so a list of
//! many thousand entries stays quick; at most [`MAX_DRAWN`] rows are drawn. Values are never
//! held here except a revealed one, as [`Typed`] (wiped), for a few seconds.

pub mod de;
#[cfg(test)]
mod tests;
pub mod view;

use std::time::{Duration, Instant};

use crate::i18n::tr;
use crate::modules::secrets::settings::{Msg as PageMsg, Row, Typed, REVEAL};
use crate::modules::secrets::sources::page::{self as src, SourceRow, Status, Want};
use crate::modules::secrets::sources::SourceKind;
use crate::modules::secrets::vault::Approval;

/// Most rows drawn (the search narrows a larger list).
pub const MAX_DRAWN: usize = 200;
/// The fewest columns of text the URL / used-by cell is cut to (see [`short_place`]).
pub const MIN_PLACE_CELLS: usize = 10;
/// The id of the search field.
pub const SEARCH_FIELD: &str = "entries-search";

/// A row: a vault secret by name, or an entry of a source by the source's id and the
/// provider's reference.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Vault(String),
    Entry(String, String),
}

/// The columns (Name is always shown).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Name,
    User,
    Place,
    Source,
    Changed,
    Level,
}

impl Column {
    pub const ALL: [Column; 6] = [
        Column::Name,
        Column::User,
        Column::Place,
        Column::Source,
        Column::Changed,
        Column::Level,
    ];

    /// The name in `[secrets] table_columns`.
    pub fn id(self) -> &'static str {
        match self {
            Column::Name => "name",
            Column::User => "user",
            Column::Place => "place",
            Column::Source => "source",
            Column::Changed => "changed",
            Column::Level => "level",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Column::Name => tr("Name"),
            Column::User => tr("User"),
            Column::Place => tr("URL / used by"),
            Column::Source => tr("Stored in"),
            Column::Changed => tr("Changed"),
            Column::Level => tr("Level"),
        }
    }
}

/// `text` for the URL / used-by cell in at most `cells` columns. The scheme and the host stay:
/// the path and the query are shortened first ("…" at the end), and only a host wider than the
/// cell loses its start. A `user:password@` before the host is never shown (a look-alike trick and
/// a password), `…@` says it was there. Cuts fall between grapheme clusters and, for
/// right-to-left text, at punctuation (`cleantext::take_cells`). The text is made one line first.
pub fn short_place(text: &str, cells: usize) -> String {
    use crate::cleantext::{one_line, take_cells, take_cells_end};
    use unicode_width::UnicodeWidthStr;
    let line = one_line(text);
    let scheme_end = line
        .find("://")
        .filter(|end| {
            let scheme = &line[..*end];
            scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
        })
        .map(|end| end + 3);
    let Some(scheme_end) = scheme_end else {
        // `name:password@host` without a scheme: the part before the `@` is not shown either.
        let hidden = match line
            .split(['/', ' '])
            .next()
            .and_then(|head| head.rsplit_once('@'))
        {
            Some((info, _)) if info.contains(':') => Some(format!("…@{}", &line[info.len() + 1..])),
            _ => None,
        };
        let line = hidden.unwrap_or(line);
        return if line.width() <= cells {
            line
        } else {
            format!("{}…", take_cells(&line, cells.saturating_sub(1)))
        };
    };
    let (scheme, rest) = line.split_at(scheme_end);
    let (authority, tail) = rest.split_at(rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len()));
    let (marker, host) = match authority.rfind('@') {
        Some(at) => ("…@", &authority[at + 1..]),
        None => ("", authority),
    };
    if marker.is_empty() && line.width() <= cells {
        return line;
    }
    let fixed = scheme.width() + marker.width();
    let left = cells.saturating_sub(fixed);
    if host.width() > left {
        // Nothing of the path fits; the end of the host is what says where it is.
        return format!(
            "{scheme}{marker}…{}",
            take_cells_end(host, left.saturating_sub(1))
        );
    }
    let room = left - host.width();
    let tail = if tail.width() <= room {
        tail.to_owned()
    } else if room == 0 {
        String::new()
    } else {
        format!("{}…", take_cells(tail, room - 1))
    };
    format!("{scheme}{marker}{host}{tail}")
}

/// What the table shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Vault,
    Source(String),
}

/// What kind of source a row comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Vault,
    Source(SourceKind),
}

/// A row of the table (no value).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableRow {
    pub key: Key,
    pub origin: Origin,
    pub name: String,
    pub user: String,
    /// The URL of an entry, or where a vault secret is used (joined).
    pub place: String,
    /// The source's name ("Vault", the file name, "Bitwarden").
    pub source: String,
    /// The entry's group (KeePass), collection (keyring).
    pub group: String,
    pub changed: Option<i64>,
    /// The level for scripts (for an entry of a source: the global one, at least "ask").
    pub level: Approval,
    pub has_otp: bool,
    /// The name scripts use.
    pub script: Option<String>,
    /// Lower-case texts for sorting and the search.
    sort_name: String,
    sort_user: String,
    sort_place: String,
    sort_source: String,
    haystack: String,
}

/// A chip: a source, its state and how many entries it lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chip {
    pub id: String,
    pub kind: SourceKind,
    pub title: String,
    pub status: Status,
    pub busy: bool,
    pub error: bool,
    pub count: usize,
    pub linked: bool,
}

/// A value shown for a moment (a password or a one-time code of a source's entry).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revealed {
    pub key: Key,
    pub want: Want,
    pub value: Typed,
    pub until: Instant,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Filter(Filter),
    Search(String),
    Sort(Column),
    ToggleColumn(Column),
    /// The column menu opens or closes.
    Columns(bool),
    Select(Key),
    /// The settings of a source open (`None`: close).
    Gear(Option<String>),
    CopyUser(Key),
    CopyPassword(Key),
    CopyOtp(Key),
    CopyPlace(Key),
    /// Show (or hide again) the password or the one-time code.
    Reveal(Key, Want),
}

#[derive(Debug)]
pub struct State {
    pub filter: Filter,
    pub search: String,
    /// The column sorted by, and whether ascending.
    pub sort: (Column, bool),
    pub hidden: Vec<Column>,
    pub columns_open: bool,
    pub selected: Option<Key>,
    /// The source whose settings are open.
    pub gear: Option<String>,
    pub rows: Vec<TableRow>,
    pub chips: Vec<Chip>,
    /// Vault secrets.
    pub vault_count: usize,
    /// Indices into `rows`: what the filter and the search let through, sorted.
    pub visible: Vec<usize>,
    pub revealed: Option<Revealed>,
}

impl Default for State {
    fn default() -> Self {
        State {
            filter: Filter::All,
            search: String::new(),
            sort: (Column::Name, true),
            hidden: Vec::new(),
            columns_open: false,
            selected: None,
            gear: None,
            rows: Vec::new(),
            chips: Vec::new(),
            vault_count: 0,
            visible: Vec::new(),
            revealed: None,
        }
    }
}

fn lower(text: &str) -> String {
    text.to_lowercase()
}

impl TableRow {
    #[allow(
        clippy::too_many_arguments,
        reason = "one row of the table, field by field"
    )]
    fn new(
        key: Key,
        origin: Origin,
        name: &str,
        user: &str,
        place: String,
        source: &str,
        group: &str,
        changed: Option<i64>,
        level: Approval,
        has_otp: bool,
        script: Option<String>,
    ) -> TableRow {
        let haystack = lower(&format!(
            "{name}\n{user}\n{place}\n{source}\n{group}\n{}",
            script.as_deref().unwrap_or("")
        ));
        TableRow {
            sort_name: lower(name),
            sort_user: lower(user),
            sort_place: lower(&place),
            sort_source: lower(source),
            haystack,
            key,
            origin,
            name: name.to_owned(),
            user: user.to_owned(),
            place,
            source: source.to_owned(),
            group: group.to_owned(),
            changed,
            level,
            has_otp,
            script,
        }
    }

    /// The row of a vault secret.
    pub fn of_secret(row: &Row) -> TableRow {
        TableRow::new(
            Key::Vault(row.name.clone()),
            Origin::Vault,
            &row.name,
            row.user.as_deref().unwrap_or(""),
            row.used_in.join(", "),
            tr("Vault"),
            "",
            Some(row.changed),
            row.approval,
            false,
            Some(row.name.clone()),
        )
    }

    /// The row of an entry of `source`; `level` is the global level for scripts.
    pub fn of_entry(source: &SourceRow, entry: &src::EntryRow, level: Approval) -> TableRow {
        TableRow::new(
            Key::Entry(source.id.clone(), entry.reference.clone()),
            Origin::Source(source.kind),
            &entry.name,
            &entry.user,
            entry.url.clone(),
            &source.title,
            &entry.group,
            entry.modified,
            level.stricter(Approval::Confirm),
            entry.has_otp,
            entry.script.clone(),
        )
    }

    /// The source's id of an entry (`None` for the vault).
    pub fn source_id(&self) -> Option<&str> {
        match &self.key {
            Key::Vault(_) => None,
            Key::Entry(id, _) => Some(id),
        }
    }
}

impl State {
    /// Takes what the application shows now: the vault's rows and the sources.
    pub fn sync(&mut self, vault: &[Row], sources: &src::Shown) {
        let mut rows: Vec<TableRow> = vault.iter().map(TableRow::of_secret).collect();
        for source in &sources.sources {
            if source.status == Status::Unlocked {
                rows.extend(
                    source
                        .entries
                        .iter()
                        .map(|entry| TableRow::of_entry(source, entry, sources.level)),
                );
            }
        }
        self.vault_count = vault.len();
        self.chips = sources
            .sources
            .iter()
            .map(|source| Chip {
                id: source.id.clone(),
                kind: source.kind,
                title: source.title.clone(),
                status: source.status.clone(),
                busy: source.busy,
                error: source.error.is_some(),
                count: source.entries.len(),
                linked: source.linked,
            })
            .collect();
        if let Filter::Source(id) = &self.filter {
            if !self.chips.iter().any(|chip| chip.id == *id) {
                self.filter = Filter::All;
            }
        }
        if let Some(gear) = &self.gear {
            if !self.chips.iter().any(|chip| chip.id == *gear) {
                self.gear = None;
            }
        }
        self.rows = rows;
        if let Some(key) = &self.selected {
            if !self.rows.iter().any(|row| row.key == *key) {
                self.selected = None;
            }
        }
        if let Some(shown) = &self.revealed {
            if !self.rows.iter().any(|row| row.key == shown.key) {
                self.revealed = None;
            }
        }
        self.refilter();
    }

    /// The vault locked: nothing of it stays (the column choice does).
    pub fn locked(&mut self) {
        let hidden = std::mem::take(&mut self.hidden);
        let sort = self.sort;
        *self = State::default();
        self.hidden = hidden;
        self.sort = sort;
    }

    /// Filters, searches and sorts again.
    fn refilter(&mut self) {
        let query = lower(self.search.trim());
        let words: Vec<&str> = query.split_whitespace().collect();
        let filter = &self.filter;
        let mut visible: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| match filter {
                Filter::All => true,
                Filter::Vault => row.origin == Origin::Vault,
                Filter::Source(id) => row.source_id() == Some(id.as_str()),
            })
            .filter(|(_, row)| words.iter().all(|word| row.haystack.contains(word)))
            .map(|(at, _)| at)
            .collect();
        let (column, ascending) = self.sort;
        let rows = &self.rows;
        visible.sort_by(|a, b| {
            let (a, b) = (&rows[*a], &rows[*b]);
            let turn = |order: std::cmp::Ordering| {
                if ascending {
                    order
                } else {
                    order.reverse()
                }
            };
            let order = match column {
                Column::Name => turn(a.sort_name.cmp(&b.sort_name)),
                Column::User => turn(a.sort_user.cmp(&b.sort_user)),
                Column::Place => turn(a.sort_place.cmp(&b.sort_place)),
                Column::Source => turn(a.sort_source.cmp(&b.sort_source)),
                // Unknown times last, whichever way.
                Column::Changed => match (a.changed, b.changed) {
                    (Some(a), Some(b)) => turn(a.cmp(&b)),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                },
                Column::Level => turn(a.level.cmp(&b.level)),
            };
            order.then_with(|| a.sort_name.cmp(&b.sort_name))
        });
        self.visible = visible;
    }

    pub fn row(&self, key: &Key) -> Option<&TableRow> {
        self.rows.iter().find(|row| row.key == *key)
    }

    pub fn selected_row(&self) -> Option<&TableRow> {
        self.selected.as_ref().and_then(|key| self.row(key))
    }

    /// The rows to draw (at most [`MAX_DRAWN`]).
    pub fn drawn(&self) -> impl Iterator<Item = &TableRow> {
        self.visible
            .iter()
            .take(MAX_DRAWN)
            .map(|at| &self.rows[*at])
    }

    pub fn shows(&self, column: Column) -> bool {
        column == Column::Name || !self.hidden.contains(&column)
    }

    /// The columns shown except Name (always shown), as `[secrets] table_columns` lists them.
    pub fn shown_ids(&self) -> Vec<String> {
        Column::ALL
            .into_iter()
            .filter(|column| *column != Column::Name && self.shows(*column))
            .map(|column| column.id().to_owned())
            .collect()
    }

    /// Shows the columns named in `ids` and no others (unknown names are ignored).
    pub fn show_only(&mut self, ids: &[String]) {
        self.hidden = Column::ALL
            .into_iter()
            .filter(|column| *column != Column::Name && !ids.iter().any(|id| id == column.id()))
            .collect();
    }

    /// Selects `key` (a vault secret chosen elsewhere on the page, as by its menu).
    pub fn select(&mut self, key: Key) {
        if self.selected.as_ref() != Some(&key) {
            self.revealed = None;
        }
        self.selected = Some(key);
    }

    /// Shows `value` of `key` until a few seconds from `now` (a one-time code: until it is no
    /// longer valid, at most as long as a password).
    pub fn reveal(
        &mut self,
        key: Key,
        want: Want,
        value: &crate::modules::secrets::vault::SecretValue,
        valid_for: Option<u64>,
        now: Instant,
    ) {
        let time = valid_for.map_or(REVEAL, |secs| Duration::from_secs(secs).min(REVEAL));
        self.revealed = Some(Revealed {
            key,
            want,
            value: Typed::new(value.as_str().unwrap_or("…").to_owned()),
            until: now + time,
        });
    }

    /// Hides a value whose time is up; whether one is still shown.
    pub fn expire(&mut self, now: Instant) -> bool {
        if self
            .revealed
            .as_ref()
            .is_some_and(|shown| now >= shown.until)
        {
            self.revealed = None;
        }
        self.revealed.is_some()
    }

    /// The value shown for `key` and `want`, with the seconds it stays.
    pub fn shown_value(&self, key: &Key, want: Want, now: Instant) -> Option<(&str, u64)> {
        self.revealed
            .as_ref()
            .filter(|shown| shown.key == *key && shown.want == want)
            .map(|shown| {
                (
                    shown.value.as_str(),
                    shown.until.saturating_duration_since(now).as_secs() + 1,
                )
            })
    }

    /// A message of the table; what the rest of the page has to do, if anything.
    pub fn update(&mut self, msg: Msg) -> Option<PageMsg> {
        match msg {
            Msg::Filter(filter) => {
                self.filter = filter.clone();
                self.refilter();
                // A locked source has nothing to list: its unlock form opens.
                if let Filter::Source(id) = filter {
                    let chip = self.chips.iter().find(|chip| chip.id == id)?;
                    if chip.status == Status::Locked
                        && matches!(chip.kind, SourceKind::Kdbx | SourceKind::Bitwarden)
                        && !chip.busy
                    {
                        return Some(PageMsg::Sources(src::Msg::OpenUnlock(id)));
                    }
                }
            }
            Msg::Search(text) => {
                self.search = text;
                self.refilter();
            }
            Msg::Sort(column) => {
                self.sort = if self.sort.0 == column {
                    (column, !self.sort.1)
                } else {
                    // Newest first for times, the strictest first for levels.
                    (column, !matches!(column, Column::Changed | Column::Level))
                };
                self.refilter();
            }
            Msg::ToggleColumn(column) => {
                if column != Column::Name {
                    if let Some(at) = self.hidden.iter().position(|c| *c == column) {
                        self.hidden.remove(at);
                    } else {
                        self.hidden.push(column);
                    }
                    return Some(PageMsg::Columns);
                }
            }
            Msg::Columns(open) => self.columns_open = open,
            Msg::Select(key) => self.select(key),
            Msg::Gear(id) => self.gear = if self.gear == id { None } else { id },
            Msg::CopyUser(key) => {
                let user = self.row(&key)?.user.clone();
                return (!user.is_empty()).then(|| PageMsg::Sources(src::Msg::CopyText(user)));
            }
            Msg::CopyPlace(key) => {
                let place = self.row(&key)?.place.clone();
                return (!place.is_empty()).then(|| PageMsg::Sources(src::Msg::CopyText(place)));
            }
            Msg::CopyPassword(key) => {
                return Some(match key {
                    Key::Vault(name) => PageMsg::Copy(name),
                    Key::Entry(id, reference) => {
                        PageMsg::Sources(src::Msg::Copy(id, reference, Want::Password))
                    }
                })
            }
            Msg::CopyOtp(key) => match key {
                Key::Vault(_) => {}
                Key::Entry(id, reference) => {
                    return Some(PageMsg::Sources(src::Msg::Copy(id, reference, Want::Otp)))
                }
            },
            Msg::Reveal(key, want) => {
                self.select(key.clone());
                if let Key::Vault(name) = key {
                    // The page asks by the secret's level (and hides it again).
                    return Some(PageMsg::Reveal(name));
                }
                if self
                    .revealed
                    .as_ref()
                    .is_some_and(|shown| shown.key == key && shown.want == want)
                {
                    self.revealed = None;
                    return None;
                }
                if let Key::Entry(id, reference) = key {
                    return Some(PageMsg::Sources(src::Msg::Reveal(id, reference, want)));
                }
            }
        }
        None
    }
}
