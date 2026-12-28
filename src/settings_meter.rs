// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Performance meter" page of the settings dialog: the switch, the interval and the zone
//! of the clock; which values are shown and in which order; their thresholds; and where the
//! values come from (VPN and network interfaces, disk, mount point, sensor, graphics card); and
//! display names of the VPN tunnels found on this computer.
//!
//! Switches, order and thresholds apply at once; the text fields after a pause in typing,
//! when the page is left and when the dialog closes, like the other pages.

use crate::present_view::text;
use std::time::Instant;

use iced::widget::{button, container, row};
use iced::{Alignment, Element, Length, Subscription};

use crate::clock::ClockZone;
use crate::config::{
    meter_name_ok, vpn_name_ok, MeterSettings, Settings, VpnName, MAX_METER_PATTERNS,
    MAX_VPN_NAMES, MAX_VPN_NAME_CHARS,
};
use crate::focus::{self, Spec};
use crate::i18n::{fill, tr};
use crate::icons::{self, Glyph};
use crate::meter::collect::{gpu_cards, temp_sensors, VENDOR_AMD, VENDOR_INTEL, VENDOR_NVIDIA};
use crate::meter::fs::{Fs, RealFs};
use crate::meter::vpn::{self, Kind, Tunnel};
use crate::meter::{self, view as meter_view, Item, INTERVAL_MS, MAX_ITEMS};
use crate::settings_pages::{
    advanced, button_of, muted, page, section, setting, step_targets, stepper, switch_with,
    SaveTimer,
};
use crate::settings_ui::{Category, Message};
use crate::theme::{self, dim, ButtonKind};

const FIELD_WIDTH: f32 = 260.0;
const NAME_WIDTH: f32 = 180.0;

/// The focus ids of the fields of "VPN names", one per row.
const NAME_IDS: [&str; MAX_VPN_NAMES] = [
    "meter-vpn-name-0",
    "meter-vpn-name-1",
    "meter-vpn-name-2",
    "meter-vpn-name-3",
    "meter-vpn-name-4",
    "meter-vpn-name-5",
    "meter-vpn-name-6",
    "meter-vpn-name-7",
    "meter-vpn-name-8",
    "meter-vpn-name-9",
    "meter-vpn-name-10",
    "meter-vpn-name-11",
    "meter-vpn-name-12",
    "meter-vpn-name-13",
    "meter-vpn-name-14",
    "meter-vpn-name-15",
];

/// A row of "VPN names": a tunnel found on this computer, or a configured name whose
/// interface is not there now.
#[derive(Clone, Debug, PartialEq)]
struct NameRow {
    /// The interface, or the configured pattern.
    pattern: String,
    /// Type and state of the tunnel found; `None` for a configured name without one.
    tunnel: Option<(Kind, bool)>,
    /// The typed display name.
    text: String,
}

/// The text fields of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Vpn,
    Net,
    Disk,
    Mount,
    Temp,
    Gpu,
    /// The time zones of the extra clocks.
    Zones,
}

impl Field {
    const ALL: [Field; 7] = [
        Field::Vpn,
        Field::Net,
        Field::Disk,
        Field::Mount,
        Field::Temp,
        Field::Gpu,
        Field::Zones,
    ];

