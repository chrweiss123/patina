// SPDX-License-Identifier: GPL-3.0-or-later
//! The kept shells of paired devices in the window (the connection is
//! `paths/shells_client.rs`): the list under a device on the "Remote access" page (also from
//! the command palette), and the tabs that show one of them.
//!
//! Such a tab is a pane without a process (`Session::virtual_pane`), kept nowhere (like the tab
//! of a shared pane). Closing it detaches the shell, which keeps running on the other device.

use std::collections::HashMap;
use std::time::Duration;

use iced::{Subscription, Task};
use patina_link::Fingerprint;

use crate::hosts::{Connect, Host, SourceId};
use crate::i18n::{fill, tr};
use crate::picker;
use crate::remote::devices::page::Shells;
use crate::remote::paths::shells_client::{refusal_text, Event, RemoteShells};
use crate::session::{PaneId, Session};
use crate::{App, Message, Pane};

/// How often the list and the tabs are looked at (events, sizes, closed tabs).
const TICK: Duration = Duration::from_millis(100);

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Tick,
}

/// The list of one device's shells.
struct Listing {
    /// `None`: there is no connection (remote access does not run, or it failed).
    view: Option<RemoteShells>,
    shown: Shells,
    /// The device's name.
    name: String,
}

#[derive(Default)]
pub(crate) struct State {
    listing: Option<Listing>,
    /// The panes that show a shell of a paired device, with the size last sent.
    panes: Vec<(PaneId, RemoteShells, (u16, u16))>,
    /// The names of the devices whose shells were listed and the hosts of those shells, for
    /// presentation mode: they stay known while their tabs show them in the titles.
    known: Vec<String>,
}

impl State {
    /// What the list's connection told.
    fn apply(&mut self, event: Event) {
        let Some(listing) = &mut self.listing else {
            return;
        };
        let shown = &mut listing.shown;
        match event {
            Event::Connected(rights) => shown.rights = Some(rights),
            Event::Shells(list) => {
                shown.list = list;
                shown.problem = None;
            }
            Event::Refused(refusal) => {
                shown.list.clear();
                shown.problem = Some(refusal_text(refusal).to_owned());
            }
            Event::Failed(error) => {
                shown.list.clear();
                shown.rights = None;
                shown.problem = Some(error.message().to_owned());
                listing.view = None;
            }
        }
    }
}

/// Most names [`State::known`] keeps.
const MAX_KNOWN: usize = 1024;

fn ticks() -> impl iced::futures::Stream<Item = Message> {
    crate::ticker::every(TICK, || Message::RemoteShells(Msg::Tick))
}

/// What a tab of a listed shell is called after: its name, its host, else its number.
fn shell_title(shells: &Shells, id: Option<u64>) -> String {
    let Some(id) = id else {
        return tr("New shell").to_owned();
    };
    match shells.list.iter().find(|shell| shell.id == id) {
        Some(shell) if !shell.name.is_empty() => shell.name.clone(),
        Some(shell) if !shell.host.is_empty() => shell.host.clone(),
        _ => fill(tr("Shell {id}"), &[("id", &id.to_string())]),
    }
}

impl App {
    /// The module `relay` went off: the list of shells and the connections of the tabs that
    /// show a shell of a paired device close (the tabs stay with their last screen).
    pub(crate) fn remote_shells_halt(&mut self) {
        self.remote_shells.listing = None;
        self.remote_shells.panes.clear();
    }

    pub(crate) fn remote_shells_subscription(&self) -> Subscription<Message> {
        if self.relay_on()
            && (self.remote_shells.listing.is_some() || !self.remote_shells.panes.is_empty())
        {
            Subscription::run(ticks)
        } else {
            Subscription::none()
        }
    }

