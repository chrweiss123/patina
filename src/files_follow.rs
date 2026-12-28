// SPDX-License-Identifier: GPL-3.0-or-later
//! The file browser follows the focused pane's folder (setting `terminal.files_follow`).
//!
//! While the panel is open in a window, a timer looks every [`TICK`] at the focused pane of
//! that window and works out the folder it is in ([`target`]):
//!
//! - a local shell (no host pane, no ssh/tsh in the foreground, no prompt of another host, see
//!   `git_app.rs`): the folder its shell reported last with OSC 7 (see `osc7.rs`) when that
//!   names this computer, else the shell's folder as the kernel knows it (`/proc/<pid>/cwd`);
//! - an ssh host pane: the folder reported with OSC 7, only when the host in it is the pane's
//!   own host. The host connected to is always the pane's (the user opened it), never one
//!   from the report: terminal output is untrusted.
//!
//! When that changes ([`decide`]), the panel shows the folder: a local one always, a host's
//! only while the panel is connected to that host (it never connects by itself). Nothing
//! happens while the user is in the middle of something in the panel (a question, a new name,
//! a copy, a preview, a listing under way); the change is taken once that is over. Moving
//! around in the panel by hand is not undone: the panel only follows a change.

use std::time::Duration;

use iced::{Subscription, Task};

use crate::connection::Launch;
use crate::hosts::Connect;
use crate::osc7::{self, Cwd};
use crate::session::PaneId;
use crate::sidebar::Panel;
use crate::{App, Message};

/// How often the focused pane is looked at while the panel is open.
const TICK: Duration = Duration::from_secs(1);

/// The folder the panel follows: in which pane, on which host (`None`: this computer).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub pane: PaneId,
    pub launch: Option<Launch>,
    pub dir: String,
}

/// What the panel followed last (per window).
#[derive(Debug, Default)]
pub struct Follow {
    last: Option<Target>,
}

/// What is known of the focused pane.
pub struct PaneView<'a> {
    pub id: PaneId,
    /// The host the pane was opened to, if it is a host pane.
    pub launch: Option<&'a Launch>,
    /// Whether it is a local shell that shows its own folder (see `git_app.rs`).
    pub local_shell: bool,
    /// The folder its shell reported last with OSC 7.
    pub reported: Option<&'a Cwd>,
}

/// The folder of the pane `view` (`kernel`: the local shell's folder as the kernel knows it,
/// asked only when needed), or `None` if it has none to follow.
pub fn target(
    view: &PaneView<'_>,
    local_hostname: &str,
    kernel: impl FnOnce() -> Option<String>,
) -> Option<Target> {
    if let Some(launch) = view.launch {
        // A host pane: only what its own host reports.
        let cwd = view.reported?;
        if launch.connect != Connect::Ssh || !osc7::same_host(&cwd.host, &launch.host) {
            return None;
        }
        return Some(Target {
            pane: view.id,
            launch: Some(launch.clone()),
            dir: cwd.path.clone(),
        });
    }
    if !view.local_shell {
        return None;
    }
    let dir = match view.reported {
        Some(cwd) if cwd.is_local(local_hostname) => cwd.path.clone(),
        _ => kernel()?,
    };
    Some(Target {
        pane: view.id,
        launch: None,
        dir,
    })
}

/// Whether the panel shows `target` now: it is new (another folder or another pane than the
/// one followed last), the user is not in the middle of something in the panel (`busy`), and
/// for a host's folder the panel is connected to that host (`connected`). When it is, it is
/// remembered as followed; when it is not, it is taken at a later look.
pub fn decide(follow: &mut Follow, target: Option<Target>, busy: bool, connected: bool) -> bool {
    let Some(target) = target else {
        return false;
    };
    if follow.last.as_ref() == Some(&target) || busy {
        return false;
    }
    if target.launch.is_some() && !connected {
        return false;
    }
    follow.last = Some(target);
    true
}

fn ticks() -> impl iced::futures::Stream<Item = Message> {
    crate::ticker::every(TICK, || {
        Message::Sidebar(crate::sidebar::Msg::Files(
            crate::files_app::Msg::FollowTick,
        ))
    })
}

impl App {
    /// The timer: while the setting is on and a window shows the file browser.
    pub(crate) fn files_follow_subscription(&self) -> Subscription<Message> {
        if self.settings.terminal.files_follow
            && self.windows().any(|win| win.sidebar.shows(Panel::Files))
        {
            Subscription::run(ticks)
        } else {
            Subscription::none()
        }
    }

    /// Every window that shows the file browser follows its focused pane.
    pub(crate) fn files_follow_tick(&mut self) -> Task<Message> {
        if !self.settings.terminal.files_follow {
            return Task::none();
        }
        let mut tasks = Vec::new();
        self.for_each_window(|app| tasks.push(app.files_follow_window()));
        Task::batch(tasks)
    }

