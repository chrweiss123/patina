// SPDX-License-Identifier: GPL-3.0-or-later
//! Host groups: several programs (usually `ssh` sessions) opened together as an
//! even grid of panes, spread over one or more tabs.
//!
//! This module holds the pure layout logic; `App::open_group` in `main.rs`
//! spawns the panes and builds the tabs from it. The group actions (reconnect all, disconnect
//! all, reconnect the ended ones) and their question are described here too; `group_app.rs`
//! carries them out.

use iced::widget::pane_grid::{Axis, Configuration};
use iced::widget::{column, row, text};
use iced::{Element, Length};

use crate::focus::{self, Scope, Spec};
use crate::fonts;
use crate::i18n::{fill, tr};
use crate::icons::Glyph;
use crate::overlay::{self, CardKind, Place};
use crate::tabmenu::CloseMsg;
use crate::theme::{self, dim, ButtonKind, PillKind};

/// Identifier of an opened group; all tabs of one group share it.
pub type GroupId = u64;

/// Default number of panes per tab before a group is spread over several tabs.
pub const DEFAULT_PER_TAB: usize = 12;

/// Longest group name kept in tab titles (leaves room for " (12/12)").
const MAX_GROUP_NAME_CHARS: usize = crate::panename::MAX_NAME_CHARS - 12;

/// One pane of a group: the program is started directly, never through a shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// Pane name (shown in the label strip), usually the host.
    pub title: String,
    pub program: String,
    pub args: Vec<String>,
    /// The target is a live host (marked and guarded by other parts of the app).
    pub live: bool,
    /// Host name without the user (becomes `Pane::host`); `None` for members
    /// that are not a host, such as the debug group's shells.
    pub host: Option<String>,
    /// What the member connects to (becomes `Pane::launch`; reconnecting builds
    /// the command from it again); `None` for plain programs.
    pub launch: Option<crate::connection::Launch>,
}

/// How the panes of a group are spread over tabs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layout {
    /// At most `per_tab` panes per tab, the tabs filled evenly.
    Distributed,
    /// All panes in one tab.
    #[allow(
        dead_code,
        reason = "chosen in the settings, which are wired up separately"
    )]
    SingleTab,
}

/// The host names of a group's panes as "Copy host names" lists them: `(pane, host, excluded)`
/// for each pane; panes left out of the broadcast are skipped, the rest come in pane order (the
/// order the members were opened in), each name once.
pub fn host_list(items: &[(crate::session::PaneId, &str, bool)]) -> Vec<String> {
    let mut kept: Vec<_> = items
        .iter()
        .filter(|(_, host, excluded)| !excluded && !host.is_empty())
        .collect();
    kept.sort_by_key(|(pane, _, _)| *pane);
    let mut names: Vec<String> = Vec::with_capacity(kept.len());
    for (_, host, _) in kept {
        if !names.iter().any(|name| name == host) {
            names.push((*host).to_owned());
        }
    }
    names
}

/// The group a tab belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupTag {
    pub id: GroupId,
    pub name: String,
}

/// Splits member indices into tabs: Distributed → chunks of at most per_tab (balanced, e.g. 13 → 7+6), SingleTab → one tab.
pub fn plan(count: usize, per_tab: usize, layout: Layout) -> Vec<Vec<usize>> {
    if count == 0 {
        return Vec::new();
    }
    let tabs = match layout {
        Layout::SingleTab => 1,
        Layout::Distributed => count.div_ceil(per_tab.max(1)),
    };
    balanced(count, tabs)
        .into_iter()
        .scan(0, |start, size| {
            let chunk = (*start..*start + size).collect();
            *start += size;
            Some(chunk)
        })
        .collect()
}

/// Sizes of `parts` chunks that add up to `count` and differ by at most one;
/// the larger ones come first.
fn balanced(count: usize, parts: usize) -> Vec<usize> {
    let parts = parts.clamp(1, count.max(1));
    (0..parts)
        .map(|i| count / parts + usize::from(i < count % parts))
        .collect()
}

