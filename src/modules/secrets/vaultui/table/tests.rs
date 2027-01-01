// SPDX-License-Identifier: GPL-3.0-or-later
//! The entries table: sorting, filtering, the search and the columns on the state alone; copy,
//! show and "Unlock with the vault" through the whole application with real KeePass test files
//! (copied into a temporary folder) and a password manager in memory. Background reads are run
//! here by hand, as their task would run them.

use std::path::Path;
use std::time::{Duration, Instant};

use super::{Column, Filter, Key, Msg, Origin, State, MAX_DRAWN};
use crate::modules::secrets::access::tests::app_with;
use crate::modules::secrets::providers::{EntryRef, ProviderState};
use crate::modules::secrets::settings::{Msg as PageMsg, Row, REVEAL};
use crate::modules::secrets::sources::app::Done;
use crate::modules::secrets::sources::page::{
    self as src, EntryRow, Msg as SrcMsg, SourceRow, Status, Want,
};
use crate::modules::secrets::sources::tests::{add_source, kdbx_copy, look_now, FakeProvider};
use crate::modules::secrets::sources::{read_job, Provider, SourceKind, Unlock};
use crate::modules::secrets::vault::{Approval, SecretValue};
use crate::settings_ui::{Category, Message as SettingsMessage};
use crate::test_dir::TempDir;
use crate::{App, Message};

const KDBX_PASSWORD: &str = "ops-day-pass";

// ----- the state alone -----------------------------------------------------------------------

fn secret(name: &str, user: Option<&str>, used: &[&str], approval: Approval, changed: i64) -> Row {
    Row {
        name: name.to_owned(),
        user: user.map(str::to_owned),
        used_in: used.iter().map(|place| (*place).to_owned()).collect(),
        approval,
        changed,
        overdue_days: None,
    }
}

fn entry(name: &str, user: &str, url: &str, group: &str, modified: Option<i64>) -> EntryRow {
    EntryRow {
        name: name.to_owned(),
        user: user.to_owned(),
        url: url.to_owned(),
        group: group.to_owned(),
        script: Some(format!("kdbx:work/{name}")),
        reference: format!("ref-{name}"),
        has_otp: false,
        modified,
    }
}

fn source(
    id: &str,
    kind: SourceKind,
    title: &str,
    status: Status,
    entries: Vec<EntryRow>,
) -> SourceRow {
    SourceRow {
        id: id.to_owned(),
        kind,
        title: title.to_owned(),
        detail: None,
        status,
        busy: false,
        error: None,
        entries,
        locked: Vec::new(),
        key_file: None,
        linked: false,
    }
}

/// A vault with three secrets, an open KeePass file with three entries and a locked Bitwarden.
fn sample() -> State {
    let vault = [
        secret(
            "db-backup",
            Some("backup"),
            &["backup.sh"],
            Approval::Confirm,
            300,
        ),
        secret("api-token", None, &[], Approval::Free, 100),
        secret(
            "Registry",
            Some("builder"),
            &["registry.example.net"],
            Approval::Blocked,
            200,
        ),
    ];
    let shown = src::Shown {
        sources: vec![
            source(
                "kdbx:1",
                SourceKind::Kdbx,
                "work.kdbx",
                Status::Unlocked,
                vec![
                    entry(
                        "Mail",
                        "ops@example.org",
                        "https://mail.example.org",
                        "",
                        Some(150),
                    ),
                    entry("web01", "root", "ssh://web01", "Servers", None),
                    entry("GitLab", "ops", "https://git.example.org", "Dev", Some(50)),
                ],
            ),
            source(
                "bitwarden",
                SourceKind::Bitwarden,
                "Bitwarden",
                Status::Locked,
                vec![entry("hidden", "x", "", "", None)],
            ),
        ],
        level: Approval::Confirm,
        log: Vec::new(),
    };
    let mut state = State::default();
    state.sync(&vault, &shown);
    state
}

fn names(state: &State) -> Vec<String> {
    state.drawn().map(|row| row.name.clone()).collect()
}

#[test]
fn the_table_lists_the_vault_and_every_open_source_and_counts_them() {
    let state = sample();
    assert_eq!(
        names(&state),
        [
            "api-token",
            "db-backup",
            "GitLab",
            "Mail",
            "Registry",
            "web01"
        ],
        "sorted by name, case ignored; nothing of a locked source"
    );
    assert_eq!(state.vault_count, 3);
    assert_eq!(state.chips.len(), 2);
    assert_eq!(
        (state.chips[0].count, &state.chips[0].status),
        (3, &Status::Unlocked)
    );
    assert_eq!(state.chips[1].status, Status::Locked);
    // An entry of a source is at least "ask" for scripts, whatever the global level.
    let mail = state
        .row(&Key::Entry("kdbx:1".into(), "ref-Mail".into()))
        .unwrap();
    assert_eq!(mail.level, Approval::Confirm);
    assert_eq!(mail.origin, Origin::Source(SourceKind::Kdbx));
    assert_eq!(mail.changed, Some(150));
}

