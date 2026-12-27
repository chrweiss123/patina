// SPDX-License-Identifier: GPL-3.0-or-later
//! Where a snippet is offered: its optional scope (host name patterns, host lists or groups,
//! profiles, local panes) and the matching against a pane.
//!
//! A scope with nothing set means "everywhere" (the behaviour before scopes existed). A pane
//! fits a scope if it matches any of its criteria. The host of a pane is a best guess (the
//! host Patina connected it to, an ssh/tsh running in it, the host its prompt shows); the
//! scope is a convenience that keeps the palette short, not a safety check: the live host
//! guard still applies to whatever is inserted.
//!
//! The question before a snippet is inserted into panes it is not meant for lives here too
//! (a copy of `linkcard.rs`): Cancel is the default.

use crate::present_view::text;
use std::sync::OnceLock;

use iced::widget::{column, row};
use iced::{Element, Length};

use crate::cleantext::same_name;
use crate::focus::{self, Scope as FocusScope, Spec};
use crate::hosts::lists::HostList;
use crate::i18n::{fill, tr};
use crate::icons::Glyph;
use crate::overlay::{self, CardKind, Place};
use crate::theme::{self, ButtonKind, PillKind};

/// Most entries per criterion.
pub const MAX_SCOPE_ITEMS: usize = 32;
/// Longest host pattern, in characters (the longest DNS name).
pub const MAX_PATTERN_CHARS: usize = 253;
/// Longest description of a scope, in characters.
const MAX_DESCRIBE_CHARS: usize = 160;

/// Where a snippet is offered. All empty (and `local` off): everywhere.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scope {
    /// Host name globs (`*`, `?`), matched against the whole name, ignoring case.
    pub hosts: Vec<String>,
    /// Host lists (`hosts.toml`) whose members fit, and groups whose tabs fit.
    pub host_lists: Vec<String>,
    /// Profiles whose shell panes fit.
    pub profiles: Vec<String>,
    /// Panes without a remote host fit.
    pub local: bool,
}

/// Why a scope cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopeProblem {
    /// A host pattern is empty, too long or holds a blank, a comma or a control character.
    BadPattern,
    /// More than [`MAX_SCOPE_ITEMS`] entries in one criterion.
    TooMany,
    /// A list or profile name is empty, too long or holds a control character.
    BadName,
}

impl ScopeProblem {
    pub fn message(self) -> &'static str {
        match self {
            ScopeProblem::BadPattern => {
                tr("A host pattern must not contain spaces or control characters.")
            }
            ScopeProblem::TooMany => tr("At most 32 entries."),
            ScopeProblem::BadName => tr("A name is empty or too long."),
        }
    }
}

fn hidden(c: char) -> bool {
    crate::cleantext::is_hidden(c) || crate::cleantext::is_bidi_control(c)
}

/// Whether a host pattern can be used.
pub fn pattern_ok(pattern: &str) -> bool {
    let count = pattern.chars().count();
    (1..=MAX_PATTERN_CHARS).contains(&count)
        && !pattern
            .chars()
            .any(|c| c.is_whitespace() || c == ',' || hidden(c))
}

/// Whether a list or profile name can be used (`max` characters at most).
fn name_ok(name: &str, max: usize) -> bool {
    let count = name.chars().count();
    (1..=max).contains(&count) && name.trim() == name && !name.chars().any(hidden)
}

impl Scope {
    pub fn is_everywhere(&self) -> bool {
        self.hosts.is_empty()
            && self.host_lists.is_empty()
            && self.profiles.is_empty()
            && !self.local
    }

    /// Checks the limits (the file reader and the settings page use it).
    pub fn check(&self) -> Result<(), ScopeProblem> {
        check_hosts(&self.hosts)?;
        check_names(&self.host_lists, crate::hosts::lists::MAX_NAME_CHARS)?;
        check_names(&self.profiles, crate::profiles::MAX_NAME_CHARS)
    }

