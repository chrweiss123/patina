// SPDX-License-Identifier: GPL-3.0-or-later
//! How wide a plugin sidebar is (Patina 2.3.1): the user drags its left edge, a double click
//! there gives it the width its plugin prefers again. The built-in panels keep
//! `sidebar::WIDTH`.
//!
//! A plugin sidebar starts at the `preferred_width` of its `[[panel]]` (API 5; 340 for older
//! plugins) and is never narrower than its `min_width` (280 without one) nor wider than 1600
//! or than the window leaves for the terminal ([`TERMINAL_ROOM`]). Widths are unscaled pixels
//! (drawn with `dim::scaled`, like everything else).
//!
//! What the user chose is kept per plugin and sidebar in
//! `$XDG_STATE_HOME/patina/sidebar-widths.json` (not the config file the user edits): mode 600,
//! written atomically when a drag ends. Reading never fails loudly: a missing, oversized or
//! broken file, or an entry of the wrong shape, only means "no width chosen" for it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use iced::widget::{container, mouse_area, Space};
use iced::{Element, Length, Task};

use crate::plugin::manifest::PanelWidth;
use crate::plugin_panel_app::Msg as PanelMsg;
use crate::theme::{self, dim};
use crate::{App, Message, Win};

/// The file in the state folder.
pub const FILE_NAME: &str = "sidebar-widths.json";
/// Its format; other versions are ignored.
const VERSION: u32 = 1;
/// The largest file read (far above what [`MAX_ENTRIES`] entries take).
const MAX_FILE_BYTES: u64 = 64 * 1024;
/// The most widths kept.
const MAX_ENTRIES: usize = 256;
/// The room a plugin sidebar leaves for the terminal beside it (unscaled pixels).
pub const TERMINAL_ROOM: f32 = 360.0;
/// The width of the drag handle on the left edge of a plugin sidebar (unscaled pixels).
pub const HANDLE: f32 = 6.0;

/// `width` within what a sidebar of `size` may take in a window `window` wide (all unscaled):
/// at least its minimum, at most 1600 and what leaves [`TERMINAL_ROOM`] for the terminal (in a
/// window too narrow for both, the minimum wins).
pub fn clamp(width: f32, size: PanelWidth, window: f32) -> f32 {
    let min = f32::from(size.min);
    let max = (window - TERMINAL_ROOM)
        .min(f32::from(PanelWidth::MAX))
        .max(min);
    if width.is_nan() {
        return f32::from(size.preferred).clamp(min, max);
    }
    width.clamp(min, max).round()
}

/// The widths the user chose, per plugin and sidebar (unscaled pixels).
#[derive(Debug, Default)]
pub struct Store {
    widths: BTreeMap<(String, String), u16>,
    /// The file (`None`: nothing is written, as in tests).
    path: Option<PathBuf>,
}

impl Store {
    /// The widths of the file at `path` (none without one).
    pub fn open(path: Option<PathBuf>) -> Self {
        let widths = path
            .as_deref()
            .and_then(
                |path| match crate::config::read_bounded(path, MAX_FILE_BYTES) {
                    Ok(text) => text,
                    Err(err) => {
                        log::warn!("the sidebar widths could not be read: {err}");
                        None
                    }
                },
            )
            .map(|text| parse(&text))
            .unwrap_or_default();
        Store { widths, path }
    }

    /// The file in Patina's state folder (`None` in tests).
    pub fn default_path() -> Option<PathBuf> {
        crate::logging::state_dir().map(|dir| dir.join(FILE_NAME))
    }

    /// The width the user chose for sidebar `panel` of `plugin`, if any.
    pub fn get(&self, plugin: &str, panel: &str) -> Option<f32> {
        self.widths
            .get(&(plugin.to_owned(), panel.to_owned()))
            .map(|width| f32::from(*width))
    }

    /// Keeps `width` (already clamped) for sidebar `panel` of `plugin`; `None` forgets it (the
    /// sidebar takes its preferred width again).
    pub fn set(&mut self, plugin: &str, panel: &str, width: Option<f32>) {
        let key = (plugin.to_owned(), panel.to_owned());
        match width.filter(|width| width.is_finite()) {
            Some(width) if self.widths.contains_key(&key) || self.widths.len() < MAX_ENTRIES => {
                let width = width.clamp(f32::from(PanelWidth::MIN), f32::from(PanelWidth::MAX));
                self.widths.insert(key, width.round() as u16);
            }
            Some(_) => {}
            None => {
                self.widths.remove(&key);
            }
        }
    }