#[test]
fn every_column_sorts_both_ways_and_unknown_times_go_last() {
    let mut state = sample();
    state.update(Msg::Sort(Column::Name));
    assert_eq!(
        names(&state)[0],
        "web01",
        "the second click turns the order"
    );
    state.update(Msg::Sort(Column::User));
    assert_eq!(
        names(&state),
        [
            "api-token",
            "db-backup",
            "Registry",
            "GitLab",
            "Mail",
            "web01"
        ],
        "no user first, then backup, builder, ops, ops@…, root"
    );
    // Times: newest first on the first click; entries without a time last either way.
    state.update(Msg::Sort(Column::Changed));
    assert_eq!(
        names(&state),
        [
            "db-backup",
            "Registry",
            "Mail",
            "api-token",
            "GitLab",
            "web01"
        ]
    );
    state.update(Msg::Sort(Column::Changed));
    assert_eq!(
        names(&state),
        [
            "GitLab",
            "api-token",
            "Mail",
            "Registry",
            "db-backup",
            "web01"
        ]
    );
    // Levels: the strictest first.
    state.update(Msg::Sort(Column::Level));
    assert_eq!(names(&state)[0], "Registry");
    assert_eq!(names(&state)[5], "api-token");
    state.update(Msg::Sort(Column::Source));
    assert_eq!(
        names(&state)[..3],
        ["api-token", "db-backup", "Registry"],
        "Vault before work.kdbx"
    );
    state.update(Msg::Sort(Column::Place));
    assert_eq!(names(&state)[0], "api-token", "an empty place first");
}

#[test]
fn the_search_looks_through_every_text_with_all_its_words() {
    let mut state = sample();
    for (query, expected) in [
        ("mail", &["Mail"][..]),
        ("MAIL.EXAMPLE", &["Mail"][..]),
        ("servers", &["web01"][..]),
        ("work.kdbx ops", &["GitLab", "Mail"][..]),
        ("vault build", &["Registry"][..]),
        ("kdbx:work/web01", &["web01"][..]),
        ("backup.sh", &["db-backup"][..]),
        ("nothing-like-this", &[][..]),
    ] {
        state.update(Msg::Search(query.to_owned()));
        assert_eq!(names(&state), expected, "{query}");
    }
    state.update(Msg::Search("  ".to_owned()));
    assert_eq!(state.visible.len(), 6);
}

#[test]
fn a_chip_filters_and_a_locked_one_asks_for_its_unlock() {
    let mut state = sample();
    assert_eq!(state.update(Msg::Filter(Filter::Vault)), None);
    assert_eq!(names(&state), ["api-token", "db-backup", "Registry"]);
    assert_eq!(
        state.update(Msg::Filter(Filter::Source("kdbx:1".into()))),
        None
    );
    assert_eq!(names(&state), ["GitLab", "Mail", "web01"]);
    // Filter and search together.
    state.update(Msg::Search("git".into()));
    assert_eq!(names(&state), ["GitLab"]);
    state.update(Msg::Search(String::new()));
    assert_eq!(
        state.update(Msg::Filter(Filter::Source("bitwarden".into()))),
        Some(PageMsg::Sources(SrcMsg::OpenUnlock("bitwarden".into())))
    );
    assert!(names(&state).is_empty());
    // A source that goes away takes its filter with it.
    state.sync(&[], &src::Shown::default());
    assert_eq!(state.filter, Filter::All);
}

#[test]
fn columns_can_be_hidden_but_the_name_stays_and_a_lock_keeps_only_the_choice() {
    let mut state = sample();
    state.update(Msg::ToggleColumn(Column::Level));
    state.update(Msg::ToggleColumn(Column::Name));
    assert!(!state.shows(Column::Level));
    assert!(state.shows(Column::Name));
    state.update(Msg::ToggleColumn(Column::Level));
    assert!(state.shows(Column::Level));
    state.update(Msg::ToggleColumn(Column::Changed));
    state.update(Msg::Sort(Column::User));
    state.update(Msg::Search("mail".into()));
    state.update(Msg::Select(Key::Vault("db-backup".into())));
    state.reveal(
        Key::Entry("kdbx:1".into(), "ref-Mail".into()),
        Want::Password,
        &SecretValue::new(b"M41l-secret"),
        None,
        Instant::now(),
    );
    state.locked();
    assert!(state.rows.is_empty() && state.visible.is_empty() && state.chips.is_empty());
    assert!(state.search.is_empty() && state.selected.is_none() && state.revealed.is_none());
    assert_eq!(state.hidden, [Column::Changed]);
    assert_eq!(state.sort, (Column::User, true));
}

