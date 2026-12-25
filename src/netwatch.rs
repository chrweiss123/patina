// SPDX-License-Identifier: GPL-3.0-or-later
//! Whether the network or a VPN went away while SSH tunnels or ssh connections run: read from
//! the kernel's routing tables (`/proc/net/route`, `/proc/net/ipv6_route`) and the VPN interfaces
//! the performance meter finds (also with the meter switched off). Nothing is sent anywhere and
//! nothing is restarted: a loss only puts a notice on what may be broken, with "Reconnect".

use std::collections::BTreeSet;

use crate::config::VpnName;
use crate::i18n::{fill, tr};
use crate::meter::fs::{Fs, MAX_READ};

const ROUTE_V4: &str = "/proc/net/route";
const ROUTE_V6: &str = "/proc/net/ipv6_route";
/// Route flags (`linux/route.h`).
const RTF_UP: u32 = 0x1;
const RTF_REJECT: u32 = 0x200;

/// The network as one look at it found it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetState {
    /// There is a default route (IPv4 or IPv6) over another interface than `lo`; also when
    /// neither table can be read (nothing is known then, so nothing can be lost).
    pub online: bool,
    /// The VPN interfaces that are up.
    pub vpns: BTreeSet<String>,
}

/// Why tunnels and connections may be broken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cause {
    /// The default route went away.
    Offline,
    /// The VPN interface of this name went down or away.
    VpnDown(String),
}

impl Cause {
    /// For the user (translated); a VPN by its display name (`meter.vpn_names`), if it has one.
    pub fn text(&self, names: &[VpnName]) -> String {
        match self {
            Cause::Offline => tr("The network connection was lost.").to_owned(),
            Cause::VpnDown(iface) => {
                let name = crate::meter::vpn::display_name(names, iface).unwrap_or(iface);
                fill(
                    tr("The VPN “{name}” went down."),
                    &[("name", &crate::cleantext::one_line_max(name, 32))],
                )
            }
        }
    }
}

/// Looks at the network: the default routes and the VPN interfaces (`vpn_globs`, `vpn_by_type`:
/// the meter's settings) that are up.
pub fn probe(fs: &dyn Fs, vpn_globs: &[String], vpn_by_type: bool) -> NetState {
    let v4 = fs.read(ROUTE_V4, MAX_READ);
    let v6 = fs.read(ROUTE_V6, MAX_READ);
    let online = match (&v4, &v6) {
        (None, None) => true,
        _ => default_route(v4.as_deref().unwrap_or(""), v6.as_deref().unwrap_or("")),
    };
    let vpns = crate::meter::vpn::detect(fs, vpn_globs, vpn_by_type)
        .into_iter()
        .filter(|tunnel| tunnel.up)
        .map(|tunnel| tunnel.name)
        .collect();
    NetState { online, vpns }
}

/// Whether one of the tables has a default route that is up, not a reject route, and not over
/// `lo`.
pub fn default_route(route_v4: &str, route_v6: &str) -> bool {
    let usable = |flags: &str, iface: &str| {
        u32::from_str_radix(flags, 16)
            .is_ok_and(|flags| flags & RTF_UP != 0 && flags & RTF_REJECT == 0)
            && iface != "lo"
    };
    // Iface Destination Gateway Flags RefCnt Use Metric Mask …
    let v4 = route_v4.lines().skip(1).any(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        matches!(
            fields.as_slice(),
            [iface, "00000000", _, flags, _, _, _, "00000000", ..] if usable(flags, iface)
        )
    });
    // destination prefix-length source prefix-length next-hop metric refcount use flags iface
    let v6 = route_v6.lines().any(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        matches!(
            fields.as_slice(),
            [dest, "00", _, _, _, _, _, _, flags, iface]
                if dest.bytes().all(|b| b == b'0') && usable(flags, iface)
        )
    });
    v4 || v6
}

