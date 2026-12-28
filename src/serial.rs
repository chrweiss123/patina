// SPDX-License-Identifier: GPL-3.0-or-later
//! Serial console profiles: which device, at which speed and framing (see
//! `docs/serial-console.md`). Opening the device and bridging it to a pane is
//! `serial_port.rs`; the application side is `serial_app.rs`.
//!
//! File: `serial.toml` beside the config file (`$XDG_CONFIG_HOME/patina/`), mode 600 in a folder
//! of mode 700, written atomically. The same small TOML subset as `config.toml`:
//!
//! ```toml
//! version = 1
//!
//! [[serial]]
//! name = "usb0"              # A-Z a-z 0-9 . - _ (it stands where a host name does)
//! device = "/dev/ttyUSB0"    # /dev/tty*, /dev/rfcomm* or a link in /dev/serial/
//! baud = 115200
//! data_bits = 8              # 5 to 8
//! parity = "none"            # none, even, odd
//! stop_bits = 1              # 1 or 2
//! flow = "none"              # none, rtscts, xonxoff
//! ```
//!
//! Reading is bounded (size, number of profiles, length of every value) and never panics. A
//! profile with a problem (an invalid name or device, a speed Linux has no constant for, a name
//! used before) is left out and counted; so are unknown keys and tables. Before Patina rewrites
//! a file with something it would drop, the file is copied to `serial.toml.bak` (or the next
//! free `.bak.N`, never over an older backup).
//!
//! A profile holds no secret: a serial console has no password of its own (the device behind it
//! may ask for one, typed into the pane like any other input).

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::config::{self, Line, Value};
use crate::hosts::{self, Connect, Host, HostSource, SourceId};
use crate::i18n::{fill, tr};

pub const FILE_NAME: &str = "serial.toml";
/// Largest file read.
pub const MAX_FILE_BYTES: u64 = 256 * 1024;
/// Most profiles kept.
pub const MAX_PROFILES: usize = 256;
/// Longest device path.
pub const MAX_DEVICE_CHARS: usize = 255;
/// The format version this Patina writes.
const VERSION: i64 = 1;
const HEADER: &str = "# Patina serial consoles (Settings → Hosts & Broadcast). Written by Patina; comments are not kept.\n";
/// Source id of the profiles in the host picker.
pub const SOURCE_SERIAL: &str = "serial";

/// The speeds Linux has a termios constant for (`B50` … `B4000000`, the common ones).
pub const BAUD_RATES: [u32; 22] = [
    300, 600, 1200, 1800, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 500000,
    576000, 921600, 1000000, 1152000, 1500000, 2000000, 3000000, 4000000,
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Parity {
    #[default]
    None,
    Even,
    Odd,
}

impl Parity {
    pub fn id(self) -> &'static str {
        match self {
            Parity::None => "none",
            Parity::Even => "even",
            Parity::Odd => "odd",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "none" => Some(Parity::None),
            "even" => Some(Parity::Even),
            "odd" => Some(Parity::Odd),
            _ => None,
        }
    }

    /// The letter of the short form (`8N1`).
    fn letter(self) -> char {
        match self {
            Parity::None => 'N',
            Parity::Even => 'E',
            Parity::Odd => 'O',
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Flow {
    #[default]
    None,
    /// Hardware flow control (RTS/CTS lines).
    RtsCts,
    /// Software flow control (XON/XOFF characters).
    XonXoff,
}

impl Flow {
    pub fn id(self) -> &'static str {
        match self {
            Flow::None => "none",
            Flow::RtsCts => "rtscts",
            Flow::XonXoff => "xonxoff",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "none" => Some(Flow::None),
            "rtscts" => Some(Flow::RtsCts),
            "xonxoff" => Some(Flow::XonXoff),
            _ => None,
        }
    }
}

/// One serial console.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    /// The name it is picked by (see `hosts::launch::validate_profile_name`).
    pub name: String,
    /// The device path (see [`valid_device`]).
    pub device: String,
    pub baud: u32,
    /// 5 to 8.
    pub data_bits: u8,
    pub parity: Parity,
    /// 1 or 2.
    pub stop_bits: u8,
    pub flow: Flow,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            name: String::new(),
            device: String::new(),
            baud: 115200,
            data_bits: 8,
            parity: Parity::None,
            stop_bits: 1,
            flow: Flow::None,
        }
    }
}