    fn id(self) -> &'static str {
        match self {
            Field::Vpn => "meter-vpn",
            Field::Net => "meter-net",
            Field::Disk => "meter-disk",
            Field::Mount => "meter-mount",
            Field::Temp => "meter-temp",
            Field::Gpu => "meter-gpu",
            Field::Zones => "meter-zones",
        }
    }

    /// The field's text for `settings`.
    fn text_of(self, settings: &MeterSettings) -> String {
        match self {
            Field::Vpn => settings.vpn_interfaces.join(", "),
            Field::Net => settings.net_interfaces.join(", "),
            Field::Disk => settings.disk_device.clone(),
            Field::Mount => settings.mount.clone(),
            Field::Temp => settings.temp_sensor.clone(),
            Field::Gpu => settings.gpu_card.clone(),
            Field::Zones => meter::items(settings)
                .iter()
                .filter_map(|item| match item {
                    Item::Zone(name) => Some(name.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(", "),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Enabled(bool),
    IntervalMs(u32),
    Clock(ClockZone),
    /// Show or hide an item (by its id).
    Show(String, bool),
    /// Move a shown item one place up (`true`) or down.
    Move(String, bool),
    /// Warn and critical threshold of an item.
    Threshold(String, f32, f32),
    Text(Field, String),
    /// Count tun/tap and WireGuard interfaces as VPN whatever their name.
    VpnByType(bool),
    /// The display name typed for an interface (or pattern) of "VPN names".
    Name(String, String),
    /// "Look again": read the tunnels anew.
    Rescan,
    /// Show or hide the header bar entries of a plugin (by its name); the names of the installed
    /// plugins (the others leave the list).
    ShowPlugin(String, bool, std::sync::Arc<[String]>),
    /// Timer while a text edit waits to be applied.
    Tick(Instant),
}

#[derive(Default)]
pub struct State {
    texts: [String; 7],
    /// Which of `texts` were typed in since they were last applied: only those are applied,
    /// so a field the user did not touch never undoes a change made to the file outside.
    edited: [bool; 7],
    /// Whether a display name of "VPN names" was typed since the names were last applied.
    names_edited: bool,
    /// Whether every zone typed into "More time zones" is in the database (checked on typing,
    /// not while drawing).
    zones_ok: bool,
    /// When the text edits are applied (an edit waits while it is pending).
    pub save: SaveTimer,
    /// What this machine has (read when the page opens).
    interfaces: Vec<String>,
    sensors: Vec<String>,
    cards: Vec<(String, u16)>,
    tunnels: Vec<Tunnel>,
    names: Vec<NameRow>,
}

impl State {
    pub fn new() -> Self {
        Self::default()
    }

    /// The page is shown: fill the fields and look at what this machine has (names only; no
    /// sensor is read).
    pub fn open(&mut self, settings: &Settings) {
        self.open_with(settings, &RealFs);
    }

    fn open_with(&mut self, settings: &Settings, fs: &dyn Fs) {
        let mut interfaces = fs.list("/sys/class/net");
        interfaces.retain(|name| name != "lo" && meter::IfName::new(name).is_some());
        interfaces.sort();
        interfaces.truncate(32);
        self.interfaces = interfaces;
        self.sensors = temp_sensors(fs);
        self.cards = gpu_cards(fs);
        self.tunnels = detect_tunnels(fs, &settings.meter);
        self.load(settings);
    }

    /// "Look again": the tunnels of this computer anew (a VPN connected since the page opened).
    fn rescan_with(&mut self, settings: &Settings, fs: &dyn Fs) {
        self.tunnels = detect_tunnels(fs, &settings.meter);
        self.names = name_rows(&self.tunnels, &settings.meter.vpn_names);
    }

    fn load(&mut self, settings: &Settings) {
        for (slot, field) in self.texts.iter_mut().zip(Field::ALL) {
            *slot = field.text_of(&settings.meter);
        }
        self.names = name_rows(&self.tunnels, &settings.meter.vpn_names);
        self.edited = [false; 7];
        self.zones_ok = true;
        self.names_edited = false;
        self.save.clear();
    }

    /// The config file changed from outside: show it unless the user is typing.
    pub fn settings_reloaded(&mut self, settings: &Settings) {
        if !self.save.pending() {
            self.load(settings);
        }
    }

    /// The settings with the pending text edits, if they change something. Text that cannot
    /// be used keeps the old value (the field shows a hint).
    pub fn flush(&mut self, current: &Settings) -> Option<Settings> {
        if !self.save.take() {
            return None;
        }
        let edited = std::mem::take(&mut self.edited);
        let names_edited = std::mem::take(&mut self.names_edited);
        let mut settings = current.clone();
        let meter = &mut settings.meter;
        for ((text, field), _) in self
            .texts
            .iter()
            .zip(Field::ALL)
            .zip(edited)
            .filter(|(_, edited)| *edited)
        {
            match field {
                Field::Vpn => {
                    if let Some(list) = patterns(text) {
                        meter.vpn_interfaces = list;
                    }
                }
                Field::Net => {
                    if let Some(list) = patterns(text) {
                        meter.net_interfaces = list;
                    }
                }
                Field::Zones => {
                    if let Some(names) = zones(text, &zone_exists) {
                        set_zones(meter, &names);
                    }
                }
                Field::Mount => {
                    if mount_ok(text) {
                        meter.mount = text.trim().to_owned();
                    }
                }
                Field::Disk | Field::Temp | Field::Gpu => {
                    let text = text.trim();
                    if text.is_empty() || meter_name_ok(text) {
                        let slot = match field {
                            Field::Disk => &mut meter.disk_device,
                            Field::Temp => &mut meter.temp_sensor,
                            _ => &mut meter.gpu_card,
                        };
                        *slot = text.to_owned();
                    }
                }
            }
        }
        if names_edited {
            apply_names(&mut meter.vpn_names, &self.names);
        }
        (settings != *current).then_some(settings)
    }

    /// A timer exists only while an edit waits to be applied.
    pub fn subscription(&self) -> Subscription<Msg> {
        self.save.subscription(Msg::Tick)
    }

    /// Handles a page message; returns new settings to apply, if any.
    pub fn update(&mut self, msg: Msg, current: &Settings) -> Option<Settings> {
        let change = |change: &dyn Fn(&mut MeterSettings), this: &mut Self| {
            let mut settings = this.flush(current).unwrap_or_else(|| current.clone());
            change(&mut settings.meter);
            (settings != *current).then_some(settings)
        };
        match msg {
            Msg::Enabled(on) => change(&|m| m.enabled = on, self),
            Msg::IntervalMs(ms) => change(
                &|m| m.interval_ms = ms.clamp(INTERVAL_MS.1, INTERVAL_MS.2),
                self,
            ),
            Msg::Clock(zone) => change(&|m| m.clock = zone, self),
            Msg::Show(id, on) => change(&|m| show(m, &id, on), self),
            Msg::Move(id, up) => change(&|m| move_item(m, &id, up), self),
            Msg::Threshold(id, warn, crit) => change(&|m| set_threshold(m, &id, warn, crit), self),
            Msg::VpnByType(on) => change(&|m| m.vpn_by_type = on, self),
            Msg::ShowPlugin(name, on, installed) => {
                change(&|m| show_plugin(m, &name, on, &installed), self)
            }
            Msg::Name(pattern, text) => {
                if let Some(row) = self.names.iter_mut().find(|row| row.pattern == pattern) {
                    row.text = text;
                    self.names_edited = true;
                }
                self.save.touch();
                None
            }
            Msg::Rescan => {
                let flushed = self.flush(current);
                self.rescan_with(flushed.as_ref().unwrap_or(current), &RealFs);
                flushed
            }
            Msg::Text(field, text) => {
                if field == Field::Zones {
                    self.zones_ok = zones(&text, &zone_exists).is_some();
                }
                if let Some(index) = Field::ALL.iter().position(|f| *f == field) {
                    self.texts[index] = text;
                    self.edited[index] = true;
                }
                self.save.touch();
                None
            }
            Msg::Tick(now) if self.save.due(now) => self.flush(current),
            Msg::Tick(_) => None,
        }
    }
}

/// The tunnels as the meter finds them with `settings`.
fn detect_tunnels(fs: &dyn Fs, settings: &MeterSettings) -> Vec<Tunnel> {
    vpn::detect(fs, &settings.vpn_interfaces, settings.vpn_by_type)
}

/// The rows of "VPN names": the tunnels found, then the configured names of interfaces (or
/// patterns) not among them; at most one per field id.
fn name_rows(tunnels: &[Tunnel], names: &[VpnName]) -> Vec<NameRow> {
    let typed = |pattern: &str| {
        names
            .iter()
            .find(|entry| entry.pattern == pattern)
            .map(|entry| entry.name.clone())
            .unwrap_or_default()
    };
    let mut rows: Vec<NameRow> = tunnels
        .iter()
        .map(|tunnel| NameRow {
            pattern: tunnel.name.clone(),
            tunnel: Some((tunnel.kind, tunnel.up)),
            text: typed(&tunnel.name),
        })
        .collect();
    for entry in names {
        if !rows.iter().any(|row| row.pattern == entry.pattern) {
            rows.push(NameRow {
                pattern: entry.pattern.clone(),
                tunnel: None,
                text: entry.name.clone(),
            });
        }
    }
    rows.truncate(NAME_IDS.len());
    rows
}

/// `names` with the typed names of `rows`: an empty field removes the entry, a name that cannot
/// be used keeps the old one, a new one goes to the end (while there is room).
fn apply_names(names: &mut Vec<VpnName>, rows: &[NameRow]) {
    for row in rows {
        let text = row.text.trim();
        let at = names.iter().position(|entry| entry.pattern == row.pattern);
        if text.is_empty() {
            if let Some(at) = at {
                names.remove(at);
            }
        } else if vpn_name_ok(text) {
            match at {
                Some(at) => names[at].name = text.to_owned(),
                None if names.len() < MAX_VPN_NAMES => names.push(VpnName {
                    pattern: row.pattern.clone(),
                    name: text.to_owned(),
                }),
                None => {}
            }
        }
    }
}

/// Comma-separated interface patterns; `None` if one cannot be used.
fn patterns(text: &str) -> Option<Vec<String>> {
    let list: Vec<String> = text
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect();
    (list.len() <= MAX_METER_PATTERNS && list.iter().all(|p| meter_name_ok(p))).then_some(list)
}

/// The most extra time zone clocks.
const MAX_ZONES: usize = 8;

/// The zone names of the "More time zones" field (commas or spaces between them), if every one
/// is in the time zone database (`exists`).
fn zones(text: &str, exists: &dyn Fn(&str) -> bool) -> Option<Vec<String>> {
    let mut names: Vec<String> = Vec::new();
    for name in text.split([',', ' ']).filter(|name| !name.is_empty()) {
        meter::ZoneName::new(name).filter(|_| exists(name))?;
        if !names.iter().any(|known| known == name) {
            names.push(name.to_owned());
        }
    }
    (names.len() <= MAX_ZONES).then_some(names)
}

/// Whether the system's time zone database has a usable zone `name`.
fn zone_exists(name: &str) -> bool {
    crate::tzif::load(name).is_some()
}

/// Shows a clock for each of `names` (new ones at the end) and none for other zones.
fn set_zones(settings: &mut MeterSettings, names: &[String]) {
    let mut ids = shown_ids(settings);
    ids.retain(|id| {
        id.strip_prefix("tz:")
            .is_none_or(|name| names.iter().any(|n| n == name))
    });
    for name in names {
        let id = format!("tz:{name}");
        if !ids.contains(&id) && ids.len() < MAX_ITEMS {
            ids.push(id);
        }
    }
    settings.items = ids;
}

fn mount_ok(text: &str) -> bool {
    let text = text.trim();
    text.starts_with('/') && meter_name_ok(text)
}

/// The shown items as ids, the defaults if the list is empty.
fn shown_ids(settings: &MeterSettings) -> Vec<String> {
    meter::items(settings).iter().map(Item::id).collect()
}

fn show(settings: &mut MeterSettings, id: &str, on: bool) {
    let mut ids = shown_ids(settings);
    if on {
        if !ids.iter().any(|shown| shown == id) && ids.len() < MAX_ITEMS {
            ids.push(id.to_owned());
        }
    } else if ids.len() > 1 {
        // The last value stays: an empty list means the defaults (the meter itself is switched
        // off with "Show the performance meter").
        ids.retain(|shown| shown != id);
    }
    settings.items = ids;
}

fn show_plugin(settings: &mut MeterSettings, name: &str, on: bool, installed: &[String]) {
    // Names of removed plugins go, so they never fill the list.
    settings
        .hidden_plugins
        .retain(|hidden| hidden != name && installed.contains(hidden));
    if !on && settings.hidden_plugins.len() < crate::config::MAX_HIDDEN_PLUGINS {
        settings.hidden_plugins.push(name.to_owned());
    }
}

fn move_item(settings: &mut MeterSettings, id: &str, up: bool) {
    let mut ids = shown_ids(settings);
    if let Some(index) = ids.iter().position(|shown| shown == id) {
        let other = if up {
            index.checked_sub(1)
        } else {
            Some(index + 1).filter(|i| *i < ids.len())
        };
        if let Some(other) = other {
            ids.swap(index, other);
        }
    }
    settings.items = ids;
}

/// Stores the thresholds of `id`; equal to the defaults they are dropped (only changes are kept).
fn set_threshold(settings: &mut MeterSettings, id: &str, warn: f32, crit: f32) {
    let Some(defaults) = Item::from_id(id).and_then(|item| item.default_thresholds()) else {
        return;
    };
    settings.thresholds.retain(|(key, _, _)| key != id);
    let same = (warn - defaults.0).abs() < 1e-4 && (crit - defaults.1).abs() < 1e-4;
    if !same {
        settings.thresholds.push((id.to_owned(), warn, crit));
    }
}

/// Step, highest value and decimals of an item's threshold steppers.
fn threshold_steps(item: Item) -> (f32, f32, usize) {
    match item {
        Item::Load1 | Item::Load5 | Item::Load15 => (0.1, 10.0, 1),
        Item::Temp | Item::GpuTemp => (5.0, 120.0, 0),
        Item::SelfRam => (128.0, 65_536.0, 0),
        Item::SelfCpu => (10.0, 999.0, 0),
        _ => (5.0, 100.0, 0),
    }
}

fn threshold_unit(item: Item) -> Option<&'static str> {
    match item {
        Item::Load1 | Item::Load5 | Item::Load15 => None,
        Item::Temp | Item::GpuTemp => Some("°C"),
        Item::SelfRam => Some("MiB"),
        _ => Some("%"),
    }
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

fn msg(msg: Msg) -> Message {
    Message::Meter(msg)
}

/// `plugins`: the installed plugins (their header bar entries can be hidden here).
pub fn view<'a>(
    state: &'a State,
    settings: &'a Settings,
    plugins: &'a [crate::settings_plugins::Row],
) -> Element<'a, Message> {
    let meter = &settings.meter;
    let mut sections = vec![general_section(state, meter), items_section(state, meter)];
    sections.extend(plugins_section(meter, plugins));
    sections.extend([
        muted(
            tr("Only this computer is measured: Patina reads /proc and /sys and starts no programs. The meter pauses while Patina is minimised and samples every 5 s at most while no Patina window has the focus. On Wayland, minimising from the desktop is not reported; there the meter keeps the 5 s pace.")
                .to_owned(),
        ),
        advanced(Category::Meter, changed(meter), || {
            let mut sections = vec![section(None, vec![interval_row(meter)])];
            if meter::items(meter)
                .iter()
                .any(|item| item.default_thresholds().is_some())
            {
                sections.push(thresholds_section(meter));
            }
            sections.push(sources_section(state, meter));
            sections.push(names_section(state, meter));
            sections
        }),
    ]);
    page(sections)
}

/// The plugins with header bar entries (right `status.bar`), each with a switch; none: no section.
fn plugins_section<'a>(
    meter: &'a MeterSettings,
    plugins: &'a [crate::settings_plugins::Row],
) -> Option<Element<'a, Message>> {
    let installed: std::sync::Arc<[String]> = plugins.iter().map(|row| row.name.clone()).collect();
    let rows: Vec<Element<'a, Message>> = plugins
        .iter()
        .filter(|row| row.api >= 4 && row.granted.contains(&crate::plugin::Right::StatusBar))
        .map(|row| {
            let shown = !meter.hidden_plugins.contains(&row.name);
            let name = row.name.clone();
            let installed = installed.clone();
            setting(
                row.title.clone(),
                None,
                switch_with(shown, move |on| {
                    msg(Msg::ShowPlugin(name.clone(), on, installed.clone()))
                }),
            )
        })
        .collect();
    (!rows.is_empty()).then(|| {
        section(
            Some(tr("Plugin entries")),
            vec![muted(
                tr("Entries of plugins beside the meter; they show also while the meter is off.")
                    .to_owned(),
            )]
            .into_iter()
            .chain(rows)
            .collect(),
        )
    })
}

