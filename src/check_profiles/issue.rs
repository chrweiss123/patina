// SPDX-License-Identifier: GPL-3.0-or-later
//! What leaves the machine when a device is not supported: the title and body of a GitHub
//! issue "Support for <vendor> <version>", which the user reviews before anything is sent.
//!
//! It holds no host data: no host name, address, serial number, configuration or command
//! output. The vendor and version are cut down to a few safe characters, and every word that
//! looks like an address (IPv4, IPv6, MAC), a host or domain name, an e-mail address or
//! `@mention`, a web address, a path, a serial number or a long hex string is replaced, in
//! every text that goes into the issue (also those Patina wrote itself, in case a value slipped
//! into them).

use super::Unsupported;

/// Longest vendor name in an issue, in characters.
const MAX_VENDOR_CHARS: usize = 48;
/// Longest version in an issue or a report, in characters.
pub const MAX_VERSION_CHARS: usize = 40;
/// Longest reason in an issue, in characters.
const MAX_REASON_CHARS: usize = 300;
/// What a removed word becomes.
const REMOVED: &str = "[removed]";

/// Vendor names Patina recognises in the probe output of a device it has no profile for (a
/// fixed list, so nothing of the output itself goes into an issue): (text in the output,
/// vendor). More specific texts first.
const KNOWN_VENDORS: &[(&str, &str)] = &[
    ("Cisco IOS XR", "Cisco IOS XR"),
    ("Cisco Adaptive Security Appliance", "Cisco ASA"),
    ("Arista", "Arista EOS"),
    ("RouterOS", "MikroTik RouterOS"),
    ("MikroTik", "MikroTik RouterOS"),
    ("FortiOS", "Fortinet FortiOS"),
    ("FortiGate", "Fortinet FortiOS"),
    ("PAN-OS", "Palo Alto Networks PAN-OS"),
    ("Huawei Versatile Routing Platform", "Huawei VRP"),
    ("Huawei", "Huawei VRP"),
    ("ExtremeXOS", "Extreme Networks EXOS"),
    ("Extreme Networks", "Extreme Networks"),
    ("Dell EMC Networking OS10", "Dell OS10"),
    ("Dell", "Dell"),
    ("Brocade", "Brocade"),
    ("EdgeOS", "Ubiquiti EdgeOS"),
    ("EdgeRouter", "Ubiquiti EdgeOS"),
    ("Ubiquiti", "Ubiquiti"),
    ("UniFi", "Ubiquiti UniFi"),
    ("Cumulus", "NVIDIA Cumulus Linux"),
    ("SONiC", "SONiC"),
    ("OpenWrt", "OpenWrt"),
    ("pfSense", "pfSense"),
    ("OPNsense", "OPNsense"),
    ("Zyxel", "Zyxel"),
    ("NETGEAR", "NETGEAR"),
    ("MikroTik", "MikroTik"),
    ("ArubaOS", "Aruba"),
    ("Aruba", "Aruba"),
    ("ProCurve", "HPE ProCurve"),
    ("Comware", "HPE Comware"),
    ("JUNOS", "Juniper Junos"),
    ("Junos", "Juniper Junos"),
    ("NX-OS", "Cisco NX-OS"),
    ("Cisco", "Cisco"),
    ("VyOS", "VyOS"),
    ("FreeBSD", "FreeBSD"),
    ("Linux", "Linux"),
];

/// The vendor named in `text`, from [`KNOWN_VENDORS`].
pub fn guess_vendor(text: &str) -> Option<&'static str> {
    KNOWN_VENDORS
        .iter()
        .find(|(needle, _)| text.contains(needle))
        .map(|(_, vendor)| *vendor)
}

/// Words a version may hold after its first digit (`1.5-rolling-202412050024`).
const VERSION_WORDS: &[&str] = &["rolling", "beta", "alpha", "stable", "lts", "epa", "dev"];

