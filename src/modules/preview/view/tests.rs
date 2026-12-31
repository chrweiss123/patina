// SPDX-License-Identifier: GPL-3.0-or-later
use std::rc::Rc;
use std::sync::Arc;

use iced::keyboard::{key::Named, Key, Modifiers};

use super::shots::{png, sample, state};
use super::*;
use crate::modules::case::evidence::redact::Category;
use crate::modules::preview::MAX_BYTES;
use crate::present::Masker;

fn msg(s: &mut State, m: Msg) -> Event {
    s.update(m).1
}

#[test]
fn folding_changes_the_rows_and_a_reload_keeps_the_state_sane() {
    let mut s = state("config.json", &sample("config.json"), None);
    let all = s.row_count();
    assert!(all > 10);
    // the first row is the root object: fold it
    msg(&mut s, Msg::Fold(0));
    assert_eq!(s.row_count(), 1);
    msg(&mut s, Msg::FoldAll(true));
    assert!(s.row_count() > all);
    msg(&mut s, Msg::FoldAll(false));
    assert_eq!(s.row_count(), 1);
    assert_eq!(s.row_text(1), "");
    assert!(s.row_text(0).starts_with('{'));
}

#[test]
fn search_finds_rows_steps_and_wraps_around() {
    let mut s = state("access.log", &sample("access.log"), None);
    msg(&mut s, Msg::SearchOpen);
    msg(&mut s, Msg::SearchInput("ERROR".into()));
    let hits = s.search.as_ref().unwrap().hits.clone();
    assert!(hits.len() >= 5, "{hits:?}");
    assert!(hits
        .iter()
        .all(|&i| s.row_text(i).to_lowercase().contains("error")));
    msg(&mut s, Msg::Step(true));
    assert_eq!(s.search.as_ref().unwrap().at, 1);
    msg(&mut s, Msg::Step(false));
    msg(&mut s, Msg::Step(false));
    assert_eq!(s.search.as_ref().unwrap().at, hits.len() - 1);
    msg(&mut s, Msg::SearchInput("no such text anywhere".into()));
    assert!(s.search.as_ref().unwrap().hits.is_empty());
    msg(&mut s, Msg::SearchClose);
    assert!(s.search.is_none());
}

#[test]
fn markdown_is_searched_in_its_source() {
    let mut s = state("README.md", &sample("README.md"), None);
    assert!(!s.rows_mode());
    msg(&mut s, Msg::SearchOpen);
    assert!(s.rows_mode() && s.search.is_some());
    msg(&mut s, Msg::SearchInput("signature".into()));
    assert_eq!(s.search.as_ref().unwrap().hits.len(), 1);
    msg(&mut s, Msg::ToggleMode);
    assert!(!s.rows_mode() && s.search.is_none());
}

#[test]
fn a_selection_copies_its_rows_and_nothing_selected_copies_all() {
    let mut s = state("notes.txt", &sample("notes.txt"), None);
    assert_eq!(
        s.selected_text().unwrap(),
        "Plain notes\n\n    indented with a tab\nÜmläute and 日本語 are fine"
    );
    msg(&mut s, Msg::Press(2));
    msg(&mut s, Msg::Enter(3));
    msg(&mut s, Msg::Release);
    msg(&mut s, Msg::Enter(0)); // after the release a pointer move selects nothing more
    assert_eq!(
        s.selected_text().unwrap(),
        "    indented with a tab\nÜmläute and 日本語 are fine"
    );
    // a table copies tab separated cells
    let mut t = state("hosts.csv", &sample("hosts.csv"), None);
    msg(&mut t, Msg::Press(1));
    assert_eq!(
        t.selected_text().unwrap(),
        "web-fra-12\tfra\tup\t0.42\t2026-12-30T10:15:00Z"
    );
}

#[test]
fn wrapping_follows_the_width_and_numbers_only_the_first_part() {
    let long = format!("{}\nshort\n", "word ".repeat(100));
    let mut s = state("a.txt", long.as_bytes(), None);
    assert_eq!(s.row_count(), 2);
    s.set_width(600.0);
    msg(&mut s, Msg::ToggleWrap);
    let rows = s.row_count();
    assert!(rows > 3, "{rows}");
    assert_eq!(s.row_text(rows - 1), "short");
    s.set_width(1800.0);
    assert!(s.row_count() < rows);
    msg(&mut s, Msg::ToggleWrap);
    assert_eq!(s.row_count(), 2);
}

#[test]
fn keys_open_the_search_and_leave_the_rest() {
    let s = state("a.txt", b"x\n", None);
    let ctrl = Modifiers::CTRL;
    assert!(matches!(
        s.key(&Key::Character("f".into()), ctrl),
        Some(Msg::SearchOpen)
    ));
    assert!(matches!(
        s.key(&Key::Character("c".into()), ctrl),
        Some(Msg::Copy)
    ));
    assert!(matches!(
        s.key(&Key::Character("r".into()), ctrl),
        Some(Msg::Reload)
    ));
    assert!(s
        .key(&Key::Character("f".into()), Modifiers::empty())
        .is_none());
    assert!(s
        .key(&Key::Named(Named::Escape), Modifiers::empty())
        .is_none());
    assert!(matches!(
        s.key(&Key::Named(Named::F3), Modifiers::SHIFT),
        Some(Msg::Step(false))
    ));
}