/// How many options of the page's "Advanced" block differ from the default: the interval,
/// the thresholds, each source and the VPN names.
pub(crate) fn changed(meter: &MeterSettings) -> usize {
    let default = MeterSettings::default();
    let sources = [
        meter.vpn_interfaces != default.vpn_interfaces,
        meter.vpn_by_type != default.vpn_by_type,
        meter.net_interfaces != default.net_interfaces,
        meter.disk_device != default.disk_device,
        meter.mount != default.mount,
        meter.temp_sensor != default.temp_sensor,
        meter.gpu_card != default.gpu_card,
    ];
    usize::from(meter.interval_ms != default.interval_ms)
        + usize::from(!meter.thresholds.is_empty())
        + sources.into_iter().filter(|differs| *differs).count()
        + usize::from(!meter.vpn_names.is_empty())
}

/// How often the values are read (in the page's "Advanced" block).
fn interval_row<'a>(meter: &MeterSettings) -> Element<'a, Message> {
    let seconds = meter.interval_ms as f32 / 1000.0;
    let (down, up) = step_targets(
        seconds,
        0.5,
        INTERVAL_MS.1 as f32 / 1000.0,
        INTERVAL_MS.2 as f32 / 1000.0,
    );
    let to_msg = |s: f32| msg(Msg::IntervalMs((s * 1000.0).round() as u32));
    let interval = stepper(
        container(text(crate::i18n::decimal(format!("{seconds:.1}"))).size(dim::font_ui()))
            .center_x(Length::Fixed(dim::scaled(40.0)))
            .into(),
        Some("s"),
        down.map(to_msg),
        up.map(to_msg),
        false,
    );
    setting(
        tr("Interval").to_owned(),
        Some(tr("How often the values are read (0.5 to 60 s).").to_owned()),
        interval,
    )
}