#[test]
fn a_long_list_draws_a_few_hundred_rows_and_the_search_narrows_it() {
    let entries: Vec<EntryRow> = (0..20_000)
        .map(|n| {
            entry(
                &format!("host-{n:05}"),
                "ops",
                &format!("ssh://host-{n:05}"),
                "",
                None,
            )
        })
        .collect();
    let shown = src::Shown {
        sources: vec![source(
            "kdbx:1",
            SourceKind::Kdbx,
            "big.kdbx",
            Status::Unlocked,
            entries,
        )],
        level: Approval::Confirm,
        log: Vec::new(),
    };
    let mut state = State::default();
    state.sync(&[], &shown);
    assert_eq!(state.visible.len(), 20_000);
    assert_eq!(state.drawn().count(), MAX_DRAWN);
    state.update(Msg::Search("host-1999".into()));
    assert_eq!(state.visible.len(), 10, "host-19990 … host-19999");
    state.update(Msg::Sort(Column::Name));
    assert_eq!(names(&state)[0], "host-19999");
}

#[test]
fn the_copy_buttons_ask_for_the_right_thing() {
    let mut state = sample();
    let mail = Key::Entry("kdbx:1".into(), "ref-Mail".into());
    let vault = Key::Vault("db-backup".into());
    assert_eq!(
        state.update(Msg::CopyPassword(mail.clone())),
        Some(PageMsg::Sources(SrcMsg::Copy(
            "kdbx:1".into(),
            "ref-Mail".into(),
            Want::Password
        )))
    );
    assert_eq!(
        state.update(Msg::CopyOtp(mail.clone())),
        Some(PageMsg::Sources(SrcMsg::Copy(
            "kdbx:1".into(),
            "ref-Mail".into(),
            Want::Otp
        )))
    );
    assert_eq!(
        state.update(Msg::CopyUser(mail.clone())),
        Some(PageMsg::Sources(SrcMsg::CopyText("ops@example.org".into())))
    );
    assert_eq!(
        state.update(Msg::CopyPlace(mail)),
        Some(PageMsg::Sources(SrcMsg::CopyText(
            "https://mail.example.org".into()
        )))
    );
    assert_eq!(
        state.update(Msg::CopyPassword(vault.clone())),
        Some(PageMsg::Copy("db-backup".into()))
    );
    assert_eq!(state.update(Msg::CopyOtp(vault)), None);
    // No user: nothing to copy.
    assert_eq!(
        state.update(Msg::CopyUser(Key::Vault("api-token".into()))),
        None
    );
}

#[test]
fn a_shown_value_goes_after_its_time_and_a_code_no_later_than_it_runs_out() {
    let mut state = sample();
    let mail = Key::Entry("kdbx:1".into(), "ref-Mail".into());
    let now = Instant::now();
    assert_eq!(
        state.update(Msg::Reveal(mail.clone(), Want::Password)),
        Some(PageMsg::Sources(SrcMsg::Reveal(
            "kdbx:1".into(),
            "ref-Mail".into(),
            Want::Password
        )))
    );
    assert_eq!(state.selected, Some(mail.clone()));
    state.reveal(
        mail.clone(),
        Want::Password,
        &SecretValue::new(b"M41l-secret"),
        None,
        now,
    );
    assert_eq!(
        state.shown_value(&mail, Want::Password, now).map(|v| v.0),
        Some("M41l-secret")
    );
    assert!(state.shown_value(&mail, Want::Otp, now).is_none());
    // The debug text of the table never holds the value.
    let text = format!("{state:?}");
    assert!(!text.contains("M41l-secret"), "{text}");
    assert!(state.expire(now + REVEAL - Duration::from_secs(1)));
    assert!(!state.expire(now + REVEAL));
    // A code valid for 4 more seconds goes after 4 seconds.
    state.reveal(
        mail.clone(),
        Want::Otp,
        &SecretValue::new(b"492817"),
        Some(4),
        now,
    );
    assert!(state.expire(now + Duration::from_secs(3)));
    assert!(!state.expire(now + Duration::from_secs(4)));
    // The eye again hides it; another row hides it too.
    state.reveal(
        mail.clone(),
        Want::Password,
        &SecretValue::new(b"M41l-secret"),
        None,
        now,
    );
    assert_eq!(
        state.update(Msg::Reveal(mail.clone(), Want::Password)),
        None
    );
    assert!(state.revealed.is_none());
    state.reveal(
        mail,
        Want::Password,
        &SecretValue::new(b"M41l-secret"),
        None,
        now,
    );
    state.update(Msg::Select(Key::Vault("db-backup".into())));
    assert!(state.revealed.is_none());
}

