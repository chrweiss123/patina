// SPDX-License-Identifier: GPL-3.0-or-later
//! The start helper of a VPN pane: `patina --vpn-shell <fd> <setup> -- <shell> <args>…`.
//!
//! Patina starts it in the pane's terminal instead of the shell. Still single-threaded, it
//! moves into a new user, network and mount namespace (`unshare`, no root: the user namespace
//! gives it the network rights inside its own namespaces only), maps the user to itself,
//! creates the tunnel device `wg0`, gives it the profile's addresses and MTU, routes only the
//! profile's networks into it, puts a `resolv.conf` with the profile's DNS in place for its own
//! mount namespace, and sends the device to Patina over the socket `<fd>`. Then it becomes the
//! shell (whose `exec` drops the rights again). Nothing outside the namespaces changes; the
//! real `/etc` is never written.
//!
//! The namespace has only `lo` and `wg0`: no route leads anywhere else, so when the tunnel is
//! down (or Patina has gone, which removes the device), nothing goes out.
//!
//! When a step fails the shell is not started: the helper reports the reason to Patina and in
//! the terminal and waits for Enter.

use std::ffi::{CString, OsString};
use std::io::{self, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::Cidr;
use crate::i18n::tr;

/// The first argument that makes Patina the helper.
pub const ARG: &str = "--vpn-shell";
/// The name of the tunnel device inside the namespace.
pub const DEVICE: &str = "wg0";
/// The MTU without one in the profile (as wg-quick uses on a 1500 link).
pub const DEFAULT_MTU: u16 = 1420;
/// How long Patina waits for the helper's report.
pub const REPORT_TIMEOUT: Duration = Duration::from_secs(10);

/// What the helper sets up inside the namespace: everything but the keys and endpoints, which
/// stay in Patina.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Setup {
    pub addresses: Vec<Cidr>,
    pub routes: Vec<Cidr>,
    pub mtu: u16,
    pub dns: Vec<IpAddr>,
    pub search: Vec<String>,
}

impl Setup {
    pub fn of(profile: &super::Profile) -> Setup {
        Setup {
            addresses: profile.addresses.clone(),
            routes: profile.routes(),
            mtu: profile.mtu.unwrap_or(DEFAULT_MTU),
            dns: profile.dns.clone(),
            search: profile.search.clone(),
        }
    }

    /// The one argument the helper gets: `a=…;r=…;m=…;d=…;s=…`, lists separated by commas.
    pub fn to_arg(&self) -> String {
        let join = |items: Vec<String>| items.join(",");
        format!(
            "a={};r={};m={};d={};s={}",
            join(self.addresses.iter().map(Cidr::to_string).collect()),
            join(self.routes.iter().map(Cidr::to_string).collect()),
            self.mtu,
            join(self.dns.iter().map(IpAddr::to_string).collect()),
            self.search.join(","),
        )
    }

    /// Reads [`Setup::to_arg`]; strict, `None` for anything else.
    pub fn from_arg(arg: &str) -> Option<Setup> {
        let mut parts = arg.split(';');
        let mut field = |name: &str| -> Option<Vec<&str>> {
            let value = parts.next()?.strip_prefix(name)?.strip_prefix('=')?;
            Some(if value.is_empty() {
                Vec::new()
            } else {
                value.split(',').collect()
            })
        };
        let addresses = field("a")?
            .into_iter()
            .map(Cidr::parse)
            .collect::<Option<Vec<_>>>()?;
        let routes = field("r")?
            .into_iter()
            .map(Cidr::parse)
            .collect::<Option<Vec<_>>>()?;
        let mtu = match field("m")?.as_slice() {
            [mtu] => mtu
                .parse::<u16>()
                .ok()
                .filter(|m| (576..=9000).contains(m))?,
            _ => return None,
        };
        let dns = field("d")?
            .into_iter()
            .map(|d| d.parse().ok())
            .collect::<Option<Vec<_>>>()?;
        let search: Vec<String> = field("s")?.into_iter().map(str::to_owned).collect();
        if !search.iter().all(|s| super::conf::domain_ok(s))
            || [addresses.len(), routes.len(), dns.len(), search.len()]
                .iter()
                .any(|n| *n > super::MAX_LIST * super::MAX_PEERS)
            || parts.next().is_some()
        {
            return None;
        }
        Some(Setup {
            addresses,
            routes,
            mtu,
            dns,
            search,
        })
    }