    /// One line for people: "web-*, db? · list Production · profile Work · local panes"
    /// (empty for a scope that is everywhere), at most 160 characters.
    pub fn describe(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.hosts.is_empty() {
            parts.push(self.hosts.join(", "));
        }
        if !self.host_lists.is_empty() {
            parts.push(
                self.host_lists
                    .iter()
                    .map(|name| fill(tr("list {name}"), &[("name", name)]))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        if !self.profiles.is_empty() {
            parts.push(
                self.profiles
                    .iter()
                    .map(|name| fill(tr("profile {name}"), &[("name", name)]))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        if self.local {
            parts.push(tr("local panes").to_owned());
        }
        let line = crate::cleantext::one_line(&parts.join(" · "));
        if line.chars().count() <= MAX_DESCRIBE_CHARS {
            return line;
        }
        let mut short: String = line.chars().take(MAX_DESCRIBE_CHARS - 1).collect();
        short.push('…');
        short
    }

    /// Replaces the profile name `old` by `new` (ignoring case), after a profile was renamed.
    pub fn rename_profile(&mut self, old: &str, new: &str) -> bool {
        rename_in(&mut self.profiles, old, new)
    }

    /// Replaces the host list name `old` by `new` (ignoring case), after a list was renamed.
    pub fn rename_host_list(&mut self, old: &str, new: &str) -> bool {
        rename_in(&mut self.host_lists, old, new)
    }
}

/// Replaces `old` by `new` in `names` (ignoring case); each name stays once.
fn rename_in(names: &mut Vec<String>, old: &str, new: &str) -> bool {
    let mut changed = false;
    for name in names.iter_mut() {
        if same_name(name, old) && name != new {
            new.clone_into(name);
            changed = true;
        }
    }
    if changed {
        // The new name may have been in the list already.
        let mut seen = Vec::<String>::new();
        names.retain(|name| {
            let key = name.to_lowercase();
            let fresh = !seen.contains(&key);
            seen.push(key);
            fresh
        });
    }
    changed
}

/// Checks host patterns (the settings page checks one field at a time).
pub fn check_hosts(items: &[String]) -> Result<(), ScopeProblem> {
    if items.len() > MAX_SCOPE_ITEMS {
        return Err(ScopeProblem::TooMany);
    }
    if items.iter().all(|pattern| pattern_ok(pattern)) {
        Ok(())
    } else {
        Err(ScopeProblem::BadPattern)
    }
}

/// Checks list or profile names of at most `max` characters.
pub fn check_names(items: &[String], max: usize) -> Result<(), ScopeProblem> {
    if items.len() > MAX_SCOPE_ITEMS {
        return Err(ScopeProblem::TooMany);
    }
    if items.iter().all(|name| name_ok(name, max)) {
        Ok(())
    } else {
        Err(ScopeProblem::BadName)
    }
}

/// What a pane is, for matching.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Target {
    /// Remote host names, best first, without duplicates (lowercase); empty: a local pane.
    pub hosts: Vec<String>,
    /// The profile its shell was started with.
    pub profile: Option<String>,
    /// The name of its tab's host group.
    pub group: Option<String>,
}

impl Target {
    /// Adds a host candidate (normalised; empty and duplicate ones are left out).
    pub fn add_host(&mut self, host: &str) {
        let host = crate::hosts::comparable_host(host);
        if !host.is_empty() && !self.hosts.contains(&host) {
            self.hosts.push(host);
        }
    }
}

/// Whether the glob `pattern` matches the whole host name (ignoring case, `user@`, brackets
/// and a trailing dot). A pattern without `*` or `?` must equal the name.
pub fn host_matches(pattern: &str, host: &str) -> bool {
    let host = crate::hosts::comparable_host(host);
    let pattern = pattern.trim();
    let pattern = pattern.strip_suffix('.').unwrap_or(pattern);
    !host.is_empty() && !pattern.is_empty() && crate::guard::glob_match(pattern, &host)
}

/// Whether the pane fits the scope (see the module comment). `lists`: the saved host lists.
pub fn matches(scope: &Scope, target: &Target, lists: &[HostList]) -> bool {
    if scope.is_everywhere() {
        return true;
    }
    if scope.local && target.hosts.is_empty() {
        return true;
    }
    if scope
        .hosts
        .iter()
        .any(|pattern| target.hosts.iter().any(|host| host_matches(pattern, host)))
    {
        return true;
    }
    for name in &scope.host_lists {
        if target
            .group
            .as_deref()
            .is_some_and(|group| same_name(group, name))
        {
            return true;
        }
        let Some(list) = lists.iter().find(|list| same_name(&list.name, name)) else {
            continue;
        };
        if list.hosts.iter().any(|member| {
            target
                .hosts
                .contains(&crate::hosts::comparable_host(&member.host))
        }) {
            return true;
        }
    }
    target
        .profile
        .as_deref()
        .is_some_and(|profile| scope.profiles.iter().any(|name| same_name(name, profile)))
}

/// Whether `host` (as a prompt shows it) is this computer: `localhost`, or the name in
/// `local` (the whole name or its first label).
pub fn is_local_name(host: &str, local: &str) -> bool {
    let host = crate::hosts::comparable_host(host);
    if host == "localhost" || host == "localhost.localdomain" {
        return true;
    }
    let local = crate::hosts::comparable_host(local);
    if local.is_empty() || host.is_empty() {
        return false;
    }
    let first = |name: &str| name.split('.').next().unwrap_or("").to_owned();
    host == local || host == first(&local) || first(&host) == local
}

/// The name of this computer (`/proc/sys/kernel/hostname`), read once; empty if unknown.
pub fn local_hostname() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        crate::config::read_capped_to(std::path::Path::new("/proc/sys/kernel/hostname"), 256)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .map(|name| name.trim().to_owned())
            .unwrap_or_default()
    })
}

