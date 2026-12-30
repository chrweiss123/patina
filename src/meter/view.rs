// SPDX-License-Identifier: GPL-3.0-or-later
//! The meter in the header bar: one slot per item (icon and number), every slot of a fixed
//! width so nothing jitters and the tab strip can be laid out exactly; the items that do not
//! fit are left out from the end of the order.

use crate::present_view::text;
use iced::widget::canvas::{self, Canvas, Geometry, Path, Program};
use iced::widget::{button, container, row};
use iced::{Alignment, Background, Border, Color, Element, Length, Rectangle, Renderer, Theme};

use super::{level, thresholds, Item, Level, Readings, Shown};
use crate::config::MeterSettings;
use crate::fonts;
use crate::i18n::{fill, tr};
use crate::icons::{glyph_canvas, Glyph};
use crate::theme::{self, dim};
use crate::tip;

/// Advance of a character of the bundled monospace font, in em.
const MONO_EM: f32 = 0.6;

/// The most characters of the item's number.
pub fn max_chars(item: Item) -> usize {
    match item {
        Item::Vpn => 8,
        Item::Uptime => 6,
        Item::Clock | Item::ClockOther | Item::Zone(_) => 5,
        Item::Ssh => 3,
        _ => 4,
    }
}

/// Characters after the number: the second number of the network, the zone of a clock.
fn second_chars(item: Item) -> usize {
    match item {
        Item::Net | Item::NetIf(_) => 4,
        Item::Clock | Item::ClockOther => 3,
        // `EST`, `AEDT`, `+0545`.
        Item::Zone(_) => 5,
        _ => 0,
    }
}

/// The icon of an item.
pub fn glyph(item: Item) -> Glyph {
    match item {
        Item::Cpu | Item::CpuCores | Item::CpuFreq => Glyph::Cpu,
        Item::Load1 | Item::Load5 | Item::Load15 => Glyph::Gauge,
        Item::PsiCpu | Item::PsiMem | Item::PsiIo => Glyph::Gauge,
        Item::Ram => Glyph::Memory,
        Item::Swap => Glyph::Swap,
        Item::Net | Item::NetIf(_) => Glyph::ArrowDown,
        Item::Vpn => Glyph::Shield,
        Item::Disk | Item::DiskFill => Glyph::Disk,
        Item::Temp | Item::GpuTemp => Glyph::Thermometer,
        Item::Fan => Glyph::Fan,
        Item::Gpu => Glyph::Gpu,
        Item::Battery => Glyph::Battery,
        Item::Uptime => Glyph::Hourglass,
        Item::Clock | Item::ClockOther | Item::Zone(_) => Glyph::Clock,
        Item::SelfCpu | Item::SelfRam => Glyph::Prompt,
        Item::Ssh => Glyph::Server,
    }
}

/// The English name of an item (the translation key); per-interface network items name the
/// interface in [`label`].
pub fn english_label(item: Item) -> &'static str {
    match item {
        Item::Cpu => "CPU",
        Item::CpuCores => "CPU per core",
        Item::CpuFreq => "CPU frequency",
        Item::Load1 => "Load (1 min)",
        Item::Load5 => "Load (5 min)",
        Item::Load15 => "Load (15 min)",
        Item::Ram => "Memory",
        Item::Swap => "Swap",
        Item::PsiCpu => "CPU pressure",
        Item::PsiMem => "Memory pressure",
        Item::PsiIo => "I/O pressure",
        Item::Net => "Network",
        Item::NetIf(_) => "Network {name}",
        Item::Vpn => "VPN",
        Item::Disk => "Disk rate",
        Item::DiskFill => "Disk fill",
        Item::Temp => "Temperature",
        Item::Fan => "Fan",
        Item::Gpu => "GPU",
        Item::GpuTemp => "GPU temperature",
        Item::Battery => "Battery",
        Item::Uptime => "Uptime",
        Item::Clock => "Clock",
        Item::ClockOther => "Second clock",
        Item::Zone(_) => "Clock {zone}",
        Item::SelfCpu => "Patina CPU",
        Item::SelfRam => "Patina memory",
        Item::Ssh => "ssh connections",
    }
}

/// The name of an item in the current language.
pub fn label(item: Item) -> String {
    match item {
        Item::NetIf(name) => fill(tr("Network {name}"), &[("name", name.as_str())]),
        Item::Zone(name) => fill(tr("Clock {zone}"), &[("zone", name.as_str())]),
        _ => tr(english_label(item)).to_owned(),
    }
}