/// Rows × columns of an even grid for n panes (as square as possible, wider than tall).
pub fn grid_dims(n: usize) -> (usize, usize) {
    if n == 0 {
        return (0, 0);
    }
    let mut columns = n.isqrt();
    if columns * columns < n {
        columns += 1;
    }
    (n.div_ceil(columns), columns)
}

/// Number of panes in each row of the grid for `n` panes (top row first);
/// rows differ by at most one pane.
pub fn row_sizes(n: usize) -> Vec<usize> {
    let (rows, _) = grid_dims(n);
    if rows == 0 {
        return Vec::new();
    }
    balanced(n, rows)
}

/// A pane grid configuration with the items in an even grid (row by row):
/// rows of equal height, and in each row cells of equal width. Splits are
/// balanced, so the tree stays shallow even for many panes.
pub fn grid_configuration<T>(items: Vec<T>) -> Option<Configuration<T>> {
    let mut items = items.into_iter();
    let rows: Vec<Configuration<T>> = row_sizes(items.len())
        .into_iter()
        .filter_map(|size| {
            even_split(
                items.by_ref().take(size).map(Configuration::Pane).collect(),
                Axis::Vertical,
            )
        })
        .collect();
    // `Axis::Horizontal` stacks rows on top of each other, `Axis::Vertical` puts cells side by side.
    even_split(rows, Axis::Horizontal)
}

/// Splits `parts` along `axis` so that every part gets the same share.
fn even_split<T>(mut parts: Vec<Configuration<T>>, axis: Axis) -> Option<Configuration<T>> {
    match parts.len() {
        0 => None,
        1 => parts.pop(),
        len => {
            let second = parts.split_off(len / 2);
            let ratio = (len / 2) as f32 / len as f32;
            Some(Configuration::Split {
                axis,
                ratio,
                a: Box::new(even_split(parts, axis)?),
                b: Box::new(even_split(second, axis)?),
            })
        }
    }
}

/// Title of tab `index` (0-based) of a group with `total` tabs: "name (1/2)",
/// or just the name with a single tab. The name is cleaned like a pane name.
pub fn tab_title(name: &str, index: usize, total: usize) -> String {
    let name: String = crate::panename::sanitize_name(name)
        .unwrap_or_default()
        .chars()
        .take(MAX_GROUP_NAME_CHARS)
        .collect();
    let name = name.trim_end();
    if total <= 1 {
        name.to_owned()
    } else {
        format!("{name} ({}/{total})", index + 1)
    }
}

/// What the tab menu (or the palette) does with the host panes of a tab, or of all tabs of
/// its group in every window: the panes, names, live marks and places stay, only their
/// connections change. `App::group_action` carries it out (`group_app.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupAction {
    /// Every host pane connects again; running connections are ended first (asks first).
    ReconnectAll,
    /// Every running host pane is disconnected; it stays, with "Connect" (asks first).
    DisconnectAll,
    /// Only the ended and the disconnected host panes connect again (never asks).
    ReconnectEnded,
}

/// A group action that would end running connections, waiting for the answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingGroup {
    pub action: GroupAction,
    /// The host panes it works on (looked at again when it is confirmed).
    pub panes: Vec<crate::session::PaneId>,
    /// How many of them run now, and how many of those are live hosts.
    pub running: usize,
    pub live: usize,
    /// The keyboard focus on its buttons (Cancel first). Its own: the question before
    /// protected tabs close can come on top and moves the ring of the other questions.
    pub focus: focus::Ring,
}

/// The question in the header of the card.
pub fn question(pending: &PendingGroup) -> String {
    let template = match (pending.action, pending.running) {
        (GroupAction::DisconnectAll, 1) => tr("Disconnect the running connection?"),
        (GroupAction::DisconnectAll, _) => tr("Disconnect {n} running connections?"),
        (_, 1) => tr("Reconnect the running connection?"),
        _ => tr("Reconnect {n} running connections?"),
    };
    fill(template, &[("n", &pending.running.to_string())])
}

/// The label of the button that confirms.
pub fn confirm_label(action: GroupAction) -> &'static str {
    match action {
        GroupAction::DisconnectAll => tr("Disconnect"),
        GroupAction::ReconnectAll | GroupAction::ReconnectEnded => tr("Reconnect"),
    }
}