/// What went away between two looks: the network (online, then offline), else the first VPN
/// that was up and is not now.
pub fn lost(old: &NetState, new: &NetState) -> Option<Cause> {
    if old.online && !new.online {
        return Some(Cause::Offline);
    }
    old.vpns
        .difference(&new.vpns)
        .next()
        .map(|iface| Cause::VpnDown(iface.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meter::fs::FakeFs;

    const V4_HEADER: &str =
        "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n";
    const V4_DEFAULT: &str = "wlp2s0\t00000000\t0102A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\n";
    const V4_LAN: &str = "wlp2s0\t0002A8C0\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0\n";
    const V6_DEFAULT: &str = "00000000000000000000000000000000 00 00000000000000000000000000000000 00 fe800000000000000000000000000001 00000400 00000001 00000000 00000003 wlp2s0\n";
    const V6_REJECT: &str = "00000000000000000000000000000000 00 00000000000000000000000000000000 00 00000000000000000000000000000000 ffffffff 00000001 00000000 00200200 lo\n";
    const V6_LINK: &str = "fe800000000000000000000000000000 40 00000000000000000000000000000000 00 00000000000000000000000000000000 00000100 00000001 00000000 00000001 wlp2s0\n";

    #[test]
    fn a_default_route_means_online() {
        let v4 = format!("{V4_HEADER}{V4_LAN}{V4_DEFAULT}");
        assert!(default_route(&v4, ""));
        assert!(!default_route(&format!("{V4_HEADER}{V4_LAN}"), ""));
        assert!(default_route(V4_HEADER, V6_DEFAULT));
        // A reject route on lo (what the kernel keeps without a network) is no way out.
        assert!(!default_route(V4_HEADER, &format!("{V6_REJECT}{V6_LINK}")));
        // A default route that is down, or over lo.
        let down = V4_DEFAULT.replace("0003", "0002");
        assert!(!default_route(&format!("{V4_HEADER}{down}"), ""));
        let lo = V4_DEFAULT.replace("wlp2s0", "lo");
        assert!(!default_route(&format!("{V4_HEADER}{lo}"), ""));
        assert!(!default_route("", ""));
        assert!(!default_route("garbage\n00000000 x y\n", "short line\n"));
    }

    #[test]
    fn probe_reads_the_tables_and_the_vpns() {
        let v4 = format!("{V4_HEADER}{V4_DEFAULT}");
        let fs = FakeFs::with(&[
            (ROUTE_V4, &v4),
            (ROUTE_V6, V6_REJECT),
            ("/sys/class/net/wg0/flags", "0x1091"),
            ("/sys/class/net/wg0/operstate", "unknown"),
            ("/sys/class/net/wg1/flags", "0x1090"),
            ("/sys/class/net/wg1/operstate", "down"),
        ]);
        let state = probe(&fs, &["wg*".to_owned()], false);
        assert!(state.online);
        assert_eq!(state.vpns.iter().collect::<Vec<_>>(), ["wg0"]);
        let offline = FakeFs::with(&[(ROUTE_V4, V4_HEADER), (ROUTE_V6, V6_REJECT)]);
        assert!(!probe(&offline, &[], false).online);
        // Nothing readable: nothing known, nothing to lose.
        assert!(probe(&FakeFs::default(), &[], false).online);
    }

    #[test]
    fn a_loss_is_the_network_going_or_a_vpn_going_down() {
        let state = |online, vpns: &[&str]| NetState {
            online,
            vpns: vpns.iter().map(|name| (*name).to_owned()).collect(),
        };
        assert_eq!(
            lost(&state(true, &[]), &state(false, &[])),
            Some(Cause::Offline)
        );
        assert_eq!(lost(&state(false, &[]), &state(false, &[])), None);
        assert_eq!(lost(&state(false, &[]), &state(true, &[])), None);
        assert_eq!(
            lost(&state(true, &["tun0", "wg0"]), &state(true, &["tun0"])),
            Some(Cause::VpnDown("wg0".into()))
        );
        assert_eq!(
            lost(&state(true, &["wg0"]), &state(true, &["wg0", "tun0"])),
            None
        );
    }

    #[test]
    fn causes_are_named_with_the_vpn_display_name() {
        crate::i18n::set_language(crate::i18n::Lang::En);
        let names = [VpnName {
            pattern: "wg0".into(),
            name: "Office".into(),
        }];
        assert_eq!(
            Cause::VpnDown("wg0".into()).text(&names),
            "The VPN “Office” went down."
        );
        assert_eq!(
            Cause::VpnDown("tun0".into()).text(&names),
            "The VPN “tun0” went down."
        );
        assert_eq!(Cause::Offline.text(&[]), "The network connection was lost.");
    }

    #[test]
    fn the_texts_are_translated() {
        crate::i18n::tests::assert_translated(include_str!("netwatch.rs"));
    }
}