/// A version as it may be shown and sent: at most a few letters, then a digit, then only
/// letters, digits and `. ( ) _ + -` (`15.2(7)E8`, `FL.10.13.1000`, `v4.4.57`,
/// `22.4R3-S2.11`), at most [`MAX_VERSION_CHARS`]; anything else (a host name, a sentence) is
/// no version. A text that looks like an address is none either.
pub fn clean_version(raw: &str) -> Option<String> {
    let text = raw.trim();
    if text.is_empty() || text.chars().count() > MAX_VERSION_CHARS {
        return None;
    }
    let lead = text.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    if lead > 4 {
        return None;
    }
    let rest = &text[lead..];
    let rest = rest.strip_prefix(['.', '-']).unwrap_or(rest);
    let rest = rest.strip_prefix('v').unwrap_or(rest);
    let ok = rest.starts_with(|c: char| c.is_ascii_digit())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '(' | ')' | '_' | '+' | '-'));
    // After the first digit only short letter runs (`R3`, `E8`, `17.9.4a`, `S2`) or a few known
    // words: a longer one is more likely a host name (`rtr01-fra`) than a version.
    let words_ok = rest
        .split(|c: char| !c.is_ascii_alphabetic())
        .all(|run| run.len() <= 2 || VERSION_WORDS.contains(&run.to_ascii_lowercase().as_str()));
    // Host data glued to a few letters (`v00-00-5e-00-53-01`) is host data as well.
    let glued = word_has_host_data(&text[lead..]);
    (ok && words_ok && !word_has_host_data(text) && !glued).then(|| text.to_owned())
}

/// Whether `word` holds an IPv4 address, also inside a longer word (`at192.0.2.1:22`): four
/// numbers of up to three digits with dots between them.
fn has_ipv4(word: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    word.split(|c: char| !c.is_ascii_digit() && c != '.')
        .any(|run| {
            let parts: Vec<&str> = run.split('.').collect();
            parts
                .windows(4)
                .any(|four| four.iter().all(|p| digits(p) && p.len() <= 3))
        })
}

/// Whether one word (punctuation around it already taken off) looks like host data.
pub fn host_like(word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    let lower = word.to_ascii_lowercase();
    let hex = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_hexdigit());
    // E-mail, user@host, @mention, web addresses, paths.
    if word.contains('@') || word.contains("://") || word.starts_with('~') {
        return true;
    }
    // Paths: a slash with a letter beside it (`/home/ops`, `home/ops/.ssh`, `example.com/x`);
    // a slash alone (`Debian / Ubuntu`) or between digits is none.
    let segments: Vec<&str> = word.split('/').collect();
    if segments.len() >= 2
        && segments
            .iter()
            .any(|segment| segment.chars().any(char::is_alphabetic))
    {
        return true;
    }
    // IPv4, also inside a longer word (`at192.0.2.1:22`): four numbers of up to three digits
    // with dots between them.
    if has_ipv4(word) {
        return true;
    }
    // IPv6: two colons or more, only hex digits and dots (embedded IPv4), before a zone
    // (`%eth0`) or prefix length.
    let address = word.split(['%', '/']).next().unwrap_or(word);
    if address.matches(':').count() >= 2
        && address
            .chars()
            .all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '.'))
    {
        return true;
    }
    // MAC addresses: aa:bb:cc:dd:ee:ff, aa-bb-…, aabb.ccdd.eeff, aabbcc-ddeeff.
    for separator in [':', '-', '.'] {
        let groups: Vec<&str> = lower.split(separator).collect();
        let sizes: Vec<usize> = groups.iter().map(|g| g.len()).collect();
        if groups.iter().all(|g| hex(g)) && (sizes == [2; 6] || sizes == [4; 3] || sizes == [6; 2])
        {
            return true;
        }
    }
    // Long hex strings (hashes, UUIDs, keys).
    let hex_run = lower.split('-').map(str::len).max().unwrap_or(0) >= 12
        && lower.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
        && lower.chars().any(|c| c.is_ascii_digit());
    if hex_run {
        return true;
    }
    // Host and domain names: labels with dots whose last label is letters only
    // (`sw1.example.net`, `core.lab`).
    // A trailing dot is the root of an absolute name.
    let lower_all = word.to_lowercase();
    let labels: Vec<&str> = lower_all
        .strip_suffix('.')
        .unwrap_or(&lower_all)
        .split('.')
        .collect();
    if labels.len() >= 2
        && labels
            .iter()
            .all(|l| !l.is_empty() && l.chars().all(|c| c.is_alphanumeric() || c == '-'))
        && labels
            .last()
            .is_some_and(|l| l.chars().count() >= 2 && l.chars().all(char::is_alphabetic))
    {
        return true;
    }
    // Serial numbers: 8 or more letters and digits, both present, no other character.
    word.len() >= 8
        && word.chars().all(|c| c.is_ascii_alphanumeric())
        && word.chars().any(|c| c.is_ascii_digit())
        && word.chars().any(|c| c.is_ascii_alphabetic())
        && word.chars().filter(|c| c.is_ascii_digit()).count() >= 3
}