impl Profile {
    /// What is wrong with the profile (an English text for `tr`), `None` when it can be used.
    pub fn problem(&self) -> Option<&'static str> {
        if !hosts::launch::validate_profile_name(&self.name) {
            Some("invalid name (letters, digits, “.”, “-” and “_”, not starting with “-”)")
        } else if !valid_device(&self.device) {
            Some("invalid device (/dev/tty*, /dev/rfcomm* or a link in /dev/serial/)")
        } else if !BAUD_RATES.contains(&self.baud) {
            Some("unsupported baud rate")
        } else if !(5..=8).contains(&self.data_bits) || !(1..=2).contains(&self.stop_bits) {
            Some("invalid framing (data bits 5 to 8, stop bits 1 or 2)")
        } else {
            None
        }
    }

    /// The framing in its usual short form, such as `8N1`.
    pub fn framing(&self) -> String {
        format!(
            "{}{}{}",
            self.data_bits,
            self.parity.letter(),
            self.stop_bits
        )
    }

    /// The profile as one line of the settings editor: `name device baud framing flow`.
    pub fn line(&self) -> String {
        format!(
            "{} {} {} {} {}",
            self.name,
            self.device,
            self.baud,
            self.framing(),
            self.flow.id()
        )
    }
}

/// Whether `device` may be opened as a serial console: an absolute path of at most
/// [`MAX_DEVICE_CHARS`] characters from `A-Z a-z 0-9 . _ - : + @ /`, without empty or `.` parts
/// and without `..` anywhere (not even inside a name), that is `/dev/tty<name>`, `/dev/rfcomm<name>` or below `/dev/serial/` (the stable
/// `by-id` and `by-path` links). Other devices (disks, the terminals of others in `/dev/pts/`)
/// are never opened from a profile.
pub fn valid_device(device: &str) -> bool {
    let Some(rest) = device.strip_prefix("/dev/") else {
        return false;
    };
    let chars_ok = device.len() <= MAX_DEVICE_CHARS
        && device.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':' | b'+' | b'@' | b'/')
        });
    let parts_ok =
        !rest.contains("..") && rest.split('/').all(|part| !part.is_empty() && part != ".");
    let place_ok = match rest.split_once('/') {
        None => {
            (rest.len() > 3 && rest.starts_with("tty"))
                || (rest.len() > 6 && rest.starts_with("rfcomm"))
        }
        Some((dir, _)) => dir == "serial",
    };
    chars_ok && parts_ok && place_ok
}

/// The baud rate of a text: one of [`BAUD_RATES`], in plain digits.
fn baud_of(text: &str) -> Option<u32> {
    if text.is_empty() || text.len() > 7 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|baud| BAUD_RATES.contains(baud))
}

/// One line of the settings editor: `name device [baud] [framing] [flow]`, separated by spaces;
/// defaults 115200, `8N1`, `none`. The error is a text for the user.
pub fn parse_line(line: &str) -> Result<Profile, String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let [name, device, rest @ ..] = words.as_slice() else {
        return Err(tr("expected a name and a device").to_owned());
    };
    if rest.len() > 3 {
        return Err(tr("too many values").to_owned());
    }
    let mut profile = Profile {
        name: (*name).to_owned(),
        device: (*device).to_owned(),
        ..Profile::default()
    };
    for word in rest {
        if let Some(baud) = baud_of(word) {
            profile.baud = baud;
        } else if let Some(flow) = Flow::from_id(&word.to_ascii_lowercase()) {
            profile.flow = flow;
        } else if let Some((bits, parity, stop)) = framing_of(word) {
            profile.data_bits = bits;
            profile.parity = parity;
            profile.stop_bits = stop;
        } else {
            return Err(fill(
                tr("not a baud rate, framing (such as 8N1) or flow control: {value}"),
                &[("value", &hosts::printable_max(word, 20))],
            ));
        }
    }
    match profile.problem() {
        Some(problem) => Err(tr(problem).to_owned()),
        None => Ok(profile),
    }
}

/// `8N1` and the like: data bits 5 to 8, parity `N`/`E`/`O`, stop bits 1 or 2.
fn framing_of(word: &str) -> Option<(u8, Parity, u8)> {
    let bytes = word.as_bytes();
    let [bits @ b'5'..=b'8', parity, stop @ b'1'..=b'2'] = bytes else {
        return None;
    };
    let parity = match parity.to_ascii_uppercase() {
        b'N' => Parity::None,
        b'E' => Parity::Even,
        b'O' => Parity::Odd,
        _ => return None,
    };
    Some((bits - b'0', parity, stop - b'0'))
}

