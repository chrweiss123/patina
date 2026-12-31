// SPDX-License-Identifier: GPL-3.0-or-later
//! Cross-checks of the modules `ai`, `agents`, `files`, `blocks`, `clipboard`, `filler` and
//! `secrets` against what their documentation promises (the findings of the P32 bug hunt).

use crate::i18n::{self, Lang};
use crate::modules::probe::*;
use crate::test_env::app;

const OWNERS: [&str; 7] = [
    "ai",
    "agents",
    "files",
    "blocks",
    "clipboard",
    "filler",
    "secrets",
];

#[test]
fn every_command_of_the_modules_has_an_english_and_a_german_title() {
    let _reset = ResetLanguage;
    let app = app();
    let mut seen = 0;
    for id in app.keymap.ids() {
        let owner = &app.keymap.registry().get(id).unwrap().owner.0;
        if !OWNERS.contains(&owner.as_str()) {
            continue;
        }
        seen += 1;
        let mut titles = Vec::new();
        for lang in [Lang::En, Lang::De] {
            i18n::set_language(lang);
            let title = app.keymap.title_of(&id.0);
            assert!(
                !title.is_empty() && title != id.0 && !title.starts_with("cmd-"),
                "{} has no {lang:?} title: {title:?}",
                id.0
            );
            titles.push(title);
        }
        assert_ne!(titles[0], titles[1], "{} is not translated", id.0);
    }
    assert!(seen >= 20, "{seen}");
}

#[test]
fn a_block_command_that_the_palette_lists_runs_when_it_is_chosen() {
    use crate::{blocks, Message};
    let mut app = app();
    let pane = app.focused().id;
    let text = blocks::tests::command_output("ls", "a\r\nb\r\n", 0);
    blocks::tests::feed_session(&app.focused().session, &text);
    let _ = app.update(Message::Term(pane, crate::TermEvent::Wakeup));
    assert!(palette_ids(&app).contains(&"cmd:blocks.select-output".to_owned()));
    assert!(!app.focused().session.has_copyable_selection());
    let _ = app.run_user_command("blocks.select-output");
    assert!(
        app.focused().session.has_copyable_selection(),
        "choosing the palette entry did nothing"
    );
}
