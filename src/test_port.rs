// SPDX-License-Identifier: GPL-3.0-or-later
//! A loopback TCP port that refuses connections and that no other test can take.
//!
//! Binding a listener and dropping it frees the port: a parallel test (or another nextest
//! process) binding port 0 can get the same number and then accepts the "refused" connection.
//! A socket that is bound but never listens keeps the port reserved, and connecting to it is
//! refused.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

/// A reserved, refusing port on 127.0.0.1; the reservation ends when this is dropped.
pub struct Refusing {
    _socket: OwnedFd,
    pub port: u16,
}

impl Refusing {
    pub fn new() -> Self {
        // SAFETY: plain libc calls on a descriptor this function owns; every failure panics.
        unsafe {
            let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
            assert!(fd >= 0, "socket: {}", std::io::Error::last_os_error());
            let socket = OwnedFd::from_raw_fd(fd);
            let mut address: libc::sockaddr_in = std::mem::zeroed();
            address.sin_family = libc::AF_INET as libc::sa_family_t;
            address.sin_addr.s_addr = u32::from(Ipv4Addr::LOCALHOST).to_be();
            let size = std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
            let bound = libc::bind(socket.as_raw_fd(), std::ptr::addr_of!(address).cast(), size);
            assert_eq!(bound, 0, "bind: {}", std::io::Error::last_os_error());
            let mut size = size;
            let named = libc::getsockname(
                socket.as_raw_fd(),
                std::ptr::addr_of_mut!(address).cast(),
                &mut size,
            );
            assert_eq!(named, 0, "getsockname: {}", std::io::Error::last_os_error());
            let port =
                SocketAddrV4::new(Ipv4Addr::LOCALHOST, u16::from_be(address.sin_port)).port();
            Self {
                _socket: socket,
                port,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::ErrorKind;
    use std::net::TcpStream;
    use std::time::Duration;

    #[test]
    fn the_port_refuses_and_stays_taken() {
        let refusing = Refusing::new();
        let address = (Ipv4Addr::LOCALHOST, refusing.port).into();
        let error = TcpStream::connect_timeout(&address, Duration::from_secs(5)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ConnectionRefused);
        assert!(std::net::TcpListener::bind(address).is_err());
    }
}