/// The entries of a comma-separated field: trimmed, empty ones dropped, each once (ignoring case).
pub fn split_list(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in text
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
    {
        if !out.iter().any(|known| same_name(known, item)) {
            out.push(item.to_owned());
        }
    }
    out
}

/// The entries for a comma-separated field.
pub fn join_list(items: &[String]) -> String {
    items.join(", ")
}

// ---------------------------------------------------------------------------
// The question before a snippet goes to panes it is not meant for
// ---------------------------------------------------------------------------

/// A snippet waiting for the answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    /// The snippet's name (it is looked up again on "Insert anyway").
    pub name: String,
    /// Its scope, described ([`Scope::describe`]).
    pub scope: String,
    /// The panes it does not fit, as labels (host, name or `#id`).
    pub misses: Vec<String>,
    /// How many panes it would reach.
    pub total: usize,
    /// The plugin that offers the snippet (`None`: one of the user's own).
    pub plugin: Option<String>,
    /// `false`: its "Send Enter" is left out (picked from the input editor's list).
    pub enter: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Do not insert (the default).
    Cancel,
    /// Insert it after all.
    Insert,
}

/// The question in the header of the card. The name is filled in last, so a `{count}` in it
/// stays as it is.
pub fn question(pending: &Pending) -> String {
    let name = crate::palette_entries::plain(&pending.name);
    if pending.total <= 1 {
        fill(
            tr("“{name}” is meant for other panes. Insert anyway?"),
            &[("name", &name)],
        )
    } else {
        fill(
            tr("“{name}” does not fit {count} of the {total} panes. Insert anyway?"),
            &[
                ("count", &pending.misses.len().to_string()),
                ("total", &pending.total.to_string()),
                ("name", &name),
            ],
        )
    }
}