    /// The width sidebar `panel` of `plugin` (with the widths `size`) has in a window `window`
    /// wide (unscaled): the user's or the preferred one, clamped.
    pub fn width(&self, plugin: &str, panel: &str, size: PanelWidth, window: f32) -> f32 {
        let chosen = self.get(plugin, panel).unwrap_or(f32::from(size.preferred));
        clamp(chosen, size, window)
    }

    /// Writes the file (nothing without one).
    pub fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        write(path, &serialize(&self.widths))
    }
}

/// The drag on the left edge of a window's plugin sidebar.
#[derive(Debug, Default)]
pub struct Resize {
    /// The left button went down on the handle and is not up yet.
    pub dragging: bool,
    /// The pointer is over the handle.
    pub hovered: bool,
    /// The width changed during this drag (only then is it written).
    moved: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// The left button went down on the handle.
    Start,
    /// The pointer moved during the drag, to this x (logical pixels in the window).
    Move(i32),
    /// The left button went up.
    End,
    /// A double click on the handle: the preferred width again.
    Reset,
    /// The pointer came onto the handle or left it.
    Hover(bool),
}

fn message(msg: Msg) -> Message {
    Message::Sidebar(crate::sidebar::Msg::PluginPanel(PanelMsg::Resize(msg)))
}

/// The handle on the left edge of a plugin sidebar: a thin strip with the resize pointer that
/// shows a line while the pointer is over it or drags it.
pub fn handle<'a>(resize: &Resize) -> Element<'a, Message> {
    let shown = resize.dragging || resize.hovered;
    let line = container(Space::new())
        .width(Length::Fixed(dim::scaled_hairline(2.0)))
        .height(Length::Fill)
        .style(move |_| {
            let t = theme::tokens();
            container::Style {
                background: shown.then_some(iced::Background::Color(t.focus_ring)),
                ..container::Style::default()
            }
        });
    let strip = container(line)
        .center_x(Length::Fixed(dim::scaled(HANDLE)))
        .height(Length::Fill);
    mouse_area(strip)
        .interaction(iced::mouse::Interaction::ResizingHorizontally)
        .on_press(message(Msg::Start))
        .on_release(message(Msg::End))
        .on_double_click(message(Msg::Reset))
        .on_enter(message(Msg::Hover(true)))
        .on_exit(message(Msg::Hover(false)))
        .into()
}

impl App {
    /// The width of the plugin sidebar of `win` (unscaled pixels), as it is drawn.
    pub(crate) fn plugin_sidebar_width(&self, win: &Win) -> f32 {
        let Some(open) = win.plugin_panel.open.as_ref() else {
            return crate::sidebar::WIDTH;
        };
        let size = self
            .plugins
            .find(&open.plugin)
            .map(|plugin| plugin.installed.manifest.panel_width(&open.panel))
            .unwrap_or_default();
        self.sidebar_widths
            .width(&open.plugin, &open.panel, size, unscaled(win.window_width))
    }

    /// The room for the content of the plugin sidebar of `win` (logical pixels): its width
    /// without the frame's padding.
    pub(crate) fn plugin_sidebar_body_width(&self, win: &Win) -> f32 {
        body_width(self.plugin_sidebar_width(win))
    }

    /// While the left button is down on the handle: where the pointer goes and the release,
    /// anywhere in the window.
    pub(crate) fn plugin_sidebar_subscription(&self) -> iced::Subscription<Message> {
        if !self.windows().any(|win| win.plugin_panel.resize.dragging) {
            return iced::Subscription::none();
        }
        iced::event::listen_with(|event, _status, window| {
            let msg = match event {
                iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
                    Msg::Move(position.x.round() as i32)
                }
                iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
                    iced::mouse::Button::Left,
                )) => Msg::End,
                _ => return None,
            };
            Some(crate::windows::in_window(window, message(msg)))
        })
    }

    pub(crate) fn plugin_sidebar_resize(&mut self, msg: Msg) -> Task<Message> {
        let Some((plugin, panel)) = self
            .w
            .plugin_panel
            .open
            .as_ref()
            .map(|open| (open.plugin.clone(), open.panel.clone()))
        else {
            self.w.plugin_panel.resize = Resize::default();
            return Task::none();
        };
        let size = self
            .plugins
            .find(&plugin)
            .map(|found| found.installed.manifest.panel_width(&panel))
            .unwrap_or_default();
        let window = unscaled(self.w.window_width);
        let resize = &mut self.w.plugin_panel.resize;
        match msg {
            Msg::Hover(over) => resize.hovered = over,
            Msg::Start => {
                resize.dragging = true;
                resize.moved = false;
            }
            Msg::Move(x) if resize.dragging => {
                // The sidebar ends at the window's right edge less the gap beside it; the
                // pointer stays in the middle of the handle.
                let right = self.w.window_width - dim::pane_gap();
                let width = unscaled(right - x as f32) - HANDLE / 2.0;
                let width = clamp(width, size, window);
                if self.sidebar_widths.get(&plugin, &panel) != Some(width) {
                    self.sidebar_widths.set(&plugin, &panel, Some(width));
                    resize.moved = true;
                }
            }
            Msg::Move(_) => {}
            Msg::End => {
                let moved = resize.dragging && resize.moved;
                resize.dragging = false;
                resize.moved = false;
                if moved {
                    self.save_sidebar_widths();
                }
            }
            Msg::Reset => {
                *resize = Resize {
                    hovered: resize.hovered,
                    ..Resize::default()
                };
                self.sidebar_widths.set(&plugin, &panel, None);
                self.save_sidebar_widths();
            }
        }
        Task::none()
    }

    fn save_sidebar_widths(&mut self) {
        if let Err(err) = self.sidebar_widths.save() {
            log::warn!("the sidebar widths could not be saved: {err}");
        }
    }
}