    pub(crate) fn remote_shells_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Tick => self.remote_shells_tick(),
        }
    }

    /// Whether `pane` shows a shell of a paired device (it is kept nowhere and shared with
    /// nobody else).
    pub(crate) fn remote_shells_shows(&self, pane: PaneId) -> bool {
        self.remote_shells.panes.iter().any(|(id, ..)| *id == pane)
    }

    /// The paired devices that are not blocked, for the palette and the host picker (none
    /// while the system policy forbids remote access).
    pub(crate) fn remote_shells_devices(&self) -> Vec<(Fingerprint, String)> {
        if !self.relay_on() || !crate::remote::paths::policy::RemoteRules::current().enabled() {
            return Vec::new();
        }
        self.remote_devices
            .registry()
            .list()
            .into_iter()
            .filter(|device| !device.blocked)
            .map(|device| (device.fingerprint, device.name))
            .collect()
    }

    /// The paired devices as rows of the host picker.
    pub(crate) fn remote_shells_picker_rows(&self) -> Vec<Host> {
        self.remote_shells_devices()
            .into_iter()
            .map(|(fingerprint, name)| Host {
                name,
                user: None,
                source: SourceId::Other {
                    id: format!("{}{fingerprint}", picker::SOURCE_DEVICE),
                    label: tr("Paired device").to_owned(),
                },
                connect: Connect::Ssh,
            })
            .collect()
    }

    /// The paired device a picker row stands for.
    pub(crate) fn remote_shells_picked(&self, row: &Host) -> Option<Fingerprint> {
        let SourceId::Other { id, .. } = &row.source else {
            return None;
        };
        self.remote_shells_devices()
            .into_iter()
            .map(|(fingerprint, _)| fingerprint)
            .find(|fingerprint| *id == format!("{}{fingerprint}", picker::SOURCE_DEVICE))
    }

    /// Connects to `device` and shows its kept shells (`None`: closes the list).
    pub(crate) fn remote_shells_list(&mut self, device: Option<Fingerprint>) {
        if device.is_some() && !self.relay_on() {
            return;
        }
        self.remote_shells.listing = device.map(|device| {
            let name = self
                .remote_shells_devices()
                .into_iter()
                .find(|(fingerprint, _)| *fingerprint == device)
                .map(|(_, name)| name)
                .unwrap_or_default();
            let shown = Shells {
                device,
                rights: None,
                list: Vec::new(),
                problem: None,
            };
            match self.remote_paths.dialer() {
                Some(dialer) => Listing {
                    view: Some(RemoteShells::connect(dialer, device)),
                    shown,
                    name,
                },
                None => Listing {
                    view: None,
                    shown: Shells {
                        problem: Some(
                            tr("Remote access is not running: add a relay or turn on the direct path first.")
                                .to_owned(),
                        ),
                        ..shown
                    },
                    name,
                },
            }
        });
        self.remote_shells_show();
    }

    pub(crate) fn remote_shells_refresh(&mut self) {
        if let Some(view) = self
            .remote_shells
            .listing
            .as_ref()
            .and_then(|listing| listing.view.as_ref())
        {
            view.list();
        }
    }

    /// Opens the listed shell `id` (`None`: a new one) in a new tab; the list's connection
    /// carries it from now on.
    pub(crate) fn remote_shells_open(&mut self, id: Option<u64>) -> Task<Message> {
        let Some(listing) = self.remote_shells.listing.take() else {
            return Task::none();
        };
        self.remote_shells_show();
        let Some(view) = listing.view else {
            return Task::none();
        };
        if self.pane_limit_reached() {
            return Task::none();
        }
        let pane_id = self.next_id;
        let size = crate::grid_size_of(&self.focused().session);
        let made = Session::virtual_pane(
            pane_id,
            size,
            crate::cell_pixels(self.metrics),
            self.tx.clone(),
            self.fx.options.clone(),
        );
        let (mut session, port) = match made {
            Ok(made) => made,
            Err(error) => {
                log::warn!(
                    "a remote shell's pane could not be opened: {}",
                    error.kind()
                );
                return Task::none();
            }
        };
        self.next_id += 1;
        // The shell over there runs programs that wait for the terminal's answers.
        session.answer_queries();
        let mut pane = Pane::new(pane_id, session);
        pane.name = Some(fill(
            tr("{shell} on {device}"),
            &[
                ("shell", &shell_title(&listing.shown, id)),
                ("device", &listing.name),
            ],
        ));
        let panes = crate::pages::Panes::new(pane.id, pane);
        let mut tab = self.new_tab_of(panes);
        tab.shared_view = true;
        self.w.tabs.push(tab);
        self.select_tab(self.w.tabs.len() - 1);
        let cells = (
            u16::try_from(size.columns).unwrap_or(u16::MAX),
            u16::try_from(size.lines).unwrap_or(u16::MAX),
        );
        view.open(id, cells.0, cells.1, port);
        self.remote_shells.panes.push((pane_id, view, cells));
        self.close_settings()
    }

    /// The device names and shell hosts seen here (presentation mode masks them).
    pub(crate) fn remote_shells_known(&self) -> &[String] {
        &self.remote_shells.known
    }

    /// The page shows the list as it stands.
    fn remote_shells_show(&mut self) {
        if let Some(listing) = &self.remote_shells.listing {
            let known = &mut self.remote_shells.known;
            let names = std::iter::once(&listing.name)
                .chain(listing.shown.list.iter().map(|shell| &shell.host))
                .filter(|name| !name.is_empty());
            for name in names {
                if known.len() < MAX_KNOWN && !known.contains(name) {
                    known.push(name.clone());
                }
            }
        }
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.remote_devices.shells = self
                .remote_shells
                .listing
                .as_ref()
                .map(|listing| listing.shown.clone());
        }
    }

    fn remote_shells_tick(&mut self) -> Task<Message> {
        // The settings closed: the list's connection ends with it.
        if self.settings_dialog.is_none() {
            self.remote_shells.listing = None;
        }
        let events = (self.remote_shells.listing.as_ref())
            .and_then(|listing| listing.view.as_ref())
            .map(RemoteShells::events);
        for event in events.into_iter().flatten() {
            self.remote_shells.apply(event);
        }
        self.remote_shells_show();
        // A tab that is gone (closed, its window closed) lets its shell go; the others tell
        // their new size.
        let sizes: HashMap<PaneId, (u16, u16)> = self
            .all_panes()
            .filter(|pane| {
                self.remote_shells
                    .panes
                    .iter()
                    .any(|(id, ..)| *id == pane.id)
            })
            .map(|pane| {
                let size = crate::grid_size_of(&pane.session);
                (
                    pane.id,
                    (
                        u16::try_from(size.columns).unwrap_or(u16::MAX),
                        u16::try_from(size.lines).unwrap_or(u16::MAX),
                    ),
                )
            })
            .collect();
        self.remote_shells.panes.retain_mut(|(id, view, sent)| {
            let Some(&size) = sizes.get(id) else {
                return false;
            };
            // What the connection tells shows in the pane itself.
            drop(view.events());
            if size != *sent {
                view.resize(size.0, size.1);
                *sent = size;
            }
            true
        });
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use patina_link::{Rights, TrustLevel};

    use super::*;
    use crate::palette_entries::Command;
    use crate::remote::devices::access::tests::registry;
    use crate::remote::devices::book::tests::identities;
    use crate::remote::devices::page::Request;
    use crate::remote::paths::outgoing::tests::pair;
    use crate::remote::paths::shells_client::tests::{wait, World};

    fn shown(app: &App) -> Option<Shells> {
        app.settings_dialog
            .as_ref()
            .and_then(|dialog| dialog.remote_devices.shells.clone())
    }

    #[test]
    fn the_host_picker_lists_paired_devices_and_opens_their_shells() {
        let mut app = crate::test_env::app();
        pair(&registry(), app.remote_devices.registry(), TrustLevel::Own);
        let pc_fp = identities()[0].fingerprint();
        let load = |app: &mut App| {
            let _ = app.open_picker(None);
            let id = app.w.picker.as_ref().unwrap().load_id;
            let _ = app.update(Message::Picker(picker::Msg::Loaded(
                id,
                Ok((Vec::new(), Vec::new(), Default::default())),
            )));
        };
        // Forbidden by the policy: no row.
        crate::policy::set_policy_for_test(crate::policy::Policy::denying(&["remote.*"]));
        load(&mut app);
        assert!(app.w.picker.as_ref().unwrap().rows().is_empty());
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
        load(&mut app);
        let picker = app.w.picker.as_ref().unwrap();
        // The device's name is among the loaded hosts, so presentation mode masks it.
        assert_eq!(picker.all_hosts().len(), 1);
        assert_eq!(picker.rows()[0].name, "PC");
        assert!(picker::is_device_row(&picker.rows()[0]));
        let _ = app.update(Message::Picker(picker::Msg::Connect));
        assert!(app.w.picker.is_none());
        assert_eq!(app.w.tabs.len(), 1, "no connection to a host named PC");
        let page = shown(&app).expect("the list on the page");
        assert_eq!(page.device, pc_fp);
    }

    #[test]
    fn presentation_mode_knows_the_device_and_the_hosts_of_its_shells() {
        let mut app = crate::test_env::app();
        let pc_fp = identities()[0].fingerprint();
        let shell = crate::remote::paths::shell_proto::Listed {
            id: 7,
            host: "db-live-3".into(),
            name: "deploy".into(),
            ..Default::default()
        };
        app.remote_shells.listing = Some(Listing {
            view: None,
            shown: Shells {
                device: pc_fp,
                rights: None,
                list: vec![shell],
                problem: None,
            },
            name: "Office PC".into(),
        });
        app.remote_shells_show();
        // Still known once the list is closed: a tab's title may show them.
        app.remote_shells.listing = None;
        let (hosts, _) = app.present_names();
        assert!(hosts.contains(&"db-live-3".to_owned()), "{hosts:?}");
        assert!(hosts.contains(&"Office PC".to_owned()), "{hosts:?}");
        assert!(!hosts.contains(&"deploy".to_owned()));
    }

    #[test]
    fn a_paired_devices_shell_opens_in_a_tab_and_closing_the_tab_detaches_it() {
        let mut app = crate::test_env::app();
        let pc = registry();
        pair(&pc, app.remote_devices.registry(), TrustLevel::Own);
        let pc_fp = identities()[0].fingerprint();
        // The palette offers the device's shells; without remote access the page says why.
        let entries = crate::palette_entries::build(&app.palette_snapshot());
        assert!(entries
            .iter()
            .any(|entry| entry.command == Command::RemoteShells(pc_fp)));
        let _ = app.run_palette_command(Command::RemoteShells(pc_fp));
        let page = shown(&app).expect("the list on the page");
        assert_eq!(page.device, pc_fp);
        assert!(page.problem.is_some_and(|p| p.contains("not running")));
        let _ = app.remote_devices_request(Request::Shells(None));
        assert_eq!(shown(&app), None);
        // Closing the settings closes the list too.
        app.remote_shells_list(Some(pc_fp));
        let _ = app.close_settings();
        let _ = app.remote_shells_tick();
        assert!(app.remote_shells.listing.is_none());
        app.open_settings();

        // Over the paths (this window's registry is the laptop's).
        let world = World::of(pc, app.remote_devices.registry().clone(), Rights::ALL);
        app.remote_shells.listing = Some(Listing {
            view: Some(world.view()),
            shown: Shells {
                device: pc_fp,
                rights: None,
                list: Vec::new(),
                problem: None,
            },
            name: "PC".into(),
        });
        wait("the list", || {
            let _ = app.remote_shells_tick();
            shown(&app).is_some_and(|s| s.rights.is_some() && s.problem.is_none())
        });
        let tabs = app.w.tabs.len();
        let _ = app.remote_devices_request(Request::OpenShell(None));
        assert!(app.settings_dialog.is_none());
        assert_eq!(app.w.tabs.len(), tabs + 1);
        assert!(app.tab().shared_view, "kept nowhere");
        let pane = app.focused().id;
        assert!(app.focused().session.is_virtual());
        assert_eq!(app.focused().name.as_deref(), Some("New shell on PC"));
        assert!(app.remote_shells_shows(pane));
        assert_eq!(app.share_menu_entry(pane), None, "not shared onwards");
        wait("the shell", || world.kept().iter().any(|s| s.attached));
        app.focused().session.write(b"echo re''mote\n".to_vec());
        wait("its output", || {
            app.focused().session.visible_text().contains("remote")
        });
        // Closing the tab lets the shell go; it keeps running on the PC.
        let _ = app.close_tab(app.w.active);
        let _ = app.remote_shells_tick();
        assert!(app.remote_shells.panes.is_empty());
        assert!(!app.remote_shells_shows(pane));
        wait("detached", || {
            let kept = world.kept();
            kept.len() == 1 && !kept[0].attached
        });
        world.daemon.shutdown();
    }
}
