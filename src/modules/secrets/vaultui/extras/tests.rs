// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the extras: the health check, the generator, the rotation field and the access log,
//! also through the application (a vault, the settings dialog, the page's messages).

use super::*;
use crate::modules::secrets::access::log::{Decision, Record};
use crate::modules::secrets::session::testing;
use crate::modules::secrets::settings::Msg as PageMsg;
use crate::modules::secrets::tools::health::{self as tool, Finding, Limits, Usage};
use crate::modules::secrets::tools::rotation::with_rotation;
use crate::modules::secrets::vault::{Approval, NewEntry, SecretName, SecretValue};
use crate::settings_ui::{Category, Message as SettingsMessage};
use crate::{App, Message};

const DAY: u64 = 86_400;

fn extras(app: &App) -> &State {
    &app.settings_dialog.as_ref().unwrap().secrets.extras
}

fn page(app: &App) -> &crate::modules::secrets::settings::State {
    &app.settings_dialog.as_ref().unwrap().secrets
}

fn msg(app: &mut App, msg: Msg) {
    let _ = app.update(Message::Settings(SettingsMessage::Secrets(
        PageMsg::Extras(msg),
    )));
}

/// An application with an unlocked vault holding `entries` (name, value, used at), the
/// settings open at the Secrets page.
fn app_with(dir: &crate::test_dir::TempDir, entries: &[(&str, &str, &[&str])]) -> App {
    let path = dir.path().join("vault");
    let mut vault = testing::create(&path, testing::PASSWORD);
    for (name, value, used) in entries {
        vault
            .put(
                SecretName::new(name).unwrap(),
                NewEntry {
                    value: SecretValue::new(value.as_bytes()),
                    user: None,
                    note: String::new(),
                    approval: Approval::Free,
                    used_in: used.iter().map(|u| (*u).to_owned()).collect(),
                },
            )
            .unwrap();
    }
    let mut app = crate::test_env::app();
    app.secrets = crate::modules::secrets::session::Secrets::new(Some(path));
    app.secrets.opened(vault);
    app.open_settings();
    let _ = app.update(Message::Settings(SettingsMessage::Select(
        Category::Secrets,
    )));
    app.secrets_page_refresh();
    app
}

fn record(time: u64, decision: Decision, names: &str, exe: &str) -> Record {
    Record {
        time,
        decision,
        level: Some(Approval::Confirm),
        names: names.to_owned(),
        pid: 4242,
        exe: exe.to_owned(),
        parent: "/usr/bin/bash".to_owned(),
    }
}

#[test]
fn check_now_finds_duplicates_and_missing_places_and_a_click_opens_the_entry() {
    let dir = crate::test_dir::TempDir::new();
    let mut app = app_with(
        &dir,
        &[
            ("alpha", "Same-Value-1", &["a@host"]),
            ("beta", "Same-Value-1", &["b@host"]),
            ("gamma", "Other-Value-2", &[]),
        ],
    );
    assert!(extras(&app).health.is_none());
    msg(&mut app, Msg::CheckHealth);
    let checked = extras(&app).health.as_ref().expect("a report");
    assert!(checked.report.findings.contains(&Finding::Duplicate {
        names: vec!["alpha".into(), "beta".into()]
    }));
    assert!(checked.report.findings.contains(&Finding::NoPlaceOfUse {
        name: "gamma".into()
    }));
    // Debug and the shown texts name entries, never a value.
    crate::present_view::start_recording();
    let cards = extras(&app).cards(&page(&app).shown);
    assert_eq!(cards.len(), 2);
    drop(cards);
    let texts = crate::present_view::take_shown().join("\n");
    assert!(texts.contains("alpha") && texts.contains("gamma"));
    for value in ["Same-Value-1", "Other-Value-2"] {
        assert!(!texts.contains(value));
        assert!(!format!("{:?}", extras(&app)).contains(value));
    }
    // A click on a finding opens that entry in the editor.
    msg(&mut app, Msg::OpenFinding("gamma".into()));
    let editor = page(&app).editor.as_ref().expect("the editor opened");
    assert_eq!(editor.original.as_deref(), Some("gamma"));
}