fn general_section<'a>(state: &'a State, meter: &'a MeterSettings) -> Element<'a, Message> {
    let zones = vec![
        (ClockZone::Utc, tr("UTC").to_owned()),
        (ClockZone::Local, tr("Local time").to_owned()),
    ];
    let clock = segmented_msg(zones, meter.clock);
    section(
        None,
        vec![
            setting(
                tr("Show the performance meter").to_owned(),
                Some(tr("Values of this computer in the header bar, between search and broadcast. A click shows the last minutes and the busiest processes.").to_owned()),
                switch_with(meter.enabled, |on| msg(Msg::Enabled(on))),
            ),
            setting(tr("Clock").to_owned(), None, clock),
            setting(
                tr("More time zones").to_owned(),
                Some(zones_hint(state.zones_ok).to_owned()),
                field_of(Field::Zones, "America/New_York, Asia/Tokyo", &state.texts[Field::ALL.len() - 1]),
            ),
        ],
    )
}

/// The hint below "More time zones": what to type, or why the typed text is not used.
fn zones_hint(ok: bool) -> &'static str {
    if ok {
        tr("A clock for each zone of the system's time zone database, separated by commas (up to 8). The second clock shows the other of UTC and local time.")
    } else {
        tr("A zone is not in the time zone database (or more than 8); the last valid list stays.")
    }
}

/// The segmented control for the clock zone (it sends a page message, not a `Change`).
pub(crate) fn segmented_msg<'a>(
    options: Vec<(ClockZone, String)>,
    selected: ClockZone,
) -> Element<'a, Message> {
    let group = focus::new_group();
    let buttons = options.into_iter().map(|(zone, label)| {
        let chosen = zone == selected;
        let message = msg(Msg::Clock(zone));
        let segment = button(text(label).size(dim::font_ui()))
            .padding([dim::scaled(5.0), dim::space_l()])
            .on_press(message.clone())
            .style(theme::button_style_with_radius(
                if chosen {
                    ButtonKind::Soft
                } else {
                    ButtonKind::Ghost
                },
                dim::radius_button(),
            ));
        focus::control(
            segment,
            Spec::radio(group, chosen, message),
            dim::radius_button(),
        )
    });
    row(buttons).spacing(dim::space_xxs()).into()
}

fn icon_button<'a>(
    glyph: Glyph,
    help: &'static str,
    message: Option<Message>,
) -> Element<'a, Message> {
    let size = dim::scaled(28.0);
    let color = if message.is_some() {
        theme::tokens().text_icon
    } else {
        theme::tokens().text_weak
    };
    let button =
        button(container(icons::icon(glyph, color, dim::scaled(15.0))).center(Length::Fill))
            .padding(0)
            .width(size)
            .height(size)
            .on_press_maybe(message.clone())
            .style(theme::button_style_with_radius(
                ButtonKind::Ghost,
                dim::radius_button(),
            ));
    let button = focus::control(button, Spec::press(message), dim::radius_button());
    crate::tip::tip(button, tr(help), crate::tip::Position::Top)
}

