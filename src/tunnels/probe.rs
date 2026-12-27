// SPDX-License-Identifier: GPL-3.0-or-later
//! Checks of the listen port of a tunnel on this computer, without opening a connection: before
//! the start whether the port is free (a socket bound and closed at once), and while it starts
//! whether ssh listens there (read from `/proc/net/tcp` or `/proc/net/tcp6`).

use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener};

use crate::meter::fs::{Fs, MAX_READ};

/// Whether a tunnel can listen on an address of this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortCheck {
    Free,
    /// Another program listens there.
    InUse,
    /// The port needs administrator rights.
    Privileged,
    /// The address is not one of this computer.
    NotLocal,
    /// Something else (the error, printable).
    Other(String),
}

/// Binds `bind:port` and closes it again at once.
pub fn port_free(bind: IpAddr, port: u16) -> PortCheck {
    match TcpListener::bind((bind, port)) {
        Ok(listener) => {
            drop(listener);
            PortCheck::Free
        }
        Err(error) => match error.kind() {
            ErrorKind::AddrInUse => PortCheck::InUse,
            ErrorKind::PermissionDenied => PortCheck::Privileged,
            ErrorKind::AddrNotAvailable => PortCheck::NotLocal,
            _ => PortCheck::Other(crate::hosts::printable_max(&error.to_string(), 200)),
        },
    }
}

/// Whether something listens on `bind:port` (or on the port of every address), from the kernel's
/// socket table; `None` when the table cannot be read.
pub fn listening(fs: &dyn Fs, bind: IpAddr, port: u16) -> Option<bool> {
    let path = match bind {
        IpAddr::V4(_) => "/proc/net/tcp",
        IpAddr::V6(_) => "/proc/net/tcp6",
    };
    fs.read(path, MAX_READ)
        .map(|table| listening_in(&table, bind, port))
}

/// Whether the socket table `table` (the text of `/proc/net/tcp` or `/proc/net/tcp6`) has a
/// listening socket (state `0A`) on `port` of `bind` or of every address.
pub fn listening_in(table: &str, bind: IpAddr, port: u16) -> bool {
    table.lines().skip(1).any(|row| {
        let mut fields = row.split_whitespace();
        let (Some(_slot), Some(local), Some(_remote), Some(state)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return false;
        };
        let Some((address, hex_port)) = local.split_once(':') else {
            return false;
        };
        state == "0A"
            && u16::from_str_radix(hex_port, 16) == Ok(port)
            && parse_address(address)
                .is_some_and(|address| address == bind || address.is_unspecified())
    })
}

/// An address as the socket table writes it: the bytes in memory order, as 32-bit words in hex.
fn parse_address(hex: &str) -> Option<IpAddr> {
    let word = |part: &str| u32::from_str_radix(part, 16).ok().map(u32::to_ne_bytes);
    match hex.len() {
        8 => Some(IpAddr::V4(Ipv4Addr::from(word(hex)?))),
        32 => {
            let mut bytes = [0u8; 16];
            for (index, chunk) in bytes.chunks_mut(4).enumerate() {
                chunk.copy_from_slice(&word(hex.get(index * 8..index * 8 + 8)?)?);
            }
            Some(IpAddr::V6(Ipv6Addr::from(bytes)))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TCP: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
   0: 0100007F:1538 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 1 1 0000000000000000 100 0 0 10 0\n\
   1: 00000000:0438 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 2 1 0000000000000000 100 0 0 10 0\n\
   2: 0100007F:1F90 0100007F:D431 01 00000000:00000000 00:00000000 00000000  1000        0 3 1 0000000000000000 20 4 30 10 -1\n";

    const TCP6: &str = "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
   0: 00000000000000000000000001000000:0CEA 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 1 1 0000000000000000 100 0 0 10 0\n";

    fn v4(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn listening_sockets_are_read_from_the_table() {
        let local = v4("127.0.0.1");
        // 0x1538 = 5432 on 127.0.0.1.
        assert!(listening_in(TCP, local, 5432));
        assert!(!listening_in(TCP, v4("127.0.0.2"), 5432));
        // 0x0438 = 1080 on every address.
        assert!(listening_in(TCP, local, 1080));
        assert!(listening_in(TCP, v4("10.0.0.1"), 1080));
        // 0x1F90 = 8080 is a connection, not a listener.
        assert!(!listening_in(TCP, local, 8080));
        assert!(!listening_in(TCP, local, 22));
        // 0x0CEA = 3306 on ::1 (in memory order, as the kernel writes it).
        if cfg!(target_endian = "little") {
            assert!(listening_in(TCP6, "::1".parse().unwrap(), 3306));
            assert!(!listening_in(TCP6, "::2".parse().unwrap(), 3306));
        }
        for broken in [
            "",
            "header only\n",
            "h\n 0: zz:1538 0 0A\n",
            "h\n 0: 0100007F 0 0A\n",
        ] {
            assert!(!listening_in(broken, local, 5432), "{broken:?}");
        }
    }

    #[test]
    fn the_table_is_read_through_the_file_system() {
        let mut fs = crate::meter::fs::FakeFs::default();
        assert_eq!(listening(&fs, v4("127.0.0.1"), 5432), None);
        fs.files.insert("/proc/net/tcp".into(), TCP.into());
        assert_eq!(listening(&fs, v4("127.0.0.1"), 5432), Some(true));
        assert_eq!(listening(&fs, v4("127.0.0.1"), 5433), Some(false));
        assert_eq!(listening(&fs, "::1".parse().unwrap(), 5432), None);
    }

    #[test]
    fn a_port_in_use_is_found_and_a_free_one_too() {
        let held = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = held.local_addr().unwrap().port();
        assert_eq!(port_free(v4("127.0.0.1"), port), PortCheck::InUse);
        drop(held);
        // A port just freed can go to a socket of another test at once: try a few fresh ones.
        let free = (0..20).any(|_| {
            let port = TcpListener::bind("127.0.0.1:0")
                .and_then(|probe| probe.local_addr())
                .unwrap()
                .port();
            port_free(v4("127.0.0.1"), port) == PortCheck::Free
        });
        assert!(free, "a freed port is reported free");
        // TEST-NET-3 is never an address of this computer.
        assert_eq!(port_free(v4("203.0.113.7"), port), PortCheck::NotLocal);
    }
}
