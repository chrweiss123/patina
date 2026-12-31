// SPDX-License-Identifier: GPL-3.0-or-later
//! The checks on a module's contributions.

use crate::contrib::{BarItem, Contributions, DockPoint, ItemContent};
use crate::pattern::PatternError;
use patina_commands::Source;
use patina_ids::{valid_id, ModuleId, MsgRef};
use patina_when::When;
use std::collections::HashSet;
use std::fmt;

/// Bounds on what one module may contribute.
pub mod limits {
    /// Rules that mark text, per owner.
    pub const MARK_RULES_PER_OWNER: usize = 32;
    /// Marks the GUI draws on one screen; the rest is dropped (see [`clip_marks`]).
    pub const MARKS_PER_SCREEN: usize = 500;
    pub const VIEWS: usize = 16;
    pub const PANE_TYPES: usize = 16;
    /// Bar items over all four bars.
    pub const BAR_ITEMS: usize = 64;
    pub const HOVERS: usize = 64;
    pub const MENU_ITEMS: usize = 32;
    pub const COMMANDS: usize = 256;
    pub const BINDINGS: usize = 256;
    pub const SETTINGS_SECTIONS: usize = 16;
    /// Settings items over all sections of one owner.
    pub const SETTINGS_ITEMS: usize = 256;
    pub const HOVER_LINES: usize = 16;
    /// Counters in one bar item.
    pub const COUNTERS_PER_ITEM: usize = 16;
    pub const HOVER_BUTTONS: usize = 4;
    pub const MIN_VIEW_WIDTH: f32 = 120.0;
    pub const MAX_VIEW_WIDTH: f32 = 1000.0;

    /// Keeps the first [`MARKS_PER_SCREEN`] marks of a screen.
    pub fn clip_marks<T>(marks: &mut Vec<T>) {
        marks.truncate(MARKS_PER_SCREEN);
    }
}

/// What is wrong with a contribution.
#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    /// Not a valid id (ASCII `[a-z0-9._-]`).
    BadId,
    /// A global id (view, command, kind, section) that does not start with `<owner>.`.
    NotOwned,
    Duplicate,
    /// Not a message id (display text where a reference belongs).
    BadMessage,
    /// Not a colour token name (no RGB, no free text).
    BadToken,
    /// The `when` expression does not parse.
    BadWhen,
    /// A bar item in the list of another bar.
    WrongBar,
    BadPattern(PatternError),
    /// A reference to a card or channel that is not there or not valid.
    BadReference,
    BadValue(&'static str),
    /// More than the limit allows.
    TooMany(usize),
}

/// A problem at one dock point, naming the contribution.
#[derive(Clone, Debug, PartialEq)]
pub struct DockError {
    pub point: DockPoint,
    pub id: String,
    pub problem: Problem,
}

impl fmt::Display for DockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} {:?}: ", self.point, self.id)?;
        match &self.problem {
            Problem::BadId => f.write_str("not a valid id"),
            Problem::NotOwned => f.write_str("id does not belong to the owner"),
            Problem::Duplicate => f.write_str("duplicate id"),
            Problem::BadMessage => f.write_str("text must be a message id"),
            Problem::BadToken => f.write_str("not a colour token name"),
            Problem::BadWhen => f.write_str("`when` does not parse"),
            Problem::WrongBar => f.write_str("item is in the list of another bar"),
            Problem::BadPattern(e) => write!(f, "{e}"),
            Problem::BadReference => f.write_str("reference to something that is not there"),
            Problem::BadValue(what) => write!(f, "bad value: {what}"),
            Problem::TooMany(n) => write!(f, "more than {n} allowed"),
        }
    }
}
impl std::error::Error for DockError {}

/// A short text that tells two bindings of one owner apart: `command@chord`.
pub(crate) fn binding_key(b: &patina_commands::Binding) -> String {
    format!("{}@{}", b.command, b.chord)
}

/// A Fluent message id, optionally with an attribute: `name` or `name.attr`.
pub fn valid_msg(m: &MsgRef) -> bool {
    fn ident(s: &str) -> bool {
        s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    }
    let s = m.as_str();
    s.len() <= 128 && s.split('.').count() <= 2 && s.split('.').all(ident)
}

/// True when `name` is a colour token (`Tokens::color_named`): plugins name tokens, never RGB.
fn is_color_token(name: &str) -> bool {
    static TOKENS: std::sync::OnceLock<patina_tokens::Tokens> = std::sync::OnceLock::new();
    TOKENS
        .get_or_init(patina_tokens::Tokens::dark)
        .color_named(name)
        .is_some()
}

fn valid_icon(s: &str) -> bool {
    s.len() <= 32
        && !s.is_empty()
        && s.bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

struct Check<'a> {
    owner: &'a ModuleId,
    errors: Vec<DockError>,
}