fn items_section<'a>(state: &'a State, meter: &'a MeterSettings) -> Element<'a, Message> {
    let shown = meter::items(meter);
    let mut rows = Vec::new();
    for (index, item) in shown.iter().enumerate() {
        let id = item.id();
        let controls = row![
            icon_button(
                Glyph::ChevronUp,
                "Move up",
                (index > 0).then(|| msg(Msg::Move(id.clone(), true))),
            ),
            icon_button(
                Glyph::ChevronDown,
                "Move down",
                (index + 1 < shown.len()).then(|| msg(Msg::Move(id.clone(), false))),
            ),
            last_stays(
                shown.len() == 1,
                switch_with(true, {
                    let id = id.clone();
                    move |on| msg(Msg::Show(id.clone(), on))
                }),
            ),
        ]
        .spacing(dim::space_xs())
        .align_y(Alignment::Center);
        rows.push(item_row(*item, controls.into()));
    }
    for item in Item::ALL.into_iter().filter(|item| !shown.contains(item)) {
        let id = item.id();
        rows.push(item_row(
            item,
            switch_with(false, move |on| msg(Msg::Show(id.clone(), on))),
        ));
    }
    let free: Vec<&String> = state
        .interfaces
        .iter()
        .filter(|name| !shown.iter().any(|item| item.id() == format!("net:{name}")))
        .collect();
    if !free.is_empty() {
        let buttons = free.into_iter().map(|name| {
            button_of(
                &format!("+ {name}"),
                ButtonKind::Secondary,
                Some(msg(Msg::Show(format!("net:{name}"), true))),
            )
        });
        rows.push(setting(
            tr("Network of one interface").to_owned(),
            None,
            row(buttons).spacing(dim::space_xs()).wrap().into(),
        ));
    }
    section(Some(tr("Shown values")), rows)
}

/// The switch of the only value shown, with a tooltip why it stays on (see `show`).
fn last_stays(last: bool, switch: Element<'_, Message>) -> Element<'_, Message> {
    if !last {
        return switch;
    }
    crate::tip::tip(
        switch,
        tr("At least one value stays shown; “Show the performance meter” switches the meter off."),
        crate::tip::Position::Left,
    )
}

fn item_row<'a>(item: Item, control: Element<'a, Message>) -> Element<'a, Message> {
    let t = theme::tokens();
    let name = row![
        icons::icon(meter_view::glyph(item), t.text_tertiary, dim::scaled(16.0)),
        text(meter_view::label(item)).size(dim::font_ui())
    ]
    .spacing(dim::space_s())
    .align_y(Alignment::Center);
    row![container(name).width(Length::Fill), control]
        .spacing(dim::space_xl())
        .align_y(Alignment::Center)
        .padding([dim::scaled(6.0), 0.0])
        .into()
}

fn thresholds_section(meter: &MeterSettings) -> Element<'_, Message> {
    let mut rows = vec![muted(
        tr("Values reaching the first threshold turn copper, the second red. Load counts per CPU core; for the battery, below is worse.")
            .to_owned(),
    )];
    for item in meter::items(meter) {
        let Some((warn, crit)) = meter::thresholds(meter, item) else {
            continue;
        };
        let (step, max, decimals) = threshold_steps(item);
        let id = item.id();
        let one = |value: f32, set: Box<dyn Fn(f32) -> Msg>| {
            let (down, up) = step_targets(value, step, 0.0, max);
            stepper(
                container(
                    text(crate::i18n::decimal(format!("{value:.decimals$}"))).size(dim::font_ui()),
                )
                .center_x(Length::Fixed(dim::scaled(48.0)))
                .into(),
                threshold_unit(item),
                down.map(|v| msg(set(v))),
                up.map(|v| msg(set(v))),
                false,
            )
        };
        let warn_id = id.clone();
        let crit_id = id.clone();
        let controls = row![
            one(
                warn,
                Box::new(move |v| Msg::Threshold(warn_id.clone(), v, crit))
            ),
            one(
                crit,
                Box::new(move |v| Msg::Threshold(crit_id.clone(), warn, v))
            ),
        ]
        .spacing(dim::space_s());
        rows.push(item_row(item, controls.into()));
    }
    section(Some(tr("Thresholds")), rows)
}

fn sources_section<'a>(state: &'a State, meter: &MeterSettings) -> Element<'a, Message> {
    let text_field = |field: Field, placeholder: &str| {
        let index = Field::ALL.iter().position(|f| *f == field).unwrap_or(0);
        field_of(field, placeholder, &state.texts[index])
    };
    let problem = |field: Field, ok: bool| {
        (!ok).then(|| {
            (
                field,
                tr("This cannot be used; the last valid value stays."),
            )
        })
    };
    let index = |field: Field| Field::ALL.iter().position(|f| *f == field).unwrap_or(0);
    let found = |items: Vec<String>| {
        if items.is_empty() {
            tr("Nothing found on this computer.").to_owned()
        } else {
            fill(tr("Found: {list}"), &[("list", &items.join(", "))])
        }
    };
    let cards: Vec<String> = state
        .cards
        .iter()
        .map(|(card, vendor)| {
            let name = match *vendor {
                VENDOR_AMD => "AMD",
                VENDOR_NVIDIA => "NVIDIA",
                VENDOR_INTEL => "Intel",
                _ => "?",
            };
            format!("{card} ({name})")
        })
        .collect();
    let problems = [
        problem(
            Field::Vpn,
            patterns(&state.texts[index(Field::Vpn)]).is_some(),
        ),
        problem(
            Field::Net,
            patterns(&state.texts[index(Field::Net)]).is_some(),
        ),
        problem(Field::Mount, mount_ok(&state.texts[index(Field::Mount)])),
    ];
    let hint = |field: Field, normal: String| -> Option<String> {
        problems
            .iter()
            .flatten()
            .find(|(f, _)| *f == field)
            .map(|(_, text)| (*text).to_owned())
            .or(Some(normal))
    };
    section(
        Some(tr("Sources")),
        vec![
            setting(
                tr("VPN interfaces").to_owned(),
                hint(Field::Vpn, tr("Patterns with * and ?, separated by commas, e.g. vpn* for NetworkManager VPNs (openconnect, AnyConnect). The VPN counts as connected while one of them is up.").to_owned()),
                text_field(Field::Vpn, "cscotun*, tun*, vpn*, wg*"),
            ),
            setting(
                tr("Detect tunnels by type").to_owned(),
                Some(tr("Also counts tun/tap and WireGuard interfaces as VPN, whatever their name. tap devices on a bridge (virtual machines) are left out.").to_owned()),
                switch_with(meter.vpn_by_type, |on| msg(Msg::VpnByType(on))),
            ),
            setting(
                tr("Network interfaces").to_owned(),
                hint(Field::Net, tr("Patterns the network value adds up. Empty: the physical interfaces.").to_owned()),
                text_field(Field::Net, tr("Physical interfaces")),
            ),
            setting(
                tr("Disk").to_owned(),
                Some(tr("For the disk rate, e.g. nvme0n1. Empty: all disks.").to_owned()),
                text_field(Field::Disk, tr("All disks")),
            ),
            setting(
                tr("Mount point").to_owned(),
                hint(Field::Mount, tr("Whose fill is shown.").to_owned()),
                text_field(Field::Mount, "/"),
            ),
            setting(
                tr("Temperature sensor").to_owned(),
                Some(fill(
                    tr("Empty: the CPU package. {found}"),
                    &[("found", &found(state.sensors.clone()))],
                )),
                text_field(Field::Temp, tr("Automatic")),
            ),
            setting(
                tr("Graphics card").to_owned(),
                Some(fill(
                    tr("Empty: found automatically. NVIDIA cards are read through the driver's NVML library, loaded only while a GPU value is shown. {found}"),
                    &[("found", &found(cards))],
                )),
                text_field(Field::Gpu, tr("Automatic")),
            ),
        ],
    )
}

