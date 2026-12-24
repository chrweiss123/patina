// SPDX-License-Identifier: GPL-3.0-or-later
//! Closed tabs and panes that can be opened again ("Reopen closed tab or pane"): the last
//! ten the user closed, newest first, in memory only (never written anywhere).
//!
//! A closed tab or pane is kept as the session keeps it (`session_state::TabSnap` or
//! `PaneSnap`: folder, profile, name, colour, the host of a host pane), so it comes back
//! through the code that restores sessions and layouts: host panes come back disconnected
//! and connect with Enter, nothing connects by itself.

use std::collections::VecDeque;

use crate::i18n::{count_text, tr};
use crate::palette_entries::ClosedInfo;
use crate::session_state::{Layout, PaneSnap, TabSnap};

/// How many closed tabs and panes are kept.
pub const MAX_CLOSED: usize = 10;

/// What was closed.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Tab(TabSnap),
    Pane(PaneSnap),
}

/// One closed tab or pane.
#[derive(Clone, Debug, PartialEq)]
pub struct Closed {
    /// Unique while the app runs (the palette entry names it).
    pub seq: u64,
    pub what: What,
    /// The name it is listed with (the tab's or pane's label when it was closed).
    pub label: String,
}

impl Closed {
    /// "Tab · 3 panes", "Pane · web01".
    pub fn hint(&self) -> String {
        match &self.what {
            What::Tab(tab) => format!("{} · {}", tr("Tab"), tab_detail(tab)),
            What::Pane(pane) => match pane_detail(pane) {
                Some(detail) => format!("{} · {detail}", tr("Pane")),
                None => tr("Pane").to_owned(),
            },
        }
    }
}

/// The closed tabs and panes, newest first.
#[derive(Debug, Default)]
pub struct History {
    list: VecDeque<Closed>,
    next_seq: u64,
    /// Set while a pane that ended by itself is closed: nothing is remembered then.
    pub muted: bool,
}

impl History {
    /// Remembers a closed tab or pane; the oldest beyond `MAX_CLOSED` is forgotten.
    pub fn push(&mut self, what: What, label: String) {
        self.next_seq += 1;
        self.list.push_front(Closed {
            seq: self.next_seq,
            what,
            label,
        });
        self.list.truncate(MAX_CLOSED);
    }

    /// The most recently closed one, taken out of the list.
    pub fn take_newest(&mut self) -> Option<Closed> {
        self.list.pop_front()
    }