impl Check<'_> {
    fn err(&mut self, point: DockPoint, id: &str, problem: Problem) {
        self.errors.push(DockError {
            point,
            id: id.to_owned(),
            problem,
        });
    }

    fn too_many(&mut self, point: DockPoint, n: usize, max: usize) {
        if n > max {
            self.err(point, "", Problem::TooMany(max));
        }
    }

    /// An id that is global: valid and starting with the owner.
    fn global(&mut self, point: DockPoint, id: &str) {
        if !valid_id(id) {
            self.err(point, id, Problem::BadId);
        } else if !Contributions::owns(self.owner, id) {
            self.err(point, id, Problem::NotOwned);
        }
    }

    /// An id that is local to the owner (paired with the owner in an `ItemRef`).
    fn local(&mut self, point: DockPoint, id: &str, seen: &mut HashSet<String>) {
        if !valid_id(id) {
            self.err(point, id, Problem::BadId);
        } else if !seen.insert(id.to_owned()) {
            self.err(point, id, Problem::Duplicate);
        }
    }

    fn global_unique(&mut self, point: DockPoint, id: &str, seen: &mut HashSet<String>) {
        self.global(point, id);
        if !seen.insert(id.to_owned()) {
            self.err(point, id, Problem::Duplicate);
        }
    }

    fn msg(&mut self, point: DockPoint, id: &str, m: &MsgRef) {
        if !valid_msg(m) {
            self.err(point, id, Problem::BadMessage);
        }
    }

    fn token(&mut self, point: DockPoint, id: &str, t: &str) {
        if !is_color_token(t) {
            self.err(point, id, Problem::BadToken);
        }
    }

    fn when(&mut self, point: DockPoint, id: &str, w: &When) {
        if When::parse(w.source()).is_err() {
            self.err(point, id, Problem::BadWhen);
        }
    }

    /// A command that the contribution only names (it may belong to another module).
    fn command_ref(&mut self, point: DockPoint, id: &str, c: &patina_ids::CommandId) {
        if !valid_id(c.as_str()) {
            self.err(point, id, Problem::BadId);
        }
    }

    fn bar_item(&mut self, list: crate::Bar, it: &BarItem, seen: &mut HashSet<String>) {
        let p = list.point();
        self.local(p, &it.id, seen);
        if it.bar != list {
            self.err(p, &it.id, Problem::WrongBar);
        }
        self.msg(p, &it.id, &it.title);
        self.when(p, &it.id, &it.applies);
        match &it.content {
            ItemContent::Text(t) => self.msg(p, &it.id, t),
            ItemContent::Badge { text, color } => {
                self.msg(p, &it.id, text);
                self.token(p, &it.id, color);
            }
            ItemContent::Button { label, command } => {
                self.msg(p, &it.id, label);
                self.command_ref(p, &it.id, command);
            }
            ItemContent::Counter { label, channel } => {
                self.msg(p, &it.id, label);
                if !valid_id(channel) {
                    self.err(p, &it.id, Problem::BadReference);
                }
            }
            ItemContent::Counters { labels, channel } => {
                if labels.is_empty() || labels.len() > limits::COUNTERS_PER_ITEM {
                    self.err(p, &it.id, Problem::BadReference);
                }
                for label in labels {
                    self.msg(p, &it.id, label);
                }
                if !valid_id(channel) {
                    self.err(p, &it.id, Problem::BadReference);
                }
            }
            ItemContent::View(v) => {
                if !valid_id(v.as_str()) || !Contributions::owns(self.owner, v.as_str()) {
                    self.err(p, &it.id, Problem::NotOwned);
                }
            }
        }
    }
}