/// The result of reading a profiles file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    /// The usable profiles, in file order, each name once (compared without regard to case).
    pub profiles: Vec<Profile>,
    /// Lines, keys, tables and profiles that were left out (a rewrite would drop them).
    pub dropped: usize,
    /// The file is from a newer Patina (a higher version).
    pub newer: bool,
}

/// Reads the text of a profiles file. Never fails and never panics.
pub fn parse(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    let mut current: Option<(Profile, bool)> = None;
    let mut in_profile = false;
    let mut top = true;
    let finish = |current: &mut Option<(Profile, bool)>, parsed: &mut Parsed| {
        let Some((profile, broken)) = current.take() else {
            return;
        };
        let duplicate = parsed
            .profiles
            .iter()
            .any(|known| known.name.eq_ignore_ascii_case(&profile.name));
        if broken
            || duplicate
            || profile.problem().is_some()
            || parsed.profiles.len() >= MAX_PROFILES
        {
            parsed.dropped += 1;
        } else {
            parsed.profiles.push(profile);
        }
    };
    for line in text.strip_prefix('\u{feff}').unwrap_or(text).lines() {
        match config::parse_line(line) {
            Some(Line::Blank) => {}
            Some(Line::TableArray(name)) if name == "serial" => {
                finish(&mut current, &mut parsed);
                current = Some((Profile::default(), false));
                in_profile = true;
                top = false;
            }
            Some(Line::TableArray(_) | Line::Table(_)) => {
                finish(&mut current, &mut parsed);
                in_profile = false;
                top = false;
                parsed.dropped += 1;
            }
            Some(Line::Pair(key, value)) if top => match (key.as_str(), value) {
                ("version", Value::Int(VERSION)) => {}
                ("version", Value::Int(number)) if number > VERSION => {
                    parsed.newer = true;
                    parsed.dropped += 1;
                }
                _ => parsed.dropped += 1,
            },
            Some(Line::Pair(key, value)) if in_profile => {
                if let Some((profile, broken)) = current.as_mut() {
                    if !profile_pair(profile, &key, value) {
                        // An unknown key is dropped; a known one with a wrong value refuses
                        // the profile (a wrong speed must not silently become the default).
                        parsed.dropped += 1;
                        *broken |= matches!(
                            key.as_str(),
                            "name"
                                | "device"
                                | "baud"
                                | "data_bits"
                                | "parity"
                                | "stop_bits"
                                | "flow"
                        );
                    }
                }
            }
            Some(Line::Pair(..)) => {}
            Some(Line::ArrayStart(..)) | None => {
                parsed.dropped += 1;
                if let Some((_, broken)) = current.as_mut() {
                    *broken = true;
                }
            }
        }
    }
    finish(&mut current, &mut parsed);
    parsed
}

/// One key of a profile; `false` when it is unknown or its value does not fit.
fn profile_pair(profile: &mut Profile, key: &str, value: Value) -> bool {
    let small = |number: i64| u8::try_from(number).ok();
    match (key, value) {
        ("name", Value::Str(text)) if text.len() <= 253 => profile.name = text,
        ("device", Value::Str(text)) if text.len() <= MAX_DEVICE_CHARS => profile.device = text,
        ("baud", Value::Int(number)) => match u32::try_from(number) {
            Ok(baud) if BAUD_RATES.contains(&baud) => profile.baud = baud,
            _ => return false,
        },
        ("data_bits", Value::Int(number)) => match small(number) {
            Some(bits @ 5..=8) => profile.data_bits = bits,
            _ => return false,
        },
        ("stop_bits", Value::Int(number)) => match small(number) {
            Some(bits @ 1..=2) => profile.stop_bits = bits,
            _ => return false,
        },
        ("parity", Value::Str(text)) => match Parity::from_id(&text) {
            Some(parity) => profile.parity = parity,
            None => return false,
        },
        ("flow", Value::Str(text)) => match Flow::from_id(&text) {
            Some(flow) => profile.flow = flow,
            None => return false,
        },
        _ => return false,
    }
    true
}

