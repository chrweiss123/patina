// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Tool check" section of the System page (Advanced → System): the programs of
//! [`crate::toolcheck`], whether each is found, what needs it and how it is installed.
//!
//! The rows are no `setting` rows: program names are no labels of options (the settings search
//! leads to the section). Paths are shown with the home folder as `~`; presentation mode masks
//! the rest like every text of the dialog.

use iced::widget::{column, container, row};
use iced::{Alignment, Element, Length};

use crate::fonts;
use crate::i18n::{count_text, fill, tr};
use crate::overlay;
use crate::present_view::text;
use crate::settings_pages::{button_of, section};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind, PillKind};
use crate::toolcheck::{Need, Report, Row};

/// The section: what the check does and "Check again", then a row per program once checked.
pub fn tool_check(report: Option<&Report>) -> Element<'_, Message> {
    let summary = match report {
        None => tr("Not checked yet.").to_owned(),
        Some(report) if report.missing() == 0 => {
            tr("Every program a feature needs is there.").to_owned()
        }
        Some(report) => count_text(
            report.missing(),
            "1 program a feature needs is missing.",
            "{count} programs a feature needs are missing.",
        ),
    };
    let button = if report.is_some() {
        tr("Check again")
    } else {
        tr("Check now")
    };
    let intro = row![
        column![
            text(summary).size(dim::font_ui()),
            overlay::hint(tr("Patina only looks for the programs in PATH on this computer: it starts nothing and installs nothing. Programs on hosts (tmux, mosh-server) are not checked here.")),
        ]
        .spacing(dim::space_xxs())
        .width(Length::Fill),
        button_of(button, ButtonKind::Secondary, Some(Message::CheckTools)),
    ]
    .spacing(dim::space_xl())
    .align_y(Alignment::Center)
    .padding([dim::scaled(10.0), 0.0]);
    let mut rows: Vec<Element<'_, Message>> = vec![intro.into()];
    if let Some(report) = report {
        rows.extend(report.rows.iter().map(|line| tool_row(report, line)));
    }
    section(Some(tr("Tool check")), rows)
}

/// The pill of a program: found, missing (in the live colour when ssh is missing), not found
/// (a coding agent: only information).
fn status(line: &Row) -> Element<'static, Message> {
    let (label, kind) = match (&line.path, line.tool.need) {
        (Some(_), _) => (tr("Found"), PillKind::Verdigris),
        (None, Need::Required) => (tr("Missing"), PillKind::Live),
        (None, Need::Optional) => (tr("Missing"), PillKind::Copper),
        (None, Need::Info) => (tr("Not found"), PillKind::Neutral),
    };
    overlay::pill(label, kind)
}

fn need_label(need: Need) -> &'static str {
    match need {
        Need::Required => tr("Required"),
        Need::Optional => tr("Optional"),
        Need::Info => tr("Information"),
    }
}

/// One program: name, pills, what needs it, where it is or how to get it, "Copy" for the
/// install command.
fn tool_row<'a>(report: &Report, line: &'a Row) -> Element<'a, Message> {
    let name = row![
        text(line.tool.program)
            .size(dim::font_ui())
            .font(fonts::TERMINAL_FONT),
        status(line),
        overlay::pill(need_label(line.tool.need), PillKind::Neutral),
    ]
    .spacing(dim::space_s())
    .align_y(Alignment::Center);
    let mut texts = column![name, overlay::hint(line.tool.features_text())]
        .spacing(dim::space_xxs())
        .width(Length::Fill);
    if let Some(path) = line.shown_path(report.home.as_deref()) {
        texts = texts.push(overlay::hint(fill(
            tr("Found at {path}"),
            &[("path", &path)],
        )));
    }
    if let Some(hint) = line.missing_hint(report.manager) {
        texts = texts.push(overlay::hint(hint));
    }
    let copy = line
        .path
        .is_none()
        .then(|| line.tool.install_command(report.manager))
        .flatten()
        .map(|command| {
            button_of(
                tr("Copy"),
                ButtonKind::Secondary,
                Some(Message::CopyText(command)),
            )
        });
    container(
        row![texts]
            .push(copy)
            .spacing(dim::space_xl())
            .align_y(Alignment::Center),
    )
    .padding([dim::scaled(8.0), 0.0])
    .width(Length::Fill)
    .into()
}

#[cfg(test)]
mod tests {
    use crate::config::Settings;
    use crate::keymap::Keymap;
    use crate::settings_ui::{Category, Message, Outcome, State};
    use crate::toolcheck::{check_in, Manager, Report, TOOLS};
    use std::path::PathBuf;

    fn state() -> State {
        State::with_hosts(crate::settings_hosts::State::with_paths(None, None))
    }

    #[test]
    fn choosing_the_page_checks_and_copy_goes_to_the_application() {
        let (settings, keymap) = (Settings::default(), Keymap::default());
        let mut state = state();
        assert!(state.tools.is_none());
        let _ = state.update(Message::Select(Category::System), &settings, &keymap);
        let report = state
            .tools
            .clone()
            .expect("checked when the page is chosen");
        assert_eq!(report.rows.len(), TOOLS.len());
        state.tools = None;
        let _ = state.update(Message::CheckTools, &settings, &keymap);
        assert!(state.tools.is_some(), "Check again");
        let outcome = state.update(
            Message::CopyText("sudo apt install mosh".into()),
            &settings,
            &keymap,
        );
        assert!(matches!(outcome, Outcome::Copy(text) if text == "sudo apt install mosh"));
        crate::focus::clear(crate::focus::Scope::Settings);
    }

    #[test]
    fn the_rows_show_where_a_program_is_and_how_to_get_a_missing_one() {
        let (settings, keymap) = (Settings::default(), Keymap::default());
        let mut state = state();
        state.category = Category::System;
        let mut rows = check_in(Some(std::ffi::OsStr::new("")));
        let claude = rows
            .iter_mut()
            .find(|row| row.tool.program == "claude")
            .unwrap();
        claude.path = Some(PathBuf::from("/home/someone/.local/bin/claude"));
        state.tools = Some(Report {
            rows,
            manager: Manager::Dnf,
            home: Some(PathBuf::from("/home/someone")),
        });
        crate::present_view::start_recording();
        state.rebuild(&settings, &keymap);
        let shown = crate::present_view::take_shown();
        for expected in [
            "Found at ~/.local/bin/claude",
            "Install with: sudo dnf install mosh",
            "Install with: sudo pacman -S inetutils",
            "tsh comes from Teleport (goteleport.com), not from the distribution.",
            "Check again",
        ] {
            if expected.contains("pacman") {
                assert!(!shown.iter().any(|text| text == expected), "dnf only");
            } else {
                assert!(
                    shown.iter().any(|text| text == expected),
                    "{expected} in {shown:?}"
                );
            }
        }
        assert!(
            !shown.iter().any(|text| text.contains("/home/someone")),
            "no home folder on the screen"
        );
        let needed = TOOLS
            .iter()
            .filter(|tool| tool.need != crate::toolcheck::Need::Info)
            .count();
        let summary = format!("{needed} programs a feature needs are missing.");
        assert!(shown.contains(&summary), "{summary}");
        crate::focus::clear(crate::focus::Scope::Settings);
    }
}
