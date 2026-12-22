// SPDX-License-Identifier: GPL-3.0-or-later
//! "What's new": a card with the changes since the version that was used before,
//! shown once after an update, and on request from the command palette.
//!
//! * the rule for showing it at start ([`on_start`]) and the file that remembers the
//!   last version it was shown for (`last-seen-version` in the state folder, mode 600;
//!   not in the config file, which the user edits);
//! * the card's state, its keys and its view.
//!
//! The entries come from `CHANGELOG.md` (see `changelog.rs`) and are English only; the
//! card around them is translated.

use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, responsive, rich_text, row, scrollable, span, text, Id};
use iced::{Element, Length};

use crate::changelog::{self, Release, Style};
use crate::focus::{self, Scope, Spec};
use crate::fonts;
use crate::i18n::{self, fill, tr};
use crate::overlay::{self, CardKind, Place};
use crate::theme::{self, dim, ButtonKind};

/// The remembered version, in the state folder.
pub const FILE_NAME: &str = "last-seen-version";
/// More than this is not a version.
const MAX_FILE_BYTES: u64 = 64;
/// How many releases a manual look shows (the current one and the one before).
pub const MANUAL_RELEASES: usize = 2;

// ---------------------------------------------------------------------------
// The remembered version
// ---------------------------------------------------------------------------

/// The version stored in `dir`, if there is a readable one. Anything odd (too long,
/// not a version, no file) means `None`.
pub fn read_last_seen(dir: &Path) -> Option<String> {
    let mut text = String::new();
    std::fs::File::open(dir.join(FILE_NAME))
        .ok()?
        .take(MAX_FILE_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    if text.len() as u64 > MAX_FILE_BYTES {
        return None;
    }
    let version = text.trim();
    (changelog::core_version(version).is_some()
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+')))
    .then(|| version.to_owned())
}

/// Stores `version` in `dir` (created with mode 700 if missing): written to a
/// temporary file with mode 600, then renamed over the old one.
pub fn write_last_seen(dir: &Path, version: &str) -> std::io::Result<()> {
    if !dir.is_dir() {
        if let Some(parent) = dir.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::DirBuilder::new().mode(0o700).create(dir)?;
    }
    let tmp = dir.join(format!(".{FILE_NAME}.{}.tmp", std::process::id()));
    let written = (|| {
        // `create_new` never follows a link; a leftover of a crash is removed once.
        let open = || {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)
        };
        let mut out = match open() {
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                std::fs::remove_file(&tmp)?;
                open()?
            }
            other => other?,
        };
        out.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        out.write_all(format!("{version}\n").as_bytes())?;
        out.sync_all()?;
        std::fs::rename(&tmp, dir.join(FILE_NAME))
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// What start-up does about the card, without touching any file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartDecision {
    /// The releases to show (empty: no card).
    pub show: Vec<Release>,
    /// Whether the current version is to be remembered.
    pub remember: bool,
}

/// The rule for the card at start.
///
/// * A remembered version exists: show what is newer than it (nothing if it is the
///   current one), then remember the current version.
/// * Nothing remembered, but Patina has been used before (a config or session file
///   exists: an update from a version that did not remember it): show the current
///   version's notes once.
/// * Nothing remembered and nothing else either (the very first start): nothing is
///   new, show nothing; remember the version.
///
/// The version is remembered when the card is *shown* (not when it is dismissed), so
/// a card is never shown twice even if Patina is closed with it open.
pub fn decide(
    last_seen: Option<&str>,
    used_before: bool,
    current: &str,
    releases: &[Release],
) -> StartDecision {
    let remember = last_seen != Some(current);
    let show = match last_seen {
        Some(seen) => changelog::entries_since_in(releases, Some(seen), current),
        None if used_before => changelog::entries_since_in(releases, None, current),
        None => Vec::new(),
    };
    StartDecision { show, remember }
}

/// The start-up check: reads the remembered version from `dir`, decides and writes.
/// Without a folder nothing can be remembered, so nothing is shown. A failure to
/// write is logged and the card is shown anyway.
pub fn on_start(
    dir: Option<&Path>,
    used_before: bool,
    current: &str,
    releases: &[Release],
) -> Vec<Release> {
    let Some(dir) = dir else {
        return Vec::new();
    };
    let decision = decide(
        read_last_seen(dir).as_deref(),
        used_before,
        current,
        releases,
    );
    if decision.remember {
        if let Err(err) = write_last_seen(dir, current) {
            log::warn!(
                "could not remember the version for \"What's new\": {}",
                err.kind()
            );
        }
    }
    decision.show
}

// ---------------------------------------------------------------------------
// The card
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Close,
    /// The list was scrolled; carries the height of its visible part.
    Scrolled(f32),
}

/// What a key does while the card is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCommand {
    Close,
    /// Lines (negative: up).
    Line(i32),
    /// Pages (negative: up).
    Page(i32),
    Home,
    End,
}

