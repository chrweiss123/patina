// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::settings_app::{core_schema, Catalog};

fn changed(f: impl FnOnce(&mut Settings)) -> Settings {
    let mut settings = Settings::default();
    f(&mut settings);
    settings
}

#[test]
fn a_change_back_to_the_first_state_empties_the_set() {
    let (schema, catalog) = (core_schema(), Catalog::default());
    let (base, now) = (Settings::default(), Instant::now());
    let mut pending = Pending::default();
    let new = changed(|s| s.terminal.scrollback_lines = 7);
    pending.stage_settings(&base, new, &schema, &catalog, now);
    assert_eq!(pending.count(), 1);
    assert_eq!(
        pending.keyed(),
        [(
            "Scrollback lines".to_owned(),
            "terminal.scrollback_lines".to_owned()
        )]
    );
    assert!(!pending.is_empty());
    // The page works on the staged settings: setting the old value again is the first state.
    pending.stage_settings(&base, base.clone(), &schema, &catalog, now);
    assert!(pending.is_empty());
    assert_eq!(pending.count(), 0);
    assert_eq!(
        pending.elapsed(now + Duration::from_secs(5)),
        Duration::ZERO
    );
}

#[test]
fn staged_changes_are_drawn_but_not_current_until_taken() {
    let (schema, catalog) = (core_schema(), Catalog::default());
    let (base, now) = (Settings::default(), Instant::now());
    let mut pending = Pending::default();
    let new = changed(|s| s.terminal.scrollback_lines = 7);
    pending.stage_settings(&base, new.clone(), &schema, &catalog, now);
    assert_eq!(pending.effective(&base), &new);
    let rows = pending.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].key.as_deref(), Some("terminal.scrollback_lines"));
    assert_eq!(rows[0].to, "7");
    // A second change keeps the first state as the base of the rows.
    let more = changed(|s| {
        s.terminal.scrollback_lines = 7;
        s.general.animations = !Settings::default().general.animations;
    });
    pending.stage_settings(&base, more.clone(), &schema, &catalog, now);
    assert_eq!(pending.count(), 2);
    let taken = pending.take(&base);
    assert_eq!(taken.settings, Some(more));
    assert!(pending.is_empty());
    assert_eq!(pending.effective(&base), &base);
}

#[test]
fn discard_drops_everything() {
    let (schema, catalog) = (core_schema(), Catalog::default());
    let base = Settings::default();
    let mut pending = Pending::default();
    let new = changed(|s| s.terminal.scrollback_lines = 7);
    pending.stage_settings(&base, new, &schema, &catalog, Instant::now());
    pending.stage_message(
        Row {
            label: "x".into(),
            from: String::new(),
            to: "y".into(),
            key: None,
        },
        Message::Close,
        Instant::now(),
    );
    assert_eq!(pending.count(), 2);
    pending.discard();
    assert!(pending.is_empty());
    assert_eq!(pending.take(&base), Taken::default());
}

#[test]
fn a_second_message_of_the_same_row_replaces_the_first() {
    let mut pending = Pending::default();
    let row = |to: &str| Row {
        label: "Take answer back".into(),
        from: String::new(),
        to: to.into(),
        key: None,
    };
    pending.stage_message(row("a"), Message::Close, Instant::now());
    pending.stage_message(row("a"), Message::Close, Instant::now());
    assert_eq!(pending.count(), 1);
    pending.stage_message(row("b"), Message::Close, Instant::now());
    // The label is the identity: the newer one stays.
    assert_eq!(pending.count(), 1);
    assert_eq!(pending.rows()[0].to, "b");
}

#[test]
fn a_patch_keeps_what_changed_elsewhere_meanwhile() {
    let base = Settings::default();
    let staged = changed(|s| s.terminal.scrollback_lines = 7);
    // Nothing else moved: the staged settings as they are.
    assert_eq!(patch(&base, &base, &staged), staged);
    // The window moved meanwhile: its place stays, the staged key comes in.
    let current = changed(|s| s.general.settings_dialog.x = 40);
    let patched = patch(&current, &base, &staged);
    assert_eq!(patched.terminal.scrollback_lines, 7);
    assert_eq!(patched.general.settings_dialog.x, 40);
}

#[test]
fn undo_puts_the_old_value_back_and_keeps_other_changes() {
    let before = Settings::default();
    let after = changed(|s| s.terminal.scrollback_lines = 7);
    assert_eq!(undone(&after, &before, &after), before);
    let current = changed(|s| {
        s.terminal.scrollback_lines = 7;
        s.general.settings_dialog.x = 40;
    });
    let back = undone(&current, &before, &after);
    assert_eq!(
        back.terminal.scrollback_lines,
        before.terminal.scrollback_lines
    );
    assert_eq!(back.general.settings_dialog.x, 40);
}

#[test]
fn the_toast_names_one_change_or_counts_several() {
    let row = |label: &str, to: &str| Row {
        label: label.into(),
        from: "a".into(),
        to: to.into(),
        key: None,
    };
    let undo = || Undo::Extra(Vec::new());
    let now = Instant::now();
    assert!(Toast::of(&[], undo(), now).is_none());
    let one = Toast::of(&[row("Animations", "off")], undo(), now).unwrap();
    assert!(one.text.contains("Animations"), "{}", one.text);
    assert!(one.text.contains("off"), "{}", one.text);
    assert!(one.undo.is_some());
    let two = Toast::of(&[row("A", "1"), row("B", "2")], undo(), now).unwrap();
    assert!(two.text.contains('2'), "{}", two.text);
    assert!(!one.expired(now + TOAST_FOR - Duration::from_millis(1)));
    assert!(one.expired(now + TOAST_FOR));
}

#[test]
fn enter_acts_only_on_a_button_that_has_the_focus() {
    let mut leaving = Leaving::new(Then::Close);
    assert_eq!(leaving.enter(), None, "nothing is focused when it opens");
    leaving.step(true);
    assert_eq!(leaving.enter(), Some(Choice::Cancel));
    leaving.step(true);
    leaving.step(true);
    assert_eq!(leaving.enter(), Some(Choice::Apply));
    leaving.step(true);
    assert_eq!(leaving.enter(), Some(Choice::Cancel), "Tab wraps round");
    leaving.step(false);
    assert_eq!(leaving.enter(), Some(Choice::Apply), "Shift+Tab wraps back");
    let mut backwards = Leaving::new(Then::Quit);
    backwards.step(false);
    assert_eq!(backwards.enter(), Some(Choice::Apply));
}

#[test]
fn the_rows_say_old_and_new_value_of_a_choice_by_its_title() {
    let (schema, catalog) = (core_schema(), Catalog::default());
    let from = Settings::default();
    let to = changed(|s| s.general.animations = !from.general.animations);
    let rows = diff_rows(&from, &to, &schema, &catalog);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].label, "Animations");
    assert_ne!(rows[0].from, rows[0].to);
}