/// The file content for `profiles` (the usable ones, at most [`MAX_PROFILES`]). `parse` reads
/// it back unchanged.
pub fn serialize(profiles: &[Profile]) -> String {
    use config::quote;
    let mut out = format!("{HEADER}version = {VERSION}\n");
    for profile in profiles
        .iter()
        .filter(|profile| profile.problem().is_none())
        .take(MAX_PROFILES)
    {
        out += "\n[[serial]]\n";
        out.push_str(&format!("name = {}\n", quote(&profile.name)));
        out.push_str(&format!("device = {}\n", quote(&profile.device)));
        out.push_str(&format!("baud = {}\n", profile.baud));
        out.push_str(&format!("data_bits = {}\n", profile.data_bits));
        out.push_str(&format!("parity = {}\n", quote(profile.parity.id())));
        out.push_str(&format!("stop_bits = {}\n", profile.stop_bits));
        out.push_str(&format!("flow = {}\n", quote(profile.flow.id())));
    }
    out
}

/// The real file. In tests: `None` (see `hosts::files::config_file`).
pub fn default_path() -> Option<PathBuf> {
    hosts::files::config_file(FILE_NAME)
}

/// Reads the profiles at `path`; a missing file holds none. The error is a text for the user.
pub fn load(path: &Path) -> Result<Parsed, String> {
    match hosts::files::read_bounded(path, MAX_FILE_BYTES) {
        Ok(Some(text)) => Ok(parse(&text)),
        Ok(None) => Ok(Parsed::default()),
        Err(err) => Err(hosts::read_error(path, err)),
    }
}

/// Writes `profiles` (atomic, mode 600, folder 700). A file with something the rewrite would
/// drop is copied to a new `serial.toml.bak[.N]` first: `Ok(Some(notice))` then says so. A
/// file that cannot be read is never overwritten.
pub fn save(path: &Path, profiles: &[Profile]) -> Result<Option<String>, String> {
    let mut notice = None;
    match hosts::files::read_bounded(path, MAX_FILE_BYTES) {
        Ok(Some(text)) if parse(&text).dropped > 0 => {
            let backup = crate::formats::lossy_backup(path, text.as_bytes())
                .map_err(|(backup, err)| hosts::write_error(&backup, err))?;
            notice = Some(fill(
                tr("The serial consoles file had content Patina could not keep; the previous version was saved as {path}."),
                &[("path", &backup.display().to_string())],
            ));
        }
        Ok(_) => {}
        Err(err) => return Err(hosts::read_error(path, err)),
    }
    config::write_atomic(path, |out| out.write_all(serialize(profiles).as_bytes()))
        .map_err(|err| hosts::write_error(path, err))?;
    Ok(notice)
}

/// The profile called `name` (without regard to case).
pub fn find<'a>(profiles: &'a [Profile], name: &str) -> Option<&'a Profile> {
    profiles
        .iter()
        .find(|profile| profile.name.eq_ignore_ascii_case(name))
}

/// The serial devices present now, for the hint on the settings page: `/dev/ttyUSB*`,
/// `/dev/ttyACM*` and the links in `/dev/serial/by-id/`, sorted, at most 32. (`/dev/ttyS*`
/// always exist, wired or not: they are not listed, but a profile may name them.)
pub fn present_devices() -> Vec<String> {
    let mut found = Vec::new();
    let mut scan = |dir: &str, keep: &dyn Fn(&str) -> bool| {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten().take(1024) {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = format!("{dir}/{name}");
            if keep(&name) && valid_device(&path) {
                found.push(path);
            }
        }
    };
    scan("/dev", &|name| {
        name.starts_with("ttyUSB") || name.starts_with("ttyACM")
    });
    scan("/dev/serial/by-id", &|_| true);
    found.sort();
    found.truncate(32);
    found
}

/// The serial profiles as hosts of the picker and the cockpit (source "Serial").
pub struct Source {
    path: Option<PathBuf>,
}

impl Source {
    pub fn new() -> Self {
        Self {
            path: default_path(),
        }
    }

    #[cfg(test)]
    pub fn with_path(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }
}

impl HostSource for Source {
    fn id(&self) -> &str {
        SOURCE_SERIAL
    }

    fn label(&self) -> String {
        tr("Serial consoles").to_owned()
    }

    fn load(&self) -> Result<Vec<Host>, String> {
        let Some(path) = &self.path else {
            return Ok(Vec::new());
        };
        Ok(load(path)?
            .profiles
            .into_iter()
            .map(|profile| Host {
                name: profile.name,
                user: None,
                source: source_id(),
                connect: Connect::Serial,
            })
            .collect())
    }
}