/// Width of the bars of the CPU per core.
fn bars_width() -> f32 {
    dim::scaled(48.0)
}

fn char_width() -> f32 {
    MONO_EM * dim::font_small()
}

fn icon_size() -> f32 {
    dim::scaled(14.0)
}

/// The fixed width of an item's slot.
pub fn slot_width(item: Item) -> f32 {
    let icon = icon_size() + dim::space_xs();
    let number = match item {
        Item::CpuCores => bars_width(),
        _ => max_chars(item) as f32 * char_width(),
    };
    let second = match item {
        Item::Net | Item::NetIf(_) => {
            dim::space_xs() + icon + second_chars(item) as f32 * char_width()
        }
        Item::Clock | Item::ClockOther | Item::Zone(_) => {
            dim::space_xs() + second_chars(item) as f32 * char_width()
        }
        _ => 0.0,
    };
    (icon + number + second).ceil()
}

/// Padding left and right inside the meter.
fn padding() -> f32 {
    dim::space_m()
}

/// Gap between two slots.
fn gap() -> f32 {
    dim::space_m()
}

/// Width of the meter showing `items` (0 for none).
pub fn width(items: &[Item]) -> f32 {
    if items.is_empty() {
        return 0.0;
    }
    2.0 * padding()
        + items.iter().map(|item| slot_width(*item)).sum::<f32>()
        + gap() * (items.len() - 1) as f32
}

/// How many of `items` (from the start) fit into `room`.
pub fn fit(items: &[Item], room: f32) -> usize {
    (0..=items.len())
        .rev()
        .find(|count| width(&items[..*count]) <= room)
        .unwrap_or(0)
}

/// The colour of an item's number.
pub fn color(shown: &Shown, settings: &MeterSettings) -> Color {
    let t = theme::tokens();
    if shown.is_unknown() {
        return t.text_tertiary;
    }
    match shown.item {
        Item::Vpn => {
            return if shown.on == Some(true) {
                t.verdigris_text
            } else {
                t.text_tertiary
            }
        }
        Item::Clock | Item::ClockOther | Item::Zone(_) => return t.text_secondary,
        _ => {}
    }
    match (shown.level, thresholds(settings, shown.item)) {
        (Some(value), Some(limits)) => level_color(level(value, limits, shown.item.inverted())),
        _ => t.text_secondary,
    }
}

pub fn level_color(level: Level) -> Color {
    let t = theme::tokens();
    match level {
        Level::Normal => theme::hue_text(theme::PillKind::Success),
        Level::Warn => t.copper_text,
        Level::Critical => t.live_text,
    }
}

/// The tooltip of the meter: one line per item, with the more precise value where known.
pub fn tooltip(readings: &Readings, items: &[Item]) -> String {
    let mut lines: Vec<String> = items
        .iter()
        .filter_map(|item| readings.get(*item))
        .map(|shown| {
            if let Some(tunnels) = vpn_tunnels(shown) {
                return format!("{}: {tunnels}", label(shown.item));
            }
            let mut line = format!("{}: {}", label(shown.item), shown.text);
            if let Some(second) = &shown.second {
                match shown.item {
                    Item::Net | Item::NetIf(_) => line = format!("{line} ↓  {second} ↑"),
                    _ => line = format!("{line} {second}"),
                }
            }
            if !shown.detail.is_empty() {
                line.push_str(&format!(" ({})", shown.detail));
            }
            line
        })
        .collect();
    if lines.len() < items.len() {
        // Before the first sample.
        lines = items.iter().map(|item| label(*item)).collect();
    }
    lines.push(tr("Click for details").to_owned());
    lines.join("\n")
}

/// The tunnels of a connected VPN item (`Firma (wg0) ✓, tun0`): the tooltip and the card show
/// them alone, as the header's name is among them. `None` for other items and while off.
pub fn vpn_tunnels(shown: &Shown) -> Option<&str> {
    (shown.item == Item::Vpn && shown.on == Some(true) && !shown.detail.is_empty())
        .then_some(shown.detail.as_str())
}

fn number<'a, M: 'a>(value: String, chars: usize, color: Color) -> Element<'a, M> {
    container(
        text(value)
            .size(dim::font_small())
            .font(fonts::TERMINAL_FONT)
            .color(color)
            .wrapping(text::Wrapping::None),
    )
    .width(chars as f32 * char_width())
    .into()
}