/// The card's keys: Esc and Enter close it, the arrow keys, Page Up/Down, Home and End
/// scroll. Anything else is left to the focus ring (Tab, Space).
pub fn key_command(key: &Key, modifiers: Modifiers) -> Option<KeyCommand> {
    if modifiers.control() || modifiers.alt() || modifiers.logo() {
        return None;
    }
    let Key::Named(named) = key else { return None };
    Some(match named {
        Named::Escape | Named::Enter => KeyCommand::Close,
        Named::ArrowUp => KeyCommand::Line(-1),
        Named::ArrowDown => KeyCommand::Line(1),
        Named::PageUp => KeyCommand::Page(-1),
        Named::PageDown => KeyCommand::Page(1),
        Named::Home => KeyCommand::Home,
        Named::End => KeyCommand::End,
        _ => return None,
    })
}

/// The open card.
#[derive(Debug)]
pub struct State {
    releases: Vec<Release>,
    pub scroll_id: Id,
    /// Height of the visible part of the list, once known.
    viewport: Option<f32>,
    /// The close button is the only control; the ring is shown after a key press.
    pub focus: focus::Ring,
}

/// Pixels per arrow key press, at 100 % interface size.
const LINE_STEP: f32 = 40.0;

impl State {
    pub fn new(releases: Vec<Release>) -> Self {
        Self {
            releases,
            scroll_id: Id::unique(),
            viewport: None,
            focus: focus::Ring::starting_at(0),
        }
    }

    #[cfg(test)]
    pub fn releases(&self) -> &[Release] {
        &self.releases
    }

    pub fn set_viewport(&mut self, height: f32) {
        self.viewport = Some(height);
    }

    /// How far a scroll command moves (pixels, negative: up); `None` for Home and End.
    pub fn scroll_amount(&self, command: KeyCommand) -> Option<f32> {
        match command {
            KeyCommand::Line(lines) => Some(lines as f32 * dim::scaled(LINE_STEP)),
            // A page is a little less than the visible part, so one line of context stays.
            KeyCommand::Page(pages) => Some(
                pages as f32
                    * (self.viewport.unwrap_or(dim::scaled(300.0)) - dim::scaled(LINE_STEP))
                        .max(dim::scaled(LINE_STEP)),
            ),
            _ => None,
        }
    }
}

/// The section heading in the current language (headings of the Keep a Changelog
/// kinds are translated, others shown as written).
fn kind_label(kind: &str) -> String {
    match kind {
        "Added" => tr("Added").to_owned(),
        "Changed" => tr("Changed").to_owned(),
        "Deprecated" => tr("Deprecated").to_owned(),
        "Removed" => tr("Removed").to_owned(),
        "Fixed" => tr("Fixed").to_owned(),
        "Security" => tr("Security").to_owned(),
        other => other.to_owned(),
    }
}

/// One entry: a bullet and the text with its bold and code runs.
fn item_view<'a>(item: &str) -> Element<'a, Msg> {
    let t = theme::tokens();
    let spans: Vec<iced::widget::text::Span<'a, (), iced::Font>> = changelog::inline_runs(item)
        .into_iter()
        .map(|(run, style)| match style {
            Style::Plain => span(run).color(t.text_secondary),
            Style::Bold => span(run).color(t.text).font(fonts::UI_SEMIBOLD),
            Style::Code => span(run)
                .color(t.text_icon)
                .font(fonts::TERMINAL_FONT)
                .size(dim::font_small()),
        })
        .collect();
    let body = rich_text::<(), Msg, iced::Theme, iced::Renderer>(spans)
        .size(dim::font_ui())
        .width(Length::Fill);
    row![
        text("•")
            .size(dim::font_ui())
            .color(t.verdigris_text)
            .width(Length::Fixed(dim::space_xl())),
        body
    ]
    .into()
}

