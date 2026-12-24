// SPDX-License-Identifier: GPL-3.0-or-later
//! The detail card of the performance meter: below the meter at the top right, the history of
//! the last minutes of every shown value and the busiest processes by CPU and memory.
//! A click outside (or Escape, or the meter again) closes it.

use iced::widget::canvas::{self, Canvas, Geometry, LineCap, LineJoin, Path, Program, Stroke};
use iced::widget::{
    column, container, mouse_area, opaque, responsive, row, scrollable, text, Space,
};
use iced::{Alignment, Element, Length, Padding, Point, Rectangle, Renderer, Size, Theme};

use super::history::{Point as Sample, SPAN_MS};
use super::view::{color, glyph, label};
use super::{sample, thresholds, Item, Proc, Shown, Snapshot};
use crate::config::MeterSettings;
use crate::i18n::{fill, tr};
use crate::icons;
use crate::overlay::{self, CardKind};
use crate::theme::{self, dim};

fn card_width() -> f32 {
    dim::scaled(600.0)
}

/// Items drawn on a fixed scale of 0 to 100.
fn percent_scale(item: Item) -> bool {
    matches!(
        item,
        Item::Cpu
            | Item::CpuCores
            | Item::Ram
            | Item::Swap
            | Item::PsiCpu
            | Item::PsiMem
            | Item::PsiIo
            | Item::DiskFill
            | Item::Gpu
            | Item::Battery
    )
}

/// A value of the history as text (for the range beside the sparkline).
pub fn fmt_value(item: Item, value: f32) -> String {
    match item {
        Item::Load1 | Item::Load5 | Item::Load15 => sample::fmt_load(value),
        Item::Net | Item::NetIf(_) | Item::Disk => sample::fmt_bytes(f64::from(value)),
        Item::Temp | Item::GpuTemp => format!("{}°", value.round() as i32),
        Item::SelfRam => sample::fmt_bytes(f64::from(value) * 1_048_576.0),
        Item::Ssh => format!("{}", value.round() as i64),
        Item::SelfCpu => format!("{}%", value.round() as i64),
        _ => sample::fmt_percent(value),
    }
}

/// The text of the current value in the card (with the second value and the details).
fn current(shown: &Shown) -> String {
    if let Some(tunnels) = super::view::vpn_tunnels(shown) {
        return tunnels.to_owned();
    }
    let mut value = shown.text.clone();
    if let Some(second) = &shown.second {
        match shown.item {
            Item::Net | Item::NetIf(_) => value = format!("↓ {value}  ↑ {second}"),
            _ => value = format!("{value} {second}"),
        }
    }
    if !shown.detail.is_empty() {
        value = format!("{value}  ·  {}", shown.detail);
    }
    value
}

/// The card over the whole window; `close` is sent by a click beside it.
pub fn overlay<'a, M: Clone + 'a>(
    snapshot: &'a Snapshot,
    items: &'a [Item],
    settings: &'a MeterSettings,
    anim: f32,
    close: M,
) -> Element<'a, M> {
    responsive(move |window: Size| {
        let width = card_width()
            .min(window.width - 2.0 * dim::space_m())
            .max(0.0);
        let x = (window.width - width - dim::bar_pad_right()).max(0.0);
        let y = dim::header_height() - dim::space_xs();
        let max_height = (window.height - y - dim::space_xl()).max(0.0);
        let body = scrollable(content(snapshot, items, settings))
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style);
        let card = overlay::card(body, CardKind::Menu, anim)
            .padding(dim::space_l())
            .width(Length::Fixed(width))
            .max_height(max_height);
        let positioned = container(opaque(card))
            .padding(Padding {
                top: y,
                left: x,
                right: 0.0,
                bottom: 0.0,
            })
            .width(Length::Fill)
            .height(Length::Fill);
        mouse_area(positioned)
            .on_press(close.clone())
            .on_right_press(close.clone())
            .interaction(iced::mouse::Interaction::Idle)
            .into()
    })
    .into()
}