/// The height of a sidebar's content in a window `window` high (logical pixels; an estimate:
/// the window without its header, the gap below the sidebar, the frame's padding, title row,
/// divider and key hint).
pub fn body_height(window: f32) -> f32 {
    let frame = dim::header_height()
        + dim::pane_gap()
        + 2.0 * dim::space_l()
        + dim::scaled(26.0)
        + dim::scaled_hairline(1.0)
        + (dim::font_small() * 1.3).ceil()
        + 3.0 * dim::space_s();
    (window - frame).max(0.0)
}

/// Logical pixels in unscaled ones.
fn unscaled(logical: f32) -> f32 {
    logical / dim::ui_scale().max(0.1)
}

/// The room for a sidebar's content (logical pixels) at sidebar width `width` (unscaled).
pub fn body_width(width: f32) -> f32 {
    (dim::scaled(width) - 2.0 * dim::space_l()).max(0.0)
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    crate::logging::write_state_file(path, false, |out| {
        std::io::Write::write_all(out, text.as_bytes())
    })
    .map_err(|err| err.to_string())
}

/// The widths of a file's text: entries of the wrong shape are left out, the rest is kept.
fn parse(text: &str) -> BTreeMap<(String, String), u16> {
    let mut widths = BTreeMap::new();
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return widths;
    };
    if value.get("version").and_then(serde_json::Value::as_u64) != Some(u64::from(VERSION)) {
        return widths;
    }
    let Some(entries) = value.get("widths").and_then(serde_json::Value::as_array) else {
        return widths;
    };
    let range = u64::from(PanelWidth::MIN)..=u64::from(PanelWidth::MAX);
    for entry in entries {
        if widths.len() == MAX_ENTRIES {
            break;
        }
        let name = |key: &str| {
            entry
                .get(key)
                .and_then(serde_json::Value::as_str)
                .filter(|name| crate::plugin::valid_name(name))
        };
        let width = entry
            .get("width")
            .and_then(serde_json::Value::as_u64)
            .filter(|width| range.contains(width));
        if let (Some(plugin), Some(panel), Some(width)) = (name("plugin"), name("panel"), width) {
            widths.insert((plugin.to_owned(), panel.to_owned()), width as u16);
        }
    }
    widths
}