fn slot<'a, M: 'a>(item: Item, shown: Option<&Shown>, settings: &MeterSettings) -> Element<'a, M> {
    let t = theme::tokens();
    let unknown = Shown::unknown(item);
    let shown = shown.unwrap_or(&unknown);
    let value_color = color(shown, settings);
    let (icon, icon_color) = match item {
        Item::Battery if shown.on == Some(true) => (Glyph::Bolt, t.verdigris_text),
        Item::Vpn => (Glyph::Shield, value_color),
        _ => (glyph(item), t.text_tertiary),
    };
    let size = icon_size();
    let mut content = row![glyph_canvas(icon, icon_color, Some(size), size, size)]
        .spacing(dim::space_xs())
        .align_y(Alignment::Center);
    content = match item {
        Item::CpuCores => content.push(
            Canvas::new(Bars {
                bars: shown.bars.clone(),
                settings_limits: thresholds(settings, item),
            })
            .width(bars_width())
            .height(dim::scaled(14.0)),
        ),
        _ => content.push(number(shown.text.clone(), max_chars(item), value_color)),
    };
    match item {
        Item::Net | Item::NetIf(_) => {
            let second = row![
                glyph_canvas(Glyph::ArrowUp, t.text_tertiary, Some(size), size, size),
                number(
                    shown.second.clone().unwrap_or_else(|| "–".to_owned()),
                    second_chars(item),
                    if shown.second.is_some() {
                        t.text_secondary
                    } else {
                        t.text_tertiary
                    },
                ),
            ]
            .spacing(dim::space_xs())
            .align_y(Alignment::Center);
            content = content.push(second);
        }
        Item::Clock | Item::ClockOther | Item::Zone(_) => {
            content = content.push(number(
                shown.second.clone().unwrap_or_default(),
                second_chars(item),
                t.text_tertiary,
            ));
        }
        _ => {}
    }
    container(content).width(slot_width(item)).into()
}

/// The meter element of the header bar for the `items` that fit; pressing it sends `on_press`.
pub fn header<'a, M: Clone + 'a>(
    readings: &Readings,
    items: &[Item],
    settings: &MeterSettings,
    open: bool,
    on_press: M,
) -> Element<'a, M> {
    let slots = items
        .iter()
        .map(|item| slot(*item, readings.get(*item), settings));
    let content = row(slots).spacing(gap()).align_y(Alignment::Center);
    let meter = button(container(content).center_y(Length::Fill))
        .padding([0.0, padding()])
        .width(width(items))
        .height(dim::header_button())
        .on_press(on_press)
        .style(move |_, status| {
            let t = theme::tokens();
            // Opaque: tabs scrolled behind it never show through.
            let fill = match status {
                button::Status::Hovered | button::Status::Pressed => t.fill_subtle,
                _ if open => t.fill_subtle,
                _ => t.fill_faint,
            };
            button::Style {
                background: Some(Background::Color(theme::over(fill, t.window))),
                text_color: t.text_secondary,
                border: Border {
                    radius: dim::radius_button_large().into(),
                    ..Border::default()
                },
                ..button::Style::default()
            }
        });
    tip::tip(meter, tooltip(readings, items), tip::Position::Bottom)
}

/// The bars of the CPU per core.
struct Bars {
    bars: Vec<u8>,
    settings_limits: Option<(f32, f32)>,
}

impl<M> Program<M> for Bars {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let t = theme::tokens();
        let count = self.bars.len().max(1) as f32;
        let gap = dim::scaled(1.0);
        let bar = ((bounds.width - gap * (count - 1.0)) / count).max(1.0);
        for (i, value) in self.bars.iter().enumerate() {
            let x = i as f32 * (bar + gap);
            frame.fill(
                &Path::rectangle(
                    iced::Point::new(x, 0.0),
                    iced::Size::new(bar, bounds.height),
                ),
                t.fill_subtle,
            );
            let height = bounds.height * f32::from((*value).min(10)) / 10.0;
            let color = match self.settings_limits {
                Some(limits) => level_color(level(f32::from(*value) * 10.0, limits, false)),
                None => t.verdigris_text,
            };
            frame.fill(
                &Path::rectangle(
                    iced::Point::new(x, bounds.height - height),
                    iced::Size::new(bar, height),
                ),
                color,
            );
        }
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_hold_their_longest_numbers() {
        let zone = Item::Zone(super::super::ZoneName::new("Asia/Tokyo").unwrap());
        for item in Item::ALL.into_iter().chain([zone]) {
            let room = slot_width(item) - icon_size() - dim::space_xs();
            let longest = max_chars(item) as f32 * char_width();
            if item != Item::CpuCores {
                assert!(longest <= room + 0.01, "{item:?}");
            }
            assert!(slot_width(item) > 0.0);
        }
    }