/// The hint about live hosts among the running connections, if there are any.
pub fn live_hint(pending: &PendingGroup) -> Option<String> {
    match pending.live {
        0 => None,
        1 if pending.running == 1 => Some(tr("It is a live host.").to_owned()),
        1 => Some(tr("One of them is a live host.").to_owned()),
        live => Some(fill(
            tr("{n} of them are live hosts."),
            &[("n", &live.to_string())],
        )),
    }
}

/// The card. Cancel is the default (Enter, Escape, a click beside the card). `shown`: the
/// button the keyboard focus ring is drawn on.
pub fn confirm_dialog(
    pending: &PendingGroup,
    anim: f32,
    shown: Option<usize>,
) -> Element<'_, CloseMsg> {
    let t = theme::tokens();
    let header = row![
        overlay::icon_tile(Glyph::Server, PillKind::Copper),
        text(question(pending))
            .size(dim::font_heading())
            .font(fonts::UI_SEMIBOLD)
            .width(Length::Fill),
    ]
    .spacing(dim::space_l())
    .align_y(iced::Alignment::Center);
    let mut content = column![header].spacing(dim::space_xxl());
    if let Some(live) = live_hint(pending) {
        content = content.push(overlay::hint_colored(live, t.copper_text));
    }
    content = content.push(overlay::hint(tr("Programs running there are ended.")));
    let radius = dim::radius_button_large();
    let buttons = focus::scoped(Scope::GroupConfirm, shown, || {
        row![
            iced::widget::space::horizontal(),
            focus::control(
                overlay::action(tr("Cancel"), ButtonKind::Secondary, Some(CloseMsg::Cancel)),
                Spec::press(Some(CloseMsg::Cancel)),
                radius
            ),
            focus::control(
                overlay::action(
                    confirm_label(pending.action),
                    ButtonKind::Danger,
                    Some(CloseMsg::Confirm)
                ),
                Spec::press(Some(CloseMsg::Confirm)),
                radius
            ),
        ]
        .spacing(dim::space_m())
    });
    let card = overlay::card(content.push(buttons), CardKind::Panel, anim)
        .padding(dim::scaled(22.0))
        .width(Length::Fixed(dim::confirm_width()));
    overlay::modal(card, Place::Center, Some(CloseMsg::Cancel), anim)
}