#[test]
fn only_a_following_log_asks_for_ticks() {
    let mut log = state("access.log", &sample("access.log"), None);
    assert!(!log.wants_ticks());
    msg(&mut log, Msg::ToggleFollow);
    assert!(log.wants_ticks());
    let mut text = state("a.txt", b"x", None);
    msg(&mut text, Msg::ToggleFollow);
    assert!(!text.wants_ticks());
    assert_eq!(msg(&mut log, Msg::Tick), Event::Reload { quiet: true });
    assert_eq!(msg(&mut log, Msg::Reload), Event::Reload { quiet: false });
}

#[test]
fn links_go_to_the_owner_and_images_are_asked_for_once() {
    let mut s = State::new(1, "/d/README.md", None, Settings::default());
    let doc = crate::modules::preview::parse("README.md", &sample("README.md"), false);
    let ev = msg(
        &mut s,
        Msg::Loaded(Reply(Arc::new(Ok(Answer::Doc(
            Box::new(doc),
            super::source::Stamp {
                size: Some(1),
                ..Default::default()
            },
            false,
        ))))),
    );
    assert_eq!(ev, Event::LoadImages(vec!["gradient.png".into()]));
    assert_eq!(
        msg(
            &mut s,
            Msg::Link("docs".into(), "https://example.org/docs".into())
        ),
        Event::OpenLink {
            text: "docs".into(),
            url: "https://example.org/docs".into()
        }
    );
    let decoded = match crate::modules::preview::parse("g.png", &png(), false).body {
        Body::Image(i) => i,
        _ => panic!(),
    };
    msg(
        &mut s,
        Msg::Image("gradient.png".into(), Arc::new(Some(decoded))),
    );
    assert!(s.images["gradient.png"].is_some());
    assert!(s.wanted_images().is_empty());
}

#[test]
fn what_is_masked_in_presentation_mode_is_masked_in_every_part() {
    let mut s = state("access.log", &sample("access.log"), Some("web-fra-12"));
    s.path = "/home/alice/secret-project/access.log".into();
    let masker = Masker::new(
        &Category::ALL,
        &[],
        vec!["web-fra-12".to_owned(), "secret-project".to_owned()],
        vec![],
    );
    crate::present_view::set(Some(Rc::new(masker)));
    crate::present_view::start_recording();
    let t = crate::tokens_iced::tokens();
    let _ = s.header_left(t);
    let _ = s.body(t);
    let (l, r) = s.footer(t);
    let _ = (l, r);
    let shown = crate::present_view::take_shown();
    crate::present_view::set(None);
    assert!(shown.len() > 20);
    for text in &shown {
        for secret in ["web-fra-12", "secret-project", "203.0.113", "198.51.100"] {
            assert!(!text.contains(secret), "{secret} shown in {text:?}");
        }
    }
}

#[test]
fn reading_a_file_gives_a_document_and_the_follow_check_is_cheap() {
    let dir = crate::test_dir::TempDir::new();
    let file = dir.join("app.log");
    std::fs::write(&file, "one\ntwo\n").unwrap();
    let path = file.to_str().unwrap();
    let settings = Settings::default();
    let Ok(Answer::Doc(doc, stamp, tail)) = read(&Fs::Local, path, settings, None) else {
        panic!()
    };
    assert_eq!(
        (doc.kind, doc.lines.len(), stamp.size, tail),
        (Kind::Log, 2, Some(8), false)
    );
    assert!(matches!(
        read(&Fs::Local, path, settings, Some(stamp)),
        Ok(Answer::Same)
    ));
    std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
    assert!(matches!(
        read(&Fs::Local, path, settings, Some(stamp)),
        Ok(Answer::Doc(..))
    ));
    assert!(read(&Fs::Local, "/nonexistent/x.log", settings, None).is_err());
    // the size limit is a setting
    let big = "x".repeat(200_000);
    std::fs::write(dir.join("big.txt"), &big).unwrap();
    let small = Settings {
        max_bytes: 100_000,
        ..settings
    };
    let Ok(Answer::Doc(doc, ..)) = read(
        &Fs::Local,
        dir.join("big.txt").to_str().unwrap(),
        small,
        None,
    ) else {
        panic!()
    };
    assert!(doc.truncated && doc.bytes == 100_000);
    const { assert!(MAX_BYTES > 100_000) };
}

#[test]
fn a_failed_load_shows_the_reason_and_a_later_one_replaces_it() {
    let mut s = State::new(1, "/x", None, Settings::default());
    msg(
        &mut s,
        Msg::Loaded(Reply(Arc::new(Err("No such file".into())))),
    );
    assert!(matches!(&s.phase, Phase::Failed(e) if e == "No such file"));
    let doc = crate::modules::preview::parse("x", b"hi", false);
    msg(
        &mut s,
        Msg::Loaded(Reply(Arc::new(Ok(Answer::Doc(
            Box::new(doc),
            super::source::Stamp {
                size: Some(2),
                ..Default::default()
            },
            false,
        ))))),
    );
    assert!(matches!(s.phase, Phase::Ready));
    assert_eq!(s.row_count(), 1);
}