    /// The `resolv.conf` of the namespace. Without DNS servers it names none: the resolver
    /// then asks 127.0.0.1 inside the namespace, where nobody answers (nothing leaks).
    pub fn resolv_conf(&self) -> String {
        let mut out =
            String::from("# Written by Patina for a VPN pane (only inside its namespace).\n");
        for server in &self.dns {
            out.push_str(&format!("nameserver {server}\n"));
        }
        if !self.search.is_empty() {
            out.push_str(&format!("search {}\n", self.search.join(" ")));
        }
        out
    }
}

/// Why the namespace could not be set up (the shell does not start).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The kernel or the system refuses user namespaces for normal users.
    NoUserNamespaces,
    /// The same, with Ubuntu's AppArmor restriction switched on.
    AppArmor,
    /// The user and group could not be mapped into the namespace.
    Maps,
    /// `/dev/net/tun` is missing.
    NoTun,
    /// The tunnel device could not be created or set up.
    Device,
    /// An address could not be set on the device.
    Address,
    /// A route could not be set.
    Route,
    /// The helper got arguments it does not understand (a Patina of another version?).
    Arguments,
    /// The helper did not answer in time, or its socket broke.
    NoReport,
}

impl Failure {
    pub fn id(self) -> &'static str {
        match self {
            Failure::NoUserNamespaces => "userns",
            Failure::AppArmor => "apparmor",
            Failure::Maps => "maps",
            Failure::NoTun => "notun",
            Failure::Device => "device",
            Failure::Address => "address",
            Failure::Route => "route",
            Failure::Arguments => "arguments",
            Failure::NoReport => "noreport",
        }
    }

    fn from_id(id: &str) -> Failure {
        [
            Failure::NoUserNamespaces,
            Failure::AppArmor,
            Failure::Maps,
            Failure::NoTun,
            Failure::Device,
            Failure::Address,
            Failure::Route,
            Failure::Arguments,
        ]
        .into_iter()
        .find(|failure| failure.id() == id)
        .unwrap_or(Failure::NoReport)
    }

    /// The reason for the user (translated).
    pub fn message(self) -> &'static str {
        match self {
            Failure::NoUserNamespaces => tr("This system does not allow user namespaces for normal users (kernel.unprivileged_userns_clone or user.max_user_namespaces)."),
            Failure::AppArmor => tr("AppArmor does not allow Patina to use user namespaces (kernel.apparmor_restrict_unprivileged_userns); the Patina package installs a profile for /usr/bin/patina that allows it."),
            Failure::Maps => tr("The user could not be mapped into the VPN namespace."),
            Failure::NoTun => tr("The kernel offers no TUN devices (/dev/net/tun is missing)."),
            Failure::Device => tr("The tunnel device could not be created."),
            Failure::Address => tr("An address of the profile could not be set on the tunnel device."),
            Failure::Route => tr("A route of the profile could not be set."),
            Failure::Arguments => tr("The VPN helper got arguments it does not understand."),
            Failure::NoReport => tr("The VPN helper did not report back."),
        }
    }
}

/// Things that did not work but do not stop the shell (nothing leaks through them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Warning {
    /// The profile's DNS could not be put in place (names are then not resolved).
    Dns,
}

impl Warning {
    pub fn message(self) -> &'static str {
        match self {
            Warning::Dns => tr("The profile's DNS servers could not be set; host names are not resolved in this pane."),
        }
    }
}

/// The prerequisites Patina can see before it starts a helper: `Err` with the reason when a
/// VPN pane cannot work on this system.
pub fn check_system() -> Result<(), Failure> {
    let read = |path: &str| {
        std::fs::read_to_string(path)
            .ok()
            .map(|s| s.trim().to_owned())
    };
    if read("/proc/sys/kernel/unprivileged_userns_clone").as_deref() == Some("0")
        || read("/proc/sys/user/max_user_namespaces").as_deref() == Some("0")
    {
        return Err(Failure::NoUserNamespaces);
    }
    if !Path::new("/dev/net/tun").exists() {
        return Err(Failure::NoTun);
    }
    Ok(())
}

/// Whether Ubuntu's AppArmor restriction of user namespaces is on.
fn apparmor_restricts() -> bool {
    std::fs::read_to_string("/proc/sys/kernel/apparmor_restrict_unprivileged_userns")
        .is_ok_and(|value| value.trim() == "1")
}