fn content<'a, M: 'a>(
    snapshot: &Snapshot,
    items: &[Item],
    settings: &MeterSettings,
) -> Element<'a, M> {
    let t = theme::tokens();
    let mut rows = column![overlay::section_label(tr("Performance"))].spacing(dim::space_s());
    let card = snapshot.card.as_ref();
    for item in items {
        let unknown = Shown::unknown(*item);
        let shown = snapshot.readings.get(*item).unwrap_or(&unknown);
        let ring = card.and_then(|card| card.history.iter().find(|(i, _)| i == item));
        let name = row![
            icons::icon(glyph(*item), t.text_tertiary, dim::scaled(16.0)),
            text(label(*item))
                .size(dim::font_ui())
                .wrapping(text::Wrapping::None)
        ]
        .spacing(dim::space_s())
        .align_y(Alignment::Center);
        let value = text(current(shown))
            .size(dim::font_small())
            .font(crate::fonts::TERMINAL_FONT)
            .color(color(shown, settings))
            .wrapping(text::Wrapping::None);
        let left = column![name, value]
            .spacing(dim::space_xxs())
            .width(Length::Fixed(dim::scaled(220.0)));
        let graph: Element<'a, M> = match (ring, card) {
            (Some((_, ring)), Some(card)) if ring.len() > 1 => {
                let range = ring.range().map_or(String::new(), |(low, high)| {
                    format!("{} – {}", fmt_value(*item, low), fmt_value(*item, high))
                });
                column![
                    Canvas::new(Sparkline {
                        points: ring.points().copied().collect(),
                        now_ms: card.now_ms,
                        fixed: percent_scale(*item),
                        limits: thresholds(settings, *item),
                    })
                    .width(Length::Fill)
                    .height(dim::scaled(28.0)),
                    text(range)
                        .size(dim::font_caption())
                        .color(t.text_weak)
                        .wrapping(text::Wrapping::None),
                ]
                .spacing(dim::space_xxs())
                .width(Length::Fill)
                .into()
            }
            _ => Space::new().width(Length::Fill).into(),
        };
        rows = rows.push(overlay::divider());
        rows = rows.push(
            row![left, graph]
                .spacing(dim::space_l())
                .align_y(Alignment::Center),
        );
    }
    let empty: &[Proc] = &[];
    let cpu = card.and_then(|c| c.top_cpu.as_deref());
    let ram = card.and_then(|c| c.top_ram.as_deref());
    let top = row![
        top_list(tr("Top CPU"), cpu.unwrap_or(empty), cpu.is_none(), |p| {
            format!("{}%", p.cpu.round() as i64)
        }),
        top_list(tr("Top memory"), ram.unwrap_or(empty), ram.is_none(), |p| {
            sample::fmt_bytes(p.ram_bytes as f64)
        }),
    ]
    .spacing(dim::space_xl());
    let seconds = f64::from(settings.interval_ms.max(1)) / 1000.0;
    let footer = overlay::hint(fill(
        tr("The last 5 minutes, every {seconds} s. Only this computer is measured."),
        &[("seconds", &format!("{seconds}"))],
    ));
    column![rows, Space::new().height(dim::space_s()), top, footer]
        .spacing(dim::space_m())
        .into()
}

fn top_list<'a, M: 'a>(
    title: &str,
    procs: &[Proc],
    waiting: bool,
    value: impl Fn(&Proc) -> String,
) -> Element<'a, M> {
    let t = theme::tokens();
    let mut list = column![overlay::section_label(title)].spacing(dim::space_xs());
    if waiting {
        list = list.push(overlay::hint(tr("Measuring…")));
    }
    for proc in procs {
        list = list.push(
            row![
                text(proc.name.clone())
                    .size(dim::font_small())
                    .wrapping(text::Wrapping::None)
                    .width(Length::Fill),
                text(proc.pid.to_string())
                    .size(dim::font_caption())
                    .color(t.text_weak)
                    .font(crate::fonts::TERMINAL_FONT),
                text(value(proc))
                    .size(dim::font_small())
                    .font(crate::fonts::TERMINAL_FONT)
                    .color(t.text_secondary)
                    .width(Length::Fixed(dim::scaled(48.0)))
                    .align_x(iced::alignment::Horizontal::Right),
            ]
            .spacing(dim::space_s())
            .align_y(Alignment::Center),
        );
    }
    list.width(Length::FillPortion(1)).into()
}

/// The values of the last minutes as a line with the area below it.
struct Sparkline {
    points: Vec<Sample>,
    now_ms: u32,
    /// 0 to 100 (percent); else 0 to the largest value.
    fixed: bool,
    limits: Option<(f32, f32)>,
}

impl Sparkline {
    fn top(&self) -> f32 {
        if self.fixed {
            return 100.0;
        }
        let ring_max = self
            .points
            .iter()
            .flat_map(|p| [p.value, p.second])
            .filter(|v| v.is_finite())
            .fold(0.0f32, f32::max);
        ring_max.max(1e-3) * 1.1
    }
}