#[test]
fn old_and_unused_need_a_log_that_reaches_back_and_say_so_otherwise() {
    let dir = crate::test_dir::TempDir::new();
    let app = app_with(
        &dir,
        &[("alpha", "v-1-alpha", &["x"]), ("beta", "v-2-beta", &["y"])],
    );
    let vault = app.secrets.vault().unwrap();
    let now = crate::clock::now_secs() + 400 * DAY;
    let entries = || vault.entries().map(|(n, e)| (n.as_str(), e));
    // A log of one day: "unused" is not judged, "old" is (by the default limit of a year).
    let short = Usage::from_log([record(now - DAY, Decision::Allowed, "beta", "/bin/x")].iter());
    let report = tool::check(entries(), &short, now, Limits::default());
    assert!(!report.unused_checked);
    assert!(report
        .findings
        .iter()
        .any(|f| matches!(f, Finding::Old { .. })));
    assert!(!report
        .findings
        .iter()
        .any(|f| matches!(f, Finding::Unused { .. })));
    // A log from before the entries were made: "alpha" was never read, "beta" was.
    let long_ago = crate::clock::now_secs() - 1;
    let long = Usage::from_log(
        [
            record(long_ago, Decision::Allowed, "beta", "/bin/x"),
            record(now - 10 * DAY, Decision::Allowed, "beta", "/bin/x"),
        ]
        .iter(),
    );
    let report = tool::check(entries(), &long, now, Limits::default());
    assert!(report.unused_checked);
    assert!(report
        .findings
        .iter()
        .any(|f| matches!(f, Finding::Unused { name, .. } if name == "alpha")));
    assert!(!report
        .findings
        .iter()
        .any(|f| matches!(f, Finding::Unused { name, .. } if name == "beta")));
    // The card draws both reports, and says "not judged" for the short one.
    let mut state = State::default();
    let shown = ExtrasShown { rotation_days: 90 };
    for (report, said) in [
        (tool::check(entries(), &short, now, Limits::default()), true),
        (report, false),
    ] {
        state.set_report(report, now);
        crate::present_view::start_recording();
        drop(super::health::card(state.health.as_ref(), &shown));
        let texts = crate::present_view::take_shown().join("\n");
        assert_eq!(texts.contains("not judged yet"), said, "{texts}");
        assert!(texts.contains("Reminder after 90 days"), "{texts}");
    }
}

#[test]
fn a_lock_wipes_findings_the_generated_value_and_the_log() {
    let dir = crate::test_dir::TempDir::new();
    let mut app = app_with(&dir, &[("alpha", "v-1-alpha", &[])]);
    msg(&mut app, Msg::CheckHealth);
    msg(&mut app, Msg::GenOpen);
    msg(&mut app, Msg::LogToggle);
    msg(&mut app, Msg::LogSecret("alpha".into()));
    assert!(extras(&app).health.is_some() && extras(&app).generator_open());
    let _ = app.update(Message::Settings(SettingsMessage::Secrets(PageMsg::Lock)));
    let state = extras(&app);
    assert!(state.health.is_none() && !state.generator_open());
    assert!(!state.log.open && state.log.secret.is_empty() && state.log.lines.is_empty());
}