/// Whether `word` holds an IPv4 address written with dashes or underscores, as cloud host names
/// do (`ip-192-0-2-44`). Real dots stay what they are: `6.1.0-13` is a version.
fn has_dashed_ipv4(word: &str) -> bool {
    let dotted: String = word
        .chars()
        .map(|c| match c {
            '-' | '_' => '.',
            '.' => 'x',
            c => c,
        })
        .collect();
    has_ipv4(&dotted)
}

/// Whether a word of a text holds host data: the word as a whole, or one of the pieces between
/// brackets, quotes and the like (`device(sw1.example.net)`).
fn word_has_host_data(word: &str) -> bool {
    if has_dashed_ipv4(word) {
        return true;
    }
    let trim = |piece: &str| -> String {
        piece
            .trim_matches(|c: char| matches!(c, '.' | ',' | ';' | ':' | '!' | '?'))
            .to_owned()
    };
    let check = |piece: &str| {
        // The piece, and what stands before and after each `:` and `/` in it
        // (`sw1.example.net:22`, `hwaddr:00:00:5e:00:53:01`, `example.com/x`).
        host_like(&trim(piece))
            || piece
                .match_indices([':', '/'])
                .any(|(at, _)| host_like(&trim(&piece[..at])) || host_like(&trim(&piece[at + 1..])))
    };
    check(word)
        || word
            .split(|c: char| {
                !(c.is_alphanumeric() || matches!(c, '.' | ':' | '-' | '_' | '%' | '/' | '@' | '~'))
            })
            .any(check)
}

/// `text` as one line without host data: every word that looks like it is replaced, and only
/// letters, digits, spaces and a few punctuation marks stay (no Markdown, links or mentions).
pub fn scrub(text: &str, max: usize) -> String {
    let line = crate::cleantext::one_line(text);
    let words: Vec<String> = line
        .split(' ')
        .map(|word| {
            if word_has_host_data(word) {
                REMOVED.to_owned()
            } else {
                word.chars()
                    .filter(|c| {
                        c.is_alphanumeric()
                            || matches!(
                                c,
                                '.' | ','
                                    | '/'
                                    | ':'
                                    | '('
                                    | ')'
                                    | '-'
                                    | '_'
                                    | '+'
                                    | '–'
                                    | '≥'
                                    | '≤'
                                    | ';'
                            )
                    })
                    .collect()
            }
        })
        .filter(|word: &String| !word.is_empty())
        .collect();
    crate::cleantext::ellipsize_after(&words.join(" "), max)
}

/// The title and body of a GitHub issue asking for support of an unsupported device, without
/// host data (see the module comment). Nothing is sent here.
pub fn enhancement_issue(unsupported: &Unsupported) -> (String, String) {
    let vendor = unsupported
        .vendor
        .as_deref()
        .map(|vendor| scrub(vendor, MAX_VENDOR_CHARS))
        .filter(|vendor| !vendor.is_empty() && !vendor.contains(REMOVED));
    let version = unsupported.version.as_deref().and_then(clean_version);
    let title = match (&vendor, &version) {
        (Some(vendor), Some(version)) => format!("Support for {vendor} {version}"),
        (Some(vendor), None) => format!("Support for {vendor}"),
        (None, _) => "Support for a device Patina does not recognise".to_owned(),
    };
    let reason = scrub(&unsupported.reason, MAX_REASON_CHARS);
    let body = format!(
        "## Device\n\n\
         - Vendor: {vendor}\n\
         - Software version: {version}\n\
         - Why the connection checks do not support it: {reason}\n\n\
         ## What a check profile needs\n\n\
         Read-only commands (never configuration mode) and an example of their output for:\n\n\
         - identifying the device and its software version (such as `show version`)\n\
         - the interfaces with their admin and link state\n\
         - the interface error counters\n\
         - the uptime\n\n\
         ## Notes\n\n\
         <!-- What you know about the commands of this device. If you add output, replace host \
         names, addresses, serial numbers and configuration with invented values first. -->\n\n\
         ---\n\
         Prepared by Patina {patina}. It holds no host names, addresses, serial numbers or \
         command output.\n",
        vendor = vendor.as_deref().unwrap_or("unknown"),
        version = version.as_deref().unwrap_or("unknown"),
        reason = if reason.is_empty() {
            "unknown"
        } else {
            &reason
        },
        patina = env!("CARGO_PKG_VERSION"),
    );
    (title, body)
}
