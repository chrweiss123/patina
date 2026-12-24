// SPDX-License-Identifier: GPL-3.0-or-later
//! The VPN item of the meter: which network interfaces are tunnels and whether they are up.
//!
//! An interface counts when its name matches one of the user's patterns, or (switch
//! `meter.vpn_by_type`) when its type says tunnel: WireGuard (`DEVTYPE=wireguard` in
//! `uevent`) or a tun/tap device (`tun_flags`). A tap device enslaved to a bridge (it has a
//! `master`, like libvirt's `vnet0` on `virbr0`) is a virtual machine's port, not a VPN, and
//! is left out unless a pattern names it.
//!
//! Only `/sys/class/net/<interface>/{uevent,tun_flags,flags,operstate}` are read (bounded),
//! and whether `master` exists is checked. Nothing is started.
//!
//! The user may give tunnels display names (`meter.vpn_names`, `wg0=Firma`): the header shows
//! the name instead of the interface, the tooltip both (`Firma (wg0)`).

use std::collections::HashMap;

use super::fs::Fs;
use super::{sample, view, IfName, Item, Shown};
use crate::config::VpnName;

/// Where the interfaces are.
const NET: &str = "/sys/class/net";
/// The largest of the small sysfs files read here.
const SMALL: usize = 1024;
/// The most interfaces whose type is looked up, and the most tunnels whose state is read (in
/// name order). The patterns are matched against every interface (that reads no file).
pub const MAX_INTERFACES: usize = 64;
/// `IFF_TUN` and `IFF_TAP` of `<linux/if_tun.h>`: the device type in `tun_flags`.
const IFF_TUN: u32 = 0x0001;
const IFF_TAP: u32 = 0x0002;

/// What makes an interface a tunnel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Its name matches a pattern; the type is not known (or not looked at).
    Pattern,
    Tun,
    Tap,
    WireGuard,
}

impl Kind {
    /// The technical name (not translated); `None` for [`Kind::Pattern`].
    pub fn name(self) -> Option<&'static str> {
        match self {
            Kind::Pattern => None,
            Kind::Tun => Some("tun"),
            Kind::Tap => Some("tap"),
            Kind::WireGuard => Some("WireGuard"),
        }
    }
}

/// A tunnel interface of this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tunnel {
    pub name: String,
    pub kind: Kind,
    pub up: bool,
}