#[test]
fn the_generator_fills_the_editor_and_copy_goes_through_the_clearing_copy() {
    let dir = crate::test_dir::TempDir::new();
    let mut app = app_with(&dir, &[]);
    let _ = app.update(Message::Settings(SettingsMessage::Secrets(PageMsg::New)));
    msg(&mut app, Msg::GenOpen);
    // Passphrase mode with five words, a separator and a digit: five words and one digit.
    msg(&mut app, Msg::GenMode(generator::Mode::Passphrase));
    msg(&mut app, Msg::GenWords(5));
    msg(&mut app, Msg::GenSeparator(generator::Separator::Dot));
    msg(&mut app, Msg::GenNumber(true));
    let value = extras(&app)
        .generator
        .as_ref()
        .unwrap()
        .value()
        .unwrap()
        .clone();
    assert_eq!(value.as_str().matches('.').count(), 4);
    assert!(value.as_str().ends_with(|c: char| c.is_ascii_digit()));
    // Copy: the clipboard write is the application's, and the clearing waits.
    msg(&mut app, Msg::GenCopy);
    assert_eq!(
        app.present.copies.borrow().last().map(String::as_str),
        Some(value.as_str())
    );
    assert!(app.secrets_ui.clip_pending());
    // Fill: the editor holds the value, the popover is gone.
    msg(&mut app, Msg::GenFill);
    assert_eq!(
        page(&app).editor.as_ref().unwrap().value.as_str(),
        value.as_str()
    );
    assert!(!extras(&app).generator_open());
    // Password mode: the length is kept in its range, the classes are respected, no class is
    // an error and no value.
    msg(&mut app, Msg::GenOpen);
    msg(&mut app, Msg::GenLength(5));
    let generator = extras(&app).generator.as_ref().unwrap();
    assert_eq!(generator.value().unwrap().as_str().len(), 8);
    for class in [
        generator::Class::Lower,
        generator::Class::Upper,
        generator::Class::Symbols,
    ] {
        msg(&mut app, Msg::GenClass(class, false));
    }
    msg(&mut app, Msg::GenNoLookalike(true));
    let digits = extras(&app)
        .generator
        .as_ref()
        .unwrap()
        .value()
        .unwrap()
        .as_str()
        .to_owned();
    assert!(digits
        .chars()
        .all(|c| c.is_ascii_digit() && !"01258".contains(c)));
    msg(&mut app, Msg::GenClass(generator::Class::Digits, false));
    let generator = extras(&app).generator.as_ref().unwrap();
    assert!(generator.value().is_none() && generator.entropy_bits() == 0.0);
    // Never printed.
    assert!(!format!("{generator:?}").contains(&digits));
    // Fill with nothing to fill does nothing.
    msg(&mut app, Msg::GenFill);
    assert!(extras(&app).generator_open());
}

#[test]
fn the_generator_hides_its_value_in_presentation_mode() {
    let dir = crate::test_dir::TempDir::new();
    let mut app = app_with(&dir, &[]);
    msg(&mut app, Msg::GenOpen);
    let value = extras(&app)
        .generator
        .as_ref()
        .unwrap()
        .value()
        .unwrap()
        .as_str()
        .to_owned();
    let masker = crate::present::Masker::new(&[], &[], Vec::new(), Vec::new());
    crate::present_view::set(Some(std::rc::Rc::new(masker)));
    crate::present_view::start_recording();
    drop(generator_popover(extras(&app), &page(&app).shown));
    let texts = crate::present_view::take_shown().join("\n");
    crate::present_view::set(None);
    assert!(!texts.contains(&value));
    assert!(quick_password().as_str().chars().count() >= 20);
}

#[test]
fn the_rotation_field_writes_and_reads_the_note_line() {
    use rotation::{choose, Choice};
    let note = "ticket 4711";
    let own = choose(note, Choice::Days, 90);
    assert_eq!(own, "ticket 4711\nrotate: 90d");
    assert_eq!(limit_in_note(&own), Some(Some(90)));
    assert_eq!(limit_in_note(&choose(&own, Choice::Never, 90)), Some(None));
    let back = choose(&own, Choice::Global, 90);
    assert_eq!(back, note);
    assert_eq!(limit_in_note(&back), None);
    // The field draws for each of the three states.
    for text in [note, own.as_str(), "rotate: off"] {
        drop(rotation_field(text, 0));
        drop(rotation_field(text, 180));
    }
}

fn limit_in_note(note: &str) -> Option<Option<u32>> {
    crate::modules::secrets::tools::rotation::limit_in(note)
}