    #[test]
    fn fit_drops_items_from_the_end() {
        let items = [
            Item::Cpu,
            Item::Load1,
            Item::Ram,
            Item::Net,
            Item::Vpn,
            Item::Clock,
        ];
        let all = width(&items);
        assert_eq!(fit(&items, all), items.len());
        assert_eq!(fit(&items, all - 1.0), items.len() - 1);
        assert_eq!(fit(&items, 0.0), 0);
        assert_eq!(width(&[]), 0.0);
        assert_eq!(fit(&[], 100.0), 0);
        // Widths add up: padding, slots and the gaps between them.
        let two = width(&items[..2]);
        assert_eq!(
            two,
            2.0 * padding() + slot_width(Item::Cpu) + slot_width(Item::Load1) + gap()
        );
    }

    #[test]
    fn colours_follow_levels_and_states() {
        let t = theme::tokens();
        let settings = MeterSettings::default();
        let mut cpu = Shown::new(Item::Cpu, "95%");
        cpu.level = Some(95.0);
        assert_eq!(color(&cpu, &settings), t.live_text);
        cpu.level = Some(75.0);
        assert_eq!(color(&cpu, &settings), t.copper_text);
        cpu.level = Some(5.0);
        assert_eq!(
            color(&cpu, &settings),
            theme::hue_text(theme::PillKind::Success)
        );
        let mut battery = Shown::new(Item::Battery, "8%");
        battery.level = Some(8.0);
        assert_eq!(
            color(&battery, &settings),
            t.live_text,
            "low battery is bad"
        );
        battery.level = Some(80.0);
        assert_eq!(
            color(&battery, &settings),
            theme::hue_text(theme::PillKind::Success)
        );
        let mut vpn = Shown::new(Item::Vpn, "wg0");
        vpn.on = Some(true);
        assert_eq!(color(&vpn, &settings), t.verdigris_text);
        vpn.on = Some(false);
        assert_eq!(color(&vpn, &settings), t.text_tertiary);
        assert_eq!(
            color(&Shown::unknown(Item::Ram), &settings),
            t.text_tertiary
        );
        assert_eq!(
            color(&Shown::new(Item::Net, "1K"), &settings),
            t.text_secondary
        );
    }

    #[test]
    fn the_tooltip_lists_every_item() {
        let mut readings = Readings::default();
        let mut ram = Shown::new(Item::Ram, "62%");
        ram.detail = "6.1 / 14.2 GiB".to_owned();
        readings.items.push(ram);
        let mut net = Shown::new(Item::Net, "1.2M");
        net.second = Some("340K".to_owned());
        readings.items.push(net);
        let tip = tooltip(&readings, &[Item::Ram, Item::Net]);
        assert!(
            tip.starts_with("Memory: 62% (6.1 / 14.2 GiB)\nNetwork: 1.2M ↓  340K ↑\n"),
            "{tip}"
        );
        // Before the first sample: just the names.
        assert!(tooltip(&Readings::default(), &[Item::Cpu]).starts_with("CPU\n"));
        let wlan = Item::from_id("net:wlan0").unwrap();
        assert_eq!(label(wlan), "Network wlan0");
    }

    #[test]
    fn the_vpn_line_names_the_interfaces() {
        let mut vpn = Shown::new(Item::Vpn, "wg0");
        vpn.on = Some(true);
        vpn.detail = "wg0 ✓, tun0".to_owned();
        let readings = Readings {
            items: vec![vpn.clone()],
        };
        assert!(
            tooltip(&readings, &[Item::Vpn]).starts_with("VPN: wg0 ✓, tun0\n"),
            "connected: the tunnels without the header text again"
        );
        let mut off = Shown::new(Item::Vpn, "off");
        off.on = Some(false);
        off.detail = "tun0".to_owned();
        let readings = Readings { items: vec![off] };
        assert!(tooltip(&readings, &[Item::Vpn]).starts_with("VPN: off (tun0)\n"));
        assert_eq!(vpn_tunnels(&vpn), Some("wg0 ✓, tun0"));
        assert_eq!(vpn_tunnels(&Shown::new(Item::Cpu, "3%")), None);
    }
}