fn names_section<'a>(state: &'a State, meter: &'a MeterSettings) -> Element<'a, Message> {
    let intro = row![
        container(muted(
            tr("Shown in the meter instead of the interface name. The names belong to this computer and are not exported.")
                .to_owned()
        ))
        .width(Length::Fill),
        button_of(tr("Look again"), ButtonKind::Secondary, Some(msg(Msg::Rescan))),
    ]
    .spacing(dim::space_xl())
    .align_y(Alignment::Center);
    let mut rows: Vec<Element<'a, Message>> = vec![intro.into()];
    if state.names.is_empty() {
        rows.push(muted(tr("No tunnel found on this computer.").to_owned()));
    }
    for (row, id) in state.names.iter().zip(NAME_IDS) {
        let about = match row.tunnel {
            Some((kind, up)) => fill(
                if up {
                    tr("{kind} · connected")
                } else {
                    tr("{kind} · not connected")
                },
                &[("kind", kind.name().unwrap_or(tr("matches a pattern")))],
            ),
            None if row.pattern.contains(['*', '?']) => {
                tr("Pattern for several interfaces").to_owned()
            }
            None => tr("not present").to_owned(),
        };
        let typed = row.text.trim();
        let hint = if typed.is_empty() || vpn_name_ok(typed) {
            about
        } else {
            fill(
                tr("At most {count} characters, no control characters."),
                &[("count", &MAX_VPN_NAME_CHARS.to_string())],
            )
        };
        // A name a pattern gives the interface shows through an empty field.
        let placeholder =
            vpn::display_name(&meter.vpn_names, &row.pattern).unwrap_or(tr("Display name"));
        let pattern = row.pattern.clone();
        let field = crate::settings_pages::field(
            id,
            placeholder,
            &row.text,
            move |text| msg(Msg::Name(pattern.clone(), text)),
            Length::Fixed(dim::scaled(NAME_WIDTH)),
        );
        rows.push(setting(row.pattern.clone(), Some(hint), field));
    }
    section(Some(tr("VPN names")), rows)
}