#[test]
fn the_access_log_filters_by_secret_caller_and_outcome_and_asks_before_clearing() {
    let mut view = log::LogView {
        lines: log::lines_of(&[
            record(
                300,
                Decision::Allowed,
                "DB_PASS,API_TOKEN",
                "/usr/bin/patina",
            ),
            record(200, Decision::DeniedUser, "DB_PASS", "/usr/bin/curl"),
            record(100, Decision::Timeout, "OTHER", "/usr/bin/patina"),
        ]),
        ..Default::default()
    };
    assert_eq!(view.filtered().1, 3);
    view.update(Msg::LogSecret("db_".into()));
    assert_eq!(view.filtered().1, 2);
    view.update(Msg::LogCaller("CURL".into()));
    assert_eq!(view.filtered().0[0].time, 200);
    view.update(Msg::LogCaller(String::new()));
    view.update(Msg::LogOutcome(log::Outcome::Allowed));
    assert_eq!(view.filtered().1, 1);
    view.update(Msg::LogOutcome(log::Outcome::Other));
    view.update(Msg::LogSecret(String::new()));
    assert_eq!(view.filtered().0[0].time, 100);
    // More lines than the card draws: bounded.
    let many: Vec<Record> = (0..300)
        .map(|n| record(n, Decision::Allowed, "X", "/bin/x"))
        .collect();
    view.lines = log::lines_of(&many);
    view.outcome = log::Outcome::All;
    let (shown, count) = view.filtered();
    assert_eq!((shown.len(), count), (log::MAX_LINES, 300));
    // Clearing needs the confirmation first.
    let mut state = State::default();
    let shown = Shown::default();
    assert_eq!(state.update(Msg::LogClear, &shown), None);
    assert_eq!(state.update(Msg::LogToggle, &shown), Some(Request::LoadLog));
    state.update(Msg::LogAskClear, &shown);
    assert_eq!(state.update(Msg::LogClear, &shown), Some(Request::ClearLog));
    state.update(Msg::LogAskClear, &shown);
    state.update(Msg::LogCancelClear, &shown);
    assert_eq!(state.update(Msg::LogClear, &shown), None);
}

#[test]
fn the_log_card_reads_the_application_log_and_hides_names_while_presenting() {
    let dir = crate::test_dir::TempDir::new();
    let mut app = app_with(&dir, &[("alpha", "v-1-alpha", &[])]);
    // The log is shared by the tests of the process: look for one's own line.
    crate::modules::secrets::access::log::record(record(
        crate::clock::now_secs(),
        Decision::Allowed,
        "UNIQUE_LOG_NAME_U4",
        "/opt/unique-caller-u4",
    ));
    msg(&mut app, Msg::LogToggle);
    assert!(extras(&app)
        .log
        .lines
        .iter()
        .any(|line| line.names == "UNIQUE_LOG_NAME_U4"));
    let texts = |app: &App| {
        crate::present_view::start_recording();
        drop(extras(app).cards(&page(app).shown));
        crate::present_view::take_shown().join("\n")
    };
    let open = texts(&app);
    assert!(open.contains("UNIQUE_LOG_NAME_U4") && open.contains("/opt/unique-caller-u4"));
    let masker = crate::present::Masker::new(&[], &[], Vec::new(), Vec::new());
    crate::present_view::set(Some(std::rc::Rc::new(masker)));
    let hidden = texts(&app);
    crate::present_view::set(None);
    assert!(!hidden.contains("UNIQUE_LOG_NAME_U4") && !hidden.contains("unique-caller-u4"));
    // Clearing empties it.
    msg(&mut app, Msg::LogAskClear);
    msg(&mut app, Msg::LogClear);
    assert!(extras(&app).log.lines.is_empty());
}

#[test]
fn the_texts_of_the_extras_come_in_german() {
    for source in [
        include_str!("mod.rs"),
        include_str!("health.rs"),
        include_str!("generator.rs"),
        include_str!("rotation.rs"),
        include_str!("log.rs"),
    ] {
        crate::i18n::tests::assert_translated(source);
    }
}

#[test]
fn every_view_builds_in_both_languages_and_both_widths() {
    use crate::i18n::Lang;
    for lang in [Lang::En, Lang::De] {
        crate::i18n::set_language(lang);
        let dir = crate::test_dir::TempDir::new();
        let mut app = app_with(
            &dir,
            &[("alpha", "v-1-alpha", &[]), ("beta", "v-1-alpha", &[])],
        );
        msg(&mut app, Msg::CheckHealth);
        msg(&mut app, Msg::GenOpen);
        msg(&mut app, Msg::LogToggle);
        for mode in [generator::Mode::Password, generator::Mode::Passphrase] {
            msg(&mut app, Msg::GenMode(mode));
            for width in [700.0, 1400.0] {
                let size = iced::Size::new(width, 900.0);
                let element = iced::widget::column(
                    extras(&app)
                        .cards(&page(&app).shown)
                        .into_iter()
                        .chain(generator_popover(extras(&app), &page(&app).shown)),
                );
                let _ = crate::shots::raster_of(element.into(), size, &iced::Theme::Dark);
            }
        }
    }
    crate::i18n::set_language(crate::i18n::Lang::En);
}