/// The flags of `/sys/class/net/<if>/tun_flags` (`0x1001`); `None` for anything else.
pub fn parse_tun_flags(text: &str) -> Option<u32> {
    let digits = text.trim().strip_prefix("0x")?;
    if digits.is_empty() || digits.len() > 8 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

/// Whether a `uevent` text says WireGuard (`DEVTYPE=wireguard` on a line of its own).
pub fn is_wireguard(uevent: &str) -> bool {
    uevent
        .lines()
        .any(|line| line.trim() == "DEVTYPE=wireguard")
}

/// The tunnel type of the interface `name` from its files, if it is one.
pub fn kind_of(fs: &dyn Fs, name: &str) -> Option<Kind> {
    let dir = format!("{NET}/{name}");
    if fs
        .read(&format!("{dir}/uevent"), SMALL)
        .is_some_and(|text| is_wireguard(&text))
    {
        return Some(Kind::WireGuard);
    }
    let flags = fs
        .read(&format!("{dir}/tun_flags"), SMALL)
        .and_then(|text| parse_tun_flags(&text))?;
    if flags & IFF_TUN != 0 {
        Some(Kind::Tun)
    } else if flags & IFF_TAP != 0 {
        Some(Kind::Tap)
    } else {
        None
    }
}

/// The tunnels of this computer, in name order: interfaces matching one of `globs`, and with
/// `by_type` those whose type says tunnel (a tap device on a bridge left out).
///
/// Many other interfaces (a `veth…` for every container) must not hide a tunnel: the patterns
/// are matched against all names, and the type is looked up for at most [`MAX_INTERFACES`]
/// of them, the names a pattern matches first.
pub fn detect(fs: &dyn Fs, globs: &[String], by_type: bool) -> Vec<Tunnel> {
    detect_cached(fs, globs, by_type, &mut Kinds::new())
}

/// The tunnel types looked up so far, by interface name: an interface's type does not change
/// while it exists. [`detect_cached`] drops the names no longer listed.
pub type Kinds = HashMap<String, Option<Kind>>;

/// [`detect`], looking up only the types of interfaces not in `kinds` (and keeping them
/// there). Whether a tap has a `master`, `flags` and `operstate` are still read every time.
pub fn detect_cached(
    fs: &dyn Fs,
    globs: &[String],
    by_type: bool,
    kinds: &mut Kinds,
) -> Vec<Tunnel> {
    let mut names: Vec<String> = fs
        .list(NET)
        .into_iter()
        .filter(|name| name != "lo" && IfName::new(name).is_some())
        .collect();
    names.sort();
    names.dedup();
    kinds.retain(|name, _| names.binary_search(name).is_ok());
    let (named, others): (Vec<String>, Vec<String>) = names
        .into_iter()
        .partition(|name| globs.iter().any(|g| crate::guard::glob_match(g, name)));
    let mut lookups = if by_type { MAX_INTERFACES } else { 0 };
    let mut found: Vec<(String, Kind)> = Vec::new();
    let candidates = named
        .into_iter()
        .take(MAX_INTERFACES)
        .map(|name| (name, true))
        .chain(others.into_iter().map(|name| (name, false)));
    for (name, pattern) in candidates {
        if !pattern && lookups == 0 {
            break;
        }
        let kind = if lookups > 0 {
            lookups -= 1;
            match kinds.get(&name) {
                Some(kind) => *kind,
                None => {
                    let kind = kind_of(fs, &name);
                    kinds.insert(name.clone(), kind);
                    kind
                }
            }
        } else {
            None
        };
        let counted = match kind {
            Some(Kind::Tap) => pattern || !fs.exists(&format!("{NET}/{name}/master")),
            Some(_) => true,
            None => pattern,
        };
        if counted {
            found.push((name, kind.unwrap_or(Kind::Pattern)));
        }
    }
    found.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
    found.truncate(MAX_INTERFACES);
    found
        .into_iter()
        .map(|(name, kind)| {
            let dir = format!("{NET}/{name}");
            let flags = fs.read(&format!("{dir}/flags"), SMALL).unwrap_or_default();
            let state = fs
                .read(&format!("{dir}/operstate"), SMALL)
                .unwrap_or_default();
            Tunnel {
                up: sample::vpn_up(&flags, &state),
                kind,
                name,
            }
        })
        .collect()
}

/// `text` cut to what the header shows of the VPN item; a longer text ends in `…`.
pub fn header_text(text: &str) -> String {
    let max = view::max_chars(Item::Vpn);
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(max - 1).collect();
    cut.push('…');
    cut
}

/// The display name of the interface `iface`: the entry naming it exactly, else the first
/// whose pattern matches it.
pub fn display_name<'a>(names: &'a [VpnName], iface: &str) -> Option<&'a str> {
    names
        .iter()
        .find(|entry| entry.pattern.eq_ignore_ascii_case(iface))
        .or_else(|| {
            names
                .iter()
                .find(|entry| crate::guard::glob_match(&entry.pattern, iface))
        })
        .map(|entry| entry.name.as_str())
}

/// `Firma (wg0)` for a named interface, else `wg0`.
pub fn label(names: &[VpnName], iface: &str) -> String {
    match display_name(names, iface) {
        Some(name) => format!("{name} ({iface})"),
        None => iface.to_owned(),
    }
}