// ----- through the application ----------------------------------------------------------------

/// Opens "Entries & sources", the page of the table.
fn open_page(app: &mut App) {
    app.open_settings();
    let _ = app.update(Message::Settings(SettingsMessage::Select(
        Category::SecretsEntries,
    )));
}

fn page_msg(app: &mut App, msg: PageMsg) {
    let _ = app.update(Message::Settings(SettingsMessage::Secrets(msg)));
}

fn table_msg(app: &mut App, msg: Msg) {
    page_msg(app, PageMsg::Table(msg));
}

fn table(app: &App) -> &State {
    &app.settings_dialog.as_ref().unwrap().secrets.table
}

/// Runs the reads the page started, as their tasks would, and hands the results to the app.
fn run_reads(app: &mut App) {
    for (id, reference, want, reveal) in std::mem::take(&mut app.secret_sources.started) {
        let provider = app.secret_sources.find(&id).unwrap().provider();
        let job = read_job(
            provider,
            EntryRef::new(reference.clone()),
            want,
            app.secrets.lock_count(),
        );
        let result = job().map_err(|error| error.message());
        let _ = app.update(Message::Secrets(
            crate::modules::secrets::app::Msg::Sources(Done::Read {
                epoch: app.secret_sources.epoch,
                key: (id, reference),
                want,
                reveal,
                result,
            }),
        ));
    }
}

/// A KeePass test file in `dir`, named in the settings, unlocked with its password.
fn open_keepass(app: &mut App, dir: &Path) -> (String, std::path::PathBuf) {
    let file = kdbx_copy(dir, "argon2id-chacha20.kdbx", "work.kdbx");
    app.settings.secrets.kdbx_files = vec![file.display().to_string()];
    open_page(app);
    let provider = app.secret_sources.list[0].provider();
    look_now(
        app,
        provider.as_ref(),
        Some(Unlock::Key {
            password: Some(zeroize::Zeroizing::new(KDBX_PASSWORD.as_bytes().to_vec())),
            key_file: None,
        }),
    );
    assert_eq!(provider.state(), ProviderState::Unlocked);
    (app.secret_sources.list[0].id(), file)
}