fn field_of<'a>(field: Field, placeholder: &str, value: &str) -> Element<'a, Message> {
    crate::settings_pages::field(
        field.id(),
        placeholder,
        value,
        move |text| msg(Msg::Text(field, text)),
        Length::Fixed(dim::scaled(FIELD_WIDTH)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::Keymap;
    use crate::meter::fs::FakeFs;
    use crate::settings_ui::{Category, Outcome, State as UiState};

    fn apply(state: &mut State, msg: Msg, settings: &Settings) -> Settings {
        state.update(msg, settings).expect("a change")
    }

    #[test]
    fn more_time_zones_become_zone_clocks() {
        let known = |name: &str| ["Asia/Tokyo", "America/New_York", "UTC"].contains(&name);
        assert_eq!(
            zones("Asia/Tokyo, America/New_York  Asia/Tokyo", &known),
            Some(vec!["Asia/Tokyo".to_owned(), "America/New_York".to_owned()])
        );
        assert_eq!(zones("", &known), Some(Vec::new()));
        assert_eq!(zones("Asia/Tokyo, Mars/Olympus", &known), None);
        assert_eq!(zones("../etc/passwd", &|_| true), None);
        let nine = "UTC, ".repeat(9);
        assert_eq!(
            zones(&nine, &known).map(|z| z.len()),
            Some(1),
            "duplicates count once"
        );
        let many: Vec<String> = (0..9).map(|n| format!("Etc/GMT+{n}")).collect();
        assert_eq!(zones(&many.join(","), &|_| true), None, "at most 8");

        let mut meter = MeterSettings::default();
        set_zones(&mut meter, &["Asia/Tokyo".to_owned(), "UTC".to_owned()]);
        assert_eq!(meter.items.last().map(String::as_str), Some("tz:UTC"));
        assert!(meter.items.contains(&"tz:Asia/Tokyo".to_owned()));
        assert!(
            meter.items.contains(&"cpu".to_owned()),
            "the other values stay"
        );
        // Moved up, Tokyo keeps its place when the list changes; a zone left out goes.
        move_item(&mut meter, "tz:Asia/Tokyo", true);
        let tokyo_at = meter.items.iter().position(|id| id == "tz:Asia/Tokyo");
        set_zones(
            &mut meter,
            &["Asia/Tokyo".to_owned(), "America/New_York".to_owned()],
        );
        assert_eq!(
            meter.items.iter().position(|id| id == "tz:Asia/Tokyo"),
            tokyo_at
        );
        assert!(!meter.items.contains(&"tz:UTC".to_owned()));
        assert_eq!(
            meter.items.last().map(String::as_str),
            Some("tz:America/New_York")
        );
        assert_eq!(Field::Zones.text_of(&meter), "Asia/Tokyo, America/New_York");
        set_zones(&mut meter, &[]);
        assert!(!meter.items.iter().any(|id| id.starts_with("tz:")));
    }

    #[test]
    fn switches_order_and_thresholds_apply_at_once() {
        let mut state = State::new();
        let mut settings = Settings::default();
        state.open_with(&settings, &FakeFs::default());
        settings = apply(&mut state, Msg::Enabled(true), &settings);
        assert!(settings.meter.enabled);
        settings = apply(&mut state, Msg::IntervalMs(100), &settings);
        assert_eq!(settings.meter.interval_ms, 500, "limited");
        settings = apply(&mut state, Msg::Clock(ClockZone::Local), &settings);
        assert_eq!(settings.meter.clock, ClockZone::Local);
        settings = apply(&mut state, Msg::VpnByType(false), &settings);
        assert!(!settings.meter.vpn_by_type);
        assert_eq!(state.update(Msg::VpnByType(false), &settings), None);
        settings = apply(&mut state, Msg::Show("temp".into(), true), &settings);
        assert_eq!(
            settings.meter.items.last().map(String::as_str),
            Some("temp")
        );
        settings = apply(&mut state, Msg::Move("temp".into(), true), &settings);
        assert_eq!(settings.meter.items[6], "temp");
        settings = apply(&mut state, Msg::Show("cpu".into(), false), &settings);
        assert!(!settings.meter.items.contains(&"cpu".to_owned()));
        // The first one cannot move up.
        let first = settings.meter.items[0].clone();
        assert_eq!(state.update(Msg::Move(first, true), &settings), None);
        settings = apply(
            &mut state,
            Msg::Threshold("ram".into(), 60.0, 90.0),
            &settings,
        );
        assert_eq!(
            settings.meter.thresholds,
            vec![("ram".to_owned(), 60.0, 90.0)]
        );
        // Back to the defaults: nothing is kept.
        settings = apply(
            &mut state,
            Msg::Threshold("ram".into(), 80.0, 95.0),
            &settings,
        );
        assert!(settings.meter.thresholds.is_empty());
        // Items without thresholds take none.
        assert_eq!(
            state.update(Msg::Threshold("net".into(), 1.0, 2.0), &settings),
            None
        );
    }

    #[test]
    fn the_last_shown_value_cannot_be_switched_off() {
        let mut meter = MeterSettings {
            items: vec!["clock".into()],
            ..MeterSettings::default()
        };
        show(&mut meter, "clock", false);
        assert_eq!(meter::items(&meter), [Item::Clock]);
        // With two, one can go.
        show(&mut meter, "ram", true);
        show(&mut meter, "clock", false);
        assert_eq!(meter::items(&meter), [Item::Ram]);
    }

    #[test]
    fn text_fields_apply_after_typing_and_bad_text_keeps_the_old_value() {
        let mut state = State::new();
        let settings = Settings::default();
        state.open_with(&settings, &FakeFs::default());
        assert_eq!(state.texts[0], "cscotun*, tun*, vpn*, wg*");
        assert_eq!(
            state.update(Msg::Text(Field::Vpn, "wg*, ppp0".into()), &settings),
            None
        );
        assert_eq!(state.subscription().units(), 1);
        let _ = state.update(Msg::Text(Field::Mount, "relative".into()), &settings);
        let _ = state.update(Msg::Text(Field::Disk, " nvme0n1 ".into()), &settings);
        let flushed = state.flush(&settings).unwrap();
        assert_eq!(flushed.meter.vpn_interfaces, ["wg*", "ppp0"]);
        assert_eq!(flushed.meter.mount, "/", "a relative path is not used");
        assert_eq!(flushed.meter.disk_device, "nvme0n1");
        assert_eq!(state.flush(&flushed), None, "nothing waits any more");
        // A reload refills the fields unless the user is typing.
        let mut outside = flushed.clone();
        outside.meter.mount = "/home".into();
        state.settings_reloaded(&outside);
        assert_eq!(state.texts[3], "/home");
    }

    /// While one field waits to be applied, the file is changed outside: only the field that
    /// was typed in is applied, the outside change to another field (and to the VPN names) stays.
    #[test]
    fn only_the_typed_fields_are_applied_over_an_outside_change() {
        let mut state = State::new();
        let settings = Settings::default();
        state.open_with(&settings, &FakeFs::default());
        let _ = state.update(Msg::Text(Field::Net, "eth*".into()), &settings);
        // The reload is skipped while the edit waits, so the Disk field keeps the old text.
        let mut outside = settings.clone();
        outside.meter.disk_device = "nvme1n1".into();
        outside.meter.vpn_names = vec![named("wg0", "Office")];
        state.settings_reloaded(&outside);
        assert_eq!(state.texts[2], "", "Disk");
        let flushed = state.flush(&outside).expect("the typed field is applied");
        assert_eq!(flushed.meter.net_interfaces, ["eth*"]);
        assert_eq!(flushed.meter.disk_device, "nvme1n1", "not undone");
        assert_eq!(flushed.meter.vpn_names, vec![named("wg0", "Office")]);
        // The next edit applies only its own field again.
        let _ = state.update(Msg::Text(Field::Gpu, "card1".into()), &flushed);
        let next = state.flush(&flushed).expect("applied");
        assert_eq!(next.meter.gpu_card, "card1");
        assert_eq!(next.meter.disk_device, "nvme1n1");
    }

    fn named(pattern: &str, name: &str) -> VpnName {
        VpnName {
            pattern: pattern.to_owned(),
            name: name.to_owned(),
        }
    }

    #[test]
    fn vpn_names_list_the_tunnels_and_apply_after_typing() {
        let mut fs = FakeFs::with(&[
            ("/sys/class/net/eth0/flags", "0x1003"),
            ("/sys/class/net/tun0/flags", "0x1090"),
            ("/sys/class/net/tun0/operstate", "down"),
            (
                "/sys/class/net/wg0/uevent",
                "DEVTYPE=wireguard\nINTERFACE=wg0\n",
            ),
            ("/sys/class/net/wg0/flags", "0x1091"),
            ("/sys/class/net/wg0/operstate", "unknown"),
        ]);
        let mut settings = Settings::default();
        settings.meter.vpn_names = vec![named("wg0", "Firma"), named("ppp9", "Alt")];
        let mut state = State::new();
        state.open_with(&settings, &fs);
        let row = |pattern: &str, tunnel: Option<(Kind, bool)>, text: &str| NameRow {
            pattern: pattern.to_owned(),
            tunnel,
            text: text.to_owned(),
        };
        assert_eq!(
            state.names,
            vec![
                row("tun0", Some((Kind::Pattern, false)), ""),
                row("wg0", Some((Kind::WireGuard, true)), "Firma"),
                row("ppp9", None, "Alt"),
            ]
        );
        // Typing applies after the pause; empty removes, too long keeps the old name.
        assert_eq!(
            state.update(Msg::Name("tun0".into(), " Privat ".into()), &settings),
            None
        );
        let _ = state.update(Msg::Name("wg0".into(), String::new()), &settings);
        let _ = state.update(Msg::Name("ppp9".into(), "x".repeat(17)), &settings);
        crate::settings_pages::with_all_open(|| drop(view(&state, &settings, &[])));
        let later = Instant::now() + std::time::Duration::from_secs(60);
        let applied = state.update(Msg::Tick(later), &settings).expect("applied");
        assert_eq!(
            applied.meter.vpn_names,
            vec![named("ppp9", "Alt"), named("tun0", "Privat")]
        );
        assert_eq!(state.flush(&applied), None, "nothing waits any more");
        // "Look again" finds a tunnel connected since.
        fs.set("/sys/class/net/proton0/tun_flags", "0x1001");
        fs.set("/sys/class/net/proton0/flags", "0x1091");
        state.rescan_with(&applied, &fs);
        assert_eq!(
            state.names,
            vec![
                row("proton0", Some((Kind::Tun, true)), ""),
                row("tun0", Some((Kind::Pattern, false)), "Privat"),
                row("wg0", Some((Kind::WireGuard, true)), ""),
                row("ppp9", None, "Alt"),
            ]
        );
        // A full list takes no new name; the rows stop at the number of fields.
        let mut names: Vec<VpnName> = (0..MAX_VPN_NAMES)
            .map(|i| named(&format!("x{i}"), "X"))
            .collect();
        apply_names(&mut names, &[row("new0", None, "New")]);
        assert_eq!(names.len(), MAX_VPN_NAMES);
        assert!(!names.iter().any(|entry| entry.pattern == "new0"));
        assert_eq!(name_rows(&[], &names).len(), NAME_IDS.len());
    }

    #[test]
    fn vpn_names_list_tunnels_behind_many_container_interfaces() {
        let fs = crate::meter::vpn::tests::container_host();
        let mut state = State::new();
        state.open_with(&Settings::default(), &fs);
        let rows: Vec<(&str, Option<(Kind, bool)>)> = state
            .names
            .iter()
            .map(|row| (row.pattern.as_str(), row.tunnel))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("vpn0", Some((Kind::Pattern, true))),
                ("wg0", Some((Kind::WireGuard, true))),
            ]
        );
    }

    #[test]
    fn the_dialog_wires_the_page_in() {
        let mut ui = UiState::with_hosts(crate::settings_hosts::State::with_paths(None, None));
        let settings = Settings::default();
        let keymap = Keymap::default();
        assert_eq!(
            ui.update(Message::Select(Category::Meter), &settings, &keymap),
            Outcome::Nothing
        );
        let Outcome::Apply(settings) = ui.update(msg(Msg::Enabled(true)), &settings, &keymap)
        else {
            panic!("expected Apply");
        };
        assert!(settings.meter.enabled);
        let _ = ui.update(
            msg(Msg::Text(Field::Gpu, "card0".into())),
            &settings,
            &keymap,
        );
        assert_eq!(
            ui.finish(&settings).map(|s| s.meter.gpu_card),
            Some("card0".to_owned())
        );
    }

    #[test]
    fn the_page_builds_in_every_scheme_scale_and_language() {
        use crate::colors::{self, Scheme};
        let _ = crate::view::measure_cell(14.0);
        let fs = FakeFs::with(&[
            ("/sys/class/net/eth0/flags", "0x1003"),
            ("/sys/class/net/lo/flags", "0x9"),
            ("/sys/class/hwmon/hwmon0/name", "coretemp"),
            ("/sys/class/hwmon/hwmon0/temp1_input", "50000"),
            ("/sys/class/drm/card0/device/vendor", "0x8086"),
        ]);
        let mut settings = Settings::default();
        settings.meter.enabled = true;
        settings.meter.items = Item::ALL.iter().map(Item::id).collect();
        for language in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_language(language);
            for scheme in [Scheme::PatinaDark, Scheme::PatinaLight] {
                colors::set_scheme(scheme);
                for scale in [70, 200] {
                    dim::with_ui_scale(scale, || {
                        let mut state = State::new();
                        state.open_with(&settings, &fs);
                        assert_eq!(state.interfaces, ["eth0"]);
                        crate::settings_pages::with_all_open(|| drop(view(&state, &settings, &[])));
                        let _ = state.update(Msg::Text(Field::Mount, "x".into()), &settings);
                        crate::settings_pages::with_all_open(|| {
                            drop(view(&state, &Settings::default(), &[]))
                        });
                    });
                }
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
        crate::i18n::set_language(crate::i18n::Lang::En);
    }

    #[test]
    fn plugin_entries_can_be_hidden_and_shown_again() {
        let mut state = State::default();
        let settings = Settings::default();
        let installed: std::sync::Arc<[String]> = vec!["alarms".to_owned()].into();
        let hidden = state
            .update(
                Msg::ShowPlugin("alarms".into(), false, installed.clone()),
                &settings,
            )
            .expect("changed");
        assert_eq!(hidden.meter.hidden_plugins, ["alarms"]);
        assert!(!hidden.meter.enabled, "the meter itself stays off");
        let again = state.update(
            Msg::ShowPlugin("alarms".into(), false, installed.clone()),
            &hidden,
        );
        assert_eq!(again, None, "hidden once");
        let shown = state
            .update(
                Msg::ShowPlugin("alarms".into(), true, installed.clone()),
                &hidden,
            )
            .expect("changed");
        assert!(shown.meter.hidden_plugins.is_empty());
        // Plugins no longer installed leave the list when it is written: a full list of them
        // never keeps the user from hiding one.
        let mut full = Settings::default();
        full.meter.hidden_plugins = (0..crate::config::MAX_HIDDEN_PLUGINS)
            .map(|n| format!("gone{n}"))
            .collect();
        let pruned = state
            .update(
                Msg::ShowPlugin("alarms".into(), false, installed.clone()),
                &full,
            )
            .expect("changed");
        assert_eq!(pruned.meter.hidden_plugins, ["alarms"]);
        // Only plugins of API 4 with the right get a switch.
        let mut entries = crate::settings_plugins::tests::row("alarms");
        entries.api = 4;
        entries.granted.insert(crate::plugin::Right::StatusBar);
        let plain = crate::settings_plugins::tests::row("plain");
        assert!(plugins_section(&hidden.meter, std::slice::from_ref(&plain)).is_none());
        let rows = [entries, plain];
        assert!(plugins_section(&hidden.meter, &rows).is_some());
        crate::settings_pages::with_all_open(|| drop(view(&state, &hidden, &rows)));
    }
}
