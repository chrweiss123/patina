// SPDX-License-Identifier: GPL-3.0-or-later
//! Serial consoles in panes (see `serial.rs` for the profiles, `serial_port.rs` for the device).
//!
//! A serial console is a pane with a `Launch` whose connection is `Connect::Serial` and whose
//! "host" names it: either a host whose entry in the host lists names a profile
//! (`[[connection]] type = "serial", serial = "…"`), or the profile itself. It starts like a
//! host pane (`App::open_hosts`), comes back disconnected after a restart, and connects (and
//! reconnects) through `App::connect_pane`, which asks this module for the session instead of
//! starting a program. The pane's session has no process (`Session::virtual_pane`); the device
//! is read and written by the bridge thread of `serial_port.rs`. It is never held by the
//! session service: a serial console ends with its window.

use std::path::Path;

use crate::connection::Launch;
use crate::hosts::lists::{self, Connections};
use crate::hosts::Connect;
use crate::i18n::{fill, tr};
use crate::serial::{self, Profile};
use crate::session::{GridSize, PaneId, Session};
use crate::{serial_port, App};

/// The profile a serial pane for `host` uses: the one its host-list entry names, else the one
/// called `host`.
pub(crate) fn resolve(
    host: &str,
    profiles: &[Profile],
    connections: &Connections,
) -> Result<Profile, String> {
    let named = connections
        .get(host)
        .filter(|entry| entry.connect() == Some(Connect::Serial))
        .and_then(|entry| entry.serial.as_deref())
        .unwrap_or(host);
    serial::find(profiles, named).cloned().ok_or_else(|| {
        fill(
            tr("There is no serial console “{name}” (Settings → Hosts & Broadcast → Serial consoles)."),
            &[("name", &crate::hosts::printable(named))],
        )
    })
}

/// The profiles and host-list connections as stored (none when a file cannot be read: the
/// error then is that the profile is missing).
fn stored() -> (Vec<Profile>, Connections) {
    #[cfg(test)]
    if let Some(files) = tests::FILES.with(|files| files.borrow().clone()) {
        return files;
    }
    let profiles = serial::default_path()
        .and_then(|path| serial::load(&path).ok())
        .map(|parsed| parsed.profiles)
        .unwrap_or_default();
    let connections = crate::inventory_lists::default_path()
        .and_then(|path| crate::inventory_lists::load_file(&path).ok())
        .map(|file| Connections::new(&file.connections))
        .unwrap_or_default();
    (profiles, connections)
}

impl App {
    /// The session of a serial console pane (`Some` only for `Connect::Serial`): the device
    /// opened and bridged, or why it could not be (a text for the notice, with the permission
    /// hint where it applies).
    pub(crate) fn serial_session(
        &self,
        id: PaneId,
        launch: &Launch,
        size: GridSize,
    ) -> Option<Result<Session, String>> {
        (launch.connect == Connect::Serial).then(|| self.serial_start(id, &launch.host, size))
    }