fn wait_locked(provider: &dyn Provider) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while provider.state() != ProviderState::Locked {
        assert!(Instant::now() < deadline, "the file was not locked");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Regression: "Copy" of a KeePass entry copied nothing. The page's copy took every name for
/// a vault name; `kdbx:work/Mail` is none (the `:`), so nothing was found and nothing said.
#[test]
fn a_keepass_password_is_copied_and_leaves_the_clipboard_like_a_vault_value() {
    let dir = TempDir::new();
    let (mut app, _vault_dir, _) = app_with(&[], true);
    app.settings.secrets.clipboard_clear_seconds = 20;
    let (id, _) = open_keepass(&mut app, &dir.0);
    // By the name scripts use (the page's "Copy").
    page_msg(&mut app, PageMsg::Copy("kdbx:work/Mail".to_owned()));
    assert_eq!(
        app.secret_sources.started.len(),
        1,
        "a read of the entry was started"
    );
    run_reads(&mut app);
    assert_eq!(
        app.present.copies.borrow().last().map(String::as_str),
        Some("M41l-secret")
    );
    assert!(
        app.secrets_ui.clip.is_some(),
        "the copy is cleared after the rule's time"
    );
    // Through the table's copy button of the row.
    app.present.copies.borrow_mut().clear();
    let web01 = table(&app)
        .rows
        .iter()
        .find(|row| row.name == "web01")
        .unwrap()
        .key
        .clone();
    assert!(matches!(&web01, Key::Entry(source, _) if *source == id));
    table_msg(&mut app, Msg::CopyPassword(web01.clone()));
    run_reads(&mut app);
    assert_eq!(
        app.present.copies.borrow().last().map(String::as_str),
        Some("W3b01-ops-day!")
    );
    // The user: a plain copy.
    table_msg(&mut app, Msg::CopyUser(web01));
    assert_eq!(
        app.present.copies.borrow().last().map(String::as_str),
        Some("root")
    );
    // A read that comes back after the vault locked is dropped.
    let count = app.present.copies.borrow().len();
    page_msg(&mut app, PageMsg::Copy("kdbx:work/Mail".to_owned()));
    let started = std::mem::take(&mut app.secret_sources.started);
    let provider = app.secret_sources.find(&id).unwrap().provider();
    let epoch = app.secret_sources.epoch;
    let (_, reference, want, _) = started[0].clone();
    let result = read_job(
        provider,
        EntryRef::new(reference.clone()),
        want,
        app.secrets.lock_count(),
    )()
    .map_err(|error| error.message());
    assert!(app.secrets.lock());
    let _ = app.update(Message::Secrets(
        crate::modules::secrets::app::Msg::Sources(Done::Read {
            epoch,
            key: (id, reference),
            want,
            reveal: false,
            result,
        }),
    ));
    assert_eq!(app.present.copies.borrow().len(), count);
}

#[test]
fn a_keepass_password_is_shown_for_a_moment_but_never_in_presentation_mode() {
    let dir = TempDir::new();
    let (mut app, _vault_dir, _) = app_with(&[], true);
    let _ = open_keepass(&mut app, &dir.0);
    let mail = table(&app)
        .rows
        .iter()
        .find(|row| row.name == "Mail")
        .unwrap()
        .key
        .clone();
    table_msg(&mut app, Msg::Reveal(mail.clone(), Want::Password));
    run_reads(&mut app);
    let now = Instant::now();
    assert_eq!(
        table(&app)
            .shown_value(&mail, Want::Password, now)
            .map(|v| v.0),
        Some("M41l-secret")
    );
    let text = format!("{:?}", app.settings_dialog.as_ref().unwrap().secrets);
    assert!(!text.contains("M41l-secret"), "{text}");
    // Hidden again; in presentation mode nothing is read.
    table_msg(&mut app, Msg::Reveal(mail.clone(), Want::Password));
    assert!(table(&app).revealed.is_none());
    app.present.on = true;
    table_msg(&mut app, Msg::Reveal(mail, Want::Password));
    assert!(app.secret_sources.started.is_empty());
    app.present.on = false;
}

#[test]
fn one_time_codes_are_copied_and_shown_for_every_source() {
    let (mut app, _vault_dir, _) = app_with(&[], true);
    app.settings.secrets.clipboard_clear_seconds = 20;
    let provider = FakeProvider::new(
        "bitwarden",
        &[("r1", "GitHub", "octo", "https://github.com")],
        true,
    );
    add_source(&mut app, SourceKind::Bitwarden, None, provider);
    open_page(&mut app);
    let key = Key::Entry("bitwarden".into(), "r1".into());
    assert!(table(&app).row(&key).is_some());
    table_msg(&mut app, Msg::CopyOtp(key.clone()));
    run_reads(&mut app);
    assert_eq!(
        app.present.copies.borrow().last().map(String::as_str),
        Some("492817")
    );
    assert!(app.secrets_ui.clip.is_some());
    table_msg(&mut app, Msg::Reveal(key.clone(), Want::Otp));
    run_reads(&mut app);
    let now = Instant::now();
    let (code, left) = table(&app).shown_value(&key, Want::Otp, now).unwrap();
    assert_eq!(code, "492817");
    assert!(left <= 17, "no longer than the code is valid: {left}");
    // The code and what reads it name no value in their debug text.
    let read =
        crate::modules::secrets::sources::Read::Otp(crate::modules::secrets::providers::OtpCode {
            code: zeroize::Zeroizing::new("492817".to_owned()),
            valid_for: 17,
        });
    assert!(!format!("{read:?}").contains("492817"));
    let text = format!("{:?}", app.settings_dialog.as_ref().unwrap().secrets);
    assert!(!text.contains("492817"), "{text}");
}

/// The keys of the KeePass files that unlock with the vault (the file next to the vault).
fn stored_keys(app: &App) -> crate::modules::secrets::vault2::Keys {
    app.secrets.vault().unwrap().kdbx_keys().unwrap()
}

/// "Unlock with the vault": the key file next to the vault keeps the file's composite key (the
/// vault itself holds no entry for it); the file opens with the vault and closes with it, its
/// key forgotten; the file itself is never written.
#[test]
fn a_keepass_file_opens_and_closes_with_the_vault_and_is_never_written() {
    let dir = TempDir::new();
    let (mut app, vault_dir, _) = app_with(&[], true);
    let (id, file) = open_keepass(&mut app, &dir.0);
    let before = std::fs::read(&file).unwrap();
    let provider = app.secret_sources.find(&id).unwrap().provider();
    // Off by default: nothing is kept.
    assert!(stored_keys(&app).is_empty());
    page_msg(&mut app, PageMsg::Sources(SrcMsg::Link(id.clone(), true)));
    {
        assert_eq!(stored_keys(&app).keys().collect::<Vec<_>>(), [&id]);
        let vault = app.secrets.vault().unwrap();
        assert!(vault.entries().count() == 0 && vault.is_empty());
    }
    let page = &app.settings_dialog.as_ref().unwrap().secrets;
    assert!(
        page.shown.rows.is_empty(),
        "the key is no secret of the list"
    );
    assert!(page.sources.shown.sources[0].linked);
    assert_eq!(table(&app).vault_count, 0);
    // The vault locks: the file closes, its key is forgotten, the table is empty.
    assert!(app.secrets.lock());
    let _ = app.update(Message::SecretsTick);
    wait_locked(provider.as_ref());
    assert!(provider.remembered_key().is_none());
    assert!(table(&app).rows.is_empty());
    // The vault opens again: the file opens with it, nothing typed.
    app.secrets
        .opened(crate::modules::secrets::session::testing::open(
            &vault_dir.join("vault"),
            crate::modules::secrets::session::testing::PASSWORD,
        ));
    app.secrets_page_refresh();
    let _ = app.update(Message::SecretsTick);
    assert_eq!(app.secret_sources.auto_unlocks, std::slice::from_ref(&id));
    assert!(app.secret_sources.find(&id).unwrap().view.busy);
    // The unlock's thread, run here with the key the vault keeps.
    let key = stored_keys(&app).remove(&id).unwrap();
    look_now(&mut app, provider.as_ref(), Some(Unlock::Composite(key)));
    assert_eq!(provider.state(), ProviderState::Unlocked);
    assert!(table(&app).rows.iter().any(|row| row.name == "Mail"));
    // Once per unlock: a later message starts nothing more.
    let _ = app.update(Message::SecretsTick);
    assert_eq!(app.secret_sources.auto_unlocks.len(), 1);
    // A wrong key (the file's password changed) leaves it locked, with the reason.
    let _ = provider.lock();
    look_now(
        &mut app,
        provider.as_ref(),
        Some(Unlock::Composite(zeroize::Zeroizing::new([7u8; 32]))),
    );
    assert_eq!(provider.state(), ProviderState::Locked);
    // Off: the vault forgets the key.
    page_msg(&mut app, PageMsg::Sources(SrcMsg::Link(id.clone(), false)));
    assert!(stored_keys(&app).is_empty());
    // Read only: the file is as it was.
    assert_eq!(std::fs::read(&file).unwrap(), before);
}

#[test]
fn the_key_of_a_removed_keepass_file_leaves_the_vault_and_a_locked_file_is_not_linked() {
    let dir = TempDir::new();
    let (mut app, _vault_dir, _) = app_with(&[], true);
    let (id, _) = open_keepass(&mut app, &dir.0);
    let provider = app.secret_sources.find(&id).unwrap().provider();
    // A locked file has no key to keep.
    let _ = provider.lock();
    look_now(&mut app, provider.as_ref(), None);
    page_msg(&mut app, PageMsg::Sources(SrcMsg::Link(id.clone(), true)));
    assert!(stored_keys(&app).is_empty());
    assert!(app
        .settings_dialog
        .as_ref()
        .unwrap()
        .secrets
        .sources
        .result
        .as_ref()
        .is_some_and(|(_, error)| *error));
    look_now(
        &mut app,
        provider.as_ref(),
        Some(Unlock::Key {
            password: Some(zeroize::Zeroizing::new(KDBX_PASSWORD.as_bytes().to_vec())),
            key_file: None,
        }),
    );
    page_msg(&mut app, PageMsg::Sources(SrcMsg::Link(id.clone(), true)));
    assert_eq!(stored_keys(&app).len(), 1);
    // The file leaves the settings: its key leaves the vault.
    page_msg(
        &mut app,
        PageMsg::Sources(SrcMsg::Remove(id.clone(), "work.kdbx".to_owned())),
    );
    let _ = app.update(Message::Settings(SettingsMessage::ApplyPending));
    let _ = app.update(Message::SecretsTick);
    assert!(app.secret_sources.find(&id).is_none());
    assert!(stored_keys(&app).is_empty());
}

/// The key file does not match the vault (another vault's, damaged): the file stays locked, a
/// toast says why once, the vault works as before, and linking again makes a new file (the
/// other one kept beside it). A lock forgets which files were linked.
#[test]
fn a_key_file_that_does_not_match_leaves_the_keepass_file_locked_and_the_vault_working() {
    let dir = TempDir::new();
    let (mut app, vault_dir, _) = app_with(&[], true);
    let (id, _) = open_keepass(&mut app, &dir.0);
    let provider = app.secret_sources.find(&id).unwrap().provider();
    page_msg(&mut app, PageMsg::Sources(SrcMsg::Link(id.clone(), true)));
    assert!(app.secret_sources.linked.contains(&id));
    let keys_file = vault_dir.join("vault.kdbx-keys");
    assert!(keys_file.exists());
    // The vault locks: nothing of the key is left, and which files were linked is forgotten.
    assert!(app.secrets.lock());
    let _ = app.update(Message::SecretsTick);
    wait_locked(provider.as_ref());
    assert!(app.secret_sources.linked.is_empty());
    // The file is not this vault's any more.
    std::fs::write(&keys_file, b"another vault's file, or a damaged one").unwrap();
    app.secrets
        .opened(crate::modules::secrets::session::testing::open(
            &vault_dir.join("vault"),
            crate::modules::secrets::session::testing::PASSWORD,
        ));
    app.secrets_page_refresh();
    let _ = app.update(Message::SecretsTick);
    assert!(
        app.secret_sources.auto_unlocks.is_empty(),
        "nothing opens with it"
    );
    assert!(app.w.toast.take().is_some(), "and the user is told");
    assert!(app.secrets.is_unlocked(), "the vault is unaffected");
    assert_eq!(provider.state(), ProviderState::Locked);
    assert!(
        !app.settings_dialog
            .as_ref()
            .unwrap()
            .secrets
            .sources
            .shown
            .sources[0]
            .linked
    );
    // Told once per unlock, not at every message.
    let _ = app.update(Message::SecretsTick);
    assert!(app.w.toast.is_none());
    // Link again (the file has to be unlocked by hand first): a new file, the old one kept.
    look_now(
        &mut app,
        provider.as_ref(),
        Some(Unlock::Key {
            password: Some(zeroize::Zeroizing::new(KDBX_PASSWORD.as_bytes().to_vec())),
            key_file: None,
        }),
    );
    page_msg(&mut app, PageMsg::Sources(SrcMsg::Link(id.clone(), true)));
    assert_eq!(stored_keys(&app).len(), 1);
    assert_eq!(
        std::fs::read(vault_dir.join("vault.kdbx-keys.old")).unwrap(),
        b"another vault's file, or a damaged one"
    );
}

#[test]
fn the_texts_of_the_table_are_in_german() {
    crate::i18n::tests::assert_translated(include_str!("mod.rs"));
    crate::i18n::tests::assert_translated(include_str!("view.rs"));
    crate::i18n::tests::assert_translated(include_str!("../../sources/app.rs"));
    crate::i18n::tests::assert_translated(include_str!("../../tools/totp.rs"));
}

/// Every state of the table builds in both languages, narrow and wide.
#[test]
fn every_state_of_the_table_builds() {
    use crate::i18n::{set_language, Lang};
    let dir = TempDir::new();
    let (mut app, _vault_dir, _) = app_with(&[("db", Approval::Confirm)], true);
    let (id, _) = open_keepass(&mut app, &dir.0);
    for lang in [Lang::En, Lang::De] {
        set_language(lang);
        for wide in [false, true] {
            let build = |app: &App| {
                let dialog = app.settings_dialog.as_ref().unwrap();
                crate::present_view::start_recording();
                if wide {
                    dialog.rebuild_wide(&app.settings, &crate::keymap::Keymap::default());
                } else {
                    dialog.rebuild(&app.settings, &crate::keymap::Keymap::default());
                }
                crate::present_view::take_shown().join("\n")
            };
            assert!(build(&app).contains("work"));
            table_msg(&mut app, Msg::Gear(Some(id.clone())));
            table_msg(&mut app, Msg::Columns(true));
            table_msg(&mut app, Msg::Select(Key::Vault("db".into())));
            assert!(build(&app).contains("db"));
            let mail = table(&app)
                .rows
                .iter()
                .find(|row| row.name == "Mail")
                .unwrap()
                .key
                .clone();
            table_msg(&mut app, Msg::Select(mail));
            let seen = build(&app);
            assert!(seen.contains("ops@example.org"), "{seen}");
            assert!(!seen.contains("M41l-secret"), "{seen}");
            table_msg(&mut app, Msg::Gear(None));
            table_msg(&mut app, Msg::Columns(false));
        }
    }
    set_language(Lang::En);
    // Presentation mode masks users and places.
    let masker = std::rc::Rc::new(crate::present::Masker::new(
        &crate::modules::case::evidence::redact::Category::ALL,
        &[],
        vec!["mail.example.org".to_owned()],
        vec!["ops".to_owned()],
    ));
    crate::present_view::set(Some(masker));
    let dialog = app.settings_dialog.as_ref().unwrap();
    crate::present_view::start_recording();
    dialog.rebuild_wide(&app.settings, &crate::keymap::Keymap::default());
    let seen = crate::present_view::take_shown().join("\n");
    crate::present_view::set(None);
    assert!(!seen.contains("mail.example.org"), "{seen}");
}

/// The table with made-up data, to look at:
/// `PATINA_SCREENS_DIR=… cargo test table_shots -- --ignored` (writes `pm-table.png` and the
/// other languages and schemes).
#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn table_shots() {
    use crate::i18n::{set_language, Lang};
    use crate::modules::secrets::providers::ProviderEntry;
    use crate::schemes::Scheme;
    let Some(dir) = std::env::var_os("PATINA_SCREENS_DIR") else {
        eprintln!("PATINA_SCREENS_DIR is not set: no pictures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let day = 86_400;
    let (mut app, _vault_dir, _) = app_with(&[], true);
    for (name, user, used, approval) in [
        (
            "db-backup",
            Some("backup"),
            &["backup@db.example.com", "nightly backup"][..],
            Approval::Confirm,
        ),
        (
            "deploy-token",
            Some("ci"),
            &["deploy.sh"][..],
            Approval::ConfirmTouch,
        ),
        (
            "grafana",
            Some("ops"),
            &["grafana.example.net"][..],
            Approval::Free,
        ),
    ] {
        app.secrets
            .vault_mut()
            .unwrap()
            .put(
                crate::modules::secrets::vault::SecretName::new(name).unwrap(),
                crate::modules::secrets::vault::NewEntry {
                    value: SecretValue::new(b"demo-value"),
                    user: user.map(str::to_owned),
                    note: String::new(),
                    approval,
                    used_in: used.iter().map(|place| (*place).to_owned()).collect(),
                },
            )
            .unwrap();
    }
    let entries = |list: &[(&str, &str, &str, &str, &str, i64, bool)]| -> Vec<ProviderEntry> {
        list.iter()
            .map(|(reference, name, user, url, group, age, otp)| {
                ProviderEntry::shown(EntryRef::new(*reference), name, user, url, group)
                    .with_otp(*otp)
                    .with_modified(Some(now - age * day))
            })
            .collect()
    };
    let work = FakeProvider::with_entries(
        "kdbx:demo",
        "work.kdbx",
        entries(&[
            (
                "w1",
                "GitLab",
                "ops",
                "https://git.example.org",
                "Dev",
                3,
                true,
            ),
            (
                "w2",
                "Mail",
                "ops@example.org",
                "https://mail.example.org",
                "",
                40,
                false,
            ),
            (
                "w3",
                "web01",
                "root",
                "ssh://web01.example.org",
                "Servers",
                120,
                false,
            ),
            (
                "w4",
                "VPN",
                "c.demo",
                "https://vpn.example.org",
                "Network",
                9,
                true,
            ),
            (
                "w5",
                "Wiki",
                "c.demo",
                "https://wiki.example.org",
                "",
                0,
                false,
            ),
        ]),
    );
    app.settings.secrets.kdbx_files = vec!["/home/demo/vaults/work.kdbx".into()];
    add_source(
        &mut app,
        SourceKind::Kdbx,
        Some(crate::modules::secrets::sources::KdbxFile {
            path: "/home/demo/vaults/work.kdbx".into(),
            key_file: None,
        }),
        work,
    );
    let bw = FakeProvider::with_entries(
        "bitwarden",
        "Bitwarden",
        entries(&[
            (
                "b1",
                "GitHub",
                "octo-demo",
                "https://github.com",
                "",
                14,
                true,
            ),
            (
                "b2",
                "Registry",
                "builder",
                "https://registry.example.net",
                "",
                60,
                false,
            ),
        ]),
    );
    add_source(&mut app, SourceKind::Bitwarden, None, bw);
    let size = iced::Size::new(1320.0, 760.0);
    for (lang, l) in [(Lang::En, "en"), (Lang::De, "de")] {
        for (scheme, s) in [(Scheme::PatinaDark, "dark"), (Scheme::PatinaLight, "light")] {
            set_language(lang);
            crate::colors::set_scheme(scheme);
            open_page(&mut app);
            let gitlab = Key::Entry("kdbx:demo".into(), "w1".into());
            table_msg(&mut app, Msg::Select(gitlab.clone()));
            let page = &mut app.settings_dialog.as_mut().unwrap().secrets;
            page.table.reveal(
                gitlab,
                Want::Otp,
                &SecretValue::new(b"492817"),
                Some(20),
                Instant::now(),
            );
            let page = &app.settings_dialog.as_ref().unwrap().secrets;
            let (element, _) = crate::settings_pages::with_build(
                crate::settings_pages::BuildCtx {
                    columns: 2,
                    ..Default::default()
                },
                || {
                    iced::widget::container(super::view::view(page, &[]))
                        .padding(24)
                        .width(iced::Length::Fill)
                        .height(iced::Length::Fill)
                        .style(|_| iced::widget::container::Style {
                            background: Some(crate::ui::tokens().c.window.into()),
                            ..Default::default()
                        })
                },
            );
            let name = if (l, s) == ("en", "dark") {
                "pm-table".to_owned()
            } else {
                format!("pm-table-{l}-{s}")
            };
            crate::shots::shot_of(element.into(), size, &app.theme(), &dir, &name);
        }
    }
    set_language(Lang::En);
    crate::colors::set_scheme(Scheme::PatinaDark);
}