    /// The one with this number, taken out of the list.
    pub fn take(&mut self, seq: u64) -> Option<Closed> {
        let index = self.list.iter().position(|closed| closed.seq == seq)?;
        self.list.remove(index)
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// The palette's entries, newest first.
    pub fn infos(&self) -> Vec<ClosedInfo> {
        self.list
            .iter()
            .map(|closed| ClosedInfo {
                seq: closed.seq,
                title: closed.label.clone(),
                hint: closed.hint(),
            })
            .collect()
    }
}

/// Whether a closed pane is worth keeping: a host pane always (it comes back disconnected); a
/// plain shell unless it ended by itself; never a pane started with another program (such as
/// the scrollback viewer), which would come back as a plain shell.
pub fn worth_keeping(host: bool, launched: bool, exited: bool) -> bool {
    host || (!launched && !exited)
}

/// The number of panes of a saved tab layout.
pub fn pane_count(layout: &Layout) -> usize {
    match layout {
        Layout::Pane { .. } => 1,
        Layout::Split { a, b, .. } => pane_count(a) + pane_count(b),
    }
}

/// What a tab held: "3 panes", or for a single pane what `pane_detail` says.
pub fn tab_detail(tab: &TabSnap) -> String {
    let count = pane_count(&tab.layout);
    if count == 1 {
        if let Some(detail) = pane_detail(&tab.layout.pane()) {
            return detail;
        }
    }
    count_text(count, "1 pane", "{count} panes")
}

/// What a pane was: its host, else the last part of its folder.
pub fn pane_detail(pane: &PaneSnap) -> Option<String> {
    if let Some(launch) = pane.valid_launch() {
        return Some(match launch.user() {
            Some(user) => format!("{user}@{}", launch.host()),
            None => launch.host().to_owned(),
        });
    }
    let cwd = pane.cwd.as_deref()?;
    let last = std::path::Path::new(cwd)
        .file_name()
        .and_then(|name| name.to_str())
        .map_or_else(|| cwd.to_owned(), str::to_owned);
    Some(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::Connect;
    use crate::i18n::{set_language, Lang};
    use crate::session_state::{LaunchSnap, SplitAxis, TabOptions};

    fn shell_pane(cwd: &str) -> PaneSnap {
        PaneSnap {
            cwd: Some(cwd.to_owned()),
            ..PaneSnap::default()
        }
    }

    fn tab_of(layout: Layout) -> TabSnap {
        TabSnap {
            title: None,
            focus: 0,
            layout,
            group: None,
            options: TabOptions::default(),
        }
    }

    #[test]
    fn newest_first_capped_and_taken_out() {
        let mut history = History::default();
        assert!(history.is_empty());
        for n in 0..12 {
            history.push(
                What::Pane(shell_pane(&format!("/srv/{n}"))),
                format!("p{n}"),
            );
        }
        assert_eq!(history.len(), MAX_CLOSED);
        let infos = history.infos();
        assert_eq!(infos[0].title, "p11");
        assert_eq!(infos[MAX_CLOSED - 1].title, "p2");
        // Numbers are unique and newest is highest.
        assert!(infos.windows(2).all(|pair| pair[0].seq > pair[1].seq));
        let middle = infos[4].seq;
        let taken = history.take(middle).expect("there");
        assert_eq!(taken.label, "p7");
        assert!(history.take(middle).is_none(), "taken only once");
        assert_eq!(history.take_newest().map(|c| c.label), Some("p11".into()));
        assert_eq!(history.len(), MAX_CLOSED - 2);
    }

    #[test]
    fn only_panes_closed_by_the_user_are_kept() {
        // host, launched, exited
        assert!(worth_keeping(true, true, false));
        assert!(worth_keeping(true, true, true));
        assert!(worth_keeping(false, false, false));
        assert!(
            !worth_keeping(false, false, true),
            "a shell that ended by itself"
        );
        assert!(!worth_keeping(false, true, false), "another program");
        assert!(!worth_keeping(false, true, true));
    }

    #[test]
    fn hints_name_panes_hosts_and_folders() {
        set_language(Lang::En);
        let split = Layout::Split {
            axis: SplitAxis::Vertical,
            ratio: 0.5,
            a: Box::new(shell_pane("/home/u/src").into()),
            b: Box::new(Layout::Split {
                axis: SplitAxis::Horizontal,
                ratio: 0.5,
                a: Box::new(shell_pane("/tmp").into()),
                b: Box::new(shell_pane("/").into()),
            }),
        };
        assert_eq!(pane_count(&split), 3);
        assert_eq!(tab_detail(&tab_of(split)), "3 panes");
        assert_eq!(tab_detail(&tab_of(shell_pane("/home/u/src").into())), "src");
        let host = PaneSnap {
            launch: LaunchSnap::new("web01", Some("deploy"), Connect::Ssh),
            ..PaneSnap::default()
        };
        assert_eq!(pane_detail(&host).as_deref(), Some("deploy@web01"));
        assert_eq!(pane_detail(&PaneSnap::default()), None);
        let mut history = History::default();
        history.push(What::Pane(host), "web01".into());
        history.push(What::Tab(tab_of(shell_pane("/").into())), "bash".into());
        let infos = history.infos();
        assert_eq!(infos[0].hint, "Tab · /");
        assert_eq!(infos[1].hint, "Pane · deploy@web01");
        set_language(Lang::De);
        assert_eq!(
            tab_detail(&tab_of(Layout::Split {
                axis: SplitAxis::Vertical,
                ratio: 0.5,
                a: Box::new(shell_pane("/a").into()),
                b: Box::new(shell_pane("/b").into()),
            })),
            "2 Panes"
        );
        set_language(Lang::En);
    }
}