/// The helper process: `Some(exit code)` when `args` start with [`ARG`] (it only returns when
/// the setup failed), `None` otherwise.
pub fn run_from_args(mut args: impl Iterator<Item = OsString>) -> Option<i32> {
    if args.next()? != ARG {
        return None;
    }
    let fd = args
        .next()
        .and_then(|fd| fd.to_str()?.parse::<RawFd>().ok())
        .filter(|fd| *fd > 2);
    // SAFETY: Patina passes the descriptor of the socket for this helper; it is owned from here.
    let socket = fd.map(|fd| unsafe { OwnedFd::from_raw_fd(fd) });
    let setup = args.next().and_then(|arg| Setup::from_arg(arg.to_str()?));
    let separator = args.next();
    let program = args.next();
    let rest: Vec<OsString> = args.collect();
    let (Some(socket), Some(setup), Some(program)) = (
        socket,
        setup,
        program.filter(|_| separator.as_deref() == Some("--".as_ref())),
    ) else {
        return Some(fail(None, Failure::Arguments));
    };
    // The socket must not reach the shell.
    // SAFETY: plain fcntl on a descriptor this process owns.
    unsafe { libc::fcntl(socket.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
    match enter(&setup) {
        Ok((device, warnings)) => {
            let mut report = String::from("ok");
            for warning in &warnings {
                report.push_str(match warning {
                    Warning::Dns => " dns",
                });
            }
            if send_with_fd(&socket, report.as_bytes(), Some(device.as_raw_fd())).is_err() {
                return Some(fail(None, Failure::NoReport));
            }
            drop(device);
            drop(socket);
            // `exec` only returns on an error.
            let error = std::os::unix::process::CommandExt::exec(
                std::process::Command::new(&program).args(&rest),
            );
            let _ = writeln!(io::stderr(), "patina: {error}");
            Some(127)
        }
        Err(failure) => Some(fail(Some(&socket), failure)),
    }
}

/// Reports `failure` to Patina and in the terminal, waits for Enter and gives the exit code.
fn fail(socket: Option<&OwnedFd>, failure: Failure) -> i32 {
    if let Some(socket) = socket {
        let _ = send_with_fd(socket, format!("err {}", failure.id()).as_bytes(), None);
    }
    let _ = writeln!(
        io::stdout(),
        "\r\n\x1b[1;31m{}\x1b[0m\r\n{}\r\n\r\n{}",
        tr("The VPN for this pane could not be started; no shell was started."),
        failure.message(),
        tr("Press Enter to close.")
    );
    let _ = io::stdout().flush();
    let mut line = String::new();
    let _ = io::stdin().read_line(&mut line);
    1
}

/// Sets up the namespaces (see the module documentation) and returns the tunnel device. The
/// calling process must be single-threaded (a condition of `unshare` for user namespaces).
pub fn enter(setup: &Setup) -> Result<(OwnedFd, Vec<Warning>), Failure> {
    // SAFETY: getuid/getgid cannot fail; read before the user namespace changes them.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    // Before the mount namespace hides anything: where the real resolv.conf is.
    let resolv_target = resolv_target();
    // SAFETY: plain system call without pointers.
    if unsafe { libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNET | libc::CLONE_NEWNS) } != 0 {
        return Err(if apparmor_restricts() {
            Failure::AppArmor
        } else {
            Failure::NoUserNamespaces
        });
    }
    // The same user and group inside, so files keep their owner; `setgroups` must be denied
    // before an unprivileged process may write the group map.
    let write = |path: &str, text: String| std::fs::write(path, text).map_err(|_| Failure::Maps);
    write("/proc/self/setgroups", "deny".into())?;
    write("/proc/self/uid_map", format!("{uid} {uid} 1"))?;
    write("/proc/self/gid_map", format!("{gid} {gid} 1"))?;
    let mut warnings = Vec::new();
    if setup_dns(setup, resolv_target).is_err() {
        warnings.push(Warning::Dns);
    }
    let control = Socket::new(libc::AF_INET).map_err(|_| Failure::Device)?;
    control
        .set_flags("lo", libc::IFF_UP as libc::c_short)
        .map_err(|_| Failure::Device)?;
    let device = open_tun()?;
    control
        .set_mtu(DEVICE, setup.mtu)
        .map_err(|_| Failure::Device)?;
    let v6 = Socket::new(libc::AF_INET6).ok();
    let mut v4_count = 0;
    for address in &setup.addresses {
        match address.addr {
            IpAddr::V4(ip) => {
                // The first IPv4 address on the device, the others as aliases (`wg0:1` …).
                let label = if v4_count == 0 {
                    DEVICE.to_owned()
                } else {
                    format!("{DEVICE}:{v4_count}")
                };
                v4_count += 1;
                control
                    .set_v4_address(&label, ip, address.prefix)
                    .map_err(|_| Failure::Address)?;
            }
            IpAddr::V6(_) => {}
        }
    }
    control
        .set_flags(DEVICE, (libc::IFF_UP | libc::IFF_RUNNING) as libc::c_short)
        .map_err(|_| Failure::Device)?;
    let index = control.index(DEVICE).map_err(|_| Failure::Device)?;
    for address in &setup.addresses {
        if let IpAddr::V6(ip) = address.addr {
            let socket = v6.as_ref().ok_or(Failure::Address)?;
            socket
                .set_v6_address(index, ip, address.prefix)
                .map_err(|_| Failure::Address)?;
        }
    }
    for route in &setup.routes {
        let added = match route.addr {
            IpAddr::V4(net) => control.add_v4_route(net, route.prefix),
            IpAddr::V6(net) => match v6.as_ref() {
                Some(socket) => socket.add_v6_route(index, net, route.prefix),
                None => Err(io::Error::from_raw_os_error(libc::EAFNOSUPPORT)),
            },
        };
        match added {
            // The route of an address's own network is there already.
            Err(error) if error.raw_os_error() == Some(libc::EEXIST) => {}
            Err(_) => return Err(Failure::Route),
            Ok(()) => {}
        }
    }
    Ok((device, warnings))
}

/// The file `/etc/resolv.conf` stands for (it is often a link), before anything is hidden.
fn resolv_target() -> Option<PathBuf> {
    let link = Path::new("/etc/resolv.conf");
    std::fs::canonicalize(link).ok().or_else(|| {
        // A link to a file that is not there (yet): where it points.
        let target = std::fs::read_link(link).ok()?;
        Some(if target.is_absolute() {
            target
        } else {
            Path::new("/etc").join(target)
        })
    })
}

/// Folders of local resolver services: hidden in the namespace (an empty folder in their
/// place), so no lookup reaches a resolver outside the tunnel through a socket file.
const RESOLVER_SOCKETS: [&str; 4] = [
    "/run/systemd/resolve",
    "/run/nscd",
    "/var/run/nscd",
    "/run/avahi-daemon",
];

/// Puts the namespace's `resolv.conf` in place, only inside the new mount namespace.
fn setup_dns(setup: &Setup, target: Option<PathBuf>) -> io::Result<()> {
    // Nothing of this may reach the mounts outside.
    mount(None, Path::new("/"), None, libc::MS_REC | libc::MS_PRIVATE)?;
    let mut hidden = Vec::new();
    for dir in RESOLVER_SOCKETS {
        let dir = Path::new(dir);
        if let Ok(real) = std::fs::canonicalize(dir) {
            if real.is_dir() && !hidden.contains(&real) {
                mount(
                    Some(b"tmpfs"),
                    &real,
                    Some("tmpfs"),
                    libc::MS_NOSUID | libc::MS_NODEV,
                )?;
                hidden.push(real);
            }
        }
    }
    let target = target.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
    let text = setup.resolv_conf();
    if hidden.iter().any(|dir| target.starts_with(dir)) {
        // The file was in a hidden folder (systemd-resolved's stub): write it into the new one.
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        return std::fs::write(&target, text);
    }
    // A file of our own, mounted over the real one, then removed (the mount keeps it).
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute() && dir.is_dir())
        .unwrap_or_else(std::env::temp_dir);
    let own = dir.join(format!("patina-vpn-resolv-{}", std::process::id()));
    let written = (|| {
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&own)?;
        file.write_all(text.as_bytes())?;
        mount(
            Some(own.as_os_str().as_bytes()),
            &target,
            None,
            libc::MS_BIND,
        )
    })();
    let _ = std::fs::remove_file(&own);
    written
}