/// Members for the debug hook `PATINA_DEBUG_GROUP="name:n"`: n plain `sh` panes.
#[cfg(debug_assertions)]
pub fn debug_members(spec: &str) -> Option<(String, Vec<Member>)> {
    let (name, count) = spec.rsplit_once(':')?;
    let count: usize = count.trim().parse().ok().filter(|n| (1..=64).contains(n))?;
    // A name containing "live" marks the members as live hosts.
    let live = name.to_lowercase().contains("live");
    let members = (1..=count)
        .map(|i| Member {
            title: format!("sh-{i}"),
            program: "/bin/sh".to_owned(),
            args: Vec::new(),
            live,
            host: None,
            launch: None,
        })
        .collect();
    Some((name.to_owned(), members))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sizes(plan: &[Vec<usize>]) -> Vec<usize> {
        plan.iter().map(Vec::len).collect()
    }

    #[test]
    fn plan_spreads_members_evenly_over_tabs() {
        assert!(plan(0, 12, Layout::Distributed).is_empty());
        assert!(plan(0, 12, Layout::SingleTab).is_empty());
        assert_eq!(plan(1, 12, Layout::Distributed), vec![vec![0]]);
        assert_eq!(sizes(&plan(12, 12, Layout::Distributed)), [12]);
        assert_eq!(sizes(&plan(13, 12, Layout::Distributed)), [7, 6]);
        assert_eq!(sizes(&plan(24, 12, Layout::Distributed)), [12, 12]);
        assert_eq!(sizes(&plan(25, 12, Layout::Distributed)), [9, 8, 8]);
        assert_eq!(sizes(&plan(5, 2, Layout::Distributed)), [2, 2, 1]);
        // A per-tab limit of 0 is treated as 1.
        assert_eq!(sizes(&plan(3, 0, Layout::Distributed)), [1, 1, 1]);
        assert_eq!(sizes(&plan(30, 12, Layout::SingleTab)), [30]);
        // Every member appears exactly once, in order.
        for (count, per_tab) in [(1, 1), (13, 12), (37, 5), (100, 12)] {
            let flat: Vec<usize> = plan(count, per_tab, Layout::Distributed).concat();
            assert_eq!(flat, (0..count).collect::<Vec<_>>());
            assert!(plan(count, per_tab, Layout::Distributed)
                .iter()
                .all(|tab| tab.len() <= per_tab));
        }
    }

    #[test]
    fn grid_dims_are_square_or_wider() {
        assert_eq!(grid_dims(0), (0, 0));
        assert_eq!(grid_dims(1), (1, 1));
        assert_eq!(grid_dims(2), (1, 2));
        assert_eq!(grid_dims(3), (2, 2));
        assert_eq!(grid_dims(4), (2, 2));
        assert_eq!(grid_dims(5), (2, 3));
        assert_eq!(grid_dims(6), (2, 3));
        assert_eq!(grid_dims(7), (3, 3));
        assert_eq!(grid_dims(9), (3, 3));
        assert_eq!(grid_dims(10), (3, 4));
        assert_eq!(grid_dims(12), (3, 4));
        assert_eq!(grid_dims(13), (4, 4));
        assert_eq!(grid_dims(100), (10, 10));
        for n in 1..300 {
            let (rows, columns) = grid_dims(n);
            assert!(rows * columns >= n, "{n}");
            assert!(rows <= columns, "{n}");
            assert!((rows - 1) * columns < n, "no empty row for {n}");
        }
    }

    #[test]
    fn rows_are_filled_evenly() {
        assert_eq!(row_sizes(0), Vec::<usize>::new());
        assert_eq!(row_sizes(5), [3, 2]);
        assert_eq!(row_sizes(7), [3, 2, 2]);
        assert_eq!(row_sizes(12), [4, 4, 4]);
        assert_eq!(row_sizes(10), [4, 3, 3]);
    }

    /// Fractions of the whole area each leaf gets, as (width, height), in leaf order.
    fn shares(
        config: &Configuration<usize>,
        width: f32,
        height: f32,
        out: &mut Vec<(usize, f32, f32)>,
    ) {
        match config {
            Configuration::Pane(item) => out.push((*item, width, height)),
            Configuration::Split { axis, ratio, a, b } => match axis {
                Axis::Vertical => {
                    shares(a, width * ratio, height, out);
                    shares(b, width * (1.0 - ratio), height, out);
                }
                Axis::Horizontal => {
                    shares(a, width, height * ratio, out);
                    shares(b, width, height * (1.0 - ratio), out);
                }
            },
        }
    }

    fn depth<T>(config: &Configuration<T>) -> usize {
        match config {
            Configuration::Pane(_) => 0,
            Configuration::Split { a, b, .. } => 1 + depth(a).max(depth(b)),
        }
    }

    #[test]
    fn grid_cells_are_equal() {
        assert!(grid_configuration(Vec::<usize>::new()).is_none());
        for n in [1, 2, 3, 4, 6, 9, 12, 16, 20] {
            let config = grid_configuration((0..n).collect()).unwrap();
            let mut out = Vec::new();
            shares(&config, 1.0, 1.0, &mut out);
            assert_eq!(
                out.iter().map(|(item, _, _)| *item).collect::<Vec<_>>(),
                (0..n).collect::<Vec<_>>()
            );
            let (rows, columns) = grid_dims(n);
            if rows * columns == n {
                for (item, width, height) in &out {
                    assert!(
                        (width - 1.0 / columns as f32).abs() < 1e-5,
                        "{n}: width of {item} is {width}"
                    );
                    assert!(
                        (height - 1.0 / rows as f32).abs() < 1e-5,
                        "{n}: height of {item} is {height}"
                    );
                }
            }
            // Equal heights per row in any case.
            for (_, _, height) in &out {
                assert!((height - 1.0 / rows as f32).abs() < 1e-5, "{n}");
            }
        }
        // Balanced splits: shallow even for many panes; ratios stay within what a restore accepts.
        let config = grid_configuration((0..200).collect::<Vec<usize>>()).unwrap();
        assert!(depth(&config) <= 10, "{}", depth(&config));
    }

    #[test]
    fn host_list_skips_excluded_panes_keeps_pane_order_and_names_each_host_once() {
        let items = [
            (7, "db01", false),
            (3, "web02", false),
            (5, "web01", true),
            (9, "web02", false),
            (4, "", false),
            (2, "lb01", false),
        ];
        assert_eq!(host_list(&items), ["lb01", "web02", "db01"]);
        assert!(host_list(&[]).is_empty());
        assert!(host_list(&[(1, "web01", true)]).is_empty());
    }

    #[test]
    fn tab_titles_number_the_tabs() {
        assert_eq!(tab_title("DNS live", 0, 1), "DNS live");
        assert_eq!(tab_title("DNS live", 0, 2), "DNS live (1/2)");
        assert_eq!(tab_title("DNS live", 1, 2), "DNS live (2/2)");
        assert_eq!(tab_title(" a\nb ", 2, 3), "ab (3/3)");
        let long = tab_title(&"x".repeat(200), 9, 12);
        assert!(
            long.chars().count() <= crate::panename::MAX_NAME_CHARS,
            "{long}"
        );
        assert!(long.ends_with(" (10/12)"));
    }

    fn pending(action: GroupAction, running: usize, live: usize) -> PendingGroup {
        PendingGroup {
            action,
            panes: (1..=running as u64).collect(),
            running,
            live,
            focus: focus::Ring::starting_at(0),
        }
    }

    #[test]
    fn group_questions_count_the_running_connections_and_live_hosts() {
        crate::i18n::set_language(crate::i18n::Lang::En);
        let disconnect = pending(GroupAction::DisconnectAll, 3, 0);
        assert_eq!(question(&disconnect), "Disconnect 3 running connections?");
        assert_eq!(live_hint(&disconnect), None);
        assert_eq!(confirm_label(disconnect.action), "Disconnect");
        let one = pending(GroupAction::DisconnectAll, 1, 1);
        assert_eq!(question(&one), "Disconnect the running connection?");
        assert_eq!(live_hint(&one).as_deref(), Some("It is a live host."));
        let reconnect = pending(GroupAction::ReconnectAll, 4, 2);
        assert_eq!(question(&reconnect), "Reconnect 4 running connections?");
        assert_eq!(
            live_hint(&reconnect).as_deref(),
            Some("2 of them are live hosts.")
        );
        assert_eq!(confirm_label(reconnect.action), "Reconnect");
        assert_eq!(
            live_hint(&pending(GroupAction::ReconnectAll, 4, 1)).as_deref(),
            Some("One of them is a live host.")
        );
        assert_eq!(
            question(&pending(GroupAction::ReconnectAll, 1, 0)),
            "Reconnect the running connection?"
        );
        // German too, without "1 laufende Verbindungen".
        crate::i18n::set_language(crate::i18n::Lang::De);
        assert!(!question(&one).contains('1'), "{}", question(&one));
        assert!(question(&disconnect).contains('3'));
        crate::i18n::set_language(crate::i18n::Lang::En);
    }

    #[test]
    fn the_group_question_builds_in_every_scheme() {
        use crate::colors::{self, Scheme};
        let _ = crate::view::measure_cell(14.0);
        for scheme in crate::schemes::BUILT_IN {
            colors::set_scheme(scheme);
            for scale in [70, 200] {
                dim::with_ui_scale(scale, || {
                    for (action, live) in [
                        (GroupAction::DisconnectAll, 0),
                        (GroupAction::ReconnectAll, 2),
                    ] {
                        let pending = pending(action, 3, live);
                        let _ = confirm_dialog(&pending, 1.0, Some(1));
                        let _ = confirm_dialog(&pending, 0.5, None);
                    }
                });
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn debug_hook_spec_is_parsed() {
        let (name, members) = debug_members("demo:3").unwrap();
        assert_eq!((name.as_str(), members.len()), ("demo", 3));
        assert!(members
            .iter()
            .all(|m| m.program == "/bin/sh" && m.args.is_empty()));
        assert!(debug_members("demo").is_none());
        assert!(debug_members("demo:0").is_none());
        assert!(debug_members("demo:x").is_none());
    }
}