fn release_view<'a>(release: &Release) -> Element<'a, Msg> {
    let t = theme::tokens();
    let mut heading = row![text(release.version.clone())
        .size(dim::font_heading())
        .font(fonts::UI_SEMIBOLD)
        .color(t.text)]
    .spacing(dim::space_l())
    .align_y(iced::Alignment::Center);
    if let Some(date) = &release.date {
        heading = heading.push(
            text(date.clone())
                .size(dim::font_small())
                .color(t.text_weak),
        );
    }
    let mut content = column![heading].spacing(dim::space_m());
    for section in &release.sections {
        let mut block = column![].spacing(dim::space_s());
        if !section.kind.is_empty() {
            block = block.push(overlay::section_label(&kind_label(&section.kind)));
        }
        block = block.push(
            column(section.items.iter().map(|item| item_view(item))).spacing(dim::scaled(5.0)),
        );
        content = content.push(block);
    }
    content.into()
}

impl State {
    fn panel(
        &self,
        width: f32,
        list_height: f32,
        anim: f32,
        shown: Option<usize>,
    ) -> Element<'_, Msg> {
        let title = fill(
            tr("What's new in Patina {version}"),
            &[("version", env!("CARGO_PKG_VERSION"))],
        );
        let mut header =
            column![overlay::title_sized(title, dim::font_title())].spacing(dim::space_xs());
        if i18n::language() != i18n::Lang::En {
            header = header.push(overlay::hint(tr("The release notes are in English.")));
        }
        let releases = column(self.releases.iter().map(release_view)).spacing(dim::scaled(22.0));
        let list = scrollable(
            container(releases)
                .padding(iced::Padding {
                    right: dim::space_xl(),
                    ..iced::Padding::ZERO
                })
                .width(Length::Fill),
        )
        .direction(theme::scroll_vertical())
        .id(self.scroll_id.clone())
        .on_scroll(|viewport| Msg::Scrolled(viewport.bounds().height));
        let list = container(list).max_height(list_height);
        let hints = row![
            overlay::key_hint("↑↓", tr("scroll")),
            overlay::key_hint("Esc", tr("close"))
        ]
        .spacing(dim::scaled(14.0));
        let radius = dim::radius_button_large();
        let close = focus::scoped(Scope::WhatsNew, shown, || {
            focus::control(
                overlay::action(tr("Close"), ButtonKind::Primary, Some(Msg::Close)),
                Spec::press(Some(Msg::Close)),
                radius,
            )
        });
        let footer =
            row![hints, iced::widget::space::horizontal(), close].align_y(iced::Alignment::Center);
        let content = column![header, list, footer].spacing(dim::scaled(18.0));
        overlay::card(content, CardKind::Panel, anim)
            .padding(dim::scaled(22.0))
            .width(Length::Fixed(width))
            .into()
    }

    /// The modal card over the whole window.
    pub fn view(&self, anim: f32, shown: Option<usize>) -> Element<'_, Msg> {
        responsive(move |window| {
            let width = dim::scaled(560.0).min((window.width - 2.0 * dim::scaled(24.0)).max(0.0));
            // The card's other parts (title, footer, padding, gaps) and the margin to the window edge.
            let list_height =
                (window.height - dim::scaled(2.0 * 40.0 + 170.0)).max(dim::scaled(80.0));
            overlay::modal(
                self.panel(width, list_height, anim, shown),
                Place::Center,
                Some(Msg::Close),
                anim,
            )
        })
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn releases() -> Vec<Release> {
        changelog::parse("## [0.6.0] - 2026-12-22\n### Added\n- six\n## [0.5.1] - 2026-12-21\n### Added\n- five\n## [0.4.0]\n### Fixed\n- four\n")
    }

    fn versions(releases: &[Release]) -> Vec<&str> {
        releases
            .iter()
            .map(|release| release.version.as_str())
            .collect()
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("patina-whatsnew-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_rule_for_the_card_at_start() {
        let releases = releases();
        // Remembered and older: everything since.
        let decision = decide(Some("0.4.0"), true, "0.6.0", &releases);
        assert_eq!(versions(&decision.show), ["0.6.0", "0.5.1"]);
        assert!(decision.remember);
        // Remembered and the same: nothing, nothing to write.
        assert_eq!(
            decide(Some("0.6.0"), true, "0.6.0", &releases),
            StartDecision {
                show: Vec::new(),
                remember: false
            }
        );
        // Nothing remembered but used before (an update from an older Patina): the current notes.
        let decision = decide(None, true, "0.6.0", &releases);
        assert_eq!(versions(&decision.show), ["0.6.0"]);
        assert!(decision.remember);
        // The very first start: nothing is new.
        assert_eq!(
            decide(None, false, "0.6.0", &releases),
            StartDecision {
                show: Vec::new(),
                remember: true
            }
        );
        // A downgrade shows nothing but is remembered.
        assert_eq!(
            decide(Some("0.7.0"), true, "0.6.0", &releases),
            StartDecision {
                show: Vec::new(),
                remember: true
            }
        );
        // A remembered version that exists beats "used before": no current-only fallback.
        assert!(decide(Some("0.6.0"), false, "0.6.0", &releases)
            .show
            .is_empty());
    }

    #[test]
    fn the_remembered_version_is_a_private_file_and_survives_a_round_trip() {
        let dir = temp_dir("roundtrip");
        // The folder is created with mode 700, the file has mode 600.
        write_last_seen(&dir, "0.5.1").unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join(FILE_NAME)), 0o600);
        assert_eq!(read_last_seen(&dir).as_deref(), Some("0.5.1"));
        write_last_seen(&dir, "0.6.0").unwrap();
        assert_eq!(read_last_seen(&dir).as_deref(), Some("0.6.0"));
        assert_eq!(mode(&dir.join(FILE_NAME)), 0o600);
        // Nothing else is left in the folder.
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        // A looser file is made private again by the next write.
        std::fs::set_permissions(dir.join(FILE_NAME), std::fs::Permissions::from_mode(0o644))
            .unwrap();
        write_last_seen(&dir, "0.6.0").unwrap();
        assert_eq!(mode(&dir.join(FILE_NAME)), 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_remembered_version_counts_as_none() {
        let dir = temp_dir("broken");
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_last_seen(&dir), None, "no file");
        for content in [
            "",
            "\n",
            "garbage",
            "0.6",
            "0.6.0\n0.7.0",
            "0.6.0; rm -rf",
            "\u{0}0.6.0",
            &"9".repeat(500),
        ] {
            std::fs::write(dir.join(FILE_NAME), content).unwrap();
            assert_eq!(read_last_seen(&dir), None, "{content:?}");
        }
        std::fs::write(dir.join(FILE_NAME), [0xffu8, 0xfe, 0x00]).unwrap();
        assert_eq!(read_last_seen(&dir), None, "not text");
        std::fs::write(dir.join(FILE_NAME), "  0.6.0-rc1 \n").unwrap();
        assert_eq!(read_last_seen(&dir).as_deref(), Some("0.6.0-rc1"));
        // A symbolic link in place of the temporary file is not followed.
        let target = dir.join("target");
        std::fs::write(&target, "keep").unwrap();
        let tmp = dir.join(format!(".{FILE_NAME}.{}.tmp", std::process::id()));
        std::os::unix::fs::symlink(&target, &tmp).unwrap();
        write_last_seen(&dir, "0.6.0").unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
        assert_eq!(read_last_seen(&dir).as_deref(), Some("0.6.0"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn on_start_reads_decides_and_writes() {
        let releases = releases();
        let dir = temp_dir("on-start");
        // First start ever: no card, the version is remembered.
        assert!(on_start(Some(&dir), false, "0.6.0", &releases).is_empty());
        assert_eq!(read_last_seen(&dir).as_deref(), Some("0.6.0"));
        // Same version again: no card.
        assert!(on_start(Some(&dir), true, "0.6.0", &releases).is_empty());
        // An older version was remembered: the card, once.
        write_last_seen(&dir, "0.5.1").unwrap();
        assert_eq!(
            versions(&on_start(Some(&dir), true, "0.6.0", &releases)),
            ["0.6.0"]
        );
        assert_eq!(read_last_seen(&dir).as_deref(), Some("0.6.0"));
        assert!(
            on_start(Some(&dir), true, "0.6.0", &releases).is_empty(),
            "shown once"
        );
        // An update from a version that did not remember anything.
        std::fs::remove_file(dir.join(FILE_NAME)).unwrap();
        assert_eq!(
            versions(&on_start(Some(&dir), true, "0.6.0", &releases)),
            ["0.6.0"]
        );
        // No folder: nothing can be remembered, nothing is shown.
        assert!(on_start(None, true, "0.6.0", &releases).is_empty());
        // A folder that cannot be written: the card is shown anyway, nothing panics.
        let blocked = dir.join(FILE_NAME).join("inside");
        assert_eq!(
            versions(&on_start(Some(&blocked), true, "0.6.0", &releases)),
            ["0.6.0"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keys_of_the_card() {
        let none = Modifiers::empty();
        let key = |named: Named| key_command(&Key::Named(named), none);
        assert_eq!(key(Named::Escape), Some(KeyCommand::Close));
        assert_eq!(key(Named::Enter), Some(KeyCommand::Close));
        assert_eq!(key(Named::ArrowUp), Some(KeyCommand::Line(-1)));
        assert_eq!(key(Named::ArrowDown), Some(KeyCommand::Line(1)));
        assert_eq!(key(Named::PageUp), Some(KeyCommand::Page(-1)));
        assert_eq!(key(Named::PageDown), Some(KeyCommand::Page(1)));
        assert_eq!(key(Named::Home), Some(KeyCommand::Home));
        assert_eq!(key(Named::End), Some(KeyCommand::End));
        assert_eq!(key(Named::Tab), None, "Tab belongs to the focus ring");
        assert_eq!(key(Named::Space), None);
        assert_eq!(
            key_command(&Key::Named(Named::ArrowDown), Modifiers::CTRL),
            None
        );
        assert_eq!(key_command(&Key::Character("a".into()), none), None);
    }

    #[test]
    fn scroll_steps_scale_with_the_page() {
        let mut state = State::new(releases());
        assert_eq!(
            state.scroll_amount(KeyCommand::Line(1)),
            Some(dim::scaled(40.0))
        );
        assert_eq!(
            state.scroll_amount(KeyCommand::Line(-1)),
            Some(-dim::scaled(40.0))
        );
        assert_eq!(state.scroll_amount(KeyCommand::Home), None);
        let unknown = state.scroll_amount(KeyCommand::Page(1)).unwrap();
        assert!(unknown > 0.0);
        state.set_viewport(500.0);
        assert_eq!(
            state.scroll_amount(KeyCommand::Page(1)),
            Some(500.0 - dim::scaled(40.0))
        );
        assert_eq!(
            state.scroll_amount(KeyCommand::Page(-1)),
            Some(-(500.0 - dim::scaled(40.0)))
        );
        // A tiny viewport still moves.
        state.set_viewport(1.0);
        assert!(state.scroll_amount(KeyCommand::Page(1)).unwrap() >= dim::scaled(40.0));
    }

    #[test]
    fn the_card_builds_in_every_scheme_at_other_scales_and_in_german() {
        use crate::colors::{self, Scheme};
        let cases = crate::schemes::all_cases();
        for (scheme, percent) in cases {
            colors::set_scheme(scheme);
            theme::dim::set_ui_scale(percent);
            for language in [i18n::Lang::En, i18n::Lang::De] {
                i18n::set_language(language);
                let state = State::new(changelog::embedded());
                let _ = state.view(1.0, None);
                let _ = state.view(0.4, Some(0));
                let _ = State::new(Vec::new()).view(1.0, None);
            }
        }
        i18n::set_language(i18n::Lang::En);
        colors::set_scheme(Scheme::PatinaDark);
        theme::dim::set_ui_scale(100);
    }

    #[test]
    fn german_entries_exist() {
        i18n::set_language(i18n::Lang::De);
        assert_eq!(
            tr("What's new in Patina {version}"),
            "Neuigkeiten in Patina {version}"
        );
        assert_eq!(kind_label("Added"), "Hinzugefügt");
        assert_eq!(kind_label("Fixed"), "Behoben");
        assert_eq!(kind_label("Custom"), "Custom");
        i18n::set_language(i18n::Lang::En);
        assert_eq!(kind_label("Added"), "Added");
    }
}