/// The VPN item: the first connected tunnel's display name or interface (or `off`); the detail
/// lists the tunnels, connected ones first with a ✓.
pub fn shown(tunnels: &[Tunnel], names: &[VpnName]) -> Shown {
    let (up, down): (Vec<&Tunnel>, Vec<&Tunnel>) = tunnels.iter().partition(|t| t.up);
    let mut shown = match up.first() {
        Some(tunnel) => Shown::new(
            Item::Vpn,
            header_text(display_name(names, &tunnel.name).unwrap_or(tunnel.name.as_str())),
        ),
        None => Shown::new(Item::Vpn, "off"),
    };
    shown.on = Some(!up.is_empty());
    shown.detail = up
        .iter()
        .map(|tunnel| format!("{} ✓", label(names, &tunnel.name)))
        .chain(down.iter().map(|tunnel| label(names, &tunnel.name)))
        .collect::<Vec<_>>()
        .join(", ");
    shown
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::fs::FakeFs;
    use super::*;

    fn globs(list: &[&str]) -> Vec<String> {
        list.iter().map(|g| (*g).to_owned()).collect()
    }

    /// A machine with a WireGuard tunnel of any name, a tun and a tap device, a virtual
    /// machine's tap port on a bridge, Ethernet and the loopback.
    fn machine() -> FakeFs {
        FakeFs::with(&[
            ("/sys/class/net/lo/flags", "0x9"),
            ("/sys/class/net/eth0/uevent", "INTERFACE=eth0\nIFINDEX=2\n"),
            ("/sys/class/net/eth0/flags", "0x1003"),
            (
                "/sys/class/net/office/uevent",
                "DEVTYPE=wireguard\nINTERFACE=office\nIFINDEX=5\n",
            ),
            ("/sys/class/net/office/flags", "0x90"),
            ("/sys/class/net/office/operstate", "unknown"),
            ("/sys/class/net/proton0/tun_flags", "0x1001\n"),
            ("/sys/class/net/proton0/flags", "0x1091"),
            ("/sys/class/net/proton0/operstate", "unknown"),
            ("/sys/class/net/zt0/tun_flags", "0x1002"),
            ("/sys/class/net/zt0/flags", "0x1003"),
            ("/sys/class/net/zt0/operstate", "up"),
            ("/sys/class/net/vnet0/tun_flags", "0x1002"),
            ("/sys/class/net/vnet0/flags", "0x1003"),
            ("/sys/class/net/vnet0/master/uevent", "DEVTYPE=bridge\n"),
        ])
    }

    fn found(tunnels: &[Tunnel]) -> Vec<(&str, Kind, bool)> {
        tunnels
            .iter()
            .map(|t| (t.name.as_str(), t.kind, t.up))
            .collect()
    }

    #[test]
    fn tun_flags_and_uevents_are_read_strictly() {
        assert_eq!(parse_tun_flags("0x1001\n"), Some(0x1001));
        assert_eq!(parse_tun_flags(" 0x2 "), Some(2));
        for bad in ["", "0x", "1001", "0x+1", "0x1g", "0x123456789", "0X1001"] {
            assert_eq!(parse_tun_flags(bad), None, "{bad}");
        }
        assert!(is_wireguard("DEVTYPE=wireguard\nINTERFACE=wg0\n"));
        assert!(is_wireguard("INTERFACE=x\nDEVTYPE=wireguard"));
        assert!(!is_wireguard("DEVTYPE=bridge\nINTERFACE=wireguard\n"));
        assert!(!is_wireguard("DEVTYPE=wireguard2\n"));
        assert!(!is_wireguard(""));
    }

    #[test]
    fn tunnels_are_found_by_type_whatever_their_name() {
        let fs = machine();
        let tunnels = detect(&fs, &globs(&[]), true);
        assert_eq!(
            found(&tunnels),
            vec![
                ("office", Kind::WireGuard, false),
                ("proton0", Kind::Tun, true),
                ("zt0", Kind::Tap, true),
            ],
            "WireGuard down (no IFF_UP), the bridged tap, eth0 and lo left out"
        );
        // Every read stays below /sys/class/net.
        for path in fs.take() {
            assert!(
                path.starts_with("/sys/class/net/") || path.starts_with("?/sys/class/net/"),
                "{path}"
            );
        }
    }

    #[test]
    fn patterns_count_as_before_and_without_the_type() {
        let mut fs = machine();
        fs.set("/sys/class/net/cscotun0/flags", "0x1091");
        fs.set("/sys/class/net/cscotun0/operstate", "unknown");
        let tunnels = detect(&fs, &globs(&["cscotun*", "vnet*"]), false);
        assert_eq!(
            found(&tunnels),
            vec![
                ("cscotun0", Kind::Pattern, true),
                ("vnet0", Kind::Pattern, true),
            ],
            "by_type off: only the patterns, no type is read"
        );
        assert!(
            !fs.take()
                .iter()
                .any(|p| p.ends_with("/uevent") || p.ends_with("/tun_flags")),
            "no type read"
        );
        let tunnels = detect(&fs, &globs(&["cscotun*", "vnet*"]), true);
        let names: Vec<_> = found(&tunnels);
        assert!(names.contains(&("cscotun0", Kind::Pattern, true)));
        assert!(
            names.contains(&("vnet0", Kind::Tap, true)),
            "a pattern names even a bridged tap: {names:?}"
        );
        assert!(
            !names.iter().any(|(name, _, _)| *name == "eth0"),
            "{names:?}"
        );
    }

    #[test]
    fn odd_names_are_skipped_and_the_count_is_bounded() {
        let mut fs = FakeFs::default();
        for i in 0..80 {
            fs.set(&format!("/sys/class/net/tun{i:02}/flags"), "0x1091");
        }
        fs.set("/sys/class/net/a b/flags", "0x1091");
        let tunnels = detect(&fs, &globs(&["*"]), false);
        assert_eq!(tunnels.len(), MAX_INTERFACES);
        assert!(tunnels.iter().all(|t| t.name.starts_with("tun")));
    }

    /// A machine with many containers: 70 `veth…` interfaces, a bridge, Docker's bridge,
    /// Ethernet, a WireGuard tunnel `wg0` and NetworkManager's `vpn0`, both sorted after them.
    pub(crate) fn container_host() -> FakeFs {
        let mut fs = FakeFs::with(&[
            ("/sys/class/net/br-4f1a/uevent", "DEVTYPE=bridge\n"),
            ("/sys/class/net/docker0/uevent", "DEVTYPE=bridge\n"),
            ("/sys/class/net/enp0s31f6/flags", "0x1003"),
            ("/sys/class/net/vpn0/flags", "0x1091"),
            ("/sys/class/net/vpn0/operstate", "unknown"),
            (
                "/sys/class/net/wg0/uevent",
                "DEVTYPE=wireguard\nINTERFACE=wg0\n",
            ),
            ("/sys/class/net/wg0/flags", "0x1091"),
            ("/sys/class/net/wg0/operstate", "unknown"),
        ]);
        for i in 0..70 {
            fs.set(&format!("/sys/class/net/veth{i:04x}/flags"), "0x1003");
        }
        fs
    }

    #[test]
    fn many_container_interfaces_do_not_hide_a_tunnel() {
        let fs = container_host();
        let defaults = globs(&["cscotun*", "tun*", "vpn*", "wg*"]);
        let tunnels = detect(&fs, &defaults, true);
        assert_eq!(
            found(&tunnels),
            vec![
                ("vpn0", Kind::Pattern, true),
                ("wg0", Kind::WireGuard, true)
            ]
        );
        let touched = fs.take();
        let lookups = touched.iter().filter(|p| p.ends_with("/uevent")).count();
        assert!(lookups <= MAX_INTERFACES, "{lookups} type lookups");
        // Without the type: the patterns alone.
        let tunnels = detect(&fs, &defaults, false);
        assert_eq!(
            found(&tunnels),
            vec![("vpn0", Kind::Pattern, true), ("wg0", Kind::Pattern, true)]
        );
        assert!(
            !fs.take().iter().any(|p| p.contains("/veth")),
            "no file read"
        );
        // A tunnel found only by its type, sorted before the many: found too.
        let mut fs = container_host();
        fs.set("/sys/class/net/office/tun_flags", "0x1001");
        fs.set("/sys/class/net/office/flags", "0x1091");
        let tunnels = detect(&fs, &globs(&["wg*"]), true);
        assert_eq!(
            found(&tunnels),
            vec![("office", Kind::Tun, true), ("wg0", Kind::WireGuard, true)]
        );
    }

    #[test]
    fn known_types_are_not_read_again() {
        let mut fs = machine();
        let mut kinds = Kinds::new();
        let first = detect_cached(&fs, &globs(&[]), true, &mut kinds);
        assert_eq!(first, detect(&fs, &globs(&[]), true));
        fs.take();
        let again = detect_cached(&fs, &globs(&[]), true, &mut kinds);
        assert_eq!(again, first);
        let touched = fs.take();
        assert!(
            !touched
                .iter()
                .any(|p| p.ends_with("/uevent") || p.ends_with("/tun_flags")),
            "{touched:?}"
        );
        for path in [
            "?/sys/class/net/vnet0/master",
            "/sys/class/net/proton0/flags",
            "/sys/class/net/proton0/operstate",
        ] {
            assert!(touched.contains(&path.to_owned()), "{path} read every time");
        }
        // A new interface is looked up; one that is gone is forgotten.
        fs.set("/sys/class/net/wg1/uevent", "DEVTYPE=wireguard\n");
        fs.files
            .retain(|path, _| !path.starts_with("/sys/class/net/zt0/"));
        let tunnels = detect_cached(&fs, &globs(&[]), true, &mut kinds);
        assert!(tunnels
            .iter()
            .any(|t| t.name == "wg1" && t.kind == Kind::WireGuard));
        assert!(fs.take().contains(&"/sys/class/net/wg1/uevent".to_owned()));
        assert!(kinds.contains_key("wg1"));
        assert!(!kinds.contains_key("zt0"));
    }

    #[test]
    fn the_header_shows_the_first_connected_tunnel() {
        let tunnel = |name: &str, kind, up| Tunnel {
            name: name.to_owned(),
            kind,
            up,
        };
        let on = shown(
            &[
                tunnel("tun0", Kind::Tun, false),
                tunnel("cscotun0", Kind::Pattern, true),
            ],
            &[],
        );
        assert_eq!((on.text.as_str(), on.on), ("cscotun0", Some(true)));
        assert_eq!(on.detail, "cscotun0 ✓, tun0");
        let off = shown(&[tunnel("tun0", Kind::Tun, false)], &[]);
        assert_eq!((off.text.as_str(), off.on), ("off", Some(false)));
        assert_eq!(off.detail, "tun0");
        let none = shown(&[], &[]);
        assert_eq!((none.text.as_str(), none.detail.as_str()), ("off", ""));
        assert_eq!(header_text("cscotun0"), "cscotun0");
        assert_eq!(header_text("verylongname"), "verylon…");
        assert_eq!(header_text("verylongname").chars().count(), 8);
    }

    #[test]
    fn display_names_replace_the_interface_in_the_header() {
        let named = |pattern: &str, name: &str| VpnName {
            pattern: pattern.to_owned(),
            name: name.to_owned(),
        };
        let names = vec![
            named("tun*", "Privat"),
            named("wg0", "Firma"),
            named("tun0", "Lab"),
            named("tun*", "Never"),
        ];
        assert_eq!(display_name(&names, "wg0"), Some("Firma"));
        assert_eq!(display_name(&names, "tun0"), Some("Lab"), "exact wins");
        assert_eq!(
            display_name(&names, "tun7"),
            Some("Privat"),
            "first pattern"
        );
        assert_eq!(display_name(&names, "eth0"), None);
        assert_eq!(label(&names, "wg0"), "Firma (wg0)");
        assert_eq!(label(&names, "ppp0"), "ppp0");
        let tunnels = [
            Tunnel {
                name: "wg0".to_owned(),
                kind: Kind::WireGuard,
                up: true,
            },
            Tunnel {
                name: "zt0".to_owned(),
                kind: Kind::Tap,
                up: false,
            },
        ];
        let on = shown(&tunnels, &names);
        assert_eq!((on.text.as_str(), on.on), ("Firma", Some(true)));
        assert_eq!(on.detail, "Firma (wg0) ✓, zt0");
        // A long name is cut to the slot.
        let on = shown(&tunnels, &[named("wg0", "Firmennetz Nord")]);
        assert_eq!(on.text, "Firmenn…");
        assert_eq!(on.detail, "Firmennetz Nord (wg0) ✓, zt0");
    }
}