    fn serial_start(&self, id: PaneId, host: &str, size: GridSize) -> Result<Session, String> {
        let (profiles, connections) = stored();
        let profile = resolve(host, &profiles, &connections)?;
        if let Some(problem) = profile.problem() {
            return Err(tr(problem).to_owned());
        }
        let device = profile.device.clone();
        #[cfg(test)]
        let device = tests::DEVICE
            .with(|path| path.borrow().clone())
            .unwrap_or(device);
        let file =
            serial_port::open(Path::new(&device), &profile).map_err(|err| err.message(&device))?;
        let (session, port) = Session::virtual_pane(
            id,
            size,
            crate::cell_pixels(self.metrics),
            self.tx.clone(),
            self.fx.options.clone(),
        )
        .map_err(|err| crate::hosts::printable(&err.to_string()))?;
        serial_port::bridge(file, port, profile.device.clone())
            .map_err(|err| crate::hosts::printable(&err.to_string()))?;
        Ok(session)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::hosts::lists::HostConnection;

    thread_local! {
        /// Profiles and connections a test stands in for the files.
        pub(crate) static FILES: RefCell<Option<(Vec<Profile>, Connections)>> =
            const { RefCell::new(None) };
        /// The device a test opens instead of the profile's (a pseudo terminal).
        pub(crate) static DEVICE: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    fn profile(name: &str) -> Profile {
        Profile {
            name: name.to_owned(),
            device: "/dev/ttyUSB0".to_owned(),
            ..Profile::default()
        }
    }

    fn pty_pair() -> (std::fs::File, String) {
        let (master, path) = crate::serial_port::tests::pty_pair();
        (master, path.display().to_string())
    }

    fn serial_host(name: &str) -> crate::hosts::Host {
        crate::hosts::Host {
            name: name.to_owned(),
            user: None,
            source: serial::source_id(),
            connect: Connect::Serial,
        }
    }

    fn wait(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !done() {
            assert!(std::time::Instant::now() < deadline, "{what}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[test]
    fn a_serial_console_connects_echoes_ends_and_reconnects() {
        use std::io::{Read, Write};
        let (mut master, slave) = pty_pair();
        FILES.with(|files| {
            *files.borrow_mut() = Some((vec![profile("usb0")], Connections::default()))
        });
        DEVICE.with(|device| *device.borrow_mut() = Some(slave));
        let mut app = crate::test_env::app();
        let before = app.focused().id;
        let _ = app.open_hosts(String::new(), vec![serial_host("usb0")], None);
        let id = app.focused().id;
        assert_ne!(id, before);
        // The pane connects after the message (as a picked host does).
        let _ = app.sharing_flush();
        let pane = app.pane_by_id(id).unwrap();
        assert!(pane.status.is_running(), "{:?}", app.notices);
        assert!(
            pane.session.is_virtual(),
            "no process: Patina opened the device"
        );
        // The device's output shows; typed input reaches the device.
        master.write_all(b"Router> ").unwrap();
        wait("output shown", || {
            app.pane_by_id(id)
                .unwrap()
                .session
                .visible_text()
                .contains("Router>")
        });
        app.pane_by_id(id)
            .unwrap()
            .session
            .write(b"show ver\r".to_vec());
        let mut got = Vec::new();
        let mut buffer = [0u8; 64];
        while !got.ends_with(b"show ver\r") {
            let count = master.read(&mut buffer).unwrap();
            got.extend_from_slice(&buffer[..count]);
        }
        // A lost network says nothing about a serial line: no warning, no Reconnect offered
        // (which would find the device still claimed by this pane).
        let net = |online| crate::netwatch::NetState {
            online,
            vpns: Default::default(),
        };
        let _ = app.net_probed(net(true));
        let _ = app.net_probed(net(false));
        assert!(app.pane_by_id(id).unwrap().net_warning.is_none());
        // Unplugged: the session ends with a line saying so; the pane stays with Reconnect.
        drop(master);
        wait("session ended", || {
            app.pane_by_id(id).unwrap().session.exit().is_some()
        });
        let code = app.pane_by_id(id).unwrap().session.exit().unwrap();
        let _ = app.update(crate::Message::Term(id, crate::TermEvent::Exit(code)));
        let pane = app.pane_by_id(id).unwrap();
        assert!(matches!(
            pane.status,
            crate::connection::Status::Ended { .. }
        ));
        assert!(pane.session.visible_text().contains("disconnected"));
        // Reconnect opens the device again (a new far end).
        let (_master, slave) = pty_pair();
        DEVICE.with(|device| *device.borrow_mut() = Some(slave));
        let _ = app.connect_pane(id);
        assert!(
            app.pane_by_id(id).unwrap().status.is_running(),
            "{:?}",
            app.notices
        );
        // Serial consoles never go into the host history.
        assert_eq!(
            app.pane_by_id(id).unwrap().launch.as_ref().unwrap().connect,
            Connect::Serial
        );
    }

    #[test]
    fn a_missing_device_or_profile_is_a_notice_and_the_pane_waits() {
        FILES.with(|files| {
            *files.borrow_mut() = Some((vec![profile("usb0")], Connections::default()))
        });
        DEVICE.with(|device| *device.borrow_mut() = Some("/dev/ttyPatinaNoSuchDevice".to_owned()));
        let mut app = crate::test_env::app();
        let _ = app.open_hosts(String::new(), vec![serial_host("usb0")], None);
        let id = app.focused().id;
        let _ = app.sharing_flush();
        assert_eq!(
            app.pane_by_id(id).unwrap().status,
            crate::connection::Status::Disconnected
        );
        assert!(
            app.notices
                .iter()
                .any(|notice| notice.contains("is the adapter plugged in")),
            "{:?}",
            app.notices
        );
        let _ = app.open_hosts(String::new(), vec![serial_host("nope")], None);
        let _ = app.sharing_flush();
        assert!(
            app.notices.iter().any(|notice| notice.contains("“nope”")),
            "{:?}",
            app.notices
        );
    }

    #[test]
    fn a_host_names_its_profile_or_is_one() {
        let profiles = [profile("usb0"), profile("sw01")];
        let connections = Connections::new(&[
            HostConnection::new("console-a", Connect::Serial, Some("usb0")),
            HostConnection::new("sw01", Connect::Telnet(23), None),
        ]);
        assert_eq!(
            resolve("console-a", &profiles, &connections).unwrap().name,
            "usb0"
        );
        assert_eq!(
            resolve("USB0", &profiles, &connections).unwrap().name,
            "usb0"
        );
        // An entry of another type names no profile: the one called like the host counts.
        assert_eq!(
            resolve("sw01", &profiles, &connections).unwrap().name,
            "sw01"
        );
        let missing = resolve("nope", &profiles, &connections).unwrap_err();
        assert!(missing.contains("nope"), "{missing}");
    }
}