impl<M> Program<M> for Sparkline {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<Geometry> {
        let t = theme::tokens();
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let top = self.top();
        let start = self.now_ms.saturating_sub(SPAN_MS);
        let x = |t_ms: u32| {
            bounds.width * (t_ms.saturating_sub(start) as f32 / SPAN_MS as f32).clamp(0.0, 1.0)
        };
        let y = |value: f32| bounds.height * (1.0 - (value / top).clamp(0.0, 1.0));
        frame.fill(
            &Path::rounded_rectangle(Point::ORIGIN, bounds.size(), dim::radius_small().into()),
            t.fill_faint,
        );
        if let (true, Some((warn, crit))) = (self.fixed, self.limits) {
            for limit in [warn, crit] {
                let ly = y(limit);
                frame.stroke(
                    &Path::line(Point::new(0.0, ly), Point::new(bounds.width, ly)),
                    Stroke::default()
                        .with_width(dim::scaled_hairline(1.0))
                        .with_color(t.line),
                );
            }
        }
        let series = |second: bool| -> Vec<Point> {
            self.points
                .iter()
                .map(|p| (p.t_ms, if second { p.second } else { p.value }))
                .filter(|(_, v)| v.is_finite())
                .map(|(t_ms, v)| Point::new(x(t_ms), y(v)))
                .collect()
        };
        let main = series(false);
        if main.len() > 1 {
            let area = Path::new(|b| {
                b.move_to(Point::new(main[0].x, bounds.height));
                for point in &main {
                    b.line_to(*point);
                }
                b.line_to(Point::new(main[main.len() - 1].x, bounds.height));
                b.close();
            });
            frame.fill(&area, t.verdigris_soft);
        }
        let stroke = |color| {
            Stroke::default()
                .with_width(dim::scaled(1.5))
                .with_color(color)
                .with_line_cap(LineCap::Round)
                .with_line_join(LineJoin::Round)
        };
        for (points, color) in [(main, t.verdigris_text), (series(true), t.copper_text)] {
            if points.len() > 1 {
                let line = Path::new(|b| {
                    b.move_to(points[0]);
                    for point in &points[1..] {
                        b.line_to(*point);
                    }
                });
                frame.stroke(&line, stroke(color));
            }
        }
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meter::history::Ring;
    use crate::meter::{CardData, Readings};

    /// The ring's newest value.
    fn newest(ring: &Ring) -> Option<f32> {
        ring.points().last().map(|p| p.value)
    }

    #[test]
    fn values_and_ranges_read_well() {
        assert_eq!(fmt_value(Item::Cpu, 37.4), "37%");
        assert_eq!(fmt_value(Item::Load1, 1.234), "1.23");
        assert_eq!(fmt_value(Item::Net, 2048.0), "2.0K");
        assert_eq!(fmt_value(Item::Temp, 55.4), "55°");
        assert_eq!(fmt_value(Item::SelfRam, 180.0), "180M");
        let mut net = Shown::new(Item::Net, "1.2M");
        net.second = Some("4K".to_owned());
        assert_eq!(current(&net), "↓ 1.2M  ↑ 4K");
        let mut ram = Shown::new(Item::Ram, "62%");
        ram.detail = "6.1 / 14.2 GiB".to_owned();
        assert_eq!(current(&ram), "62%  ·  6.1 / 14.2 GiB");
    }

    #[test]
    fn the_scale_fits_the_values() {
        let mut ring = Ring::default();
        ring.push(0, 10.0, Some(30.0));
        ring.push(1000, 20.0, None);
        assert_eq!(newest(&ring), Some(20.0));
        let line = Sparkline {
            points: ring.points().copied().collect(),
            now_ms: 1000,
            fixed: false,
            limits: None,
        };
        assert!((line.top() - 33.0).abs() < 0.01);
        let percent = Sparkline {
            fixed: true,
            ..line
        };
        assert_eq!(percent.top(), 100.0);
    }

    #[test]
    fn the_card_builds_with_and_without_data() {
        let settings = MeterSettings::default();
        let items = [Item::Cpu, Item::Net];
        let mut snapshot = Snapshot::default();
        let _ = content::<()>(&snapshot, &items, &settings);
        let mut ring = Ring::default();
        ring.push(0, 5.0, None);
        ring.push(2000, 7.0, None);
        snapshot.readings = Readings {
            items: vec![Shown::new(Item::Cpu, "7%")],
        };
        snapshot.card = Some(CardData {
            history: vec![(Item::Cpu, ring)],
            now_ms: 2000,
            top_cpu: Some(vec![Proc {
                pid: 1,
                name: "init".to_owned(),
                cpu: 1.0,
                ram_bytes: 1 << 20,
            }]),
            top_ram: None,
        });
        let _ = content::<()>(&snapshot, &items, &settings);
    }
}