fn write_png(dir: &std::path::Path, name: &str, pixels: &[u8], size: iced::Size) {
    let file = std::fs::File::create(dir.join(format!("{name}.png"))).unwrap();
    let mut enc = png::Encoder::new(
        std::io::BufWriter::new(file),
        size.width as u32,
        size.height as u32,
    );
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().unwrap();
    writer.write_image_data(pixels).unwrap();
    writer.finish().unwrap();
}

/// Pictures of the four parts, for the eye: `PATINA_SCREENS_DIR=… cargo test … -- --ignored`.
#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn pictures_of_the_extras() {
    use crate::i18n::Lang;
    use crate::schemes::Scheme;
    let Some(out) = std::env::var_os("PATINA_SCREENS_DIR") else {
        eprintln!("PATINA_SCREENS_DIR is not set: no pictures");
        return;
    };
    let out = std::path::PathBuf::from(out);
    std::fs::create_dir_all(&out).unwrap();
    for (lang, l) in [(Lang::En, "en"), (Lang::De, "de")] {
        for (scheme, s) in [(Scheme::PatinaDark, "dark"), (Scheme::PatinaLight, "light")] {
            let dir = crate::test_dir::TempDir::new();
            let mut app = app_with(
                &dir,
                &[
                    ("alpha", "v-1-alpha", &["a@host"]),
                    ("beta", "v-1-alpha", &[]),
                    ("gamma", "v-2-gamma", &[]),
                ],
            );
            // An app sets its own language and scheme: set ours after it.
            crate::i18n::set_language(lang);
            crate::colors::set_scheme(scheme);
            let theme = if scheme.light() {
                iced::Theme::Light
            } else {
                iced::Theme::Dark
            };
            let tag = format!("{l}-{s}");
            let size = iced::Size::new(900.0, 700.0);
            let shoot = |name: &str, element: Element<'_, SettingsMessage>| {
                let framed = iced::widget::container(element).padding(16);
                let pixels = crate::shots::raster_of(framed.into(), size, &theme);
                write_png(&out, &format!("{name}-{tag}"), &pixels, size);
            };

            msg(&mut app, Msg::CheckHealth);
            {
                let cards = extras(&app).cards(&page(&app).shown);
                let mut cards = cards.into_iter();
                shoot("health", cards.next().unwrap());
                shoot("log-closed", cards.next().unwrap());
            }
            msg(&mut app, Msg::LogToggle);
            let records = [
                record(1_700_000_000, Decision::Allowed, "alpha", "/usr/bin/deploy"),
                record(1_700_000_100, Decision::DeniedUser, "beta", "/opt/tool/run"),
                record(
                    1_700_000_200,
                    Decision::Locked,
                    "alpha, gamma",
                    "/usr/bin/ssh",
                ),
            ];
            app.settings_dialog
                .as_mut()
                .unwrap()
                .secrets
                .extras
                .set_log(&records);
            {
                let cards = extras(&app).cards(&page(&app).shown);
                shoot("log", cards.into_iter().nth(1).unwrap());
            }
            msg(&mut app, Msg::GenOpen);
            for (mode, name) in [
                (generator::Mode::Password, "generator-password"),
                (generator::Mode::Passphrase, "generator-passphrase"),
            ] {
                msg(&mut app, Msg::GenMode(mode));
                shoot(
                    name,
                    generator_popover(extras(&app), &page(&app).shown).unwrap(),
                );
            }
            let notes = [
                String::new(),
                with_rotation("", Some(Some(90))),
                with_rotation("", Some(None)),
            ];
            let field = iced::widget::column(
                notes
                    .iter()
                    .map(|note| rotation_field(note, 180))
                    .chain([health::summary(&page(&app).shown.extras)]),
            )
            .spacing(16);
            shoot("rotation", field.into());
        }
    }
    crate::i18n::set_language(Lang::En);
}