fn mount(
    source: Option<&[u8]>,
    target: &Path,
    kind: Option<&str>,
    flags: libc::c_ulong,
) -> io::Result<()> {
    let c = |bytes: &[u8]| {
        CString::new(bytes).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
    };
    let source = source.map(c).transpose()?;
    let target = c(target.as_os_str().as_bytes())?;
    let kind = kind.map(|k| c(k.as_bytes())).transpose()?;
    let ptr = |s: &Option<CString>| s.as_ref().map_or(std::ptr::null(), |s| s.as_ptr());
    // SAFETY: the strings live for the call; null pointers are allowed for source and type.
    let result = unsafe {
        libc::mount(
            ptr(&source),
            target.as_ptr(),
            ptr(&kind),
            flags,
            std::ptr::null(),
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Opens `/dev/net/tun` and creates the device [`DEVICE`] (IP packets without extra header).
fn open_tun() -> Result<OwnedFd, Failure> {
    let path = c"/dev/net/tun";
    // SAFETY: a valid NUL-terminated path.
    let fd = unsafe { libc::open(path.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(match io::Error::last_os_error().raw_os_error() {
            Some(libc::ENOENT | libc::ENODEV | libc::ENXIO) => Failure::NoTun,
            _ => Failure::Device,
        });
    }
    // SAFETY: `fd` was just opened and is owned from here.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut request = IfReq::named(DEVICE);
    request.data[..2]
        .copy_from_slice(&((libc::IFF_TUN | libc::IFF_NO_PI) as libc::c_short).to_ne_bytes());
    // SAFETY: `request` is a valid `ifreq` that lives for the call.
    if unsafe { libc::ioctl(fd.as_raw_fd(), libc::TUNSETIFF, &mut request) } != 0 {
        return Err(Failure::Device);
    }
    Ok(fd)
}

/// `struct ifreq`: the name, then a union of 24 bytes (flags, MTU, an address …).
#[repr(C)]
struct IfReq {
    name: [u8; libc::IFNAMSIZ],
    data: [u8; 24],
}

impl IfReq {
    fn named(name: &str) -> IfReq {
        let mut request = IfReq {
            name: [0; libc::IFNAMSIZ],
            data: [0; 24],
        };
        let bytes = name.as_bytes();
        let len = bytes.len().min(libc::IFNAMSIZ - 1);
        request.name[..len].copy_from_slice(&bytes[..len]);
        request
    }

    fn with_v4(name: &str, ip: Ipv4Addr) -> IfReq {
        let mut request = IfReq::named(name);
        let addr = sockaddr_v4(ip);
        // SAFETY: `sockaddr_in` is 16 plain bytes, which fit into the 24 of the union.
        let bytes: [u8; 16] = unsafe { std::mem::transmute(addr) };
        request.data[..16].copy_from_slice(&bytes);
        request
    }
}

fn sockaddr_v4(ip: Ipv4Addr) -> libc::sockaddr_in {
    libc::sockaddr_in {
        sin_family: libc::AF_INET as libc::sa_family_t,
        sin_port: 0,
        sin_addr: libc::in_addr {
            s_addr: u32::from_ne_bytes(ip.octets()),
        },
        sin_zero: [0; 8],
    }
}

fn sockaddr_of(addr: libc::sockaddr_in) -> libc::sockaddr {
    // SAFETY: both are 16 plain bytes; this is how the kernel reads a `sockaddr`.
    unsafe { std::mem::transmute(addr) }
}

/// The netmask of an IPv4 prefix length.
fn v4_mask(prefix: u8) -> Ipv4Addr {
    Ipv4Addr::from(u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0))
}

/// `struct rtentry` of `<linux/route.h>` (the IPv4 routing ioctl).
#[repr(C)]
struct RtEntry {
    rt_pad1: libc::c_ulong,
    rt_dst: libc::sockaddr,
    rt_gateway: libc::sockaddr,
    rt_genmask: libc::sockaddr,
    rt_flags: libc::c_ushort,
    rt_pad2: libc::c_short,
    rt_pad3: libc::c_ulong,
    rt_pad4: *mut libc::c_void,
    rt_metric: libc::c_short,
    rt_dev: *mut libc::c_char,
    rt_mtu: libc::c_ulong,
    rt_window: libc::c_ulong,
    rt_irtt: libc::c_ushort,
}

/// `struct in6_rtmsg` of `<linux/ipv6_route.h>` (the IPv6 routing ioctl).
#[repr(C)]
struct In6RtMsg {
    dst: libc::in6_addr,
    src: libc::in6_addr,
    gateway: libc::in6_addr,
    kind: u32,
    dst_len: u16,
    src_len: u16,
    metric: u32,
    info: libc::c_ulong,
    flags: u32,
    ifindex: libc::c_int,
}

/// A socket for the configuration ioctls of one address family.
struct Socket(OwnedFd);

impl Socket {
    fn new(family: libc::c_int) -> io::Result<Socket> {
        // SAFETY: plain system call without pointers.
        let fd = unsafe { libc::socket(family, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `fd` was just created and is owned from here.
        Ok(Socket(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    fn ioctl<T>(&self, request: libc::Ioctl, data: &mut T) -> io::Result<()> {
        // SAFETY: `data` is the structure the request expects, valid for the call.
        if unsafe { libc::ioctl(self.0.as_raw_fd(), request, data as *mut T) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    fn set_flags(&self, name: &str, flags: libc::c_short) -> io::Result<()> {
        let mut request = IfReq::named(name);
        self.ioctl(libc::SIOCGIFFLAGS, &mut request)?;
        let old = libc::c_short::from_ne_bytes([request.data[0], request.data[1]]);
        request.data[..2].copy_from_slice(&(old | flags).to_ne_bytes());
        self.ioctl(libc::SIOCSIFFLAGS, &mut request)
    }

    fn set_mtu(&self, name: &str, mtu: u16) -> io::Result<()> {
        let mut request = IfReq::named(name);
        request.data[..4].copy_from_slice(&libc::c_int::from(mtu).to_ne_bytes());
        self.ioctl(libc::SIOCSIFMTU, &mut request)
    }

    fn index(&self, name: &str) -> io::Result<libc::c_int> {
        let mut request = IfReq::named(name);
        self.ioctl(libc::SIOCGIFINDEX, &mut request)?;
        Ok(libc::c_int::from_ne_bytes([
            request.data[0],
            request.data[1],
            request.data[2],
            request.data[3],
        ]))
    }

    fn set_v4_address(&self, label: &str, ip: Ipv4Addr, prefix: u8) -> io::Result<()> {
        self.ioctl(libc::SIOCSIFADDR, &mut IfReq::with_v4(label, ip))?;
        self.ioctl(
            libc::SIOCSIFNETMASK,
            &mut IfReq::with_v4(label, v4_mask(prefix)),
        )
    }

    fn set_v6_address(&self, index: libc::c_int, ip: Ipv6Addr, prefix: u8) -> io::Result<()> {
        let mut request = libc::in6_ifreq {
            ifr6_addr: libc::in6_addr {
                s6_addr: ip.octets(),
            },
            ifr6_prefixlen: u32::from(prefix),
            ifr6_ifindex: index,
        };
        self.ioctl(libc::SIOCSIFADDR, &mut request)
    }

    fn add_v4_route(&self, net: Ipv4Addr, prefix: u8) -> io::Result<()> {
        let mut device = CString::new(DEVICE).expect("no NUL").into_bytes_with_nul();
        let masked = Ipv4Addr::from(u32::from(net) & u32::from(v4_mask(prefix)));
        let mut entry = RtEntry {
            rt_pad1: 0,
            rt_dst: sockaddr_of(sockaddr_v4(masked)),
            rt_gateway: sockaddr_of(sockaddr_v4(Ipv4Addr::UNSPECIFIED)),
            rt_genmask: sockaddr_of(sockaddr_v4(v4_mask(prefix))),
            rt_flags: libc::RTF_UP | if prefix == 32 { libc::RTF_HOST } else { 0 },
            rt_pad2: 0,
            rt_pad3: 0,
            rt_pad4: std::ptr::null_mut(),
            rt_metric: 0,
            rt_dev: device.as_mut_ptr().cast(),
            rt_mtu: 0,
            rt_window: 0,
            rt_irtt: 0,
        };
        self.ioctl(libc::SIOCADDRT, &mut entry)
    }

    fn add_v6_route(&self, index: libc::c_int, net: Ipv6Addr, prefix: u8) -> io::Result<()> {
        let mask = u128::MAX.checked_shl(128 - u32::from(prefix)).unwrap_or(0);
        let zero = libc::in6_addr { s6_addr: [0; 16] };
        let mut message = In6RtMsg {
            dst: libc::in6_addr {
                s6_addr: (u128::from(net) & mask).to_be_bytes(),
            },
            src: zero,
            gateway: zero,
            kind: 0,
            dst_len: u16::from(prefix),
            src_len: 0,
            metric: 1,
            info: 0,
            flags: u32::from(libc::RTF_UP),
            ifindex: index,
        };
        self.ioctl(libc::SIOCADDRT, &mut message)
    }
}

/// A connected pair of packet sockets: Patina keeps the first, the helper gets the second.
pub fn socket_pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: `fds` has room for the two descriptors.
    let result = unsafe {
        libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
            0,
            fds.as_mut_ptr(),
        )
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both were just created and are owned from here.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

/// Sends `bytes`, with the descriptor `fd` attached (`SCM_RIGHTS`) if given.
pub fn send_with_fd(socket: &OwnedFd, bytes: &[u8], fd: Option<RawFd>) -> io::Result<()> {
    let mut iov = libc::iovec {
        iov_base: bytes.as_ptr() as *mut libc::c_void,
        iov_len: bytes.len(),
    };
    // Room for one descriptor, aligned for `cmsghdr`.
    let mut control = [0u64; 4];
    // SAFETY: an all-zero msghdr is valid (no name, no control yet).
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &mut iov;
    message.msg_iovlen = 1;
    if let Some(fd) = fd {
        // SAFETY: CMSG_SPACE only computes a size.
        let space = unsafe { libc::CMSG_SPACE(std::mem::size_of::<RawFd>() as u32) } as usize;
        message.msg_control = control.as_mut_ptr().cast();
        message.msg_controllen = space;
        // SAFETY: the control buffer holds `space` bytes (32 ≥ CMSG_SPACE(4)); the header
        // and data pointers stay inside it.
        unsafe {
            let header = libc::CMSG_FIRSTHDR(&message);
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            (*header).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<RawFd>() as u32) as usize;
            std::ptr::write_unaligned(libc::CMSG_DATA(header).cast::<RawFd>(), fd);
        }
    }
    // SAFETY: `message` points to buffers that live for the call.
    let sent = unsafe { libc::sendmsg(socket.as_raw_fd(), &message, libc::MSG_NOSIGNAL) };
    if sent < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Receives one message of at most 256 bytes and the descriptor attached to it, if any.
pub fn recv_with_fd(socket: &OwnedFd) -> io::Result<(Vec<u8>, Option<OwnedFd>)> {
    let mut buffer = [0u8; 256];
    let mut iov = libc::iovec {
        iov_base: buffer.as_mut_ptr().cast(),
        iov_len: buffer.len(),
    };
    let mut control = [0u64; 4];
    // SAFETY: an all-zero msghdr is valid; the buffers are set below.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &mut iov;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    message.msg_controllen = std::mem::size_of_val(&control);
    // SAFETY: `message` points to buffers that live for the call.
    let got = unsafe { libc::recvmsg(socket.as_raw_fd(), &mut message, libc::MSG_CMSG_CLOEXEC) };
    if got < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut fd = None;
    // SAFETY: the kernel filled the control buffer; CMSG_* walk it within `msg_controllen`.
    unsafe {
        let mut header = libc::CMSG_FIRSTHDR(&message);
        while !header.is_null() {
            if (*header).cmsg_level == libc::SOL_SOCKET && (*header).cmsg_type == libc::SCM_RIGHTS {
                let raw = std::ptr::read_unaligned(libc::CMSG_DATA(header).cast::<RawFd>());
                fd = Some(OwnedFd::from_raw_fd(raw));
            }
            header = libc::CMSG_NXTHDR(&message, header);
        }
    }
    Ok((buffer[..got as usize].to_vec(), fd))
}

/// Patina's side: waits up to [`REPORT_TIMEOUT`] for the helper's report on `socket`.
pub fn receive_report(socket: &OwnedFd) -> Result<(OwnedFd, Vec<Warning>), Failure> {
    let timeout = libc::timeval {
        tv_sec: REPORT_TIMEOUT.as_secs() as libc::time_t,
        tv_usec: 0,
    };
    // SAFETY: `timeout` is a valid timeval for the call.
    unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            (&timeout as *const libc::timeval).cast(),
            std::mem::size_of::<libc::timeval>() as libc::socklen_t,
        );
    }
    let (bytes, fd) = recv_with_fd(socket).map_err(|_| Failure::NoReport)?;
    let text = String::from_utf8_lossy(&bytes);
    let mut words = text.split(' ');
    match (words.next(), fd) {
        (Some("ok"), Some(fd)) => {
            let warnings = words
                .filter_map(|word| (word == "dns").then_some(Warning::Dns))
                .collect();
            Ok((fd, warnings))
        }
        (Some("err"), _) => Err(Failure::from_id(words.next().unwrap_or(""))),
        _ => Err(Failure::NoReport),
    }
}

/// Whether this process can create user namespaces at all; the tests below skip without.
#[cfg(test)]
pub(crate) fn namespaces_work() -> bool {
    // A child that only tries: the test process itself has threads.
    match std::process::Command::new("unshare")
        .args(["--user", "--net", "--map-current-user", "true"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    {
        Ok(status) => status.success() && Path::new("/dev/net/tun").exists(),
        Err(_) => false,
    }
}

/// Tests: runs `body` in a forked child (single-threaded, as `unshare` needs) and gives its exit
/// code. The child never returns into the test harness.
#[cfg(test)]
pub(crate) fn in_child(body: impl FnOnce() -> i32) -> i32 {
    // SAFETY: fork in a test; the child only runs `body` and leaves with `_exit`.
    let pid = unsafe { libc::fork() };
    assert!(pid >= 0, "fork");
    if pid == 0 {
        let code = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)).unwrap_or(101);
        // SAFETY: ends the child without running the harness's exit handlers.
        unsafe { libc::_exit(code) };
    }
    let mut status = 0;
    // SAFETY: waits for our own child.
    unsafe { libc::waitpid(pid, &mut status, 0) };
    if libc::WIFEXITED(status) {
        libc::WEXITSTATUS(status)
    } else {
        -1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> Setup {
        Setup {
            addresses: vec![
                Cidr::parse("10.77.0.2/24").unwrap(),
                Cidr::parse("fd77::2/64").unwrap(),
            ],
            routes: vec![Cidr::parse("0.0.0.0/0").unwrap()],
            mtu: 1400,
            dns: vec!["10.77.0.1".parse().unwrap()],
            search: vec!["corp.example".into()],
        }
    }

    #[test]
    fn the_setup_goes_through_its_argument() {
        let arg = setup().to_arg();
        assert_eq!(
            arg,
            "a=10.77.0.2/24,fd77::2/64;r=0.0.0.0/0;m=1400;d=10.77.0.1;s=corp.example"
        );
        assert_eq!(Setup::from_arg(&arg), Some(setup()));
        let empty = Setup {
            mtu: 1420,
            ..Setup::default()
        };
        assert_eq!(Setup::from_arg(&empty.to_arg()), Some(empty));
        for bad in [
            "",
            "a=;r=;m=1420;d=",
            "a=;r=;m=1420;d=;s=;x=1",
            "a=x;r=;m=1420;d=;s=",
            "a=;r=;m=10;d=;s=",
            "a=;r=;m=1420;d=;s=$(x)",
            "r=;a=;m=1420;d=;s=",
        ] {
            assert_eq!(Setup::from_arg(bad), None, "{bad}");
        }
        assert!(setup()
            .resolv_conf()
            .contains("nameserver 10.77.0.1\nsearch corp.example\n"));
        assert!(!Setup::default().resolv_conf().contains("nameserver"));
    }

    #[test]
    fn reports_carry_the_device_or_the_reason() {
        let (patina, helper) = socket_pair().unwrap();
        let (file, _) = socket_pair().unwrap();
        send_with_fd(&helper, b"ok dns", Some(file.as_raw_fd())).unwrap();
        let (fd, warnings) = receive_report(&patina).unwrap();
        assert_ne!(fd.as_raw_fd(), file.as_raw_fd());
        assert_eq!(warnings, [Warning::Dns]);
        send_with_fd(&helper, b"err apparmor", None).unwrap();
        assert_eq!(receive_report(&patina).unwrap_err(), Failure::AppArmor);
        send_with_fd(&helper, b"ok", None).unwrap();
        assert_eq!(receive_report(&patina).unwrap_err(), Failure::NoReport);
        drop(helper);
        assert_eq!(receive_report(&patina).unwrap_err(), Failure::NoReport);
    }

    #[test]
    fn the_helper_refuses_bad_arguments_without_a_shell() {
        let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(run_from_args(args(&["--other"]).into_iter()), None);
        assert_eq!(run_from_args(args(&[]).into_iter()), None);
    }

    /// A shell in the namespace without a tunnel reaches nothing: no route to a listener
    /// outside, and the device is the only interface besides `lo`.
    #[test]
    fn without_the_tunnel_the_namespace_has_no_network() {
        if !namespaces_work() {
            eprintln!(
                "skipped: unprivileged user namespaces or /dev/net/tun are not available here"
            );
            return;
        }
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let code = in_child(|| {
            let Ok((_device, _)) = enter(&setup()) else {
                return 10;
            };
            // Loopback inside is the namespace's own: the listener outside is not there.
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return 11;
            }
            // Any address outside goes into the tunnel, where nobody reads: no answer.
            let far = std::net::SocketAddr::from(([192, 0, 2, 1], 80));
            if std::net::TcpStream::connect_timeout(&far, Duration::from_millis(300)).is_ok() {
                return 12;
            }
            // Every IPv4 route goes through the device.
            let routes = std::fs::read_to_string("/proc/net/route").unwrap_or_default();
            if routes.lines().skip(1).any(|line| !line.starts_with(DEVICE)) {
                return 13;
            }
            0
        });
        assert_eq!(code, 0);
    }

    #[test]
    fn the_namespace_has_its_own_resolv_conf() {
        if !namespaces_work() {
            eprintln!(
                "skipped: unprivileged user namespaces or /dev/net/tun are not available here"
            );
            return;
        }
        let real = std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default();
        let code = in_child(|| {
            let Ok((_device, warnings)) = enter(&setup()) else {
                return 10;
            };
            if !warnings.is_empty() {
                // No resolv.conf on this system to cover: nothing to check.
                return if resolv_target().is_none() { 0 } else { 14 };
            }
            let inside = std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default();
            if !inside.contains("nameserver 10.77.0.1") || inside.contains("127.0.0.53") {
                return 11;
            }
            0
        });
        assert_eq!(code, 0);
        // Outside, nothing changed.
        assert_eq!(
            std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default(),
            real
        );
    }
}