impl Contributions {
    /// Checks every contribution; returns all problems found. `owner` is the module that adds them.
    pub fn validate(&self, owner: &ModuleId) -> Result<(), Vec<DockError>> {
        use DockPoint as P;
        let mut c = Check {
            owner,
            errors: Vec::new(),
        };

        c.too_many(P::Sidebar, self.views.len(), limits::VIEWS);
        let mut seen = HashSet::new();
        for v in &self.views {
            let id = v.id.as_str();
            c.global_unique(P::Sidebar, id, &mut seen);
            c.msg(P::Sidebar, id, &v.title);
            if v.icon.as_deref().is_some_and(|i| !valid_icon(i)) {
                c.err(P::Sidebar, id, Problem::BadValue("icon"));
            }
            if v.default_dock.0 > 1 {
                c.err(P::Sidebar, id, Problem::BadValue("default_dock"));
            }
            if !(limits::MIN_VIEW_WIDTH..=limits::MAX_VIEW_WIDTH).contains(&v.min_width) {
                c.err(P::Sidebar, id, Problem::BadValue("min_width"));
            }
        }

        c.too_many(P::Pane, self.pane_types.len(), limits::PANE_TYPES);
        let mut seen = HashSet::new();
        for t in &self.pane_types {
            let id = t.kind.as_str();
            c.global_unique(P::Pane, id, &mut seen);
            c.msg(P::Pane, id, &t.title);
            if let Some(cmd) = &t.opens_with {
                c.command_ref(P::Pane, id, cmd);
            }
        }

        let n = self.header_items.len()
            + self.footer_items.len()
            + self.top_items.len()
            + self.status_items.len();
        c.too_many(P::TopBar, n, limits::BAR_ITEMS);
        let mut seen = HashSet::new();
        for (bar, list) in [
            (crate::Bar::PaneHeader, &self.header_items),
            (crate::Bar::PaneFooter, &self.footer_items),
            (crate::Bar::TopBar, &self.top_items),
            (crate::Bar::StatusBar, &self.status_items),
        ] {
            for it in list {
                c.bar_item(bar, it, &mut seen);
            }
        }

        c.too_many(P::Mark, self.marks.len(), limits::MARK_RULES_PER_OWNER);
        let mut seen = HashSet::new();
        for m in &self.marks {
            c.local(P::Mark, &m.id, &mut seen);
            c.when(P::Mark, &m.id, &m.applies);
            // the pattern is validated when it is made; check again in case it came from a
            // path that skipped the constructor
            if let Err(e) = crate::pattern::check(m.pattern.as_str()) {
                c.err(P::Mark, &m.id, Problem::BadPattern(e));
            }
            for t in [&m.style.color, &m.style.fill].into_iter().flatten() {
                c.token(P::Mark, &m.id, t);
            }
            if let Some(h) = &m.hover {
                if !self.hovers.iter().any(|x| &x.id == h) {
                    c.err(P::Mark, &m.id, Problem::BadReference);
                }
            }
        }

        c.too_many(P::Hover, self.hovers.len(), limits::HOVERS);
        let mut seen = HashSet::new();
        for h in &self.hovers {
            c.local(P::Hover, &h.id, &mut seen);
            c.msg(P::Hover, &h.id, &h.title);
            c.too_many(P::Hover, h.body.len(), limits::HOVER_LINES);
            c.too_many(P::Hover, h.buttons.len(), limits::HOVER_BUTTONS);
            for l in &h.body {
                c.msg(P::Hover, &h.id, &l.text);
                if let Some(t) = &l.color {
                    c.token(P::Hover, &h.id, t);
                }
            }
            for (label, cmd) in &h.buttons {
                c.msg(P::Hover, &h.id, label);
                c.command_ref(P::Hover, &h.id, cmd);
            }
        }

        c.too_many(P::Menu, self.menu.len(), limits::MENU_ITEMS);
        let mut seen = HashSet::new();
        for m in &self.menu {
            c.local(P::Menu, &m.id, &mut seen);
            c.msg(P::Menu, &m.id, &m.title);
            c.command_ref(P::Menu, &m.id, &m.command);
            c.when(P::Menu, &m.id, &m.applies);
        }

        c.too_many(P::Command, self.commands.len(), limits::COMMANDS);
        c.too_many(P::Command, self.bindings.len(), limits::BINDINGS);
        let mut seen = HashSet::new();
        for cmd in &self.commands {
            let id = cmd.id.as_str();
            c.global_unique(P::Command, id, &mut seen);
            if &cmd.owner != owner {
                c.err(P::Command, id, Problem::NotOwned);
            }
            c.msg(P::Command, id, &cmd.title);
            c.when(P::Command, id, &cmd.when);
            if cmd.right.as_ref().is_some_and(|r| !valid_id(r.as_str())) {
                c.err(P::Command, id, Problem::BadId);
            }
            // the argument specs are checked again by the command registry; here only what a
            // plugin could get wrong in the texts
            for a in &cmd.args {
                c.msg(P::Command, id, &a.title);
            }
        }
        let mut seen = HashSet::new();
        for b in &self.bindings {
            let key = binding_key(b);
            // a binding may only run a command of its owner
            c.global(P::Command, b.command.as_str());
            // a module declares defaults; the user's own bindings come from the settings file and
            // the source of a plugin's bindings is set by `apply_commands`
            if b.source != Source::Default {
                c.err(P::Command, &key, Problem::BadValue("source"));
            }
            if !seen.insert(key.clone()) {
                c.err(P::Command, &key, Problem::Duplicate);
            }
            c.when(P::Command, &key, &b.when);
        }

        c.too_many(P::Settings, self.settings.len(), limits::SETTINGS_SECTIONS);
        let mut seen = HashSet::new();
        let mut n_items = 0;
        for s in &self.settings {
            c.global_unique(P::Settings, &s.id, &mut seen);
            if &s.owner != owner {
                c.err(P::Settings, &s.id, Problem::NotOwned);
            }
            c.msg(P::Settings, &s.id, &s.title);
            n_items += s.items.len();
            for it in &s.items {
                // an item key is global: `<owner>.<name>`
                if !valid_id(&it.key) {
                    c.err(P::Settings, &it.key, Problem::BadId);
                } else if !Contributions::owns(owner, &it.key) {
                    c.err(P::Settings, &it.key, Problem::NotOwned);
                }
                c.msg(P::Settings, &it.key, &it.title);
                if let Some(h) = &it.help {
                    c.msg(P::Settings, &it.key, h);
                }
            }
        }
        c.too_many(P::Settings, n_items, limits::SETTINGS_ITEMS);

        if c.errors.is_empty() {
            Ok(())
        } else {
            Err(c.errors)
        }
    }
}