    /// The acting window: its panel shows the focused pane's folder if that changed.
    fn files_follow_window(&mut self) -> Task<Message> {
        if !self.w.sidebar.shows(Panel::Files) {
            return Task::none();
        }
        let pane = self.focused();
        let reported = pane.session.reported_cwd();
        let view = PaneView {
            id: pane.id,
            launch: pane.launch.as_ref(),
            local_shell: pane.shows_local_folder(),
            reported: reported.as_ref(),
        };
        let kernel = || {
            pane.session
                .working_directory()
                .and_then(|path| path.to_str().map(str::to_owned))
        };
        let target = target(&view, crate::snippet_scope::local_hostname(), kernel)
            // A local folder that is not there (any more) is not shown.
            .filter(|target| target.launch.is_some() || std::path::Path::new(&target.dir).is_dir());
        let state = &self.w.files;
        let busy = state.follow_busy();
        let connected = target
            .as_ref()
            .and_then(|target| target.launch.as_ref())
            .is_some_and(|launch| state.connected_to(launch));
        let mut follow = std::mem::take(&mut self.w.files.follow);
        let show = decide(&mut follow, target, busy, connected);
        let shown = show.then(|| follow.last.clone()).flatten();
        self.w.files.follow = follow;
        match shown {
            Some(target) => self.files_show(target.launch, target.dir),
            None => Task::none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(host: &str, connect: Connect) -> Launch {
        Launch {
            host: host.to_owned(),
            user: None,
            connect,
        }
    }

    fn cwd(host: &str, path: &str) -> Cwd {
        Cwd {
            host: host.to_owned(),
            path: path.to_owned(),
        }
    }

    fn view<'a>(
        launch: Option<&'a Launch>,
        local_shell: bool,
        reported: Option<&'a Cwd>,
    ) -> PaneView<'a> {
        PaneView {
            id: 7,
            launch,
            local_shell,
            reported,
        }
    }

    fn local(dir: &str) -> Option<Target> {
        Some(Target {
            pane: 7,
            launch: None,
            dir: dir.to_owned(),
        })
    }

    #[test]
    fn a_local_shell_follows_its_report_or_the_kernel() {
        let kernel = || Some("/from/kernel".to_owned());
        let here = cwd("box", "/from/osc7");
        assert_eq!(
            target(&view(None, true, Some(&here)), "box", kernel),
            local("/from/osc7")
        );
        let unnamed = cwd("", "/x");
        assert_eq!(
            target(&view(None, true, Some(&unnamed)), "box", kernel),
            local("/x")
        );
        // No report, or one of another host (an ssh typed in it): the kernel's view.
        assert_eq!(
            target(&view(None, true, None), "box", kernel),
            local("/from/kernel")
        );
        let elsewhere = cwd("other", "/etc");
        assert_eq!(
            target(&view(None, true, Some(&elsewhere)), "box", kernel),
            local("/from/kernel")
        );
        assert_eq!(target(&view(None, true, None), "box", || None), None);
        // Not a local shell that shows its folder (ssh in the foreground, a tunnel console):
        // nothing, whatever it reported.
        assert_eq!(target(&view(None, false, Some(&here)), "box", kernel), None);
    }

    #[test]
    fn a_host_pane_follows_only_what_its_own_host_reports() {
        let web = launch("web1", Connect::Ssh);
        let own = cwd("web1.example.org", "/var/log");
        assert_eq!(
            target(&view(Some(&web), false, Some(&own)), "box", || None),
            Some(Target {
                pane: 7,
                launch: Some(web.clone()),
                dir: "/var/log".to_owned(),
            })
        );
        // Another host (a hop to a third host), no host, this computer, no report: nothing;
        // the kernel's view of the local ssh process is never asked.
        let never = || -> Option<String> { panic!("not asked for a host pane") };
        for other in [
            cwd("db1", "/"),
            cwd("", "/"),
            cwd("box", "/"),
            cwd("localhost", "/"),
        ] {
            assert_eq!(
                target(&view(Some(&web), false, Some(&other)), "box", never),
                None,
                "{other:?}"
            );
        }
        assert_eq!(target(&view(Some(&web), true, None), "box", never), None);
        // tsh hosts are not offered by the file browser.
        let tsh = launch("web1", Connect::Tsh);
        assert_eq!(
            target(&view(Some(&tsh), false, Some(&own)), "box", never),
            None
        );
    }

    #[test]
    fn the_panel_follows_changes_only_and_waits_while_busy() {
        let mut follow = Follow::default();
        assert!(!decide(&mut follow, None, false, false));
        assert!(decide(&mut follow, local("/a"), false, false));
        // The same folder again: nothing (the user may have moved on in the panel).
        assert!(!decide(&mut follow, local("/a"), false, false));
        // A change while a question is open waits, and is taken afterwards.
        assert!(!decide(&mut follow, local("/b"), true, false));
        assert!(decide(&mut follow, local("/b"), false, false));
        // Another pane in the same folder counts as a change.
        let other_pane = Some(Target {
            pane: 8,
            launch: None,
            dir: "/b".to_owned(),
        });
        assert!(decide(&mut follow, other_pane, false, false));
        // A pane without a folder to follow changes nothing.
        assert!(!decide(&mut follow, None, false, false));
    }

    #[test]
    fn a_hosts_folder_is_shown_only_while_connected_to_it() {
        let mut follow = Follow::default();
        let remote = Some(Target {
            pane: 7,
            launch: Some(launch("web1", Connect::Ssh)),
            dir: "/srv".to_owned(),
        });
        assert!(!decide(&mut follow, remote.clone(), false, false));
        // Not remembered: once the user opens that host in the panel, it follows.
        assert!(decide(&mut follow, remote.clone(), false, true));
        assert!(!decide(&mut follow, remote, false, true));
    }
}