/// The card. `shown`: the control the keyboard focus ring is drawn on (Cancel, Insert anyway).
pub fn dialog(pending: &Pending, anim: f32, shown: Option<usize>) -> Element<'_, Msg> {
    let t = theme::tokens();
    let header = row![
        overlay::icon_tile(Glyph::Warning, PillKind::Copper),
        text(question(pending))
            .size(theme::dim::font_heading())
            .font(crate::fonts::UI_SEMIBOLD)
            .width(Length::Fill),
    ]
    .spacing(theme::dim::space_l())
    .align_y(iced::Alignment::Center);
    let mut content = column![header].spacing(theme::dim::scaled(14.0));
    let panes = column(
        crate::guard::host_lines(&pending.misses)
            .into_iter()
            .map(|label| {
                text(label)
                    .size(theme::dim::font_small())
                    .font(crate::fonts::TERMINAL_FONT)
                    .color(t.text_icon)
                    .into()
            }),
    )
    .spacing(theme::dim::scaled(3.0));
    content = content.push(
        overlay::inset(panes)
            .padding([theme::dim::space_m(), theme::dim::space_l()])
            .width(Length::Fill),
    );
    content = content.push(overlay::hint(fill(
        tr("The snippet is for {scope}."),
        &[("scope", &pending.scope)],
    )));
    content = content.push(overlay::hint(tr("Enter cancels.")));
    let radius = theme::dim::radius_button_large();
    let buttons = focus::scoped(FocusScope::SnippetScopeConfirm, shown, || {
        row![
            iced::widget::space::horizontal(),
            focus::control(
                overlay::action(tr("Cancel"), ButtonKind::Secondary, Some(Msg::Cancel)),
                Spec::press(Some(Msg::Cancel)),
                radius
            ),
            focus::control(
                overlay::action(tr("Insert anyway"), ButtonKind::Danger, Some(Msg::Insert)),
                Spec::press(Some(Msg::Insert)),
                radius
            ),
        ]
        .spacing(theme::dim::space_m())
    });
    let card = overlay::card(content.push(buttons), CardKind::Panel, anim)
        .padding(theme::dim::scaled(22.0))
        .width(Length::Fixed(theme::dim::confirm_width()));
    overlay::modal(card, Place::Center, Some(Msg::Cancel), anim)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    fn remote(hosts: &[&str]) -> Target {
        let mut target = Target::default();
        for host in hosts {
            target.add_host(host);
        }
        target
    }

    fn list(name: &str, hosts: &[&str]) -> HostList {
        HostList {
            name: name.to_owned(),
            hosts: hosts.iter().map(|host| (*host).into()).collect(),
            ..HostList::default()
        }
    }

    #[test]
    fn host_patterns_match_whole_names() {
        assert!(host_matches("web-*", "web-01"));
        assert!(host_matches("web-*", "WEB-01.example.com"));
        assert!(!host_matches("web-*", "db-web-01"), "the whole name");
        assert!(host_matches("db?.example.com", "db1.example.com"));
        assert!(!host_matches("db?.example.com", "db12.example.com"));
        assert!(host_matches("web01", "web01"));
        assert!(
            !host_matches("web", "web01"),
            "no substring match without a wildcard"
        );
        assert!(host_matches("web01", "admin@web01"), "the user is ignored");
        assert!(host_matches("::1", "[::1]"), "brackets of IPv6");
        assert!(
            host_matches("web01.example.com", "web01.example.com."),
            "trailing dot"
        );
        assert!(host_matches("web01.example.com.", "web01.example.com"));
        assert!(!host_matches("", "web01"));
        assert!(!host_matches("*", ""));
        assert!(host_matches("*", "anything"));
        // Long runs stay fast (iterative glob).
        let started = std::time::Instant::now();
        let pattern = format!("{}b", "*a".repeat(100));
        assert!(!host_matches(&pattern, &"a".repeat(253)));
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn an_empty_scope_is_everywhere() {
        let scope = Scope::default();
        assert!(scope.is_everywhere());
        assert!(matches(&scope, &Target::default(), &[]));
        assert!(matches(&scope, &remote(&["x"]), &[]));
        assert_eq!(scope.describe(), "");
        assert!(!Scope {
            local: true,
            ..Scope::default()
        }
        .is_everywhere());
    }

    #[test]
    fn each_criterion_matches_and_any_of_them_is_enough() {
        let lists = [list("Production", &["admin@web-01", "db-01.example.com"])];
        let hosts = Scope {
            hosts: strings(&["web-*"]),
            ..Scope::default()
        };
        assert!(matches(&hosts, &remote(&["web-01"]), &lists));
        assert!(!matches(&hosts, &remote(&["db-01"]), &lists));
        assert!(!matches(&hosts, &Target::default(), &lists), "a local pane");

        let local = Scope {
            local: true,
            ..Scope::default()
        };
        assert!(matches(&local, &Target::default(), &lists));
        assert!(!matches(&local, &remote(&["web-01"]), &lists));

        let in_list = Scope {
            host_lists: strings(&["production"]),
            ..Scope::default()
        };
        assert!(
            matches(&in_list, &remote(&["WEB-01"]), &lists),
            "user and case ignored"
        );
        assert!(matches(&in_list, &remote(&["db-01.example.com."]), &lists));
        assert!(!matches(&in_list, &remote(&["web-02"]), &lists));
        let group = Target {
            group: Some("Production".into()),
            ..Target::default()
        };
        assert!(matches(&in_list, &group, &[]), "a group of this name");
        let unknown = Scope {
            host_lists: strings(&["Nope"]),
            ..Scope::default()
        };
        assert!(!matches(&unknown, &remote(&["web-01"]), &lists));

        let profile = Scope {
            profiles: strings(&["Work"]),
            ..Scope::default()
        };
        let work = Target {
            profile: Some("work".into()),
            ..Target::default()
        };
        assert!(matches(&profile, &work, &lists));
        assert!(!matches(&profile, &Target::default(), &lists));

        // OR across the criteria: "local or web-*".
        let either = Scope {
            hosts: strings(&["web-*"]),
            local: true,
            ..Scope::default()
        };
        assert!(matches(&either, &Target::default(), &lists));
        assert!(matches(&either, &remote(&["web-9"]), &lists));
        assert!(!matches(&either, &remote(&["db-9"]), &lists));
        // Nested ssh: any candidate counts.
        assert!(matches(&hosts, &remote(&["jump", "web-01"]), &lists));
    }

    #[test]
    fn local_names_are_recognised() {
        assert!(is_local_name("localhost", "box"));
        assert!(is_local_name("box", "box.example.com"));
        assert!(is_local_name("BOX.example.com", "box.example.com"));
        assert!(is_local_name("box.example.com", "box"));
        assert!(!is_local_name("web-01", "box"));
        assert!(!is_local_name("web-01", ""));
        assert!(!is_local_name("", "box"));
        let _ = local_hostname();
    }

    #[test]
    fn targets_keep_hosts_once_and_normalised() {
        let target = remote(&["Web-01", "root@web-01", "", "[::1]", "db."]);
        assert_eq!(target.hosts, ["web-01", "::1", "db"]);
    }

    #[test]
    fn fields_split_and_join() {
        assert_eq!(split_list(" web-*, ,db?  ,WEB-*,"), ["web-*", "db?"]);
        assert!(split_list("").is_empty());
        assert!(split_list(" , ,").is_empty());
        assert_eq!(join_list(&strings(&["a", "b"])), "a, b");
        assert_eq!(
            split_list(&join_list(&strings(&["a b", "c"]))),
            ["a b", "c"]
        );
    }

    #[test]
    fn limits_are_checked() {
        let ok = Scope {
            hosts: strings(&["web-*", "db?.example.com"]),
            host_lists: strings(&["Production"]),
            profiles: strings(&["Work"]),
            local: true,
        };
        assert_eq!(ok.check(), Ok(()));
        let mut bad = ok.clone();
        bad.hosts = strings(&["web 01"]);
        assert_eq!(bad.check(), Err(ScopeProblem::BadPattern));
        bad.hosts = strings(&["a,b"]);
        assert_eq!(bad.check(), Err(ScopeProblem::BadPattern));
        bad.hosts = strings(&["a\u{1b}"]);
        assert_eq!(bad.check(), Err(ScopeProblem::BadPattern));
        bad.hosts = strings(&["a\u{202e}"]);
        assert_eq!(bad.check(), Err(ScopeProblem::BadPattern));
        bad.hosts = vec!["x".repeat(MAX_PATTERN_CHARS + 1)];
        assert_eq!(bad.check(), Err(ScopeProblem::BadPattern));
        bad.hosts = vec![String::new()];
        assert_eq!(bad.check(), Err(ScopeProblem::BadPattern));
        bad.hosts = (0..=MAX_SCOPE_ITEMS).map(|i| format!("h{i}")).collect();
        assert_eq!(bad.check(), Err(ScopeProblem::TooMany));
        let mut bad = ok.clone();
        bad.profiles = vec!["p".repeat(crate::profiles::MAX_NAME_CHARS + 1)];
        assert_eq!(bad.check(), Err(ScopeProblem::BadName));
        bad.profiles = strings(&["Work\n"]);
        assert_eq!(bad.check(), Err(ScopeProblem::BadName));
        bad.profiles = strings(&[" Work"]);
        assert_eq!(bad.check(), Err(ScopeProblem::BadName));
        let mut bad = ok;
        bad.host_lists = vec![String::new()];
        assert_eq!(bad.check(), Err(ScopeProblem::BadName));
        for problem in [
            ScopeProblem::BadPattern,
            ScopeProblem::TooMany,
            ScopeProblem::BadName,
        ] {
            assert!(!problem.message().is_empty());
        }
    }

    #[test]
    fn a_scope_is_described_on_one_short_line() {
        let scope = Scope {
            hosts: strings(&["web-*", "db?"]),
            host_lists: strings(&["Production"]),
            profiles: strings(&["Work"]),
            local: true,
        };
        assert_eq!(
            scope.describe(),
            "web-*, db? · list Production · profile Work · local panes"
        );
        let long = Scope {
            hosts: (0..MAX_SCOPE_ITEMS)
                .map(|i| format!("host-{i}-*"))
                .collect(),
            ..Scope::default()
        };
        let line = long.describe();
        assert_eq!(line.chars().count(), MAX_DESCRIBE_CHARS);
        assert!(line.ends_with('…'));
    }

    #[test]
    fn a_profile_rename_reaches_the_scope() {
        let mut scope = Scope {
            profiles: strings(&["work", "Home"]),
            ..Scope::default()
        };
        assert!(scope.rename_profile("Work", "Office"));
        assert_eq!(scope.profiles, ["Office", "Home"]);
        assert!(!scope.rename_profile("Nope", "X"));
        // Renamed onto a name that is there already: kept once.
        assert!(scope.rename_profile("Office", "Home"));
        assert_eq!(scope.profiles, ["Home"]);
    }

    #[test]
    fn a_host_list_rename_reaches_the_scope() {
        let mut scope = Scope {
            host_lists: strings(&["dns", "Web"]),
            profiles: strings(&["dns"]),
            ..Scope::default()
        };
        assert!(scope.rename_host_list("DNS", "DNS servers"));
        assert_eq!(scope.host_lists, ["DNS servers", "Web"]);
        assert_eq!(scope.profiles, ["dns"], "profiles are other names");
        assert!(!scope.rename_host_list("Nope", "X"));
        // Renamed onto a name that is there already: kept once.
        assert!(scope.rename_host_list("DNS servers", "web"));
        assert_eq!(scope.host_lists, ["web"]);
    }

    fn pending(misses: &[&str], total: usize) -> Pending {
        Pending {
            name: "Restart {count}".into(),
            scope: "web-*".into(),
            misses: strings(misses),
            total,
            plugin: None,
            enter: true,
        }
    }

    #[test]
    fn the_question_counts_the_panes_and_keeps_the_name() {
        assert_eq!(
            question(&pending(&["db-01"], 1)),
            "“Restart {count}” is meant for other panes. Insert anyway?"
        );
        assert_eq!(
            question(&pending(&["db-01", "#4"], 3)),
            "“Restart {count}” does not fit 2 of the 3 panes. Insert anyway?"
        );
        crate::i18n::set_language(crate::i18n::Lang::De);
        let german = question(&pending(&["db-01"], 1));
        assert_eq!(tr("Insert anyway"), "Trotzdem einfügen");
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert!(german.contains("gedacht"), "{german}");
    }

    #[test]
    fn the_card_builds_in_every_scheme_and_scale() {
        use crate::colors::{self, Scheme};
        let many: Vec<String> = (0..9).map(|i| format!("host-{i}")).collect();
        let many = Pending {
            misses: many,
            total: 12,
            ..pending(&[], 1)
        };
        for (scheme, percent) in crate::schemes::all_cases() {
            colors::set_scheme(scheme);
            theme::dim::set_ui_scale(percent);
            for shown in [None, Some(0), Some(1)] {
                let _ = dialog(&pending(&["db-01"], 1), 1.0, shown);
                let _ = dialog(&many, 0.5, shown);
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
        theme::dim::set_ui_scale(100);
    }
}