fn serialize(widths: &BTreeMap<(String, String), u16>) -> String {
    let entries: Vec<serde_json::Value> = widths
        .iter()
        .map(|((plugin, panel), width)| {
            serde_json::json!({"plugin": plugin, "panel": panel, "width": width})
        })
        .collect();
    serde_json::json!({"version": VERSION, "widths": entries}).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;

    const OWN: PanelWidth = PanelWidth {
        min: 400,
        preferred: 560,
    };

    #[test]
    fn widths_stay_within_the_minimum_the_cap_and_the_window() {
        let older = PanelWidth::default();
        // A wide window: the minimum, the preferred width, the cap of 1600.
        assert_eq!(clamp(100.0, older, 3000.0), 280.0);
        assert_eq!(clamp(340.0, older, 3000.0), 340.0);
        assert_eq!(clamp(5000.0, older, 3000.0), 1600.0);
        // The window leaves 360 for the terminal.
        assert_eq!(clamp(1200.0, OWN, 1000.0), 640.0);
        // Too narrow for both: the minimum wins.
        assert_eq!(clamp(1200.0, OWN, 600.0), 400.0);
        assert_eq!(clamp(f32::NAN, OWN, 3000.0), 560.0);
        assert_eq!(clamp(f32::INFINITY, OWN, 3000.0), 1600.0);
        assert_eq!(clamp(f32::NEG_INFINITY, OWN, 3000.0), 400.0);
        assert_eq!(clamp(431.4, OWN, 3000.0), 431.0);
    }

    #[test]
    fn a_sidebar_starts_at_its_preferred_width_until_the_user_chooses() {
        let mut store = Store::default();
        assert_eq!(store.width("alarms", "list", OWN, 1440.0), 560.0);
        assert_eq!(
            store.width("alarms", "list", PanelWidth::default(), 1440.0),
            340.0
        );
        store.set("alarms", "list", Some(720.0));
        assert_eq!(store.width("alarms", "list", OWN, 1440.0), 720.0);
        // Per plugin and sidebar.
        assert_eq!(store.width("alarms", "filters", OWN, 1440.0), 560.0);
        assert_eq!(store.width("other", "list", OWN, 1440.0), 560.0);
        // A smaller window narrows it without forgetting the choice.
        assert_eq!(store.width("alarms", "list", OWN, 900.0), 540.0);
        assert_eq!(store.get("alarms", "list"), Some(720.0));
        // The reset forgets it.
        store.set("alarms", "list", None);
        assert_eq!(store.width("alarms", "list", OWN, 1440.0), 560.0);
        store.set("alarms", "list", Some(f32::NAN));
        assert_eq!(store.get("alarms", "list"), None);
    }

    #[test]
    fn widths_survive_a_restart_and_a_broken_file_is_no_width() {
        let temp = TempDir::new();
        let path = temp.0.join("state").join("patina").join(FILE_NAME);
        let mut store = Store::open(Some(path.clone()));
        assert_eq!(store.get("alarms", "list"), None);
        store.set("alarms", "list", Some(612.0));
        store.set("hosts-list", "hosts", Some(300.0));
        store.save().unwrap();
        assert_eq!(crate::hosts::files::test_support::mode(&path), 0o600);
        let again = Store::open(Some(path.clone()));
        assert_eq!(again.get("alarms", "list"), Some(612.0));
        assert_eq!(again.get("hosts-list", "hosts"), Some(300.0));
        // Broken, foreign or hostile files: nothing, or only the good entries.
        for (text, kept) in [
            ("not json", None),
            ("[]", None),
            (
                r#"{"version": 2, "widths": [{"plugin": "a", "panel": "b", "width": 500}]}"#,
                None,
            ),
            (r#"{"version": 1, "widths": {"a": 500}}"#, None),
            (
                r#"{"version": 1, "widths": [{"plugin": "A/..", "panel": "b", "width": 500}, {"plugin": "a", "panel": "b", "width": 500}]}"#,
                Some(500.0),
            ),
            (
                r#"{"version": 1, "widths": [{"plugin": "a", "panel": "b", "width": 9000}]}"#,
                None,
            ),
            (
                r#"{"version": 1, "widths": [{"plugin": "a", "panel": "b", "width": -3}]}"#,
                None,
            ),
            (
                r#"{"version": 1, "widths": [{"plugin": "a", "panel": "b", "width": 400.5}]}"#,
                None,
            ),
        ] {
            std::fs::write(&path, text).unwrap();
            assert_eq!(
                Store::open(Some(path.clone())).get("a", "b"),
                kept,
                "{text}"
            );
        }
        std::fs::write(&path, "x".repeat(MAX_FILE_BYTES as usize + 1)).unwrap();
        assert_eq!(Store::open(Some(path.clone())).widths.len(), 0);
        // Without a file nothing is written.
        assert_eq!(Store::default().save(), Ok(()));
    }

    #[test]
    fn the_number_of_widths_is_bounded() {
        let mut store = Store::default();
        for n in 0..MAX_ENTRIES + 10 {
            store.set(&format!("p{n}"), "list", Some(500.0));
        }
        assert_eq!(store.widths.len(), MAX_ENTRIES);
        // One kept already can still change.
        store.set("p0", "list", Some(600.0));
        assert_eq!(store.get("p0", "list"), Some(600.0));
        let text = serialize(&store.widths);
        assert_eq!(parse(&text).len(), MAX_ENTRIES);
        assert!((text.len() as u64) < MAX_FILE_BYTES);
    }
}