#[test]
fn the_follow_check_sees_a_rewrite_of_the_same_size_and_a_new_file_under_the_old_name() {
    use std::os::unix::fs::MetadataExt;
    let dir = crate::test_dir::TempDir::new();
    let file = dir.join("app.log");
    std::fs::write(&file, "one\ntwo\n").unwrap();
    let path = file.to_str().unwrap();
    let settings = Settings::default();
    let Ok(Answer::Doc(_, stamp, _)) = read(&Fs::Local, path, settings, None) else {
        panic!()
    };
    let same = |known| {
        matches!(
            read(&Fs::Local, path, settings, Some(known)),
            Ok(Answer::Same)
        )
    };
    assert!(same(stamp));
    // The same length, other letters, a later time: the size alone would not tell.
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::write(&file, "ONE\nTWO\n").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(later)
        .unwrap();
    assert!(!same(stamp), "a changed time is a change");
    let Ok(Answer::Doc(doc, stamp, _)) = read(&Fs::Local, path, settings, None) else {
        panic!()
    };
    assert_eq!(doc.lines, ["ONE", "TWO"]);
    // Rotation: a new file of the same size and time takes the name (another inode).
    let old_inode = std::fs::metadata(&file).unwrap().ino();
    let other = dir.join("new.log");
    std::fs::write(&other, "ONE\nTWO\n").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&other)
        .unwrap()
        .set_modified(later)
        .unwrap();
    std::fs::rename(&other, &file).unwrap();
    assert_ne!(std::fs::metadata(&file).unwrap().ino(), old_inode);
    assert!(!same(stamp), "another file under the name is a change");
    // A file cut to nothing is a change (the size).
    let Ok(Answer::Doc(_, stamp, _)) = read(&Fs::Local, path, settings, None) else {
        panic!()
    };
    std::fs::File::options()
        .write(true)
        .truncate(true)
        .open(&file)
        .unwrap();
    assert!(!same(stamp));
}

#[test]
fn the_path_field_opens_another_file_and_an_empty_pane_starts_in_it() {
    let mut s = State::new(1, "", None, Settings::default());
    assert!(s.is_editing_path());
    assert_eq!(msg(&mut s, Msg::PathSubmit), Event::None, "nothing typed");
    msg(&mut s, Msg::PathInput("  /srv/a.md ".into()));
    assert_eq!(
        msg(&mut s, Msg::PathSubmit),
        Event::Open("/srv/a.md".into())
    );
    assert!(!s.is_editing_path());
    s.open("/srv/a.md", Some("web-fra-12"));
    assert_eq!(
        (s.path.as_str(), s.host.as_deref()),
        ("/srv/a.md", Some("web-fra-12"))
    );
    msg(&mut s, Msg::EditPath);
    msg(&mut s, Msg::PathInput("/x".into()));
    msg(&mut s, Msg::PathCancel);
    assert!(!s.is_editing_path(), "the old path stays");
    assert!(s
        .key(&Key::Named(Named::Escape), Modifiers::empty())
        .is_none());
    msg(&mut s, Msg::EditPath);
    assert!(matches!(
        s.key(&Key::Named(Named::Escape), Modifiers::empty()),
        Some(Msg::PathCancel)
    ));
}

#[test]
fn an_image_never_comes_from_outside_the_folder_of_the_document() {
    use crate::test_dir::TempDir;
    use std::os::unix::fs::symlink;
    let root = TempDir::new();
    let doc = root.path().join("doc");
    let other = root.path().join("other");
    std::fs::create_dir_all(doc.join("img")).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(doc.join("img/a.png"), png()).unwrap();
    std::fs::write(other.join("b.png"), png()).unwrap();
    // A folder in the document's folder that is a link to somewhere else.
    symlink(&other, doc.join("out")).unwrap();
    let dir = doc.to_str().unwrap();
    let inside = |p: &str| stays_inside(&Fs::Local, dir, &format!("{dir}/{p}"));
    assert!(inside("img/a.png"));
    assert!(!inside("out/b.png"), "a link in the middle leads out");
    assert!(!inside("../other/b.png"));
    assert!(!inside("img/missing.png"));
}

#[test]
fn no_image_is_ever_read_from_a_remote_host() {
    use crate::modules::files::browser::Shared;
    use crate::test_dir::TempDir;
    let root = TempDir::new();
    std::fs::write(root.path().join("a.png"), png()).unwrap();
    let dir = root.path().to_str().unwrap().to_owned();
    let full = format!("{dir}/a.png");
    // The same file is read from the local disk ...
    assert!(image_of(&Fs::Local, &dir, &full).is_some());
    // ... and not through a connection to a host (here the fake server, never ssh).
    let session =
        crate::modules::files::app::spawn("", &[], Some(root.path().to_path_buf())).unwrap();
    let remote = Fs::Remote(Shared::new(session));
    assert!(image_of(&remote, "/", "/a.png").is_none());
}