/// The source of serial profiles in a host's `source`.
pub fn source_id() -> SourceId {
    SourceId::Other {
        id: SOURCE_SERIAL.to_owned(),
        label: tr("Serial").to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;

    /// The example of the documentation (also the fuzz seed).
    const EXAMPLE: &str = include_str!("../fuzz/corpus/serial_profile/serial-seed");

    fn profile(name: &str, device: &str) -> Profile {
        Profile {
            name: name.to_owned(),
            device: device.to_owned(),
            ..Profile::default()
        }
    }

    #[test]
    fn the_example_reads_and_round_trips() {
        let parsed = parse(EXAMPLE);
        assert_eq!(parsed.dropped, 0, "{parsed:?}");
        assert!(!parsed.newer);
        assert_eq!(parsed.profiles.len(), 2);
        let cisco = &parsed.profiles[1];
        assert_eq!(cisco.name, "cisco-sw1");
        assert_eq!(
            cisco.device,
            "/dev/serial/by-id/usb-FTDI_FT232R_USB_UART_A50285BI-if00-port0"
        );
        assert_eq!(
            (cisco.baud, cisco.framing(), cisco.flow),
            (9600, "7E2".to_owned(), Flow::RtsCts)
        );
        let written = serialize(&parsed.profiles);
        let again = parse(&written);
        assert_eq!(again.profiles, parsed.profiles);
        assert_eq!(again.dropped, 0);
        assert_eq!(serialize(&again.profiles), written);
    }

    #[test]
    fn devices() {
        for good in [
            "/dev/ttyUSB0",
            "/dev/ttyACM12",
            "/dev/ttyS0",
            "/dev/ttyAMA0",
            "/dev/rfcomm0",
            "/dev/serial/by-id/usb-FTDI_FT232R_USB_UART_A50285BI-if00-port0",
            "/dev/serial/by-path/pci-0000:00:14.0-usb-0:1:1.0-port0",
        ] {
            assert!(valid_device(good), "{good}");
        }
        for bad in [
            "",
            "ttyUSB0",
            "/dev/tty",
            "/dev/sda",
            "/dev/pts/3",
            "/dev/../etc/passwd",
            "/dev/serial/../sda",
            "/dev/serial/by-id/usb-F...T",
            "/dev/serial/by-id/",
            "/dev/serial//x",
            "/dev/ttyUSB0 ",
            "/dev/tty USB0",
            "/dev/ttyUSB0\n",
            "/dev/ttyÜ",
            "/dev/ttyUSB0;rm",
            "/dev/rfcomm",
            "/tmp/ttyUSB0",
            &format!("/dev/tty{}", "x".repeat(250)),
        ] {
            assert!(!valid_device(bad), "{bad:?}");
        }
    }

    #[test]
    fn editor_lines() {
        let usb = parse_line("usb0 /dev/ttyUSB0").unwrap();
        assert_eq!(usb, profile("usb0", "/dev/ttyUSB0"));
        assert_eq!(usb.line(), "usb0 /dev/ttyUSB0 115200 8N1 none");
        let sw = parse_line("  sw1   /dev/ttyS0 9600 7e2 RtsCts ").unwrap();
        assert_eq!(
            (sw.baud, sw.data_bits, sw.parity, sw.stop_bits, sw.flow),
            (9600, 7, Parity::Even, 2, Flow::RtsCts)
        );
        assert_eq!(parse_line(&sw.line()).unwrap(), sw);
        for bad in [
            "",
            "usb0",
            "usb0 /dev/sda",
            "-x /dev/ttyUSB0",
            "a:b /dev/ttyUSB0",
            "usb0 /dev/ttyUSB0 12345",
            "usb0 /dev/ttyUSB0 9N1",
            "usb0 /dev/ttyUSB0 8X1",
            "usb0 /dev/ttyUSB0 8N3",
            "usb0 /dev/ttyUSB0 115200 8N1 none extra",
            "usb0 /dev/ttyUSB0 +9600",
        ] {
            assert!(parse_line(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn problems_cost_only_their_profile() {
        let text = "\
version = 1
top = true

[[serial]]
name = \"ok\"
device = \"/dev/ttyUSB0\"
color = \"red\"

[[serial]]
name = \"OK\"
device = \"/dev/ttyUSB1\"

[[serial]]
name = \"slow\"
device = \"/dev/ttyUSB2\"
baud = 12345

[[serial]]
name = \"disk\"
device = \"/dev/sda\"

[[serial]]
name = \"broken\"
device = \"/dev/ttyUSB3\"
this is not toml

[other]
name = \"x\"

[[serial]]
name = \"last\"
device = \"/dev/ttyACM0\"
parity = \"odd\"
";
        let parsed = parse(text);
        let names: Vec<&str> = parsed.profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["ok", "last"]);
        // top, color, OK (twice), slow (key and profile), disk, broken (line and profile), other.
        assert!(parsed.dropped >= 8, "{parsed:?}");
        assert_eq!(parsed.profiles[1].parity, Parity::Odd);
        assert!(parse("version = 2\n").newer);
    }

    #[test]
    fn limits() {
        let mut text = String::from("version = 1\n");
        for index in 0..MAX_PROFILES + 5 {
            text.push_str(&format!(
                "[[serial]]\nname = \"p{index}\"\ndevice = \"/dev/ttyUSB{index}\"\n"
            ));
        }
        let parsed = parse(&text);
        assert_eq!(parsed.profiles.len(), MAX_PROFILES);
        assert_eq!(parsed.dropped, 5);
        // Too long values and garbage never panic.
        let long = format!(
            "[[serial]]\nname = \"{}\"\ndevice = \"/dev/ttyUSB0\"\n",
            "a".repeat(300)
        );
        assert!(parse(&long).profiles.is_empty());
        for garbage in [
            "[[",
            "[[serial]]\nbaud = 99999999999999999999\n",
            "\u{feff}",
            "\0\n=\n",
        ] {
            let _ = parse(garbage);
        }
    }

    #[test]
    fn saving_is_private_and_keeps_a_backup_of_what_it_drops() {
        let temp = TempDir::new();
        let path = temp.0.join("patina").join(FILE_NAME);
        assert_eq!(load(&path).unwrap(), Parsed::default());
        let profiles = vec![profile("usb0", "/dev/ttyUSB0")];
        assert_eq!(save(&path, &profiles).unwrap(), None);
        assert_eq!(crate::hosts::files::test_support::mode(&path), 0o600);
        assert_eq!(load(&path).unwrap().profiles, profiles);
        // A file with an unknown key is copied away before the rewrite.
        std::fs::write(
            &path,
            "version = 1\n[[serial]]\nname = \"a\"\ndevice = \"/dev/ttyS0\"\nx = 1\n",
        )
        .unwrap();
        let notice = save(&path, &profiles).unwrap().expect("backed up");
        assert!(notice.contains("serial.toml.bak"), "{notice}");
        let backup =
            std::fs::read_to_string(temp.0.join("patina").join("serial.toml.bak")).unwrap();
        assert!(backup.contains("x = 1"));
        // A second such save never overwrites that backup: the next free name.
        std::fs::write(
            &path,
            "version = 1\n[[serial]]\nname = \"a\"\ndevice = \"/dev/ttyS0\"\ny = 2\n",
        )
        .unwrap();
        let notice = save(&path, &profiles).unwrap().expect("backed up");
        assert!(notice.contains("serial.toml.bak.2"), "{notice}");
        let dir = temp.0.join("patina");
        assert!(std::fs::read_to_string(dir.join("serial.toml.bak"))
            .unwrap()
            .contains("x = 1"));
        assert!(std::fs::read_to_string(dir.join("serial.toml.bak.2"))
            .unwrap()
            .contains("y = 2"));
        // A file that cannot be read is never overwritten.
        std::fs::write(&path, b"\xff\xfe").unwrap();
        assert!(save(&path, &profiles).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"\xff\xfe");
    }

    #[test]
    fn profiles_are_hosts_of_their_own_source() {
        let temp = TempDir::new();
        let path = temp.0.join(FILE_NAME);
        save(&path, &[profile("usb0", "/dev/ttyUSB0")]).unwrap();
        let hosts = Source::with_path(path).load().unwrap();
        assert_eq!(hosts.len(), 1);
        assert_eq!(
            (hosts[0].name.as_str(), hosts[0].connect),
            ("usb0", Connect::Serial)
        );
        assert!(
            Source::new().load().unwrap().is_empty(),
            "tests never read the real file"
        );
        assert!(find(&[profile("USB0", "/dev/ttyUSB0")], "usb0").is_some());
    }
}
